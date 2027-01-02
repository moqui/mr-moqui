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

//! `moqui term` (plans/archive/Terminal-Fancy2.md §4.3): list, read, type into, wait on and read the events of the user's
//! terminal sessions on a running server, over its REST (`/rest/s1/moqui/terminal`). Inside one of the user's shells it
//! takes that session's `MOQUI_TERMINAL_TOKEN`, to the terminal's socket (`MOQUI_TERMINAL_SOCKET`, `crate::term::socket`)
//! or, where that is not there, the server's web address (`MOQUI_TERMINAL_URL`); with `--server URL` the login key
//! `moqui tui --server` keeps for that server, or `MOQUI_LOGIN_KEY`, and `--ticket` for the recent sign-in a command
//! line or a shell asks from another machine.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use moqui_lib::error::Error;
use serde_json::Value as Json;

use crate::term::token::{SESSION_ENV, SOCKET_ENV, TOKEN_ENV, URL_ENV};

/// The longest one wait call holds the connection: proxies let it through, and the command waits again.
const WAIT_SLICE: u64 = 25;

/// How a call is signed in.
enum Auth {
    Token { session: String, token: String },
    Key(String),
}

struct Client {
    base: String,
    auth: Auth,
    ticket: String,
    http: reqwest::blocking::Client,
}

/// The client of the calls, which follows no redirect: the key or the token goes to the named server alone. With a
/// `socket` every call goes to it, whatever host its URL names.
fn http(socket: Option<&Path>) -> Result<reqwest::blocking::Client, Error> {
    // no outbound address guard (moqui_lib::http): the operator's own command, to the server they name on their machine
    let builder = moqui_lib::dev_ca::builder(false)?
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(WAIT_SLICE + 30))
        .user_agent(concat!("moqui-term/", env!("CARGO_PKG_VERSION")));
    #[cfg(unix)]
    let builder = match socket {
        Some(socket) => builder.unix_socket(socket),
        None => builder,
    };
    #[cfg(not(unix))]
    let _ = socket;
    builder.build().map_err(|err| Error::new(format!("HTTP client: {err}")))
}

/// What a session's environment gives `moqui term`.
#[derive(Default)]
struct SessionEnv {
    session: Option<String>,
    token: Option<String>,
    socket: Option<PathBuf>,
    url: Option<String>,
}

/// The way from a session to its server.
#[derive(Debug, PartialEq, Eq)]
enum Way {
    Socket(PathBuf),
    Url(String),
}

impl SessionEnv {
    fn of_process(env: &dyn Fn(&str) -> Option<String>) -> Self {
        Self {
            session: env(SESSION_ENV),
            token: env(TOKEN_ENV),
            socket: env(SOCKET_ENV).map(PathBuf::from),
            url: env(URL_ENV),
        }
    }

    /// The session, its token and the way to its server: the socket when a server `answers` it, else the web address. An
    /// error says which of them is missing.
    fn way(self, answers: &dyn Fn(&Path) -> bool) -> Result<(String, String, Way), Error> {
        let Some(session) = self.session else {
            return Err(Error::new(
                "moqui term runs inside one of your terminal sessions on a server, or with --server URL",
            ));
        };
        let (Some(token), true) = (self.token, self.socket.is_some() || self.url.is_some()) else {
            return Err(Error::new(format!(
                "this terminal session was given no way to its server ({TOKEN_ENV}, with {SOCKET_ENV} or {URL_ENV}): it \
                 was opened by an earlier build, or when the server had neither its terminal socket nor a web listener. \
                 Open a new terminal, or name a server with --server URL"
            )));
        };
        match (self.socket, self.url) {
            (Some(socket), _) if answers(&socket) => Ok((session, token, Way::Socket(socket))),
            (_, Some(url)) => Ok((session, token, Way::Url(url.trim_end_matches('/').to_string()))),
            (socket, None) => Err(Error::new(format!(
                "the server of this terminal session does not answer at {}: it is stopped, or still starting",
                socket.unwrap_or_default().display()
            ))),
        }
    }
}

/// Whether a server takes connections at `socket`.
fn answers(socket: &Path) -> bool {
    #[cfg(unix)]
    {
        std::os::unix::net::UnixStream::connect(socket).is_ok()
    }
    #[cfg(not(unix))]
    {
        let _ = socket;
        false
    }
}

