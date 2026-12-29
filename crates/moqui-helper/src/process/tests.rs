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

//! The supervisor against a small fake helper over in-memory pipes, and the watchdogs (`cargo test -p moqui-helper
//! --lib process`). The mesh's layer is tested over it in moqui-mesh (`helper::network`), the media fake in
//! moqui-media. The process group and environment tests moved here from moqui-mesh with `CommandSpawn`.

use std::io::{BufRead, BufReader, PipeWriter, Write};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::*;

const WAIT: Duration = Duration::from_secs(5);

/// What the fake does once it answered its hello.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// Reads its input until it closes.
    Stay,
    /// Ends at once with this exit code.
    Exit(i32),
    /// Never answers its hello.
    Silent,
    /// Answers its hello `refused`.
    Refuse,
}

#[derive(Clone)]
struct Fake {
    mode: Arc<Mutex<Mode>>,
    spawns: Arc<AtomicU32>,
}

struct FakeChild {
    exit: Arc<Mutex<Option<Option<i32>>>>,
    out: Arc<Mutex<Option<PipeWriter>>>,
}

impl HelperChild for FakeChild {
    fn try_exit(&mut self) -> Option<Option<i32>> {
        *self.exit.lock().unwrap()
    }

    fn kill(&mut self) {
        self.out.lock().unwrap().take();
        self.exit.lock().unwrap().get_or_insert(None);
    }
}

impl Spawn for Fake {
    fn spawn(&self, _args: &[String]) -> std::io::Result<HelperProcess> {
        self.spawns.fetch_add(1, Ordering::SeqCst);
        let (stdin_read, stdin_write) = std::io::pipe()?;
        let (out_read, out_write) = std::io::pipe()?;
        let (err_read, mut err_write) = std::io::pipe()?;
        let out = Arc::new(Mutex::new(Some(out_write)));
        let exit = Arc::new(Mutex::new(None));
        let mode = *self.mode.lock().unwrap();
        let (thread_out, thread_exit) = (Arc::clone(&out), Arc::clone(&exit));
        std::thread::spawn(move || {
            let _ = writeln!(err_write, "fake started");
            let mut input = BufReader::new(stdin_read);
            let mut line = String::new();
            while input.read_line(&mut line).is_ok_and(|read| read > 0) {
                let answer = match mode {
                    Mode::Silent => None,
                    Mode::Refuse => Some("refused"),
                    _ => Some("hello"),
                };
                if let Some(answer) = answer {
                    if let Some(out) = thread_out.lock().unwrap().as_mut() {
                        let _ = writeln!(out, "{answer}");
                    }
                }
                if let Mode::Exit(code) = mode {
                    thread_exit.lock().unwrap().get_or_insert(Some(code));
                    break;
                }
                line.clear();
            }
            thread_out.lock().unwrap().take();
            thread_exit.lock().unwrap().get_or_insert(Some(0));
        });
        Ok(HelperProcess {
            stdin: Box::new(stdin_write),
            stdout: Box::new(out_read),
            stderr: Some(Box::new(err_read)),
            child: Box::new(FakeChild { exit, out }),
        })
    }

    fn program(&self) -> String {
        "fake".to_string()
    }
}

/// A layer whose hello is one line each way, its watchdog the test's.
struct TestLayer {
    link: Arc<Link>,
    lines: Mutex<Vec<String>>,
    ended: Mutex<Vec<Ended>>,
    watchdog: Option<Arc<dyn HangPolicy>>,
    /// A job given at the hello, for the progress watchdog.
    progress: Option<Arc<ProgressWatch>>,
}

impl Layer for TestLayer {
    fn args(&self) -> Result<Vec<String>, String> {
        Ok(vec!["test".to_string()])
    }

    fn started(&self) {
        self.lines.lock().unwrap().clear();
        if let Some(watchdog) = &self.watchdog {
            watchdog.reset();
        }
    }

    fn line(&self, line: &str) {
        self.lines.lock().unwrap().push(line.to_string());
        self.link.nudge();
    }

