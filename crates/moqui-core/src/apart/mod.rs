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

//! A file that someone else wrote is read in a process of its own (ASVS 15.2.5): the parsers of Office files, zips, mail
//! and SQLite files ([`crate::document`]), of workbooks (`service::spreadsheet`), of pictures (`service::images`), of what a
//! photo (`service::photo`) and a sound file (`service::sound`) say of themselves and of the members of an e-book (`service::book`) are what a stranger's bytes reach first. Each file goes to another run of this executable (`moqui parse`, [`serve`]),
//! which gives what is in it and ends, so a file that crashes its parser, or that takes all the time or memory it can,
//! costs its own reading only, and nothing of the server or of another person's file is in the process with it.
//!
//! - **What it is given**: the server's `PATH`, home and language and nothing else of its environment; one request on its
//!   input, the work's name and arguments and the file. No conf, no database, no session.
//! - **What holds it**: its time and memory (`moqui_helper::process::apart`); on Linux also Landlock, by which it reads the
//!   system's time zones and little else and writes only a directory it was given, and seccomp, by which it makes no socket
//!   (`moqui_helper::confine`). On other systems it is a process of its own with limits, as its user.
//! - **What stays in the server**: a PDF, which Chromium reads in its own sandbox; plain text; a calendar or contact
//!   file; and the header of a picture, for its size and for where its metadata is.
//! - **Where there is none**: with `resource-facade/parsers@apart` off, and in a program that does not answer
//!   [`MODE`] (a mobile app, which may start no process), the same code reads the file in the server's process
//!   ([`on`]). Where a process should be and does not start, the file is not read.

use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use moqui_helper::confine;
use moqui_helper::process::apart::{answer_output, hold_to, this_program, Bounds, Frames, Over, Run};
use moqui_helper::process::Spawn;
use moqui_lib::error::Error as LibError;
use moqui_lib::sync::lock;
use serde_json::{json, Value as Json};

pub mod values;

/// The first argument that has the executable read one file and end.
pub const MODE: &str = "parse";
/// Whether files are read apart; on unless it says `false`.
const SETTING: &str = "resource-facade/parsers@apart";
/// The memory one file may take: a picture of the most pixels a server reads takes some 800 MB as it is decoded.
const MEMORY: u64 = 1536 * 1024 * 1024;
/// The longest answer: the largest picture, at its 8 bytes a pixel.
const MAX_ANSWER: u64 = 1024 * 1024 * 1024;

/// Whether this executable answers [`MODE`].
static OFFERED: AtomicBool = AtomicBool::new(false);

/// A kind of reading: its arguments and the file, and where its answer goes ([`answer`], [`refuse`]).
pub type Work = fn(&Json, &[u8], &mut Frames<'_>) -> io::Result<()>;

/// The kinds that other crates bring ([`register`]).
static BROUGHT: Mutex<Vec<(&str, Work)>> = Mutex::new(Vec::new());

/// The executable this process runs answers [`MODE`]: its `main` hands such a run to [`serve`].
pub fn offer() {
    OFFERED.store(true, Ordering::Relaxed);
}

/// Have [`serve`] do `work` for a request of `name`: for a parser that a crate over this one has.
pub fn register(name: &'static str, work: Work) {
    let mut brought = lock(&BROUGHT);
    if !brought.iter().any(|(known, _)| *known == name) {
        brought.push((name, work));
    }
}

fn work_of(name: &str) -> Option<Work> {
    match name {
        crate::document::APART => Some(crate::document::work_apart),
        crate::document::CONVERT_APART => Some(crate::document::convert_apart),
        crate::service::APART_PHOTO => Some(crate::service::photo_apart),
        crate::service::APART_SOUND => Some(crate::service::sound_apart),
        crate::service::APART_BOOK => Some(crate::service::book_apart),
        #[cfg(feature = "image")]
        crate::service::APART_PICTURE => Some(crate::service::picture_apart),
        #[cfg(feature = "image")]
        crate::service::APART_PICTURE_SIZES => Some(crate::service::picture_sizes_apart),
        #[cfg(feature = "image")]
        crate::script::host::APART_STICKER => Some(crate::script::host::sticker_apart),
        #[cfg(feature = "xlsx")]
        crate::service::spreadsheet::APART => Some(crate::service::spreadsheet::work_apart),
        _ => lock(&BROUGHT)
            .iter()
            .find_map(|(known, work)| (*known == name).then_some(*work)),
    }
}

/// Whether a file is read apart here.
#[must_use]
pub fn on() -> bool {
    #[cfg(test)]
    if tests::spawn().is_some() {
        return true;
    }
    if crate::context::conf_env::setting(SETTING).eq_ignore_ascii_case("false") {
        return false;
    }
    let offered = OFFERED.load(Ordering::Relaxed);
    if !offered {
        static TOLD: AtomicBool = AtomicBool::new(false);
        if !TOLD.swap(true, Ordering::Relaxed) {
            tracing::info!("Files from outside are read within this process: it has no {MODE} process to start");
        }
    }
    offered
}

/// Why a file was not read apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failed {
    /// No process could be started.
    NotStarted,
    /// The process gave no answer.
    Over(Over),
    /// It answered what its parser does not answer.
    Garbled,
}

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Failed::NotStarted => "The server could not start the process that reads the file",
            Failed::Over(Over::Stopped) => "The reading of the file was stopped",
            Failed::Over(Over::TooMuch) => "The file takes too much time or memory to read",
            Failed::Over(Over::Ended) | Failed::Garbled => "The file could not be read: its reader failed on it",
        })
    }
}

