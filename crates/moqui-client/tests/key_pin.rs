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

//! The security proof of OWASP MASVS v2.1.0 MASVS-NETWORK-2 (docs/security/proofs/clients/README.md): a build's pin of its
//! server's key (`<client-conf pin-host pin-keys>`, `moqui_client::pins`), over TLS on loopback through the crate's own
//! entry points. The process has one pin, as an app has, so this is a test program of its own. A test cannot put an
//! authority in the OS trust store; a debug build also takes the development root of its runtime for this device's names
//! (`moqui_lib::dev_ca`), so the test's runtime has its own there, and the certificates it signs pass the usual check.
#![cfg(debug_assertions)]

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use moqui_client::account::Account;
use moqui_client::app::Client;
use moqui_client::conf::ClientConf;
use moqui_client::keys::{FileKeyStore, Keys};
use moqui_client::proxy::Request;
use moqui_client::socket::Event;
use moqui_lib::remote_login::{UNTRUSTED, WRONG_KEY};
use rustls::pki_types::{CertificateDer, PrivateKeyDer};

/// The SHA-256 of a key's SubjectPublicKeyInfo.
fn digest(key: &rcgen::KeyPair) -> [u8; 32] {
    let certificate = rcgen::CertificateParams::new(vec!["localhost".to_string()])
        .unwrap()
        .self_signed(key)
        .unwrap();
    moqui_lib::tls_pin::public_key_sha256(certificate.der()).unwrap()
}

fn params() -> rcgen::CertificateParams {
    let mut params = rcgen::CertificateParams::new(vec!["localhost".to_string(), "127.0.0.1".to_string()]).unwrap();
    params.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ServerAuth];
    params
}

/// An authority, and the development root of `runtime`.
fn authority(runtime: &Path) -> rcgen::Issuer<'static, rcgen::KeyPair> {
    let key = rcgen::KeyPair::generate().unwrap();
    let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
    params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    params.key_usages = vec![rcgen::KeyUsagePurpose::KeyCertSign, rcgen::KeyUsagePurpose::CrlSign];
    let root = params.self_signed(&key).unwrap();
    let dir = runtime.join("cert/dev-ca");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("ca.crt");
    let text = base64::engine::general_purpose::STANDARD.encode(root.der());
    let pem = format!("-----BEGIN CERTIFICATE-----\n{text}\n-----END CERTIFICATE-----\n");
    std::fs::write(&file, pem).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    rcgen::Issuer::new(params, key)
}

