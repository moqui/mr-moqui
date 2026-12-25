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

use std::io::IsTerminal as _;

use moqui_lib::error::Error;

/// The echo off, until this is dropped.
#[derive(Debug)]
pub(crate) struct EchoOff {
    saved: platform::Saved,
}

impl Drop for EchoOff {
    fn drop(&mut self) {
        platform::restore(&self.saved);
        // the line end typed did not show either
        eprintln!();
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
    platform::off(input).map(|saved| EchoOff { saved }).map_err(|err| {
        Error::new(format!(
            "this terminal does not turn its echo off ({err}), so what you type would show: use another terminal, or \
             give the answers by a pipe"
        ))
    })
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
}

#[cfg(windows)]
mod platform {
    use std::os::windows::io::{AsHandle, AsRawHandle, OwnedHandle};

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
}

#[cfg(all(test, unix))]
#[path = "echo_tests.rs"]
mod tests;
