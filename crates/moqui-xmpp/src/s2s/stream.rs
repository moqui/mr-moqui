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

//! A server-to-server stream each way (plans/archive/JMP-Chat.md §4.2; RFC 6120 §4 to §6, §13.7; XEP-0220; XEP-0368).
//!
//! Inbound ([`accept`]): STARTTLS, or TLS at once on the direct port; then the peer's domain is authenticated by SASL
//! EXTERNAL when its certificate proves the domain its header names, or by dialback (a `<db:result>` this server has
//! verified by the originating domain's authoritative server). Dialback requests for more domains are taken on the
//! same stream. Each stanza must come `from` an authenticated domain and go `to` one of ours, or the stream closes; it
//! is counted against its domain's rate and reaches the [`crate::Router`] in the client namespace. A `<db:verify>`
//! for one of our domains is answered on the stream it came over.
//!
//! Outbound ([`outbound`], one per remote domain, started by the pool): the domain's targets in order; TLS always,
//! presenting our certificate; SASL EXTERNAL when offered, else dialback; then the queued stanzas, in the server
//! namespace. Another of our domains is authenticated by dialback on the same stream as a stanza from it comes
//! (piggybacking), and dialback keys are verified over it, before it is authenticated too, so that two servers
//! authenticating each other by dialback do not wait on one another.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::net::SocketAddr;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine;
use minidom::{Element, Node};
use rustls::pki_types::{CertificateDer, ServerName};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot, watch};
use tokio_rustls::TlsConnector;

use super::dialback::{self, Dialback, Kind};
use super::limits::{self, Lists, Source};
use super::pool::{Cmd, Queued};
use super::{cert, resolve, Counters, S2s};
use crate::conn::ByteStream;
use crate::framing::{self, Frame, FramingError, StreamReader};
use crate::session::xml::{attr, random_id, stream_error, E};
use crate::{jids, ns, Place};

/// How long a TLS handshake may take.
const HANDSHAKE: Duration = Duration::from_secs(10);
/// A write the peer takes nothing of for this long ends the stream.
const WRITE_STALL: Duration = Duration::from_secs(60);
/// An inbound stream with no domain authenticated this long after it opened is closed.
const AUTHENTICATE_WITHIN: Duration = Duration::from_secs(60);
/// The dialback requests one inbound stream may have waiting for their authoritative servers.
const PENDING_DIALBACK: usize = 16;
/// The remote domains one inbound stream may be authenticated for: a server of more opens another.
const DOMAINS_PER_STREAM: usize = 128;
/// How long a stanza past a rate waits with its stream before it is dropped.
const PAST_RATE: Duration = Duration::from_secs(10);
/// An outbound stream that only verified dialback keys closes this long after the last, if nothing else came for it.
const VERIFY_IDLE: Duration = Duration::from_secs(30);

/// Wait until federation stops ([`S2s::stop`]).
async fn stopped(stop: &mut watch::Receiver<bool>) {
    // the S2s holds the sender while a stream holds the S2s
    if stop.wait_for(|stopping| *stopping).await.is_err() {
        std::future::pending::<()>().await;
    }
}

fn tick_every(s2s: &S2s) -> Duration {
    (s2s.config.timeout / 4).clamp(Duration::from_millis(50), Duration::from_secs(5))
}

/// Rewrite `element` and its descendants from namespace `from` to `to`, leaving other namespaces alone: inbound
/// stanzas from `jabber:server` to `jabber:client` before the router, outbound the reverse (RFC 6120 §4.8.3).
pub fn renamespace(mut element: Element, from: &str, to: &str) -> Element {
    let nodes = element.take_nodes();
    let mut out = if element.ns() == from {
        // the prefixes declared `from`, so the rewritten element starts with none
        let mut renamed = Element::bare(element.name(), to);
        *renamed.attrs_mut() = std::mem::take(element.attrs_mut());
        renamed
    } else {
        element
    };
    for node in nodes {
        match node {
            Node::Element(child) => {
                out.append_child(renamespace(child, from, to));
            }
            Node::Text(text) => out.append_text_node(text),
        }
    }
    out
}

pub(super) enum Io {
    Plain(Box<dyn ByteStream>),
    Server(Box<tokio_rustls::server::TlsStream<Box<dyn ByteStream>>>),
    Client(Box<tokio_rustls::client::TlsStream<Box<dyn ByteStream>>>),
    Gone,
}

impl Io {
    async fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Io::Plain(stream) => stream.read(buf).await,
            Io::Server(stream) => stream.read(buf).await,
            Io::Client(stream) => stream.read(buf).await,
            Io::Gone => Ok(0),
        }
    }

    async fn write(&mut self, text: &str) -> std::io::Result<()> {
        match self {
            Io::Plain(stream) => {
                stream.write_all(text.as_bytes()).await?;
                stream.flush().await
            }
            Io::Server(stream) => {
                stream.write_all(text.as_bytes()).await?;
                stream.flush().await
            }
            Io::Client(stream) => {
                stream.write_all(text.as_bytes()).await?;
                stream.flush().await
            }
            Io::Gone => Err(std::io::ErrorKind::NotConnected.into()),
        }
    }

    fn is_tls(&self) -> bool {
        matches!(self, Io::Server(_) | Io::Client(_))
    }

    /// The certificates the peer presented in the TLS handshake, its end-entity certificate first.
    fn peer_certs(&self) -> Vec<CertificateDer<'static>> {
        let certs = match self {
            Io::Server(stream) => stream.get_ref().1.peer_certificates(),
            Io::Client(stream) => stream.get_ref().1.peer_certificates(),
            Io::Plain(_) | Io::Gone => None,
        };
        certs.map(<[CertificateDer<'static>]>::to_vec).unwrap_or_default()
    }
}

/// Why a stream cannot be read further.
pub(super) enum End {
    Gone,
    Framing(FramingError),
}

/// A stream's XML over its connection.
pub(super) struct Xml {
    io: Io,
    reader: StreamReader,
    frames: VecDeque<Frame>,
    buf: Vec<u8>,
}