impl Client {
    fn connect(server: Option<&str>, ticket: &str) -> Result<Self, Error> {
        let env = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
        let (base, auth, socket) = match server {
            Some(url) => {
                let base = crate::tui_remote::base_url(url)?;
                let key = env("MOQUI_LOGIN_KEY")
                    .or_else(|| {
                        crate::tui_remote::key_file(&base)
                            .ok()
                            .and_then(|path| crate::tui_remote::stored_key(&path))
                    })
                    .ok_or_else(|| {
                        Error::new(format!(
                            "no login key for {base}: log in once with moqui tui --server {base}, or set MOQUI_LOGIN_KEY"
                        ))
                    })?;
                (base, Auth::Key(key), None)
            }
            None => {
                let (session, token, way) = SessionEnv::of_process(&env).way(&answers)?;
                let auth = Auth::Token { session, token };
                match way {
                    Way::Socket(socket) => ("http://localhost".to_string(), auth, Some(socket)),
                    Way::Url(url) => (url, auth, None),
                }
            }
        };
        Ok(Self {
            base,
            auth,
            ticket: ticket.to_string(),
            http: http(socket.as_deref())?,
        })
    }

    /// A call of the terminal resource: `path` below it, a GET with `query` or a POST of `body`.
    fn call(&self, path: &str, query: &[(&str, String)], body: Option<Json>) -> Result<Json, Error> {
        let url = format!("{}/rest/s1/moqui/terminal{path}", self.base);
        let mut request = match &body {
            Some(_) => self.http.post(&url),
            None => self.http.get(&url),
        };
        request = request.query(query).header("Accept", "application/json");
        if !self.ticket.is_empty() {
            request = request.header(crate::term::token::TICKET_HEADER, &self.ticket);
        }
        request = match &self.auth {
            Auth::Token { session, token } => request
                .header(crate::term::token::SESSION_HEADER, session)
                .header(crate::term::token::TOKEN_HEADER, token),
            Auth::Key(key) => request.header("login_key", key),
        };
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().map_err(|err| Error::new(format!("{url}: {err}")))?;
        let status = response.status();
        if let Some(moved) = crate::tui_remote::moved(status, response.headers()) {
            return Err(Error::new(format!("{url}: {moved}")));
        }
        let json: Json = response.json().unwrap_or(Json::Null);
        let errors = json
            .get("errors")
            .and_then(Json::as_str)
            .map(str::to_string)
            .or_else(|| json.get("errorCode").map(|_| json.to_string()));
        match errors {
            Some(errors) if !errors.is_empty() => Err(Error::new(errors.trim().to_string())),
            _ if !status.is_success() => Err(Error::new(format!("{url}: {status}"))),
            _ => Ok(json),
        }
    }
}

/// The value of `--name value` in `args`, and `args` without both.
pub(crate) fn take(args: &mut Vec<String>, name: &str) -> Option<String> {
    let at = args.iter().position(|arg| arg == name)?;
    args.remove(at);
    (at < args.len()).then(|| args.remove(at))
}

/// Whether `--name` is in `args`, taken out.
pub(crate) fn flag(args: &mut Vec<String>, name: &str) -> bool {
    let found = args.iter().position(|arg| arg == name);
    if let Some(at) = found {
        args.remove(at);
    }
    found.is_some()
}

fn print_lines(json: &Json) {
    for line in json.get("lines").and_then(Json::as_array).into_iter().flatten() {
        println!("{}", line.as_str().unwrap_or_default());
    }
}

fn id_of(args: &mut Vec<String>, command: &str) -> Result<String, Error> {
    if args.is_empty() || args[0].starts_with("--") {
        return Err(Error::new(format!("moqui term {command} <sessionId>")));
    }
    Ok(args.remove(0))
}