impl From<Failed> for LibError {
    fn from(failed: Failed) -> Self {
        LibError::new(failed.to_string())
    }
}

/// A reading that a process is at.
pub struct Reading {
    run: Run,
    work: &'static str,
}

/// Give `file` to a process of its own, which does `work` ([`work_of`]) with `args` within `time`, and writes only within
/// `dir`.
///
/// # Errors
///
/// No process could be started.
pub fn read(
    work: &'static str,
    args: &Json,
    file: &[u8],
    time: Duration,
    dir: Option<PathBuf>,
) -> Result<Reading, Failed> {
    #[cfg(test)]
    if let Some(spawn) = tests::spawn() {
        return read_with(&*spawn, work, args, file, time, dir);
    }
    let mut program = this_program().map_err(|err| {
        tracing::error!("A file is not read: this program's path is not known: {err}");
        Failed::NotStarted
    })?;
    // the server's own zone, where the system has no name for it
    if let Some(zone) = std::env::var_os("TZ") {
        program.env.push(("TZ".to_string(), zone.into()));
    }
    read_with(&program, work, args, file, time, dir)
}

fn read_with(
    spawn: &dyn Spawn,
    work: &'static str,
    args: &Json,
    file: &[u8],
    time: Duration,
    dir: Option<PathBuf>,
) -> Result<Reading, Failed> {
    let bounds = Bounds { time, memory: MEMORY };
    let head = json!({
        "work": work,
        "args": args,
        "seconds": time.as_secs().max(1),
        "memory": MEMORY,
        "dir": dir.map(|dir| dir.to_string_lossy().into_owned()),
        "zone": crate::l10n::time_zone().iana_name(),
    })
    .to_string();
    let file = file.to_vec();
    let request = move |out: &mut dyn Write| {
        out.write_all(&(head.len() as u64).to_le_bytes())?;
        out.write_all(head.as_bytes())?;
        out.write_all(&file)?;
        out.flush()
    };
    let run = Run::start(spawn, &[MODE.to_string()], bounds, MAX_ANSWER, request, move |text| {
        told(work, text);
    })
    .map_err(|err| {
        tracing::error!("A file is not read: {} did not start: {err}", spawn.program());
        Failed::NotStarted
    })?;
    Ok(Reading { run, work })
}

/// What a process wrote on its standard error: that a limit is not there is said once.
fn told(work: &str, text: &str) {
    static SAID: Mutex<Vec<String>> = Mutex::new(Vec::new());
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        if line.starts_with(NOT_HELD) {
            let mut said = lock(&SAID);
            if said.iter().any(|known| known == line) {
                continue;
            }
            said.push(line.to_string());
        }
        tracing::warn!(work, "{line}");
    }
}

const NOT_HELD: &str = "not confined: ";

impl Reading {
    /// What the parser found: the answer's head, or its refusal of the file.
    ///
    /// # Errors
    ///
    /// The refusal, as the parser words it, or why there is no answer.
    pub fn answer(&mut self) -> Result<Json, LibError> {
        match self.answer_while(&|| false)? {
            Ok(answer) => Ok(answer),
            Err(refused) => Err(LibError::new(refused)),
        }
    }

    /// [`Reading::answer`], waited for until `stopped` says to stop; a refusal is its own.
    ///
    /// # Errors
    ///
    /// Why there is no answer.
    pub fn answer_while(&mut self, stopped: &dyn Fn() -> bool) -> Result<Result<Json, String>, Failed> {
        let head = self.frame(stopped)?;
        let mut head: Json = serde_json::from_slice(&head).map_err(|_| Failed::Garbled)?;
        match head["refused"].take() {
            Json::String(refused) => Ok(Err(refused)),
            _ => Ok(Ok(head["answer"].take())),
        }
    }

