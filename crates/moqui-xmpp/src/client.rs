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

//! An XMPP client of an account on another server (plans/archive/JMP-Chat.md J6): the `sms-jmp-client` bridge signs in to the
//! JID a person keeps elsewhere (where JMP knows it), as an app does, and its stanzas come and go on that stream.
//!
//! - **Where.** `_xmpps-client._tcp` (direct TLS) then `_xmpp-client._tcp` (STARTTLS) of the domain, then the domain
//!   on 5222 ([`places`]), as RFC 6120 and XEP-0368 have it.
//! - **TLS** always, checked by the caller's rustls client config (the public roots).
//! - **SASL.** SCRAM-SHA-256-PLUS (tls-exporter), SCRAM-SHA-256, SCRAM-SHA-1, then PLAIN, which only TLS carries;
//!   anything else is refused. A server's signature is checked.
//! - **Then** resource binding, message carbons (XEP-0280), and presence with a negative priority, so the person's own
//!   apps take what is sent to the bare JID first. [`ClientReader::next`] gives the stanzas; [`mam_query`] asks the
//!   account's archive (XEP-0313) for what came while the stream was down.
//!
//! - **Files**: the account's HTTP upload service (XEP-0363): [`disco_items`] and [`disco_info`] find it
//!   ([`upload_service`]), [`upload_request`] asks a slot, [`slot_of`] reads it; the caller PUTs the file.
//!
//! Stream management (XEP-0198) is not used: a dropped stream is opened again and the archive fills the gap.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use minidom::Element;
use rustls::pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadHalf, WriteHalf};
use tokio_rustls::client::TlsStream;
use tokio_rustls::TlsConnector;

use crate::framing::{self, Frame, StreamReader};
use crate::ns;
use crate::s2s::resolve::{order, random_below, Resolver};
use crate::session::xml::{attr, random_id, E};

/// The largest stanza the client reads.
const MAX_STANZA: usize = 1 << 20;
/// Message carbons (XEP-0280).
pub const CARBONS: &str = "urn:xmpp:carbons:2";

/// Why the client could not go on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientError {
    /// The connection or TLS failed, or the stream ended.
    Io(String),
    /// The server refused the account's password (or the mechanisms it offers are none the client takes).
    Auth(String),
    /// The server broke the protocol.
    Protocol(String),
    /// Nothing came in time.
    Timeout,
}

impl std::fmt::Display for ClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClientError::Io(why) => write!(f, "connection: {why}"),
            ClientError::Auth(why) => write!(f, "sign-in refused: {why}"),
            ClientError::Protocol(why) => write!(f, "protocol: {why}"),
            ClientError::Timeout => write!(f, "no answer in time"),
        }
    }
}

fn io(err: impl std::fmt::Display) -> ClientError {
    ClientError::Io(err.to_string())
}

/// The account and how to sign in.
#[derive(Clone)]
pub struct ClientConfig {
    /// The bare JID.
    pub jid: String,
    pub password: String,
    pub resource: String,
    /// Checks the server's certificate.
    pub tls: Arc<rustls::ClientConfig>,
    /// How long each step may take.
    pub timeout: Duration,
}

impl ClientConfig {
    fn domain(&self) -> String {
        self.jid.rsplit('@').next().unwrap_or("").to_lowercase()
    }

    fn localpart(&self) -> String {
        self.jid.split('@').next().unwrap_or("").to_string()
    }
}

/// A place to connect to: host, port, and whether TLS is direct (else STARTTLS).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub host: String,
    pub port: u16,
    pub direct: bool,
}

/// Where `domain`'s client service is, in order: its `_xmpps-client._tcp` records (direct TLS) and its
/// `_xmpp-client._tcp` ones by priority and weight, else the domain on 5222.
pub async fn places(domain: &str, resolver: &dyn Resolver) -> Vec<Place> {
    let mut places = Vec::new();
    for (service, direct) in [("_xmpps-client._tcp", true), ("_xmpp-client._tcp", false)] {
        if let Ok(records) = resolver.srv(&format!("{service}.{domain}")).await {
            let records = order(records, &mut |n| random_below(n));
            places.extend(
                records
                    .into_iter()
                    .filter(|record| record.target != "." && !record.target.is_empty())
                    .map(|record| Place {
                        host: record.target.trim_end_matches('.').to_string(),
                        port: record.port,
                        direct,
                    }),
            );
        }
    }
    if places.is_empty() {
        places.push(Place {
            host: domain.to_string(),
            port: 5222,
            direct: false,
        });
    }
    places
}

