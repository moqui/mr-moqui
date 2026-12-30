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

//! The `moqui>` command line (plans/archive/Terminal-Fancy.md §6): the loop that reads a line, runs it with [`shell`]
//! and writes its output, on any byte stream. SSH's admin shell runs it on a channel. `apps` at the prompt runs the
//! terminal client on the same stream, and the prompt comes back when it ends.

use std::pin::Pin;
use std::sync::Weak;
use std::task::{Context, Poll};

use moqui_core::context::ExecutionContextFactory;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};

#[cfg(all(feature = "devtools", feature = "tui", unix))]
pub(crate) mod attach;
#[cfg(all(feature = "devtools", feature = "tui"))]
mod chat;
#[cfg(all(feature = "devtools", feature = "tui", unix))]
mod drive;
#[cfg(all(feature = "devtools", feature = "tui", unix))]
pub(crate) mod host;
pub(crate) mod line;
pub(crate) mod shell;

/// A prompt's user: the username it was opened with, and the id of the account that was, which every later line is run
/// as: a username given to another account since is not this user's.
#[derive(Clone)]
pub(crate) struct PromptUser {
    pub username: String,
    user_id: String,
    /// The scope of the narrow credential the prompt was opened with, as [`crate::term::session::Account`] has it.
    #[cfg_attr(not(feature = "devtools"), allow(dead_code))]
    scope: Option<String>,
}

impl PromptUser {
    /// Of the account `user_id`, whose username is `username` as the prompt opens.
    #[cfg_attr(not(feature = "ssh"), allow(dead_code))]
    pub fn signed_in(username: &str, user_id: &str) -> Self {
        Self {
            username: username.to_string(),
            user_id: user_id.to_string(),
            scope: None,
        }
    }

    #[cfg(feature = "devtools")]
    pub fn of(account: &crate::term::session::Account) -> Self {
        Self {
            scope: account.scope.clone(),
            ..Self::signed_in(&account.name, &account.id)
        }
    }

    /// Sign the user in on this request worker.
    ///
    /// # Errors
    ///
    /// Returns an error when the account may not sign in, or the username is another account's now.
    pub fn log_in(&self) -> Result<(), moqui_core::context::Error> {
        moqui_core::user::internal_login_scoped(&self.username, self.scope.as_deref())?;
        if moqui_core::user::current_user_id()?.as_deref() != Some(self.user_id.as_str()) {
            moqui_core::user::logout_local()?;
            return Err(moqui_core::context::Error::new(
                "this account has another username now; open a new command line",
            ));
        }
        Ok(())
    }

    /// The scope of the credential the prompt was opened with, when it is a narrow one.
    #[cfg_attr(not(all(feature = "devtools", unix)), allow(dead_code))]
    pub fn scope(&self) -> Option<&str> {
        self.scope.as_deref()
    }

    /// The account's id.
    #[cfg_attr(not(all(feature = "devtools", unix)), allow(dead_code))]
    pub fn user_id(&self) -> &str {
        &self.user_id
    }
}

/// What `sh`, `profiles`, `sessions` and `attach` need at a prompt: a build with host sessions and a transport that offers them.
#[cfg(all(feature = "devtools", feature = "tui", unix))]
pub(crate) type HostCommand = Option<host::HostAccess>;
#[cfg(not(all(feature = "devtools", feature = "tui", unix)))]
#[derive(Default)]
pub(crate) struct HostCommand;