    /// The next bytes of the answer.
    ///
    /// # Errors
    ///
    /// Why there are none.
    pub fn bytes(&mut self) -> Result<Vec<u8>, Failed> {
        self.frame(&|| false)
    }

    fn frame(&mut self, stopped: &dyn Fn() -> bool) -> Result<Vec<u8>, Failed> {
        self.run.next(stopped).map_err(|over| {
            if over != Over::Stopped {
                tracing::warn!(
                    work = self.work,
                    ?over,
                    "A file was not read: its process gave no answer"
                );
            }
            Failed::Over(over)
        })
    }
}

/// Write the head of an answer; the bytes it speaks of follow, each a frame.
///
/// # Errors
///
/// The server is gone.
pub fn answer(out: &mut Frames<'_>, answer: &Json) -> io::Result<()> {
    out.send(json!({ "answer": answer }).to_string().as_bytes())
}

/// Write the parser's refusal of the file.
///
/// # Errors
///
/// The server is gone.
pub fn refuse(out: &mut Frames<'_>, why: &str) -> io::Result<()> {
    out.send(json!({ "refused": why }).to_string().as_bytes())
}

/// The run of the executable as [`MODE`]: read the file of the standard input, and answer on the standard output. The
/// exit status.
#[must_use]
pub fn serve() -> i32 {
    // what reads apart reads here: this process starts none
    OFFERED.store(false, Ordering::Relaxed);
    let answered = answer_output().and_then(|mut output| answer_one(&mut io::stdin().lock(), &mut output, true));
    match answered {
        Ok(()) => 0,
        Err(err) => {
            eprintln!("{MODE}: {err}");
            1
        }
    }
}

/// Answer the request of `input`; with `held`, this process holds itself first, before it reads any of the file.
fn answer_one(input: &mut dyn Read, output: &mut dyn Write, held: bool) -> io::Result<()> {
    let bad = |what: &str| io::Error::new(io::ErrorKind::InvalidData, what.to_string());
    let mut length = [0; 8];
    input.read_exact(&mut length)?;
    let mut head = Vec::new();
    (&mut *input).take(u64::from_le_bytes(length)).read_to_end(&mut head)?;
    let head: Json = serde_json::from_slice(&head).map_err(|err| bad(&err.to_string()))?;
    if held {
        hold_to(Bounds {
            time: Duration::from_secs(head["seconds"].as_u64().unwrap_or(1)),
            memory: head["memory"].as_u64().unwrap_or(MEMORY),
        });
        hold_apart(head["dir"].as_str().map(PathBuf::from));
    }
    let work = head["work"]
        .as_str()
        .and_then(work_of)
        .ok_or_else(|| bad("the work is not known"))?;
    let mut file = Vec::new();
    input.read_to_end(&mut file)?;
    let mut frames = Frames(output);
    crate::l10n::with_time_zone(head["zone"].as_str().unwrap_or_default(), || {
        work(&head["args"], &file, &mut frames)
    })
}

/// The system's files a parser may read: the time zones, and what the allocator and the threads ask of the machine.
const SYSTEM: [&str; 7] = [
    "/usr/share/zoneinfo",
    "/etc/localtime",
    "/proc/self",
    "/proc/cpuinfo",
    "/proc/meminfo",
    "/sys/devices/system/cpu",
    "/sys/fs/cgroup",
];

/// Hold this process to those files and to `dir`, with no socket and closed to the user's other processes.
fn hold_apart(dir: Option<PathBuf>) {
    let paths = |list: &[&str]| confine::existing(list.iter().map(PathBuf::from).collect());
    let reach = confine::Reach {
        data: Vec::new(),
        system: paths(&SYSTEM),
        write: confine::existing(dir.into_iter().collect()),
        devices: paths(confine::PLAIN_DEVICES),
    };
    let not_held = |what: &str| {
        // another system has neither, which is documented, not a fault to log
        if cfg!(target_os = "linux") {
            eprintln!("{NOT_HELD}{what}");
        }
    };
    if let Err(err) = confine::no_core_dumps() {
        not_held(&err);
    }
    match confine::confine(&reach) {
        Ok((true, _)) => {}
        Ok((false, how)) => not_held(&format!("Landlock is {how}")),
        Err(err) => not_held(&format!("Landlock: {err}")),
    }
    if let Err(err) = confine::no_new_sockets() {
        not_held(&format!("seccomp: {err}"));
    }
}

#[cfg(test)]
pub(crate) mod tests;