    fn handshake(&self) -> Handshake {
        if self.link.send("hello".to_string()).is_err() {
            return Handshake::NoAnswer;
        }
        let until = Instant::now() + Duration::from_millis(500);
        while Instant::now() < until {
            let first = self.lines.lock().unwrap().first().cloned();
            match first.as_deref() {
                Some("hello") => {
                    if let Some(progress) = &self.progress {
                        progress.job_started(1);
                    }
                    return Handshake::Ready;
                }
                Some(other) => return Handshake::Refused(format!("it said {other}")),
                None => std::thread::sleep(Duration::from_millis(10)),
            }
        }
        Handshake::NoAnswer
    }

    fn hung(&self) -> Option<String> {
        self.watchdog.as_ref().and_then(|watchdog| watchdog.hung())
    }

    fn ended(&self, ended: &Ended) {
        self.ended.lock().unwrap().push(ended.clone());
    }
}

fn started(mode: Mode, progress: Option<Duration>) -> (Fake, Arc<TestLayer>, Supervisor) {
    let fake = Fake {
        mode: Arc::new(Mutex::new(mode)),
        spawns: Arc::new(AtomicU32::new(0)),
    };
    let link = Link::new("Test helper");
    let progress = progress.map(|quiet| Arc::new(ProgressWatch::new(quiet)));
    let layer = Arc::new(TestLayer {
        link: Arc::clone(&link),
        lines: Mutex::new(Vec::new()),
        ended: Mutex::new(Vec::new()),
        watchdog: progress.clone().map(|watch| watch as Arc<dyn HangPolicy>),
        progress,
    });
    let supervisor = Supervisor::start(
        link,
        Arc::clone(&layer) as Arc<dyn Layer>,
        Arc::new(fake.clone()),
        Backoff::new(Duration::from_millis(20), Duration::from_millis(100)),
        "moqui-test-helper",
    );
    (fake, layer, supervisor)
}

