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

//! An agent's edit tried in a process of its own ([`run`]): the workbook and the edit go to another run of this
//! executable (`moqui calc-try`, [`serve`]), which answers what the edit comes to ([`Request::answer`]) and ends. Its
//! formulas are anything that a text told the agent to write, and those of a spreadsheet can take all the time or the
//! memory of a machine. The process does all that the server does with an edit: it opens the workbook, edits and
//! calculates it, and makes the form a save stores. One that takes too much is killed ([`Bounds`]), and nothing of it was
//! in the server. Only an edit that came through is made on the workbook that people have open.
//!
//! The process is given the server's `PATH`, home and language and nothing else of its environment, reads its input and
//! writes its output, and takes no conf. It holds itself to the time, so it ends also when the server did, and on Linux to
//! the memory, where the kernel ends it before any other when memory is short; everywhere the server watches what it
//! takes. A program that hosts a server and does not answer `calc-try` (a mobile app) has none to start: an edit is
//! refused there.

use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use moqui_core::context::Error;
use moqui_helper::process::{CommandSpawn, HelperProcess, Spawn};
use serde_json::{json, Value as Json};

use crate::log::LogRow;
use crate::room::{Copied, Room};

/// The first argument that has the executable answer one request and end.
pub const MODE: &str = "calc-try";

/// What the process may take.
#[derive(Clone, Copy, Debug)]
pub struct Bounds {
    /// From its start to its answer.
    pub time: Duration,
    /// Its memory, in bytes.
    pub memory: u64,
}

impl Default for Bounds {
    fn default() -> Self {
        Self {
            time: Duration::from_secs(6),
            memory: 1024 * 1024 * 1024,
        }
    }
}

/// How often a process at work is looked at.
const LOOK: Duration = Duration::from_millis(10);
/// The most processes at once, and how long another edit waits for one of them to end.
const AT_ONCE: usize = 3;
const WAIT: Duration = Duration::from_secs(20);
/// The largest answer read.
const MAX_ANSWER: u64 = 64 * 1024 * 1024;

/// Why an edit is not made that took too much.
pub const TOO_MUCH: &str = "With this the sheet takes too long, or too much memory, to calculate: use fewer formulas, and ranges no larger than the data";
const NONE_HERE: &str = "This server cannot calculate an edit apart from itself, so Assist does not edit sheets here";

/// Whether this executable answers [`MODE`].
static OFFERED: AtomicBool = AtomicBool::new(false);

/// The executable this process runs answers [`MODE`]: its `main` hands such a run to [`serve`].
pub fn offer() {
    OFFERED.store(true, Ordering::Relaxed);
}

/// An edit to try: the workbook, the edit and what is to be told of it.
pub struct Request {
    pub copied: Copied,
    pub editor: String,
    pub ops: Vec<Json>,
    /// The rows of the log after the edit the agent read the sheet at ([`Room::check_unchanged`]).
    pub since: Vec<LogRow>,
    /// The ranges answered as they are after the edit, and before it.
    pub ranges: Vec<String>,
}

impl Request {
    /// What the edit comes to: its ops with their places (`ops`), the cells it makes an error (`broken`), the cells of
    /// the ranges (`ranges`, `rangesBefore`) and the `charts`.
    ///
    /// # Errors
    ///
    /// The refusal of the edit.
    pub fn answer(self) -> Result<Json, Error> {
        let mut copy = Room::of_copy(self.copied)?;
        let before: Vec<Json> = self
            .ranges
            .iter()
            .map(|range| {
                copy.ranges(std::slice::from_ref(range))
                    .map_or(Json::Null, |mut read| read[0].take())
            })
            .collect();
        let tried = copy.try_edit(&self.editor, &self.ops)?;
        copy.check_unchanged(&self.since, &tried.ops)?;
        // a save makes this of the workbook under the lock of its people: an edit it could not be made of is refused
        crate::service::overlay_of(&copy)?;
        let ranges = copy.ranges(&self.ranges)?;
        Ok(
            json!({"ops": tried.ops, "broken": tried.broken, "ranges": ranges, "rangesBefore": before,
            "charts": copy.charts()}),
        )
    }

