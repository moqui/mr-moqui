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

//! Web access through an edge node (plans/archive/Edge-Node.md §5.3, E2). Both ends are real servers in the test's own
//! process: the local node starts first, with its HTTPS listener on a certificate for `pass.localhost`, an SSH server
//! and web protection that denies 203.0.113.0/24; then the edge node (`moqui_conf__instance__node_role=front_edge`, set only after the local node
//! has read its properties) with a certificate for `term.localhost` and an SSH tunnel port. The local node's link is
//! its dialer driven with an explicit `LocalConfig` that serves the local server's own app (`local_web`), so the
//! edge node's hook is the one the services reach.
//!
//! Through the edge node, in terminate mode (`term.localhost`) and passthrough mode (`pass.localhost`): an app page, a
//! `/notws` WebSocket (by HTTP/1.1 upgrade and by HTTP/2 extended CONNECT), a DAV PROPFIND and git's smart HTTP; in
//! terminate mode the local node's web protection and its visit see the client the edge node believed. With the link
//! down: the offline page, and passthrough refused. A PROXY header on the local node's own sockets is refused. The SSH
//! tunnel port reaches the local node's SSH server.

#![cfg(all(unix, feature = "edge", feature = "ssh", feature = "embedded-postgres"))]

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use moqui_core::edge::{LinkState, LinkStatus};
use moqui_host::edge_link::{local_web, pair, Backoff, Dialer, LocalConfig, PairConfig};
use moqui_lib::object::{to_plain_string, Value};
use rustls::pki_types::CertificateDer;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::sync::watch;

use crate::common::Gate;

const SERVICES: &str = "org.moqui.edge.EdgeServices";
const TERM: &str = "term.localhost";
const PASS: &str = "pass.localhost";

/// The local node's web protection: on, with one range denied, so a client the edge node names is seen to be refused.
const LOCAL_CONF: &str = r#"<webapp-list><webapp name="webroot"><web-protection enabled="true">
    <client-rule name="edge-test" action="deny" cidr="203.0.113.0/24"/>
</web-protection></webapp></webapp-list>
<terminal remote="true"/>"#;
/// The edge node believes X-Forwarded-For from loopback, so the test can play clients at other addresses.
const EDGE_CONF: &str = r#"<webapp-list><webapp name="webroot" client-ip-header="X-Forwarded-For" trusted-proxies="127.0.0.1"/></webapp-list>"#;

/// A test certificate authority, and certificates (PEM) it signed.
pub(crate) struct Authority {
    pub(crate) root: CertificateDer<'static>,
    issuer: rcgen::Issuer<'static, rcgen::KeyPair>,
}

fn pem(label: &str, der: &[u8]) -> String {
    let text = base64::engine::general_purpose::STANDARD.encode(der);
    let lines: Vec<&str> = text
        .as_bytes()
        .chunks(64)
        .map(|line| std::str::from_utf8(line).unwrap())
        .collect();
    format!("-----BEGIN {label}-----\n{}\n-----END {label}-----\n", lines.join("\n"))
}

pub(crate) fn authority() -> Authority {
    let key = rcgen::KeyPair::generate().unwrap();
    let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
    params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    let mut name = rcgen::DistinguishedName::new();
    name.push(rcgen::DnType::CommonName, "Edge Web Test CA");
    params.distinguished_name = name;
    let root = params.self_signed(&key).unwrap().der().clone();
    Authority {
        root,
        issuer: rcgen::Issuer::new(params, key),
    }
}

/// A certificate and key (PEM) for `names`.
pub(crate) fn issue(authority: &Authority, names: &[&str]) -> (String, String) {
    let key = rcgen::KeyPair::generate().unwrap();
    let names: Vec<String> = names.iter().map(|name| (*name).to_string()).collect();
    let cert = rcgen::CertificateParams::new(names)
        .unwrap()
        .signed_by(&key, &authority.issuer)
        .unwrap();
    (pem("CERTIFICATE", cert.der()), pem("PRIVATE KEY", &key.serialize_der()))
}

/// An EdgeServices service on the edge node, as an administrator.
pub(crate) fn call(
    gate: &Gate,
    verb_noun: &str,
    parameters: &[(&str, &str)],
) -> Result<BTreeMap<String, Value>, String> {
    let factory = gate.server.factory();
    let context = factory.new_context();
    let _entered = context.enter();
    moqui_core::user::internal_login_user("john.doe").unwrap();
    let _authz = context.disable_authz();
    let parameters: BTreeMap<String, Value> = parameters
        .iter()
        .map(|(name, value)| ((*name).to_string(), Value::string(*value)))
        .collect();
    let out =
        moqui_core::service::sync(&format!("{SERVICES}.{verb_noun}"), &parameters).map_err(|err| err.to_string())?;
    let errors =
        moqui_core::context::ExecutionContext::with_current(|ec| ec.message().errors().to_vec()).unwrap_or_default();
    if errors.is_empty() {
        Ok(out)
    } else {
        Err(format!("{errors:?}"))
    }
}

