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

//! The Postgres frontend/backend protocol (version 3) over a blocking socket, for [`super::postgres`].
//!
//! Messages are encoded into one write buffer and sent with one write; replies are read into one read buffer. A
//! round trip is then a write and a read, where an async client adds readiness polls and wakeups. Every request ends
//! with `Sync`, so each has its own `ReadyForQuery` and a failed one does not take the next down with it, and a
//! request can be left unanswered ([`Wire::queue`]): its reply is read, and its failure kept, by the next call that
//! waits. The encoding and the parsing of messages, and SCRAM, are `postgres-protocol`'s.
//!
//! Network waits are bounded (plans/archive/High-Level-Review.md HL-019): a connection, its TLS handshake and its startup
//! finish within [`CONNECT_TIMEOUT`], a cancel within [`CANCEL_TIMEOUT`], a read in a transaction within the time the
//! manager sets ([`Wire::set_read_timeout`]), and a TCP connection has keepalive on, so a host that stops answering
//! without a reset is noticed.

use std::collections::VecDeque;
use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;
#[cfg(unix)]
use std::os::unix::net::UnixStream;
#[cfg(unix)]
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::BytesMut;
use fallible_iterator::FallibleIterator;
use moqui_core::driver::{AddressGuard, ColumnOrigin, DbRow};
use moqui_lib::error::Error;
use postgres_protocol::authentication::sasl::{ChannelBinding, ScramSha256, SCRAM_SHA_256};
use postgres_protocol::message::backend::{
    DataRowBody, ErrorFields, Message, ParameterDescriptionBody, RowDescriptionBody,
};
use postgres_protocol::message::frontend;
use postgres_types::{Kind, Type};

/// Requests sent and not waited for that may be unanswered. A queue past this waits for the older half.
const PIPELINE_DEPTH: usize = 256;
/// A connection that read from its server more recently than this was alive then, and is not peeked at.
const QUIET_BEFORE_PEEK: Duration = Duration::from_millis(20);
/// Bytes asked of the socket at a time.
const READ_CHUNK: usize = 16 * 1024;
/// How long a write waits for room before it reads what the server sent meanwhile (see [`Wire::send_all`]).
const SEND_WAIT: Duration = Duration::from_millis(2);
/// The most a connection, with its TLS handshake and its startup and sign-in, takes.
pub(super) const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// The most a cancel request, on a connection of its own, takes.
pub(super) const CANCEL_TIMEOUT: Duration = Duration::from_secs(5);
/// TCP keepalive: probes start after this much quiet, and go this often.
const KEEPALIVE_IDLE: Duration = Duration::from_secs(60);
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(10);
/// Every result column comes in binary.
const BINARY: i16 = 1;
const TEXT: i16 = 0;

/// Where a connection goes. TLS is for TCP only.
#[derive(Clone)]
pub(super) enum Endpoint {
    #[cfg(unix)]
    Unix(PathBuf),
    Tcp {
        host: String,
        port: u16,
        tls: Option<Arc<rustls::ClientConfig>>,
        /// The addresses `host` may resolve to; TLS still checks the certificate for `host`.
        guard: AddressGuard,
    },
}

/// A result column of a statement.
pub(super) struct Column {
    /// Shared by the rows of the statement.
    pub(super) name: Arc<str>,
    pub(super) ty: Type,
}

/// The result columns of a statement, and the table column each comes from (`RowDescription`'s table oid and
/// attribute number, plans/archive/Tools-Database.md 9.5), both shared by its rows.
#[derive(Clone)]
pub(super) struct Columns {
    pub(super) list: Arc<[Column]>,
    origins: Option<Arc<[Option<ColumnOrigin>]>>,
}

impl Default for Columns {
    fn default() -> Self {
        Self {
            list: Arc::new([]),
            origins: None,
        }
    }
}

/// What a prepared statement takes and gives.
pub(super) struct Described {
    pub(super) params: Vec<Type>,
    pub(super) columns: Columns,
}

/// Parameter `index`'s bytes, written into the message in the format the request names for it; `false` for a NULL.
pub(super) type Encode<'a> = &'a mut dyn FnMut(usize, &mut BytesMut) -> Result<bool, Error>;
/// One result cell from its type and bytes (`None` for a SQL NULL).
pub(super) type Decode<'a> = &'a dyn Fn(&Type, Option<&[u8]>) -> Result<moqui_lib::object::Value, Error>;

/// Which `Describe` a request carries.
enum Describe {
    None,
    /// Of the statement it parses: its parameter types and columns, for later runs.
    Statement,
    /// Of the portal it binds: the columns of its rows.
    Portal,
}

/// What the reply to an unanswered request must hold.
enum Expect {
    /// A simple query, its rows unread.
    Simple { context: &'static str },
    /// An execute: a failure, or `zero_rows` as the error when it changed no row. `missing` is the error of a statement
    /// the server failed for changing no row ([`Wire::send_checked_update`]).
    Execute {
        zero_rows: Option<String>,
        missing: Option<String>,
    },
    /// The close of a prepared statement the cache let go.
    Close,
}

/// The SQLSTATE of the failure [`checked_update_sql`] makes for an update that changed no row (`division_by_zero`).
const NO_ROW_CHANGED: &str = "22012";

/// An `UPDATE` the server fails when it changes no row: the count of the rows it changed divides one, so none is a
/// `division_by_zero` ([`NO_ROW_CHANGED`]), which fails the transaction as any failed statement does.
pub(super) fn checked_update_sql(update: &str) -> String {
    format!("WITH moqui_changed AS ({update} RETURNING 1) SELECT 1 / COUNT(*) FROM moqui_changed")
}

pub(super) struct Wire {
    stream: Stream,
    read: BytesMut,
    write: BytesMut,
    /// Oldest first. Replies come in the order the requests were sent.
    pending: VecDeque<Expect>,
    /// The first failure among `pending`, for the next call that waits.
    failed: Option<Error>,
    notifications: VecDeque<String>,
    /// The connection failed or ended.
    dead: bool,
    /// When bytes last came from the server.
    last_read: Instant,
    process_id: i32,
    secret_key: i32,
    /// While connecting: when the startup must be done by. Each read waits at most what is left.
    handshake_deadline: Option<Instant>,
    /// The longest a read waits after the startup ([`Wire::set_read_timeout`]); `None` waits as long as it takes.
    read_timeout: Option<Duration>,
    /// Requests went out since the last read that waited, so the next one is a waited round trip
    /// ([`moqui_core::driver::note_round_trip`]).
    sent: bool,
    /// The most bytes of rows one reply may bring ([`max_reply_bytes`]); past it the rest are read and dropped and
    /// the request fails (SEC-DAT-94).
    max_reply_bytes: usize,
}

/// What failed a request: the server, or this side while reading the reply (a cell that does not decode).
enum Failure {
    Db(DbError),
    Local(Error),
}

impl Failure {
    fn into_error(self, context: &str) -> Error {
        match self {
            Failure::Db(db) => db.into_error(context),
            Failure::Local(err) => err,
        }
    }
}

/// The parts of the server's `ErrorResponse` a message shows, as `tokio_postgres`'s `DbError` showed them.
#[derive(Debug)]
pub(super) struct DbError {
    /// The SQLSTATE.
    code: String,
    severity: String,
    message: String,
    detail: Option<String>,
    hint: Option<String>,
}

/// The DETAIL and HINT lines are indented: diagnostic lines, which the server log keeps and the text a client is given
/// leaves out (`client_text`), since a DETAIL holds a row's values as written (`Failing row contains (...)`, a key's
/// value) (SEC-DAT-95).
impl std::fmt::Display for DbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "db error: {}: {}", self.severity, self.message)?;
        if let Some(detail) = &self.detail {
            write!(f, "\n  DETAIL: {detail}")?;
        }
        if let Some(hint) = &self.hint {
            write!(f, "\n  HINT: {hint}")?;
        }
        Ok(())
    }
}