impl Xml {
    pub(super) fn new(io: Io, max_stanza: usize) -> Xml {
        Xml {
            io,
            reader: StreamReader::new(max_stanza),
            frames: VecDeque::new(),
            buf: vec![0_u8; 16 * 1024],
        }
    }

    /// The next frame. Safe to drop unfinished (in a `select!`): only the read waits, and what it read is kept.
    pub(super) async fn next(&mut self) -> Result<Frame, End> {
        loop {
            if let Some(frame) = self.frames.pop_front() {
                return Ok(frame);
            }
            let read = match self.io.read(&mut self.buf).await {
                Ok(0) | Err(_) => return Err(End::Gone),
                Ok(read) => read,
            };
            let frames = self.reader.feed(&self.buf[..read]).map_err(End::Framing)?;
            self.frames.extend(frames);
        }
    }

    /// The next element, or why there is none.
    pub(super) async fn next_element(&mut self) -> Result<Element, String> {
        match self.next().await {
            Ok(Frame::Element(element)) if element.is("error", ns::STREAM) => {
                Err(format!("stream error {}", condition_of(&element)))
            }
            Ok(Frame::Element(element)) => Ok(element),
            Ok(Frame::Open(_)) => Err("a stream header where an element was due".to_string()),
            Ok(Frame::Close) | Err(End::Gone) => Err("the stream closed".to_string()),
            Err(End::Framing(err)) => Err(format!("{err:?}")),
        }
    }

    /// Write `text`; false when the connection failed or stalled.
    pub(super) async fn raw(&mut self, text: &str) -> bool {
        matches!(tokio::time::timeout(WRITE_STALL, self.io.write(text)).await, Ok(Ok(())))
    }

    pub(super) async fn send(&mut self, element: &Element) -> bool {
        self.raw(&framing::write(element)).await
    }

    /// Take stanzas of up to `max_stanza` bytes from now on.
    pub(super) fn set_max(&mut self, max_stanza: usize) {
        self.reader.set_max(max_stanza);
    }

    /// Start a new XML document (after STARTTLS and after SASL).
    pub(super) fn reset(&mut self) {
        self.reader.reset();
        self.frames.clear();
    }
}

/// The condition of a stream error.
fn condition_of(error: &Element) -> String {
    error
        .children()
        .find(|child| child.ns() == ns::STREAMS_ERROR && child.name() != "text")
        .map(|child| child.name().to_string())
        .unwrap_or_default()
}

fn header_value(header: &BTreeMap<String, String>, name: &str) -> Option<String> {
    header
        .get(name)
        .map(|value| value.trim().to_lowercase())
        .filter(|value| !value.is_empty())
}

/// Whether `domain` is a domain alone: no localpart or resource, as the jid crate prepares it.
fn is_domain(domain: &str) -> bool {
    jids::parse(domain)
        .is_some_and(|address| address.node.is_none() && address.resource.is_none() && address.domain == domain)
}

fn sasl_failure(condition: &str) -> Element {
    E::new("failure", ns::SASL).c(E::new(condition, ns::SASL)).build()
}

pub(super) async fn tls_connect(
    connector: &TlsConnector,
    domain: &str,
    stream: Box<dyn ByteStream>,
) -> Result<Io, String> {
    let name =
        ServerName::try_from(domain.to_string()).map_err(|err| format!("{domain} is not a server name: {err}"))?;
    match tokio::time::timeout(HANDSHAKE, connector.connect(name, stream)).await {
        Ok(Ok(tls)) => Ok(Io::Client(Box::new(tls))),
        Ok(Err(err)) => Err(format!("the TLS handshake failed: {err}")),
        Err(_) => Err("the TLS handshake timed out".to_string()),
    }
}

// ---- inbound ----

/// Serve a stream another server opened from `peer`: STARTTLS first, or TLS at once when `direct` (XEP-0368). The
/// caller has admitted `peer` and set any socket options.
pub async fn accept<S>(s2s: Arc<S2s>, stream: S, peer: SocketAddr, direct: bool)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    accept_from(s2s, stream, peer, peer.ip().into(), direct, None).await;
}

/// What a stream holds until a domain is authenticated on it, given back by its drop.
pub type Unproven = Box<dyn std::any::Any + Send>;

/// [`accept`] of a stream whose limits are `source`'s: those of a trusted load balancer at `peer` are of the many servers
/// behind it. `unproven` is dropped once a domain is authenticated, or with the stream.
pub async fn accept_from<S>(
    s2s: Arc<S2s>,
    stream: S,
    peer: SocketAddr,
    source: Source,
    direct: bool,
    unproven: Option<Unproven>,
) where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let stream: Box<dyn ByteStream> = Box::new(stream);
    let io = if direct {
        match tokio::time::timeout(HANDSHAKE, s2s.tls.acceptor.accept(stream)).await {
            Ok(Ok(tls)) => Io::Server(Box::new(tls)),
            _ => {
                tracing::debug!("XMPP s2s: TLS handshake with {peer} failed");
                return;
            }
        }
    } else {
        Io::Plain(stream)
    };
    s2s.counters.inbound_open.fetch_add(1, Ordering::Relaxed);
    let mut inbound = Inbound {
        peer_certs: io.peer_certs(),
        // the longest stanza once a domain is authenticated ([`Inbound::authenticated`])
        xml: Xml::new(io, s2s.config.max_stanza_bytes.min(framing::UNAUTHENTICATED_MAX)),
        s2s: Arc::clone(&s2s),
        peer,
        source,
        awaiting_header: true,
        header_sent: false,
        stream_id: String::new(),
        remote: None,
        ours: HashSet::new(),
        sasl_done: false,
        authed: HashSet::new(),
        pending: HashSet::new(),
        closed: false,
        unproven,
        places: Vec::new(),
    };
    inbound.run().await;
    s2s.counters.inbound_open.fetch_sub(1, Ordering::Relaxed);
}

