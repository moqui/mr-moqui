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

use super::listen_port;

#[test]
fn the_https_body_limit_is_shared_and_rejected_before_reading_an_oversized_body() {
    let max = moqui_core::cluster::MAX_CLUSTER_BODY;
    let head = format!(
        "POST /cluster/collab-update HTTP/1.1\r\nContent-Length: {}\r\n\r\n",
        max + 1
    );
    let split = head.len() - 4;
    let mut buf = head.into_bytes();
    assert!(matches!(
        super::take_exchange(&mut std::io::empty(), &mut buf, split),
        Err(super::IoFail::TooLarge)
    ));
    let body = vec![b'x'; max];
    let head = format!("POST /cluster/collab-update HTTP/1.1\r\nContent-Length: {max}\r\n\r\n");
    let split = head.len() - 4;
    let mut buf = head.into_bytes();
    buf.extend_from_slice(&body);
    let exchange = super::take_exchange(&mut std::io::empty(), &mut buf, split)
        .ok()
        .flatten()
        .unwrap();
    assert!(exchange.start.starts_with("POST "));
    assert!(buf.is_empty(), "the whole body was taken");
}

#[test]
fn empty_cluster_https_port_listens_on_8444_and_zero_is_ephemeral() {
    assert_eq!(listen_port("").unwrap(), 8444);
    assert_eq!(listen_port("0").unwrap(), 0);
    assert!(listen_port("nope").is_err());
}

/// The listener and the senders on a real port, with a stand-in for applying: gRPC where TLS chose h2, HTTP/1.1 for a
/// client that offers no ALPN and for a member that keeps to `rest`.
#[cfg(feature = "grpc")]
mod on_the_port {
    use std::io::Write as _;
    use std::sync::{Arc, Mutex};

    use moqui_core::cluster::{PostOutcome, Sender, MAX_CLUSTER_BODY};
    use moqui_lib::sync::lock;
    use sha2::{Digest as _, Sha256};

    use super::super::listen::{listen_with, Apply, Members};
    use super::super::{client_config, server_config, ClusterEdge, CoreError, Material, PeerSender, Protocol};

    pub(super) fn material() -> Material {
        let key = rcgen::KeyPair::generate().unwrap();
        let cert = rcgen::CertificateParams::new(vec!["moqui-cluster".to_string()])
            .unwrap()
            .self_signed(&key)
            .unwrap();
        let cert = cert.der().to_vec();
        let digest: [u8; 32] = Sha256::digest(&cert).into();
        Material {
            cert,
            key: zeroize::Zeroizing::new(key.serialized_der().to_vec()),
            digest,
        }
    }

    /// An apply that records `topic payload` and answers 503 for the payload `busy`.
    fn recording() -> (Apply, Arc<Mutex<Vec<String>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let kept = Arc::clone(&seen);
        let apply: Apply = Arc::new(move |topic: &str, body: &[u8]| {
            let text = String::from_utf8_lossy(body).into_owned();
            lock(&kept).push(format!("{topic} {text}"));
            if text == "busy" {
                503
            } else {
                204
            }
        });
        (apply, seen)
    }

    fn start(material: &Material, protocol: Protocol, apply: Apply) -> (ClusterEdge, String) {
        start_with_members(material, protocol, apply, Members::default())
    }

    fn start_with_members(
        material: &Material,
        protocol: Protocol,
        apply: Apply,
        members: Members,
    ) -> (ClusterEdge, String) {
        let edge = listen_with(
            "127.0.0.1:0".parse().unwrap(),
            server_config(material).unwrap(),
            protocol,
            apply,
            members,
        )
        .unwrap();
        let base = format!("https://127.0.0.1:{}", edge.address().port());
        (edge, base)
    }

    /// The HTTP/1.1 sender the gRPC one falls back to, recording what it was given.
    #[derive(Default)]
    struct Rest(Mutex<Vec<String>>);

    impl Sender for Rest {
        fn post(&self, _base_url: &str, topic: &str, payload: &[u8]) -> Result<PostOutcome, CoreError> {
            lock(&self.0).push(format!("{topic} {}", String::from_utf8_lossy(payload)));
            Ok(PostOutcome::Accepted)
        }
    }

