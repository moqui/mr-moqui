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

//! gitoxide's transports of an ssh and a `git://` remote whose connection ends when the fetch is told to stop
//! (`fs::within_limits`): gitoxide looks at a flag between its reads alone, and a remote that sends nothing leaves it in
//! one, as one that reads nothing leaves it in a write. Whoever tells the fetch to stop ends the connection itself
//! ([`Stop`]), which ends both. What the remote sends is read on a thread of its own ([`Watched`]), so a read ends too when
//! something `ssh` left behind keeps its output open; a slow remote that goes on goes on. As gitoxide does, ssh is the
//! system's own command, started once the handshake begins; ended with its connection, and with all of its process group.

use std::borrow::Cow;
use std::io::{BufRead, Error as IoError, ErrorKind, Read};
use std::net::{Shutdown, TcpStream};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use gix::bstr::{BStr, ByteSlice};
use gix::protocol::transport::client::blocking_io::{RequestWriter, SetServiceResponse, Transport};
use gix::protocol::transport::client::git::{blocking_io::Connection, ConnectMode};
use gix::protocol::transport::client::{Error as ClientError, MessageKind, TransportWithoutIO, WriteMode};
use gix::protocol::transport::{Protocol, Service};
use moqui_core::context::Error;
use moqui_lib::sync::lock;

/// How often a read that waits looks at the flag.
const LOOK_EVERY: Duration = Duration::from_millis(250);
/// The longest a remote's `git://` server takes to accept the connection, as gitoxide has it.
const CONNECT: Duration = Duration::from_secs(5);

/// How long the end of `ssh`'s output waits for the messages that say why it ended.
const MESSAGES_WAIT: Duration = Duration::from_secs(2);

/// The environment variables of a repository, which `ssh` and what it starts are not to have (as git and gitoxide leave
/// them out).
const REPOSITORY_ENV: [&str; 16] = [
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_CONFIG",
    "GIT_CONFIG_PARAMETERS",
    "GIT_OBJECT_DIRECTORY",
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_IMPLICIT_WORK_TREE",
    "GIT_GRAFT_FILE",
    "GIT_INDEX_FILE",
    "GIT_NO_REPLACE_OBJECTS",
    "GIT_REPLACE_REF_BASE",
    "GIT_PREFIX",
    "GIT_INTERNAL_SUPER_PREFIX",
    "GIT_SHALLOW_FILE",
    "GIT_COMMON_DIR",
    "GIT_CONFIG_COUNT",
];

/// What ends a connection, however often it is called.
type End = Arc<dyn Fn() + Send + Sync>;

/// How a fetch is told to stop: the flag gitoxide looks at, and the connection it has now.
#[derive(Clone, Default)]
pub(crate) struct Stop {
    told: Arc<AtomicBool>,
    connection: Arc<Mutex<Option<End>>>,
}

impl Stop {
    /// Stop the fetch: its connection ends here and now, so a read and a write that wait in it end.
    pub(crate) fn now(&self) {
        self.told.store(true, Ordering::SeqCst);
        let connection = lock(&self.connection).take();
        if let Some(end) = connection {
            end();
        }
    }

    pub(crate) fn flag(&self) -> &AtomicBool {
        &self.told
    }

    fn is_told(&self) -> bool {
        self.told.load(Ordering::SeqCst)
    }

    /// `end` ends the connection the fetch has from now on; at once when it was told to stop as the connection was made.
    fn ends(&self, end: &End) {
        *lock(&self.connection) = Some(Arc::clone(end));
        if self.is_told() {
            self.now();
        }
    }
}

/// What a remote sends, read on a thread of its own. A read ends with an error once the fetch is told to `stop`, with
/// what `failed` holds at the end when it holds one, and `end` is called when it is dropped, which ends the thread's read
/// too.
pub(crate) struct Watched {
    pieces: Receiver<std::io::Result<Vec<u8>>>,
    piece: Vec<u8>,
    at: usize,
    stop: Stop,
    failed: Arc<OnceLock<(ErrorKind, String)>>,
    end: End,
}

impl Watched {
    fn new(
        mut from: impl Read + Send + 'static,
        stop: &Stop,
        failed: Arc<OnceLock<(ErrorKind, String)>>,
        end: End,
    ) -> std::io::Result<Self> {
        stop.ends(&end);
        // few pieces wait: a remote faster than the fetch waits for it
        let (send, pieces) = std::sync::mpsc::sync_channel(4);
        std::thread::Builder::new()
            .name("git-fetch-read".to_string())
            .spawn(move || {
                let mut buffer = vec![0_u8; 64 * 1024];
                loop {
                    let read = match from.read(&mut buffer) {
                        Ok(0) => return,
                        Ok(read) => Ok(buffer[..read].to_vec()),
                        Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                        Err(err) => Err(err),
                    };
                    let over = read.is_err();
                    if send.send(read).is_err() || over {
                        return;
                    }
                }
            })?;
        Ok(Self {
            pieces,
            piece: Vec::new(),
            at: 0,
            stop: stop.clone(),
            failed,
            end,
        })
    }