/// `sh`, `profiles`, `sessions`, `attach`, `capture`, `send` or `wait`, when `text` is one: what it printed. `None` for
/// any other line.
#[cfg(all(feature = "devtools", feature = "tui", unix))]
async fn host_command<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    stream: &mut S,
    text: &str,
    host: &mut HostCommand,
    factory: &Weak<ExecutionContextFactory>,
    user: &PromptUser,
    newline: &str,
) -> Option<String> {
    let (command, rest) = text.trim().split_once(char::is_whitespace).unwrap_or((text.trim(), ""));
    match command {
        "sessions" => Some(host::sessions(factory, user).await),
        "capture" | "send" | "wait" => {
            let Some(access) = host.as_ref() else {
                return Some(format!("{command}: not available here"));
            };
            Some(match command {
                "capture" => drive::capture(access, rest).await,
                "send" => drive::send(access, rest).await,
                _ => drive::wait(access, rest).await,
            })
        }
        "profiles" | "sh" | "attach" => {
            let Some(access) = host.as_mut() else {
                return Some(format!("{command}: not available here"));
            };
            if command == "profiles" {
                return Some(host::profiles(access).await);
            }
            if command == "attach" {
                let _ = stream.write_all(PASTE_OFF).await;
                let printed = attach::run(stream, access, rest.trim()).await;
                let _ = stream.write_all(b"\x1b]2;moqui>\x07").await;
                let _ = stream.write_all(PASTE_ON).await;
                return Some(printed);
            }
            let _ = stream.write_all(PASTE_OFF).await;
            let status = host::run(stream, access, rest.trim(), newline).await;
            // the program's title (OSC 2) is the prompt's again
            let _ = stream.write_all(b"\x1b]2;moqui>\x07").await;
            let _ = stream.write_all(PASTE_ON).await;
            Some(if status == 0 {
                String::new()
            } else {
                format!("sh: exited {status}")
            })
        }
        _ => None,
    }
}

/// `sh`, `profiles`, `sessions` or `attach`: not in a build without host sessions.
#[cfg(not(all(feature = "devtools", feature = "tui", unix)))]
async fn host_command<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    _stream: &mut S,
    text: &str,
    _host: &mut HostCommand,
    _factory: &Weak<ExecutionContextFactory>,
    _user: &PromptUser,
    _newline: &str,
) -> Option<String> {
    let command = text.split_whitespace().next().unwrap_or_default();
    matches!(
        command,
        "sh" | "profiles" | "sessions" | "attach" | "capture" | "send" | "wait"
    )
    .then(|| format!("{command}: not available in this build"))
}

/// The longest command line, and the longest `js` block.
const MAX_LINE: usize = 1024 * 1024;
const PROMPT: &str = "moqui> ";
/// The prompt of a `js` block's lines.
const BLOCK_PROMPT: &str = "... ";

/// What `apps` gets on a channel: the client, or why not.
#[cfg(feature = "tui")]
pub(crate) type AppsAccess = Result<crate::term::Start, &'static str>;
#[cfg(not(feature = "tui"))]
pub(crate) type AppsAccess = Result<(), &'static str>;

/// Run `apps` on the stream, or write why it cannot run. Returns the exit status.
pub(crate) async fn run_apps<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    stream: &mut S,
    access: AppsAccess,
    newline: &str,
) -> u32 {
    match access {
        #[cfg(feature = "tui")]
        Ok(mut start) => {
            let ended = crate::term::serve(stream, &mut start).await;
            if let Some(note) = ended.note {
                let _ = stream.write_all(format!("apps: {note}{newline}").as_bytes()).await;
            }
            ended.status
        }
        #[cfg(not(feature = "tui"))]
        Ok(()) => 1,
        Err(reason) => {
            let _ = stream.write_all(format!("{reason}{newline}").as_bytes()).await;
            1
        }
    }
}

/// A command's output as it is written to the client's terminal: C0 and C1 controls other than tab and newline, and the
/// bidirectional overrides and isolates, are dropped (as the TUI's `clean_text` does), so an error that quotes stored
/// text cannot drive the administrator's terminal (a title change, an OSC 52 clipboard write: SEC-FIL-63); then each
/// newline is `newline`.
pub(crate) fn with_newlines(text: &str, newline: &str) -> String {
    let clean: String = text.chars().filter(|ch| !terminal_unsafe(*ch)).collect();
    if newline == "\n" {
        clean
    } else {
        clean.replace('\n', newline)
    }
}

fn terminal_unsafe(ch: char) -> bool {
    let code = u32::from(ch);
    (code < 0x20 && ch != '\t' && ch != '\n')
        || (0x7F..0xA0).contains(&code)
        || (0x202A..=0x202E).contains(&code)
        || (0x2066..=0x2069).contains(&code)
}

/// The commands, for completion.
const COMMANDS: [&str; 15] = [
    "apps", "attach", "cache", "capture", "entity", "exit", "help", "js", "profiles", "send", "service", "sessions",
    "sh", "status", "wait",
];
/// The history kept for a user (a preference), and its longest.
const HISTORY_PREFERENCE: &str = "TERMINAL_HISTORY";
const HISTORY_MAX: usize = 500;
/// Completion lists at most this many choices.
const CHOICES_SHOWN: usize = 60;
/// Bracketed paste on, and off: on while the prompt reads, off while another program has the terminal.
const PASTE_ON: &[u8] = b"\x1b[?2004h";
const PASTE_OFF: &[u8] = b"\x1b[?2004l";