/// A TLS server on loopback with `certificate` of `key`, that answers every request `200 {}`: its port, and the heads of
/// the requests it got.
fn serve(certificate: CertificateDer<'static>, key: &rcgen::KeyPair) -> (u16, Arc<Mutex<Vec<String>>>) {
    let config = Arc::new(
        rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![certificate], PrivateKeyDer::Pkcs8(key.serialize_der().into()))
            .unwrap(),
    );
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let heads = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&heads);
    std::thread::spawn(move || {
        for tcp in listener.incoming() {
            let Ok(tcp) = tcp else { return };
            let _ = tcp.set_read_timeout(Some(Duration::from_secs(5)));
            let connection = rustls::ServerConnection::new(Arc::clone(&config)).unwrap();
            let mut tls = rustls::StreamOwned::new(connection, tcp);
            let mut head = Vec::new();
            let mut buffer = [0_u8; 4096];
            while !head.windows(4).any(|end| end == b"\r\n\r\n") {
                match tls.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => head.extend_from_slice(&buffer[..read]),
                }
            }
            if head.is_empty() {
                continue;
            }
            kept.lock().unwrap().push(String::from_utf8_lossy(&head).into_owned());
            let _ = tls.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
            );
            tls.conn.send_close_notify();
            let _ = tls.flush();
        }
    });
    (port, heads)
}

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The pin is checked beside the certificate, never in place of it: the key in use and the backup are taken, another key is
/// refused though the certificate is good, and the right key is refused with a certificate no authority signed. Nothing is
/// sent to a refused server, by any of the ways the crate reaches one, and the person is told what to do.
#[test]
fn a_pinned_server_is_taken_only_with_a_good_certificate_and_a_key_the_app_was_built_for() {
    let dir = Dir(std::env::temp_dir().join(format!("moqui-client-pin-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&dir.0);
    let runtime = dir.0.join("runtime");
    let issuer = authority(&runtime);
    std::env::set_var("MOQUI_RUNTIME", &runtime);
    let [in_use, backup, other] = [(); 3].map(|()| rcgen::KeyPair::generate().unwrap());
    let signed = |key: &rcgen::KeyPair| params().signed_by(key, &issuer).unwrap().der().clone();
    let (right, right_heads) = serve(signed(&in_use), &in_use);
    let (spare, _) = serve(signed(&backup), &backup);
    let (wrong, wrong_heads) = serve(signed(&other), &other);
    let (unsigned, unsigned_heads) = serve(params().self_signed(&in_use).unwrap().der().clone(), &in_use);

    let pins = format!(
        r#"<client-conf pin-host="localhost" pin-keys="{} {}"/>"#,
        moqui_lib::tls_pin::hex(&digest(&in_use)),
        base64::engine::general_purpose::STANDARD.encode(digest(&backup)),
    );
    let keys = Keys::new(Box::new(FileKeyStore::new(&dir.0.join("keys"))), "file");
    let client = Client::new(&dir.0.join("client"), keys, Box::new(move || ClientConf::parse(&pins))).unwrap();
    let base = |port: u16| format!("https://localhost:{port}");
    let ask = |base: &str| {
        let request = Request {
            method: "GET".to_string(),
            path: "/qapps/clientConfig".to_string(),
            ..Default::default()
        };
        client
            .proxy()
            .send(base, Some("the-device-key"), moqui_client::SHELL_ORIGIN, request)
            .map(|upstream| upstream.status)
            .map_err(|err| err.to_string())
    };
    // the requests of the pages, the outbox and the mirror
    assert_eq!(ask(&base(right)), Ok(200), "the key in use");
    assert!(right_heads.lock().unwrap()[0]
        .to_lowercase()
        .contains("login_key: the-device-key"));
    assert_eq!(ask(&base(spare)), Ok(200), "the backup key");
    let refused = ask(&base(wrong)).unwrap_err();
    assert!(refused.contains(WRONG_KEY), "{refused}");
    let refused = ask(&base(unsigned)).unwrap_err();
    assert!(
        refused.contains("invalid peer certificate") && !refused.contains(WRONG_KEY),
        "the right key does not make up for the certificate: {refused}"
    );
    assert_eq!(
        ask(&format!("https://127.0.0.1:{wrong}")),
        Ok(200),
        "the pin is of its host alone; the certificate passes the usual check"
    );
    wrong_heads.lock().unwrap().clear();

    // the account's shell hears of the refused key, until the server has the right one
    moqui_lib::sync::lock(client.accounts()).put(Account {
        id: "acct".to_string(),
        server: base(wrong),
        username: "john.doe".to_string(),
        ..Default::default()
    });
    assert!(client.wrong_key("acct"));
    assert!(!client.proxy().wrong_key(&base(right)) && !client.proxy().wrong_key(&base(unsigned)));

    // the sign-in, by password and by single sign-on, the check of a key, its end and its renewal
    let server = base(wrong);
    let text = |err: moqui_lib::error::Error| err.to_string();
    let sign_in = |server: &str| {
        moqui_client::login::sign_in(server, "john.doe", "moqui", "", "Phone")
            .map(|_| ())
            .map_err(text)
            .unwrap_err()
    };
    assert!(sign_in(&server).starts_with(WRONG_KEY), "{}", sign_in(&server));
    let untrusted = sign_in(&base(unsigned));
    assert!(untrusted.starts_with(UNTRUSTED), "{untrusted}");
    let refusals = [
        moqui_client::sso::providers(&server).map(|_| ()).map_err(text),
        moqui_client::login::client_config(&server, "the-device-key")
            .map(|_| ())
            .map_err(text),
        moqui_client::login::sign_out(&server, "the-device-key").map_err(text),
        moqui_client::login::renew(&server, "the-device-key")
            .map(|_| ())
            .map_err(text),
        moqui_client::login::key_period(&server, "the-device-key")
            .map(|_| ())
            .map_err(text),
    ];
    for (at, refusal) in refusals.into_iter().enumerate() {
        let refusal = refusal.unwrap_err();
        assert!(refusal.contains(WRONG_KEY), "{at}: {refusal}");
    }
    // the vault
    {
        use moqui_client::vault::server::{MemoryServer as _, RestMemoryServer, ServerError};
        let vault = RestMemoryServer {
            server: &server,
            key: "the-device-key",
        };
        let Err(ServerError::Unreachable(refusal)) = vault.check("m1") else {
            panic!("the vault's server is refused");
        };
        assert!(refusal.contains(WRONG_KEY), "{refusal}");
    }
    // a socket: open with the right key only
    let opened = |port: u16| {
        let (sender, events) = mpsc::channel();
        let socket = moqui_client::socket::open(
            &base(port),
            "the-device-key",
            "/notws",
            Box::new(move |event| {
                let _ = sender.send(event);
            }),
        )
        .unwrap();
        let first = events.recv_timeout(Duration::from_secs(10)).unwrap();
        drop(socket);
        first
    };
    let before = right_heads.lock().unwrap().len();
    assert_eq!(opened(wrong), Event::Closed);
    // these servers answer no upgrade: that the request came at all says the key was taken
    assert_eq!(opened(right), Event::Closed);
    assert!(right_heads.lock().unwrap()[before].starts_with("GET /notws "));

    assert!(
        wrong_heads.lock().unwrap().is_empty(),
        "nothing was sent to a refused key"
    );
    assert!(
        unsigned_heads.lock().unwrap().is_empty(),
        "nor to a refused certificate"
    );
}
