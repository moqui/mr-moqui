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

//! One request answered by a process of its own, which then ends ([`Run`]): for work on what a stranger wrote, whose
//! faults, time and memory are to be nobody else's. The process is another run of the server's executable
//! ([`this_program`]) in a mode its `main` knows.
//!
//! - The request is what the caller writes ([`Run::start`]), to the end of the process's input. The answer is frames
//!   ([`Frames`]): the length of each, eight bytes little endian, then its bytes. They are read one ahead of the
//!   caller, so a long answer is never whole in the server.
//! - The process holds itself ([`hold_to`]) to the time it computes and on Linux to its memory, so it ends also when the
//!   server did; the server ends it past the time it waited, or the memory it sees it take ([`Bounds`]).
//! - A run that is dropped is killed: one that answered has ended or is about to, and one that did not is not waited for.

use std::fs::File;
use std::io::{self, Read, Write};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::{CommandSpawn, HelperChild, HelperProcess, Spawn};

/// What the process may take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounds {
    /// How long the server waits for it in all, and how long it may compute.
    pub time: Duration,
    /// Its memory, in bytes.
    pub memory: u64,
}

/// How often a process at work is looked at.
const LOOK: Duration = Duration::from_millis(10);
/// The most of its standard error that is kept.
const MAX_LOG: u64 = 4_096;

/// Why there is no answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Over {
    /// The caller stopped waiting.
    Stopped,
    /// It took more time or memory than its [`Bounds`].
    TooMuch,
    /// It ended without the whole answer: a crash, or its own limits.
    Ended,
}

/// The executable this process runs, to start again: on Linux by the kernel's link to it, which holds also after an
/// upgrade put another file in its place.
///
/// # Errors
///
/// The system does not say which it is.
pub fn this_program() -> io::Result<CommandSpawn> {
    let program = if cfg!(target_os = "linux") {
        "/proc/self/exe".to_string()
    } else {
        std::env::current_exe()?.to_string_lossy().into_owned()
    };
    Ok(CommandSpawn {
        program,
        env: Vec::new(),
    })
}

/// The answer as its process writes it.
pub struct Frames<'a>(pub &'a mut dyn Write);

impl Frames<'_> {
    /// Write the next frame.
    ///
    /// # Errors
    ///
    /// The other side is gone.
    pub fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.0.write_all(&(bytes.len() as u64).to_le_bytes())?;
        self.0.write_all(bytes)?;
        self.0.flush()
    }
}