/// A dialback request's answer from the authoritative server.
struct Verdict {
    originating: String,
    receiving: String,
    valid: bool,
}

struct Inbound {
    s2s: Arc<S2s>,
    xml: Xml,
    peer: SocketAddr,
    /// Whose limits hold for it.
    source: Source,
    /// The certificates the peer presented, once TLS is on.
    peer_certs: Vec<CertificateDer<'static>>,
    /// A stream header is due: at the start, and after STARTTLS and SASL.
    awaiting_header: bool,
    header_sent: bool,
    stream_id: String,
    /// The domain the peer's header named as its own.
    remote: Option<String>,
    /// The domains of ours the stream is used for: those its headers, its dialback requests and its stanzas named.
    ours: HashSet<String>,
    sasl_done: bool,
    /// The remote domains authenticated on this stream.
    authed: HashSet<String>,
    /// The remote domains whose dialback request waits for its authoritative server.
    pending: HashSet<String>,
    closed: bool,
    unproven: Option<Unproven>,
    /// Through a load balancer: its places among the streams of the domains authenticated on it.
    places: Vec<limits::Place>,
}

impl Inbound {
    async fn run(&mut self) {
        let (verdicts_tx, mut verdicts) = mpsc::channel::<Verdict>(PENDING_DIALBACK);
        let mut stop = self.s2s.stopping();
        let mut blocks = self.s2s.limits.blocks.changes();
        let mut tick = tokio::time::interval(tick_every(&self.s2s));
        tick.tick().await;
        let opened = Instant::now();
        let mut last_heard = Instant::now();
        while !self.closed {
            tokio::select! {
                frame = self.xml.next() => {
                    last_heard = Instant::now();
                    match frame {
                        Ok(Frame::Open(header)) => self.on_open(&header).await,
                        Ok(Frame::Element(element)) => self.on_element(element, &verdicts_tx).await,
                        Ok(Frame::Close) => self.close().await,
                        Err(End::Framing(FramingError::TooLarge)) => {
                            self.fail("policy-violation", Some("stanza too large")).await;
                        }
                        Err(End::Framing(FramingError::TooDeep)) => {
                            self.fail("policy-violation", Some("stanza nested too deeply")).await;
                        }
                        Err(End::Framing(FramingError::NotWellFormed(_))) => self.fail("not-well-formed", None).await,
                        Err(End::Gone) => self.closed = true,
                    }
                }
                Some(verdict) = verdicts.recv() => self.on_verdict(verdict).await,
                _ = tick.tick() => {
                    if self.authed.is_empty() && opened.elapsed() > AUTHENTICATE_WITHIN {
                        self.fail("connection-timeout", Some("not authenticated")).await;
                    } else if last_heard.elapsed() > self.s2s.config.idle {
                        self.close().await;
                    }
                }
                Ok(()) = blocks.changed() => {
                    if self.remote.iter().chain(&self.authed).any(|domain| self.is_refused(domain)) {
                        self.fail("policy-violation", Some("this domain is blocked")).await;
                    }
                }
                () = stopped(&mut stop) => self.fail("system-shutdown", None).await,
            }
        }
    }

    /// End the stream with a stream error (RFC 6120 §4.9), after a header of ours if none was sent.
    async fn fail(&mut self, condition: &str, text: Option<&str>) {
        if self.closed {
            return;
        }
        tracing::debug!("XMPP s2s: the stream from {} closed: {condition}", self.peer);
        Counters::add(&self.s2s.counters.refused);
        if !self.header_sent {
            let header = framing::stream_header(ns::SERVER, &self.s2s.primary(), &random_id(), None);
            self.header_sent = self.xml.raw(&header).await;
        }
        self.xml.send(&stream_error(condition, text)).await;
        self.close().await;
    }

    async fn close(&mut self) {
        if self.closed {
            return;
        }
        if self.header_sent {
            self.xml.raw(framing::STREAM_FOOTER).await;
        }
        self.closed = true;
    }

    async fn send(&mut self, element: &Element) {
        if !self.xml.send(element).await {
            self.closed = true;
        }
    }

    /// Whether `domain` is blocked for everything the stream is used for: for the node, or for each domain of ours it is
    /// used for.
    fn is_refused(&self, domain: &str) -> bool {
        let limits = &self.s2s.limits;
        limits.is_blocked(domain)
            || (!self.ours.is_empty() && self.ours.iter().all(|ours| limits.is_blocked_for(ours, domain)))
    }

    /// Whether the peer's certificate proves `domain`.
    fn cert_proves(&self, domain: &str) -> bool {
        cert::valid_for(domain, &self.peer_certs, &self.s2s.tls.roots)
    }

    /// Whether `domain` may be authenticated on this stream: through a load balancer, which no limit of one source holds
    /// for, while its server has a place for one more ([`limits::Limits::place`]).
    fn has_place(&mut self, domain: &str) -> bool {
        if self.source != Source::Many || self.places.iter().any(|place| place.is_of(domain)) {
            return true;
        }
        let place = self.s2s.limits.place(domain);
        let has_one = place.is_some();
        self.places.extend(place);
        if !has_one {
            tracing::debug!(
                "XMPP s2s: a stream of {domain} from {} refused: too many of its server's are open",
                self.peer
            );
        }
        has_one
    }

    /// `domain` is authenticated on this stream, whose stanzas may be as long as the setting from now on; false when it
    /// was before.
    fn authenticated(&mut self, domain: String) -> bool {
        self.xml.set_max(self.s2s.config.max_stanza_bytes);
        self.unproven = None;
        self.authed.insert(domain)
    }