    fn failure(&self) -> Option<IoError> {
        self.failed.get().map(|(kind, text)| IoError::new(*kind, text.clone()))
    }
}

impl Read for Watched {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        while self.at >= self.piece.len() {
            if self.stop.is_told() {
                return Err(IoError::new(ErrorKind::TimedOut, "the fetch was told to stop"));
            }
            match self.pieces.recv_timeout(LOOK_EVERY) {
                // what an ended connection says of its end is not why the fetch ended
                Ok(Err(_)) | Err(RecvTimeoutError::Disconnected) if self.stop.is_told() => {}
                Ok(piece) => (self.piece, self.at) = (piece?, 0),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return self.failure().map_or(Ok(0), Err),
            }
        }
        let count = buffer.len().min(self.piece.len() - self.at);
        buffer[..count].copy_from_slice(&self.piece[self.at..self.at + count]);
        self.at += count;
        Ok(count)
    }
}

impl Drop for Watched {
    fn drop(&mut self) {
        (self.end)();
    }
}

/// The connection to the `git://` remote `url`, ended once the fetch is told to `stop`.
///
/// # Errors
///
/// When the url has no host, or its server does not take the connection.
pub(crate) fn git_transport(
    url: &gix::Url,
    version: Protocol,
    stop: &Stop,
) -> Result<Box<dyn Transport + Send>, Error> {
    use std::net::ToSocketAddrs as _;
    let failed = |err: IoError| Error::new(format!("no connection to the git server: {err}"));
    let (Some(host), Some(named)) = (url.host_unbracketed(), url.host()) else {
        return Err(Error::new("the git address has no host"));
    };
    let address = (host, url.port.unwrap_or(9418))
        .to_socket_addrs()
        .map_err(failed)?
        .next()
        .ok_or_else(|| Error::new("the git server was not found"))?;
    let read = TcpStream::connect_timeout(&address, CONNECT).map_err(failed)?;
    let (write, ending) = (read.try_clone().map_err(failed)?, read.try_clone().map_err(failed)?);
    let end: End = Arc::new(move || drop(ending.shutdown(Shutdown::Both)));
    let read = Watched::new(read, stop, Arc::default(), end).map_err(failed)?;
    Ok(Box::new(Connection::new(
        read,
        write,
        version,
        url.path.clone(),
        Some((named, url.port)),
        ConnectMode::Daemon,
        false,
    )))
}

/// A remote over the system's `ssh`: the operator's command line (`fs::operator_ssh`), started at the handshake with the
/// arguments gitoxide gives an OpenSSH client.
pub(crate) struct SshTransport {
    url: gix::Url,
    command: String,
    version: Protocol,
    stop: Stop,
    connection: Option<Connection<Watched, ChildStdin>>,
}

impl SshTransport {
    pub(crate) fn new(url: gix::Url, command: String, version: Protocol, stop: &Stop) -> Self {
        Self {
            url,
            command,
            version,
            stop: stop.clone(),
            connection: None,
        }
    }

    /// `[user@]host` as `ssh` takes it: none that it could read as an option.
    fn destination(&self) -> std::io::Result<String> {
        let plain = |text: &str| !text.is_empty() && !text.starts_with('-');
        match (self.url.user(), self.url.host()) {
            (Some(user), Some(host)) if plain(user) && !host.is_empty() => Ok(format!("{user}@{host}")),
            (None, Some(host)) if plain(host) => Ok(host.to_string()),
            _ => Err(IoError::new(
                ErrorKind::InvalidInput,
                "the ssh address has no plain user and host",
            )),
        }
    }

    fn start(&self, service: Service) -> std::io::Result<Child> {
        let destination = self.destination()?;
        let path = gix::url::expand_path::for_shell(self.url.path.clone());
        if path.trim().first() == Some(&b'-') {
            return Err(IoError::new(
                ErrorKind::InvalidInput,
                "the ssh address's path starts with -",
            ));
        }
        let mut command = Command::new(gix::path::env::shell());
        command
            .args(["-c", &format!("{} \"$@\"", self.command), "ssh"])
            // English messages, which the end of a connection is told from
            .env("LANG", "C")
            .env("LC_ALL", "C");
        if self.version != Protocol::V1 {
            command
                .args(["-o", "SendEnv=GIT_PROTOCOL"])
                .env("GIT_PROTOCOL", format!("version={}", self.version as usize));
        }
        if let Some(port) = self.url.port {
            command.arg(format!("-p{port}"));
        }
        for name in REPOSITORY_ENV {
            command.env_remove(name);
        }
        // a group of its own, so what it starts (a shell, a wrapper's ssh) ends with it
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        command
            .arg(destination)
            .arg(service.as_str())
            .arg(gix::quote::single(path.as_ref()).to_os_str_lossy())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
    }
}