impl std::error::Error for DbError {}

impl DbError {
    fn parse(mut fields: ErrorFields<'_>) -> Self {
        let mut error = DbError {
            code: String::new(),
            severity: String::new(),
            message: String::new(),
            detail: None,
            hint: None,
        };
        while let Ok(Some(field)) = fields.next() {
            let value = || String::from_utf8_lossy(field.value_bytes()).into_owned();
            match field.type_() {
                b'S' => error.severity = value(),
                b'C' => error.code = value(),
                b'M' => error.message = value(),
                b'D' => error.detail = Some(value()),
                b'H' => error.hint = Some(value()),
                _ => {}
            }
        }
        error
    }

    /// `postgres {context}: {message}`, the server's message as the text and the whole of it as the source.
    fn into_error(self, context: &str) -> Error {
        Error::new(format!("postgres {context}: {}", self.message)).with_source(self)
    }
}

enum Stream {
    #[cfg(unix)]
    Unix(UnixStream),
    Tcp(TcpStream),
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
}

impl Stream {
    /// Connect, and for TLS negotiate, by `deadline`.
    fn open(endpoint: &Endpoint, deadline: Instant) -> Result<Self, Error> {
        match endpoint {
            #[cfg(unix)]
            Endpoint::Unix(path) => UnixStream::connect(path)
                .map(Stream::Unix)
                .map_err(|err| io_error(&format!("connect {}", path.display()), err)),
            Endpoint::Tcp { host, port, tls, guard } => {
                let tcp = connect_tcp(host, *port, *guard, deadline)?;
                match tls {
                    None => Ok(Stream::Tcp(tcp)),
                    Some(config) => {
                        // the handshake's reads and writes wait at most what is left, then wait as before
                        let left = remaining(deadline, "connect")?;
                        tcp.set_read_timeout(Some(left))
                            .and_then(|()| tcp.set_write_timeout(Some(left)))
                            .map_err(|err| io_error("connect", err))?;
                        let stream = negotiate_tls(tcp, host, config)?;
                        stream
                            .set_read_timeout(None)
                            .and_then(|()| stream.set_write_timeout(None))
                            .map_err(|err| io_error("connect", err))?;
                        Ok(stream)
                    }
                }
            }
        }
    }

    fn set_read_timeout(&self, timeout: Option<Duration>) -> std::io::Result<()> {
        match self {
            #[cfg(unix)]
            Stream::Unix(stream) => stream.set_read_timeout(timeout),
            Stream::Tcp(stream) => stream.set_read_timeout(timeout),
            Stream::Tls(stream) => stream.sock.set_read_timeout(timeout),
        }
    }

    fn set_write_timeout(&self, timeout: Option<Duration>) -> std::io::Result<()> {
        match self {
            #[cfg(unix)]
            Stream::Unix(stream) => stream.set_write_timeout(timeout),
            Stream::Tcp(stream) => stream.set_write_timeout(timeout),
            Stream::Tls(stream) => stream.sock.set_write_timeout(timeout),
        }
    }

    fn set_nonblocking(&self, on: bool) -> std::io::Result<()> {
        match self {
            #[cfg(unix)]
            Stream::Unix(stream) => stream.set_nonblocking(on),
            Stream::Tcp(stream) => stream.set_nonblocking(on),
            Stream::Tls(stream) => stream.sock.set_nonblocking(on),
        }
    }

    /// What the server has sent that can be read without waiting, onto `out`; with TLS the records are read and
    /// decrypted here, as `StreamOwned::read` would first try to finish the write that is waiting for room. False when
    /// the server closed the connection.
    fn read_waiting(&mut self, out: &mut BytesMut) -> std::io::Result<bool> {
        self.set_nonblocking(true)?;
        let read = self.read_waiting_nonblocking(out);
        let restored = self.set_nonblocking(false);
        let open = read?;
        restored?;
        Ok(open)
    }

    fn read_waiting_nonblocking(&mut self, out: &mut BytesMut) -> std::io::Result<bool> {
        let mut chunk = [0u8; READ_CHUNK];
        loop {
            let read = match self {
                Stream::Tls(stream) => match stream.conn.read_tls(&mut stream.sock) {
                    Ok(0) => Ok(0),
                    Ok(_) => {
                        stream
                            .conn
                            .process_new_packets()
                            .map_err(|err| std::io::Error::new(ErrorKind::InvalidData, err))?;
                        loop {
                            match stream.conn.reader().read(&mut chunk) {
                                Ok(0) => break,
                                Ok(count) => out.extend_from_slice(&chunk[..count]),
                                Err(err) if err.kind() == ErrorKind::WouldBlock => break,
                                Err(err) => return Err(err),
                            }
                        }
                        continue;
                    }
                    Err(err) => Err(err),
                },
                _ => self.read(&mut chunk),
            };
            match read {
                Ok(0) => return Ok(false),
                Ok(count) => out.extend_from_slice(&chunk[..count]),
                Err(err) if err.kind() == ErrorKind::WouldBlock => return Ok(true),
                Err(err) if err.kind() == ErrorKind::Interrupted => {}
                Err(err) => return Err(err),
            }
        }
    }
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            #[cfg(unix)]
            Stream::Unix(stream) => stream.read(buf),
            Stream::Tcp(stream) => stream.read(buf),
            Stream::Tls(stream) => stream.read(buf),
        }
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            #[cfg(unix)]
            Stream::Unix(stream) => stream.write(buf),
            Stream::Tcp(stream) => stream.write(buf),
            Stream::Tls(stream) => stream.write(buf),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            #[cfg(unix)]
            Stream::Unix(stream) => stream.flush(),
            Stream::Tcp(stream) => stream.flush(),
            Stream::Tls(stream) => stream.flush(),
        }
    }
}

/// What is left of `deadline`, or the error of a `what` that ran out of time.
fn remaining(deadline: Instant, what: &str) -> Result<Duration, Error> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(Error::new(format!(
            "postgres {what}: the server did not answer in time"
        )));
    }
    Ok(left)
}