    async fn on_open(&mut self, header: &BTreeMap<String, String>) {
        if !self.awaiting_header {
            return self.fail("invalid-xml", Some("a second stream header")).await;
        }
        self.awaiting_header = false;
        let to = header_value(header, "to").unwrap_or_default();
        let from = header_value(header, "from");
        let local = if self.s2s.is_local(&to) {
            to.clone()
        } else {
            self.s2s.primary()
        };
        self.stream_id = random_id();
        let answer = framing::stream_header(ns::SERVER, &local, &self.stream_id, from.as_deref());
        self.header_sent = self.xml.raw(&answer).await;
        if !self.s2s.is_local(&to) {
            return self.fail("host-unknown", None).await;
        }
        if header.get("version").map(String::as_str) != Some("1.0") {
            return self.fail("unsupported-version", None).await;
        }
        if let Some(from) = &from {
            if !is_domain(from) {
                return self.fail("invalid-from", None).await;
            }
            if self.s2s.limits.is_blocked_for(&to, from) {
                return self.fail("policy-violation", Some("this domain is blocked")).await;
            }
        }
        self.ours.insert(to);
        if self.sasl_done {
            // after SASL the stream is the authenticated domain's (RFC 6120 §6.4.6)
            if from != self.remote {
                return self.fail("invalid-from", None).await;
            }
        } else {
            self.remote = from;
        }
        let features = self.features();
        self.send(&features).await;
    }

    fn features(&self) -> Element {
        let features = E::new("features", ns::STREAM);
        if !self.xml.io.is_tls() {
            return features
                .c(E::new("starttls", ns::TLS).c(E::new("required", ns::TLS)))
                .build();
        }
        let mut features = features;
        if !self.sasl_done && self.remote.as_deref().is_some_and(|remote| self.cert_proves(remote)) {
            features = features.c(E::new("mechanisms", ns::SASL).c(crate::session::xml::text_el(
                "mechanism",
                ns::SASL,
                "EXTERNAL",
            )));
        }
        features
            .c(E::new("dialback", ns::DIALBACK_FEATURE).c(E::new("errors", ns::DIALBACK_FEATURE)))
            .build()
    }

    async fn on_element(&mut self, element: Element, verdicts: &mpsc::Sender<Verdict>) {
        if element.is("starttls", ns::TLS) {
            return self.start_tls().await;
        }
        if !self.xml.io.is_tls() {
            return self.fail("policy-violation", Some("STARTTLS is required")).await;
        }
        if element.is("auth", ns::SASL) {
            return self.on_auth(&element).await;
        }
        if let Some(request) = Dialback::parse(&element) {
            match request.kind {
                Kind::Result if request.is_request() => self.on_result(request, verdicts).await,
                Kind::Verify if request.is_request() => self.on_verify(&request).await,
                // answers go to the stream that asked, which is never an inbound one
                _ => {}
            }
            return;
        }
        if element.is("error", ns::STREAM) {
            tracing::debug!("XMPP s2s: {} ended its stream: {}", self.peer, condition_of(&element));
            return self.close().await;
        }
        if element.ns() == ns::SERVER && matches!(element.name(), "message" | "presence" | "iq") {
            return self.on_stanza(element).await;
        }
        self.fail("unsupported-stanza-type", None).await;
    }

    async fn start_tls(&mut self) {
        if self.xml.io.is_tls() {
            return self.fail("policy-violation", Some("TLS is already on")).await;
        }
        if !self.xml.send(&E::new("proceed", ns::TLS).build()).await {
            self.closed = true;
            return;
        }
        let Io::Plain(stream) = std::mem::replace(&mut self.xml.io, Io::Gone) else {
            self.closed = true;
            return;
        };
        let mut stop = self.s2s.stopping();
        let accepted = tokio::select! {
            accepted = tokio::time::timeout(HANDSHAKE, self.s2s.tls.acceptor.accept(stream)) => accepted,
            () = stopped(&mut stop) => {
                self.closed = true;
                return;
            }
        };
        match accepted {
            Ok(Ok(tls)) => {
                self.xml.io = Io::Server(Box::new(tls));
                self.peer_certs = self.xml.io.peer_certs();
                self.restart();
            }
            _ => {
                tracing::debug!("XMPP s2s: TLS handshake with {} failed", self.peer);
                self.closed = true;
            }
        }
    }

    fn restart(&mut self) {
        self.xml.reset();
        self.awaiting_header = true;
        self.header_sent = false;
    }

    /// SASL EXTERNAL (RFC 6120 §6.4, XEP-0178): the authorization identity, when given, is the header's `from`, and
    /// the certificate proves it.
    async fn on_auth(&mut self, auth: &Element) {
        if attr(auth, "mechanism") != "EXTERNAL" || self.sasl_done {
            return self.send(&sasl_failure("invalid-mechanism")).await;
        }
        let Some(remote) = self.remote.clone() else {
            return self.send(&sasl_failure("not-authorized")).await;
        };
        let text = auth.text();
        let text = text.trim();
        let authzid = if text.is_empty() || text == "=" {
            remote.clone()
        } else {
            let decoded = base64::engine::general_purpose::STANDARD
                .decode(text)
                .ok()
                .and_then(|bytes| String::from_utf8(bytes).ok());
            match decoded {
                Some(authzid) => authzid.trim().to_lowercase(),
                None => return self.send(&sasl_failure("incorrect-encoding")).await,
            }
        };
        if authzid != remote {
            return self.send(&sasl_failure("invalid-authzid")).await;
        }
        if !self.cert_proves(&remote) || self.is_refused(&remote) {
            return self.send(&sasl_failure("not-authorized")).await;
        }
        if !self.has_place(&remote) {
            return self
                .fail("resource-constraint", Some("too many streams of this server are open"))
                .await;
        }
        if !self.xml.send(&E::new("success", ns::SASL).build()).await {
            self.closed = true;
            return;
        }
        Counters::add(&self.s2s.counters.inbound_by_cert);
        self.authenticated(remote);
        self.sasl_done = true;
        self.restart();
    }