/// The client's stream while it is read and written in one place (negotiation).
struct Conn<S> {
    io: S,
    reader: StreamReader,
    queued: VecDeque<Frame>,
    timeout: Duration,
}

impl<S: AsyncRead + AsyncWrite + Unpin> Conn<S> {
    fn new(io: S, timeout: Duration) -> Conn<S> {
        Conn {
            io,
            reader: StreamReader::new(MAX_STANZA),
            queued: VecDeque::new(),
            timeout,
        }
    }

    async fn write(&mut self, text: &str) -> Result<(), ClientError> {
        self.io.write_all(text.as_bytes()).await.map_err(io)?;
        self.io.flush().await.map_err(io)
    }

    async fn frame(&mut self) -> Result<Frame, ClientError> {
        loop {
            if let Some(frame) = self.queued.pop_front() {
                return Ok(frame);
            }
            let mut buf = [0u8; 8192];
            let n = tokio::time::timeout(self.timeout, self.io.read(&mut buf))
                .await
                .map_err(|_| ClientError::Timeout)?
                .map_err(io)?;
            if n == 0 {
                return Err(ClientError::Io("the server closed the stream".to_string()));
            }
            let frames = self
                .reader
                .feed(&buf[..n])
                .map_err(|err| ClientError::Protocol(format!("{err:?}")))?;
            self.queued.extend(frames);
        }
    }

    /// The next element, after the stream's header.
    async fn element(&mut self) -> Result<Element, ClientError> {
        loop {
            match self.frame().await? {
                Frame::Open(_) => continue,
                Frame::Element(element) => {
                    if element.is("error", ns::STREAM) {
                        return Err(ClientError::Protocol(format!(
                            "stream error {}",
                            element.children().next().map_or("", Element::name)
                        )));
                    }
                    return Ok(element);
                }
                Frame::Close => return Err(ClientError::Io("the server closed the stream".to_string())),
            }
        }
    }

    /// Open a new stream to `domain`: its header, and the features the server sends.
    async fn open(&mut self, domain: &str) -> Result<Element, ClientError> {
        self.reader.reset();
        self.queued.clear();
        self.write(&framing::initial_stream_header(ns::CLIENT, "", domain))
            .await?;
        let features = self.element().await?;
        if !features.is("features", ns::STREAM) {
            return Err(ClientError::Protocol(format!(
                "no stream features, but {}",
                features.name()
            )));
        }
        Ok(features)
    }
}

/// A signed-in stream, read and written apart.
pub struct ClientReader<S> {
    io: ReadHalf<TlsStream<S>>,
    reader: StreamReader,
    queued: VecDeque<Element>,
}

pub struct ClientWriter<S> {
    io: WriteHalf<TlsStream<S>>,
}

/// A signed-in stream: the JID it is bound to, and its two halves.
pub struct ClientSession<S> {
    pub bound: String,
    pub reader: ClientReader<S>,
    pub writer: ClientWriter<S>,
}