/// The lines of `history` the preference keeps ([`shell::history_text`]): no parameters of a call and nothing of
/// `js`, each one once in a row.
fn kept_history(history: &[String]) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    for line in history.iter().filter_map(|line| shell::history_text(line)) {
        if kept.last() != Some(&line) {
            kept.push(line);
        }
    }
    kept
}

/// The user's command history, oldest first: the `TERMINAL_HISTORY` preference, a JSON list, read with the same rule
/// it is written by, so a list kept before it holds no parameters or code once read.
async fn load_history(factory: &Weak<ExecutionContextFactory>, user: &PromptUser) -> Vec<String> {
    let user = user.clone();
    let loaded = crate::worker::on_pool(factory, move |_| {
        user.log_in()?;
        moqui_core::user::get_preference(HISTORY_PREFERENCE)
    })
    .await;
    match loaded {
        Ok(Some(text)) => kept_history(&serde_json::from_str::<Vec<String>>(&text).unwrap_or_default()),
        _ => Vec::new(),
    }
}

async fn save_history(factory: &Weak<ExecutionContextFactory>, user: &PromptUser, history: &[String]) {
    let Ok(text) = serde_json::to_string(&kept_history(history)) else {
        return;
    };
    let user = user.clone();
    let saved = crate::worker::on_pool(factory, move |_| {
        user.log_in()?;
        moqui_core::user::set_preference(HISTORY_PREFERENCE, Some(&text))
    })
    .await;
    if let Err(err) = saved {
        tracing::debug!("the command history was not kept: {}", err.message());
    }
}

/// The choices for the word being completed in `before` (the line up to the cursor).
async fn choices(
    factory: &Weak<ExecutionContextFactory>,
    user: &PromptUser,
    host: &HostCommand,
    before: &str,
) -> (String, Vec<String>) {
    let words: Vec<&str> = before.split_whitespace().collect();
    let word = if before.ends_with(char::is_whitespace) {
        String::new()
    } else {
        words.last().map(|word| (*word).to_string()).unwrap_or_default()
    };
    let position = if word.is_empty() { words.len() } else { words.len() - 1 };
    let all: Vec<String> = match (position, words.first().copied()) {
        (0, _) => COMMANDS.iter().map(|command| (*command).to_string()).collect(),
        (1, Some("cache")) => vec!["clear".to_string()],
        (1, Some(command @ ("service" | "entity"))) => {
            let command = command.to_string();
            let user = user.clone();
            crate::worker::on_pool(factory, move |factory| {
                user.log_in()?;
                Ok(if command == "service" {
                    moqui_core::service::info::known_service_names()
                } else {
                    factory
                        .entity()
                        .map(|facade| moqui_core::entity::info::all_entity_names(&facade, ""))
                        .unwrap_or_default()
                })
            })
            .await
            .unwrap_or_default()
        }
        (1, Some("sh")) => sh_profiles(host).await,
        (1, Some("attach" | "capture" | "send" | "wait")) => session_ids(factory, user, host),
        _ => Vec::new(),
    };
    let matching = all.into_iter().filter(|choice| choice.starts_with(&word)).collect();
    (word, matching)
}

/// The host profiles `sh` may run, for completion.
#[cfg(all(feature = "devtools", feature = "tui", unix))]
async fn sh_profiles(host: &HostCommand) -> Vec<String> {
    match host {
        Some(access) => host::profile_names(access).await,
        None => Vec::new(),
    }
}

#[cfg(not(all(feature = "devtools", feature = "tui", unix)))]
async fn sh_profiles(_host: &HostCommand) -> Vec<String> {
    Vec::new()
}

/// The session ids `attach` completes: over SSH only, as `attach` runs.
#[cfg(all(feature = "devtools", feature = "tui", unix))]
fn session_ids(factory: &Weak<ExecutionContextFactory>, user: &PromptUser, host: &HostCommand) -> Vec<String> {
    match host {
        Some(access) if access.facts.ssh => attach::session_ids(factory, user),
        _ => Vec::new(),
    }
}