    /// A `<db:result>` request: answered at once when the domain is already authenticated here or the certificate
    /// proves it, and otherwise once its authoritative server answers (XEP-0220 §2.1.2).
    async fn on_result(&mut self, request: Dialback, verdicts: &mpsc::Sender<Verdict>) {
        let (originating, receiving) = (request.from, request.to);
        if !self.s2s.is_local(&receiving) {
            return self
                .send(&dialback::result_error(&receiving, &originating, "item-not-found"))
                .await;
        }
        if !is_domain(&originating) {
            return self
                .send(&dialback::result_error(&receiving, &originating, "improper-addressing"))
                .await;
        }
        if self.s2s.limits.is_blocked_for(&receiving, &originating) {
            return self
                .send(&dialback::result_error(&receiving, &originating, "policy-violation"))
                .await;
        }
        self.ours.insert(receiving.clone());
        if self.authed.contains(&originating) {
            return self
                .send(&dialback::result_answer(&receiving, &originating, true))
                .await;
        }
        if self.authed.len() + self.pending.len() >= DOMAINS_PER_STREAM {
            return self
                .send(&dialback::result_error(&receiving, &originating, "resource-constraint"))
                .await;
        }
        if self.cert_proves(&originating) {
            if !self.has_place(&originating) {
                return self
                    .send(&dialback::result_error(&receiving, &originating, "resource-constraint"))
                    .await;
            }
            Counters::add(&self.s2s.counters.inbound_by_cert);
            self.authenticated(originating.clone());
            return self
                .send(&dialback::result_answer(&receiving, &originating, true))
                .await;
        }
        if self.s2s.config.require_valid_certs {
            // only a certificate proves a domain here: no dialback by DNS
            return self
                .send(&dialback::result_answer(&receiving, &originating, false))
                .await;
        }
        if self.pending.contains(&originating) {
            return;
        }
        if self.pending.len() >= PENDING_DIALBACK {
            return self
                .send(&dialback::result_error(&receiving, &originating, "resource-constraint"))
                .await;
        }
        self.pending.insert(originating.clone());
        let s2s = Arc::clone(&self.s2s);
        let stream_id = self.stream_id.clone();
        let verdicts = verdicts.clone();
        let source = self.source;
        tokio::spawn(async move {
            let valid = s2s
                .verify_key(source, &receiving, &originating, &stream_id, &request.key)
                .await;
            let _ = verdicts
                .send(Verdict {
                    originating,
                    receiving,
                    valid,
                })
                .await;
        });
    }

    async fn on_verdict(&mut self, verdict: Verdict) {
        self.pending.remove(&verdict.originating);
        if verdict.valid && !self.has_place(&verdict.originating) {
            return self
                .send(&dialback::result_error(
                    &verdict.receiving,
                    &verdict.originating,
                    "resource-constraint",
                ))
                .await;
        }
        if verdict.valid && self.authenticated(verdict.originating.clone()) {
            Counters::add(&self.s2s.counters.inbound_by_dialback);
        }
        if !verdict.valid {
            tracing::debug!(
                "XMPP s2s: dialback for {} from {} was not verified",
                verdict.originating,
                self.peer
            );
        }
        let answer = dialback::result_answer(&verdict.receiving, &verdict.originating, verdict.valid);
        self.send(&answer).await;
    }

    /// A `<db:verify>` for one of our domains: this node is its authoritative server.
    async fn on_verify(&mut self, request: &Dialback) {
        let valid = self.s2s.is_local(&request.to)
            && dialback::is_key(
                &self.s2s.config.dialback_secret,
                &request.from,
                &request.to,
                &request.id,
                &request.key,
            );
        self.send(&dialback::verify_answer(&request.to, &request.from, &request.id, valid))
            .await;
    }

    /// Take a stanza of `domain` from the rates ([`super::limits`]), waiting while it is past one: the stream is not read
    /// meanwhile, so what its server sends waits there. False when it is dropped: its turn is not within [`PAST_RATE`]
    /// (the domain keeps more streams busy than its rate serves), its domain was blocked meanwhile, or federation stopped.
    async fn within_rates(&mut self, domain: &str) -> bool {
        let source = self.source;
        let Some(mut wait) = self.s2s.limits.wait(domain, source, Instant::now()) else {
            return true;
        };
        Counters::add(&self.s2s.counters.rate_limited);
        let mut stop = self.s2s.stopping();
        let waiting = Instant::now();
        while waiting.elapsed() + wait < PAST_RATE {
            tokio::select! {
                () = tokio::time::sleep(wait.clamp(Duration::from_millis(5), Duration::from_secs(1))) => {}
                () = stopped(&mut stop) => return false,
            }
            match self.s2s.limits.wait(domain, source, Instant::now()) {
                None => return !self.is_refused(domain),
                Some(more) => wait = more,
            }
        }
        tracing::debug!("XMPP s2s: a stanza from {domain} dropped past its rate");
        false
    }

    /// A stanza: from an authenticated domain to one of ours (RFC 6120 §4.9.3, §8.1.1), within the rates, handed on once
    /// the router has a place for its work.
    async fn on_stanza(&mut self, stanza: Element) {
        if self.authed.is_empty() {
            return self.fail("not-authorized", None).await;
        }
        let (Some(from), Some(to)) = (jids::parse(&attr(&stanza, "from")), jids::parse(&attr(&stanza, "to"))) else {
            return self.fail("improper-addressing", None).await;
        };
        // none of ours sends from another server, whatever proved the name
        if !self.authed.contains(&from.domain) || self.s2s.is_local(&from.domain) {
            return self.fail("invalid-from", None).await;
        }
        if !self.s2s.is_local(&to.domain) {
            return self.fail("host-unknown", None).await;
        }
        if self.is_refused(&from.domain) {
            return self.fail("policy-violation", Some("this domain is blocked")).await;
        }
        if self.s2s.limits.is_blocked_for(&to.domain, &from.domain) {
            // the stream stays for the domains of ours that do not block it
            tracing::debug!(
                "XMPP s2s: a stanza from {} dropped: {} blocks it",
                from.domain,
                to.domain
            );
            return;
        }
        self.ours.insert(to.domain);
        if !self.within_rates(&from.domain).await {
            return;
        }
        // an iq's answer goes to the request that waits for it, which is no new work
        let answers = stanza.name() == "iq" && matches!(attr(&stanza, "type").as_str(), "result" | "error");
        let place = if answers {
            Place::default()
        } else {
            let mut stop = self.s2s.stopping();
            tokio::select! {
                place = self.s2s.router.place() => place,
                () = stopped(&mut stop) => return,
            }
        };
        self.s2s
            .deliver(&from.domain, renamespace(stanza, ns::SERVER, ns::CLIENT), place);
    }
}