impl<S: AsyncRead + AsyncWrite + Unpin> ClientReader<S> {
    /// The next stanza; an error when the stream ends.
    pub async fn next(&mut self) -> Result<Element, ClientError> {
        loop {
            if let Some(stanza) = self.queued.pop_front() {
                return Ok(stanza);
            }
            let mut buf = [0u8; 8192];
            let n = self.io.read(&mut buf).await.map_err(io)?;
            if n == 0 {
                return Err(ClientError::Io("the server closed the stream".to_string()));
            }
            for frame in self
                .reader
                .feed(&buf[..n])
                .map_err(|err| ClientError::Protocol(format!("{err:?}")))?
            {
                match frame {
                    Frame::Element(element) if element.is("error", ns::STREAM) => {
                        return Err(ClientError::Protocol(format!(
                            "stream error {}",
                            element.children().next().map_or("", Element::name)
                        )));
                    }
                    Frame::Element(element) => self.queued.push_back(element),
                    Frame::Open(_) => {}
                    Frame::Close => return Err(ClientError::Io("the server closed the stream".to_string())),
                }
            }
        }
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> ClientWriter<S> {
    pub async fn send(&mut self, stanza: &Element) -> Result<(), ClientError> {
        self.io.write_all(framing::write(stanza).as_bytes()).await.map_err(io)?;
        self.io.flush().await.map_err(io)
    }

    /// End the stream.
    pub async fn close(&mut self) {
        let _ = self.io.write_all(b"</stream:stream>").await;
        let _ = self.io.shutdown().await;
    }
}

/// The tls-exporter channel binding of a TLS connection (RFC 9266).
fn exporter<S>(tls: &TlsStream<S>) -> Option<Vec<u8>> {
    let mut out = vec![0u8; 32];
    tls.get_ref()
        .1
        .export_keying_material(&mut out, b"EXPORTER-Channel-Binding", None)
        .ok()?;
    Some(out)
}

/// Sign in to `config`'s account over `io`, a connection to `place`: TLS (direct, or after STARTTLS), SASL, binding,
/// carbons and presence.
///
/// # Errors
///
/// Returns why it could not.
pub async fn sign_in<S>(io: S, place: &Place, config: &ClientConfig) -> Result<ClientSession<S>, ClientError>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let domain = config.domain();
    let mut tls_config = (*config.tls).clone();
    tls_config.alpn_protocols = if place.direct {
        vec![b"xmpp-client".to_vec()]
    } else {
        Vec::new()
    };
    let connector = TlsConnector::from(Arc::new(tls_config));
    let name = ServerName::try_from(domain.clone()).map_err(|err| ClientError::Protocol(err.to_string()))?;
    let io = if place.direct {
        io
    } else {
        // STARTTLS on the plain stream first
        let mut plain = Conn::new(io, config.timeout);
        let features = plain.open(&domain).await?;
        if features.get_child("starttls", ns::TLS).is_none() {
            return Err(ClientError::Protocol("the server offers no STARTTLS".to_string()));
        }
        plain
            .write("<starttls xmlns='urn:ietf:params:xml:ns:xmpp-tls'/>")
            .await?;
        let proceed = plain.element().await?;
        if proceed.name() != "proceed" {
            return Err(ClientError::Protocol("STARTTLS refused".to_string()));
        }
        plain.io
    };
    let tls = tokio::time::timeout(config.timeout, connector.connect(name, io))
        .await
        .map_err(|_| ClientError::Timeout)?
        .map_err(|err| ClientError::Io(format!("TLS: {err}")))?;
    let binding = exporter(&tls);
    let mut conn = Conn::new(tls, config.timeout);
    let features = conn.open(&domain).await?;
    authenticate(&mut conn, &features, config, binding).await?;
    let features = conn.open(&domain).await?;
    if features.get_child("bind", ns::BIND).is_none() {
        return Err(ClientError::Protocol("the server offers no binding".to_string()));
    }
    let bind_id = random_id();
    let bind = E::new("iq", ns::CLIENT)
        .a("type", "set")
        .a("id", bind_id.clone())
        .c(E::new("bind", ns::BIND).c(E::new("resource", ns::BIND).t(config.resource.clone())))
        .build();
    conn.write(&framing::write(&bind)).await?;
    let bound = loop {
        let answer = conn.element().await?;
        if answer.name() == "iq" && attr(&answer, "id") == bind_id {
            if attr(&answer, "type") != "result" {
                return Err(ClientError::Protocol("binding refused".to_string()));
            }
            break answer
                .get_child("bind", ns::BIND)
                .and_then(|bind| bind.get_child("jid", ns::BIND))
                .map(Element::text)
                .unwrap_or_default();
        }
    };
    let carbons = E::new("iq", ns::CLIENT)
        .a("type", "set")
        .a("id", random_id())
        .c(E::new("enable", CARBONS))
        .build();
    conn.write(&framing::write(&carbons)).await?;
    // available, below the person's own apps
    let presence = E::new("presence", ns::CLIENT)
        .c(E::new("priority", ns::CLIENT).t("-1"))
        .build();
    conn.write(&framing::write(&presence)).await?;
    let queued: VecDeque<Element> = conn
        .queued
        .drain(..)
        .filter_map(|frame| match frame {
            Frame::Element(element) => Some(element),
            _ => None,
        })
        .collect();
    let (read, write) = tokio::io::split(conn.io);
    Ok(ClientSession {
        bound,
        reader: ClientReader {
            io: read,
            reader: conn.reader,
            queued,
        },
        writer: ClientWriter { io: write },
    })
}

/// SASL: the best of the mechanisms the server offers that the client takes.
async fn authenticate<S: AsyncRead + AsyncWrite + Unpin>(
    conn: &mut Conn<S>,
    features: &Element,
    config: &ClientConfig,
    binding: Option<Vec<u8>>,
) -> Result<(), ClientError> {
    let offered: Vec<String> = features
        .get_child("mechanisms", ns::SASL)
        .map(|mechanisms| mechanisms.children().map(Element::text).collect())
        .unwrap_or_default();
    let has = |name: &str| offered.iter().any(|offer| offer == name);
    let user = config.localpart();
    let (mechanism, mut scram, first) = if has("SCRAM-SHA-256-PLUS") && binding.is_some() {
        let (scram, first) = Scram::new(Hash::Sha256, &user, &config.password, binding);
        ("SCRAM-SHA-256-PLUS", Some(scram), first)
    } else if has("SCRAM-SHA-256") {
        let (scram, first) = Scram::new(Hash::Sha256, &user, &config.password, None);
        ("SCRAM-SHA-256", Some(scram), first)
    } else if has("SCRAM-SHA-1") {
        let (scram, first) = Scram::new(Hash::Sha1, &user, &config.password, None);
        ("SCRAM-SHA-1", Some(scram), first)
    } else if has("PLAIN") {
        // only over TLS, which the stream always is here
        ("PLAIN", None, format!("\0{user}\0{}", config.password).into_bytes())
    } else {
        return Err(ClientError::Auth(format!(
            "no mechanism the client takes: {}",
            offered.join(", ")
        )));
    };
    conn.write(&format!(
        "<auth xmlns='{}' mechanism='{mechanism}'>{}</auth>",
        ns::SASL,
        STANDARD.encode(first)
    ))
    .await?;
    // SCRAM has one challenge
    let mut challenged = false;
    loop {
        let answer = conn.element().await?;
        match answer.name() {
            "challenge" if challenged => return Err(ClientError::Protocol("a second challenge".to_string())),
            "challenge" => {
                challenged = true;
                let challenge = STANDARD
                    .decode(answer.text().trim())
                    .map_err(|err| ClientError::Protocol(err.to_string()))?;
                let Some(scram) = scram.as_mut() else {
                    return Err(ClientError::Protocol("a challenge to PLAIN".to_string()));
                };
                let response = scram
                    .respond(&challenge)
                    .ok_or_else(|| ClientError::Auth("the server's challenge is not one".to_string()))?;
                conn.write(&format!(
                    "<response xmlns='{}'>{}</response>",
                    ns::SASL,
                    STANDARD.encode(response)
                ))
                .await?;
            }
            "success" => {
                if let Some(scram) = &scram {
                    let last = STANDARD.decode(answer.text().trim()).unwrap_or_default();
                    if !scram.verify(&last) {
                        return Err(ClientError::Auth("the server's signature is wrong".to_string()));
                    }
                }
                return Ok(());
            }
            "failure" => {
                return Err(ClientError::Auth(
                    answer.children().next().map_or("refused", Element::name).to_string(),
                ))
            }
            other => return Err(ClientError::Protocol(format!("{other} during SASL"))),
        }
    }
}

/// SCRAM's hash.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hash {
    Sha1,
    Sha256,
}