/// A TCP connection to `host:port` by `deadline`, trying each address the name resolves to, with no delay and with
/// keepalive on.
fn connect_tcp(host: &str, port: u16, guard: AddressGuard, deadline: Instant) -> Result<TcpStream, Error> {
    // the addresses the guard checked are the ones connected to: the name is not looked up again (SEC-TLS-101)
    let addresses = guard.resolve(host, port)?;
    let mut last = None;
    for address in addresses {
        let left = remaining(deadline, &format!("connect {host}:{port}"))?;
        match TcpStream::connect_timeout(&address, left) {
            Ok(tcp) => {
                tcp.set_nodelay(true).map_err(|err| io_error("connect", err))?;
                keepalive(&tcp);
                return Ok(tcp);
            }
            Err(err) => last = Some(err),
        }
    }
    Err(match last {
        Some(err) => io_error(&format!("connect {host}:{port}"), err),
        None => Error::new(format!("postgres connect {host}:{port}: the name has no address")),
    })
}

/// TCP keepalive, so a host that stopped answering without a reset ends a wait on it. A socket that does not take it
/// is logged and used as it is.
pub(super) fn keepalive(tcp: &TcpStream) {
    let settings = socket2::TcpKeepalive::new()
        .with_time(KEEPALIVE_IDLE)
        .with_interval(KEEPALIVE_INTERVAL);
    if let Err(err) = socket2::SockRef::from(tcp).set_tcp_keepalive(&settings) {
        tracing::warn!(error = %err, "postgres: could not turn on TCP keepalive");
    }
}

/// `SSLRequest`, then the TLS handshake, run here so that a refused certificate is reported as the handshake's.
fn negotiate_tls(mut tcp: TcpStream, host: &str, config: &Arc<rustls::ClientConfig>) -> Result<Stream, Error> {
    let mut request = BytesMut::new();
    frontend::ssl_request(&mut request);
    tcp.write_all(&request).map_err(|err| io_error("TLS request", err))?;
    let mut answer = [0u8; 1];
    tcp.read_exact(&mut answer)
        .map_err(|err| io_error("TLS request", err))?;
    if answer[0] != b'S' {
        return Err(Error::new("postgres connect: the server does not accept TLS"));
    }
    let name = rustls::pki_types::ServerName::try_from(host.to_string())
        .map_err(|err| Error::new(format!("postgres connect: {host} is not a TLS server name")).with_source(err))?;
    let mut connection = rustls::ClientConnection::new(Arc::clone(config), name)
        .map_err(|err| Error::new("postgres connect: TLS setup").with_source(err))?;
    while connection.is_handshaking() {
        connection.complete_io(&mut tcp).map_err(|err| {
            Error::new(format!("postgres connect: TLS handshake with {host}: {err}")).with_source(err)
        })?;
    }
    Ok(Stream::Tls(Box::new(rustls::StreamOwned::new(connection, tcp))))
}

/// Whether the backend messages at the start of `bytes` include an `ErrorResponse`. A message cut off at the end is
/// not looked into.
fn has_error_message(mut bytes: &[u8]) -> bool {
    while let Some((&[kind, l0, l1, l2, l3], _)) = bytes.split_first_chunk::<5>() {
        if kind == b'E' {
            return true;
        }
        // The length counts itself but not the kind byte.
        let len = u32::from_be_bytes([l0, l1, l2, l3]) as usize;
        let Some(next) = bytes.get(len + 1..).filter(|_| len >= 4) else {
            return false;
        };
        bytes = next;
    }
    false
}

fn io_error(context: &str, err: std::io::Error) -> Error {
    Error::new(format!("postgres {context}: {err}")).with_source(err)
}

fn protocol_error(what: &str) -> Error {
    Error::new(format!("postgres: unexpected {what} from the server"))
}

/// Rows a command tag counts: the last word of `INSERT 0 5`, `UPDATE 3`, `SELECT 4`; none for other commands.
fn tag_rows(tag: &str) -> u64 {
    tag.rsplit(' ').next().and_then(|count| count.parse().ok()).unwrap_or(0)
}

/// A type the server named by oid. One this build does not know is decoded as text, or hex.
fn type_of(oid: u32) -> Type {
    Type::from_oid(oid).unwrap_or_else(|| Type::new(format!("oid {oid}"), oid, Kind::Simple, String::new()))
}

impl Wire {
    /// Connect, authenticate (SCRAM-SHA-256; cleartext or MD5 not over plain TCP) and wait for the server to be ready, within
    /// [`CONNECT_TIMEOUT`].
    pub(super) fn connect(
        endpoint: &Endpoint,
        user: &str,
        database: &str,
        password: Option<&str>,
        options: Option<&str>,
    ) -> Result<Self, Error> {
        Self::connect_within(endpoint, user, database, password, options, CONNECT_TIMEOUT)
    }

    /// [`Wire::connect`] within `timeout`: the TCP connection, the TLS handshake and the startup all by then.
    pub(super) fn connect_within(
        endpoint: &Endpoint,
        user: &str,
        database: &str,
        password: Option<&str>,
        options: Option<&str>,
        timeout: Duration,
    ) -> Result<Self, Error> {
        let deadline = Instant::now() + timeout;
        let mut wire = Wire {
            stream: Stream::open(endpoint, deadline)?,
            read: BytesMut::with_capacity(READ_CHUNK),
            write: BytesMut::with_capacity(1024),
            pending: VecDeque::new(),
            failed: None,
            notifications: VecDeque::new(),
            dead: false,
            last_read: Instant::now(),
            process_id: 0,
            secret_key: 0,
            handshake_deadline: Some(deadline),
            read_timeout: None,
            sent: false,
            max_reply_bytes: max_reply_bytes(),
        };
        if !matches!(wire.stream, Stream::Tls(_)) {
            wire.stream
                .set_write_timeout(Some(SEND_WAIT))
                .map_err(|err| io_error("connect", err))?;
        }
        let mut parameters = vec![("user", user), ("database", database), ("client_encoding", "UTF8")];
        if let Some(options) = options {
            parameters.push(("options", options));
        }
        // The process's name for its sessions, the instance id, so the server's activity shows whose they are.
        let application_name = moqui_core::driver::application_name();
        if let Some(name) = application_name.as_deref() {
            parameters.push(("application_name", name));
        }
        frontend::startup_message(parameters, &mut wire.write).map_err(|err| io_error("startup", err))?;
        wire.flush()?;
        wire.authenticate(user, password)?;
        loop {
            match wire.read_message()? {
                Message::BackendKeyData(body) => {
                    wire.process_id = body.process_id();
                    wire.secret_key = body.secret_key();
                }
                Message::ReadyForQuery(_) => break,
                Message::ErrorResponse(body) => return Err(DbError::parse(body.fields()).into_error("connect")),
                _ => {}
            }
        }
        wire.handshake_deadline = None;
        wire.stream
            .set_read_timeout(None)
            .map_err(|err| io_error("connect", err))?;
        Ok(wire)
    }