// ---- outbound ----

/// How an outbound stream ended.
enum Ending {
    /// Closed by us for want of use.
    Idle,
    /// Closed by the remote, or the connection dropped.
    Closed,
    /// Federation stopped.
    Stopped,
    /// Never established, or the remote refused our domain: the stanzas waiting are returned with this condition.
    Failed(&'static str),
}

/// A stream connected, secured and maybe authenticated by SASL EXTERNAL.
struct Negotiated {
    xml: Xml,
    stream_id: String,
    external: bool,
}

/// Run `domain`'s outbound stream `id` for the pool: connect, authenticate and send what `rx` brings until it closes,
/// or the pool lets it go (`let_go` while it connects, the end of `rx` after).
pub(crate) async fn outbound(
    s2s: Arc<S2s>,
    domain: String,
    id: u64,
    mut rx: mpsc::Receiver<Cmd>,
    let_go: oneshot::Receiver<()>,
) {
    let started = Instant::now();
    let mut stop = s2s.stopping();
    let mut blocks = s2s.limits.blocks.changes();
    let negotiated = tokio::select! {
        negotiated = tokio::time::timeout(s2s.config.timeout, negotiate(&s2s, &domain)) => Some(match negotiated {
            Ok(Ok(negotiated)) => Ok(negotiated),
            Ok(Err(err)) => Err(("remote-server-not-found", err)),
            Err(_) => Err(("remote-server-timeout", "no answer within the timeout".to_string())),
        }),
        _ = let_go => Some(Err(("remote-server-timeout", "its place went to another domain".to_string()))),
        () = stopped(&mut stop) => None,
    };
    let mut queue = VecDeque::new();
    let ending = match negotiated {
        None => Ending::Stopped,
        Some(Err((condition, err))) => {
            tracing::info!("XMPP s2s: {domain} not reached: {err}");
            Ending::Failed(condition)
        }
        Some(Ok(negotiated)) => {
            let mut stream = Outgoing {
                s2s: Arc::clone(&s2s),
                domain: domain.clone(),
                xml: negotiated.xml,
                stream_id: negotiated.stream_id,
                authed: HashSet::new(),
                asked: HashMap::new(),
                queue: VecDeque::new(),
                verifies: HashMap::new(),
                last_active: Instant::now(),
                carried: false,
            };
            if negotiated.external {
                stream.authed.insert(s2s.primary());
            }
            let ending = stream.run(&mut rx, started, &mut stop, &mut blocks).await;
            queue = stream.queue;
            ending
        }
    };
    s2s.pool.remove(&domain, id);
    rx.close();
    let mut late = Vec::new();
    while let Ok(cmd) = rx.try_recv() {
        late.push(cmd);
    }
    finish(&s2s, &domain, ending, queue, late);
}

/// What becomes of what waited on a stream that ended: returned to its senders when the domain could not be reached
/// or refused us; what came after an idle or remote close goes to a new stream.
fn finish(s2s: &Arc<S2s>, domain: &str, ending: Ending, queue: VecDeque<Queued>, late: Vec<Cmd>) {
    let condition = match ending {
        Ending::Stopped => return,
        Ending::Failed(condition) => condition,
        Ending::Idle | Ending::Closed => "remote-server-not-found",
    };
    for queued in queue {
        s2s.bounce(domain, &queued.stanza, condition);
    }
    let resend = matches!(ending, Ending::Idle | Ending::Closed);
    for cmd in late {
        match cmd {
            Cmd::Stanza(Queued { stanza, .. }) if resend => {
                if let Err(err) = s2s.send(stanza.clone()) {
                    tracing::debug!("XMPP s2s: a stanza for {domain} not sent: {err}");
                    s2s.bounce(domain, &stanza, condition);
                }
            }
            Cmd::Stanza(queued) => s2s.bounce(domain, &queued.stanza, condition),
            verify @ Cmd::Verify { .. } if resend => {
                let _ = s2s.pool.submit(s2s, domain, verify);
            }
            // the asker takes a dropped reply as invalid
            Cmd::Verify { .. } => {}
        }
    }
}

/// Connect to `domain` at the first of its targets that takes a stream, secure it and try SASL EXTERNAL.
async fn negotiate(s2s: &Arc<S2s>, domain: &str) -> Result<Negotiated, String> {
    let mut random = resolve::random_below;
    let targets = resolve::targets(&*s2s.resolver, domain, &mut random).await;
    let mut last = "no address".to_string();
    for target in targets {
        let stream = match s2s.connector.connect(&target.host, target.port).await {
            Ok(stream) => stream,
            Err(err) => {
                last = format!("{}:{}: {err}", target.host, target.port);
                continue;
            }
        };
        let io = if target.direct_tls {
            match tls_connect(&s2s.tls.direct, domain, stream).await {
                Ok(io) => io,
                Err(err) => {
                    last = format!("{}:{}: {err}", target.host, target.port);
                    continue;
                }
            }
        } else {
            Io::Plain(stream)
        };
        match open(s2s, domain, io).await {
            Ok(negotiated) => return Ok(negotiated),
            Err(err) => last = format!("{}:{}: {err}", target.host, target.port),
        }
    }
    Err(last)
}

/// Open the stream over `io`: STARTTLS unless TLS is on (TLS is required), then SASL EXTERNAL when the remote offers
/// it and we present a certificate.
async fn open(s2s: &Arc<S2s>, domain: &str, io: Io) -> Result<Negotiated, String> {
    let primary = s2s.primary();
    // what comes back on our own stream is features and answers, no stanza
    let mut xml = Xml::new(io, s2s.config.max_stanza_bytes.min(framing::UNAUTHENTICATED_MAX));
    let mut external = false;
    let mut tried_external = false;
    loop {
        if !xml
            .raw(&framing::initial_stream_header(ns::SERVER, &primary, domain))
            .await
        {
            return Err("the stream header could not be written".to_string());
        }
        let header = match xml.next().await {
            Ok(Frame::Open(header)) => header,
            _ => return Err("no stream header came back".to_string()),
        };
        let stream_id = header.get("id").cloned().unwrap_or_default();
        let features = xml.next_element().await?;
        if !features.is("features", ns::STREAM) {
            return Err("no stream features came".to_string());
        }
        if !xml.io.is_tls() {
            if features.get_child("starttls", ns::TLS).is_none() {
                return Err("STARTTLS not offered, and TLS is required".to_string());
            }
            if !xml.send(&E::new("starttls", ns::TLS).build()).await {
                return Err("STARTTLS could not be written".to_string());
            }
            if !xml.next_element().await?.is("proceed", ns::TLS) {
                return Err("STARTTLS refused".to_string());
            }
            let Io::Plain(stream) = std::mem::replace(&mut xml.io, Io::Gone) else {
                return Err("STARTTLS over TLS".to_string());
            };
            xml.io = tls_connect(&s2s.tls.starttls, domain, stream).await?;
            xml.reset();
            continue;
        }
        // the remote's certificate checked before we authenticate to it: required, one that does not prove the domain
        // dialed ends the stream here
        let proven = cert::valid_for(domain, &xml.io.peer_certs(), &s2s.tls.roots);
        if !proven && s2s.config.require_valid_certs {
            return Err(format!(
                "the certificate of {domain} does not prove it, and valid certificates are required"
            ));
        }
        let offers_external = features.get_child("mechanisms", ns::SASL).is_some_and(|mechanisms| {
            mechanisms
                .children()
                .any(|mechanism| mechanism.is("mechanism", ns::SASL) && mechanism.text().trim() == "EXTERNAL")
        });
        if !external && !tried_external && s2s.tls.presents_cert && offers_external {
            tried_external = true;
            let authzid = base64::engine::general_purpose::STANDARD.encode(&primary);
            let auth = E::new("auth", ns::SASL).a("mechanism", "EXTERNAL").t(authzid).build();
            if !xml.send(&auth).await {
                return Err("SASL could not be written".to_string());
            }
            let answer = xml.next_element().await?;
            if answer.is("success", ns::SASL) {
                Counters::add(&s2s.counters.outbound_external);
                external = true;
                xml.reset();
                continue;
            }
            if !answer.is("failure", ns::SASL) {
                return Err("SASL EXTERNAL not answered".to_string());
            }
            tracing::debug!("XMPP s2s: {domain} refused SASL EXTERNAL; dialback next");
        }
        if !proven {
            tracing::debug!("XMPP s2s: the certificate of {domain} does not prove it; dialback rests on its DNS");
        }
        return Ok(Negotiated {
            xml,
            stream_id,
            external,
        });
    }
}

struct Outgoing {
    s2s: Arc<S2s>,
    domain: String,
    xml: Xml,
    stream_id: String,
    /// Our domains authenticated on the stream.
    authed: HashSet<String>,
    /// Our domains whose `<db:result>` waits for an answer, and since when.
    asked: HashMap<String, Instant>,
    /// Stanzas waiting for their domain to be authenticated.
    queue: VecDeque<Queued>,
    /// Dialback verifications asked of the remote, by (our domain, stream id).
    verifies: HashMap<(String, String), oneshot::Sender<bool>>,
    last_active: Instant,
    /// A stanza was given to it: it is not only for verifying.
    carried: bool,
}

impl Outgoing {
    async fn run(
        &mut self,
        rx: &mut mpsc::Receiver<Cmd>,
        started: Instant,
        stop: &mut watch::Receiver<bool>,
        blocks: &mut watch::Receiver<Lists>,
    ) -> Ending {
        let primary = self.s2s.primary();
        if !self.authed.contains(&primary) && !self.ask(&primary).await {
            return Ending::Closed;
        }
        let mut tick = tokio::time::interval(tick_every(&self.s2s));
        tick.tick().await;
        loop {
            tokio::select! {
                frame = self.xml.next() => match frame {
                    Ok(Frame::Element(element)) => {
                        if let Some(ending) = self.on_element(&element) {
                            self.xml.raw(framing::STREAM_FOOTER).await;
                            return ending;
                        }
                        // a domain the remote just accepted has stanzas waiting
                        let ours: Vec<String> = if self.queue.is_empty() {
                            Vec::new()
                        } else {
                            self.authed.iter().cloned().collect()
                        };
                        for domain in ours {
                            if !self.flush(&domain).await {
                                return Ending::Closed;
                            }
                        }
                    }
                    Ok(Frame::Close) => {
                        self.xml.raw(framing::STREAM_FOOTER).await;
                        return Ending::Closed;
                    }
                    Ok(Frame::Open(_)) | Err(End::Framing(_)) => {
                        self.xml.raw(framing::STREAM_FOOTER).await;
                        return Ending::Failed("remote-server-not-found");
                    }
                    Err(End::Gone) => return Ending::Closed,
                },
                cmd = rx.recv() => match cmd {
                    Some(Cmd::Stanza(queued)) => {
                        if !self.on_stanza(queued).await {
                            return Ending::Closed;
                        }
                    }
                    Some(Cmd::Verify { from, id, key, reply, .. }) => {
                        let request = dialback::verify_request(&from, &self.domain, &id, &key);
                        if !self.xml.send(&request).await {
                            return Ending::Closed;
                        }
                        self.last_active = Instant::now();
                        self.verifies.insert((from, id), reply);
                    }
                    None => {
                        self.xml.raw(framing::STREAM_FOOTER).await;
                        return Ending::Closed;
                    }
                },
                _ = tick.tick() => {
                    if let Some(ending) = self.on_tick(&primary, started) {
                        self.xml.raw(framing::STREAM_FOOTER).await;
                        return ending;
                    }
                }
                Ok(()) = blocks.changed() => {
                    if self.s2s.limits.is_blocked(&self.domain) {
                        self.xml.raw(framing::STREAM_FOOTER).await;
                        return Ending::Failed("remote-server-not-found");
                    }
                }
                () = stopped(stop) => {
                    self.xml.raw(framing::STREAM_FOOTER).await;
                    return Ending::Stopped;
                }
            }
        }
    }