    /// The length of the head, the head, then the workbook to the end of the input.
    fn write(&self, out: &mut dyn Write) -> io::Result<()> {
        let since: Vec<Json> = self
            .since
            .iter()
            .map(|row| json!({"seq": row.seq, "userId": row.user_id, "kind": row.kind, "ops": row.ops}))
            .collect();
        let head = json!({"copied": self.copied.head, "editor": self.editor, "ops": self.ops, "since": since,
            "ranges": self.ranges})
        .to_string();
        out.write_all(&(head.len() as u64).to_le_bytes())?;
        out.write_all(head.as_bytes())?;
        out.write_all(&self.copied.workbook)?;
        out.flush()
    }

    fn read(input: &mut dyn Read) -> io::Result<Self> {
        let bad = |what: &str| io::Error::new(io::ErrorKind::InvalidData, what.to_string());
        let mut length = [0; 8];
        input.read_exact(&mut length)?;
        let mut head = Vec::new();
        input.take(u64::from_le_bytes(length)).read_to_end(&mut head)?;
        let mut head: Json = serde_json::from_slice(&head).map_err(|err| bad(&err.to_string()))?;
        let mut workbook = Vec::new();
        input.read_to_end(&mut workbook)?;
        let list = |value: &mut Json| match value.take() {
            Json::Array(list) => list,
            _ => Vec::new(),
        };
        let since = list(&mut head["since"])
            .into_iter()
            .map(|mut row| LogRow {
                seq: row["seq"].as_i64().unwrap_or(0),
                user_id: row["userId"].as_str().unwrap_or_default().to_string(),
                kind: row["kind"].as_str().unwrap_or_default().to_string(),
                ops: list(&mut row["ops"]),
                target: None,
                undone: None,
            })
            .collect();
        Ok(Self {
            editor: head["editor"].as_str().unwrap_or_default().to_string(),
            ops: list(&mut head["ops"]),
            since,
            ranges: list(&mut head["ranges"])
                .iter()
                .filter_map(|range| range.as_str().map(str::to_string))
                .collect(),
            copied: Copied {
                head: head["copied"].take(),
                workbook,
            },
        })
    }
}

/// The run of the executable as [`MODE`]: answer the request of the standard input on the standard output. The exit
/// status.
#[must_use]
pub fn serve() -> i32 {
    hold_to(Bounds::default());
    match answer_one(&mut io::stdin().lock(), &mut io::stdout().lock()) {
        Ok(()) => 0,
        Err(err) => {
            eprintln!("{MODE}: {err}");
            1
        }
    }
}

fn answer_one(input: &mut dyn Read, output: &mut dyn Write) -> io::Result<()> {
    let answer = match Request::read(input)?.answer() {
        Ok(answer) => json!({"answer": answer}),
        Err(refused) => json!({"refused": refused.message()}),
    };
    output.write_all(answer.to_string().as_bytes())?;
    output.flush()
}