    /// The longest one read waits from now on; `None` waits as long as it takes. A read past it closes the connection,
    /// as its reply can no longer be told from the next.
    pub(super) fn set_read_timeout(&mut self, timeout: Option<Duration>) -> Result<(), Error> {
        let timeout = timeout.map(|timeout| timeout.max(Duration::from_millis(1)));
        self.stream
            .set_read_timeout(timeout)
            .map_err(|err| io_error("read timeout", err))?;
        self.read_timeout = timeout;
        Ok(())
    }

    fn authenticate(&mut self, user: &str, password: Option<&str>) -> Result<(), Error> {
        let need_password = || Error::new("postgres connect: the server asks for a password and none is set");
        loop {
            match self.read_message()? {
                Message::AuthenticationOk => return Ok(()),
                Message::AuthenticationCleartextPassword => {
                    // a password in clear text goes only over TLS or this machine's Unix socket: over a plain TCP
                    // connection anyone on the path reads it, and a server or proxy that asks for it is refused
                    if matches!(self.stream, Stream::Tcp(_)) {
                        return Err(Error::new(
                            "postgres connect: the server asks for the password in clear text over a connection \
                             without TLS, and this client does not send it: use TLS (sslmode) or scram-sha-256",
                        ));
                    }
                    let password = password.ok_or_else(need_password)?;
                    frontend::password_message(password.as_bytes(), &mut self.write)
                        .map_err(|err| io_error("password", err))?;
                    self.flush()?;
                }
                Message::AuthenticationMd5Password(body) => {
                    // an MD5 digest is a password to whoever reads it (the hash the server keeps signs in, and a guess
                    // is quick to try), so it goes where one in clear text goes
                    if matches!(self.stream, Stream::Tcp(_)) {
                        return Err(Error::new(
                            "postgres connect: the server asks for an MD5 digest of the password over a connection \
                             without TLS, and this client does not send it: use TLS (sslmode), or set the role's \
                             password again with the server's password_encryption at scram-sha-256",
                        ));
                    }
                    let password = password.ok_or_else(need_password)?;
                    let hash =
                        postgres_protocol::authentication::md5_hash(user.as_bytes(), password.as_bytes(), body.salt());
                    frontend::password_message(hash.as_bytes(), &mut self.write)
                        .map_err(|err| io_error("password", err))?;
                    self.flush()?;
                }
                Message::AuthenticationSasl(body) => {
                    let password = password.ok_or_else(need_password)?;
                    let mut mechanisms = body.mechanisms();
                    let mut scram = false;
                    while let Some(mechanism) = mechanisms.next().map_err(|err| io_error("SASL", err))? {
                        scram |= mechanism == SCRAM_SHA_256;
                    }
                    if !scram {
                        return Err(Error::new(
                            "postgres connect: the server offers no SASL mechanism this client has",
                        ));
                    }
                    let mut sasl = ScramSha256::new(password.as_bytes(), ChannelBinding::unsupported());
                    frontend::sasl_initial_response(SCRAM_SHA_256, sasl.message(), &mut self.write)
                        .map_err(|err| io_error("SASL", err))?;
                    self.flush()?;
                    match self.read_message()? {
                        Message::AuthenticationSaslContinue(body) => {
                            sasl.update(body.data()).map_err(|err| io_error("SASL", err))?;
                        }
                        Message::ErrorResponse(body) => return Err(DbError::parse(body.fields()).into_error("connect")),
                        _ => return Err(protocol_error("SASL reply")),
                    }
                    frontend::sasl_response(sasl.message(), &mut self.write).map_err(|err| io_error("SASL", err))?;
                    self.flush()?;
                    match self.read_message()? {
                        Message::AuthenticationSaslFinal(body) => {
                            sasl.finish(body.data()).map_err(|err| io_error("SASL", err))?;
                        }
                        Message::ErrorResponse(body) => return Err(DbError::parse(body.fields()).into_error("connect")),
                        _ => return Err(protocol_error("SASL reply")),
                    }
                }
                Message::ErrorResponse(body) => return Err(DbError::parse(body.fields()).into_error("connect")),
                _ => {
                    return Err(Error::new(
                        "postgres connect: the server asks for an authentication this client has not",
                    ))
                }
            }
        }
    }

    pub(super) fn is_dead(&self) -> bool {
        self.dead
    }

    /// Whether the server closed this connection while it sat idle, which a server shutdown or restart does to every
    /// session: a `FATAL` error, then the end of the stream. A non-blocking peek, so a live connection with nothing to
    /// read costs three syscalls and no round trip, and one that read from the server in the last
    /// [`QUIET_BEFORE_PEEK`] is not looked at. Over TLS the bytes cannot be read without decrypting them, and
    /// any waiting on an idle connection counts as closed. A connection with unanswered requests or unread bytes is
    /// not looked at, nor is a Unix socket (a local server).
    pub(super) fn closed_while_idle(&self) -> bool {
        if self.dead {
            return true;
        }
        if !self.pending.is_empty()
            || !self.write.is_empty()
            || !self.read.is_empty()
            || self.last_read.elapsed() < QUIET_BEFORE_PEEK
        {
            return false;
        }
        let (tcp, tls) = match &self.stream {
            Stream::Tcp(stream) => (stream, false),
            Stream::Tls(stream) => (&stream.sock, true),
            #[cfg(unix)]
            Stream::Unix(_) => return false,
        };
        if tcp.set_nonblocking(true).is_err() {
            return true;
        }
        let mut waiting = [0u8; 512];
        let peeked = tcp.peek(&mut waiting);
        if tcp.set_nonblocking(false).is_err() {
            return true;
        }
        match peeked {
            Ok(0) => true,
            Ok(count) => tls || has_error_message(&waiting[..count]),
            Err(err) => !matches!(err.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted),
        }
    }

    /// The handle a cancel request names this connection's backend by.
    pub(super) fn cancel_key(&self) -> (i32, i32) {
        (self.process_id, self.secret_key)
    }

    fn flush(&mut self) -> Result<(), Error> {
        if self.write.is_empty() {
            return Ok(());
        }
        let written = self.send_all();
        self.write.clear();
        self.sent = true;
        written.map_err(|err| {
            self.dead = true;
            io_error("write", err)
        })
    }

    /// Write the buffer, and read what the server sends while the write waits for room. Requests go out without
    /// waiting for the replies before them, and the server stops reading when it cannot send those replies: a write
    /// that only wrote would wait on a server that waits on it, once the replies fill the socket (8 KB each way on a
    /// macOS Unix socket). The replies read here are parsed by the next read, as if they had come then.
    ///
    /// A Unix or TCP socket has the [`SEND_WAIT`] timeout from the connect, as only this writes to it. Over TLS a read
    /// may write too (`StreamOwned::read` finishes a write first), and must not stop at the timeout, so it is set for
    /// the write only.
    fn send_all(&mut self) -> std::io::Result<()> {
        if !matches!(self.stream, Stream::Tls(_)) {
            return self.send_all_waiting();
        }
        self.stream.set_write_timeout(Some(SEND_WAIT))?;
        let sent = self.send_all_waiting();
        let restored = self.stream.set_write_timeout(None);
        sent?;
        restored
    }