/// Pair `node` with the edge node: its key and the edge node's pin.
pub(crate) fn pair_node(
    rt: &tokio::runtime::Runtime,
    edge: &Gate,
    url: &str,
    node: &str,
    root: &CertificateDer<'static>,
) -> moqui_host::edge_link::Paired {
    // made for the node, so it pairs it again under its id with a new key too (SEC-CLU-82)
    let code = to_plain_string(&call(edge, "create#PairingCode", &[("pairedNodeId", node)]).unwrap()["code"]);
    let mut config = PairConfig::new(url, &code, node);
    config.trust_root = Some(root.clone());
    config.connect_timeout = Duration::from_secs(5);
    rt.block_on(pair(&config)).unwrap()
}

/// Whether the edge node has `node`'s down connection.
pub(crate) fn down(edge: &Gate, node: &str) -> bool {
    let out = call(edge, "get#EdgeClients", &[]).unwrap();
    let Some(Value::List(list)) = out.get("clientList") else {
        panic!("clientList: {out:?}")
    };
    list.iter().any(|row| {
        let Value::Map(row) = row else { return false };
        to_plain_string(&row["pairedNodeId"]) == node && row["down"] == Value::Bool(true)
    })
}

pub(crate) fn wait_until(limit: Duration, what: &str, check: impl Fn() -> bool) {
    let started = Instant::now();
    while !check() {
        assert!(started.elapsed() < limit, "{what}");
        std::thread::sleep(Duration::from_millis(25));
    }
}

pub(crate) fn wait_status(dialer: &Dialer, limit: Duration, what: &str, check: impl Fn(&LinkStatus) -> bool) {
    let started = Instant::now();
    loop {
        let status = dialer.status();
        if check(&status) {
            return;
        }
        assert!(started.elapsed() < limit, "{what}: still {status:?}");
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn client_config(root: &CertificateDer<'static>) -> Arc<rustls::ClientConfig> {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(root.clone()).unwrap();
    let mut config =
        rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Arc::new(config)
}

type Tls = tokio_rustls::client::TlsStream<tokio::net::TcpStream>;

/// A browser's TLS connection to `port` for `host`, checked against the test authority.
async fn browser(tls: &Arc<rustls::ClientConfig>, port: u16, host: &str) -> std::io::Result<Tls> {
    let tcp = tokio::net::TcpStream::connect(("127.0.0.1", port)).await?;
    let name = rustls::pki_types::ServerName::try_from(host.to_string()).unwrap();
    tokio_rustls::TlsConnector::from(Arc::clone(tls))
        .connect(name, tcp)
        .await
}

/// One request on a new connection: the status, the head, and the body.
fn https(
    rt: &tokio::runtime::Runtime,
    tls: &Arc<rustls::ClientConfig>,
    port: u16,
    host: &str,
    request: &str,
) -> (u16, String, String) {
    rt.block_on(async {
        let mut stream = browser(tls, port, host).await.unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut answer = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(10), stream.read_to_end(&mut answer)).await;
        let answer = String::from_utf8_lossy(&answer).into_owned();
        let (head, body) = answer.split_once("\r\n\r\n").unwrap_or((&answer, ""));
        let status = head
            .split_whitespace()
            .nth(1)
            .and_then(|code| code.parse().ok())
            .unwrap_or(0);
        (status, head.to_string(), body.to_string())
    })
}

fn request(method: &str, path: &str, host: &str, headers: &[(&str, &str)]) -> String {
    let mut text = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n");
    for (name, value) in headers {
        text.push_str(&format!("{name}: {value}\r\n"));
    }
    text.push_str("\r\n");
    text
}

/// Open `/notws` with a login key over `port` for `host`, then trade a ping for a pong: the head of the 101 answer.
fn websocket(
    rt: &tokio::runtime::Runtime,
    tls: &Arc<rustls::ClientConfig>,
    port: u16,
    host: &str,
    key: &str,
) -> String {
    rt.block_on(async {
        let mut stream = browser(tls, port, host).await.unwrap();
        let upgrade = format!(
            "GET /notws HTTP/1.1\r\nHost: {host}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\
             Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nlogin_key: {key}\r\n\r\n"
        );
        stream.write_all(upgrade.as_bytes()).await.unwrap();
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            let byte = tokio::time::timeout(Duration::from_secs(10), stream.read_u8())
                .await
                .expect("the upgrade's answer")
                .expect("the upgrade's answer");
            head.push(byte);
        }
        let head = String::from_utf8_lossy(&head).into_owned();
        if !head.starts_with("HTTP/1.1 101") {
            return head;
        }
        // a masked ping with "edge" (RFC 6455 §5.2)
        let mask = [1_u8, 2, 3, 4];
        let mut frame = vec![0x89, 0x80 | 4];
        frame.extend_from_slice(&mask);
        frame.extend(b"edge".iter().zip(mask.iter().cycle()).map(|(byte, mask)| byte ^ mask));
        stream.write_all(&frame).await.unwrap();
        loop {
            let mut start = [0_u8; 2];
            tokio::time::timeout(Duration::from_secs(10), stream.read_exact(&mut start))
                .await
                .expect("a frame back")
                .unwrap();
            let mut payload = vec![0_u8; usize::from(start[1] & 0x7F)];
            stream.read_exact(&mut payload).await.unwrap();
            if start[0] & 0x0F == 0xA {
                assert_eq!(payload, b"edge");
                break;
            }
        }
        head
    })
}