/// The first run end that `want` takes, within [`WAIT`].
fn ended(layer: &TestLayer, want: impl Fn(&Ended) -> bool) -> Ended {
    let until = Instant::now() + WAIT;
    loop {
        if let Some(found) = layer.ended.lock().unwrap().iter().find(|ended| want(ended)) {
            return found.clone();
        }
        assert!(
            Instant::now() < until,
            "no such end came: {:?}",
            layer.ended.lock().unwrap()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_helper_that_ends_is_started_again_with_backoff_and_its_exit_said() {
    let (fake, layer, supervisor) = started(Mode::Exit(3), None);
    let end = ended(&layer, |ended| matches!(ended, Ended::Exited(_)));
    assert_eq!(end, Ended::Exited(Some(3)));
    assert_eq!(end.reason(), "the helper ended (exit 3)");
    let until = Instant::now() + WAIT;
    while fake.spawns.load(Ordering::SeqCst) < 3 {
        assert!(Instant::now() < until, "started again");
        std::thread::sleep(Duration::from_millis(10));
    }
    // its log kept
    assert!(supervisor.link().log_tail().iter().any(|line| line == "fake started"));
    supervisor.close();
    let spawns = fake.spawns.load(Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(
        fake.spawns.load(Ordering::SeqCst),
        spawns,
        "closed, it is not started again"
    );
    // exit 2 is a version it does not speak
    assert_eq!(
        Ended::Exited(Some(crate::proto::EXIT_VERSION)).reason(),
        "the helper ended: it speaks another protocol version (exit 2)"
    );
}

#[test]
fn a_helper_that_makes_no_progress_on_a_job_is_killed_and_started_again() {
    let (fake, layer, supervisor) = started(Mode::Stay, Some(Duration::from_millis(150)));
    let end = ended(&layer, |ended| matches!(ended, Ended::Killed(_)));
    let reason = end.reason();
    assert!(reason.starts_with("the helper stopped making progress"), "{reason}");
    assert!(reason.ends_with("killed and started again"), "{reason}");
    let until = Instant::now() + WAIT;
    while fake.spawns.load(Ordering::SeqCst) < 2 {
        assert!(Instant::now() < until, "started again");
        std::thread::sleep(Duration::from_millis(10));
    }
    supervisor.close();
}

#[test]
fn a_helper_with_no_job_running_is_never_taken_as_hung() {
    let (fake, layer, supervisor) = started(Mode::Stay, None);
    std::thread::sleep(Duration::from_millis(400));
    assert!(layer.ended.lock().unwrap().is_empty());
    assert_eq!(fake.spawns.load(Ordering::SeqCst), 1);
    supervisor.close();
}

#[test]
fn a_helper_silent_at_its_hello_or_refusing_it_or_not_installed_is_said_so() {
    let (_fake, layer, supervisor) = started(Mode::Silent, None);
    let end = ended(&layer, |ended| matches!(ended, Ended::Killed(_)));
    assert_eq!(
        end.reason(),
        "the helper did not answer its hello: killed and started again"
    );
    supervisor.close();

    let (fake, layer, supervisor) = started(Mode::Refuse, None);
    let end = ended(&layer, |ended| matches!(ended, Ended::Refused(_)));
    assert_eq!(end.reason(), "it said refused");
    // said refused each time it is started again, never ended
    let until = Instant::now() + WAIT;
    while fake.spawns.load(Ordering::SeqCst) < 2 {
        assert!(Instant::now() < until, "started again");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(layer
        .ended
        .lock()
        .unwrap()
        .iter()
        .all(|ended| matches!(ended, Ended::Refused(_))));
    supervisor.close();

    let link = Link::new("Test helper");
    let layer = Arc::new(TestLayer {
        link: Arc::clone(&link),
        lines: Mutex::new(Vec::new()),
        ended: Mutex::new(Vec::new()),
        watchdog: None,
        progress: None,
    });
    let supervisor = Supervisor::start(
        link,
        Arc::clone(&layer) as Arc<dyn Layer>,
        Arc::new(CommandSpawn {
            program: "moqui-gpl-helper-not-installed-for-this-test".to_string(),
            env: Vec::new(),
        }),
        Backoff::new(Duration::from_millis(20), Duration::from_millis(100)),
        "moqui-test-helper",
    );
    let end = ended(&layer, Ended::not_installed);
    assert!(end.reason().starts_with(NOT_INSTALLED), "{}", end.reason());
    supervisor.close();
}

/// A close while the supervisor waits out a refused helper's backoff returns at once, not after the wait (the stop is
/// set under the lock the wait checks it under).
#[test]
fn a_close_during_a_refused_helpers_backoff_returns_promptly() {
    for _ in 0..5 {
        let fake = Fake {
            mode: Arc::new(Mutex::new(Mode::Refuse)),
            spawns: Arc::new(AtomicU32::new(0)),
        };
        let link = Link::new("Test helper");
        let layer = Arc::new(TestLayer {
            link: Arc::clone(&link),
            lines: Mutex::new(Vec::new()),
            ended: Mutex::new(Vec::new()),
            watchdog: None,
            progress: None,
        });
        let supervisor = Supervisor::start(
            link,
            Arc::clone(&layer) as Arc<dyn Layer>,
            Arc::new(fake),
            Backoff::new(Duration::from_millis(20), Duration::from_secs(30)),
            "moqui-test-helper",
        );
        ended(&layer, |ended| matches!(ended, Ended::Refused(_)));
        let closing = Instant::now();
        supervisor.close();
        assert!(
            closing.elapsed() < Duration::from_secs(2),
            "close waited {:?}",
            closing.elapsed()
        );
    }
}

#[test]
fn no_answers_in_a_row_make_a_helper_hung_until_reset() {
    let count = NoAnswerCount::new(3);
    assert!(!count.no_answer());
    count.answered();
    assert!(!count.no_answer());
    assert!(!count.no_answer());
    assert_eq!(count.hung(), None);
    assert!(count.no_answer(), "the third in a row");
    assert!(!count.no_answer(), "said once");
    let why = count.hung().unwrap();
    assert_eq!(
        why,
        "the helper stopped answering (3 commands in a row had no answer in their time)"
    );
    // a late answer does not take it back
    count.answered();
    assert!(count.hung().is_some());
    count.reset();
    assert_eq!(count.hung(), None);
    assert_eq!(count.in_a_row(), 0);
}

#[test]
fn progress_holds_off_the_watchdog_and_no_job_is_never_hung() {
    let watch = ProgressWatch::new(Duration::from_millis(80));
    watch.heard(1);
    assert_eq!(watch.running(), None, "an event with no job starts none");
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(watch.hung(), None);
    watch.job_started(1);
    for _ in 0..4 {
        std::thread::sleep(Duration::from_millis(40));
        watch.heard(1);
        assert_eq!(watch.hung(), None);
    }
    // another job's event does not feed it
    std::thread::sleep(Duration::from_millis(50));
    watch.heard(2);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(
        watch.hung().unwrap(),
        "the helper stopped making progress (no event for 80 ms while a job ran)"
    );
    watch.job_ended(1);
    assert_eq!(watch.hung(), None);
    let watch = ProgressWatch::new(Duration::from_secs(30));
    watch.job_started(1);
    assert_eq!(watch.hung(), None);
}

/// A fast job's answer read before its start was noted: the late start arms nothing, so an idle helper is not killed.
#[test]
fn a_start_after_its_jobs_end_arms_nothing() {
    let watch = ProgressWatch::new(Duration::from_millis(30));
    watch.job_ended(5);
    watch.job_started(5);
    assert_eq!(watch.running(), None);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(watch.hung(), None);
    // the next job is watched
    watch.job_started(6);
    assert_eq!(watch.running(), Some(6));
}

/// A late `cancelled` of the last job does not end the next one's watch.
#[test]
fn another_jobs_end_leaves_the_running_one_watched() {
    let watch = ProgressWatch::new(Duration::from_millis(30));
    watch.job_started(6);
    watch.job_ended(5);
    assert_eq!(watch.running(), Some(6));
    std::thread::sleep(Duration::from_millis(50));
    assert!(watch.hung().is_some());
    watch.reset();
    assert_eq!(watch.running(), None);
}

/// A line with no helper running is refused at once (a full queue: moqui-mesh's deaf helper test).
#[test]
fn a_line_with_no_helper_is_refused_at_once() {
    let link = Link::new("Test helper");
    assert_eq!(link.send("x".to_string()), Err(SendError::Closed));
}

/// A helper's kill takes its process group (moved from moqui-mesh, CM11b review): what it started goes with it.
#[cfg(target_os = "linux")]
#[test]
fn a_kill_takes_the_helpers_process_group() {
    use crate::proto::{read_line, ReadLine};
    let spawn = CommandSpawn {
        program: "sh".to_string(),
        env: Vec::new(),
    };
    let mut process = spawn
        .spawn(&["-c".to_string(), "sleep 30 & echo $!; wait".to_string()])
        .unwrap();
    let mut out = BufReader::new(process.stdout);
    let pid = match read_line(&mut out).unwrap() {
        ReadLine::Line(line) => line.trim().to_string(),
        other => panic!("no pid: {other:?}"),
    };
    let proc = std::path::PathBuf::from(format!("/proc/{pid}"));
    assert!(proc.exists());
    process.child.kill();
    let until = Instant::now() + WAIT;
    loop {
        // gone, or a zombie waiting for init
        let state = std::fs::read_to_string(proc.join("stat")).unwrap_or_default();
        if state.is_empty() || state.split_whitespace().nth(2) == Some("Z") {
            break;
        }
        assert!(Instant::now() < until, "the helper's child {pid} was killed");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The helper's environment is the path, home, locale and log filter only (moved from moqui-mesh, CM11b review).
#[cfg(target_os = "linux")]
#[test]
fn a_helper_keeps_only_the_path_home_locale_and_log_filter_of_the_environment() {
    use crate::proto::{read_line, ReadLine};
    let spawn = CommandSpawn {
        program: "sh".to_string(),
        env: vec![("HELPER_OWN".to_string(), "/a/cache".into())],
    };
    let mut process = spawn.spawn(&["-c".to_string(), "env | sort".to_string()]).unwrap();
    let mut out = BufReader::new(process.stdout);
    let mut seen = Vec::new();
    while let Ok(ReadLine::Line(line)) = read_line(&mut out) {
        seen.push(line);
    }
    // and what it is given itself
    let given = seen.iter().position(|line| line == "HELPER_OWN=/a/cache").unwrap();
    seen.remove(given);
    for line in &seen {
        let name = line.split('=').next().unwrap_or_default();
        assert!(
            KEPT_ENV.contains(&name) || name.starts_with("LC_") || name == "PWD" || name == "SHLVL" || name == "_",
            "{name} reached the helper"
        );
    }
    assert!(seen.iter().any(|line| line.starts_with("PATH=")));
    process.child.kill();
}

/// A helper of a byte stream: it echoes what it reads, uppercased, until its input closes.
struct EchoSpawn;

impl Spawn for EchoSpawn {
    fn spawn(&self, _args: &[String]) -> std::io::Result<HelperProcess> {
        let (mut stdin_read, stdin_write) = std::io::pipe()?;
        let (out_read, out_write) = std::io::pipe()?;
        let out = Arc::new(Mutex::new(Some(out_write)));
        let exit = Arc::new(Mutex::new(None));
        let (thread_out, thread_exit) = (Arc::clone(&out), Arc::clone(&exit));
        std::thread::spawn(move || {
            let mut buf = [0u8; 16];
            while let Ok(n @ 1..) = std::io::Read::read(&mut stdin_read, &mut buf) {
                if let Some(out) = thread_out.lock().unwrap().as_mut() {
                    let _ = out.write_all(&buf[..n].to_ascii_uppercase());
                }
            }
            thread_out.lock().unwrap().take();
            thread_exit.lock().unwrap().get_or_insert(Some(0));
        });
        Ok(HelperProcess {
            stdin: Box::new(stdin_write),
            stdout: Box::new(out_read),
            stderr: None,
            child: Box::new(FakeChild { exit, out }),
        })
    }

    fn program(&self) -> String {
        "echo".to_string()
    }
}

/// A layer of [`Framing::Bytes`]: its hello is "hi" back as "HI", in whatever pieces the pipe gives.
struct BytesLayer {
    link: Arc<Link>,
    got: Mutex<Vec<u8>>,
}

impl Layer for BytesLayer {
    fn args(&self) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }

    fn framing(&self) -> Framing {
        Framing::Bytes
    }

    fn line(&self, line: &str) {
        panic!("a byte stream has no lines: {line}");
    }

    fn bytes(&self, bytes: &[u8]) {
        self.got.lock().unwrap().extend_from_slice(bytes);
    }

    fn handshake(&self) -> Handshake {
        if self.link.send_bytes(b"hi\0".to_vec()).is_err() {
            return Handshake::NoAnswer;
        }
        let until = Instant::now() + WAIT;
        while Instant::now() < until {
            if self.got.lock().unwrap().as_slice() == b"HI\0" {
                return Handshake::Ready;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Handshake::NoAnswer
    }

    fn ended(&self, _ended: &Ended) {}
}

#[test]
fn a_byte_stream_helper_is_written_and_read_as_bytes() {
    let link = Link::new("Bytes helper");
    let layer = Arc::new(BytesLayer {
        link: Arc::clone(&link),
        got: Mutex::new(Vec::new()),
    });
    let supervisor = Supervisor::start(
        link,
        Arc::clone(&layer) as Arc<dyn Layer>,
        Arc::new(EchoSpawn),
        Backoff::new(Duration::from_millis(20), Duration::from_millis(100)),
        "moqui-test-bytes",
    );
    let until = Instant::now() + WAIT;
    while layer.got.lock().unwrap().as_slice() != b"HI\0" {
        assert!(Instant::now() < until, "the hello came back");
        std::thread::sleep(Duration::from_millis(5));
    }
    // binary, newlines and all, crosses as it is
    supervisor.link().send_bytes(vec![b'a', b'\n', 0, 0xff]).unwrap();
    while layer.got.lock().unwrap().len() < 7 {
        assert!(Instant::now() < until, "the bytes came back");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(layer.got.lock().unwrap()[3..], [b'A', b'\n', 0, 0xff]);
    supervisor.close();
}
