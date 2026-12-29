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

use super::*;
use crate::conf::ClientConf;

/// A certificate for `localhost`, and the SHA-256 of its key.
fn certificate() -> (CertificateDer<'static>, [u8; 32]) {
    let key = rcgen::KeyPair::generate().unwrap();
    let certificate = rcgen::CertificateParams::new(vec!["localhost".to_string()])
        .unwrap()
        .self_signed(&key)
        .unwrap();
    let digest = moqui_lib::tls_pin::public_key_sha256(certificate.der()).unwrap();
    (certificate.der().clone(), digest)
}

fn conf(attributes: &str) -> Option<Pins> {
    ClientConf::parse(&format!("<client-conf {attributes}/>")).pins
}

#[test]
fn a_pin_is_for_its_host_alone_and_takes_any_of_its_keys_in_hex_or_base64() {
    let (in_use, first) = certificate();
    let (backup, second) = certificate();
    let (other, _) = certificate();
    let base64 = base64::engine::general_purpose::STANDARD.encode(second);
    let hex = moqui_lib::tls_pin::hex(&first);
    for keys in [
        format!("{hex} {base64}"),
        format!("sha256/{base64},\n {}", hex.to_uppercase()),
    ] {
        let pins = conf(&format!("pin-host=\"ERP.example.com\" pin-keys=\"{keys}\"")).unwrap();
        for name in ["erp.example.com", "ERP.EXAMPLE.COM", "erp.example.com."] {
            assert!(
                pins.check(name, &in_use).is_ok() && pins.check(name, &backup).is_ok(),
                "{name}"
            );
            assert_eq!(pins.check(name, &other).unwrap_err().0, WRONG_KEY, "{name}");
        }
        assert!(
            pins.check("www.example.com", &other).is_ok(),
            "another server has no pin"
        );
    }
}

/// A build whose pin is not set right does not go on without one: the server it names is refused, whatever its key, and
/// every server when it names none.
#[test]
fn a_pin_that_is_not_set_right_refuses_and_none_at_all_changes_nothing() {
    let (certificate, digest) = certificate();
    let hex = moqui_lib::tls_pin::hex(&digest);
    let two = format!("{hex} {}", "ab".repeat(32));
    for none in ["", "pin-host=\"\" pin-keys=\"\"", "mirror-days=\"30\""] {
        assert_eq!(conf(none), None, "{none}");
    }
    assert_eq!(ClientConf::default().pins, None);
    for (attributes, others) in [
        (format!("pin-host=\"a.example\" pin-keys=\"{hex}\""), true),
        (format!("pin-host=\"a.example\" pin-keys=\"{hex} {hex}\""), true),
        (format!("pin-host=\"a.example\" pin-keys=\"{two} 1234\""), true),
        ("pin-host=\"a.example\"".to_string(), true),
        (format!("pin-keys=\"{two}\""), false),
        (format!("pin-host=\"https://a.example/\" pin-keys=\"{two}\""), false),
        (format!("pin-host=\"a.example:8443\" pin-keys=\"{two}\""), false),
        (format!("pin-host=\"a.example\" pin-key=\"{two}\""), false),
    ] {
        let pins = conf(&attributes).unwrap_or_else(|| panic!("no pin: {attributes}"));
        assert_eq!(
            pins.check("a.example", &certificate).unwrap_err().0,
            BAD_PIN,
            "{attributes}"
        );
        assert_eq!(pins.check("b.example", &certificate).is_ok(), others, "{attributes}");
    }
}

/// Every TLS connection of the crate to a server by its name is made on [`tls_config`]: no other file makes TLS settings
/// or a client of its own, but for the LAN path's own pin and the release repository's.
#[test]
fn every_connection_to_a_server_by_name_is_made_on_the_pinned_settings() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut folders = vec![src.clone()];
    let mut makes = Vec::new();
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let name = path.strip_prefix(&src).unwrap().to_string_lossy().replace('\\', "/");
            if !name.ends_with(".rs") || name.ends_with("tests.rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            for made in [
                "Client::builder(",
                "ClientConfig::builder",
                "platform_config(",
                "dev_ca::builder(",
                "lan::client_config(",
            ] {
                if text.contains(made) {
                    makes.push(format!("{name}: {made}"));
                }
            }
        }
    }
    makes.sort();
    assert_eq!(
        makes,
        [
            "http.rs: Client::builder(",
            // the server's link key, pinned ([`crate::lan`])
            "lan.rs: Client::builder(",
            "lan.rs: lan::client_config(",
            "pins.rs: ClientConfig::builder",
            // GitHub's list of releases, no server of an account's
            "release_check.rs: Client::builder(",
            "release_check.rs: dev_ca::builder(",
            "socket.rs: lan::client_config(",
        ]
    );
    let http = std::fs::read_to_string(src.join("http.rs")).unwrap();
    assert!(http.contains(".tls_backend_preconfigured(crate::pins::tls_config("));
}