    #[test]
    fn a_batch_over_grpc_is_applied_in_order_and_stops_at_a_busy_message() {
        let material = material();
        let (apply, seen) = recording();
        let (_edge, base) = start(&material, Protocol::Grpc, apply);
        let rest = Arc::new(Rest::default());
        let sender = super::super::grpc_sender(&client_config(&material).unwrap(), rest.clone());
        let outcome = sender.post_batch(
            &base,
            &[
                ("collab-update", b"a"),
                ("session-end", b"b"),
                ("collab-update", b"busy"),
                ("collab-update", b"c"),
            ],
        );
        assert_eq!(outcome.outcomes, vec![PostOutcome::Accepted, PostOutcome::Accepted]);
        assert!(
            outcome.failed.is_some(),
            "the busy message and the one after it were not applied"
        );
        assert_eq!(*lock(&seen), ["collab-update a", "session-end b", "collab-update busy"]);
        // the rest are sent again, on the kept connection
        let outcome = sender.post_batch(&base, &[("collab-update", b"c")]);
        assert_eq!(outcome.outcomes, vec![PostOutcome::Accepted]);
        assert!(outcome.failed.is_none());
        assert_eq!(lock(&seen).last().map(String::as_str), Some("collab-update c"));
        assert!(lock(&rest.0).is_empty(), "posted over gRPC, not HTTP/1.1");
    }

    #[test]
    fn a_member_without_alpn_is_answered_over_http1() {
        let material = material();
        let (apply, seen) = recording();
        let (_edge, base) = start(&material, Protocol::Grpc, apply);
        let old = PeerSender {
            config: client_config(&material).unwrap(),
            live: Mutex::default(),
        };
        assert_eq!(old.post(&base, "collab-update", b"old").unwrap(), PostOutcome::Accepted);
        assert_eq!(
            old.post(&base, "not-a-topic", b"x").unwrap(),
            PostOutcome::Rejected(404)
        );
        assert!(
            old.post(&base, "collab-update", b"busy").is_err(),
            "a 503 is tried again"
        );
        // the HTTP/1.1 client sends a post that failed on a kept connection once more on a new one
        let seen = lock(&seen);
        assert_eq!(seen[..2], ["collab-update old", "collab-update busy"]);
        assert!(
            seen[2..].iter().all(|applied| applied == "collab-update busy"),
            "{seen:?}"
        );
    }

    #[test]
    fn a_member_that_keeps_to_rest_is_posted_to_over_http1() {
        let material = material();
        let (apply, seen) = recording();
        let (_edge, base) = start(&material, Protocol::Rest, apply);
        let rest = Arc::new(Rest::default());
        let sender = super::super::grpc_sender(&client_config(&material).unwrap(), rest.clone());
        let outcome = sender.post_batch(&base, &[("collab-update", b"one")]);
        assert_eq!(outcome.outcomes, vec![PostOutcome::Accepted]);
        assert_eq!(
            sender.post(&base, "collab-update", b"two").unwrap(),
            PostOutcome::Accepted
        );
        assert_eq!(*lock(&rest.0), ["collab-update one", "collab-update two"]);
        assert!(lock(&seen).is_empty(), "the stand-in took them, not the listener");
    }

    #[test]
    fn an_oversized_post_is_refused_before_its_body() {
        let material = material();
        let (apply, seen) = recording();
        let (_edge, base) = start(&material, Protocol::Grpc, apply);
        let config = client_config(&material).unwrap();
        let mut stream = super::super::connect_peer(&config, &base).unwrap();
        write!(
            stream,
            "POST /cluster/collab-update HTTP/1.1\r\nHost: peer\r\nContent-Length: {}\r\n\r\n",
            MAX_CLUSTER_BODY + 1
        )
        .unwrap();
        stream.flush().unwrap();
        let mut buf = Vec::new();
        let answer = super::super::read_exchange(&mut stream, &mut buf)
            .ok()
            .flatten()
            .unwrap();
        assert_eq!(super::super::status_code(&answer.start), 413);
        assert!(lock(&seen).is_empty());
    }

