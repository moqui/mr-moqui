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

//! XMPP federation behind an edge node (plans/archive/JMP-Chat.md J4): the local node (`xmpp-server@s2s-through-edge`) has no
//! streams of its own; the edge node (`front_edge`, `edge@xmpp-s2s-port`) serves its domain, `moqui.local`, by its
//! pairing's Configure, and a remote server, `b.example` (built of `moqui_xmpp::s2s` as in `xmpp_s2s.rs`), federates
//! with it by dialback both ways.
//!
//! A contact's message to Ann goes up the queue (`xmppIn`) into her conversation, and her answer down (`xmppOut`) to the
//! remote. With the link cut an iq to her is answered `recipient-unavailable` by the edge node, and a message waits on
//! the edge node and arrives once when the link is back. Once the local node's JIDs are replicated, a message to a user
//! it does not have is not found at the edge node.

#![cfg(all(unix, feature = "edge", feature = "xmpp", feature = "embedded-postgres"))]

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use moqui_core::edge::LinkState;
use moqui_host::edge_link::{local_web, Backoff, Dialer, LocalConfig};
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
use tokio::sync::{mpsc, watch};

use crate::edge_web::{authority, down, issue, pair_node, wait_status, wait_until};

const WAIT: Duration = Duration::from_secs(10);
const NODE: &str = "local-s2s";

const DATA: &str = r#"<entity-facade-xml type="seed">
    <moqui.security.UserAccount userId="EDGE_S2S_ANN" username="edge.s2s.ann" userFullName="Ann Federated"/>
    <moqui.security.UserGroupMember userGroupId="BASIC_COMMS_USERS" userId="EDGE_S2S_ANN" fromDate="0"/>
</entity-facade-xml>"#;

fn testdata(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../moqui-xmpp/src/s2s/testdata")
        .join(name)
}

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

struct Inbox(mpsc::UnboundedSender<Element>);

impl Router for Inbox {
    fn route(&self, _domain: &str, stanza: Element, _place: Place) {
        let _ = self.0.send(stanza);
    }
}

/// The remote finds `moqui.local` at the edge node's s2s port, as DNS would name it.
struct EdgeAt(SocketAddr);

impl Resolver for EdgeAt {
    fn srv<'a>(
        &'a self,
        name: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Vec<Srv>, String>> + Send + 'a>> {
        let address = self.0;
        Box::pin(async move {
            Ok(if name.ends_with(".moqui.local") {
                vec![Srv {
                    priority: 0,
                    weight: 0,
                    port: address.port(),
                    target: address.ip().to_string(),
                }]
            } else {
                Vec::new()
            })
        })
    }
}

/// The next stanza to the remote that `wanted` takes, within `limit`; none past it.
async fn next_within(
    inbox: &mut mpsc::UnboundedReceiver<Element>,
    limit: Duration,
    wanted: impl Fn(&Element) -> bool,
) -> Option<Element> {
    let deadline = tokio::time::Instant::now() + limit;
    loop {
        let stanza = tokio::time::timeout_at(deadline, inbox.recv()).await.ok()??;
        if wanted(&stanza) {
            return Some(stanza);
        }
    }
}

fn stanza(xml: &str) -> Element {
    xml.parse().unwrap()
}

fn error_condition(stanza: &Element) -> String {
    moqui_xmpp::framing::write(stanza)
}