impl Hash {
    fn hmac(self, key: &[u8], data: &[u8]) -> Vec<u8> {
        use hmac::{Hmac, KeyInit, Mac};
        match self {
            Hash::Sha1 => {
                let mut mac = Hmac::<sha1::Sha1>::new_from_slice(key).expect("any key length");
                mac.update(data);
                mac.finalize().into_bytes().to_vec()
            }
            Hash::Sha256 => {
                let mut mac = Hmac::<sha2::Sha256>::new_from_slice(key).expect("any key length");
                mac.update(data);
                mac.finalize().into_bytes().to_vec()
            }
        }
    }

    fn digest(self, data: &[u8]) -> Vec<u8> {
        use sha2::Digest;
        match self {
            Hash::Sha1 => sha1::Sha1::digest(data).to_vec(),
            Hash::Sha256 => sha2::Sha256::digest(data).to_vec(),
        }
    }

    fn salted(self, password: &[u8], salt: &[u8], iterations: u32) -> Vec<u8> {
        match self {
            Hash::Sha1 => {
                let mut out = [0u8; 20];
                pbkdf2::pbkdf2_hmac::<sha1::Sha1>(password, salt, iterations, &mut out);
                out.to_vec()
            }
            Hash::Sha256 => {
                let mut out = [0u8; 32];
                pbkdf2::pbkdf2_hmac::<sha2::Sha256>(password, salt, iterations, &mut out);
                out.to_vec()
            }
        }
    }
}