    /// Send the `<db:result>` of our domain `ours`; false when the connection failed.
    async fn ask(&mut self, ours: &str) -> bool {
        let key = dialback::key(&self.s2s.config.dialback_secret, &self.domain, ours, &self.stream_id);
        self.asked.insert(ours.to_string(), Instant::now());
        self.xml.send(&dialback::result_request(ours, &self.domain, &key)).await
    }

    /// A stanza to send: now when its domain is authenticated, else queued and its domain asked for.
    async fn on_stanza(&mut self, queued: Queued) -> bool {
        self.carried = true;
        let ours = jids::parse(&attr(&queued.stanza, "from"))
            .map(|address| address.domain)
            .unwrap_or_default();
        if self.authed.contains(&ours) {
            return self.send_queued(queued).await;
        }
        self.queue.push_back(queued);
        if self.asked.contains_key(&ours) {
            return true;
        }
        self.ask(&ours).await
    }

    /// Send a queued stanza, whose domain is authenticated; false when the connection failed.
    async fn send_queued(&mut self, queued: Queued) -> bool {
        self.last_active = Instant::now();
        // its memory counts until it is written
        let Queued {
            stanza, held: _held, ..
        } = queued;
        self.xml.send(&renamespace(stanza, ns::CLIENT, ns::SERVER)).await
    }

