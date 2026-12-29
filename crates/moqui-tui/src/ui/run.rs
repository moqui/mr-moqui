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

//! The local loop on Revue's `App::run` (section 3.5), and the headless snapshot (4.5). Requests run on worker threads,
//! one per request, which the session's lanes keep to one per purpose; answers come back on a channel and are applied
//! on the next tick, so a slow request never stops the keys.

use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use revue::core::app::App;
use revue::event::{Event, Key as RevueKey, KeyEvent};

use crate::keys::{Key, KeyPress, KeyScheme, Mouse, MouseKind};
use crate::link::{Push, PushSink, RawBody, Reply, ScreenLink, Subscription};
use crate::session::Session;
use crate::theme::Theme;

use super::encode::{osc52, MOUSE_OFF, MOUSE_ON};
use super::AppView;

/// What `moqui tui` passes to the local loop.
#[derive(Debug, Default)]
pub struct LocalOptions {
    pub path: String,
    pub theme: Theme,
    /// Called with a note for the log: a theme value that did not apply.
    pub notes: Option<fn(&str)>,
    /// Log lines for the log pane (Alt+L).
    pub log: Option<mpsc::Receiver<String>>,
    /// `--keys`: this key scheme for this run, whatever the user's `TUI_KEYS` says.
    pub keys: Option<KeyScheme>,
}

/// How often it is asked whether the terminal is there still.
const TERMINAL_CHECK: Duration = Duration::from_millis(500);
/// How long the loop has to end by itself once it is not.
const LAST_WORDS: Duration = Duration::from_secs(1);

/// Run the client on this terminal until the user quits, or the terminal is gone: its window was closed, or the connection
/// it came over was lost. The loop is on a thread of its own, as its read of a terminal that is gone never comes back
/// (crossterm reads nothing over and over), whatever signal it was sent.
///
/// # Errors
///
/// Returns Revue's error when the terminal cannot be set up or drawn.
pub fn run_local<L: ScreenLink + 'static>(link: L, options: LocalOptions) -> revue::Result<()> {
    // a terminal that hung up is no terminal any more
    let input = std::io::stdin().is_terminal();
    let is_gone = move || {
        !(if input {
            std::io::stdin().is_terminal()
        } else {
            std::io::stdout().is_terminal()
        })
    };
    let ends = until_gone(move || run_loop(link, options), is_gone);
    ends.unwrap_or(Ok(()))
}

/// What `run` comes to, on a thread of its own; none when `is_gone` says so first and it does not end by itself soon.
fn until_gone<T: Send + 'static>(run: impl FnOnce() -> T + Send + 'static, is_gone: impl Fn() -> bool) -> Option<T> {
    let (ended, end) = mpsc::channel();
    let client = std::thread::spawn(move || {
        let _ = ended.send(run());
    });
    loop {
        match end.recv_timeout(TERMINAL_CHECK) {
            Ok(result) => return Some(result),
            Err(mpsc::RecvTimeoutError::Timeout) if is_gone() => return end.recv_timeout(LAST_WORDS).ok(),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => match client.join() {
                Err(panic) => std::panic::resume_unwind(panic),
                Ok(()) => return None,
            },
        }
    }
}

/// Open the channel to the server, before the first request goes out: the first screen is then watched as those after it.
fn open_channel<L: ScreenLink>(view: &mut AppView<Arc<L>>, link: &L, sink: PushSink) -> Option<Subscription> {
    let subscription = link.subscribe(sink);
    let session = view.session_mut();
    session.set_pushed(subscription.is_some());
    session.set_frames(subscription.as_deref().is_some_and(|pushes| pushes.takes_frames()));
    subscription
}