/// The client's side of SCRAM (RFC 5802, RFC 7677), over either hash.
pub struct Scram {
    hash: Hash,
    password: String,
    gs2_header: String,
    binding: Option<Vec<u8>>,
    bare: String,
    client_nonce: String,
    server_signature: Option<Vec<u8>>,
}

impl Scram {
    /// A client-first message for `username`; with `binding` (the tls-exporter) it is for the PLUS mechanism.
    pub fn new(hash: Hash, username: &str, password: &str, binding: Option<Vec<u8>>) -> (Scram, Vec<u8>) {
        let client_nonce = random_id() + &random_id();
        let gs2_header = if binding.is_some() { "p=tls-exporter,," } else { "n,," }.to_string();
        let escaped = username.replace('=', "=3D").replace(',', "=2C");
        let bare = format!("n={escaped},r={client_nonce}");
        let first = format!("{gs2_header}{bare}").into_bytes();
        (
            Scram {
                hash,
                password: password.to_string(),
                gs2_header,
                binding,
                bare,
                client_nonce,
                server_signature: None,
            },
            first,
        )
    }

    /// The client-final message for the server-first one; `None` for one that is not, or whose nonce is not ours.
    pub fn respond(&mut self, server_first: &[u8]) -> Option<Vec<u8>> {
        let text = std::str::from_utf8(server_first).ok()?;
        let (mut nonce, mut salt, mut iterations) = (None, None, None);
        for attribute in text.split(',') {
            if let Some(value) = attribute.strip_prefix("r=") {
                nonce = Some(value.to_string());
            } else if let Some(value) = attribute.strip_prefix("s=") {
                salt = STANDARD.decode(value).ok();
            } else if let Some(value) = attribute.strip_prefix("i=") {
                iterations = value.parse::<u32>().ok();
            }
        }
        let (nonce, salt, iterations) = (nonce?, salt?, iterations?);
        if !nonce.starts_with(&self.client_nonce) || iterations == 0 || iterations > 1_000_000 {
            return None;
        }
        let mut binding = self.gs2_header.clone().into_bytes();
        if let Some(data) = &self.binding {
            binding.extend_from_slice(data);
        }
        let without_proof = format!("c={},r={nonce}", STANDARD.encode(binding));
        let auth_message = format!("{},{text},{without_proof}", self.bare);
        let salted = self.hash.salted(self.password.as_bytes(), &salt, iterations);
        let client_key = self.hash.hmac(&salted, b"Client Key");
        let stored_key = self.hash.digest(&client_key);
        let signature = self.hash.hmac(&stored_key, auth_message.as_bytes());
        let proof: Vec<u8> = client_key.iter().zip(&signature).map(|(k, s)| k ^ s).collect();
        let server_key = self.hash.hmac(&salted, b"Server Key");
        self.server_signature = Some(self.hash.hmac(&server_key, auth_message.as_bytes()));
        Some(format!("{without_proof},p={}", STANDARD.encode(proof)).into_bytes())
    }