/// End `child`, which may be running still, and all of its process group.
fn end_group(mut child: Child) {
    #[cfg(unix)]
    if let Some(group) = i32::try_from(child.id()).ok().and_then(rustix::process::Pid::from_raw) {
        // it has ended when there is none
        let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// The kind of failure a line of `ssh`'s messages tells, as gitoxide reads them: a login that was refused is asked
/// credentials for, and a host that is not reached is no reason to try again.
fn failure_of(line: &str) -> Option<ErrorKind> {
    if line.to_ascii_lowercase().contains("permission denied") {
        Some(ErrorKind::PermissionDenied)
    } else if line.contains("resolve hostname") {
        Some(ErrorKind::ConnectionRefused)
    } else if ["connect to host", "Connection to ", "Connection closed by "]
        .iter()
        .any(|said| line.contains(said))
    {
        Some(ErrorKind::NotFound)
    } else {
        None
    }
}

impl TransportWithoutIO for SshTransport {
    fn set_credentials(&mut self, credentials: gix::sec::identity::Credentials) -> Result<(), ClientError> {
        let gix::sec::identity::Credentials::UsernamePassword { username, .. } = credentials else {
            return Err(ClientError::AuthenticationUnsupported);
        };
        self.url.set_user((!username.is_empty()).then_some(username));
        Ok(())
    }

    fn to_url(&self) -> Cow<'_, BStr> {
        Cow::Owned::<BStr>(self.url.to_bstring())
    }

    fn connection_persists_across_multiple_requests(&self) -> bool {
        true
    }

    fn configure(&mut self, _config: &dyn std::any::Any) -> gix::Result {
        Ok(())
    }
}

impl Transport for SshTransport {
    fn handshake<'a>(
        &mut self,
        service: Service,
        extra_parameters: &'a [(&'a str, Option<&'a str>)],
    ) -> Result<SetServiceResponse<'_>, ClientError> {
        // one of a handshake before this ends first
        self.connection = None;
        let mut child = self.start(service)?;
        let missing = || IoError::other("ssh was started with no pipe");
        let (Some(stdin), Some(stdout), Some(stderr)) = (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err(missing().into());
        };
        let failed = Arc::new(OnceLock::new());
        let told = Arc::clone(&failed);
        let messages = std::thread::Builder::new()
            .name("git-fetch-ssh-messages".to_string())
            .spawn(move || {
                for line in std::io::BufReader::new(stderr).split(b'\n').map_while(Result::ok) {
                    let line = String::from_utf8_lossy(&line).trim_end().to_string();
                    match failure_of(&line) {
                        Some(kind) => drop(told.set((kind, line))),
                        None => tracing::info!("git fetch over ssh: {line}"),
                    }
                }
            });
        let child = Mutex::new(Some(child));
        let end: End = Arc::new(move || {
            // once: after the wait its id may be another program's
            if let Some(child) = lock(&child).take() {
                end_group(child);
            }
        });
        let stdout = Messaged {
            from: stdout,
            messages: Some(messages?),
        };
        let read = Watched::new(stdout, &self.stop, failed, end)?;
        self.connection
            .insert(Connection::new(
                read,
                stdin,
                self.version,
                self.url.path.clone(),
                None::<(String, Option<u16>)>,
                ConnectMode::Process,
                false,
            ))
            .handshake(service, extra_parameters)
    }

    fn request(
        &mut self,
        write_mode: WriteMode,
        on_into_read: MessageKind,
        trace: bool,
    ) -> Result<RequestWriter<'_>, ClientError> {
        self.connection
            .as_mut()
            .ok_or(ClientError::MissingHandshake)?
            .request(write_mode, on_into_read, trace)
    }
}

/// `ssh`'s output, which ends once its messages have been read too: they say why it ended.
struct Messaged<R> {
    from: R,
    messages: Option<std::thread::JoinHandle<()>>,
}

impl<R: Read> Read for Messaged<R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let read = self.from.read(buffer);
        if !matches!(read, Ok(1..)) {
            // a while, not to the messages' end: a shared connection's master, which ssh may leave behind, keeps them open
            let since = std::time::Instant::now();
            while self.messages.as_ref().is_some_and(|messages| !messages.is_finished())
                && since.elapsed() < MESSAGES_WAIT
            {
                std::thread::sleep(Duration::from_millis(5));
            }
            self.messages = None;
        }
        read
    }
}

#[cfg(all(test, unix))]
#[path = "watched_tests.rs"]
mod tests;
