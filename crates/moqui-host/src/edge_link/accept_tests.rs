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
use tokio::io::AsyncWriteExt as _;

/// A client's ClientHello to `name` offering `alpn`, read by the edge node's reader on the other end.
async fn hello_from_client(name: &'static str, alpn: &[u8]) -> std::io::Result<(rustls::server::Accepted, Vec<u8>)> {
    let (client_side, mut server_side) = tokio::io::duplex(1 << 16);
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(rustls::RootCertStore::empty())
        .with_no_client_auth();
    config.alpn_protocols = vec![alpn.to_vec()];
    let connector = tokio_rustls::TlsConnector::from(Arc::new(config));
    let server_name = rustls::pki_types::ServerName::try_from(name).unwrap();
    // the handshake never finishes: only its first flight is read
    let client = tokio::spawn(async move {
        let _ = connector.connect(server_name, client_side).await;
    });
    let read = read_hello(&mut server_side).await;
    client.abort();
    read
}

#[tokio::test]
async fn the_client_hello_is_read_whole_and_its_bytes_kept() {
    let (accepted, seen) = hello_from_client("pass.example.com", b"http/1.1").await.unwrap();
    let hello = accepted.client_hello();
    assert_eq!(hello.server_name(), Some("pass.example.com"));
    assert!(hello.alpn().unwrap().any(|protocol| protocol == b"http/1.1"));
    // a TLS handshake record, kept from its first byte for a passthrough tunnel to replay
    assert_eq!(seen.first(), Some(&0x16));
    let record = usize::from(u16::from_be_bytes([seen[3], seen[4]]));
    assert!(
        seen.len() >= 5 + record,
        "{} bytes for a {record}-byte record",
        seen.len()
    );
}

#[tokio::test]
async fn bytes_that_are_not_tls_or_end_early_are_refused() {
    let (mut client, mut server) = tokio::io::duplex(1 << 16);
    client.write_all(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n").await.unwrap();
    let err = read_hello(&mut server).await.unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);

    let (mut client, mut server) = tokio::io::duplex(1 << 16);
    client.write_all(&[0x16, 0x03, 0x01, 0x02, 0x00, 0x01]).await.unwrap();
    drop(client);
    let err = read_hello(&mut server).await.unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::UnexpectedEof);
}

#[tokio::test]
async fn a_client_hello_that_never_ends_is_refused() {
    // handshake records of 16 KiB each that never end the ClientHello: the reader stops, at rustls's own buffer limit,
    // which comes before the reader's cap (MAX_HELLO, the backstop)
    let (mut client, mut server) = tokio::io::duplex(1 << 20);
    let writer = tokio::spawn(async move {
        let mut message = vec![0x01, 0x00, 0xFF, 0xFF];
        message.resize(16 * 1024, 0);
        let mut first = vec![0x16, 0x03, 0x01, 0x40, 0x00];
        first.extend_from_slice(&message);
        let _ = client.write_all(&first).await;
        let mut more = vec![0x16, 0x03, 0x01, 0x40, 0x00];
        more.resize(5 + 16 * 1024, 0);
        for _ in 0..8 {
            if client.write_all(&more).await.is_err() {
                break;
            }
        }
        client
    });
    let err = read_hello(&mut server).await.unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
    drop(writer.await);
}

/// Pair attempts count by /64 and start again after the window; sources whose window ended are swept once a window,
/// so the table does not keep them (HL-032).
#[test]
fn pair_attempts_count_by_source_in_a_window() {
    let mut attempts = PairAttempts::default();
    let window = Duration::from_secs(600);
    let t0 = Instant::now();
    let a: IpAddr = "2001:db8:7:7::1".parse().unwrap();
    let a2: IpAddr = "2001:db8:7:7::2".parse().unwrap();
    assert!(attempts.allowed(a, t0, window, 2));
    assert!(attempts.allowed(a2, t0, window, 2));
    assert!(!attempts.allowed(a, t0, window, 2), "the third from the /64");
    let v4: IpAddr = "198.51.100.9".parse().unwrap();
    let mapped: IpAddr = "::ffff:198.51.100.9".parse().unwrap();
    assert!(attempts.allowed(v4, t0, window, 1));
    assert!(
        !attempts.allowed(mapped, t0, window, 1),
        "an IPv4-mapped address is its IPv4 one"
    );
    assert_eq!(attempts.sources(), 2);
    let later = t0 + window + Duration::from_secs(1);
    assert!(attempts.allowed(a, later, window, 2), "a new window");
    assert_eq!(attempts.sources(), 1, "the expired source was swept");
}