/// Open `/notws` with a login key by HTTP/2 extended CONNECT (RFC 8441) over `port` for `host`, as a browser on HTTP/2
/// does, then trade a ping for a pong: the answer's status.
fn h2_websocket(rt: &tokio::runtime::Runtime, root: &CertificateDer<'static>, port: u16, host: &str, key: &str) -> u16 {
    rt.block_on(async {
        let mut config = (*client_config(root)).clone();
        config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
        let stream = browser(&Arc::new(config), port, host).await.unwrap();
        assert_eq!(
            stream.get_ref().1.alpn_protocol(),
            Some(b"h2".as_slice()),
            "{host} chose h2"
        );
        let (mut send, connection) = hyper::client::conn::http2::Builder::new(hyper_util::rt::TokioExecutor::new())
            .handshake(hyper_util::rt::TokioIo::new(stream))
            .await
            .unwrap();
        tokio::spawn(connection);
        let request = || {
            http::Request::connect(format!("https://{host}/notws"))
                .version(http::Version::HTTP_2)
                .header("sec-websocket-version", "13")
                .header("login_key", key)
                .extension(hyper::ext::Protocol::from_static("websocket"))
                .body(axum::body::Body::empty())
                .unwrap()
        };
        // the server's SETTINGS, which allow extended CONNECT, may come just after the handshake
        let mut answered = None;
        for _ in 0..40 {
            send.ready().await.unwrap();
            match send.send_request(request()).await {
                Ok(response) => {
                    answered = Some(response);
                    break;
                }
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            }
        }
        let response = answered.expect("the extended CONNECT was sent");
        let status = response.status().as_u16();
        if status != 200 {
            return status;
        }
        let upgraded = hyper::upgrade::on(response).await.unwrap();
        let mut stream = hyper_util::rt::TokioIo::new(upgraded);
        // a masked ping with "edge" (RFC 6455 §5.2)
        let mask = [1_u8, 2, 3, 4];
        let mut frame = vec![0x89, 0x80 | 4];
        frame.extend_from_slice(&mask);
        frame.extend(b"edge".iter().zip(mask.iter().cycle()).map(|(byte, mask)| byte ^ mask));
        stream.write_all(&frame).await.unwrap();
        loop {
            let mut start = [0_u8; 2];
            tokio::time::timeout(Duration::from_secs(10), stream.read_exact(&mut start))
                .await
                .expect("a frame back")
                .unwrap();
            let mut payload = vec![0_u8; usize::from(start[1] & 0x7F)];
            stream.read_exact(&mut payload).await.unwrap();
            if start[0] & 0x0F == 0xA {
                assert_eq!(payload, b"edge");
                break;
            }
        }
        status
    })
}

fn has_header(head: &str, name: &str, value: &str) -> bool {
    head.lines().any(|line| {
        line.split_once(':')
            .is_some_and(|(key, text)| key.trim().eq_ignore_ascii_case(name) && text.trim().eq_ignore_ascii_case(value))
    })
}