    /// Send the queued stanzas of our domain `ours`, now authenticated.
    async fn flush(&mut self, ours: &str) -> bool {
        let mut rest = VecDeque::with_capacity(self.queue.len());
        let mut ready = Vec::new();
        for queued in self.queue.drain(..) {
            let from = jids::parse(&attr(&queued.stanza, "from")).map(|address| address.domain);
            if from.as_deref() == Some(ours) {
                ready.push(queued);
            } else {
                rest.push_back(queued);
            }
        }
        self.queue = rest;
        for queued in ready {
            if !self.send_queued(queued).await {
                return false;
            }
        }
        true
    }

    /// An element from the remote: the answers to our dialback requests, or a stream error. Some ending when the
    /// stream is to close.
    fn on_element(&mut self, element: &Element) -> Option<Ending> {
        if element.is("error", ns::STREAM) {
            tracing::info!("XMPP s2s: {} ended our stream: {}", self.domain, condition_of(element));
            return Some(Ending::Failed("remote-server-not-found"));
        }
        let answer = Dialback::parse(element)?;
        if answer.is_request() {
            // requests come over the remote's own stream to us
            return None;
        }
        match answer.kind {
            Kind::Result => {
                let ours = answer.to;
                // an answer counts for a request this stream made and waits for
                if self.asked.remove(&ours).is_none() {
                    tracing::debug!("XMPP s2s: {} answered dialback not asked of it", self.domain);
                    return None;
                }
                if answer.answer == "valid" {
                    if self.authed.insert(ours) {
                        Counters::add(&self.s2s.counters.outbound_dialback);
                    }
                    return None;
                }
                tracing::info!(
                    "XMPP s2s: {} refused dialback for {ours} ({})",
                    self.domain,
                    answer.answer
                );
                if ours == self.s2s.primary() {
                    return Some(Ending::Failed("remote-server-not-found"));
                }
                self.bounce_from(&ours, "remote-server-not-found");
            }
            Kind::Verify => {
                if let Some(reply) = self.verifies.remove(&(answer.to, answer.id)) {
                    let _ = reply.send(answer.answer == "valid");
                }
            }
        }
        None
    }

    /// Return the queued stanzas of our domain `ours` with `condition`.
    fn bounce_from(&mut self, ours: &str, condition: &str) {
        let s2s = Arc::clone(&self.s2s);
        let domain = self.domain.clone();
        self.queue.retain(|Queued { stanza, .. }| {
            let from = jids::parse(&attr(stanza, "from")).map(|address| address.domain);
            if from.as_deref() == Some(ours) {
                s2s.bounce(&domain, stanza, condition);
                false
            } else {
                true
            }
        });
    }

    /// The timeouts: our primary domain unauthenticated past the stream's timeout ends it; a queued stanza past the
    /// timeout is returned; an idle stream closes.
    fn on_tick(&mut self, primary: &str, started: Instant) -> Option<Ending> {
        let timeout = self.s2s.config.timeout;
        if !self.authed.contains(primary) && started.elapsed() > timeout {
            return Some(Ending::Failed("remote-server-timeout"));
        }
        let stale: Vec<String> = self
            .asked
            .iter()
            .filter(|(_, at)| at.elapsed() > timeout)
            .map(|(ours, _)| ours.clone())
            .collect();
        for ours in stale {
            self.asked.remove(&ours);
            self.bounce_from(&ours, "remote-server-timeout");
        }
        let s2s = Arc::clone(&self.s2s);
        let domain = self.domain.clone();
        self.queue.retain(|Queued { stanza, at, .. }| {
            if at.elapsed() > timeout {
                s2s.bounce(&domain, stanza, "remote-server-timeout");
                false
            } else {
                true
            }
        });
        self.verifies.retain(|_, reply| !reply.is_closed());
        let idle = if self.carried {
            self.s2s.config.idle
        } else {
            self.s2s.config.idle.min(VERIFY_IDLE)
        };
        if self.queue.is_empty() && self.verifies.is_empty() && self.last_active.elapsed() > idle {
            return Some(Ending::Idle);
        }
        None
    }
}
