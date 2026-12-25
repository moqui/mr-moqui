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

//! XMPP federation on a real server (C3b, plans/archive/JMP-Chat.md §4.2, J2b): a remote server, `b.example`, built of
//! `moqui_xmpp::s2s` with a certificate under a test CA, beside the host for `moqui.local`.
//!
//! The remote's stream to the host is authenticated by SASL EXTERNAL, its certificate checked against the CA of
//! `xmpp-server@s2s-ca-file`; the host's stream to the remote by dialback, since the host's certificate is self-signed,
//! the remote asking the host back through its s2s port. The host answers the remote's ping, and a request through
//! `moqui_core::comms::XmppLink` gets the remote's answer. Then remote users in chat (J2c): a contact's message lands in
//! Ann's conversation with it, her answer from the web goes out through the federation bridge asking for a receipt,
//! and the remote's receipt marks her delivery; a stranger's message is not taken. Files (J2d): the remote's file
//! link is fetched into her conversation, and a file she sends goes out as a link to its signed URL (XEP-0066). A room
//! she opens to other servers: the remote joins it by presence, gets its own presence and the subject, her message
//! there, and its own message reflected and stored. A number's JID (J2e) is not a user's: not found while no JMP
//! bridge takes it; Ann's JMP number (J3), the remote standing in for JMP's gateway, gets a text in its pair room, and
//! her reply goes out from the number's JID asking for a receipt.

#![cfg(all(unix, feature = "embedded-postgres", feature = "xmpp", feature = "channels"))]

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use moqui_lib::object::Value;
use moqui_xmpp::minidom::Element;
use moqui_xmpp::s2s::cert::{OneCert, Tls};
use moqui_xmpp::s2s::resolve::{Resolver, Srv};
use moqui_xmpp::s2s::{Connector, S2s, S2sConfig, TcpConnector};
use moqui_xmpp::{Place, Router};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use rustls::RootCertStore;
use tokio::sync::mpsc;

/// How long a stanza may take to come back: a bound, not a pause (each wait ends when it comes), long enough for the
/// federation's two servers in one process under a whole `cargo test --workspace`, where 10 seconds was not.
const WAIT: Duration = Duration::from_secs(30);

/// Ann, a user of the host, and her JMP number (J3), its gateway the remote: `+15550100002`, its texts through an
/// `sms-jmp` bridge.
const DATA: &str = r#"<entity-facade-xml type="seed">
    <moqui.security.UserAccount userId="XMPP_ANN" username="xmpp.ann" userFullName="Ann Xmpp"/>
    <moqui.security.UserGroupMember userGroupId="BASIC_COMMS_USERS" userId="XMPP_ANN" fromDate="0"/>
    <moqui.chat.ChatBridge chatBridgeId="XMPP_JMP" typeEnumId="CbtSms" adapterName="sms-jmp" name="Ann's JMP" ownerUserId="XMPP_ANN"
        statusId="CbsNotConnected" configJson="{&quot;number&quot;:&quot;+15550100002&quot;,&quot;gateway&quot;:&quot;b.example&quot;}"/>
    <moqui.call.PhoneNumber phoneNumber="+15550100002" messagingBridgeId="XMPP_JMP" routeTypeEnumId="PnrUser" routeId="XMPP_ANN"/>
    <moqui.call.PhoneNumberUser phoneNumberUserId="XMPP_ANN_PHONE" phoneNumber="+15550100002" userId="XMPP_ANN" fromDate="2026-01-01 00:00:00"/>
    <moqui.call.VoicePolicy voicePolicyId="DEFAULT" homeCountryCode="1"/>
</entity-facade-xml>"#;

fn testdata(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../moqui-xmpp/src/s2s/testdata")
        .join(name)
}

/// The remote's certificate, `b.example` under the test CA.
fn certified(name: &str) -> Arc<CertifiedKey> {
    let chain: Vec<CertificateDer<'static>> = CertificateDer::pem_file_iter(testdata(&format!("{name}.pem")))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let key = PrivateKeyDer::from_pem_file(testdata(&format!("{name}.key"))).unwrap();
    Arc::new(CertifiedKey::from_der(chain, key, &rustls::crypto::aws_lc_rs::default_provider()).unwrap())
}

#[derive(Debug)]
struct ServerCert(Arc<CertifiedKey>);

impl ResolvesServerCert for ServerCert {
    fn resolve(&self, _hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(Arc::clone(&self.0))
    }
}

/// The remote's router: what came to it.
struct Inbox(mpsc::UnboundedSender<Element>);

impl Router for Inbox {
    fn route(&self, _domain: &str, stanza: Element, _place: Place) {
        let _ = self.0.send(stanza);
    }
}

/// The remote finds the host by this, as DNS would name it.
struct HostAt(SocketAddr);

impl Resolver for HostAt {
    fn srv<'a>(
        &'a self,
        name: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Vec<Srv>, String>> + Send + 'a>> {
        let address = self.0;
        Box::pin(async move {
            Ok(
                if name == "_xmpp-server._tcp.moqui.local" || name == "_xmpp-server._tcp.rooms.moqui.local" {
                    vec![Srv {
                        priority: 0,
                        weight: 0,
                        port: address.port(),
                        target: address.ip().to_string(),
                    }]
                } else {
                    Vec::new()
                },
            )
        })
    }
}

