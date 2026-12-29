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

//! The XMPP client: SCRAM against RFC 5802's and RFC 7677's examples; the archive, carbon and upload helpers (XEP-0363's
//! examples); where a domain's
//! client service is; and a sign-in to this crate's own server over TLS (its test backend, a.example's certificate
//! under the test CA): STARTTLS, SCRAM-SHA-256-PLUS, binding, and a ping answered.

use std::sync::Arc;
use std::time::Duration;

use minidom::Element;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};

use super::{
    carbon, items_of, mam_query, mam_result, places, sign_in, slot_of, stanza_id, upload_request, upload_service,
    ClientConfig, Hash, Place, Scram,
};
use crate::s2s::resolve::{Resolver, Srv};
use crate::{ns, Config, Server};

fn fixed(hash: Hash, nonce: &str, user: &str, password: &str) -> Scram {
    let (mut scram, _) = Scram::new(hash, user, password, None);
    scram.client_nonce = nonce.to_string();
    scram.bare = format!("n={user},r={nonce}");
    scram
}

#[test]
fn scram_sha_1_and_sha_256_answer_the_rfcs_examples_and_check_the_servers_signature() {
    // RFC 5802 §5
    let mut sha1 = fixed(Hash::Sha1, "fyko+d2lbbFgONRv9qkxdawL", "user", "pencil");
    let last = sha1
        .respond(b"r=fyko+d2lbbFgONRv9qkxdawL3rfcNHYJY1ZVvWVs7j,s=QSXCR+Q6sek8bf92,i=4096")
        .unwrap();
    assert_eq!(
        String::from_utf8(last).unwrap(),
        "c=biws,r=fyko+d2lbbFgONRv9qkxdawL3rfcNHYJY1ZVvWVs7j,p=v0X8v3Bz2T0CJGbJQyF0X+HI4Ts="
    );
    assert!(sha1.verify(b"v=rmF9pqV8S7suAoZWja4dJRkFsKQ="));
    assert!(!sha1.verify(b"v=AAAApqV8S7suAoZWja4dJRkFsKQ="));
    // RFC 7677 §3
    let mut sha256 = fixed(Hash::Sha256, "rOprNGfwEbeRWgbNEkqO", "user", "pencil");
    let last = sha256
        .respond(b"r=rOprNGfwEbeRWgbNEkqO%hvYDpWUa2RaTCAfuxFIlj)hNlF$k0,s=W22ZaJ0SNY7soEsUEjb6gQ==,i=4096")
        .unwrap();
    assert_eq!(
        String::from_utf8(last).unwrap(),
        "c=biws,r=rOprNGfwEbeRWgbNEkqO%hvYDpWUa2RaTCAfuxFIlj)hNlF$k0,p=dHzbZapWIk4jUhN+Ute9ytag9zjfMHgsqmmiz7AndVQ="
    );
    assert!(sha256.verify(b"v=6rriTRBi23WpRR/wtup+mMhUZUn/dB5nLTJRsjl95G4="));
    // a server nonce that does not extend ours is refused
    let mut other = fixed(Hash::Sha256, "abc", "user", "pencil");
    assert!(other.respond(b"r=xyz123,s=W22ZaJ0SNY7soEsUEjb6gQ==,i=4096").is_none());
}

#[test]
fn an_archive_query_pages_after_an_id_and_its_results_and_carbons_unwrap() {
    let (iq, query_id) = mam_query(Some("arch-9"), None, 50);
    let query = iq.get_child("query", ns::MAM).unwrap();
    assert_eq!(query.attr("queryid"), Some(query_id.as_str()));
    let set = query.get_child("set", ns::RSM).unwrap();
    assert_eq!(
        set.get_child("after", ns::RSM).map(Element::text).as_deref(),
        Some("arch-9")
    );
    let (iq, _) = mam_query(None, Some("2026-12-01T00:00:00Z"), 10);
    assert!(iq
        .get_child("query", ns::MAM)
        .unwrap()
        .get_child("x", ns::DATA)
        .is_some());
    let archived: Element = format!(
        "<message xmlns='jabber:client' to='me@x'><result xmlns='urn:xmpp:mam:2' queryid='{query_id}' id='arch-10'>\
         <forwarded xmlns='urn:xmpp:forward:0'><message xmlns='jabber:client' from='+15557778888@cheogram.com' to='me@x'>\
         <body>hello</body></message></forwarded></result></message>"
    )
    .parse()
    .unwrap();
    let (message, id) = mam_result(&archived, &query_id, "me@x").unwrap();
    assert_eq!(id, "arch-10");
    assert_eq!(message.attr("from"), Some("+15557778888@cheogram.com"));
    assert!(mam_result(&archived, "another-query", "me@x").is_none());
    let sent: Element = "<message xmlns='jabber:client' from='me@x' to='me@x/moqui'><sent xmlns='urn:xmpp:carbons:2'>\
        <forwarded xmlns='urn:xmpp:forward:0'><message xmlns='jabber:client' from='me@x/phone' to='+15557778888@cheogram.com'>\
        <body>from my phone</body></message></forwarded></sent></message>"
        .parse()
        .unwrap();
    let (kind, inner) = carbon(&sent, "me@x").unwrap();
    assert_eq!(kind, "sent");
    assert_eq!(inner.attr("to"), Some("+15557778888@cheogram.com"));
}