    /// The security proof of OWASP ASVS 5.0.0 v5.0.0-12.3.3 (docs/security/proofs/V12-Secure-Communication.md),
    /// in-process, of a Configuration row: the cluster's own HTTP service between members speaks TLS only and does not
    /// fall back. A member's post in clear text to the cluster port gets no HTTP answer and is not applied; a sender
    /// given an `http://` member URL refuses it (the HTTP/1.1 sender) or fails the batch (the gRPC one) rather than send
    /// in clear text; the same post over TLS with the cluster certificate is applied, and a member without the
    /// certificate is refused (`a_member_without_the_cluster_certificate_is_refused`). The edge link is TLS as well.
    /// The deployer's: OpenSearch over `https` (`search-facade/cluster@url`, `http://127.0.0.1:9200` by default), a
    /// PASS authority over `grpcs` (not `pass-authority@grpc-insecure`), and the Postfix relay and SIP trunks on TLS.
    #[test]
    fn the_cluster_port_speaks_only_tls_and_no_sender_falls_back_to_clear_text() {
        use std::io::Read as _;

        let material = material();
        let (apply, seen) = recording();
        let (_edge, base) = start(&material, Protocol::Rest, apply);
        let address = base.trim_start_matches("https://").to_string();

        let mut clear = std::net::TcpStream::connect(&address).unwrap();
        clear.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
        write!(
            clear,
            "POST /cluster/collab-update HTTP/1.1\r\nHost: {address}\r\nContent-Type: application/json\r\nContent-Length: 5\r\n\r\nclear"
        )
        .unwrap();
        clear.flush().unwrap();
        let mut answer = Vec::new();
        let _ = clear.read_to_end(&mut answer);
        assert!(!answer.starts_with(b"HTTP/"), "{:?}", String::from_utf8_lossy(&answer));

        let plain = format!("http://{address}");
        let rest = PeerSender {
            config: client_config(&material).unwrap(),
            live: Mutex::default(),
        };
        let refused = rest.post(&plain, "collab-update", b"plain").unwrap_err();
        assert!(refused.to_string().contains("not https"), "{refused}");
        let grpc = super::super::grpc_sender(&client_config(&material).unwrap(), Arc::new(Rest::default()));
        let outcome = grpc.post_batch(&plain, &[("collab-update", b"plain")]);
        assert!(outcome.outcomes.is_empty() && outcome.failed.is_some());
        assert!(
            lock(&seen).is_empty(),
            "nothing in clear text was applied: {:?}",
            lock(&seen)
        );

        assert_eq!(
            rest.post(&base, "collab-update", b"tls").unwrap(),
            PostOutcome::Accepted
        );
        assert_eq!(*lock(&seen), ["collab-update tls"]);
    }

    #[test]
    fn a_member_without_the_cluster_certificate_is_refused() {
        let material = material();
        let (apply, seen) = recording();
        let (_edge, base) = start(&material, Protocol::Grpc, apply);
        let stranger = super::super::grpc_sender(&client_config(&self::material()).unwrap(), Arc::new(Rest::default()));
        let outcome = stranger.post_batch(&base, &[("collab-update", b"in")]);
        assert!(outcome.outcomes.is_empty());
        assert!(outcome.failed.is_some());
        assert!(lock(&seen).is_empty());
    }
}

/// `each` connections to `to` from each address of `from` that send nothing, so the ones the listener keeps hold
/// their slots until the handshake deadline.
#[cfg(feature = "grpc")]
fn hold_slots(to: std::net::SocketAddr, from: &[&str], each: usize) -> Vec<std::net::TcpStream> {
    let mut held = Vec::new();
    for source in from {
        let source: std::net::SocketAddr = format!("{source}:0").parse().unwrap();
        for _ in 0..each {
            let socket = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM, None).unwrap();
            socket.bind(&source.into()).unwrap();
            socket.connect(&to.into()).unwrap();
            held.push(socket.into());
        }
    }
    held
}

/// Whether the listener closed `stream` (rather than keeping it, waiting for its handshake), soon.
#[cfg(feature = "grpc")]
fn closed(stream: &std::net::TcpStream) -> bool {
    closed_within(stream, std::time::Duration::from_millis(300))
}

/// Whether the listener closed `stream` within `wait`.
#[cfg(feature = "grpc")]
fn closed_within(stream: &std::net::TcpStream, wait: std::time::Duration) -> bool {
    stream.set_read_timeout(Some(wait)).unwrap();
    let mut byte = [0_u8; 1];
    match std::io::Read::read(&mut &*stream, &mut byte) {
        Ok(0) => true,
        Ok(_) => false,
        Err(err) => !matches!(
            err.kind(),
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
        ),
    }
}

#[cfg(feature = "grpc")]
mod shares {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use moqui_core::cluster::{PostOutcome, Sender};
    use moqui_lib::sync::lock;