#[test]
fn the_apps_reach_the_local_node_through_the_edge_node_in_both_modes() {
    if !crate::common::own_process() {
        return;
    }
    let authority = authority();
    let (local_cert, local_key) = issue(&authority, &["localhost", PASS]);
    let (edge_cert, edge_key) = issue(&authority, &["localhost", TERM]);
    let local_port = crate::common::free_port();
    let edge_port = crate::common::free_port();
    let tunnel_port = crate::common::free_port();
    let host_key = base64::engine::general_purpose::STANDARD.encode([5_u8; 32]);
    let local_port_text = local_port.to_string();
    let local = crate::common::start_with_conf_files(
        "edge-web-local",
        None,
        LOCAL_CONF,
        &[
            (
                "moqui_conf__webapp_list__webapp__WEBROOT__https_listen_port",
                &local_port_text,
            ),
            ("moqui_conf__webapp_list__webapp__WEBROOT__https_listen_enabled", "true"),
            ("moqui_conf__ssh_server__port", "0"),
            ("moqui_conf__ssh_server__enabled", "true"),
            ("moqui_conf__ssh_server__host_key", &host_key),
            // the terminal's command line, through the edge node (plans/archive/Terminal-Fancy.md §12)
            ("moqui_conf__instance__purpose", "dev"),
        ],
        &[("cert/default.crt", &local_cert), ("cert/default.key", &local_key)],
    );
    let edge_port_text = edge_port.to_string();
    let tunnel_port_text = tunnel_port.to_string();
    let edge = crate::common::start_second_with(
        "edge-web-edge",
        EDGE_CONF,
        &[
            ("moqui_conf__instance__node_role", "front_edge"),
            (
                "moqui_conf__webapp_list__webapp__WEBROOT__https_listen_port",
                &edge_port_text,
            ),
            ("moqui_conf__webapp_list__webapp__WEBROOT__https_listen_enabled", "true"),
            ("moqui_conf__edge__ssh_tunnel_port", &tunnel_port_text),
            ("moqui_conf__edge__ssh_tunnel_host", "127.0.0.1"),
        ],
        &[("cert/default.crt", &edge_cert), ("cert/default.key", &edge_key)],
    );
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let url = format!("https://localhost:{edge_port}");
    let paired = pair_node(&rt, &edge, &url, "local-w", &authority.root);

    // the hosts: the edge node takes only names of paired nodes, each for one node
    let added = call(
        &edge,
        "add#EdgeHost",
        &[
            ("hostName", "Term.Localhost"),
            ("pairedNodeId", "local-w"),
            ("modeEnumId", "EdgeHostTerminate"),
        ],
    )
    .unwrap();
    assert_eq!(to_plain_string(&added["hostName"]), TERM);
    call(
        &edge,
        "add#EdgeHost",
        &[("hostName", PASS), ("pairedNodeId", "local-w")],
    )
    .unwrap();
    let stranger = call(
        &edge,
        "add#EdgeHost",
        &[("hostName", "x.localhost"), ("pairedNodeId", "nobody")],
    );
    assert!(stranger.unwrap_err().contains("no local node nobody"));
    pair_node(&rt, &edge, &url, "local-other", &authority.root);
    let taken = call(
        &edge,
        "add#EdgeHost",
        &[("hostName", TERM), ("pairedNodeId", "local-other")],
    );
    assert!(taken.unwrap_err().contains("another node has this name"));
    // the conf's SSH tunnel port goes to the one active pairing only (E16), so the second one goes
    call(&edge, "revoke#EdgeClient", &[("pairedNodeId", "local-other")]).unwrap();
    let hosts = call(&edge, "get#EdgeHosts", &[("pairedNodeId", "local-w")]).unwrap();
    let Some(Value::List(hosts)) = hosts.get("hostList") else {
        panic!("{hosts:?}")
    };
    assert_eq!(hosts.len(), 2);
    // and System › Edge Clients › Domains lists them
    let admin = crate::common::sign_in(edge.server.address(), "john.doe", "moqui");
    let page = crate::common::http_request("GET", "/System/EdgeClients/Domains", &[("Cookie", &admin)], "");
    let (status, _, page) = crate::common::exchange(edge.server.address(), &page);
    assert_eq!(status, 200, "{page}");
    assert!(
        page.contains("Host names") && page.contains(TERM) && page.contains(PASS),
        "{page}"
    );

    // the local node links, and its down connection serves its own app
    let make_config = || {
        let mut config = LocalConfig::new(&url, &paired.key, &paired.pin, "local-w");
        config.backoff = Backoff {
            first: Duration::from_millis(100),
            max: Duration::from_millis(500),
        };
        config.connect_timeout = Duration::from_secs(3);
        config.web = local_web(local.server.factory());
        config
    };
    let config = make_config();
    assert!(config.web.is_some(), "the local server's app");
    let (_shutdown, shutdown) = watch::channel(false);
    let mut dialer = Dialer::start(config, rt.handle(), shutdown, None).unwrap();
    wait_status(&dialer, Duration::from_secs(10), "link up", |status| {
        status.state == LinkState::Linked
    });
    wait_until(Duration::from_secs(5), "the down connection", || down(&edge, "local-w"));
    // the SSH tunnel port the offer names for this pairing, the one active one, which its clone URLs take (E16)
    let offer = rt.block_on(dialer.offer()).unwrap();
    assert!(offer.ssh.available, "{:?}", offer.ssh);
    assert_eq!(offer.ssh.port, tunnel_port);

    // what the local node's sockets need: john.doe's login key, and an app password for DAV
    let (login_key, app_password) = {
        let factory = local.server.factory();
        let context = factory.new_context();
        let _entered = context.enter();
        moqui_core::user::internal_login_user("john.doe").unwrap();
        let login_key = moqui_core::user::get_login_key(None).unwrap();
        let _authz = context.disable_authz();
        let parameters = BTreeMap::from([
            ("name".to_string(), Value::string("Edge")),
            ("scope".to_string(), Value::string("dav")),
        ]);
        let out = moqui_core::service::sync("org.moqui.impl.UserServices.create#UserAppPassword", &parameters).unwrap();
        (login_key, to_plain_string(&out["password"]))
    };
    let dav_auth = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("john.doe:{app_password}"))
    );
    let tls = client_config(&authority.root);

    for host in [TERM, PASS] {
        // an app page
        let (status, _, body) = https(&rt, &tls, edge_port, host, &request("GET", "/Login", host, &[]));
        assert_eq!(status, 200, "{host}: {body}");
        assert!(body.contains("<html"), "{host}: {body}");
        // the notification socket
        let head = websocket(&rt, &tls, edge_port, host, &login_key);
        assert!(head.starts_with("HTTP/1.1 101"), "{host}: {head}");
        assert!(
            has_header(&head, "sec-websocket-accept", "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="),
            "{host}: {head}"
        );
        // the same socket from a browser on HTTP/2: the edge node's front (terminate) or the local node's listener
        // (passthrough) takes the extended CONNECT
        assert_eq!(
            h2_websocket(&rt, &authority.root, edge_port, host, &login_key),
            200,
            "{host}"
        );
        // DAV
        let propfind = request(
            "PROPFIND",
            "/dav/files/john.doe/",
            host,
            &[("Depth", "1"), ("Authorization", &dav_auth)],
        );
        let (status, _, body) = https(&rt, &tls, edge_port, host, &propfind);
        assert_eq!(status, 207, "{host}: {body}");
        assert!(body.contains("/dav/files/john.doe/"), "{host}: {body}");
        // git's smart HTTP asks for credentials
        let refs = request("GET", "/git/hosted.git/info/refs?service=git-upload-pack", host, &[]);
        let (status, head, _) = https(&rt, &tls, edge_port, host, &refs);
        assert_eq!(status, 401, "{host}: {head}");
        assert!(
            head.to_ascii_lowercase().contains("www-authenticate: basic"),
            "{host}: {head}"
        );
    }

    // the terminal through the edge node in both modes (plans/archive/Terminal-Fancy.md §12, P8): a command line opened
    // by the device key with a ticket, its window dropped with the link, and the window back once the link is, going on
    // from what it drew with nothing repeated
    let mut kept = Vec::new();
    for host in [TERM, PASS] {
        let ticket = terminal_call(
            &rt,
            &tls,
            edge_port,
            host,
            &login_key,
            "confirm",
            r#"{"password":"moqui"}"#,
        )["ticket"]
            .as_str()
            .unwrap_or_else(|| panic!("{host}: no ticket"))
            .to_string();
        let body = format!(r#"{{"kind":"command","ticket":"{ticket}"}}"#);
        let opened = terminal_call(&rt, &tls, edge_port, host, &login_key, "open", &body);
        let id = opened["sessionId"]
            .as_str()
            .unwrap_or_else(|| panic!("{host}: {opened}"))
            .to_string();
        let socket = TerminalSocket {
            host,
            key: &login_key,
            id: &id,
            ticket: &ticket,
        };
        let (attached, drawn) = rt.block_on(socket.attach(&tls, edge_port, None, "moqui> ", None));
        assert!(attached.contains(r#""kind":"command""#), "{host}: {attached}");
        kept.push((host, id, ticket, drawn));
    }
    dialer.stop();
    wait_until(Duration::from_secs(5), "the link down", || !down(&edge, "local-w"));
    let (_shutdown, shutdown) = watch::channel(false);
    dialer = Dialer::start(make_config(), rt.handle(), shutdown, None).unwrap();
    wait_status(&dialer, Duration::from_secs(10), "link up again", |status| {
        status.state == LinkState::Linked
    });
    wait_until(Duration::from_secs(5), "the down connection again", || {
        down(&edge, "local-w")
    });
    for (host, id, ticket, drawn) in &kept {
        let socket = TerminalSocket {
            host,
            key: &login_key,
            id,
            ticket,
        };
        let (attached, _) =
            rt.block_on(socket.attach(&tls, edge_port, Some(*drawn), "user john.doe", Some(b"status\r")));
        assert!(attached.contains(r#""reset":false"#), "{host}: {attached}");
    }

    // terminate: the local node sees the client the edge node believed, in web protection and in its visit
    let denied = request("GET", "/Login", TERM, &[("X-Forwarded-For", "203.0.113.9")]);
    assert_eq!(
        https(&rt, &tls, edge_port, TERM, &denied).0,
        403,
        "denied by the local node"
    );
    let allowed = request("GET", "/Login", TERM, &[("X-Forwarded-For", "198.51.100.7")]);
    let (status, head, _) = https(&rt, &tls, edge_port, TERM, &allowed);
    assert_eq!(status, 200, "{head}");
    // the visit starts when the session cookie comes back
    let cookies: Vec<&str> = head
        .lines()
        .filter_map(|line| line.split_once(':'))
        .filter(|(name, _)| name.trim().eq_ignore_ascii_case("set-cookie"))
        .filter_map(|(_, value)| value.trim().split(';').next())
        .collect();
    assert!(!cookies.is_empty(), "{head}");
    let cookie = cookies.join("; ");
    let again = request(
        "GET",
        "/Login",
        TERM,
        &[("X-Forwarded-For", "198.51.100.7"), ("Cookie", &cookie)],
    );
    assert_eq!(https(&rt, &tls, edge_port, TERM, &again).0, 200);
    {
        let factory = local.server.factory();
        let context = factory.new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        let visits = factory
            .entity()
            .unwrap()
            .find("moqui.server.Visit")
            .unwrap()
            .eq("clientIpAddress", Value::string("198.51.100.7"))
            .count()
            .unwrap();
        assert!(visits >= 1, "no visit from the client the edge node named");
    }
    // a client cannot name itself to the local node: the edge node's own header is replaced
    let forged = request(
        "GET",
        "/Login",
        TERM,
        &[
            ("X-Forwarded-For", "198.51.100.8"),
            ("X-Moqui-Edge-Client", "203.0.113.1:1"),
        ],
    );
    let (status, head, _) = https(&rt, &tls, edge_port, TERM, &forged);
    // the local node saw the client the edge node believed, not the forged one, which it would deny
    assert_eq!(status, 200, "{head}");
    let session: Vec<&str> = head
        .lines()
        .filter_map(|line| line.split_once(':'))
        .filter(|(name, _)| name.trim().eq_ignore_ascii_case("set-cookie"))
        .filter_map(|(_, value)| value.trim().split(';').next())
        .collect();
    let again = request(
        "GET",
        "/Login",
        TERM,
        &[
            ("X-Forwarded-For", "198.51.100.8"),
            ("X-Moqui-Edge-Client", "203.0.113.1:1"),
            ("Cookie", &session.join("; ")),
        ],
    );
    assert_eq!(https(&rt, &tls, edge_port, TERM, &again).0, 200);
    assert!(
        visits_from(&local, "198.51.100.8") >= 1,
        "the local node's visit is not from the believed client"
    );
    assert_eq!(
        visits_from(&local, "203.0.113.1"),
        0,
        "the local node took the forged client header"
    );
    // and the other way: a forged allowed address does not lift the local node's denial of the believed client
    let hiding = request(
        "GET",
        "/Login",
        TERM,
        &[
            ("X-Forwarded-For", "203.0.113.9"),
            ("X-Moqui-Edge-Client", "198.51.100.1:1"),
        ],
    );
    assert_eq!(https(&rt, &tls, edge_port, TERM, &hiding).0, 403);
    // a passthrough host's name under the edge node's own TLS is misdirected
    let fronted = request("GET", "/Login", PASS, &[]);
    assert_eq!(https(&rt, &tls, edge_port, "localhost", &fronted).0, 421);

    // the SSH tunnel port reaches the local node's SSH server
    let banner = rt.block_on(async {
        let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", tunnel_port))
            .await
            .unwrap();
        let mut banner = [0_u8; 8];
        tokio::time::timeout(Duration::from_secs(10), stream.read_exact(&mut banner))
            .await
            .expect("the SSH server's banner")
            .unwrap();
        banner
    });
    assert_eq!(&banner, b"SSH-2.0-");

    // a PROXY header on the local node's own sockets is never taken
    let proxy = moqui_host_proxy_v2();
    let refused = rt.block_on(async {
        let mut tcp = tokio::net::TcpStream::connect(("127.0.0.1", local_port)).await.unwrap();
        tcp.write_all(&proxy).await.unwrap();
        let name = rustls::pki_types::ServerName::try_from(PASS).unwrap();
        tokio_rustls::TlsConnector::from(Arc::clone(&tls))
            .connect(name, tcp)
            .await
    });
    assert!(refused.is_err(), "the HTTPS listener took a PROXY header");
    let (status, _, _) = rt.block_on(async {
        let mut tcp = tokio::net::TcpStream::connect(local.server.address()).await.unwrap();
        let mut bytes = proxy.clone();
        bytes.extend_from_slice(request("GET", "/Login", "localhost", &[]).as_bytes());
        tcp.write_all(&bytes).await.unwrap();
        let mut answer = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(5), tcp.read_to_end(&mut answer)).await;
        let answer = String::from_utf8_lossy(&answer).into_owned();
        let status: u16 = answer
            .split_whitespace()
            .nth(1)
            .and_then(|code| code.parse().ok())
            .unwrap_or(0);
        (status, (), ())
    });
    assert_ne!(status, 200, "the HTTP listener took a PROXY header");

    // with the link down: the offline page in terminate mode, the connection refused in passthrough, and no SSH
    dialer.stop();
    wait_until(Duration::from_secs(5), "the link down", || !down(&edge, "local-w"));
    let (status, head, body) = https(&rt, &tls, edge_port, TERM, &request("GET", "/Login", TERM, &[]));
    assert_eq!(status, 503, "{head}");
    assert!(has_header(&head, "retry-after", "30"), "{head}");
    assert!(body.contains("Offline"), "{body}");
    let passthrough = rt.block_on(browser(&tls, edge_port, PASS));
    assert!(
        passthrough.is_err(),
        "a passthrough host was answered with its node's link down"
    );
    let ssh = rt.block_on(async {
        let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", tunnel_port))
            .await
            .unwrap();
        let mut rest = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut rest)).await;
        rest
    });
    assert!(ssh.is_empty(), "the SSH tunnel answered with the link down");

    // a removed host is the edge node's own again
    let removed = call(&edge, "remove#EdgeHost", &[("hostName", TERM)]).unwrap();
    assert_eq!(removed["removed"], Value::Bool(true));
    let (status, _, _) = https(&rt, &tls, edge_port, TERM, &request("GET", "/Login", TERM, &[]));
    assert_eq!(status, 200, "the edge node's own login page");
    drop(edge);
}

/// The edge node's "Edge tunnels" row and the listener registry's outcome for it after a pass of `settings`, set with
/// the listeners' hook held as the listener services set them, each stopped port's connections ended at once.
fn tunnels_after(edge: &Gate, settings: &[(&str, &str)]) -> (moqui_core::listeners::Action, String) {
    use moqui_core::listeners::Cause;
    let factory = edge.server.factory();
    let settings: Vec<(&str, Option<&str>)> = settings
        .iter()
        .map(|(selector, value)| (*selector, Some(*value)))
        .collect();
    moqui_core::context::conf_reload::set_many_holding(
        factory,
        &settings,
        false,
        moqui_core::context::conf_schema::Group::Listeners,
    )
    .unwrap();
    let asked = Cause::Request {
        user: "edge-tunnels".to_string(),
        reason: "the test".to_string(),
        selectors: Vec::new(),
    };
    tunnels_pass(edge, asked)
}

/// The "Edge tunnels" row and outcome after a pass for `cause`.
fn tunnels_pass(edge: &Gate, cause: moqui_core::listeners::Cause) -> (moqui_core::listeners::Action, String) {
    let factory = edge.server.factory();
    let control = moqui_core::listeners::control(factory).expect("the edge node's listener control");
    let request = moqui_core::listeners::ReconcileRequest {
        cause,
        end_now: vec!["Edge tunnels".to_string()],
    };
    let outcome = control
        .reconcile(request, Duration::from_secs(10))
        .unwrap()
        .into_iter()
        .find(|outcome| outcome.name == "Edge tunnels")
        .expect("the Edge tunnels outcome");
    let row = moqui_core::startup::report(factory)
        .entries()
        .into_iter()
        .find(|row| row.name == "Edge tunnels")
        .expect("the Edge tunnels row");
    (
        outcome.action,
        format!("{}: {}", row.state.word().unwrap_or_default(), row.state.detail()),
    )
}

/// The port the row names for a tunnel of `kind` on 127.0.0.1.
fn tunnel_port(row: &str, kind: &str) -> Option<u16> {
    let (_, after) = row.split_once(&format!("{kind} tcp 127.0.0.1:"))?;
    after.split(|ch: char| !ch.is_ascii_digit()).next()?.parse().ok()
}

fn accepts(port: u16) -> bool {
    std::net::TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_secs(1),
    )
    .is_ok()
}