/// SEC-CLU-84: refused up connections are counted by source, and a source that reached the limit in the window is
/// refused before its key is looked up; asking does not count, and the next window starts again.
#[test]
fn refused_up_connections_are_counted_by_source() {
    let mut refused = PairAttempts::default();
    let window = Duration::from_secs(600);
    let t0 = Instant::now();
    let ip: IpAddr = "203.0.113.84".parse().unwrap();
    assert!(!refused.reached(ip, t0, window, 2));
    assert_eq!(refused.charge(ip, t0, window), 1);
    assert!(!refused.reached(ip, t0, window, 2), "asking does not count");
    assert_eq!(refused.charge(ip, t0, window), 2);
    assert!(refused.reached(ip, t0, window, 2));
    assert!(
        !refused.reached("203.0.113.85".parse().unwrap(), t0, window, 2),
        "another source"
    );
    assert!(!refused.reached(ip, t0 + window, window, 2), "a new window");
}

/// A Ping answer tells this node's Hello again only when it changed since the connection was told, or TURN restarted
/// with its URLs the same (a new `auth-secret`), and not for the pairing's realm, which is put on after
/// (plans/archive/Runtime-Config.md RC11-b). With nothing changed the answer has no Hello and no secret; a local node from
/// before reads either answer as it did, and a new one reads an old edge node's as telling nothing.
#[test]
fn a_ping_tells_the_hello_only_when_it_or_turn_changed() {
    use prost::Message as _;

    let told = Told {
        hello: hello("edge-1", "Edge", &["web".to_string()], &[]),
        turn_generation: 0,
    };
    assert!(changed(None, &told), "nothing told yet");
    assert!(!changed(Some(&told), &told.clone()), "nothing changed");
    let mut media = told.clone();
    media.hello.media_address = "203.0.113.5:4000".to_string();
    media.hello.capabilities.push("calls".to_string());
    assert!(changed(Some(&told), &media), "call media turned on");
    assert!(changed(Some(&media), &told), "call media turned off");
    let restarted = Told {
        turn_generation: 4,
        ..media.clone()
    };
    assert!(changed(Some(&media), &restarted), "TURN restarted, its URLs the same");

    let realm = with_realm(media.hello.clone(), Some(("pbx.example.com".to_string(), true)));
    assert_eq!(
        (realm.sip_domain.as_str(), realm.sip_registrar),
        ("pbx.example.com", true)
    );
    assert_eq!(with_realm(media.hello.clone(), None), media.hello);

    let quiet = ping_reply(9, Vec::new(), None);
    assert!(quiet.hello.is_none());
    assert!(quiet.turn_secret.is_empty());
    let telling = ping_reply(9, Vec::new(), Some((realm.clone(), "secret".to_string())));
    assert_eq!(telling.hello.as_ref(), Some(&realm));
    assert_eq!(telling.turn_secret, "secret");

    /// PingReply as it was before RC11-b.
    #[derive(Clone, PartialEq, prost::Message)]
    struct OldPingReply {
        #[prost(uint64, tag = "1")]
        generation: u64,
        #[prost(message, repeated, tag = "2")]
        edge_members: Vec<super::super::proto::EdgeMember>,
    }
    let old = OldPingReply::decode(telling.encode_to_vec().as_slice()).unwrap();
    assert_eq!(old.generation, 9);
    let from_old = PingReply::decode(old.encode_to_vec().as_slice()).unwrap();
    assert!(from_old.hello.is_none() && from_old.turn_secret.is_empty());
}