    /// Whether the server-final message carries the server's signature.
    pub fn verify(&self, server_final: &[u8]) -> bool {
        let Some(expected) = &self.server_signature else {
            return false;
        };
        let Some(given) = std::str::from_utf8(server_final)
            .ok()
            .and_then(|text| text.strip_prefix("v="))
            .and_then(|value| STANDARD.decode(value).ok())
        else {
            return false;
        };
        given.len() == expected.len() && given.iter().zip(expected).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
    }
}

/// An archive query (XEP-0313) of the account's messages after archive id `after` (or, with none, since `start`, an
/// XEP-0082 time), at most `max`: the iq, and its query id, which each result names.
pub fn mam_query(after: Option<&str>, start: Option<&str>, max: u32) -> (Element, String) {
    let query_id = random_id();
    let mut query = E::new("query", ns::MAM).a("queryid", query_id.clone());
    if let Some(start) = start.filter(|_| after.is_none()) {
        query = query.c(E::new("x", ns::DATA)
            .a("type", "submit")
            .c(E::new("field", ns::DATA)
                .a("var", "FORM_TYPE")
                .a("type", "hidden")
                .c(E::new("value", ns::DATA).t(ns::MAM)))
            .c(E::new("field", ns::DATA)
                .a("var", "start")
                .c(E::new("value", ns::DATA).t(start.to_string()))));
    }
    let mut set = E::new("set", ns::RSM).c(E::new("max", ns::RSM).t(max.to_string()));
    if let Some(after) = after {
        set = set.c(E::new("after", ns::RSM).t(after.to_string()));
    }
    query = query.c(set);
    let iq = E::new("iq", ns::CLIENT)
        .a("type", "set")
        .a("id", random_id())
        .c(query)
        .build();
    (iq, query_id)
}

/// Whether the server of the account `account` (a bare JID) sent `message` for the account itself, as it sends carbons
/// and archive results: from no one or from that bare JID. What anyone else wraps in one is theirs, not the account's
/// (XEP-0280, Security Considerations).
fn from_account(message: &Element, account: &str) -> bool {
    let from = attr(message, "from");
    from.is_empty() || from.eq_ignore_ascii_case(account)
}

/// An archived message of query `query_id` in `message`, from the archive of `account` (a bare JID): the message and
/// its archive id.
pub fn mam_result(message: &Element, query_id: &str, account: &str) -> Option<(Element, String)> {
    if !from_account(message, account) {
        return None;
    }
    let result = message.get_child("result", ns::MAM)?;
    if attr(result, "queryid") != query_id {
        return None;
    }
    let archived = result
        .get_child("forwarded", ns::FORWARD)?
        .get_child("message", ns::CLIENT)?
        .clone();
    Some((archived, attr(result, "id")))
}

/// When an archived message of query `query_id` in `message`, from the archive of `account` (a bare JID), was sent: the
/// stamp the archive gives it (XEP-0203).
pub fn mam_stamp(message: &Element, query_id: &str, account: &str) -> Option<String> {
    mam_result(message, query_id, account)?;
    let forwarded = message
        .get_child("result", ns::MAM)?
        .get_child("forwarded", ns::FORWARD)?;
    Some(attr(forwarded.get_child("delay", ns::DELAY)?, "stamp")).filter(|stamp| !stamp.is_empty())
}

/// The message a carbon (XEP-0280) carries: `received` (sent to another of the account's resources) or `sent` (one of
/// them sent it), and the message; `None` for no carbon, and for one that is not from `account` (a bare JID) itself.
pub fn carbon(message: &Element, account: &str) -> Option<(&'static str, Element)> {
    if !from_account(message, account) {
        return None;
    }
    for kind in ["received", "sent"] {
        if let Some(wrapper) = message.get_child(kind, CARBONS) {
            let inner = wrapper
                .get_child("forwarded", ns::FORWARD)?
                .get_child("message", ns::CLIENT)?
                .clone();
            return Some((if kind == "received" { "received" } else { "sent" }, inner));
        }
    }
    None
}

/// The archive id the account's server gave a live message (XEP-0359, a `stanza-id` by the account's bare JID `by`),
/// where the next catch-up starts after.
pub fn stanza_id(message: &Element, by: &str) -> Option<String> {
    message
        .children()
        .filter(|child| child.is("stanza-id", ns::SID))
        .find(|child| attr(child, "by").eq_ignore_ascii_case(by))
        .map(|child| attr(child, "id"))
        .filter(|id| !id.is_empty())
}