/// The next stanza to the remote that `wanted` takes, within [`WAIT`].
async fn next(inbox: &mut mpsc::UnboundedReceiver<Element>, wanted: impl Fn(&Element) -> bool) -> Element {
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        let stanza = tokio::time::timeout_at(deadline, inbox.recv())
            .await
            .expect("a stanza in time")
            .expect("the remote runs");
        if wanted(&stanza) {
            return stanza;
        }
    }
}

fn stanza(xml: &str) -> Element {
    xml.parse().unwrap()
}

/// A host with federation on, its state in `name`, and a remote server, b.example, which trusts only the test CA: the
/// runtime the remote is on, the host, the remote and what reaches it.
fn federated(
    name: &str,
) -> (
    tokio::runtime::Runtime,
    crate::common::Gate,
    Arc<S2s>,
    mpsc::UnboundedReceiver<Element>,
) {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let remote_listener = runtime.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
    let remote_address = remote_listener.local_addr().unwrap();

    // the host's certificate, self-signed for its domain: it proves nothing, so its streams go by dialback
    let issued = rcgen::generate_simple_self_signed(vec!["moqui.local".to_string()]).unwrap();
    let pem = |label: &str, der: &[u8]| {
        let body = STANDARD.encode(der);
        let lines: Vec<&str> = body
            .as_bytes()
            .chunks(64)
            .map(|line| std::str::from_utf8(line).unwrap())
            .collect();
        format!("-----BEGIN {label}-----\n{}\n-----END {label}-----\n", lines.join("\n"))
    };
    let cert = pem("CERTIFICATE", issued.cert.der());
    let key = pem("PRIVATE KEY", &issued.signing_key.serialize_der());
    let ca_file = testdata("ca.pem").to_string_lossy().into_owned();
    let hosts = format!("b.example={remote_address}");
    let gate = crate::common::start_with_conf_files(
        name,
        Some(DATA),
        // no client port: federation alone
        r#"<xmpp-server port="" tls-port=""/>"#,
        &[
            ("moqui_conf__xmpp_server__enabled", "true"),
            ("moqui_conf__xmpp_server__domain", "moqui.local"),
            ("moqui_conf__xmpp_server__s2s_enabled", "true"),
            ("moqui_conf__xmpp_server__s2s_port", "0"),
            ("moqui_conf__xmpp_server__s2s_host", "127.0.0.1"),
            ("moqui_conf__xmpp_server__s2s_allow_internal", "true"),
            ("moqui_conf__xmpp_server__s2s_ca_file", &ca_file),
            ("moqui_conf__xmpp_server__s2s_hosts", &hosts),
            ("moqui_conf__xmpp_server__dialback_secret", "the host's dialback secret"),
        ],
        &[("cert/default.crt", &cert), ("cert/default.key", &key)],
    );
    let host_s2s = gate.server.xmpp_s2s_address().expect("the s2s port is up");
    assert!(
        gate.server.tcp_ports().contains(&host_s2s.port()),
        "the server names its federation port"
    );

    // the remote server, b.example, trusting only the test CA
    let (tx, inbox) = mpsc::unbounded_channel();
    let remote = {
        let _entered = runtime.enter();
        let mut roots = RootCertStore::empty();
        for cert in CertificateDer::pem_file_iter(testdata("ca.pem")).unwrap() {
            roots.add(cert.unwrap()).unwrap();
        }
        let key = certified("b");
        let tls = Tls::new(
            Arc::new(ServerCert(Arc::clone(&key))),
            Some(Arc::new(OneCert(key))),
            Arc::new(roots),
        );
        let connector: Arc<dyn Connector> = Arc::new(TcpConnector);
        S2s::new(
            S2sConfig::for_domains(vec!["b.example".to_string()], b"the remote's secret".to_vec()),
            tls,
            Arc::new(Inbox(tx)),
            Arc::new(HostAt(host_s2s)),
            connector,
        )
        .unwrap()
    };
    let accepting = Arc::clone(&remote);
    runtime.spawn(async move {
        while let Ok((stream, peer)) = remote_listener.accept().await {
            tokio::spawn(moqui_xmpp::s2s::stream::accept(
                Arc::clone(&accepting),
                stream,
                peer,
                false,
            ));
        }
    });
    (runtime, gate, remote, inbox)
}