fn run_loop<L: ScreenLink + 'static>(link: L, options: LocalOptions) -> revue::Result<()> {
    let link = Arc::new(link);
    let mut view = AppView::with_session(Session::start(&options.path), Arc::clone(&link));
    view.set_theme(options.theme.clone());
    view.session_mut().set_key_scheme_override(options.keys);
    let (done_tx, done_rx) = mpsc::channel::<(u64, Reply)>();
    let done_tx = move |id, reply| {
        let _ = done_tx.send((id, reply));
    };
    let notes = options.notes;
    let log = options.log;
    // Revue's terminal setup does not turn on bracketed paste, so a paste would arrive as keys and a newline in it would
    // submit a form; ask for it before the loop and turn it off after (section 3.3).
    let mut out = std::io::stdout();
    let _ = out.write_all(b"\x1b[?2004h");
    let _ = out.flush();
    let (push_tx, push_rx) = mpsc::channel::<Push>();
    let sink: PushSink = Arc::new(move |push| {
        let _ = push_tx.send(push);
    });
    let subscription = open_channel(&mut view, &*link, sink);
    send(&mut view, &link, &done_tx);
    // The title line's clock moves once a minute; nothing else redraws an idle screen.
    let mut minute = jiff::ZonedDateTime::now().minute();
    let result = App::builder()
        .mouse_capture(false)
        .build()
        .run(view, move |event, view, app| {
            let changed = match event {
                Event::Key(key) => {
                    // Revue quits on Ctrl+C unless told not to; here it copies, and Ctrl+Q quits.
                    if key.is_ctrl_c() {
                        app.prevent_default();
                    }
                    let quit = from_revue(key).is_some_and(|press| view.key(&press));
                    if quit {
                        app.quit();
                    }
                    true
                }
                Event::Paste(text) => {
                    view.session_mut().paste(text);
                    true
                }
                Event::Resize(width, height) => {
                    view.session_mut().resize(*width, *height);
                    true
                }
                Event::Tick => {
                    let mut any = false;
                    while let Ok((id, reply)) = done_rx.try_recv() {
                        view.session_mut().on_reply(id, reply);
                        any = true;
                    }
                    while let Ok(push) = push_rx.try_recv() {
                        view.session_mut().on_push(&push);
                        any = true;
                    }
                    if let Some(log) = &log {
                        while let Ok(line) = log.try_recv() {
                            view.push_log(line);
                            any |= view.session().log_open();
                        }
                    }
                    // Timers: the message's expiry, the counters, a search waiting for the typing to stop.
                    any |= view.session_mut().on_time(Instant::now());
                    let now = jiff::ZonedDateTime::now().minute();
                    any |= now != minute;
                    minute = now;
                    // The spinner moves while a request runs.
                    any || view.session().is_busy()
                }
                // Revue's mouse capture stays off (it is fixed when the app is built); the session's mouse mode is
                // written below, and crossterm reads the reports either way.
                Event::Mouse(mouse) => {
                    from_revue_mouse(mouse).is_some_and(|mouse| view.on_mouse(&mouse, Instant::now()))
                }
                Event::FocusGained | Event::FocusLost => false,
            };
            let mut stdout = std::io::stdout();
            if let Some(on) = view.session_mut().take_mouse_mode() {
                let _ = stdout.write_all(if on { MOUSE_ON } else { MOUSE_OFF });
                let _ = stdout.flush();
            }
            if let Some(text) = view.session_mut().take_copy() {
                let _ = stdout.write_all(&osc52(&text));
                let _ = stdout.flush();
            }
            view.sync_shell();
            if let Some(log) = notes {
                for note in view.take_notes() {
                    log(&note);
                }
            }
            for body in view.session_mut().take_downloads() {
                let saved = save_download(&body);
                view.session_mut().saved(saved);
            }
            send(view, &link, &done_tx);
            super::session_loop::send_frames(view, subscription.as_deref());
            changed
        });
    let _ = out.write_all(MOUSE_OFF);
    let _ = out.write_all(b"\x1b[?2004l");
    let _ = out.flush();
    result
}

/// Revue's mouse event as the decoder's: a left, middle or right press, drag or release, or the wheel.
pub fn from_revue_mouse(mouse: &revue::event::MouseEvent) -> Option<Mouse> {
    use revue::event::{MouseButton, MouseEventKind};
    let button = |button: &MouseButton| match button {
        MouseButton::Left => 0,
        MouseButton::Middle => 1,
        MouseButton::Right => 2,
    };
    let (kind, pressed) = match &mouse.kind {
        MouseEventKind::Down(which) => (MouseKind::Press, button(which)),
        MouseEventKind::Drag(which) => (MouseKind::Drag, button(which)),
        MouseEventKind::Up(which) => (MouseKind::Release, button(which)),
        MouseEventKind::ScrollUp => (MouseKind::WheelUp, 0),
        MouseEventKind::ScrollDown => (MouseKind::WheelDown, 0),
        _ => return None,
    };
    Some(Mouse {
        kind,
        button: pressed,
        column: mouse.x,
        row: mouse.y,
        alt: mouse.alt,
        ctrl: mouse.ctrl,
        shift: mouse.shift,
    })
}

/// Where an export is saved: `XDG_DOWNLOAD_DIR`, else `~/Downloads`, else the current directory.
fn downloads_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_DOWNLOAD_DIR").filter(|dir| !dir.is_empty()) {
        return PathBuf::from(dir);
    }
    match std::env::var_os("HOME") {
        Some(home) => PathBuf::from(home).join("Downloads"),
        None => PathBuf::from("."),
    }
}