/// `moqui term <command> ...`: exits 1 on an error, `wait` 2 on a timeout, and `run` as its command did.
///
/// # Errors
///
/// Returns an error when the server cannot be reached, refuses the call, or the arguments are wrong.
pub fn dispatch(rest: &[String]) -> Result<i32, Error> {
    let mut args: Vec<String> = rest.to_vec();
    let server = take(&mut args, "--server");
    let ticket = take(&mut args, "--ticket").unwrap_or_default();
    let Some(command) = (!args.is_empty()).then(|| args.remove(0)) else {
        println!("{}", crate::usage::command_help("term").unwrap_or_default());
        return Ok(0);
    };
    let client = Client::connect(server.as_deref(), &ticket)?;
    match command.as_str() {
        "list" => {
            let json = client.call("", &[], None)?;
            for session in json.get("sessions").and_then(Json::as_array).into_iter().flatten() {
                let text = |key: &str| session.get(key).and_then(Json::as_str).unwrap_or_default().to_string();
                println!(
                    "{}\t{}\t{}\t{}\t{}",
                    text("id"),
                    text("kind"),
                    text("state"),
                    if text("status").is_empty() {
                        "-".to_string()
                    } else {
                        text("status")
                    },
                    text("title")
                );
            }
            Ok(0)
        }
        "capture" => {
            let id = id_of(&mut args, "capture")?;
            let scope = take(&mut args, "--scope").unwrap_or_else(|| "visible".to_string());
            let lines = take(&mut args, "--lines").unwrap_or_else(|| "24".to_string());
            let ansi = flag(&mut args, "--ansi");
            let mut query = vec![("scope", scope), ("lines", lines)];
            if ansi {
                query.push(("format", "ansi".to_string()));
            }
            let json = client.call(&format!("/{id}/screen"), &query, None)?;
            match json.get("ansi").and_then(Json::as_str).filter(|_| ansi) {
                Some(screen) => print!("{screen}"),
                None => print_lines(&json),
            }
            Ok(0)
        }
        "send" => {
            let id = id_of(&mut args, "send")?;
            let keys = take(&mut args, "--keys").unwrap_or_default();
            let text = args.join(" ");
            let json = client.call(
                &format!("/{id}/input"),
                &[],
                Some(serde_json::json!({"text": text, "keys": keys})),
            )?;
            println!("{}", json.get("count").and_then(Json::as_u64).unwrap_or(0));
            Ok(0)
        }
        "wait" => wait(&client, &mut args),
        "run" => run(&client, &mut args),
        "events" => {
            let id = id_of(&mut args, "events")?;
            let after = take(&mut args, "--after").unwrap_or_else(|| "0".to_string());
            let json = client.call(&format!("/{id}/events"), &[("after", after)], None)?;
            for event in json.get("events").and_then(Json::as_array).into_iter().flatten() {
                let field = |key: &str| {
                    event.get(key).map_or_else(String::new, |value| match value {
                        Json::String(text) => text.clone(),
                        Json::Null => String::new(),
                        other => other.to_string(),
                    })
                };
                println!(
                    "{}\t{}\t{}\t{}",
                    field("number"),
                    field("kind"),
                    field("status"),
                    field("text")
                );
            }
            Ok(0)
        }
        other => Err(Error::new(format!(
            "moqui term {other}: the commands are list, capture, send, run, wait and events (moqui help term)"
        ))),
    }
}

/// `moqui term wait <id> ...`: waits of at most [`WAIT_SLICE`] each until one matches or `--timeout` (300) passes.
fn wait(client: &Client, args: &mut Vec<String>) -> Result<i32, Error> {
    let id = id_of(args, "wait")?;
    let mut body = serde_json::Map::new();
    for (option, field) in [
        ("--status", "status"),
        ("--pattern", "pattern"),
        ("--quiet-ms", "quietMs"),
    ] {
        if let Some(value) = take(args, option) {
            body.insert(field.to_string(), Json::String(value));
        }
    }
    for (option, field) in [("--prompt", "prompt"), ("--ended", "ended")] {
        if flag(args, option) {
            body.insert(field.to_string(), Json::Bool(true));
        }
    }
    let total = take(args, "--timeout")
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(300)
        .min(300);
    let deadline = Instant::now() + Duration::from_secs(total);
    loop {
        let left = deadline
            .saturating_duration_since(Instant::now())
            .as_secs()
            .clamp(1, WAIT_SLICE);
        body.insert("timeoutSeconds".to_string(), Json::from(left));
        let json = client.call(&format!("/{id}/wait"), &[], Some(Json::Object(body.clone())))?;
        let matched = json.get("matched").and_then(Json::as_str).unwrap_or_default();
        if !matched.is_empty() || Instant::now() >= deadline {
            print_lines(&json);
            if matched.is_empty() {
                eprintln!("moqui term wait: timed out after {total} s");
                return Ok(2);
            }
            eprintln!("moqui term wait: {matched}");
            return Ok(0);
        }
        // the next slice looks from where this one did, so nothing written between them is missed
        if let Some(from) = json.get("from").and_then(Json::as_u64) {
            body.insert("fromCount".to_string(), Json::from(from));
        }
    }
}

