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

//! Two or more servers on an in-memory network (`tokio::io::duplex`), with the test CA of `testdata/` (`make.sh`), and
//! a raw peer for what a well-behaved server would not send.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use minidom::Element;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use rustls::RootCertStore;
use tokio::sync::mpsc;

use super::cert::Tls;
use super::dialback;
use super::resolve::{self, Resolver, Srv, Target};
use super::stream::{self, renamespace, End, Xml};
use super::{Connecting, Connector, S2s, S2sConfig};
use crate::conn::ByteStream;
use crate::framing::{self, Frame};
use crate::session::xml::{text_el, E};
use crate::{ns, Place, Router};

const WAIT: Duration = Duration::from_secs(5);

fn testdata(name: &str) -> String {
    format!("{}/src/s2s/testdata/{name}", env!("CARGO_MANIFEST_DIR"))
}

fn certified(name: &str) -> Arc<CertifiedKey> {
    let chain: Vec<CertificateDer<'static>> = CertificateDer::pem_file_iter(testdata(&format!("{name}.pem")))
        .expect("the certificate file")
        .map(|cert| cert.expect("a certificate"))
        .collect();
    let key = PrivateKeyDer::from_pem_file(testdata(&format!("{name}.key"))).expect("the key file");
    Arc::new(CertifiedKey::from_der(chain, key, &rustls::crypto::aws_lc_rs::default_provider()).expect("a key pair"))
}

fn roots() -> Arc<RootCertStore> {
    let mut roots = RootCertStore::empty();
    for cert in CertificateDer::pem_file_iter(testdata("ca.pem")).expect("the CA file") {
        roots.add(cert.expect("the CA")).expect("a root");
    }
    Arc::new(roots)
}

/// One certificate, whatever name is asked for.
#[derive(Debug)]
struct OneCert(Arc<CertifiedKey>);

impl ResolvesServerCert for OneCert {
    fn resolve(&self, _hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(Arc::clone(&self.0))
    }
}

fn tls(cert: &str) -> Tls {
    let key = certified(cert);
    Tls::new(
        Arc::new(OneCert(Arc::clone(&key))),
        Some(Arc::new(super::cert::OneCert(key))),
        roots(),
    )
}

/// What the router of a server got.
struct Inbox(mpsc::UnboundedSender<(String, Element)>);

impl Router for Inbox {
    fn route(&self, domain: &str, stanza: Element, _place: Place) {
        let _ = self.0.send((domain.to_string(), stanza));
    }
}

/// No SRV records anywhere: each domain is its own host on 5269.
struct NoSrv;

impl Resolver for NoSrv {
    fn srv<'a>(&'a self, _name: &'a str) -> Pin<Box<dyn Future<Output = Result<Vec<Srv>, String>> + Send + 'a>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

/// The network: a connection to a domain is a pipe to that domain's server; a domain in `hang` never answers.
#[derive(Default)]
struct Net {
    servers: Mutex<HashMap<String, Weak<S2s>>>,
    hang: Mutex<HashSet<String>>,
    connects: Mutex<Vec<String>>,
}

fn peer() -> SocketAddr {
    SocketAddr::from(([192, 0, 2, 1], 40000))
}

impl Connector for Net {
    fn connect<'a>(&'a self, host: &'a str, port: u16) -> Connecting<'a> {
        Box::pin(async move {
            assert_eq!(port, resolve::DEFAULT_PORT);
            self.connects.lock().unwrap().push(host.to_string());
            if self.hang.lock().unwrap().contains(host) {
                std::future::pending::<()>().await;
            }
            let server = self.servers.lock().unwrap().get(host).and_then(Weak::upgrade);
            let Some(server) = server else {
                return Err(io::ErrorKind::ConnectionRefused.into());
            };
            let (ours, theirs) = tokio::io::duplex(64 * 1024);
            tokio::spawn(stream::accept(server, theirs, peer(), false));
            let ours: Box<dyn ByteStream> = Box::new(ours);
            Ok(ours)
        })
    }
}

struct Node {
    s2s: Arc<S2s>,
    inbox: mpsc::UnboundedReceiver<(String, Element)>,
}

impl Node {
    /// The next stanza the router got.
    async fn next(&mut self) -> (String, Element) {
        tokio::time::timeout(WAIT, self.inbox.recv())
            .await
            .expect("a stanza in time")
            .expect("the router is open")
    }