/// The edge node's conf tunnel ports open, close and move while it runs (plans/archive/Runtime-Config.md RC8), each port a
/// switch of its own: turning the XMPP port on leaves the SSH port bound as it was (a port of the kernel's choosing
/// would move had it been bound again), turning SSH off closes only its port, both off is the row's off state, and SSH
/// turned on again at a port listens there. A connection on a port another change takes over stays open, and a port
/// another process holds does not open while the others do, and opens alone at the retry once it is free.
#[test]
fn the_conf_tunnel_ports_open_close_and_move_while_the_edge_node_runs() {
    use moqui_core::listeners::Action;
    if !crate::common::own_process() {
        return;
    }
    let authority = authority();
    let (cert, key) = issue(&authority, &["localhost"]);
    let https = crate::common::free_port().to_string();
    let edge = crate::common::start_with_files(
        "edge-tunnels",
        None,
        &[
            ("moqui_conf__instance__node_role", "front_edge"),
            ("moqui_conf__webapp_list__webapp__WEBROOT__https_listen_port", &https),
            ("moqui_conf__webapp_list__webapp__WEBROOT__https_listen_enabled", "true"),
            ("moqui_conf__edge__ssh_tunnel_port", "0"),
            ("moqui_conf__edge__ssh_tunnel_host", "127.0.0.1"),
        ],
        &[("cert/default.crt", &cert), ("cert/default.key", &key)],
    );
    let row = |edge: &Gate| {
        let found = moqui_core::startup::report(edge.server.factory())
            .entries()
            .into_iter()
            .find(|row| row.name == "Edge tunnels")
            .expect("the Edge tunnels row");
        format!("{}: {}", found.state.word().unwrap_or_default(), found.state.detail())
    };
    let started = row(&edge);
    let ssh = tunnel_port(&started, "ssh").unwrap_or_else(|| panic!("the SSH tunnel port runs: {started}"));
    assert!(accepts(ssh));

    let (action, both) = tunnels_after(&edge, &[("edge@xmpp-port", "0"), ("edge@xmpp-host", "127.0.0.1")]);
    assert_eq!(action, Action::Rebound, "{both}");
    assert_eq!(
        tunnel_port(&both, "ssh"),
        Some(ssh),
        "the SSH port is not bound again: {both}"
    );
    let xmpp = tunnel_port(&both, "xmpp").unwrap_or_else(|| panic!("the XMPP tunnel port runs: {both}"));
    assert!(accepts(xmpp));

    // a client on the XMPP port, which waits for it to name its domain: turning SSH's port off leaves it connected
    let mut client = std::net::TcpStream::connect(std::net::SocketAddr::from(([127, 0, 0, 1], xmpp))).unwrap();
    let (action, only_xmpp) = tunnels_after(&edge, &[("edge@ssh-tunnel-port", "")]);
    assert_eq!(action, Action::Rebound, "{only_xmpp}");
    assert_eq!(tunnel_port(&only_xmpp, "xmpp"), Some(xmpp), "{only_xmpp}");
    assert_eq!(tunnel_port(&only_xmpp, "ssh"), None, "{only_xmpp}");
    assert!(!accepts(ssh), "the SSH tunnel port is closed");
    assert!(accepts(xmpp), "the XMPP tunnel port stays");
    client.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
    let mut byte = [0_u8; 1];
    let open = matches!(
        std::io::Read::read(&mut client, &mut byte),
        Err(err) if matches!(err.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut)
    );
    assert!(
        open,
        "the connection on the XMPP port another change took over is still open"
    );
    drop(client);

    // a port another process holds does not open, and the others go on; once it is free the retry opens it alone
    let blocker = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let held = blocker.local_addr().unwrap().port();
    let (action, partial) = tunnels_after(&edge, &[("edge@xmpp-tls-port", &held.to_string())]);
    assert_eq!(action, Action::Rebound, "{partial}");
    assert_eq!(tunnel_port(&partial, "xmpp"), Some(xmpp), "{partial}");
    assert!(partial.contains("the XMPP direct TLS tunnel did not open"), "{partial}");
    drop(blocker);
    // the pass that rebound with a port missing let ports go while one failed, so it asked for a follow-up pass at once
    // (§4 "RC11 follow-ups", RC11-c): when that pass runs after the blocker is gone it opens the port first, and the
    // retry finds nothing left to do
    let (action, both_xmpp) = tunnels_pass(&edge, moqui_core::listeners::Cause::Signal("retry"));
    assert!(
        matches!(action, Action::Applied | Action::Same),
        "{action:?}: {both_xmpp}"
    );
    assert_eq!(
        tunnel_port(&both_xmpp, "xmpp"),
        Some(xmpp),
        "the XMPP port is taken over: {both_xmpp}"
    );
    assert_eq!(tunnel_port(&both_xmpp, "xmpps"), Some(held), "{both_xmpp}");
    assert!(!both_xmpp.contains("did not open"), "{both_xmpp}");

    let (action, none) = tunnels_after(&edge, &[("edge@xmpp-port", ""), ("edge@xmpp-tls-port", "")]);
    assert_eq!(action, Action::Stopped, "{none}");
    assert_eq!(
        none,
        "off: edge@ssh-tunnel-port, edge@xmpp-port and edge@xmpp-tls-port are not set"
    );
    assert!(!accepts(xmpp));

    let port = crate::common::free_port();
    let (action, again) = tunnels_after(&edge, &[("edge@ssh-tunnel-port", &port.to_string())]);
    assert_eq!(action, Action::Started, "{again}");
    assert_eq!(tunnel_port(&again, "ssh"), Some(port), "{again}");
    assert!(accepts(port));
}

