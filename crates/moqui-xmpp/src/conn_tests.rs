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

use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value as Json;
use tokio::sync::mpsc;

use super::{serve_frames, serve_stream, FrameIo};
use crate::backend::{Backend, BoxFuture, CallError, Caller};
use crate::{Config, Server};

/// No service answers: these sessions never sign in.
struct Nobody;

impl Backend for Nobody {
    fn call(
        &self,
        _caller: Caller,
        _client: IpAddr,
        _service: &str,
        _parameters: Json,
    ) -> BoxFuture<'_, Result<Json, CallError>> {
        Box::pin(async { Err(CallError("no backend".to_string())) })
    }

    fn sign_in(
        &self,
        _username: &str,
        _client: IpAddr,
        _credential: Option<&str>,
    ) -> BoxFuture<'_, Result<(), CallError>> {
        Box::pin(async { Err(CallError("no backend".to_string())) })
    }
}

/// A WebSocket's frames as two channels: what the client sends, and what it is sent.
struct Frames {
    from_client: mpsc::Receiver<String>,
    to_client: mpsc::Sender<String>,
}

impl FrameIo for Frames {
    fn recv(&mut self) -> Pin<Box<dyn Future<Output = Option<String>> + Send + '_>> {
        Box::pin(self.from_client.recv())
    }

    fn send(&mut self, text: String) -> Pin<Box<dyn Future<Output = bool> + Send + '_>> {
        Box::pin(async move { self.to_client.send(text).await.is_ok() })
    }
}

const OPEN: &str = "<open xmlns='urn:ietf:params:xml:ns:xmpp-framing' to='moqui.local' version='1.0'/>";
const WAIT: Duration = Duration::from_secs(5);

/// A WebSocket session of `server`: what its client sends, what it was sent, and the session's task.
fn session(
    server: &Arc<Server>,
) -> (
    mpsc::Sender<String>,
    mpsc::Receiver<String>,
    tokio::task::JoinHandle<()>,
) {
    let (client, from_client) = mpsc::channel(8);
    let (to_client, sent) = mpsc::channel(8);
    let frames: Box<dyn FrameIo> = Box::new(Frames { from_client, to_client });
    let peer: IpAddr = "192.0.2.10".parse().unwrap();
    let task = tokio::spawn(serve_frames(Arc::clone(server), frames, peer, true, None));
    (client, sent, task)
}

/// What the client is sent until the stream's close, within [`WAIT`].
async fn until_close(sent: &mut mpsc::Receiver<String>) -> String {
    let mut said = String::new();
    while !said.contains("<close") {
        match tokio::time::timeout(WAIT, sent.recv()).await {
            Ok(Some(frame)) => said.push_str(&frame),
            Ok(None) => break,
            Err(_) => panic!("no close within {WAIT:?}: {said}"),
        }
    }
    said
}

/// The server stopped (plans/archive/Runtime-Config.md RC8, a listener turned off): an open session is told `system-shutdown`
/// and ends, and one that starts after the stop ends at once.
#[tokio::test]
async fn a_stopped_server_tells_each_session_system_shutdown_and_ends_it() {
    let server = Server::new(Config::for_domain("moqui.local"), Arc::new(Nobody));
    let (client, mut sent, task) = session(&server);
    client.send(OPEN.to_string()).await.unwrap();
    let opened = tokio::time::timeout(WAIT, sent.recv()).await.unwrap().unwrap();
    assert!(opened.contains("<open"), "{opened}");
    assert!(!server.is_stopping());

    server.stop_sessions();
    assert!(server.is_stopping());
    let said = until_close(&mut sent).await;
    assert!(said.contains("system-shutdown"), "{said}");
    tokio::time::timeout(WAIT, task).await.unwrap().unwrap();

    let (_late, mut sent, task) = session(&server);
    let said = until_close(&mut sent).await;
    assert!(said.contains("system-shutdown"), "{said}");
    tokio::time::timeout(WAIT, task).await.unwrap().unwrap();
}

/// No certificate: a handshake that gets as far as one is refused, which this test never does.
#[derive(Debug)]
struct NoCertificate;

impl rustls::server::ResolvesServerCert for NoCertificate {
    fn resolve(&self, _hello: rustls::server::ClientHello<'_>) -> Option<Arc<rustls::sign::CertifiedKey>> {
        None
    }
}

/// A direct TLS connection whose client never sends its hello (a scanner on 5223) ends when the server stops, not at
/// the handshake's 10 seconds, so it holds no stop open.
#[tokio::test]
async fn a_tls_handshake_still_going_ends_when_the_server_stops() {
    let server = Server::new(Config::for_domain("moqui.local"), Arc::new(Nobody));
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(NoCertificate));
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    // the client's end is kept open and silent
    let (_client, stream) = tokio::io::duplex(1024);
    let peer: SocketAddr = "192.0.2.10:40000".parse().unwrap();
    let task = tokio::spawn(serve_stream(Arc::clone(&server), stream, peer, acceptor, true));
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(!task.is_finished(), "the handshake waits for the client");
    server.stop_sessions();
    tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .unwrap()
        .unwrap();
}
