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

//! The echo of the terminal, off while a secret is typed (`moqui vault`, `moqui operator`): the terminal's settings on
//! Unix, the console's mode on Windows. A terminal that does not turn it off is refused, since what is typed would show
//! and stay in its scrollback. Input that is no terminal (a pipe, a file) has no echo.
//!
//! On Unix a signal that ends the process turns the echo on again first, as its shell may not: [`signals`] watches for
//! one from the first secret on.

use std::io::IsTerminal as _;

use moqui_lib::error::Error;

/// The echo off, until this is dropped.
#[derive(Debug)]
pub(crate) struct EchoOff(Held);

impl Drop for EchoOff {
    fn drop(&mut self) {
        self.0.restore();
        // the line end typed did not show either
        eprintln!();
    }
}

/// The settings of a terminal whose echo is off, put back when this is dropped.
#[derive(Debug)]
struct Held(std::sync::Arc<platform::Saved>);

/// What [`restore_held`] puts back.
static HELD: std::sync::Mutex<Vec<std::sync::Arc<platform::Saved>>> = std::sync::Mutex::new(Vec::new());

impl Held {
    fn new<T: platform::Handle>(input: &T) -> std::io::Result<Self> {
        #[cfg(unix)]
        signals::watch();
        // locked over the change, so a signal between the two waits for what it is to put back
        let mut held = moqui_lib::sync::lock(&HELD);
        let saved = std::sync::Arc::new(platform::off(input)?);
        held.push(std::sync::Arc::clone(&saved));
        Ok(Self(saved))
    }

    /// Once: a second call finds it put back.
    fn restore(&self) {
        let mut held = moqui_lib::sync::lock(&HELD);
        if let Some(at) = held.iter().position(|saved| std::sync::Arc::ptr_eq(saved, &self.0)) {
            held.remove(at);
            platform::restore(&self.0);
        }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        self.restore();
    }
}

/// Puts back the echo a secret being typed has off: before the process ends where no guard is dropped.
#[cfg(unix)]
pub(crate) fn restore_held() {
    for saved in moqui_lib::sync::lock(&HELD).drain(..) {
        platform::restore(&saved);
    }
}

/// Turns the echo of the standard input off; `None` when it is no terminal.
///
/// # Errors
///
/// When it is a terminal whose echo stays on.
pub(crate) fn echo_off() -> Result<Option<EchoOff>, Error> {
    let input = std::io::stdin();
    if !input.is_terminal() {
        return Ok(None);
    }
    off(&input).map(Some)
}

fn off<T: platform::Handle>(input: &T) -> Result<EchoOff, Error> {
    Held::new(input).map(EchoOff).map_err(|err| {
        Error::new(format!(
            "this terminal does not turn its echo off ({err}), so what you type would show: use another terminal, or \
             give the answers by a pipe"
        ))
    })
}

/// Waits `wait` with the echo of the standard input off, and drops what was typed meanwhile: a secret typed before it is
/// asked for would show, and answer the next question. A terminal that keeps its echo is waited at all the same.
pub(crate) fn wait_quietly(wait: std::time::Duration) {
    let input = std::io::stdin();
    if input.is_terminal() {
        wait_quietly_at(&input, wait);
    } else {
        std::thread::sleep(wait);
    }
}

fn wait_quietly_at<T: platform::Handle>(input: &T, wait: std::time::Duration) {
    let held = Held::new(input).ok();
    std::thread::sleep(wait);
    if held.is_some() {
        platform::discard_typed(input);
    }
}

/// The signals that end a process while it reads a secret (SIGINT, SIGTERM, SIGQUIT).
#[cfg(unix)]
pub(crate) mod signals {
    use std::sync::atomic::{AtomicBool, Ordering};

    /// Whether the process answers SIGINT and SIGTERM itself.
    static ANSWERED: AtomicBool = AtomicBool::new(false);

    /// The process has its own answer to SIGINT and SIGTERM (a server's shutdown): the watch puts the echo back and
    /// leaves the rest to it.
    pub(crate) fn answered() {
        ANSWERED.store(true, Ordering::SeqCst);
    }

    /// Watch from now on, once in a process: a signal puts the echo back and, unless [`answered`], ends the process with
    /// the status a shell gives it. The handlers are registered before this returns; where they cannot be, a signal ends
    /// the process as before, and its echo stays off.
    pub(super) fn watch() {
        static WATCHED: std::sync::Once = std::sync::Once::new();
        WATCHED.call_once(|| {
            if let Err(err) = start() {
                eprintln!("A signal now would leave the terminal's echo off ({err}): stty echo turns it on");
            }
        });
    }