    /// Nothing more reaches the router for a moment.
    async fn quiet(&mut self) {
        let next = tokio::time::timeout(Duration::from_millis(200), self.inbox.recv()).await;
        assert!(next.is_err(), "nothing more routed: {next:?}");
    }
}

/// A server for `domain` (and `rooms.<domain>`) presenting `cert` from testdata, on `net`.
fn node(net: &Arc<Net>, domain: &str, cert: &str, tune: impl FnOnce(&mut S2sConfig)) -> Node {
    let mut config = S2sConfig::for_domains(
        vec![domain.to_string(), format!("rooms.{domain}")],
        format!("the dialback secret of {domain}").into_bytes(),
    );
    tune(&mut config);
    let (tx, inbox) = mpsc::unbounded_channel();
    let connector: Arc<dyn Connector> = Arc::clone(net) as Arc<dyn Connector>;
    let s2s = S2s::new(config, tls(cert), Arc::new(Inbox(tx)), Arc::new(NoSrv), connector).expect("federation");
    // the rooms domain's SRV records would name the same server
    let mut servers = net.servers.lock().unwrap();
    servers.insert(domain.to_string(), Arc::downgrade(&s2s));
    servers.insert(format!("rooms.{domain}"), Arc::downgrade(&s2s));
    drop(servers);
    Node { s2s, inbox }
}

fn message(from: &str, to: &str, body: &str) -> Element {
    E::new("message", ns::CLIENT)
        .a("from", from)
        .a("to", to)
        .a("type", "chat")
        .c(text_el("body", ns::CLIENT, body))
        .build()
}

fn body(stanza: &Element) -> String {
    stanza
        .get_child("body", ns::CLIENT)
        .map(Element::text)
        .unwrap_or_default()
}

fn count(counter: &std::sync::atomic::AtomicU64) -> u64 {
    counter.load(Ordering::Relaxed)
}

#[tokio::test]
async fn sasl_external_authenticates_a_certificate_that_proves_its_domain() {
    let net = Arc::new(Net::default());
    let a = node(&net, "a.example", "a", |_| {});
    let mut b = node(&net, "b.example", "b", |_| {});
    a.s2s
        .send(message("alice@a.example/phone", "bob@b.example", "hello"))
        .unwrap();
    let (domain, stanza) = b.next().await;
    assert_eq!(domain, "a.example");
    assert!(
        stanza.is("message", ns::CLIENT),
        "rewritten to the client namespace: {stanza:?}"
    );
    assert_eq!(body(&stanza), "hello");
    assert_eq!(stanza.attr("from"), Some("alice@a.example/phone"));
    // a.example's certificate has the serverAuth EKU alone, as public CAs issue them now
    assert_eq!(count(&a.s2s.counters.outbound_external), 1);
    assert_eq!(count(&b.s2s.counters.inbound_by_cert), 1);
    assert_eq!(count(&b.s2s.counters.inbound_by_dialback), 0);

    // the rooms domain is not in the certificate: dialback on the same stream (piggybacking), verified by a.example
    a.s2s
        .send(message("lobby@rooms.a.example/alice", "bob@b.example", "from the room"))
        .unwrap();
    let (domain, stanza) = b.next().await;
    assert_eq!(domain, "rooms.a.example");
    assert_eq!(body(&stanza), "from the room");
    assert_eq!(count(&a.s2s.counters.outbound_dialback), 1);
    assert_eq!(count(&b.s2s.counters.inbound_by_dialback), 1);
    assert_eq!(
        net.connects
            .lock()
            .unwrap()
            .iter()
            .filter(|host| *host == "b.example")
            .count(),
        1
    );
}

#[tokio::test]
async fn dialback_authenticates_a_self_signed_server() {
    let net = Arc::new(Net::default());
    let mut a = node(&net, "a.example", "self", |_| {});
    let mut b = node(&net, "b.example", "b", |_| {});
    a.s2s
        .send(message("alice@a.example", "bob@b.example", "by dialback"))
        .unwrap();
    let (domain, stanza) = b.next().await;
    assert_eq!(domain, "a.example");
    assert_eq!(body(&stanza), "by dialback");
    assert_eq!(count(&a.s2s.counters.outbound_external), 0);
    assert_eq!(count(&a.s2s.counters.outbound_dialback), 1);
    assert_eq!(count(&b.s2s.counters.inbound_by_dialback), 1);
    // b.example asked a.example over a stream of its own, which its own certificate authenticated
    assert_eq!(b.s2s.outbound_domains(), vec!["a.example".to_string()]);
    assert_eq!(count(&b.s2s.counters.outbound_external), 1);

    // and the answer goes back over that stream
    b.s2s
        .send(message("bob@b.example", "alice@a.example", "got it"))
        .unwrap();
    let (domain, stanza) = a.next().await;
    assert_eq!(domain, "b.example");
    assert_eq!(body(&stanza), "got it");
}

#[tokio::test]
async fn with_valid_certificates_required_a_self_signed_server_is_federated_with_neither_way() {
    let net = Arc::new(Net::default());
    let mut a = node(&net, "a.example", "self", |_| {});
    let mut b = node(&net, "b.example", "b", |config| config.require_valid_certs = true);
    // a.example's dialback is answered invalid: its stanza comes back to it as an error
    a.s2s
        .send(message("alice@a.example", "bob@b.example", "by dialback"))
        .unwrap();
    let (_, bounced) = a.next().await;
    assert_eq!(bounced.attr("type"), Some("error"), "returned: {bounced:?}");
    assert_eq!(count(&b.s2s.counters.inbound_by_dialback), 0);
    // and b.example opens no stream to a server whose certificate does not prove it
    b.s2s
        .send(message("bob@b.example", "alice@a.example", "not sent"))
        .unwrap();
    let (_, bounced) = b.next().await;
    assert_eq!(bounced.attr("type"), Some("error"), "returned: {bounced:?}");
    assert_eq!(count(&b.s2s.counters.outbound_external), 0);
}

/// A raw peer over direct TLS to `server`, presenting `cert`, with its stream open from `from` to `to`; the
/// features that came back.
async fn raw(server: &Arc<S2s>, cert: &str, from: &str, to: &str) -> (Xml, Option<Element>) {
    raw_from(server, cert, from, to, peer().ip().into()).await
}

/// [`raw`] with the limits of `source`.
async fn raw_from(
    server: &Arc<S2s>,
    cert: &str,
    from: &str,
    to: &str,
    source: super::limits::Source,
) -> (Xml, Option<Element>) {
    let (ours, theirs) = tokio::io::duplex(64 * 1024);
    tokio::spawn(stream::accept_from(
        Arc::clone(server),
        theirs,
        peer(),
        source,
        true,
        None,
    ));
    let ours: Box<dyn ByteStream> = Box::new(ours);
    let io = stream::tls_connect(&tls(cert).direct, to, ours).await.expect("TLS");
    let mut xml = Xml::new(io, 1024 * 1024);
    let features = open(&mut xml, from, to).await;
    (xml, features)
}

/// Send a stream header and read the answer's header and features (None when a stream error came instead).
async fn open(xml: &mut Xml, from: &str, to: &str) -> Option<Element> {
    assert!(xml.raw(&framing::initial_stream_header(ns::SERVER, from, to)).await);
    let header = tokio::time::timeout(WAIT, xml.next()).await.expect("a header in time");
    assert!(matches!(header, Ok(Frame::Open(_))), "a stream header");
    let features = next(xml).await.expect("an element");
    features.is("features", ns::STREAM).then_some(features)
}

async fn next(xml: &mut Xml) -> Option<Element> {
    match tokio::time::timeout(WAIT, xml.next()).await.expect("an answer in time") {
        Ok(Frame::Element(element)) => Some(element),
        _ => None,
    }
}

/// Authenticate a raw peer by SASL EXTERNAL and restart its stream.
async fn external(xml: &mut Xml, from: &str, to: &str) {
    let auth = E::new("auth", ns::SASL).a("mechanism", "EXTERNAL").t("=").build();
    assert!(xml.send(&auth).await);
    let answer = next(xml).await.expect("a SASL answer");
    assert!(answer.is("success", ns::SASL), "EXTERNAL succeeds: {answer:?}");
    xml.reset();
    assert!(open(xml, from, to).await.is_some());
}

/// Through a trusted load balancer a server has as many authenticated streams as one source has; the next is refused,
/// and taken once one of them ended.
#[tokio::test]
async fn a_server_has_so_many_streams_through_a_balancer() {
    use super::limits::Source;
    let net = Arc::<Net>::default();
    let b = node(&net, "b.example", "b", |_| {});
    let limits = &b.s2s.limits;
    let mut others: Vec<_> = (1..20).map(|_| limits.place("a.example").expect("a place")).collect();
    let (mut first, _) = raw_from(&b.s2s, "a", "a.example", "b.example", Source::Many).await;
    external(&mut first, "a.example", "b.example").await;
    let (mut next, _) = raw_from(&b.s2s, "a", "a.example", "b.example", Source::Many).await;
    let auth = E::new("auth", ns::SASL).a("mechanism", "EXTERNAL").t("=").build();
    assert!(next.send(&auth).await);
    assert_eq!(stream_error(&mut next).await, "resource-constraint");
    others.pop();
    let (mut again, _) = raw_from(&b.s2s, "a", "a.example", "b.example", Source::Many).await;
    external(&mut again, "a.example", "b.example").await;
}

/// The condition of the stream error that comes next, and the stream's end after it.
async fn stream_error(xml: &mut Xml) -> String {
    let error = next(xml).await.expect("a stream error");
    assert!(error.is("error", ns::STREAM), "a stream error: {error:?}");
    let condition = error
        .children()
        .find(|child| child.ns() == ns::STREAMS_ERROR)
        .map(|child| child.name().to_string())
        .unwrap_or_default();
    let end = tokio::time::timeout(WAIT, xml.next()).await.expect("the end in time");
    assert!(matches!(end, Ok(Frame::Close) | Err(End::Gone)), "the stream ends");
    condition
}

#[tokio::test]
async fn a_stanza_from_a_domain_not_authenticated_closes_the_stream() {
    let net = Arc::new(Net::default());
    let mut b = node(&net, "b.example", "b", |_| {});
    let (mut xml, features) = raw(&b.s2s, "a", "a.example", "b.example").await;
    let features = features.expect("features");
    assert!(features.get_child("mechanisms", ns::SASL).is_some(), "EXTERNAL offered");
    external(&mut xml, "a.example", "b.example").await;
    xml.send(&renamespace(
        message("mallory@c.example", "bob@b.example", "spoofed"),
        ns::CLIENT,
        ns::SERVER,
    ))
    .await;
    assert_eq!(stream_error(&mut xml).await, "invalid-from");
    b.quiet().await;
}

#[tokio::test]
async fn a_stream_or_a_stanza_to_a_domain_not_ours_is_refused() {
    let net = Arc::new(Net::default());
    let mut b = node(&net, "b.example", "b", |_| {});
    let (mut xml, features) = raw(&b.s2s, "a", "a.example", "c.example").await;
    assert!(features.is_none(), "no features for another domain");
    // the error came where the features would have; the stream ends after it
    let end = tokio::time::timeout(WAIT, xml.next()).await.expect("the end in time");
    assert!(matches!(end, Ok(Frame::Close) | Err(End::Gone)));

    let (mut xml, _) = raw(&b.s2s, "a", "a.example", "b.example").await;
    external(&mut xml, "a.example", "b.example").await;
    xml.send(&renamespace(
        message("alice@a.example", "carol@c.example", "relay?"),
        ns::CLIENT,
        ns::SERVER,
    ))
    .await;
    assert_eq!(stream_error(&mut xml).await, "host-unknown");
    b.quiet().await;
}

#[tokio::test]
async fn an_oversized_stanza_closes_the_stream() {
    let net = Arc::new(Net::default());
    let mut b = node(&net, "b.example", "b", |config| config.max_stanza_bytes = 2048);
    let (mut xml, _) = raw(&b.s2s, "a", "a.example", "b.example").await;
    external(&mut xml, "a.example", "b.example").await;
    let big = "x".repeat(8 * 1024);
    xml.send(&renamespace(
        message("alice@a.example", "bob@b.example", &big),
        ns::CLIENT,
        ns::SERVER,
    ))
    .await;
    assert_eq!(stream_error(&mut xml).await, "policy-violation");
    b.quiet().await;
}

/// A server that sends faster than its rate is read more slowly: its stanzas come at the rate, all of them, in order.
#[tokio::test]
async fn a_domain_past_its_rate_is_read_at_its_rate() {
    let net = Arc::new(Net::default());
    let mut b = node(&net, "b.example", "b", |config| {
        config.rate = 50.0;
        config.burst = 2.0;
    });
    let (mut xml, _) = raw(&b.s2s, "a", "a.example", "b.example").await;
    external(&mut xml, "a.example", "b.example").await;
    for n in 0..5 {
        let stanza = message("alice@a.example", "bob@b.example", &format!("n{n}"));
        assert!(xml.send(&renamespace(stanza, ns::CLIENT, ns::SERVER)).await);
    }
    for n in 0..5 {
        assert_eq!(body(&b.next().await.1), format!("n{n}"));
    }
    assert!(count(&b.s2s.counters.rate_limited) > 0);
}

/// One whose next turn is too far off to wait for is dropped.
#[tokio::test]
async fn a_domain_far_past_its_rate_is_dropped() {
    let net = Arc::new(Net::default());
    let mut b = node(&net, "b.example", "b", |config| {
        config.rate = 0.001;
        config.burst = 3.0;
    });
    let (mut xml, _) = raw(&b.s2s, "a", "a.example", "b.example").await;
    external(&mut xml, "a.example", "b.example").await;
    for n in 0..6 {
        let stanza = message("alice@a.example", "bob@b.example", &format!("n{n}"));
        assert!(xml.send(&renamespace(stanza, ns::CLIENT, ns::SERVER)).await);
    }
    for n in 0..3 {
        assert_eq!(body(&b.next().await.1), format!("n{n}"));
    }
    b.quiet().await;
    assert_eq!(count(&b.s2s.counters.rate_limited), 3);
}

#[tokio::test]
async fn dialback_with_a_wrong_key_is_refused() {
    let net = Arc::new(Net::default());
    let _a = node(&net, "a.example", "a", |_| {});
    let mut b = node(&net, "b.example", "b", |_| {});
    // a peer claiming a.example without its certificate or its secret
    let (mut xml, features) = raw(&b.s2s, "self", "a.example", "b.example").await;
    let features = features.expect("features");
    assert!(
        features.get_child("mechanisms", ns::SASL).is_none(),
        "no EXTERNAL for a self-signed certificate"
    );
    assert!(features.get_child("dialback", ns::DIALBACK_FEATURE).is_some());
    assert!(
        xml.send(&dialback::result_request("a.example", "b.example", "00ff"))
            .await
    );
    let answer = next(&mut xml).await.expect("a dialback answer");
    assert!(answer.is("result", ns::DIALBACK));
    assert_eq!(answer.attr("type"), Some("invalid"));
    xml.send(&renamespace(
        message("alice@a.example", "bob@b.example", "forged"),
        ns::CLIENT,
        ns::SERVER,
    ))
    .await;
    assert_eq!(stream_error(&mut xml).await, "not-authorized");
    b.quiet().await;
}

#[tokio::test]
async fn a_blocked_domain_is_refused_and_its_stanza_returned() {
    let net = Arc::new(Net::default());
    let mut a = node(&net, "a.example", "a", |_| {});
    let mut b = node(&net, "b.example", "b", |_| {});
    b.s2s.limits.blocks.set(["example".to_string()]);
    assert!(b.s2s.limits.is_blocked("a.example"));
    b.s2s.limits.blocks.set(["a.example".to_string()]);
    a.s2s
        .send(message("alice@a.example", "bob@b.example", "let me in"))
        .unwrap();
    let (domain, error) = a.next().await;
    assert_eq!(domain, "b.example");
    assert_eq!(error.attr("type"), Some("error"));
    assert_eq!(error.attr("from"), Some("bob@b.example"));
    assert_eq!(error.attr("to"), Some("alice@a.example"));
    let condition = error.get_child("error", ns::CLIENT).expect("the error");
    assert!(
        condition.get_child("remote-server-not-found", ns::STANZAS).is_some(),
        "{error:?}"
    );
    b.quiet().await;
}

#[tokio::test]
async fn a_block_closes_the_domains_streams_both_ways_and_lifted_lets_it_federate_again() {
    let net = Arc::new(Net::default());
    let mut a = node(&net, "a.example", "a", |_| {});
    let mut b = node(&net, "b.example", "b", |_| {});
    a.s2s.send(message("alice@a.example", "bob@b.example", "one")).unwrap();
    b.next().await;
    b.s2s.send(message("bob@b.example", "alice@a.example", "two")).unwrap();
    a.next().await;
    let open = |b: &Node| count_open(&b.s2s) + b.s2s.outbound_domains().len();
    assert_eq!(open(&b), 2, "a stream each way");
    b.s2s.limits.blocks.set(["a.example".to_string()]);
    for _ in 0..100 {
        if open(&b) == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(open(&b), 0, "both closed");
    assert!(b
        .s2s
        .send(message("bob@b.example", "alice@a.example", "three"))
        .is_err());
    assert!(!b.s2s.limits.blocks.set(["A.example.".to_string()]), "the same list");
    assert!(b.s2s.limits.blocks.set([]));
    a.s2s.send(message("alice@a.example", "bob@b.example", "four")).unwrap();
    let (domain, stanza) = b.next().await;
    assert_eq!((domain.as_str(), body(&stanza).as_str()), ("a.example", "four"));
}

/// A server for `b.example` and `c.example`, as an edge node with two paired nodes.
fn shared(net: &Arc<Net>) -> Node {
    let b = node(net, "b.example", "b", |_| {});
    b.s2s
        .set_domains(vec!["b.example".to_string(), "c.example".to_string()]);
    net.servers
        .lock()
        .unwrap()
        .insert("c.example".to_string(), Arc::downgrade(&b.s2s));
    b
}

fn blocked_by(ours: &str) -> [(String, Vec<String>); 1] {
    [(ours.to_string(), vec!["a.example".to_string()])]
}

#[tokio::test]
async fn a_served_domains_own_block_refuses_the_server_for_it_and_not_for_another() {
    let net = Arc::new(Net::default());
    let mut a = node(&net, "a.example", "a", |_| {});
    let mut b = shared(&net);
    b.s2s.limits.blocks.set_each(blocked_by("b.example"));
    a.s2s.send(message("alice@a.example", "bob@b.example", "one")).unwrap();
    let (domain, error) = a.next().await;
    assert_eq!((domain.as_str(), error.attr("type")), ("b.example", Some("error")));
    a.s2s.send(message("alice@a.example", "cat@c.example", "two")).unwrap();
    let (domain, stanza) = b.next().await;
    assert_eq!((domain.as_str(), body(&stanza).as_str()), ("a.example", "two"));
    assert!(b
        .s2s
        .send(message("bob@b.example", "alice@a.example", "three"))
        .is_err());
    b.s2s.send(message("cat@c.example", "alice@a.example", "four")).unwrap();
    let (domain, stanza) = a.next().await;
    assert_eq!((domain.as_str(), body(&stanza).as_str()), ("c.example", "four"));
}

#[tokio::test]
async fn a_served_domains_own_block_closes_the_streams_used_for_it_alone() {
    let net = Arc::new(Net::default());
    let a = node(&net, "a.example", "a", |_| {});
    let mut b = shared(&net);
    a.s2s.send(message("alice@a.example", "bob@b.example", "one")).unwrap();
    b.next().await;
    a.s2s.send(message("alice@a.example", "cat@c.example", "two")).unwrap();
    b.next().await;
    assert_eq!(count_open(&b.s2s), 2, "a stream to each");
    b.s2s.limits.blocks.set_each(blocked_by("b.example"));
    for _ in 0..100 {
        if count_open(&b.s2s) == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(count_open(&b.s2s), 1, "the one to b.example closed");
    let connects = net.connects.lock().unwrap().len();
    a.s2s
        .send(message("alice@a.example", "cat@c.example", "three"))
        .unwrap();
    assert_eq!(body(&b.next().await.1), "three");
    assert_eq!(net.connects.lock().unwrap().len(), connects, "on the stream it had");
}

fn count_open(s2s: &S2s) -> usize {
    s2s.counters.inbound_open.load(Ordering::Relaxed)
}

#[tokio::test]
async fn the_pool_returns_what_cannot_go_and_keeps_to_its_domains() {
    let net = Arc::new(Net::default());
    net.hang.lock().unwrap().insert("slow.example".to_string());
    let mut a = node(&net, "a.example", "a", |config| {
        config.timeout = Duration::from_millis(300);
        config.max_domains = 2;
    });
    a.s2s
        .send(message("alice@a.example", "bob@nowhere.example", "lost"))
        .unwrap();
    a.s2s
        .send(message("alice@a.example", "bob@slow.example", "late"))
        .unwrap();
    let mut conditions = HashMap::new();
    for _ in 0..2 {
        let (domain, error) = a.next().await;
        let condition = error.get_child("error", ns::CLIENT).expect("the error");
        let name = condition.children().next().expect("a condition").name().to_string();
        conditions.insert(domain, name);
    }
    assert_eq!(conditions["nowhere.example"], "remote-server-not-found");
    assert_eq!(conditions["slow.example"], "remote-server-timeout");
    let started = Instant::now();
    while !a.s2s.outbound_domains().is_empty() && started.elapsed() < WAIT {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(a.s2s.outbound_domains().is_empty());
    // what is neither ours to send from nor another server's is refused at once
    assert!(a
        .s2s
        .send(message("x@elsewhere.example", "bob@b.example", "relay"))
        .is_err());
    assert!(a
        .s2s
        .send(message("alice@a.example", "bob@rooms.a.example", "loop"))
        .is_err());
}

/// SRV records by name.
struct Records(HashMap<String, Vec<Srv>>);

impl Resolver for Records {
    fn srv<'a>(&'a self, name: &'a str) -> Pin<Box<dyn Future<Output = Result<Vec<Srv>, String>> + Send + 'a>> {
        let records = self.0.get(name).cloned();
        Box::pin(async move { records.ok_or_else(|| "NXDOMAIN".to_string()) })
    }
}

fn srv(priority: u16, weight: u16, port: u16, target: &str) -> Srv {
    Srv {
        priority,
        weight,
        port,
        target: target.to_string(),
    }
}

fn target(host: &str, port: u16, direct_tls: bool) -> Target {
    Target {
        host: host.to_string(),
        port,
        direct_tls,
    }
}

#[tokio::test]
async fn targets_are_direct_tls_first_then_by_priority_and_weight() {
    let records = Records(HashMap::from([
        (
            "_xmpps-server._tcp.example.com".to_string(),
            vec![srv(10, 0, 5270, "tls.example.com.")],
        ),
        (
            "_xmpp-server._tcp.example.com".to_string(),
            vec![
                srv(20, 0, 5269, "backup.example.com."),
                srv(10, 0, 5269, "light.example.com."),
                srv(10, 100, 5269, "heavy.example.com."),
            ],
        ),
    ]));
    // a pick of 0 takes the first in weight order (the weight-0 record), a pick past it the heavy one
    let mut low = |_: u32| 0;
    let order = resolve::targets(&records, "example.com", &mut low).await;
    assert_eq!(
        order,
        vec![
            target("tls.example.com", 5270, true),
            target("light.example.com", 5269, false),
            target("heavy.example.com", 5269, false),
            target("backup.example.com", 5269, false),
        ]
    );
    let mut high = |n: u32| n - 1;
    let order = resolve::targets(&records, "example.com", &mut high).await;
    assert_eq!(order[1], target("heavy.example.com", 5269, false));
    assert_eq!(order[2], target("light.example.com", 5269, false));

    // no records: the domain itself on 5269; a lone "." record: not offered at all
    let none = Records(HashMap::new());
    let order = resolve::targets(&none, "example.org", &mut low).await;
    assert_eq!(order, vec![target("example.org", resolve::DEFAULT_PORT, false)]);
    let refused = Records(HashMap::from([(
        "_xmpp-server._tcp.example.net".to_string(),
        vec![srv(0, 0, 0, ".")],
    )]));
    assert!(resolve::targets(&refused, "example.net", &mut low).await.is_empty());
}

#[test]
fn dialback_keys_are_xep_0185s() {
    // XEP-0185 §3's example
    let key = dialback::key(b"s3cr3tf0rd14lb4ck", "xmpp.example.com", "example.org", "D60000229F");
    assert_eq!(key, "37c69b1cf07a3f67c04a5ef5902fa5114f2c76fe4a2686482ba5b89323075643");
    assert!(dialback::is_key(
        b"s3cr3tf0rd14lb4ck",
        "xmpp.example.com",
        "example.org",
        "D60000229F",
        &key
    ));
    assert!(!dialback::is_key(
        b"s3cr3tf0rd14lb4ck",
        "xmpp.example.com",
        "example.org",
        "D60000229E",
        &key
    ));
    assert!(!dialback::is_key(
        b"s3cr3tf0rd14lb4ck",
        "example.org",
        "xmpp.example.com",
        "D60000229F",
        &key
    ));
    assert!(!dialback::is_key(
        b"another secret",
        "xmpp.example.com",
        "example.org",
        "D60000229F",
        &key
    ));
}

#[test]
fn stanzas_change_namespace_and_keep_their_extensions() {
    let stanza = framing::parse_element(
        "<message xmlns='jabber:server' from='a@a.example' to='b@b.example'><body>hi</body>\
         <x xmlns='jabber:x:oob'><url>https://a.example/f</url></x><thread>t1</thread></message>",
    )
    .unwrap();
    let client = renamespace(stanza, ns::SERVER, ns::CLIENT);
    assert!(client.is("message", ns::CLIENT));
    assert_eq!(client.attr("to"), Some("b@b.example"));
    assert_eq!(
        client.get_child("body", ns::CLIENT).map(Element::text).as_deref(),
        Some("hi")
    );
    assert!(client.get_child("thread", ns::CLIENT).is_some());
    let oob = client.get_child("x", ns::OOB).expect("the extension kept");
    assert!(oob.get_child("url", ns::OOB).is_some());
    let written = framing::write(&client);
    assert!(written.starts_with("<message xmlns='jabber:client'"), "{written}");
    let back = framing::parse_element(&written).unwrap();
    assert!(back.is("message", ns::CLIENT));
    let server = renamespace(back, ns::CLIENT, ns::SERVER);
    assert!(framing::write(&server).contains("jabber:server"));
    assert!(!framing::write(&server).contains("jabber:client"));
}

#[test]
fn the_stream_headers_declare_dialback_on_server_streams_alone() {
    let client = framing::stream_header(ns::CLIENT, "moqui.local", "id1", None);
    assert!(!client.contains("xmlns:db"));
    assert!(client.contains("xmlns='jabber:client'"));
    let server = framing::stream_header(ns::SERVER, "b.example", "id2", Some("a.example"));
    assert!(server.contains("xmlns='jabber:server'") && server.contains("xmlns:db='jabber:server:dialback'"));
    assert!(server.contains("to='a.example'") && server.contains("id='id2'"));
    let initial = framing::initial_stream_header(ns::SERVER, "a.example", "b.example");
    assert!(initial.contains("from='a.example' to='b.example'") && !initial.contains(" id="));
}

#[test]
fn certificates_prove_the_domains_they_name_under_the_roots() {
    let roots = roots();
    let chain = |name: &str| certified(name).cert.clone();
    assert!(super::cert::valid_for("a.example", &chain("a"), &roots));
    assert!(super::cert::valid_for("b.example", &chain("b"), &roots));
    assert!(!super::cert::valid_for("b.example", &chain("a"), &roots));
    assert!(!super::cert::valid_for("rooms.a.example", &chain("a"), &roots));
    assert!(!super::cert::valid_for("a.example", &chain("self"), &roots));
    assert!(!super::cert::valid_for(
        "a.example",
        &chain("a"),
        &RootCertStore::empty()
    ));
    assert!(!super::cert::valid_for("a.example", &[], &roots));
}

#[tokio::test]
async fn the_domains_served_change_while_it_runs() {
    let net = Arc::new(Net::default());
    let a = node(&net, "a.example", "a", |_| {});
    assert_eq!(a.s2s.primary(), "a.example");
    assert!(a.s2s.is_local("rooms.a.example") && !a.s2s.is_local("c.example"));
    // an edge node's pairings came and went: another domain served, the first opening outbound streams
    a.s2s
        .set_domains(vec![" C.example ".to_string(), "rooms.c.example".to_string()]);
    assert_eq!(a.s2s.primary(), "c.example");
    assert_eq!(a.s2s.domains(), ["c.example", "rooms.c.example"]);
    assert!(a.s2s.is_local("c.example") && !a.s2s.is_local("a.example"));
    // a stanza from a domain no longer served is refused, as one from another server's
    let refused = a.s2s.send(message("ann@a.example", "bob@b.example", "hi"));
    assert!(refused.is_err_and(|err| err.contains("not a domain of this server")));
    // an empty list keeps the domains served
    a.s2s.set_domains(Vec::new());
    assert_eq!(a.s2s.primary(), "c.example");
}

/// The senders of what is not returned are counted by server, and told of in one log line each few minutes.
#[test]
fn what_is_not_returned_is_logged_now_and_then_with_its_count() {
    let mut unreturned = super::NowAndThen::default();
    let now = std::time::Instant::now();
    assert_eq!(unreturned.count("a.example", now), Some(1));
    for _ in 0..5 {
        assert_eq!(unreturned.count("a.example", now), None);
    }
    assert_eq!(
        unreturned.count("b.example", now),
        Some(1),
        "another server has its own line"
    );
    let later = now + super::LOG_EVERY;
    assert_eq!(unreturned.count("a.example", later), Some(6));
    for n in 0..2 * super::LOGGED_DOMAINS {
        unreturned.count(&format!("s{n}.example"), later);
    }
    assert!(unreturned.0.len() <= super::LOGGED_DOMAINS + 1);
}