#[test]
fn a_local_node_federates_through_its_edge_node_which_keeps_what_waits_and_refuses_whom_it_blocks() {
    if !crate::common::own_process() {
        return;
    }
    // the servers' template is made once for all the tests, so its time is not this one's
    crate::common::build_missing_template();
    let started = Instant::now();
    let authority = authority();
    let (edge_cert, edge_key) = issue(&authority, &["localhost", "moqui.local"]);
    let ca_file = testdata("ca.pem").to_string_lossy().into_owned();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let remote_listener = rt.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
    let remote_address = remote_listener.local_addr().unwrap();
    let hosts = format!("b.example={remote_address}");

    // the local node: its XMPP server for moqui.local, federating through its edge node, no client or s2s port
    let local = crate::common::start_with_conf_files(
        "edge-s2s-local",
        Some(DATA),
        r#"<xmpp-server port="" tls-port=""/>"#,
        &[
            ("moqui_conf__xmpp_server__enabled", "true"),
            ("moqui_conf__xmpp_server__domain", "moqui.local"),
            ("moqui_conf__xmpp_server__s2s_enabled", "true"),
            ("moqui_conf__xmpp_server__s2s_through_edge", "true"),
            // the edge node's streams read these too: the remote's place and CA, and a test's internal addresses
            ("moqui_conf__xmpp_server__s2s_allow_internal", "true"),
            ("moqui_conf__xmpp_server__s2s_ca_file", &ca_file),
            ("moqui_conf__xmpp_server__s2s_hosts", &hosts),
            (
                "moqui_conf__xmpp_server__dialback_secret",
                "the edge node's dialback secret",
            ),
        ],
        &[],
    );
    assert!(
        local.server.xmpp_s2s_address().is_none(),
        "the local node opened an s2s port"
    );
    let edge_port = crate::common::free_port();
    let s2s_port = crate::common::free_port();
    let (edge_port_text, s2s_port_text) = (edge_port.to_string(), s2s_port.to_string());
    let edge = crate::common::start_second_with(
        "edge-s2s-edge",
        "",
        &[
            ("moqui_conf__instance__node_role", "front_edge"),
            (
                "moqui_conf__webapp_list__webapp__WEBROOT__https_listen_port",
                &edge_port_text,
            ),
            ("moqui_conf__webapp_list__webapp__WEBROOT__https_listen_enabled", "true"),
            ("moqui_conf__edge__xmpp_s2s_port", &s2s_port_text),
            ("moqui_conf__edge__xmpp_s2s_host", "127.0.0.1"),
        ],
        &[("cert/default.crt", &edge_cert), ("cert/default.key", &edge_key)],
    );
    let edge_s2s = SocketAddr::from(([127, 0, 0, 1], s2s_port));

    // the remote, b.example, trusting only the test CA: the edge node's streams go by dialback
    let (tx, mut inbox) = mpsc::unbounded_channel();
    let remote = {
        let _entered = rt.enter();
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
            Arc::new(EdgeAt(edge_s2s)),
            connector,
        )
        .unwrap()
    };
    let accepting = Arc::clone(&remote);
    rt.spawn(async move {
        while let Ok((stream, peer)) = remote_listener.accept().await {
            tokio::spawn(moqui_xmpp::s2s::stream::accept(
                Arc::clone(&accepting),
                stream,
                peer,
                false,
            ));
        }
    });

    // pairing, its Configure's XMPP domain, and the link
    let url = format!("https://localhost:{edge_port}");
    let paired = pair_node(&rt, &edge, &url, NODE, &authority.root);
    {
        let factory = edge.server.factory();
        let context = factory.new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        let facade = factory.entity().unwrap();
        let mut client = facade
            .find("moqui.edge.EdgeClient")
            .unwrap()
            .eq("pairedNodeId", Value::string(NODE))
            .one()
            .unwrap()
            .expect("the pairing");
        client.set("setupJson", Value::string(r#"{"xmppDomain":"moqui.local"}"#));
        client.update(&facade).unwrap();
    }
    // a host added loads the host table again, with the pairing's domain (as the wizard's Apply does)
    crate::edge_web::call(
        &edge,
        "add#EdgeHost",
        &[("hostName", "moqui.local"), ("pairedNodeId", NODE)],
    )
    .unwrap();
    let mut config = LocalConfig::new(&url, &paired.key, &paired.pin, NODE);
    config.backoff = Backoff {
        first: Duration::from_millis(100),
        max: Duration::from_millis(500),
    };
    config.connect_timeout = Duration::from_secs(3);
    config.web = local_web(local.server.factory());
    let (_shutdown, shutdown) = watch::channel(false);
    let start = |config: &LocalConfig| {
        let dialer = Dialer::start(config.clone(), rt.handle(), shutdown.clone(), None).unwrap();
        wait_status(&dialer, WAIT, "link up", |status| status.state == LinkState::Linked);
        wait_until(WAIT, "the down connection", || down(&edge, NODE));
        dialer
    };
    let mut dialer = start(&config);

    // the edge node serves moqui.local once its streams read the pairing's domain: the remote's ping is answered
    let deadline = Instant::now() + WAIT;
    let mut ping = 0;
    loop {
        ping += 1;
        let id = format!("p{ping}");
        let _ = remote.send(stanza(&format!(
            "<iq xmlns='jabber:client' type='get' id='{id}' from='b.example' to='moqui.local'><ping xmlns='urn:xmpp:ping'/></iq>"
        )));
        let answer = rt.block_on(next_within(&mut inbox, Duration::from_millis(1500), |stanza| {
            stanza.attr("id") == Some(id.as_str())
        }));
        if answer.is_some_and(|answer| answer.attr("type") == Some("result")) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the edge node did not answer for moqui.local"
        );
    }

    // Ann's contact writes to her: up the queue into her conversation
    let factory = Arc::clone(local.server.factory());
    crate::xmpp::as_user(&factory, "edge.s2s.ann", || {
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
            "<message xmlns='jabber:client' type='chat' id='f1' from='friend@b.example/phone' to='edge.s2s.ann@moqui.local'><body>Hello through the edge</body></message>",
        ))
        .unwrap();
    let room = crate::xmpp::as_user(&factory, "edge.s2s.ann", || {
        crate::xmpp::get(
            &crate::xmpp::call(
                "org.moqui.chat.XmppServices.get#RemoteRoom",
                &[
                    ("localJid", Value::string("edge.s2s.ann@moqui.local")),
                    ("remoteJid", Value::string("friend@b.example")),
                ],
            ),
            "chatRoomId",
        )
    });
    let timeline = || {
        crate::xmpp::as_user(&factory, "edge.s2s.ann", || {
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
    wait_until(WAIT, "the contact's message in Ann's conversation", || {
        timeline().contains("Hello through the edge")
    });

    // her answer goes down the queue and out on the edge node's streams
    crate::xmpp::as_user(&factory, "edge.s2s.ann", || {
        crate::xmpp::call(
            "org.moqui.chat.ChatServices.send#Message",
            &[
                ("chatRoomId", Value::string(&room)),
                ("body", Value::string("<p>Got it</p>")),
            ],
        )
    });
    let answer = rt
        .block_on(next_within(&mut inbox, WAIT, |stanza| {
            stanza.name() == "message" && stanza.attr("to") == Some("friend@b.example")
        }))
        .expect("Ann's answer at the remote");
    assert_eq!(answer.attr("from"), Some("edge.s2s.ann@moqui.local"));
    assert_eq!(
        answer.get_child("body", "jabber:client").map(Element::text).as_deref(),
        Some("Got it")
    );

    // the link cut: an iq to Ann is refused for now, and a message waits on the edge node
    dialer.stop();
    drop(dialer);
    wait_until(WAIT, "the down connection gone", || !down(&edge, NODE));
    remote
        .send(stanza(
            "<iq xmlns='jabber:client' type='get' id='u1' from='friend@b.example/phone' to='edge.s2s.ann@moqui.local'><ping xmlns='urn:xmpp:ping'/></iq>",
        ))
        .unwrap();
    let away = rt
        .block_on(next_within(&mut inbox, WAIT, |stanza| stanza.attr("id") == Some("u1")))
        .expect("the iq's answer");
    assert!(
        error_condition(&away).contains("recipient-unavailable"),
        "{}",
        error_condition(&away)
    );
    remote
        .send(stanza(
            "<message xmlns='jabber:client' type='chat' id='f2' from='friend@b.example/phone' to='edge.s2s.ann@moqui.local'><body>While you were away</body></message>",
        ))
        .unwrap();
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        !timeline().contains("While you were away"),
        "it arrived with the link cut"
    );
    dialer = start(&config);
    wait_until(WAIT, "the waiting message once the link is back", || {
        timeline().contains("While you were away")
    });
    // once: as often in the timeline as the first message, which came once
    let now = timeline();
    assert_eq!(
        now.matches("While you were away").count(),
        now.matches("Hello through the edge").count(),
        "the waiting message arrived once: {now}"
    );

    // once the local node's JIDs are replicated, a room it does not have is not found at the edge node
    let edge_facade = edge.server.factory().entity().unwrap();
    wait_until(WAIT, "the local node's JIDs replicated whole", || {
        let context = edge.server.factory().new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        moqui_core::edge::replica::cursors(&edge_facade, Some(NODE))
            .unwrap_or_default()
            .iter()
            .any(|cursor| cursor.set_name == "xmppJids" && cursor.snapshot_date.is_some())
    });
    remote
        .send(stanza(
            "<message xmlns='jabber:client' type='chat' id='n1' from='friend@b.example/phone' to='nowhere@rooms.moqui.local'><body>Hi</body></message>",
        ))
        .unwrap();
    let not_found = rt
        .block_on(next_within(&mut inbox, WAIT, |stanza| stanza.attr("id") == Some("n1")))
        .expect("the edge node's answer");
    assert!(
        error_condition(&not_found).contains("item-not-found"),
        "{}",
        error_condition(&not_found)
    );

    // the local node's administrator blocks the server: the edge node, told of it, refuses it for that node's domain
    {
        let facade = local.server.factory().entity().unwrap();
        let context = local.server.factory().new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        let mut blocked = facade.make_value("moqui.xmpp.XmppRemoteDomain").unwrap();
        blocked.set("remoteDomain", Value::string("b.example"));
        blocked.set("blockedDate", Value::I64(moqui_core::user::now_millis()));
        blocked.create(&facade).unwrap();
    }
    let deadline = Instant::now() + WAIT;
    let mut sent = 0;
    loop {
        sent += 1;
        let id = format!("k{sent}");
        remote
            .send(stanza(&format!(
                "<message xmlns='jabber:client' type='chat' id='{id}' from='friend@b.example/phone' to='edge.s2s.ann@moqui.local'><body>Still there?</body></message>"
            )))
            .unwrap();
        let returned = rt.block_on(next_within(&mut inbox, Duration::from_millis(500), |stanza| {
            stanza.attr("id") == Some(id.as_str())
        }));
        if let Some(returned) = returned {
            assert_eq!(returned.attr("type"), Some("error"));
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the edge node still takes the blocked server's messages"
        );
    }

    dialer.stop();
    remote.stop();
    drop(edge);
    drop(local);
    moqui_lib::test_budget::assert_within(started);
}