#[cfg(not(all(feature = "devtools", feature = "tui", unix)))]
fn session_ids(_factory: &Weak<ExecutionContextFactory>, _user: &PromptUser, _host: &HostCommand) -> Vec<String> {
    Vec::new()
}

/// Complete the word before the cursor: what the choices share is added, and with several, they are listed.
async fn complete<S: tokio::io::AsyncWrite + Unpin>(
    stream: &mut S,
    editor: &mut line::LineEditor,
    factory: &Weak<ExecutionContextFactory>,
    user: &PromptUser,
    host: &HostCommand,
) -> std::io::Result<()> {
    let (word, choices) = choices(factory, user, host, &editor.before_cursor()).await;
    let mut out = Vec::new();
    match choices.as_slice() {
        [] => {}
        [only] => editor.insert(&format!("{} ", &only[word.len()..]), &mut out),
        several => {
            let shared = line::common_prefix(several);
            if shared.len() > word.len() {
                editor.insert(&shared[word.len()..], &mut out);
            } else {
                let mut list = several
                    .iter()
                    .take(CHOICES_SHOWN)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("  ");
                if several.len() > CHOICES_SHOWN {
                    list.push_str(&format!("  ... ({} in all)", several.len()));
                }
                out.extend_from_slice(b"\r\n");
                out.extend_from_slice(list.as_bytes());
                out.extend_from_slice(b"\r\n");
                editor.redraw(&mut out);
            }
        }
    }
    stream.write_all(&out).await
}

/// The client's stream with what the prompt read past the line it runs, which whoever reads next gets first: a read may
/// hold several lines, and those typed ahead of `sh`, `attach` or `apps` are for that program.
struct Ahead<S> {
    stream: S,
    ahead: Vec<u8>,
}