    fn start() -> std::io::Result<()> {
        use tokio::signal::unix::{signal, SignalKind};
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
        let (told, ready) = std::sync::mpsc::sync_channel(1);
        // registered on the thread, as a handler with no thread behind it would swallow the signal
        std::thread::Builder::new()
            .name("moqui-echo-signals".to_string())
            .spawn(move || {
                runtime.block_on(async {
                    let streams = signal(SignalKind::interrupt()).and_then(|interrupt| {
                        Ok((interrupt, signal(SignalKind::terminate())?, signal(SignalKind::quit())?))
                    });
                    let (mut interrupt, mut terminate, mut quit) = match streams {
                        Ok(streams) => {
                            let _ = told.send(Ok(()));
                            streams
                        }
                        Err(err) => {
                            let _ = told.send(Err(err));
                            return;
                        }
                    };
                    loop {
                        let (status, theirs) = tokio::select! {
                            _ = interrupt.recv() => (130, true),
                            _ = terminate.recv() => (143, true),
                            _ = quit.recv() => (131, false),
                        };
                        super::restore_held();
                        if !(theirs && ANSWERED.load(Ordering::SeqCst)) {
                            std::process::exit(status);
                        }
                    }
                });
            })?;
        ready.recv().unwrap_or(Ok(()))
    }
}

#[cfg(unix)]
mod platform {
    use std::os::fd::{AsFd, OwnedFd};

    use rustix::termios::{tcgetattr, tcsetattr, LocalModes, OptionalActions, Termios};

    pub(super) use std::os::fd::AsFd as Handle;

    #[derive(Debug)]
    pub(super) struct Saved(OwnedFd, Termios);

    pub(super) fn off<T: Handle>(input: &T) -> std::io::Result<Saved> {
        let input = input.as_fd().try_clone_to_owned()?;
        let saved = tcgetattr(&input)?;
        let mut quiet = saved.clone();
        quiet.local_modes.remove(LocalModes::ECHO);
        tcsetattr(&input, OptionalActions::Now, &quiet)?;
        // it succeeds when any one of the settings was taken
        if tcgetattr(&input)?.local_modes.contains(LocalModes::ECHO) {
            return Err(std::io::Error::other("the echo is still on"));
        }
        Ok(Saved(input, saved))
    }

    pub(super) fn restore(saved: &Saved) {
        if let Err(err) = tcsetattr(saved.0.as_fd(), OptionalActions::Now, &saved.1) {
            eprintln!("The terminal's echo is still off ({err}): stty echo turns it on");
        }
    }

    pub(super) fn discard_typed<T: Handle>(input: &T) {
        let _ = rustix::termios::tcflush(input.as_fd(), rustix::termios::QueueSelector::IFlush);
    }
}

#[cfg(windows)]
mod platform {
    use std::os::windows::io::{AsRawHandle, OwnedHandle};

    use windows_sys::Win32::System::Console::{GetConsoleMode, SetConsoleMode, ENABLE_ECHO_INPUT};

    pub(super) use std::os::windows::io::AsHandle as Handle;

    #[derive(Debug)]
    pub(super) struct Saved(OwnedHandle, u32);

    fn set(input: &OwnedHandle, mode: u32) -> std::io::Result<()> {
        // SAFETY: the handle is open while `input` is borrowed, and the call takes no pointer.
        if unsafe { SetConsoleMode(input.as_raw_handle(), mode) } == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }

    pub(super) fn off<T: Handle>(input: &T) -> std::io::Result<Saved> {
        let input = input.as_handle().try_clone_to_owned()?;
        let mut mode = 0u32;
        // SAFETY: the handle is open while `input` lives, and `mode` is a valid u32 to write.
        if unsafe { GetConsoleMode(input.as_raw_handle(), &mut mode) } == 0 {
            return Err(std::io::Error::last_os_error());
        }
        set(&input, mode & !ENABLE_ECHO_INPUT)?;
        Ok(Saved(input, mode))
    }

    pub(super) fn restore(saved: &Saved) {
        if let Err(err) = set(&saved.0, saved.1) {
            eprintln!("The terminal's echo is still off ({err}): open a new one");
        }
    }

    /// Left as it is: what was typed in the wait answers the next question here.
    pub(super) fn discard_typed<T: Handle>(_input: &T) {}
}

#[cfg(all(test, unix))]
#[path = "echo_tests.rs"]
mod tests;