    fn send_all_waiting(&mut self) -> std::io::Result<()> {
        let mut at = 0;
        loop {
            let step = if at < self.write.len() {
                match self.stream.write(&self.write[at..]) {
                    // TLS takes no more plaintext while its records wait to go out: push them first.
                    Ok(0) if matches!(self.stream, Stream::Tls(_)) => self.stream.flush(),
                    Ok(0) => return Err(std::io::Error::new(ErrorKind::WriteZero, "the server took no bytes")),
                    Ok(count) => {
                        at += count;
                        Ok(())
                    }
                    Err(err) => Err(err),
                }
            } else {
                match self.stream.flush() {
                    Ok(()) => return Ok(()),
                    Err(err) => Err(err),
                }
            };
            match step {
                Ok(()) => {}
                Err(err) if matches!(err.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    let before = self.read.len();
                    if !self.stream.read_waiting(&mut self.read)? {
                        return Err(std::io::Error::new(
                            ErrorKind::UnexpectedEof,
                            "the server closed the connection",
                        ));
                    }
                    if self.read.len() > before {
                        self.last_read = Instant::now();
                    }
                }
                Err(err) if err.kind() == ErrorKind::Interrupted => {}
                Err(err) => return Err(err),
            }
        }
    }

    /// More bytes from the socket. An end of stream is a closed connection. While connecting, a read waits at most
    /// what is left of the startup's time.
    fn fill(&mut self) -> Result<(), Error> {
        if let Some(deadline) = self.handshake_deadline {
            let left = remaining(deadline, "connect").inspect_err(|_| self.dead = true)?;
            self.stream
                .set_read_timeout(Some(left))
                .map_err(|err| io_error("connect", err))?;
        }
        self.fill_once()
    }

    fn fill_once(&mut self) -> Result<(), Error> {
        let mut chunk = [0u8; READ_CHUNK];
        loop {
            match self.stream.read(&mut chunk) {
                Ok(0) => {
                    self.dead = true;
                    return Err(Error::new("postgres: the server closed the connection"));
                }
                Ok(count) => {
                    self.read.extend_from_slice(&chunk[..count]);
                    self.last_read = Instant::now();
                    return Ok(());
                }
                Err(err) if err.kind() == ErrorKind::Interrupted => {}
                Err(err) => {
                    let timed_out = matches!(err.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut);
                    if timed_out && self.handshake_deadline.is_some() {
                        self.dead = true;
                        return Err(Error::new("postgres connect: the server did not answer in time").with_source(err));
                    }
                    if timed_out && self.read_timeout.is_some() {
                        // a reply cut off part way: the connection cannot be used again
                        self.dead = true;
                        return Err(Error::new(format!(
                            "postgres read: no answer from the server within {:?}",
                            self.read_timeout.unwrap_or_default()
                        ))
                        .with_source(err));
                    }
                    if !timed_out {
                        self.dead = true;
                    }
                    return Err(io_error("read", err));
                }
            }
        }
    }

    /// The next message that is not a notice, a notification (kept) or a parameter status.
    fn read_message(&mut self) -> Result<Message, Error> {
        loop {
            if let Some(message) = self.parse_buffered()? {
                return Ok(message);
            }
            if std::mem::take(&mut self.sent) {
                moqui_core::driver::note_round_trip();
            }
            self.fill()?;
        }
    }

    fn parse_buffered(&mut self) -> Result<Option<Message>, Error> {
        loop {
            // the server's length is refused before `Message::parse` reserves room for it: a header that claims 4 GiB
            // would otherwise be an allocation that aborts the process (SEC-DAT-94)
            if let Some(length) = oversized_message(&self.read) {
                self.dead = true;
                return Err(Error::new(format!(
                    "postgres reply: a message of {length} bytes is over the most this client takes ({MAX_MESSAGE_BYTES})"
                )));
            }
            let message = match Message::parse(&mut self.read) {
                Ok(Some(message)) => message,
                Ok(None) => return Ok(None),
                Err(err) => {
                    self.dead = true;
                    return Err(io_error("reply", err));
                }
            };
            match message {
                Message::NotificationResponse(body) => {
                    if let Ok(payload) = body.message() {
                        self.notifications.push_back(payload.to_string());
                    }
                }
                Message::NoticeResponse(body) => {
                    let notice = DbError::parse(body.fields());
                    tracing::info!("postgres {}: {}", notice.severity, notice.message);
                }
                Message::ParameterStatus(_) => {}
                other => return Ok(Some(other)),
            }
        }
    }

    /// Read one request's reply through its `ReadyForQuery`, giving `each` every other message. The server's error is
    /// returned, not raised; `each`'s first error is kept the same way, and the reply is still read to its end, so
    /// the next reply starts where it should.
    fn read_reply(&mut self, mut each: impl FnMut(Message) -> Result<(), Error>) -> Result<Option<Failure>, Error> {
        let mut failure: Option<Failure> = None;
        let mut row_bytes: usize = 0;
        loop {
            match self.read_message()? {
                Message::ReadyForQuery(_) => return Ok(failure),
                Message::ErrorResponse(body) => {
                    failure.get_or_insert_with(|| Failure::Db(DbError::parse(body.fields())));
                }
                Message::DataRow(body)
                    if failure.is_none() && {
                        row_bytes = row_bytes.saturating_add(body.buffer().len());
                        row_bytes > self.max_reply_bytes
                    } =>
                {
                    // the rest of the reply is read and dropped, so the connection stays in step with the server
                    failure = Some(Failure::Local(Error::new(format!(
                        "postgres reply: its rows are over the most one reply may bring (entity-facade max-reply-bytes, \
                         {} bytes)",
                        self.max_reply_bytes
                    ))));
                }
                message => {
                    if failure.is_none() {
                        if let Err(err) = each(message) {
                            failure = Some(Failure::Local(err));
                        }
                    }
                }
            }
        }
    }

    /// Read the replies of the unanswered requests until no more than `keep` are left. Their first failure is kept.
    fn settle_to(&mut self, keep: usize) -> Result<(), Error> {
        if self.pending.len() <= keep {
            return Ok(());
        }
        self.flush()?;
        while self.pending.len() > keep {
            let Some(expect) = self.pending.pop_front() else {
                break;
            };
            let mut rows = 0;
            let failure = self.read_reply(|message| {
                if let Message::CommandComplete(body) = message {
                    rows = body.tag().map(tag_rows).unwrap_or(0);
                }
                Ok(())
            })?;
            let failure = match expect {
                Expect::Simple { context } => failure.map(|failure| failure.into_error(context)),
                Expect::Execute { zero_rows, missing } => match failure {
                    Some(Failure::Db(db)) if db.code == NO_ROW_CHANGED && missing.is_some() => missing.map(Error::new),
                    Some(failure) => Some(failure.into_error("execute")),
                    None if rows == 0 => zero_rows.map(Error::new),
                    None => None,
                },
                Expect::Close => failure.map(|failure| failure.into_error("close")),
            };
            if let Some(err) = failure {
                self.failed.get_or_insert(err);
            }
        }
        Ok(())
    }