struct Records;

impl Resolver for Records {
    fn srv<'a>(
        &'a self,
        name: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Vec<Srv>, String>> + Send + 'a>> {
        Box::pin(async move {
            Ok(match name {
                "_xmpps-client._tcp.example.org" => vec![Srv {
                    priority: 0,
                    weight: 0,
                    port: 5223,
                    target: "tls.example.org.".to_string(),
                }],
                "_xmpp-client._tcp.example.org" => vec![Srv {
                    priority: 0,
                    weight: 0,
                    port: 5222,
                    target: "xmpp.example.org.".to_string(),
                }],
                _ => Vec::new(),
            })
        })
    }
}

#[tokio::test]
async fn a_domains_client_service_is_direct_tls_first_then_starttls_then_the_domain() {
    let found = places("example.org", &Records).await;
    assert_eq!(
        found,
        [
            Place {
                host: "tls.example.org".to_string(),
                port: 5223,
                direct: true
            },
            Place {
                host: "xmpp.example.org".to_string(),
                port: 5222,
                direct: false
            },
        ]
    );
    assert_eq!(
        places("none.example", &Records).await,
        [Place {
            host: "none.example".to_string(),
            port: 5222,
            direct: false
        }]
    );
}

fn testdata(name: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("src/s2s/testdata")
        .join(name)
}

#[derive(Debug)]
struct OneCert(Arc<rustls::sign::CertifiedKey>);

impl rustls::server::ResolvesServerCert for OneCert {
    fn resolve(&self, _hello: rustls::server::ClientHello<'_>) -> Option<Arc<rustls::sign::CertifiedKey>> {
        Some(Arc::clone(&self.0))
    }
}

#[tokio::test]
async fn the_client_signs_in_to_a_server_over_starttls_with_scram_plus_and_its_ping_is_answered() {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    // the server: a.example, with the session tests' backend
    let fake = crate::session::tests::fake::Fake::new();
    let server = Server::new(
        Config::for_domain("a.example"),
        Arc::clone(&fake) as Arc<dyn crate::backend::Backend>,
    );
    let _ = fake.server.set(Arc::downgrade(&server));
    let chain: Vec<CertificateDer<'static>> = CertificateDer::pem_file_iter(testdata("a.pem"))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let key = PrivateKeyDer::from_pem_file(testdata("a.key")).unwrap();
    let certified = Arc::new(rustls::sign::CertifiedKey::from_der(chain, key, &provider).unwrap());
    let server_tls = rustls::ServerConfig::builder_with_provider(Arc::clone(&provider))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(OneCert(certified)));
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(server_tls));
    let (client_end, server_end) = tokio::io::duplex(1 << 16);
    let peer: std::net::SocketAddr = "192.0.2.10:40000".parse().unwrap();
    tokio::spawn(crate::conn::serve_stream(
        Arc::clone(&server),
        server_end,
        peer,
        acceptor,
        false,
    ));
    // the client trusts only the test CA
    let mut roots = rustls::RootCertStore::empty();
    for cert in CertificateDer::pem_file_iter(testdata("ca.pem")).unwrap() {
        roots.add(cert.unwrap()).unwrap();
    }
    let tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let config = ClientConfig {
        jid: "john.doe@a.example".to_string(),
        password: crate::session::tests::fake::JOHN_PASSWORD.to_string(),
        resource: "moqui".to_string(),
        tls: Arc::new(tls),
        timeout: Duration::from_secs(5),
    };
    let place = Place {
        host: "a.example".to_string(),
        port: 5222,
        direct: false,
    };
    let session = tokio::time::timeout(Duration::from_secs(10), sign_in(client_end, &place, &config))
        .await
        .expect("signed in in time")
        .expect("signed in");
    assert!(session.bound.starts_with("john.doe@a.example/"), "{}", session.bound);
    let mut writer = session.writer;
    let mut reader = session.reader;
    // a ping to the server is answered
    let ping: Element =
        "<iq xmlns='jabber:client' type='get' id='p1' to='a.example'><ping xmlns='urn:xmpp:ping'/></iq>"
            .parse()
            .unwrap();
    writer.send(&ping).await.unwrap();
    let pong = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let stanza = reader.next().await.unwrap();
            if stanza.attr("id") == Some("p1") {
                return stanza;
            }
        }
    })
    .await
    .expect("the ping's answer");
    assert_eq!(pong.attr("type"), Some("result"));
    writer.close().await;
}

