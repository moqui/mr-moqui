/*
 * This software is in the public domain under CC0 1.0 Universal plus a
 * Grant of Patent License.
 *
 * To the extent possible under law, the author(s) have dedicated all
 * copyright and related and neighboring rights to this software to the
 * public domain worldwide. This software is distributed without any
 * warranty.
 *
 * You should have received a copy of the CC0 Public Domain Dedication
 * along with this software (see the LICENSE.md file). If not, see
 * <http://creativecommons.org/publicdomain/zero/1.0/>.
 */

use std::net::IpAddr;
use std::sync::Arc;

use rustls::pki_types::{CertificateDer, ServerName};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;

use super::{addresses, advertise, certified, switched_on, LanCert, WebCerts};
use crate::link::{new_key, Identity};
use crate::tls_pin::{parse_hex, public_key_sha256, Pin, PinVerifier};

/// The listener's own certificate, whatever the name.
#[derive(Debug)]
struct Fixed(Arc<CertifiedKey>);

impl ResolvesServerCert for Fixed {
    fn resolve(&self, _hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(Arc::clone(&self.0))
    }
}

/// A handshake in memory with `server`, offering `alpn`: the certificate the client was shown and the protocol chosen.
fn handshake(server: Arc<rustls::ServerConfig>, alpn: &[&[u8]]) -> (CertificateDer<'static>, Option<Vec<u8>>) {
    let provider = rustls::crypto::aws_lc_rs::default_provider();
    let verifier = PinVerifier::new(Pin::Deferred, false, &provider);
    let mut config = rustls::ClientConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    config.alpn_protocols = alpn.iter().map(|protocol| protocol.to_vec()).collect();
    let name = ServerName::try_from("erp.example.test").unwrap();
    let mut client = rustls::ClientConnection::new(Arc::new(config), name).unwrap();
    let mut server = rustls::ServerConnection::new(server).unwrap();
    for _ in 0..20 {
        let mut wire = Vec::new();
        while client.wants_write() {
            client.write_tls(&mut wire).unwrap();
        }
        server.read_tls(&mut wire.as_slice()).unwrap();
        server.process_new_packets().unwrap();
        let mut back = Vec::new();
        while server.wants_write() {
            server.write_tls(&mut back).unwrap();
        }
        client.read_tls(&mut back.as_slice()).unwrap();
        client.process_new_packets().unwrap();
        if !client.is_handshaking() && !server.is_handshaking() {
            break;
        }
    }
    let shown = client.peer_certificates().unwrap()[0].clone().into_owned();
    (shown, client.alpn_protocol().map(<[u8]>::to_vec))
}

#[test]
fn a_client_offering_moqui_lan_gets_the_link_key_and_any_other_the_listeners_certificate() {
    let web = Identity::from_key(&new_key().unwrap(), "erp.example.test").unwrap();
    let link = Identity::from_key(&new_key().unwrap(), "moqui-lan").unwrap();
    let lan = Arc::new(LanCert::default());
    let certs = WebCerts {
        inner: Arc::new(Fixed(certified(&web).unwrap())),
        lan: Arc::clone(&lan),
    };
    let mut config =
        rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_cert_resolver(Arc::new(certs));
    config.alpn_protocols = crate::tls::web_alpn(true);
    let config = Arc::new(config);
    let pin = |cert: &CertificateDer<'_>| public_key_sha256(cert).unwrap();

    // before the path loaded its certificate, the listener's own
    let (shown, _) = handshake(Arc::clone(&config), &[moqui_lib::lan::ALPN, b"http/1.1"]);
    assert_eq!(pin(&shown), parse_hex(&web.fingerprint).unwrap());

    lan.set(certified(&link).unwrap());
    let (shown, chosen) = handshake(Arc::clone(&config), &[moqui_lib::lan::ALPN, b"http/1.1"]);
    assert_eq!(
        pin(&shown),
        parse_hex(&link.fingerprint).unwrap(),
        "the link key for moqui-lan/1"
    );
    assert_eq!(chosen.as_deref(), Some(b"http/1.1".as_slice()), "served as HTTP/1.1");
    // a browser, or the app on the public name
    let (shown, chosen) = handshake(Arc::clone(&config), &[b"h2", b"http/1.1"]);
    assert_eq!(pin(&shown), parse_hex(&web.fingerprint).unwrap());
    assert_eq!(chosen.as_deref(), Some(b"h2".as_slice()));
    let (shown, _) = handshake(config, &[]);
    assert_eq!(pin(&shown), parse_hex(&web.fingerprint).unwrap());
}