/// The standard output for the answer alone: what else this process prints there from now on, as a library that tells of a
/// file's odd cell with `println!`, goes nowhere, where it would be read as a part of the answer.
///
/// # Errors
///
/// The system gives no second handle to it, or has no null device.
pub fn answer_output() -> io::Result<File> {
    #[cfg(unix)]
    {
        use std::os::fd::AsFd;
        let answer = File::from(io::stdout().as_fd().try_clone_to_owned()?);
        rustix::stdio::dup2_stdout(File::options().write(true).open("/dev/null")?)?;
        Ok(answer)
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::{AsHandle, IntoRawHandle};
        use windows_sys::Win32::System::Console::{SetStdHandle, STD_OUTPUT_HANDLE};
        let answer = File::from(io::stdout().as_handle().try_clone_to_owned()?);
        let null = File::options().write(true).open("NUL")?.into_raw_handle();
        // SAFETY: the handle is open and is never closed: the process has it as its standard output until it ends.
        if unsafe { SetStdHandle(STD_OUTPUT_HANDLE, null.cast()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(answer)
    }
}

/// The next frame of `input`, none at its end; `left` is what the answer may still hold.
fn frame(input: &mut dyn Read, left: &mut u64) -> io::Result<Option<Vec<u8>>> {
    let bad = |what: &str| io::Error::new(io::ErrorKind::InvalidData, what.to_string());
    let mut length = [0; 8];
    if input.read(&mut length[..1])? == 0 {
        return Ok(None);
    }
    input.read_exact(&mut length[1..])?;
    let length = u64::from_le_bytes(length);
    *left = left
        .checked_sub(length)
        .ok_or_else(|| bad("the answer is longer than it may be"))?;
    let mut bytes = Vec::new();
    input.take(length).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != length {
        return Err(bad("the answer was cut short"));
    }
    Ok(Some(bytes))
}

/// A process at work on one request.
pub struct Run {
    child: Box<dyn HelperChild>,
    frames: mpsc::Receiver<io::Result<Option<Vec<u8>>>>,
    memory: Memory,
    bounds: Bounds,
    waited: Duration,
}

impl Run {
    /// Start a process with `args` and give it what `request` writes. Its answer may be `most` bytes long in all; what it
    /// writes on its standard error goes to `log` when it ends.
    ///
    /// # Errors
    ///
    /// The process could not be started.
    pub fn start(
        spawn: &dyn Spawn,
        args: &[String],
        bounds: Bounds,
        most: u64,
        request: impl FnOnce(&mut dyn Write) -> io::Result<()> + Send + 'static,
        log: impl FnOnce(&str) + Send + 'static,
    ) -> io::Result<Self> {
        let HelperProcess {
            mut stdin,
            mut stdout,
            stderr,
            child,
        } = spawn.spawn(args)?;
        // each pipe has a thread of its own, so neither side waits on the other; they end as the process does
        std::thread::spawn(move || {
            let _ = request(&mut *stdin);
        });
        let (read, frames) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let mut left = most;
            loop {
                let next = frame(&mut *stdout, &mut left);
                let last = !matches!(next, Ok(Some(_)));
                if read.send(next).is_err() || last {
                    return;
                }
            }
        });
        if let Some(mut stderr) = stderr {
            std::thread::spawn(move || {
                let mut text = Vec::new();
                let _ = (&mut stderr).take(MAX_LOG).read_to_end(&mut text);
                // the rest is read and left out, so a full pipe never holds it
                let _ = io::copy(&mut stderr, &mut io::sink());
                let text = String::from_utf8_lossy(&text);
                if !text.trim().is_empty() {
                    log(text.trim());
                }
            });
        }
        Ok(Self {
            memory: Memory::of(child.id()),
            child,
            frames,
            bounds,
            waited: Duration::ZERO,
        })
    }

    /// The next frame of the answer, waited for as long as `stopped` answers false.
    ///
    /// # Errors
    ///
    /// Why there is none ([`Over`]).
    pub fn next(&mut self, stopped: &dyn Fn() -> bool) -> Result<Vec<u8>, Over> {
        let began = Instant::now();
        let got = loop {
            match self.frames.recv_timeout(LOOK) {
                Ok(Ok(Some(bytes))) => break Ok(bytes),
                Ok(_) | Err(mpsc::RecvTimeoutError::Disconnected) => break Err(Over::Ended),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            if stopped() {
                break Err(Over::Stopped);
            }
            // only the time it is waited for counts: a caller may take long over each frame
            if self.waited.saturating_add(began.elapsed()) > self.bounds.time
                || self.memory.bytes().is_some_and(|bytes| bytes > self.bounds.memory)
            {
                break Err(Over::TooMuch);
            }
        };
        self.waited = self.waited.saturating_add(began.elapsed());
        if got.is_err() {
            self.child.kill();
        }
        got
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        self.child.kill();
    }
}

/// Hold this process to `bounds`: the time it computes, and on Linux its memory, as address space past what it has, where
/// an allocation past it fails and ends it. It leaves no core dump. What could not be set is written to standard error.
pub fn hold_to(bounds: Bounds) {
    #[cfg(unix)]
    {
        use rustix::process::{setrlimit, Resource, Rlimit};
        let hold = |resource, most: u64| {
            let limit = Rlimit {
                current: Some(most),
                maximum: Some(most),
            };
            if let Err(err) = setrlimit(resource, limit) {
                eprintln!("a limit was not set: {err}");
            }
        };
        hold(Resource::Cpu, bounds.time.as_secs().max(1));
        hold(Resource::Core, 0);
        #[cfg(target_os = "linux")]
        {
            hold(Resource::As, address_space().saturating_add(bounds.memory));
            // when memory is short the kernel ends this before the server that asked
            if let Err(err) = std::fs::write("/proc/self/oom_score_adj", "1000") {
                eprintln!("the kernel was not told to end this first: {err}");
            }
        }
    }
    #[cfg(not(unix))]
    let _ = bounds;
}

/// The address space this process has, in bytes.
#[cfg(target_os = "linux")]
fn address_space() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let kilobytes = status.lines().find_map(|line| {
        line.strip_prefix("VmSize:")?
            .split_whitespace()
            .next()?
            .parse::<u64>()
            .ok()
    });
    kilobytes.unwrap_or(0).saturating_mul(1024)
}

/// The resident memory of a process.
struct Memory {
    pid: Option<sysinfo::Pid>,
    /// None when the system's process table cannot be read, which is logged.
    system: Option<sysinfo::System>,
}

impl Memory {
    fn of(pid: Option<u32>) -> Self {
        Self {
            pid: pid.map(sysinfo::Pid::from_u32),
            system: sysinfo::System::new()
                .map_err(|err| tracing::error!("the memory of a file reader's process cannot be read: {err}"))
                .ok(),
        }
    }

    fn bytes(&mut self) -> Option<u64> {
        let pid = self.pid?;
        let system = self.system.as_mut()?;
        system.refresh_processes_specifics(
            sysinfo::ProcessesToUpdate::Some(&[pid]),
            true,
            sysinfo::ProcessRefreshKind::nothing().with_memory(),
        );
        system.process(pid).map(sysinfo::Process::memory)
    }
}

#[cfg(test)]
#[path = "apart_tests.rs"]
mod tests;