/// `moqui term run <id> [--timeout S] line...`: the line run at the shell's prompt, its output printed, in waits of at
/// most [`WAIT_SLICE`]; exits with its status, 2 for a line the shell refused, and 124 when the time ran
/// out, as `timeout` does.
fn run(client: &Client, args: &mut Vec<String>) -> Result<i32, Error> {
    let id = id_of(args, "run")?;
    let total = take(args, "--timeout")
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(300);
    let line = args.join(" ");
    if line.trim().is_empty() {
        return Err(Error::new("moqui term run <sessionId> [--timeout S] line..."));
    }
    let deadline = Instant::now() + Duration::from_secs(total);
    let mut body = serde_json::json!({"text": line});
    loop {
        let left = deadline.saturating_duration_since(Instant::now()).as_secs();
        body["timeoutSeconds"] = Json::from(left.clamp(1, WAIT_SLICE));
        let json = client.call(&format!("/{id}/run"), &[], Some(body))?;
        let finished = json.get("finished").and_then(Json::as_bool).unwrap_or(false);
        if finished || Instant::now() >= deadline {
            let output = json.get("output").and_then(Json::as_str).unwrap_or_default();
            if !output.is_empty() {
                println!("{output}");
            }
            if !finished {
                eprintln!("moqui term run: still running after {total} s");
                return Ok(124);
            }
            // with no status the line started no command: a comment says nothing, one the shell refused says why
            let refused = i64::from(!output.is_empty()) * 2;
            let status = json.get("exitStatus").and_then(Json::as_i64).unwrap_or(refused);
            return Ok(i32::try_from(status).unwrap_or(1));
        }
        // no text goes on with the line typed there, and never types it again
        body = serde_json::json!({"fromCount": json.get("from")});
    }
}

#[cfg(test)]
mod tests {
    use super::{flag, take, Auth, Client, SessionEnv, Way};

    /// A key goes to the server that was named, over https or on this machine, and to none that server names.
    #[test]
    fn a_login_key_goes_to_the_named_server_alone() {
        assert!(Client::connect(Some("http://dev.example.com"), "").is_err());
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let elsewhere = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        elsewhere.set_nonblocking(true).unwrap();
        let location = format!("http://{}/elsewhere", elsewhere.local_addr().unwrap());
        let answering = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut asked = [0u8; 4096];
            let read = stream.read(&mut asked).unwrap();
            stream
                .write_all(
                    format!(
                        "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    )
                    .as_bytes(),
                )
                .unwrap();
            String::from_utf8_lossy(&asked[..read]).into_owned()
        });
        let client = Client {
            base,
            auth: Auth::Key("K1".to_string()),
            ticket: String::new(),
            http: super::http(None).unwrap(),
        };
        let refused = client.call("/sessions", &[], None).unwrap_err();
        assert!(refused.message().contains("/elsewhere"), "{refused}");
        assert!(answering.join().unwrap().contains("login_key: K1"));
        assert!(elsewhere.accept().is_err(), "nobody asked the other server");
    }

    /// Inside a session the socket is used while a server answers it, else the web address; and an error names what is
    /// missing, which in a session with neither is not that it is no session.
    #[test]
    fn a_session_reaches_its_server_by_the_socket_or_the_web_address() {
        let env = |socket: bool, url: bool| SessionEnv {
            session: Some("s1".to_string()),
            token: Some("t1".to_string()),
            socket: socket.then(|| "/run/drive.sock".into()),
            url: url.then(|| "http://127.0.0.1:8080/".to_string()),
        };
        let way = |env: SessionEnv, answers: bool| env.way(&|_| answers).map(|(_, _, way)| way);
        let by_url = Way::Url("http://127.0.0.1:8080".to_string());
        assert_eq!(
            way(env(true, true), true).unwrap(),
            Way::Socket("/run/drive.sock".into())
        );
        assert_eq!(way(env(true, true), false).unwrap(), by_url);
        assert_eq!(way(env(false, true), true).unwrap(), by_url);

        let refused = |env: SessionEnv| way(env, false).unwrap_err().message().to_string();
        let stopped = refused(env(true, false));
        assert!(stopped.contains("does not answer at /run/drive.sock"), "{stopped}");
        for without in [
            env(false, false),
            SessionEnv {
                token: None,
                ..env(true, true)
            },
        ] {
            let no_way = refused(without);
            assert!(no_way.contains("was given no way to its server"), "{no_way}");
        }
        let outside = refused(SessionEnv::default());
        assert!(outside.contains("inside one of your terminal sessions"), "{outside}");
    }

    #[test]
    fn options_are_taken_out_of_the_arguments() {
        let mut args: Vec<String> = ["s1", "--keys", "Enter", "make", "--prompt"]
            .iter()
            .map(|arg| (*arg).to_string())
            .collect();
        assert_eq!(take(&mut args, "--keys").as_deref(), Some("Enter"));
        assert!(flag(&mut args, "--prompt"));
        assert!(!flag(&mut args, "--prompt"));
        assert_eq!(args, ["s1", "make"]);
        assert_eq!(take(&mut args, "--keys"), None);
    }
}