impl<S: AsyncRead + Unpin> AsyncRead for Ahead<S> {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<std::io::Result<()>> {
        if self.ahead.is_empty() {
            return Pin::new(&mut self.stream).poll_read(cx, buf);
        }
        let taken = self.ahead.len().min(buf.remaining());
        buf.put_slice(&self.ahead[..taken]);
        self.ahead.drain(..taken);
        Poll::Ready(Ok(()))
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Ahead<S> {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

/// The interactive loop: a prompt, a line, its output. With a PTY the client does not echo, so the line editor
/// ([`line`]) echoes and edits: the cursor keys, history (kept per user), Tab completion and a bracketed paste. With
/// none (an SSH exec) lines are only gathered. `apps` runs the terminal client on the stream, and the prompt comes back
/// when it ends. `from` is the client's address, for the audit of each command ([`shell::run`]). Returns the exit status.
pub(crate) async fn interactive<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    stream: S,
    factory: &Weak<ExecutionContextFactory>,
    user: &PromptUser,
    from: &str,
    pty: bool,
    apps: AppsAccess,
    mut host: HostCommand,
) -> u32 {
    let mut stream = Ahead {
        stream,
        ahead: Vec::new(),
    };
    let newline = if pty { "\r\n" } else { "\n" };
    let history = if pty {
        load_history(factory, user).await
    } else {
        Vec::new()
    };
    let mut editor = line::LineEditor::new(PROMPT, pty, MAX_LINE, history, HISTORY_MAX);
    let greeting = format!(
        "MR-Moqui command line for {}: help lists the commands, apps opens the applications, sh a shell{newline}",
        user.username
    );
    let paste_on = if pty { PASTE_ON } else { b"" };
    if stream.write_all(greeting.as_bytes()).await.is_err()
        || stream.write_all(paste_on).await.is_err()
        || stream.write_all(PROMPT.as_bytes()).await.is_err()
    {
        return 1;
    }
    let mut block: Option<Vec<String>> = None;
    let mut block_len = 0_usize;
    let mut kept = editor.history().len();
    let mut buffer = [0u8; 4096];
    loop {
        let read = match stream.read(&mut buffer).await {
            Ok(0) | Err(_) => break,
            Ok(read) => read,
        };
        let mut echo: Vec<u8> = Vec::new();
        let (edits, used) = editor.feed_one(&buffer[..read], &mut echo);
        // the rest is read first next time, by the prompt or by what the line starts
        stream.ahead.splice(..0, buffer[used..read].iter().copied());
        if !echo.is_empty() && stream.write_all(&echo).await.is_err() {
            return 1;
        }
        for edit in edits {
            let text = match edit {
                line::Edit::Line(text) => text,
                line::Edit::TooLong => {
                    block = None;
                    editor.set_prompt(PROMPT);
                    let message = format!("the line is longer than {MAX_LINE} bytes and was dropped");
                    if refuse(&mut stream, &message, newline).await.is_err() {
                        return 1;
                    }
                    continue;
                }
                line::Edit::Cancel => {
                    block = None;
                    editor.set_prompt(PROMPT);
                    if pty && stream.write_all(PROMPT.as_bytes()).await.is_err() {
                        return 1;
                    }
                    continue;
                }
                line::Edit::End => {
                    if pty {
                        save_history(factory, user, editor.history()).await;
                    }
                    return 0;
                }
                line::Edit::Complete => {
                    if pty && complete(&mut stream, &mut editor, factory, user, &host).await.is_err() {
                        return 1;
                    }
                    continue;
                }
            };
            if pty && editor.history().len() != kept {
                kept = editor.history().len();
                save_history(factory, user, editor.history()).await;
            }
            // A `js` block gathers lines until a line with only `.`.
            if let Some(lines) = block.as_mut() {
                block_len = block_len.saturating_add(text.len() + 1);
                if block_len > MAX_LINE {
                    block = None;
                    editor.set_prompt(PROMPT);
                    let message = format!("the js block is longer than {MAX_LINE} bytes and was dropped");
                    if refuse(&mut stream, &message, newline).await.is_err() {
                        return 1;
                    }
                    continue;
                }
                if text.trim() == "." {
                    let code = lines.join("\n");
                    block = None;
                    editor.set_prompt(PROMPT);
                    let outcome = shell::run(factory, user, from, &format!("js {code}")).await;
                    if write_outcome(&mut stream, &outcome.text, newline).await.is_err() {
                        return 1;
                    }
                } else {
                    lines.push(text);
                    if stream.write_all(BLOCK_PROMPT.as_bytes()).await.is_err() {
                        return 1;
                    }
                    continue;
                }
            } else if shell::starts_block(&text) {
                block = Some(Vec::new());
                block_len = 0;
                editor.set_prompt(BLOCK_PROMPT);
                if stream
                    .write_all(format!("end with a line of .{newline}{BLOCK_PROMPT}").as_bytes())
                    .await
                    .is_err()
                {
                    return 1;
                }
                continue;
            } else if text.trim() == "apps" {
                // `apps` takes the stream until it ends; a second `apps` gets a fresh window watch.
                #[cfg(feature = "tui")]
                let access = match &apps {
                    Ok(start) => Ok(start.again()),
                    Err(reason) => Err(*reason),
                };
                // without the client the access is a plain `Result` that copies
                #[cfg(not(feature = "tui"))]
                let access = apps;
                let _ = stream.write_all(if pty { PASTE_OFF } else { b"" }).await;
                run_apps(&mut stream, access, newline).await;
                let _ = stream.write_all(paste_on).await;
            } else if let Some(printed) = host_command(&mut stream, &text, &mut host, factory, user, newline).await {
                if write_outcome(&mut stream, &printed, newline).await.is_err() {
                    return 1;
                }
            } else {
                let outcome = shell::run(factory, user, from, &text).await;
                if outcome.exit {
                    let _ = stream.write_all(format!("bye{newline}").as_bytes()).await;
                    if pty {
                        let _ = stream.write_all(PASTE_OFF).await;
                    }
                    return 0;
                }
                if write_outcome(&mut stream, &outcome.text, newline).await.is_err() {
                    return 1;
                }
            }
            if stream.write_all(PROMPT.as_bytes()).await.is_err() {
                return 1;
            }
        }
    }
    0
}

/// An input the shell refuses: the message, then a fresh prompt.
async fn refuse<W: AsyncWriteExt + Unpin>(stream: &mut W, message: &str, newline: &str) -> std::io::Result<()> {
    stream
        .write_all(format!("error: {}{newline}{PROMPT}", with_newlines(message, newline)).as_bytes())
        .await
}

async fn write_outcome<W: AsyncWriteExt + Unpin>(stream: &mut W, text: &str, newline: &str) -> std::io::Result<()> {
    if text.is_empty() {
        return Ok(());
    }
    stream.write_all(with_newlines(text, newline).as_bytes()).await?;
    stream.write_all(newline.as_bytes()).await
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