/// What this node's Hello is built from, read twice with nothing turned on or off between, is the same, and so is the
/// Hello built from it, with call media, TURN and SIP running: no Ping tells it again for nothing
/// (plans/archive/Runtime-Config.md RC11-b). The running parts take their places among the areas, the edge set's only on a
/// node with the edge set.
#[test]
fn the_hello_is_the_same_at_each_ping_while_nothing_changes() {
    use moqui_core::edge::media::{set_advert, set_sip_advert, MediaAdvert, SipAdvert};
    use moqui_core::edge::NodeRole;

    let context = ExecutionContextFactory::test_context();
    let factory = context.factory();
    set_advert(
        factory,
        Some(MediaAdvert {
            media_address: "203.0.113.5:4000".to_string(),
            turn_urls: vec![
                "turn:edge.example.com:3478?transport=udp".to_string(),
                "turns:edge.example.com:5349?transport=tcp".to_string(),
            ],
            started_ms: 1_790_000_000_000,
        }),
    );
    set_sip_advert(
        factory,
        Some(SipAdvert {
            sip_address: "203.0.113.5:5060".to_string(),
            tls_address: "203.0.113.5:5061".to_string(),
            domain: "edge.example.com".to_string(),
            registrar: true,
        }),
    );
    let first = Running::read(factory);
    assert!(first == Running::read(factory), "read again: {first:?}");
    assert!(first.media.is_some() && first.sip.is_some(), "{first:?}");

    let running = Running {
        role: Some(NodeRole::FrontEdge),
        mail: true,
        xmpp: true,
        ..first
    };
    let base = hello(
        "edge-1",
        "Edge",
        &["web".to_string(), "chat".to_string(), "calls".to_string()],
        &["edge.example.com".to_string()],
    );
    let built = hello_with(base.clone(), &running);
    assert_eq!(built, hello_with(base.clone(), &running.clone()));
    let told = Told {
        hello: built.clone(),
        turn_generation: 3,
    };
    assert!(!changed(Some(&told), &told.clone()));
    assert_eq!(built.capabilities, ["web", "mail", "chat", "xmpp", "calls", "sip"]);
    assert_eq!(built.media_address, "203.0.113.5:4000");
    assert_eq!(built.turn_urls.len(), 2);
    assert_eq!(built.media_started_ms, 1_790_000_000_000);
    assert_eq!(built.sip_tls_address, "203.0.113.5:5061");
    assert_eq!(built.node_role, "front_edge");

    // a front node has the front set only: XMPP's ports, and no mail, media or SIP
    let front = hello_with(
        base,
        &Running {
            role: Some(NodeRole::Front),
            ..running
        },
    );
    assert_eq!(front.capabilities, ["web", "chat", "xmpp"]);
    assert!(front.media_address.is_empty() && front.sip_address.is_empty());
}

/// A Ping that finds the Hello changed tells it with the pairing's realm and TURN secret; one whose realm, salt or
/// secret read fails tells nothing and keeps what was told, so the next Ping tries again (never an empty secret for one
/// not read); and one with no active pairing for the connection's key tells nothing and closes it
/// (plans/archive/Runtime-Config.md RC11-b). A TURN restart with the same URLs tells the new secret.
#[test]
fn a_ping_whose_reads_fail_tells_nothing_and_the_next_one_tries_again() {
    let told = Told {
        hello: hello("edge-1", "Edge", &["web".to_string()], &[]),
        turn_generation: 3,
    };
    let mut kept = Some(told.clone());
    let restarted = Told {
        turn_generation: 4,
        ..told.clone()
    };
    let paired = || {
        Ok(PairingRead {
            realm: Some(("pbx.example.com".to_string(), true)),
            salt: Some("key|2026-11-01".to_string()),
        })
    };
    // TURN restarted: told again, but the realm and salt are not read this time
    assert!(changed(kept.as_ref(), &restarted));
    let failed = retell(&restarted.hello, Err("the database is away".to_string()), |_| {
        Ok("secret-4".to_string())
    });
    assert!(matches!(&failed, Retell::Later(why) if why == "the database is away"));
    // the secret's read fails (the seal's store): nothing told either
    let unread = retell(&restarted.hello, paired(), |_| {
        Err("the TURN secret could not be read".to_string())
    });
    assert!(matches!(unread, Retell::Later(_)));
    // so `told` is kept, and the next Ping finds the change again and tells it with the new secret
    assert!(changed(kept.as_ref(), &restarted), "tried again at the next Ping");
    let Retell::Tell { hello, secret } = retell(&restarted.hello, paired(), |salt| {
        assert_eq!(salt, "key|2026-11-01");
        Ok("secret-4".to_string())
    }) else {
        panic!("told at the next Ping");
    };
    assert_eq!(secret, "secret-4");
    assert_eq!(
        (hello.sip_domain.as_str(), hello.sip_registrar),
        ("pbx.example.com", true)
    );
    kept = Some(restarted.clone());
    assert!(!changed(kept.as_ref(), &restarted), "told once");

    // no active pairing has this connection's key (revoked, or paired again with another key): nothing, closed
    let gone = retell(
        &told.hello,
        Ok(PairingRead {
            realm: Some(("pbx.example.com".to_string(), true)),
            salt: None,
        }),
        |_| Ok("the new pairing's secret".to_string()),
    );
    assert!(matches!(gone, Retell::NotPaired));
    // TURN off is an empty secret that is told, so the local node forgets the old one
    let Retell::Tell { secret, .. } = retell(&told.hello, paired(), |_| Ok(String::new())) else {
        panic!("TURN off is told");
    };
    assert!(secret.is_empty());
}