    /// No request waits for its reply and no failure waits to be reported.
    pub(super) fn settled(&self) -> bool {
        self.pending.is_empty() && self.failed.is_none()
    }

    /// Whether a request may go out behind the unanswered ones with no wait for them first: no failure is known, and
    /// none of them is checked here after the server ran it (an update that must change a row), which the server
    /// cannot know to stop at.
    pub(super) fn server_checks_all(&self) -> bool {
        self.failed.is_none()
            && !self
                .pending
                .iter()
                .any(|expect| matches!(expect, Expect::Execute { zero_rows: Some(_), .. }))
    }

    /// Every reply in, and the first failure among them.
    pub(super) fn finish(&mut self) -> Result<(), Error> {
        self.settle_to(0)?;
        self.failed.take().map_or(Ok(()), Err)
    }

    /// Every reply in, or the connection lost, and their failures dropped.
    pub(super) fn abandon(&mut self) {
        let _ = self.settle_to(0);
        self.pending.clear();
        self.failed = None;
    }

    /// Before the first request on a connection that has read nothing for [`QUIET_BEFORE_PEEK`] and waits for no
    /// reply: what the server sent since, read without blocking. A session the server ended (an administrator, a
    /// shutdown) has sent its `FATAL` reason and closed; that reason is the error, where writing the request would only
    /// find the socket reset.
    fn check_quiet(&mut self) -> Result<(), Error> {
        if !self.pending.is_empty() || self.last_read.elapsed() < QUIET_BEFORE_PEEK {
            return Ok(());
        }
        if self.stream.set_nonblocking(true).is_err() {
            return Ok(());
        }
        let mut chunk = [0u8; 1024];
        let read = self.stream.read(&mut chunk);
        if let Err(err) = self.stream.set_nonblocking(false) {
            self.dead = true;
            return Err(io_error("read", err));
        }
        match read {
            Ok(0) => {
                self.dead = true;
                return Err(Error::new("postgres: the server closed the connection"));
            }
            Ok(count) => {
                self.read.extend_from_slice(&chunk[..count]);
                self.last_read = Instant::now();
            }
            Err(err) if matches!(err.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => return Ok(()),
            Err(err) => {
                self.dead = true;
                return Err(io_error("read", err));
            }
        }
        match self.parse_buffered()? {
            None => Ok(()),
            Some(Message::ErrorResponse(body)) => {
                self.dead = true;
                Err(DbError::parse(body.fields()).into_error("connection"))
            }
            Some(_) => {
                self.dead = true;
                Err(protocol_error("message while idle"))
            }
        }
    }

    fn check_open(&self) -> Result<(), Error> {
        if self.dead {
            Err(Error::new("postgres: the connection is closed"))
        } else {
            Ok(())
        }
    }

    /// Write a request with `encode`; on a failure to encode it, nothing of it stays in the buffer.
    fn encode(&mut self, encode: impl FnOnce(&mut BytesMut) -> Result<(), Error>) -> Result<(), Error> {
        self.check_open()?;
        if self.write.is_empty() {
            self.check_quiet()?;
        }
        let mark = self.write.len();
        encode(&mut self.write).inspect_err(|_| self.write.truncate(mark))
    }

    /// Send a request (already encoded) and read the replies before it, then its own. The first failure of an earlier
    /// request is the error: in a transaction it is what made this one fail.
    fn round(&mut self, context: &str, each: impl FnMut(Message) -> Result<(), Error>) -> Result<(), Error> {
        self.flush()?;
        self.settle_to(0)?;
        let failure = self.read_reply(each)?;
        if let Some(err) = self.failed.take() {
            return Err(err);
        }
        failure.map_or(Ok(()), |failure| Err(failure.into_error(context)))
    }

    /// Keep the request just encoded unanswered. With `write` it goes out now, so the server runs it while this thread
    /// goes on; without, it goes out with the next request that is written.
    fn leave(&mut self, expect: Expect, write: bool) -> Result<(), Error> {
        self.pending.push_back(expect);
        if write {
            self.flush()?;
        }
        if self.pending.len() >= PIPELINE_DEPTH {
            self.settle_to(PIPELINE_DEPTH / 2)?;
        }
        Ok(())
    }

    /// `COMMIT`, waited for with the replies before it. A transaction a statement failed in ends as a rollback with no
    /// error from the server: the statement's failure is the error, or, if it was reported before, that the server
    /// rolled back.
    pub(super) fn commit(&mut self) -> Result<(), Error> {
        self.encode(|buf| frontend::query("COMMIT", buf).map_err(|err| io_error("COMMIT", err)))?;
        let mut tag = String::new();
        self.round("COMMIT", |message| {
            if let Message::CommandComplete(body) = message {
                tag = body.tag().map(str::to_string).unwrap_or_default();
            }
            Ok(())
        })?;
        if tag == "ROLLBACK" {
            return Err(Error::new(
                "postgres: the server rolled the transaction back at its commit, as a statement of it had failed",
            ));
        }
        Ok(())
    }

    /// One or more statements by the simple query protocol, waited for.
    pub(super) fn simple(&mut self, sql: &str, context: &str) -> Result<(), Error> {
        self.encode(|buf| frontend::query(sql, buf).map_err(|err| io_error(context, err)))?;
        self.round(context, |_| Ok(()))
    }

    /// [`Self::simple`] unanswered, written with the next request (a `BEGIN`, which the server has nothing to do for,
    /// goes out with the transaction's first statement).
    pub(super) fn queue_simple(&mut self, sql: &str, context: &'static str) -> Result<(), Error> {
        self.encode(|buf| frontend::query(sql, buf).map_err(|err| io_error(context, err)))?;
        self.leave(Expect::Simple { context }, false)
    }

    /// Prepare `sql` as statement `name` (`""` for the unnamed one) and describe it.
    pub(super) fn prepare(&mut self, name: &str, sql: &str) -> Result<Described, Error> {
        self.encode(|buf| {
            frontend::parse(name, sql, std::iter::empty(), buf)
                .and_then(|()| frontend::describe(b'S', name, buf))
                .map_err(|err| io_error("prepare", err))?;
            frontend::sync(buf);
            Ok(())
        })?;
        let mut params = Vec::new();
        let mut columns = Columns::default();
        self.round("prepare", |message| {
            match message {
                Message::ParameterDescription(body) => params = params_of(&body)?,
                Message::RowDescription(body) => columns = columns_of(&body)?,
                _ => {}
            }
            Ok(())
        })?;
        Ok(Described { params, columns })
    }

    /// Close prepared statement `name`, with the next request.
    pub(super) fn close_statement(&mut self, name: &str) -> Result<(), Error> {
        self.encode(|buf| {
            frontend::close(b'S', name, buf).map_err(|err| io_error("close", err))?;
            frontend::sync(buf);
            Ok(())
        })?;
        self.leave(Expect::Close, false)
    }

    /// One request: with `parse`, a `Parse` of that SQL as `statement` first; with [`Describe::Statement`], a
    /// `Describe` of the statement after it; then a `Bind` of `statement` to `count` parameters, each written by `encode`
    /// in the format `formats` gives, with every result column in binary; with [`Describe::Portal`], a `Describe` of
    /// the portal; then `Execute` and `Sync`. Nothing of it stays in the buffer when a parameter does not encode.
    fn bind_execute(
        &mut self,
        parse: Option<&str>,
        statement: &str,
        describe: Describe,
        formats: &[i16],
        count: usize,
        encode: Encode<'_>,
    ) -> Result<(), Error> {
        self.encode(|buf| {
            if let Some(sql) = parse {
                frontend::parse(statement, sql, std::iter::empty(), buf).map_err(|err| io_error("parse", err))?;
            }
            if matches!(describe, Describe::Statement) {
                frontend::describe(b'S', statement, buf).map_err(|err| io_error("describe", err))?;
            }
            let mut failure = None;
            let bound = frontend::bind(
                "",
                statement,
                formats.iter().copied(),
                0..count,
                |index, buf| match encode(index, buf) {
                    Ok(true) => Ok(postgres_protocol::IsNull::No),
                    Ok(false) => Ok(postgres_protocol::IsNull::Yes),
                    Err(err) => {
                        let message = err.message().to_string();
                        failure = Some(err);
                        Err(message.into())
                    }
                },
                Some(BINARY),
                buf,
            );
            if let Some(err) = failure {
                return Err(err);
            }
            bound.map_err(|err| match err {
                frontend::BindError::Conversion(err) => Error::new(format!("postgres bind: {err}")),
                frontend::BindError::Serialization(err) => io_error("bind", err),
            })?;
            if matches!(describe, Describe::Portal) {
                frontend::describe(b'P', "", buf).map_err(|err| io_error("describe", err))?;
            }
            frontend::execute("", 0, buf).map_err(|err| io_error("execute", err))?;
            frontend::sync(buf);
            Ok(())
        })
    }

    /// Run prepared `statement`, waited for; the rows it changed.
    pub(super) fn execute(
        &mut self,
        statement: &str,
        formats: &[i16],
        count: usize,
        encode: Encode<'_>,
    ) -> Result<u64, Error> {
        self.bind_execute(None, statement, Describe::None, formats, count, encode)?;
        let mut rows = 0;
        self.round("execute", |message| {
            if let Message::CommandComplete(body) = message {
                rows = body.tag().map(tag_rows).unwrap_or(0);
            }
            Ok(())
        })?;
        Ok(rows)
    }

    /// [`Self::execute`] unanswered, and written now. `zero_rows` is the error when it changes no row.
    pub(super) fn send_execute(
        &mut self,
        statement: &str,
        formats: &[i16],
        count: usize,
        encode: Encode<'_>,
        zero_rows: Option<String>,
    ) -> Result<(), Error> {
        self.bind_execute(None, statement, Describe::None, formats, count, encode)?;
        self.leave(
            Expect::Execute {
                zero_rows,
                missing: None,
            },
            true,
        )
    }

    /// Prepare `sql` as statement `name` and run it with every parameter in text, unanswered: the server infers the
    /// parameter types, and the reply comes with the next wait, as [`Self::send_execute`]'s does. `zero_rows` and
    /// `missing` are as there.
    pub(super) fn send_parse_execute(
        &mut self,
        name: &str,
        sql: &str,
        count: usize,
        encode: Encode<'_>,
        zero_rows: Option<String>,
        missing: Option<String>,
    ) -> Result<(), Error> {
        self.bind_execute(Some(sql), name, Describe::None, &[TEXT], count, encode)?;
        self.leave(Expect::Execute { zero_rows, missing }, true)
    }

    /// [`Self::send_execute`] of an update made by [`checked_update_sql`], which the server fails when it changed no
    /// row: `missing` is then the error, and nothing here waits on it.
    pub(super) fn send_checked_update(
        &mut self,
        statement: &str,
        formats: &[i16],
        count: usize,
        encode: Encode<'_>,
        missing: String,
    ) -> Result<(), Error> {
        self.bind_execute(None, statement, Describe::None, formats, count, encode)?;
        self.leave(
            Expect::Execute {
                zero_rows: None,
                missing: Some(missing),
            },
            true,
        )
    }

    /// Run prepared `statement` with its `columns`, waited for; its rows, each cell made by `decode`.
    pub(super) fn query(
        &mut self,
        statement: &str,
        columns: &Columns,
        formats: &[i16],
        count: usize,
        encode: Encode<'_>,
        decode: Decode<'_>,
    ) -> Result<Vec<DbRow>, Error> {
        self.bind_execute(None, statement, Describe::None, formats, count, encode)?;
        let mut rows = Vec::new();
        self.round("query", |message| {
            if let Message::DataRow(body) = message {
                rows.push(row_of(&body, columns, decode)?);
            }
            Ok(())
        })?;
        Ok(rows)
    }

    /// `sql` as the unnamed statement in one round trip: parsed, bound with every parameter in text (the server
    /// takes each as the type it infers), described and run. Its rows and the rows it changed.
    pub(super) fn query_unnamed(
        &mut self,
        sql: &str,
        count: usize,
        encode: Encode<'_>,
        decode: Decode<'_>,
        context: &str,
    ) -> Result<(Vec<DbRow>, u64), Error> {
        self.bind_execute(Some(sql), "", Describe::Portal, &[TEXT], count, encode)?;
        let mut columns = Columns::default();
        let mut rows = Vec::new();
        let mut changed = 0;
        self.round(context, |message| {
            match message {
                Message::RowDescription(body) => columns = columns_of(&body)?,
                Message::DataRow(body) => rows.push(row_of(&body, &columns, decode)?),
                Message::CommandComplete(body) => changed = body.tag().map(tag_rows).unwrap_or(0),
                _ => {}
            }
            Ok(())
        })?;
        Ok((rows, changed))
    }

    /// [`Self::query_unnamed`] unanswered and for no rows, written with the next request: a cursor's `DECLARE` goes out
    /// with its first `FETCH`, which reports its failure.
    pub(super) fn queue_unnamed(
        &mut self,
        sql: &str,
        count: usize,
        encode: Encode<'_>,
        context: &'static str,
    ) -> Result<(), Error> {
        self.bind_execute(Some(sql), "", Describe::Portal, &[TEXT], count, encode)?;
        self.leave(Expect::Simple { context }, false)
    }

    /// Prepare `sql` as statement `name`, describe it and run it, in one round trip where [`Self::prepare`] then a run
    /// take two: every parameter in text, as the server infers its type. The statement as described, its rows and the
    /// rows it changed. When the run fails after the statement parsed, the statement is closed, so a later use
    /// prepares it again.
    pub(super) fn prepare_run(
        &mut self,
        name: &str,
        sql: &str,
        count: usize,
        encode: Encode<'_>,
        decode: Decode<'_>,
        context: &str,
    ) -> Result<(Described, Vec<DbRow>, u64), Error> {
        self.bind_execute(Some(sql), name, Describe::Statement, &[TEXT], count, encode)?;
        let mut parsed = false;
        let mut params = Vec::new();
        let mut columns = Columns::default();
        let mut rows = Vec::new();
        let mut changed = 0;
        let ran = self.round(context, |message| {
            match message {
                Message::ParseComplete => parsed = true,
                Message::ParameterDescription(body) => params = params_of(&body)?,
                Message::RowDescription(body) => columns = columns_of(&body)?,
                Message::DataRow(body) => rows.push(row_of(&body, &columns, decode)?),
                Message::CommandComplete(body) => changed = body.tag().map(tag_rows).unwrap_or(0),
                _ => {}
            }
            Ok(())
        });
        if let Err(err) = ran {
            if parsed && !self.dead {
                self.close_statement(name)?;
            }
            return Err(err);
        }
        Ok((Described { params, columns }, rows, changed))
    }

    /// The payloads of the notifications that arrive within `timeout` of the call, and any already waiting behind the
    /// first. Empty when none came; an error when the connection is lost.
    pub(super) fn notifications(&mut self, timeout: Duration) -> Result<Vec<String>, Error> {
        self.check_open()?;
        self.parse_buffered()?;
        if self.notifications.is_empty() {
            self.stream
                .set_read_timeout(Some(timeout.max(Duration::from_millis(1))))
                .map_err(|err| io_error("notification", err))?;
            // the wait is the caller's, not a statement's: its end is no failure
            let statement_timeout = self.read_timeout.take();
            let waited = self.fill_once();
            self.read_timeout = statement_timeout;
            let _ = self.stream.set_read_timeout(statement_timeout);
            match waited {
                Ok(()) => {}
                Err(_) if !self.dead => {}
                Err(err) => return Err(err),
            }
            self.parse_buffered()?;
        }
        if !self.notifications.is_empty() {
            // Those right behind the first, already on the socket.
            self.stream
                .set_nonblocking(true)
                .map_err(|err| io_error("notification", err))?;
            let more = self.fill();
            let _ = self.stream.set_nonblocking(false);
            if let Err(err) = more {
                if self.dead {
                    return Err(err);
                }
            }
            self.parse_buffered()?;
        }
        Ok(self.notifications.drain(..).collect())
    }
}

impl Drop for Wire {
    /// `Terminate`, so the server ends the session at once rather than on a broken socket.
    fn drop(&mut self) {
        if self.dead {
            return;
        }
        self.write.clear();
        frontend::terminate(&mut self.write);
        let _ = self.stream.write_all(&self.write);
        let _ = self.stream.flush();
    }
}

fn params_of(body: &ParameterDescriptionBody) -> Result<Vec<Type>, Error> {
    let mut oids = body.parameters();
    let mut params = Vec::new();
    while let Some(oid) = oids.next().map_err(|err| io_error("describe", err))? {
        params.push(type_of(oid));
    }
    Ok(params)
}

fn columns_of(body: &RowDescriptionBody) -> Result<Columns, Error> {
    let mut fields = body.fields();
    let mut columns = Vec::new();
    let mut origins = Vec::new();
    while let Some(field) = fields.next().map_err(|err| io_error("describe", err))? {
        columns.push(Column {
            name: Arc::from(field.name()),
            ty: type_of(field.type_oid()),
        });
        // A column that is not a table's (an expression, a constant) has table oid 0.
        origins.push((field.table_oid() != 0).then(|| ColumnOrigin::Postgres {
            table_oid: field.table_oid(),
            column: field.column_id(),
        }));
    }
    let origins = Some(origins.into());
    Ok(Columns {
        list: columns.into(),
        origins,
    })
}

fn row_of(body: &DataRowBody, columns: &Columns, decode: Decode<'_>) -> Result<DbRow, Error> {
    let buffer = body.buffer();
    let mut ranges = body.ranges();
    let mut cells = Vec::with_capacity(columns.list.len());
    let mut index = 0;
    while let Some(range) = ranges.next().map_err(|err| io_error("row", err))? {
        let column = columns.list.get(index).ok_or_else(|| protocol_error("row column"))?;
        let value = decode(&column.ty, range.map(|range| &buffer[range]))
            .map_err(|err| Error::new(format!("postgres column {index}")).with_source(err))?;
        cells.push((Arc::clone(&column.name), value));
        index += 1;
    }
    Ok(DbRow {
        columns: cells,
        origins: columns.origins.clone(),
    })
}

/// A cancel of a running statement, on a connection of its own, as the protocol has it, within [`CANCEL_TIMEOUT`].
pub(super) fn cancel(endpoint: &Endpoint, process_id: i32, secret_key: i32) -> Result<(), Error> {
    cancel_within(endpoint, process_id, secret_key, CANCEL_TIMEOUT)
}

/// [`cancel`] within `timeout`: the connection, its TLS handshake and the request all by then.
pub(super) fn cancel_within(
    endpoint: &Endpoint,
    process_id: i32,
    secret_key: i32,
    timeout: Duration,
) -> Result<(), Error> {
    let deadline = Instant::now() + timeout;
    let mut stream = Stream::open(endpoint, deadline)?;
    let left = remaining(deadline, "cancel")?;
    stream
        .set_write_timeout(Some(left))
        .map_err(|err| io_error("cancel", err))?;
    let mut request = BytesMut::new();
    frontend::cancel_request(process_id, secret_key, &mut request);
    stream
        .write_all(&request)
        .and_then(|()| stream.flush())
        .map_err(|err| io_error("cancel", err))
}

/// The most bytes one backend message may claim: Postgres keeps a field under 1 GiB.
const MAX_MESSAGE_BYTES: usize = 1024 * 1024 * 1024 + 5;

/// The most bytes of rows one reply may bring: `entity-facade@max-reply-bytes`, 1 GiB when it does not read.
fn max_reply_bytes() -> usize {
    moqui_core::context::conf_env::setting("entity-facade@max-reply-bytes")
        .parse::<usize>()
        .ok()
        .filter(|max| *max > 0)
        .unwrap_or(1 << 30)
}

/// The length a buffered backend message's header claims (its four-byte length after the type byte), when it is over
/// [`MAX_MESSAGE_BYTES`]; None while the header has not all come or the length is in bounds.
fn oversized_message(buffer: &[u8]) -> Option<usize> {
    let header: [u8; 4] = buffer.get(1..5)?.try_into().ok()?;
    let length = u32::from_be_bytes(header) as usize;
    (length.saturating_add(1) > MAX_MESSAGE_BYTES).then_some(length)
}

#[cfg(test)]
#[path = "pgwire_tests.rs"]
mod tests;