#[test]
fn the_announced_addresses_put_the_conf_first_and_leave_out_what_another_machine_cannot_use() {
    let interfaces: Vec<IpAddr> = [
        "127.0.0.1",
        "::1",
        "fe80::1",
        "169.254.3.4",
        "2001:db8::5",
        "203.0.113.7",
        "192.168.1.20",
        "10.0.0.5",
    ]
    .iter()
    .map(|text| text.parse().unwrap())
    .collect();
    let announced = addresses::announced("site-server.lan, 10.9.0.1:8443 fd00::2", 443, &interfaces);
    assert_eq!(
        announced,
        vec![
            "site-server.lan:443",
            "10.9.0.1:8443",
            "[fd00::2]:443",
            "192.168.1.20:443",
            "10.0.0.5:443",
            "203.0.113.7:443",
            "[2001:db8::5]:443",
        ]
    );
    // each once, and at most eight
    let many: Vec<IpAddr> = (1..=12).map(|last| IpAddr::from([192, 168, 1, last])).collect();
    let announced = addresses::announced("192.168.1.1", 443, &many);
    assert_eq!(announced.len(), 8);
    assert_eq!(announced[0], "192.168.1.1:443");
    assert_eq!(
        announced.iter().filter(|address| *address == "192.168.1.1:443").count(),
        1
    );
}

#[test]
fn discovery_is_on_only_on_a_dev_instance_by_default_and_off_for_a_value_it_does_not_know() {
    assert!(switched_on("dev", true));
    assert!(!switched_on("dev", false));
    assert!(switched_on("true", false));
    assert!(!switched_on("false", true));
    assert!(!switched_on("yes", true));
    assert!(!switched_on("", true));
}

#[test]
fn the_responders_names_come_from_the_fingerprint() {
    let (instance, host) = advertise::names(&[0x3c; 32]);
    assert_eq!(instance, "MR Moqui 3c3c3c3c");
    assert_eq!(host, "moqui-3c3c3c3c.local.");
}

/// The TXT round trip without multicast: the answer the responder registers, read as an app's browse reads it.
#[test]
fn the_responders_answer_carries_the_fingerprint_an_app_reads_back() {
    let pin = [0x3c_u8; 32];
    let info = advertise::service_info("erp.example.test", &pin, 8443).unwrap();
    assert_eq!(info.get_port(), 8443);
    assert!(
        info.get_fullname().starts_with("MR Moqui 3c3c3c3c."),
        "{}",
        info.get_fullname()
    );
    let properties = info.get_properties();
    let read = moqui_lib::lan::fingerprint_in(properties.iter().map(|property| (property.key(), property.val_str())));
    assert_eq!(read, Some(pin));
    assert_eq!(
        properties.get_property_val_str(moqui_lib::lan::TXT_NAME),
        Some("erp.example.test")
    );
}

#[test]
fn the_virtual_interfaces_of_containers_and_vms_are_not_announced() {
    for name in [
        "docker0",
        "br-1a2b3c",
        "virbr0",
        "veth12ab",
        "podman1",
        "cni0",
        "flannel.1",
        "vboxnet0",
    ] {
        assert!(addresses::virtual_interface(name), "{name}");
    }
    for name in ["eth0", "enp3s0", "wlan0", "wlp2s0", "en0", "bond0"] {
        assert!(!addresses::virtual_interface(name), "{name}");
    }
}