/// Save a file the server sent under its own name (made safe), not over one already there. In local mode the client
/// runs on the user's machine, so this is their downloads directory (section 1.6).
pub fn save_download(body: &RawBody) -> Result<String, String> {
    let dir = downloads_dir();
    std::fs::create_dir_all(&dir).map_err(|err| format!("{}: {err}", dir.display()))?;
    let name = download_name(&body.file_name, &body.content_type);
    let (stem, extension) = name
        .rsplit_once('.')
        .map_or((name.as_str(), ""), |(stem, ext)| (stem, ext));
    let mut path = dir.join(&name);
    let mut n = 1;
    while path.exists() {
        let next = if extension.is_empty() {
            format!("{stem}-{n}")
        } else {
            format!("{stem}-{n}.{extension}")
        };
        path = dir.join(next);
        n += 1;
    }
    std::fs::write(&path, &body.bytes).map_err(|err| format!("{}: {err}", path.display()))?;
    Ok(path.display().to_string())
}

/// The most characters of an export's extension taken from its `Content-Type`.
const MOST_EXTENSION_CHARS: usize = 10;

/// The name a download is saved under: the server's file name with every character but a letter, a digit, `.`, `-` and
/// `_` made `_`, or, with no name left, `export.` and the second part of the `Content-Type` when that is a few ASCII
/// letters and digits, else `export.bin`. So the name is one path segment on every system: a server cannot put a
/// separator in it, a `\` on Windows included (SEC-CLI-84).
fn download_name(file_name: &str, content_type: &str) -> String {
    let name: String = file_name
        .chars()
        .map(|ch| {
            if ch.is_alphanumeric() || matches!(ch, '.' | '-' | '_') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    if !name.trim_matches(['.', '_']).is_empty() {
        return name;
    }
    let extension = content_type
        .split(['/', ';'])
        .nth(1)
        .map(str::trim)
        .filter(|ext| {
            !ext.is_empty() && ext.len() <= MOST_EXTENSION_CHARS && ext.chars().all(|ch| ch.is_ascii_alphanumeric())
        })
        .unwrap_or("bin");
    format!("export.{extension}")
}

/// Start the session's queued requests on worker threads; `done` gets each answer. Both loops use it.
pub(super) fn send<L, F>(view: &mut AppView<Arc<L>>, link: &Arc<L>, done: &F)
where
    L: ScreenLink + 'static,
    F: Fn(u64, Reply) + Clone + Send + 'static,
{
    for request in view.session_mut().take_requests() {
        let link = Arc::clone(link);
        let done = done.clone();
        std::thread::spawn(move || {
            let reply = link.answer(&request);
            done(request.id, reply);
        });
    }
}

/// The screen at `path` drawn at `width` by `height`, as text: `moqui tui --snapshot`, and a check of a design without a
/// terminal.
pub fn snapshot<L: ScreenLink>(link: L, path: &str, width: u16, height: u16, theme: Theme) -> String {
    let mut view = AppView::with_session(Session::start(path), link);
    view.set_theme(theme);
    view.session_mut().resize(width, height);
    view.run_requests();
    view.screen_text(width, height)
}

/// A Revue key as the client's.
pub fn from_revue(event: &KeyEvent) -> Option<KeyPress> {
    let key = match event.key {
        RevueKey::Char(ch) => Key::Char(ch),
        RevueKey::Enter => Key::Enter,
        RevueKey::Escape => Key::Escape,
        RevueKey::Tab => Key::Tab,
        RevueKey::BackTab => Key::BackTab,
        RevueKey::Backspace => Key::Backspace,
        RevueKey::Delete => Key::Delete,
        RevueKey::Up => Key::Up,
        RevueKey::Down => Key::Down,
        RevueKey::Left => Key::Left,
        RevueKey::Right => Key::Right,
        RevueKey::Home => Key::Home,
        RevueKey::End => Key::End,
        RevueKey::PageUp => Key::PageUp,
        RevueKey::PageDown => Key::PageDown,
        RevueKey::F(n) => Key::F(n),
        RevueKey::Insert | RevueKey::Null | RevueKey::Unknown => return None,
    };
    Some(KeyPress {
        key,
        alt: event.alt,
        ctrl: event.ctrl,
        shift: event.shift,
    })
}

#[cfg(test)]
#[path = "run_tests.rs"]
mod tests;