#[test]
fn the_upload_service_is_found_and_its_slot_read() {
    let items: Element =
        "<iq xmlns='jabber:client' type='result' id='d1'><query xmlns='http://jabber.org/protocol/disco#items'>\
        <item jid='upload.example.org'/><item jid='conference.example.org'/></query></iq>"
            .parse()
            .unwrap();
    assert_eq!(items_of(&items), ["upload.example.org", "conference.example.org"]);
    let info: Element = "<iq xmlns='jabber:client' type='result' id='d2'><query xmlns='http://jabber.org/protocol/disco#info'>\
        <identity category='store' type='file'/><feature var='urn:xmpp:http:upload:0'/>\
        <x xmlns='jabber:x:data' type='result'><field var='FORM_TYPE' type='hidden'><value>urn:xmpp:http:upload:0</value></field>\
        <field var='max-file-size'><value>5242880</value></field></x></query></iq>"
        .parse()
        .unwrap();
    assert_eq!(upload_service(&info), Some(5_242_880));
    let muc: Element =
        "<iq xmlns='jabber:client' type='result' id='d3'><query xmlns='http://jabber.org/protocol/disco#info'>\
        <feature var='http://jabber.org/protocol/muc'/></query></iq>"
            .parse()
            .unwrap();
    assert_eq!(upload_service(&muc), None);
    let request = upload_request("u1", "upload.example.org", "photo.jpg", 23456, "image/jpeg");
    let asked = request.get_child("request", ns::UPLOAD).unwrap();
    assert_eq!(request.attr("to"), Some("upload.example.org"));
    assert_eq!(
        (asked.attr("filename"), asked.attr("size"), asked.attr("content-type")),
        (Some("photo.jpg"), Some("23456"), Some("image/jpeg"))
    );
    let slot: Element = "<iq xmlns='jabber:client' type='result' id='u1'><slot xmlns='urn:xmpp:http:upload:0'>\
        <put url='https://upload.example.org/abc/photo.jpg'><header name='Authorization'>Basic Base64String==</header>\
        <header name='Host'>evil.example</header></put><get url='https://download.example.org/abc/photo.jpg'/></slot></iq>"
        .parse()
        .unwrap();
    let slot = slot_of(&slot).unwrap();
    assert_eq!(slot.put, "https://upload.example.org/abc/photo.jpg");
    assert_eq!(slot.get, "https://download.example.org/abc/photo.jpg");
    assert_eq!(
        slot.headers,
        [("Authorization".to_string(), "Basic Base64String==".to_string())],
        "only the headers XEP-0363 allows"
    );
    let plain: Element = "<iq xmlns='jabber:client' type='result' id='u2'><slot xmlns='urn:xmpp:http:upload:0'>\
        <put url='http://upload.example.org/a'/><get url='https://download.example.org/a'/></slot></iq>"
        .parse()
        .unwrap();
    assert!(slot_of(&plain).is_none(), "a slot that is not https is refused");
}

#[test]
fn a_live_messages_archive_id_is_its_accounts_stanza_id() {
    let message: Element =
        "<message xmlns='jabber:client' from='+15550100003@cheogram.com' to='person@example.org/moqui'>\
        <body>hi</body><stanza-id xmlns='urn:xmpp:sid:0' by='cheogram.com' id='theirs'/>\
        <stanza-id xmlns='urn:xmpp:sid:0' by='Person@example.org' id='28482-98726-73623'/></message>"
            .parse()
            .unwrap();
    assert_eq!(
        stanza_id(&message, "person@example.org").as_deref(),
        Some("28482-98726-73623")
    );
    assert_eq!(stanza_id(&message, "other@example.org"), None);
}