#[test]
fn a_remote_server_federates_both_ways_by_external_and_dialback() {
    if !crate::common::own_process() {
        return;
    }
    let started = Instant::now();
    let (runtime, gate, remote, mut inbox) = federated("xmpp-s2s");

    // the remote pings the host's domain: in by EXTERNAL, the answer back by dialback
    remote
        .send(stanza(
            "<iq xmlns='jabber:client' type='get' id='p1' from='b.example' to='moqui.local'><ping xmlns='urn:xmpp:ping'/></iq>",
        ))
        .unwrap();
    let pong = runtime.block_on(next(&mut inbox, |stanza| stanza.attr("id") == Some("p1")));
    assert_eq!(pong.attr("type"), Some("result"), "{pong:?}");
    assert_eq!(pong.attr("from"), Some("moqui.local"));
    let count = |counter: &std::sync::atomic::AtomicU64| counter.load(std::sync::atomic::Ordering::Relaxed);
    assert_eq!(
        count(&remote.counters.outbound_external),
        1,
        "the host took the remote's certificate"
    );
    assert_eq!(
        count(&remote.counters.inbound_by_dialback),
        1,
        "the host's own stream by dialback"
    );

    // the host asks the remote through its link, as a chat bridge adapter does
    let link = moqui_core::comms::xmpp_link().expect("federation installed its link");
    let asked = std::thread::spawn(move || {
        link.request(
            "<iq xmlns='jabber:client' type='get' id='h1' from='moqui.local' to='b.example'><ping xmlns='urn:xmpp:ping'/></iq>",
            WAIT,
        )
    });
    let ping = runtime.block_on(next(&mut inbox, |stanza| stanza.attr("id") == Some("h1")));
    remote
        .send(stanza(&format!(
            "<iq xmlns='jabber:client' type='result' id='h1' from='b.example' to='{}'/>",
            ping.attr("from").unwrap_or("moqui.local")
        )))
        .unwrap();
    let answer = asked.join().unwrap().expect("the remote's answer");
    assert!(answer.contains("h1") && answer.contains("result"), "{answer}");

    // a user's iq is not taken yet (J2c): refused, not dropped
    remote
        .send(stanza(
            "<iq xmlns='jabber:client' type='get' id='u1' from='b.example' to='ann@moqui.local'><ping xmlns='urn:xmpp:ping'/></iq>",
        ))
        .unwrap();
    let refused = runtime.block_on(next(&mut inbox, |stanza| stanza.attr("id") == Some("u1")));
    assert_eq!(refused.attr("type"), Some("error"), "{refused:?}");

    // a stranger's message is not taken: Ann takes messages from contacts (CHAT_XMPP_REMOTE's default)
    let factory = Arc::clone(gate.server.factory());
    remote
        .send(stanza(
            "<message xmlns='jabber:client' type='chat' id='s1' from='stranger@b.example' to='xmpp.ann@moqui.local'><body>Hi</body></message>",
        ))
        .unwrap();
    // Ann's contact writes to her: into her conversation with it
    crate::xmpp::as_user(&factory, "xmpp.ann", || {
        crate::xmpp::call(
            "org.moqui.chat.XmppServices.store#RosterItem",
            &[
                ("jid", Value::string("friend@b.example")),
                ("name", Value::string("Friend")),
            ],
        )
    });
    remote
        .send(stanza(
            "<message xmlns='jabber:client' type='chat' id='f1' from='friend@b.example/phone' to='xmpp.ann@moqui.local'><body>Hello Ann</body></message>",
        ))
        .unwrap();
    let room = crate::xmpp::as_user(&factory, "xmpp.ann", || {
        crate::xmpp::get(
            &crate::xmpp::call(
                "org.moqui.chat.XmppServices.get#RemoteRoom",
                &[
                    ("localJid", Value::string("xmpp.ann@moqui.local")),
                    ("remoteJid", Value::string("friend@b.example")),
                ],
            ),
            "chatRoomId",
        )
    });
    let timeline = || {
        crate::xmpp::as_user(&factory, "xmpp.ann", || {
            format!(
                "{:?}",
                crate::xmpp::call(
                    "org.moqui.chat.ChatServices.get#Timeline",
                    &[("chatRoomId", Value::string(&room))]
                )
                .get("eventList")
            )
        })
    };
    let deadline = Instant::now() + WAIT;
    while !timeline().contains("Hello Ann") {
        assert!(
            Instant::now() < deadline,
            "the contact's message in Ann's conversation: {}",
            timeline()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(!timeline().contains("Hi\""), "not the stranger's");

    // her answer from the web goes out through the federation bridge, asking for a receipt
    let sent = crate::xmpp::as_user(&factory, "xmpp.ann", || {
        crate::xmpp::get(
            &crate::xmpp::call(
                "org.moqui.chat.ChatServices.send#Message",
                &[
                    ("chatRoomId", Value::string(&room)),
                    ("body", Value::string("<p>Hello Friend</p>")),
                ],
            ),
            "eventSeq",
        )
    });
    let answer = runtime.block_on(next(&mut inbox, |stanza| stanza.name() == "message"));
    assert_eq!(answer.attr("from"), Some("xmpp.ann@moqui.local"));
    assert_eq!(answer.attr("to"), Some("friend@b.example"));
    assert_eq!(
        answer.get_child("body", "jabber:client").map(Element::text).as_deref(),
        Some("Hello Friend")
    );
    assert!(answer.has_child("request", "urn:xmpp:receipts"), "{answer:?}");

    // the remote's receipt marks her delivery
    let id = answer.attr("id").unwrap_or_default().to_string();
    remote
        .send(stanza(&format!(
            "<message xmlns='jabber:client' id='rc1' from='friend@b.example/phone' to='xmpp.ann@moqui.local'><received xmlns='urn:xmpp:receipts' id='{id}'/></message>"
        )))
        .unwrap();
    let receipt = || {
        crate::xmpp::as_user(&factory, "xmpp.ann", || {
            format!(
                "{:?}",
                crate::xmpp::call(
                    "org.moqui.chat.ChatBridgeServices.get#EventDeliveries",
                    &[
                        ("chatRoomId", Value::string(&room)),
                        ("eventSeqList", Value::List(vec![Value::string(&sent)]))
                    ]
                )
            )
        })
    };
    let deadline = Instant::now() + WAIT;
    while !receipt().contains("delivered") {
        assert!(
            Instant::now() < deadline,
            "the receipt on Ann's delivery: {}",
            receipt()
        );
        std::thread::sleep(Duration::from_millis(100));
    }

    // the remote's file: its link (XEP-0066, the body the link) fetched into Ann's conversation
    let files = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let file_address = files.local_addr().unwrap();
    std::thread::spawn(move || {
        use std::io::{Read, Write};
        for stream in files.incoming().take(3) {
            let Ok(mut stream) = stream else { continue };
            let mut request = [0_u8; 2048];
            let _ = stream.read(&mut request);
            let body = "a remote note";
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    let link = format!("http://{file_address}/remote-note.txt");
    remote
        .send(stanza(&format!(
            "<message xmlns='jabber:client' type='chat' id='f2' from='friend@b.example/phone' to='xmpp.ann@moqui.local'><body>{link}</body><x xmlns='jabber:x:oob'><url>{link}</url></x></message>"
        )))
        .unwrap();
    let deadline = Instant::now() + WAIT;
    while !timeline().contains("remote-note.txt") {
        assert!(
            Instant::now() < deadline,
            "the remote's file in Ann's conversation: {}",
            timeline()
        );
        std::thread::sleep(Duration::from_millis(100));
    }

    // her file: put over the XMPP upload route, sent in the conversation, out as a link to its signed URL
    let slot = crate::xmpp::as_user(&factory, "xmpp.ann", || {
        crate::xmpp::call(
            "org.moqui.chat.XmppServices.create#UploadSlot",
            &[
                ("fileName", Value::string("ann-note.txt")),
                ("fileSize", Value::I64(11)),
                ("contentType", Value::string("text/plain")),
            ],
        )
    });
    let path = format!(
        "/xmpp-upload/{}/{}",
        crate::xmpp::get(&slot, "token"),
        crate::xmpp::get(&slot, "urlName")
    );
    {
        use std::io::{Read, Write};
        let mut put = std::net::TcpStream::connect(gate.server.address()).unwrap();
        write!(
            put,
            "PUT {path} HTTP/1.1\r\nHost: moqui.local\r\nContent-Type: text/plain\r\nContent-Length: 11\r\nConnection: close\r\n\r\nhello world"
        )
        .unwrap();
        let mut answer = String::new();
        let _ = put.read_to_string(&mut answer);
        assert!(answer.starts_with("HTTP/1.1 201"), "{answer}");
    }
    crate::xmpp::as_user(&factory, "xmpp.ann", || {
        let attached = crate::xmpp::call(
            "org.moqui.chat.XmppServices.attach#Upload",
            &[
                ("chatRoomId", Value::string(&room)),
                ("url", Value::string(format!("https://moqui.local{path}"))),
            ],
        );
        crate::xmpp::call(
            "org.moqui.chat.ChatServices.send#Message",
            &[
                ("chatRoomId", Value::string(&room)),
                (
                    "chatAttachmentIdList",
                    Value::List(vec![Value::string(crate::xmpp::get(&attached, "chatAttachmentId"))]),
                ),
            ],
        )
    });
    let file = runtime.block_on(next(&mut inbox, |stanza| {
        stanza.name() == "message" && stanza.has_child("x", "jabber:x:oob")
    }));
    let url = file
        .get_child("x", "jabber:x:oob")
        .and_then(|oob| oob.get_child("url", "jabber:x:oob"))
        .map(Element::text)
        .unwrap_or_default();
    assert!(url.contains("/xmpp-upload/") && url.ends_with("/ann-note.txt"), "{url}");
    assert_eq!(file.get_child("body", "jabber:client").map(Element::text), Some(url));

    // a room Ann opens to other servers: the remote joins, hears her, and its message is reflected and kept
    let federated = crate::xmpp::as_user(&factory, "xmpp.ann", || {
        let made = crate::xmpp::call(
            "org.moqui.chat.ChatServices.create#Room",
            &[
                ("roomTypeEnumId", Value::string("CrtPrivate")),
                ("roomName", Value::string("Open room")),
            ],
        );
        let id = crate::xmpp::get(&made, "chatRoomId");
        crate::xmpp::call(
            "org.moqui.chat.ChatServices.update#Room",
            &[
                ("chatRoomId", Value::string(&id)),
                ("federationEnabled", Value::Bool(true)),
            ],
        );
        id
    });
    let room_jid = format!("{}@rooms.moqui.local", moqui_xmpp::jids::room_node(&federated));
    remote
        .send(stanza(&format!(
            "<presence xmlns='jabber:client' from='friend@b.example/phone' to='{room_jid}/Friend'><x xmlns='http://jabber.org/protocol/muc'/></presence>"
        )))
        .unwrap();
    let own = runtime.block_on(next(&mut inbox, |stanza| {
        stanza.name() == "presence" && stanza.attr("from") == Some(&format!("{room_jid}/Friend"))
    }));
    assert!(
        moqui_xmpp::framing::write(&own).contains("code='110'"),
        "{}",
        moqui_xmpp::framing::write(&own)
    );
    runtime.block_on(next(&mut inbox, |stanza| stanza.has_child("subject", "jabber:client")));
    crate::xmpp::as_user(&factory, "xmpp.ann", || {
        crate::xmpp::call(
            "org.moqui.chat.ChatServices.send#Message",
            &[
                ("chatRoomId", Value::string(&federated)),
                ("body", Value::string("<p>Welcome</p>")),
            ],
        )
    });
    let heard = runtime.block_on(next(&mut inbox, |stanza| {
        stanza.attr("type") == Some("groupchat") && stanza.has_child("body", "jabber:client")
    }));
    assert_eq!(heard.attr("from"), Some(format!("{room_jid}/Ann Xmpp").as_str()));
    assert_eq!(
        heard.get_child("body", "jabber:client").map(Element::text).as_deref(),
        Some("Welcome")
    );
    remote
        .send(stanza(&format!(
            "<message xmlns='jabber:client' type='groupchat' id='g1' from='friend@b.example/phone' to='{room_jid}'><body>Thanks</body></message>"
        )))
        .unwrap();
    let reflected = runtime.block_on(next(&mut inbox, |stanza| stanza.attr("id") == Some("g1")));
    assert_eq!(reflected.attr("from"), Some(format!("{room_jid}/Friend").as_str()));
    let room_timeline = || {
        crate::xmpp::as_user(&factory, "xmpp.ann", || {
            format!(
                "{:?}",
                crate::xmpp::call(
                    "org.moqui.chat.ChatServices.get#Timeline",
                    &[("chatRoomId", Value::string(&federated))]
                )
                .get("eventList")
            )
        })
    };
    assert!(room_timeline().contains("Thanks"), "{}", room_timeline());

    // Ann's JMP number (J3): a text from the gateway's outside number reaches the pair room, and her reply goes back
    remote
        .send(stanza(
            "<message xmlns='jabber:client' type='chat' id='j1' from='+15557778888@b.example/phone' to='+15550100002@moqui.local'><body>Are you open?</body></message>",
        ))
        .unwrap();
    let pair = crate::xmpp::as_user(&factory, "xmpp.ann", || {
        crate::xmpp::get(
            &crate::xmpp::call(
                "org.moqui.call.SmsServices.open#PairRoom",
                &[
                    ("fromNumber", Value::string("+15550100002")),
                    ("toNumber", Value::string("+15557778888")),
                ],
            ),
            "chatRoomId",
        )
    });
    let pair_timeline = || {
        crate::xmpp::as_user(&factory, "xmpp.ann", || {
            format!(
                "{:?}",
                crate::xmpp::call(
                    "org.moqui.chat.ChatServices.get#Timeline",
                    &[("chatRoomId", Value::string(&pair))]
                )
                .get("eventList")
            )
        })
    };
    let deadline = Instant::now() + WAIT;
    while !pair_timeline().contains("Are you open?") {
        assert!(
            Instant::now() < deadline,
            "the text in the pair room: {}",
            pair_timeline()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    crate::xmpp::as_user(&factory, "xmpp.ann", || {
        crate::xmpp::call(
            "org.moqui.chat.ChatServices.send#Message",
            &[
                ("chatRoomId", Value::string(&pair)),
                ("body", Value::string("<p>Until six</p>")),
            ],
        )
    });
    let reply = runtime.block_on(next(&mut inbox, |stanza| {
        stanza.attr("to") == Some("+15557778888@b.example")
    }));
    assert_eq!(reply.attr("from"), Some("+15550100002@moqui.local"));
    assert_eq!(
        reply.get_child("body", "jabber:client").map(Element::text).as_deref(),
        Some("Until six")
    );
    assert!(reply.has_child("request", "urn:xmpp:receipts"));

    // a localpart beginning with + is a phone number's (J2e): with no JMP bridge for it, not found, never a user
    remote
        .send(stanza(
            "<message xmlns='jabber:client' type='chat' id='n1' from='+15557778888@b.example/phone' to='+15550100001@moqui.local'><body>Hi</body></message>",
        ))
        .unwrap();
    let not_found = runtime.block_on(next(&mut inbox, |stanza| stanza.attr("id") == Some("n1")));
    assert_eq!(not_found.attr("type"), Some("error"));
    assert!(
        moqui_xmpp::framing::write(&not_found).contains("item-not-found"),
        "{}",
        moqui_xmpp::framing::write(&not_found)
    );

    remote.stop();
    drop(gate);
    moqui_lib::test_budget::assert_within(started);
}

/// A room of Ann's, open to other servers: its JID and its id.
fn open_room(factory: &Arc<moqui_core::context::ExecutionContextFactory>, name: &str) -> (String, String) {
    let id = crate::xmpp::as_user(factory, "xmpp.ann", || {
        let made = crate::xmpp::call(
            "org.moqui.chat.ChatServices.create#Room",
            &[
                ("roomTypeEnumId", Value::string("CrtPrivate")),
                ("roomName", Value::string(name)),
            ],
        );
        let id = crate::xmpp::get(&made, "chatRoomId");
        crate::xmpp::call(
            "org.moqui.chat.ChatServices.update#Room",
            &[
                ("chatRoomId", Value::string(&id)),
                ("federationEnabled", Value::Bool(true)),
            ],
        );
        id
    });
    (format!("{}@rooms.moqui.local", moqui_xmpp::jids::room_node(&id)), id)
}

/// A correction or retraction that waited for its message reaches the occupants of its own room after that message, from
/// that room, whatever stanza is worked when it is applied.
#[test]
fn a_change_that_waited_goes_to_its_own_rooms_occupants() {
    if !crate::common::own_process() {
        return;
    }
    let started = Instant::now();
    let (runtime, gate, remote, mut inbox) = federated("xmpp-s2s-changes");
    let factory = Arc::clone(gate.server.factory());
    let join = |room_jid: &str, nick: &str, inbox: &mut mpsc::UnboundedReceiver<Element>| {
        remote
            .send(stanza(&format!(
                "<presence xmlns='jabber:client' from='friend@b.example/phone' to='{room_jid}/{nick}'><x xmlns='http://jabber.org/protocol/muc'/></presence>"
            )))
            .unwrap();
        runtime.block_on(next(inbox, |stanza| stanza.has_child("subject", "jabber:client")));
    };
    let (room_jid, federated) = open_room(&factory, "Open room");
    join(&room_jid, "Friend", &mut inbox);
    let room_timeline = || {
        crate::xmpp::as_user(&factory, "xmpp.ann", || {
            format!(
                "{:?}",
                crate::xmpp::call(
                    "org.moqui.chat.ChatServices.get#Timeline",
                    &[("chatRoomId", Value::string(&federated))]
                )
                .get("eventList")
            )
        })
    };
    // a retraction that comes before its message waits for it, and is passed on after it
    remote
        .send(stanza(&format!(
            "<message xmlns='jabber:client' type='groupchat' id='g3' from='friend@b.example/phone' to='{room_jid}'><body>Taken back</body><retract xmlns='urn:xmpp:message-retract:1' id='g2'/></message>"
        )))
        .unwrap();
    let is_waiting = || {
        crate::xmpp::as_user(&factory, "xmpp.ann", || {
            factory
                .entity()
                .unwrap()
                .find("moqui.chat.ChatBridgeInbound")
                .unwrap()
                .eq("statusId", Value::string("CbiWaiting"))
                .disable_authz()
                .count()
                .unwrap()
                > 0
        })
    };
    let deadline = Instant::now() + WAIT;
    while !is_waiting() {
        assert!(Instant::now() < deadline, "the retraction waits");
        std::thread::sleep(Duration::from_millis(50));
    }
    remote
        .send(stanza(&format!(
            "<message xmlns='jabber:client' type='groupchat' id='g2' from='friend@b.example/phone' to='{room_jid}'><body>Too soon</body></message>"
        )))
        .unwrap();
    let passed_on = runtime.block_on(next(&mut inbox, |stanza| {
        matches!(stanza.attr("id"), Some("g2" | "g3")) && stanza.attr("type") == Some("groupchat")
    }));
    assert_eq!(passed_on.attr("id"), Some("g2"), "its message first");
    let is_retraction = |stanza: &Element, of: &str| {
        stanza.attr("from") == Some(&format!("{room_jid}/Friend"))
            && stanza
                .get_child("retract", "urn:xmpp:message-retract:1")
                .and_then(|it| it.attr("id"))
                == Some(of)
    };
    let passed_on = runtime.block_on(next(&mut inbox, |stanza| stanza.attr("id") == Some("g3")));
    assert!(is_retraction(&passed_on, "g2"), "{passed_on:?}");
    assert!(!room_timeline().contains("Too soon"), "{}", room_timeline());
    // and so is one applied by later work, as when its message's files were fetched first
    remote
        .send(stanza(&format!(
            "<message xmlns='jabber:client' type='groupchat' id='g5' from='friend@b.example/phone' to='{room_jid}'><body>Taken back</body><retract xmlns='urn:xmpp:message-retract:1' id='g4'/></message>"
        )))
        .unwrap();
    let deadline = Instant::now() + WAIT;
    while !is_waiting() {
        assert!(Instant::now() < deadline, "the retraction waits");
        std::thread::sleep(Duration::from_millis(50));
    }
    // a message of the friend's in a room, as one whose files are here now
    let store_message = |room_jid: &str, id: &str, status_id: &str| {
        crate::xmpp::as_user(&factory, "xmpp.ann", || {
            let facade = factory.entity().unwrap();
            let _authz = moqui_core::context::ExecutionContext::with_current(|ec| ec.disable_authz());
            let mut batch = facade.make_value("moqui.chat.ChatBridgeInbound").unwrap();
            for (name, value) in [
                ("chatBridgeId", "XMPP_FEDERATION"),
                ("transactionId", id),
                ("statusId", status_id),
                ("outcomesJson", "{}"),
            ] {
                batch.set(name, Value::string(value));
            }
            batch.set("receivedDate", Value::I64(1_000));
            batch.set(
                "batchJson",
                Value::string(format!(
                    r#"[{{"itemId":"m","type":"message","externalRoomId":"{room_jid}","externalEventId":"{id}","externalUserId":"friend@b.example","displayName":"Friend","text":"A photo"}}]"#
                )),
            );
            batch.create(&facade).unwrap();
        });
    };
    store_message(&room_jid, "g4", "CbiReceived");
    crate::xmpp::as_user(&factory, "xmpp.ann", || {
        crate::xmpp::call("org.moqui.chat.ChatBridgeServices.process#PendingInbound", &[])
    });
    let passed_on = runtime.block_on(next(&mut inbox, |stanza| stanza.attr("id") == Some("g5")));
    assert!(is_retraction(&passed_on, "g4"), "{passed_on:?}");
    assert!(!room_timeline().contains("A photo"), "{}", room_timeline());

    // what waits is of every room: a change of one room that is applied while a stanza of another is worked goes to its
    // own room's occupants, from that room, and neither room's hear anything of the other's
    let (other_jid, _) = open_room(&factory, "Second open room");
    join(&other_jid, "Pal", &mut inbox);
    let say = |room_jid: &str, id: &str, change: &str| {
        remote
            .send(stanza(&format!(
                "<message xmlns='jabber:client' type='groupchat' id='{id}' from='friend@b.example/phone' to='{room_jid}'><body>Text {id}</body>{change}</message>"
            )))
            .unwrap();
    };
    let retract = |id: &str| format!("<retract xmlns='urn:xmpp:message-retract:1' id='{id}'/>");
    let waits = || {
        let deadline = Instant::now() + WAIT;
        while !is_waiting() {
            assert!(Instant::now() < deadline, "the change waits");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let mut heard = Vec::new();
    let mut hear = |count: usize| {
        for _ in 0..count {
            let copy = runtime.block_on(next(&mut inbox, |stanza| stanza.attr("type") == Some("groupchat")));
            let of = |name: &str| copy.attr(name).unwrap_or_default().to_string();
            heard.push((of("id"), of("from")));
        }
    };
    // a message of the first room is worked, a change of the second is applied
    say(&other_jid, "h2", &retract("h1"));
    waits();
    store_message(&other_jid, "h1", "CbiWaiting");
    say(&room_jid, "g6", "");
    hear(2);
    // the other way round
    say(&room_jid, "g8", &retract("g7"));
    waits();
    store_message(&room_jid, "g7", "CbiWaiting");
    say(&other_jid, "h3", "");
    hear(2);
    // and while the stanza that is worked is itself a change
    say(&room_jid, "g10", &retract("g9"));
    waits();
    store_message(&room_jid, "g9", "CbiWaiting");
    say(
        &other_jid,
        "h4",
        "<replace xmlns='urn:xmpp:message-correct:0' id='h3'/>",
    );
    hear(2);
    say(&room_jid, "g11", "");
    hear(1);
    heard.sort();
    let (first, second) = (format!("{room_jid}/Friend"), format!("{other_jid}/Pal"));
    let expected: Vec<(String, String)> = [
        ("g10", &first),
        ("g11", &first),
        ("g6", &first),
        ("g8", &first),
        ("h2", &second),
        ("h3", &second),
        ("h4", &second),
    ]
    .map(|(id, from)| (id.to_string(), from.clone()))
    .to_vec();
    assert_eq!(heard, expected);

    remote.stop();
    drop(gate);
    moqui_lib::test_budget::assert_within(started);
}

/// The first conversations of several users with other servers at once, on a node where nothing has made the federation
/// bridge yet (no s2s port, so its start does not make it first): each conversation is made, and so is the one bridge.
/// Each first conversation made the bridge in its caller's transaction, and all but one failed at commit on its key: on the
/// receiving side that dropped a contact's first message (the federation test above, under the full suite's load).
#[test]
fn first_conversations_at_once_make_one_federation_bridge() {
    if !crate::common::own_process() {
        return;
    }
    const USERS: usize = 6;
    let users: String = (0..USERS)
        .map(|n| format!(r#"<moqui.security.UserAccount userId="XMPP_FIRST_{n}" username="xmpp.first{n}" userFullName="First {n}"/>"#))
        .collect();
    let data = format!(r#"<entity-facade-xml type="seed">{users}</entity-facade-xml>"#);
    let gate = crate::common::start_with_conf_files(
        "xmpp-first-bridge",
        Some(&data),
        r#"<xmpp-server port="" tls-port=""/>"#,
        &[
            ("moqui_conf__xmpp_server__enabled", "true"),
            ("moqui_conf__xmpp_server__domain", "moqui.local"),
        ],
        &[],
    );
    let factory = Arc::clone(gate.server.factory());
    let start = Arc::new(std::sync::Barrier::new(USERS));
    let threads: Vec<_> = (0..USERS)
        .map(|n| {
            let factory = Arc::clone(&factory);
            let start = Arc::clone(&start);
            std::thread::spawn(move || {
                crate::xmpp::as_user(&factory, &format!("xmpp.first{n}"), || {
                    let parameters = [
                        (
                            "localJid".to_string(),
                            Value::string(format!("xmpp.first{n}@moqui.local")),
                        ),
                        ("remoteJid".to_string(), Value::string(format!("friend{n}@b.example"))),
                    ]
                    .into_iter()
                    .collect();
                    start.wait();
                    let out = moqui_core::service::sync("org.moqui.chat.XmppServices.get#RemoteRoom", &parameters);
                    let errors = moqui_core::context::ExecutionContext::with_current(|ec| {
                        let mut message = ec.message();
                        let errors = message.errors().to_vec();
                        message.clear_errors();
                        errors
                    })
                    .unwrap_or_default();
                    match out {
                        Ok(out) if errors.is_empty() => Ok(crate::xmpp::get(&out, "chatRoomId")),
                        Ok(_) => Err(format!("{errors:?}")),
                        Err(err) => Err(err.to_string()),
                    }
                })
            })
        })
        .collect();
    let rooms: Vec<Result<String, String>> = threads.into_iter().map(|thread| thread.join().unwrap()).collect();
    assert!(
        rooms.iter().all(|room| room.as_ref().is_ok_and(|id| !id.is_empty())),
        "each first conversation made: {rooms:?}"
    );
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    let bridge = factory
        .entity()
        .unwrap()
        .find("moqui.chat.ChatBridge")
        .unwrap()
        .eq("chatBridgeId", Value::string("XMPP_FEDERATION"))
        .one()
        .unwrap();
    assert!(bridge.is_some(), "the federation bridge");
}

/// Wait for the competing transaction to reach the row held by this transaction. Checking the
/// blocker lets the test force both lock orders without relying on scheduling or fixed sleeps.
fn wait_for_contender(facade: &moqui_core::entity::EntityFacade) {
    let until = Instant::now() + crate::xmpp::WAIT;
    loop {
        let waiting = moqui_core::entity::info::run_sql(
            facade,
            "transactional",
            "SELECT 1 FROM pg_locks WHERE NOT granted AND pg_backend_pid() = ANY(pg_blocking_pids(pid))",
            1,
        )
        .unwrap();
        if !waiting.records.is_empty() {
            return;
        }
        assert!(Instant::now() < until, "no transaction waited for our row");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Two callers see the same new pair, and another pair is opened while its first sender is joining.
/// Neither a cached miss nor a foreign-key check should make a second room or lose a message.
#[test]
fn opening_remote_rooms_while_a_first_message_arrives() {
    if !crate::common::own_process() {
        return;
    }
    const LOCAL: &str = "xmpp.ann@moqui.local";
    const FRIEND: &str = "friend@b.example";
    let gate = crate::common::start_with_conf_files(
        "xmpp-opening",
        Some(DATA),
        r#"<xmpp-server port="" tls-port=""/>"#,
        &[
            ("moqui_conf__xmpp_server__enabled", "true"),
            ("moqui_conf__xmpp_server__domain", "moqui.local"),
        ],
        &[],
    );
    let factory = gate.server.factory();
    let facade = factory.entity().unwrap();
    let tx = facade.transactions_for("moqui.chat.ChatRoom").unwrap();
    let open = |jid: &str| {
        crate::xmpp::get(
            &crate::xmpp::call(
                "org.moqui.chat.XmppServices.get#RemoteRoom",
                &[("localJid", Value::string(LOCAL)), ("remoteJid", Value::string(jid))],
            ),
            "chatRoomId",
        )
    };
    crate::xmpp::as_user(factory, "xmpp.ann", || {
        use moqui_core::transaction::TransactionAttribute;
        // The first creator holds the account row. The second must read the mapping again after
        // the first commits, even if its transaction already read an empty list.
        let (first, second) = std::thread::scope(|scope| {
            let (room, other) = tx
                .run(TransactionAttribute::Cache, None, || {
                    let room = open(FRIEND);
                    let other = scope.spawn(|| crate::xmpp::as_user(factory, "xmpp.ann", || open(FRIEND)));
                    wait_for_contender(&facade);
                    Ok((room, other))
                })
                .unwrap();
            (room, other.join().unwrap())
        });
        assert!(!first.is_empty());
        assert_eq!(first, second, "the same XMPP pair must share a room");

        // Ingest of a first sender locks the bridge before recording Ann's chat change. While
        // that waits, opening another conversation must be able to reference the same bridge.
        let received = std::thread::scope(|scope| {
            let incoming = tx
                .run(TransactionAttribute::Cache, None, || {
                    let state = facade
                        .find("moqui.chat.ChatUserState")?
                        .eq("userId", Value::string("XMPP_ANN"))
                        .for_update(true)
                        .one()?;
                    assert!(state.is_some());
                    let incoming = scope.spawn(|| {
                        let context = factory.new_context();
                        let _entered = context.enter();
                        let _authz = context.disable_authz();
                        let params = [
                            ("domain", "b.example"),
                            ("from", FRIEND),
                            ("to", LOCAL),
                            ("username", "xmpp.ann"),
                            ("stanza", "message"),
                            ("type", "chat"),
                            ("body", "First message"),
                            ("id", "first"),
                        ]
                        .into_iter()
                        .map(|(key, value)| (key.to_string(), Value::string(value)))
                        .collect();
                        moqui_core::service::sync("org.moqui.chat.XmppServices.receive#RemoteStanza", &params).unwrap()
                    });
                    wait_for_contender(&facade);
                    let another = open("another@b.example");
                    assert!(!another.is_empty() && another != first);
                    Ok(incoming)
                })
                .unwrap();
            incoming.join().unwrap()
        });
        assert_eq!(crate::xmpp::get(&received, "outcome"), "accepted", "{received:?}");
        assert_eq!(crate::xmpp::get(&received, "chatRoomId"), first);
        let timeline = crate::xmpp::call(
            "org.moqui.chat.ChatServices.get#Timeline",
            &[("chatRoomId", Value::string(&first))],
        );
        assert!(
            format!("{:?}", timeline.get("eventList")).contains("First message"),
            "{timeline:?}"
        );
    });
}