/// A JSON transition of the local node's Terminal screen through the edge node, signed in by the device's key.
fn terminal_call(
    rt: &tokio::runtime::Runtime,
    tls: &Arc<rustls::ClientConfig>,
    port: u16,
    host: &str,
    key: &str,
    name: &str,
    body: &str,
) -> serde_json::Value {
    let request = format!(
        "POST /apps/Terminal/{name} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nlogin_key: {key}\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let (status, head, text) = https(rt, tls, port, host, &request);
    assert_eq!(status, 200, "{host} {name}: {head} {text}");
    // a body sent in chunks: the JSON is between its first { and its last }
    let json = text
        .find('{')
        .and_then(|start| text.rfind('}').map(|end| &text[start..=end]))
        .unwrap_or("{}");
    serde_json::from_str(json).unwrap_or_else(|err| panic!("{host} {name}: {err}: {text}"))
}

/// The terminal's socket through the edge node, signed in by the device's key.
struct TerminalSocket<'a> {
    host: &'a str,
    key: &'a str,
    id: &'a str,
    ticket: &'a str,
}

impl TerminalSocket<'_> {
    /// Attach as a window that drew `have`, send `input`, and read until `want`: the `attached` message and the bytes
    /// drawn (from the window's count on).
    async fn attach(
        &self,
        tls: &Arc<rustls::ClientConfig>,
        port: u16,
        have: Option<u64>,
        want: &str,
        input: Option<&[u8]>,
    ) -> (String, u64) {
        use futures_util::{SinkExt as _, StreamExt as _};
        use tokio_tungstenite::tungstenite::Message;
        let stream = browser(tls, port, self.host).await.unwrap();
        let uri = format!("wss://{}/termws?session={}", self.host, self.id);
        let request = tokio_tungstenite::tungstenite::ClientRequestBuilder::new(uri.parse().unwrap())
            .with_header("login_key", self.key);
        let (mut socket, _) = tokio_tungstenite::client_async(request, stream).await.unwrap();
        let attach =
            serde_json::json!({"type": "attach", "cols": 100, "rows": 30, "have": have, "ticket": self.ticket});
        socket.send(Message::Text(attach.to_string().into())).await.unwrap();
        if let Some(input) = input {
            socket.send(Message::Binary(input.to_vec().into())).await.unwrap();
        }
        let mut attached = String::new();
        let mut seen = Vec::new();
        while !String::from_utf8_lossy(&seen).contains(want) {
            let next = tokio::time::timeout(Duration::from_secs(10), socket.next()).await;
            match next {
                Ok(Some(Ok(Message::Text(text)))) if attached.is_empty() => attached = text.to_string(),
                Ok(Some(Ok(Message::Binary(bytes)))) => seen.extend_from_slice(&bytes),
                Ok(Some(Ok(Message::Close(frame)))) => panic!("{}: closed {frame:?}", self.host),
                Ok(Some(Ok(_))) => {}
                other => panic!(
                    "{}: {want:?} never came ({other:?}): {}",
                    self.host,
                    String::from_utf8_lossy(&seen)
                ),
            }
        }
        let from: u64 = serde_json::from_str::<serde_json::Value>(&attached)
            .ok()
            .and_then(|value| value["from"].as_u64())
            .unwrap_or(0);
        (attached, from + seen.len() as u64)
    }
}

/// The local node's visits from `client`.
fn visits_from(local: &Gate, client: &str) -> i64 {
    let factory = local.server.factory();
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    factory
        .entity()
        .unwrap()
        .find("moqui.server.Visit")
        .unwrap()
        .eq("clientIpAddress", Value::string(client))
        .count()
        .unwrap()
}

/// A PROXY v2 header naming 203.0.113.50 as the client.
fn moqui_host_proxy_v2() -> Vec<u8> {
    let mut header = vec![
        0x0D, 0x0A, 0x0D, 0x0A, 0x00, 0x0D, 0x0A, 0x51, 0x55, 0x49, 0x54, 0x0A, 0x21, 0x11, 0, 12,
    ];
    header.extend_from_slice(&[203, 0, 113, 50, 127, 0, 0, 1, 0x9C, 0x40, 0x01, 0xBB]);
    header
}