/// A disco#items (XEP-0030) iq to `to`: the account's server's services, where its HTTP upload is.
pub fn disco_items(id: &str, to: &str) -> Element {
    E::new("iq", ns::CLIENT)
        .a("type", "get")
        .a("id", id.to_string())
        .a("to", to.to_string())
        .c(E::new("query", ns::DISCO_ITEMS))
        .build()
}

/// A disco#info (XEP-0030) iq to `to`.
pub fn disco_info(id: &str, to: &str) -> Element {
    E::new("iq", ns::CLIENT)
        .a("type", "get")
        .a("id", id.to_string())
        .a("to", to.to_string())
        .c(E::new("query", ns::DISCO_INFO))
        .build()
}

/// The JIDs of a disco#items answer's items.
pub fn items_of(answer: &Element) -> Vec<String> {
    answer
        .get_child("query", ns::DISCO_ITEMS)
        .map(|query| {
            query
                .children()
                .filter(|item| item.is("item", ns::DISCO_ITEMS))
                .map(|item| attr(item, "jid"))
                .filter(|jid| !jid.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// Whether a disco#info answer is an HTTP upload service (XEP-0363): its largest file in bytes (0 when it names none);
/// `None` for another entity.
pub fn upload_service(answer: &Element) -> Option<u64> {
    let query = answer.get_child("query", ns::DISCO_INFO)?;
    let upload = query
        .children()
        .any(|feature| feature.is("feature", ns::DISCO_INFO) && attr(feature, "var") == ns::UPLOAD);
    if !upload {
        return None;
    }
    let max = query
        .children()
        .filter(|x| x.is("x", ns::DATA))
        .map(crate::commands::Form::parse)
        .find(|form| form.field("FORM_TYPE").is_some_and(|field| field.value() == ns::UPLOAD))
        .and_then(|form| {
            form.field("max-file-size")
                .and_then(|field| field.value().trim().parse().ok())
        })
        .unwrap_or(0);
    Some(max)
}

/// An upload slot's request (XEP-0363) of service `service` for a file.
pub fn upload_request(id: &str, service: &str, file_name: &str, size: u64, content_type: &str) -> Element {
    let mut request = E::new("request", ns::UPLOAD)
        .a("filename", file_name.to_string())
        .a("size", size.to_string());
    if !content_type.is_empty() {
        request = request.a("content-type", content_type.to_string());
    }
    E::new("iq", ns::CLIENT)
        .a("type", "get")
        .a("id", id.to_string())
        .a("to", service.to_string())
        .c(request)
        .build()
}

/// An upload slot (XEP-0363): where the file is PUT, with the headers the service asks for (only `Authorization`,
/// `Cookie` and `Expires`, as the XEP allows), and where it is then got.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slot {
    pub put: String,
    pub headers: Vec<(String, String)>,
    pub get: String,
}

/// The slot of an upload request's answer; `None` for a refusal, or URLs that are not https.
pub fn slot_of(answer: &Element) -> Option<Slot> {
    let slot = answer.get_child("slot", ns::UPLOAD)?;
    let put = slot.get_child("put", ns::UPLOAD)?;
    let get = attr(slot.get_child("get", ns::UPLOAD)?, "url");
    let put_url = attr(put, "url");
    if !put_url.starts_with("https://") || !get.starts_with("https://") {
        return None;
    }
    let headers = put
        .children()
        .filter(|header| header.is("header", ns::UPLOAD))
        .filter_map(|header| {
            let name = attr(header, "name");
            let allowed = ["Authorization", "Cookie", "Expires"]
                .iter()
                .find(|allowed| allowed.eq_ignore_ascii_case(&name))?;
            let value: String = header.text().chars().filter(|c| *c != '\r' && *c != '\n').collect();
            Some(((*allowed).to_string(), value))
        })
        .collect();
    Some(Slot {
        put: put_url,
        headers,
        get,
    })
}

#[cfg(test)]
#[path = "client_tests.rs"]
mod tests;