    use super::super::listen::{listen_with, Members, MAX_CONNECTIONS, PER_SOURCE};
    use super::super::{client_config, server_config, PeerSender, Protocol};
    use super::{closed, closed_within, hold_slots};

    /// One address holding every slot it can does not keep a peer's post out; when the shared slots are all held, a
    /// member's address still gets in by the members' own slots (HL-032).
    #[test]
    fn a_peer_posts_while_another_source_holds_its_share_and_a_member_while_all_are_held() {
        // Each source is its own loopback address. Linux routes all of 127/8 to lo; macOS only 127.0.0.1 unless lo0
        // has aliases, so there the test says it is skipped (as smtp_tests does for 127.0.0.2).
        if let Err(err) = std::net::TcpListener::bind("127.0.0.2:0") {
            if cfg!(not(target_os = "linux")) && err.kind() == std::io::ErrorKind::AddrNotAvailable {
                eprintln!("skipping: this host does not route 127.0.0.2 and the other loopback sources ({err})");
                return;
            }
            panic!("127.0.0.2: {err}");
        }
        let material = super::on_the_port::material();
        let seen = Arc::new(Mutex::new(Vec::<String>::new()));
        let kept = Arc::clone(&seen);
        let apply: super::super::listen::Apply = Arc::new(move |topic: &str, body: &[u8]| {
            lock(&kept).push(format!("{topic} {}", String::from_utf8_lossy(body)));
            204
        });
        let members = Members::default();
        let edge = listen_with(
            "127.0.0.1:0".parse().unwrap(),
            server_config(&material).unwrap(),
            Protocol::Rest,
            apply,
            Arc::clone(&members),
        )
        .unwrap();
        let base = format!("https://127.0.0.1:{}", edge.address().port());
        // a sender of its own for each post, so each opens a connection rather than reuse a kept one
        let peer = || PeerSender {
            config: client_config(&material).unwrap(),
            live: Mutex::default(),
        };
        // one address tries for every slot: it keeps its share, the rest are closed
        let one = hold_slots(edge.address(), &["127.0.0.2"], MAX_CONNECTIONS);
        assert!(closed(&one[MAX_CONNECTIONS - 1]));
        assert!(
            !closed(&one[PER_SOURCE - 1]),
            "within the share, waiting for its handshake"
        );
        assert_eq!(
            peer().post(&base, "collab-update", b"in").unwrap(),
            PostOutcome::Accepted
        );
        drop(one);
        // enough sources to hold every shared slot: a post from elsewhere is closed, a member's gets in
        let sources: Vec<String> = (0..MAX_CONNECTIONS / PER_SOURCE)
            .map(|n| format!("127.0.1.{}", n + 1))
            .collect();
        let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
        // the closed connections give their slots back when the listener comes to it: until then not all of these get one
        let all = (1..=8)
            .find_map(|attempt| {
                let all = hold_slots(edge.address(), &sources, PER_SOURCE);
                let past = hold_slots(edge.address(), &["127.0.2.1"], 1);
                // it answers in order: once it closed the last, it has closed each of the others that got no slot
                let full = closed_within(&past[0], Duration::from_secs(2))
                    && !all.iter().any(|stream| closed_within(stream, Duration::from_millis(1)));
                if full {
                    return Some(all);
                }
                drop(all);
                std::thread::sleep(Duration::from_millis(200 * attempt));
                None
            })
            .expect("every shared slot is held");
        assert!(!closed(&all[0]), "held, waiting for its handshake");
        assert!(peer().post(&base, "collab-update", b"out").is_err());
        moqui_lib::sync::write(&members).insert("127.0.0.1".parse().unwrap());
        assert_eq!(
            peer().post(&base, "collab-update", b"member").unwrap(),
            PostOutcome::Accepted
        );
        drop(all);
        assert_eq!(*lock(&seen), ["collab-update in", "collab-update member"]);
    }

    #[test]
    fn a_base_urls_host_and_port() {
        use super::super::url_host;
        assert_eq!(
            url_host("https://node2.example:8444"),
            Some(("node2.example".to_string(), 8444))
        );
        assert_eq!(
            url_host("ssh://[2001:db8::5]:2222/x"),
            Some(("2001:db8::5".to_string(), 2222))
        );
        assert_eq!(url_host("https://10.0.0.5"), Some(("10.0.0.5".to_string(), 0)));
        assert_eq!(url_host(""), None);
    }
}