/// Hold this process to `bounds`: the time it computes, and on Linux its memory, as address space past what it has, where
/// an allocation past it fails and ends it. It leaves no core dump.
fn hold_to(bounds: Bounds) {
    #[cfg(unix)]
    {
        use rustix::process::{setrlimit, Resource, Rlimit};
        let hold = |resource, most: u64| {
            let limit = Rlimit {
                current: Some(most),
                maximum: Some(most),
            };
            if let Err(err) = setrlimit(resource, limit) {
                eprintln!("{MODE}: a limit was not set: {err}");
            }
        };
        hold(Resource::Cpu, bounds.time.as_secs().max(1));
        hold(Resource::Core, 0);
        #[cfg(target_os = "linux")]
        {
            hold(Resource::As, address_space().saturating_add(bounds.memory));
            // when memory is short the kernel ends this before the server that asked
            if let Err(err) = std::fs::write("/proc/self/oom_score_adj", "1000") {
                eprintln!("{MODE}: the kernel was not told to end this first: {err}");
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

/// The processes at work, held to [`AT_ONCE`].
static AT_WORK: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

struct Place;

impl Place {
    fn take() -> Option<Self> {
        let (count, freed) = &AT_WORK;
        let count = count.lock().unwrap_or_else(PoisonError::into_inner);
        let (mut count, _) = freed
            .wait_timeout_while(count, WAIT, |count| *count >= AT_ONCE)
            .unwrap_or_else(PoisonError::into_inner);
        (*count < AT_ONCE).then(|| {
            *count += 1;
            Self
        })
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        *AT_WORK.0.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
        AT_WORK.1.notify_one();
    }
}

/// Try the edit of `request` in a process of its own: its answer ([`Request::answer`]).
///
/// # Errors
///
/// The refusal of the edit; that it takes too much ([`TOO_MUCH`]); and that no process can be started here.
pub fn run(request: Request) -> Result<Json, Error> {
    if !OFFERED.load(Ordering::Relaxed) {
        return Err(Error::new(NONE_HERE));
    }
    let program = std::env::current_exe().map_err(|err| {
        tracing::error!("A CalcGrid edit is not tried: this program's path is not known: {err}");
        Error::new(NONE_HERE)
    })?;
    let spawn = CommandSpawn {
        program: program.to_string_lossy().into_owned(),
        env: Vec::new(),
    };
    run_with(&spawn, Bounds::default(), request)
}

fn run_with(spawn: &dyn Spawn, bounds: Bounds, request: Request) -> Result<Json, Error> {
    let Some(_place) = Place::take() else {
        return Err(Error::new("The server is busy with other edits: try again in a moment"));
    };
    let HelperProcess {
        mut stdin,
        stdout,
        stderr,
        mut child,
    } = spawn.spawn(&[MODE.to_string()]).map_err(|err| {
        tracing::error!("A CalcGrid edit is not tried: {} did not start: {err}", spawn.program());
        Error::new(NONE_HERE)
    })?;
    let started = Instant::now();
    // each pipe has a thread of its own, so neither side waits on the other; they end as the process does
    std::thread::spawn(move || {
        let _ = request.write(&mut *stdin);
    });
    let (read, answered) = mpsc::channel();
    std::thread::spawn(move || {
        let mut text = Vec::new();
        let whole = stdout.take(MAX_ANSWER).read_to_end(&mut text);
        let _ = read.send(whole.map(|_| text));
    });
    if let Some(stderr) = stderr {
        std::thread::spawn(move || {
            let mut text = String::new();
            let _ = stderr.take(4_096).read_to_string(&mut text);
            if !text.trim().is_empty() {
                tracing::info!(text = text.trim(), "A CalcGrid edit tried apart");
            }
        });
    }
    let memory = Memory::of(child.id());
    let ended = loop {
        match answered.recv_timeout(LOOK) {
            Ok(text) => break text.ok(),
            Err(mpsc::RecvTimeoutError::Disconnected) => break None,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if started.elapsed() > bounds.time || memory.bytes().is_some_and(|bytes| bytes > bounds.memory) {
            break None;
        }
    };
    // one that answered has ended or is about to; one that did not is not waited for
    child.kill();
    let answer = ended.and_then(|text| serde_json::from_slice::<Json>(&text).ok());
    let Some(mut answer) = answer else {
        tracing::info!(
            ms = started.elapsed().as_millis(),
            "A CalcGrid edit of an agent was ended: it took too much"
        );
        return Err(Error::new(TOO_MUCH));
    };
    match answer["refused"].as_str() {
        Some(refused) => Err(Error::new(refused.to_string())),
        None => Ok(answer["answer"].take()),
    }
}

/// The resident memory of a process.
struct Memory {
    pid: Option<sysinfo::Pid>,
    system: std::cell::RefCell<sysinfo::System>,
}

impl Memory {
    fn of(pid: Option<u32>) -> Self {
        Self {
            pid: pid.map(sysinfo::Pid::from_u32),
            system: std::cell::RefCell::new(sysinfo::System::new()),
        }
    }

    fn bytes(&self) -> Option<u64> {
        let pid = self.pid?;
        let mut system = self.system.borrow_mut();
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
