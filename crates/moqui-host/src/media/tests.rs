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

//! The media jobs on moqui-media's fake helper (`cargo test -p moqui-host --lib media`, plans/archive/Media.md §4): the queue,
//! the time, progress and memory limits, a crash and the restart, a helper not installed or not speaking the
//! protocol, an output outside the work directory, the job directories removed, and the variants made once; and, opt in,
//! a real probe and thumbnail with the built helper.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use moqui_core::resource::source::MemorySource;
use moqui_helper::process::{Backoff, CommandSpawn, HelperChild, HelperProcess, Spawn};
use moqui_media::fake::{fake_picture, FakeJob, FakeMedia, FakeMediaConfig};
use moqui_media::proto::{
    ClientHello, Command, FrameAt, FromHelper, ImageFormat, Preset, Thumbnailed, TranscodeParams,
};

use super::jobdir::{JobDir, JobFiles};
use super::jobs::{Jobs, SourceInput};
use super::memory::ResidentMemory;
use super::pool::{Availability, Held, JobError, Pool, PoolConfig, Turn};
use super::services::readiness_of;
use super::settings::{admin_presets, MediaSettings};
use super::variant::{variant_base, variant_key, Got, SourceVersion, VariantStore, Variants};
use super::{FramesAt, MediaStatus, PoolStatusView};

const WAIT: Duration = Duration::from_secs(5);

/// A scratch directory, removed when dropped.
pub(super) struct Scratch(PathBuf);

impl Scratch {
    pub(super) fn new(name: &str) -> Scratch {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "moqui-media-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir.canonicalize().unwrap())
    }

    pub(super) fn path(&self) -> &Path {
        &self.0
    }

    /// A source file in it.
    pub(super) fn source(&self, name: &str) -> PathBuf {
        let path = self.0.join("sources").join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"not really media").unwrap();
        path
    }

    /// The entries of the job directories' base.
    /// The job directories left under the base and its workers' roots.
    pub(super) fn jobs_left(&self) -> usize {
        let names = |dir: &Path| -> Vec<(String, PathBuf)> {
            std::fs::read_dir(dir).map_or(Vec::new(), |read| {
                read.filter_map(Result::ok)
                    .map(|entry| (entry.file_name().to_string_lossy().into_owned(), entry.path()))
                    .collect()
            })
        };
        let base = self.0.join("jobs");
        let mut left = 0;
        for (name, path) in names(&base) {
            if name.starts_with("job-") {
                left += 1;
            } else if name.starts_with('w') {
                left += names(&path).iter().filter(|(name, _)| name.starts_with("job-")).count();
            }
        }
        left
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Memory as the test sets it.
#[derive(Default)]
struct FixedMemory(AtomicU64);

impl ResidentMemory for FixedMemory {
    fn resident_bytes(&self, _pid: Option<u32>) -> Option<u64> {
        Some(self.0.load(Ordering::SeqCst)).filter(|bytes| *bytes > 0)
    }
}

pub(super) fn config() -> PoolConfig {
    let mut hello = ClientHello::new("mr-moqui", "test");
    hello.memory_limit_mb = Some(1024);
    PoolConfig {
        workers: 1,
        queue: 4,
        job_timeout: Duration::from_secs(10),
        quiet: Duration::from_secs(10),
        memory_limit: Some(1024 * 1024 * 1024),
        watch_memory: false,
        hello,
        backoff: Backoff::new(Duration::from_millis(20), Duration::from_millis(100)),
        hello_wait: Duration::from_secs(2),
        thread: "moqui-media-test".to_string(),
        answer_slack: Duration::from_secs(30),
        root_base: None,
        require_sandbox: false,
        user_waits: Arc::default(),
    }
}

pub(super) fn fake(change: impl FnOnce(&mut FakeMediaConfig)) -> FakeMedia {
    let mut config = FakeMediaConfig {
        write_outputs: true,
        ..FakeMediaConfig::default()
    };
    change(&mut config);
    FakeMedia::new(config)
}

pub(super) fn start(fake: &FakeMedia, config: PoolConfig) -> Pool {
    start_with(Arc::new(fake.clone()), config, Arc::new(FixedMemory::default()))
}

fn start_with(spawn: Arc<dyn Spawn>, config: PoolConfig, memory: Arc<dyn ResidentMemory>) -> Pool {
    Pool::start(config, spawn, memory)
}

pub(super) fn ready(pool: &Pool) {
    assert_eq!(pool.settle(WAIT), Availability::Ready);
}

fn wait_for(what: &str, done: impl Fn() -> bool) {
    let until = Instant::now() + WAIT;
    while !done() {
        assert!(Instant::now() < until, "{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub(super) fn jobs<'a>(pool: &'a Pool, scratch: &'a Path) -> Jobs<'a> {
    Jobs {
        pool,
        base: scratch,
        max_input: 1024 * 1024,
        queue_wait: Duration::from_secs(5),
        who: None,
        max_output: None,
        room: 0,
        progress: None,
        cancel: None,
        time_limit: None,
        free: |_| None,
    }
}

/// A spawn of the fake that keeps the arguments each start was given.
struct Recording {
    fake: FakeMedia,
    args: Mutex<Vec<Vec<String>>>,
}

impl Spawn for Recording {
    fn spawn(&self, args: &[String]) -> io::Result<HelperProcess> {
        self.args.lock().unwrap().push(args.to_vec());
        self.fake.spawn(args)
    }

    fn program(&self) -> String {
        self.fake.program()
    }
}

fn input_of(path: &Path) -> SourceInput {
    SourceInput::file(path).unwrap()
}

pub(super) fn base(scratch: &Scratch) -> PathBuf {
    scratch.path().join("jobs")
}

fn probe(pool: &Pool, scratch: &Scratch) -> Result<(), JobError> {
    let source = scratch.source("clip.webm");
    jobs(pool, &base(scratch)).probe(input_of(&source)).map(|_| ())
}

fn transcodes(fake: &FakeMedia) -> usize {
    fake.requests()
        .iter()
        .filter(|request| matches!(request.command, Command::Transcode(_)))
        .count()
}

/// A helper from before `tags` would leave them out without a word: it is not given a transcode that has them.
#[test]
fn an_older_helper_is_given_no_tags() {
    let fake = fake(|config| config.protocol = 1);
    let pool = start(&fake, config());
    ready(&pool);
    let mut params = moqui_media::proto::TranscodeParams::default();
    assert!(super::offered(&pool, &Preset::WebVideo, &params).is_ok());
    params.tags.insert("comment".to_string(), "Made by a model".to_string());
    let refused = super::offered(&pool, &Preset::WebVideo, &params);
    assert!(matches!(refused, Err(JobError::NotAvailable(_))), "{refused:?}");
    let current = start(&self::fake(|_| {}), config());
    ready(&current);
    assert!(super::offered(&current, &Preset::WebVideo, &params).is_ok());
}

#[test]
fn a_probe_answers_and_the_hello_carries_the_limits_the_accelerations_and_the_presets() {
    let scratch = Scratch::new("probe");
    let fake = fake(|config| config.hwaccels = vec!["vaapi".to_string()]);
    let mut config = config();
    config.hello.hwaccel = vec!["vaapi".to_string(), "cuda".to_string()];
    config.hello.threads = Some(2);
    config.hello.presets = admin_presets(
        r#"<moqui-conf><media><preset name="small-webm" container="webm" video-codec="libvpx-vp9"
            audio-codec="libopus" options="crf=40 b:v=0"/><preset name="../bad" container="webm"/></media></moqui-conf>"#,
    );
    // two workers, each held to a root of its own under the base, and told to require the sandbox
    config.workers = 2;
    config.require_sandbox = true;
    config.root_base = Some(base(&scratch));
    let spawn = Arc::new(Recording {
        fake: fake.clone(),
        args: Mutex::new(Vec::new()),
    });
    let pool = start_with(
        Arc::clone(&spawn) as Arc<dyn Spawn>,
        config,
        Arc::new(FixedMemory::default()),
    );
    ready(&pool);
    wait_for("both started", || spawn.args.lock().unwrap().len() == 2);
    let mut roots: Vec<String> = spawn.args.lock().unwrap().iter().map(|args| args[2].clone()).collect();
    roots.sort();
    let root = |n: u32| base(&scratch).join(format!("w{n}")).to_string_lossy().into_owned();
    assert_eq!(roots, vec![root(1), root(2)]);
    assert!(spawn
        .args
        .lock()
        .unwrap()
        .iter()
        .all(|args| args[..2] == ["media", "--root"] && args[3..] == ["--require-sandbox"]));
    let source = scratch.source("clip.webm");
    let info = jobs(&pool, &base(&scratch)).probe(input_of(&source)).unwrap();
    assert_eq!(info.duration_ms, Some(12_000));
    let probed = super::probe_result(&info);
    assert!(probed.has_video && probed.has_audio);
    assert_eq!((probed.width, probed.height), (Some(1280), Some(720)));
    assert_eq!(probed.info["durationMs"], 12_000);
    assert_eq!(probed.info["streams"][1]["sampleRate"], 48_000);
    let requests = fake.requests();
    let Command::Hello(hello) = &requests[0].command else {
        panic!("not a hello first")
    };
    assert_eq!(hello.memory_limit_mb, Some(1024));
    assert_eq!(hello.threads, Some(2));
    // the bad preset is left out; the good one goes in the hello and the helper takes it
    assert_eq!(hello.presets.len(), 1);
    assert_eq!(hello.presets[0].options.get("crf").map(String::as_str), Some("40"));
    let status = pool.status();
    let said = status.hello.unwrap();
    assert_eq!(said.hwaccels, vec!["vaapi".to_string()]);
    assert!(said.presets.contains(&"admin:small-webm".to_string()));
    assert_eq!((status.state.as_str(), status.completed), ("ready", 1));
    // the source is named in the job's own input directory (the helper reads nothing outside its root) and given in
    // windows, the job told its most bytes, and the job's directory is gone
    let probe = requests
        .iter()
        .find_map(|request| match &request.command {
            Command::Probe(probe) => Some(probe.clone()),
            _ => None,
        })
        .expect("a probe");
    assert!(probe.input.ends_with("/in/input.webm"), "{}", probe.input);
    assert!(
        probe.dirs.work.starts_with(&root(1)) || probe.dirs.work.starts_with(&root(2)),
        "under its helper's root: {}",
        probe.dirs.work
    );
    assert_eq!(probe.dirs.inputs.len(), 1);
    assert!(probe.input.starts_with(&probe.dirs.inputs[0]));
    assert!(!probe.input.starts_with(&*source.parent().unwrap().to_string_lossy()));
    let windowed = probe.dirs.windowed.expect("the source in windows");
    assert_eq!((windowed.input, windowed.bytes), (probe.input, 16));
    assert_eq!(fake.windows(), [b"not really media"]);
    assert_eq!(probe.dirs.max_input_bytes, Some(1024 * 1024));
    assert!(probe.dirs.max_output_bytes.is_some());
    assert_eq!(scratch.jobs_left(), 0);
}

#[test]
fn a_full_queue_is_refused_busy() {
    let scratch = Scratch::new("busy");
    let fake = fake(|config| config.job = FakeJob::Hang);
    let mut config = config();
    config.queue = 0;
    let pool = Arc::new(start(&fake, config));
    ready(&pool);
    let first = {
        let (pool, base) = (Arc::clone(&pool), base(&scratch));
        let source = scratch.source("one.webm");
        std::thread::spawn(move || jobs(&pool, &base).probe(input_of(&source)).map(|_| ()))
    };
    wait_for("the first job runs", || pool.status().running == 1);
    assert_eq!(probe(&pool, &scratch), Err(JobError::Busy));
    // refused before anything was copied: only the running job has a directory
    assert_eq!(scratch.jobs_left(), 1);
    let status = pool.status();
    assert_eq!(
        status.failures.last().map(|failure| failure.kind.as_str()),
        Some("busy")
    );
    pool.close();
    assert!(first.join().unwrap().is_err());
}

#[test]
fn a_caller_waits_in_the_queue_only_its_own_wait_and_a_full_disk_copies_nothing() {
    let scratch = Scratch::new("wait");
    let fake = fake(|config| config.job = FakeJob::Hang);
    let pool = Arc::new(start(&fake, config()));
    ready(&pool);
    let first = {
        let (pool, base) = (Arc::clone(&pool), base(&scratch));
        let source = scratch.source("one.webm");
        std::thread::spawn(move || jobs(&pool, &base).probe(input_of(&source)).map(|_| ()))
    };
    wait_for("the first job runs", || pool.status().running == 1);
    // the queue has room, but this caller waits only its own 200 ms, not the job's time limit
    let jobs_base = base(&scratch);
    let impatient = Jobs {
        queue_wait: Duration::from_millis(200),
        ..jobs(&pool, &jobs_base)
    };
    let started = Instant::now();
    let error = impatient.probe(input_of(&scratch.source("two.webm"))).unwrap_err();
    assert_eq!(error, JobError::Busy);
    assert!(started.elapsed() < Duration::from_secs(3));
    assert_eq!(scratch.jobs_left(), 1);
    pool.close();
    assert!(first.join().unwrap().is_err());
    // with too little free disk for the source and its margin, refused before a directory is made
    let fake = self::fake(|_| {});
    let pool = start(&fake, config());
    ready(&pool);
    let full = Jobs {
        free: |_| Some(1024),
        ..jobs(&pool, &jobs_base)
    };
    let error = full.probe(input_of(&scratch.source("three.webm"))).unwrap_err();
    assert_eq!((error.reason_code(), scratch.jobs_left()), ("noSpace", 0));
    assert!(!fake
        .requests()
        .iter()
        .any(|request| matches!(request.command, Command::Probe(_))));
}

#[test]
fn a_job_past_its_time_limit_ends_its_helper_which_starts_again() {
    let scratch = Scratch::new("timeout");
    let fake = fake(|config| config.job = FakeJob::Hang);
    let mut config = config();
    config.job_timeout = Duration::from_millis(300);
    let pool = start(&fake, config);
    ready(&pool);
    let started = Instant::now();
    let error = probe(&pool, &scratch).unwrap_err();
    assert!(
        matches!(&error, JobError::Timeout(why) if why.contains("time limit")),
        "{error:?}"
    );
    assert_eq!(error.reason_code(), "timeout");
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(scratch.jobs_left(), 0, "the failed job's directory is removed");
    // started again, and the next job runs
    fake.configure(|config| config.job = FakeJob::Answer);
    wait_for("started again", || pool.spawns() == 2);
    ready(&pool);
    probe(&pool, &scratch).unwrap();
}

#[test]
fn a_caller_that_stops_waiting_leaves_no_ready_helper_until_the_killed_one_is_replaced() {
    let scratch = Scratch::new("slack");
    let fake = fake(|config| config.job = FakeJob::Hang);
    let mut config = config();
    // the caller stops waiting at once at the time limit, racing the watchdog's kill: whichever wins, the helper
    // still running the job marked to be killed is never handed to the next caller
    config.job_timeout = Duration::from_millis(100);
    config.answer_slack = Duration::ZERO;
    let pool = start(&fake, config);
    ready(&pool);
    let error = probe(&pool, &scratch).unwrap_err();
    assert_eq!(error.reason_code(), "timeout");
    assert_eq!(
        pool.status().ready_workers,
        0,
        "not ready until a new helper says hello"
    );
    fake.configure(|config| config.job = FakeJob::Answer);
    probe(&pool, &scratch).unwrap();
    assert_eq!(pool.spawns(), 2, "the next job ran on the new helper");
}

#[test]
fn a_job_with_no_progress_is_stuck_and_its_helper_killed() {
    let scratch = Scratch::new("stuck");
    let fake = fake(|config| {
        config.job = FakeJob::Hang;
        config.progress = 2;
        config.step = Duration::from_millis(50);
    });
    let mut config = config();
    config.quiet = Duration::from_millis(250);
    let pool = start(&fake, config);
    ready(&pool);
    let error = probe(&pool, &scratch).unwrap_err();
    assert!(
        matches!(&error, JobError::Stuck(why) if why.contains("stopped making progress")),
        "{error:?}"
    );
    wait_for("started again", || pool.spawns() == 2);
}

#[test]
fn a_helper_over_its_memory_limit_is_killed_by_its_progress_or_its_resident_memory() {
    let scratch = Scratch::new("memory");
    // the helper's own figure in its progress
    let fake = fake(|config| {
        config.job = FakeJob::Hang;
        config.memory_bytes = Some(2 * 1024 * 1024 * 1024);
    });
    let pool = start(&fake, config());
    ready(&pool);
    let error = probe(&pool, &scratch).unwrap_err();
    assert!(
        matches!(&error, JobError::Memory(why) if why.contains("1024 MiB")),
        "{error:?}"
    );
    assert_eq!(error.reason_code(), "memory");
    drop(pool);
    // the resident memory the pool reads where the helper cannot hold itself to the limit (macOS)
    let fake = self::fake(|config| {
        config.job = FakeJob::Hang;
        config.progress = 50;
        config.step = Duration::from_millis(50);
    });
    let memory = Arc::new(FixedMemory::default());
    let mut config = config();
    config.watch_memory = true;
    let pool = start_with(
        Arc::new(fake.clone()),
        config,
        Arc::clone(&memory) as Arc<dyn ResidentMemory>,
    );
    ready(&pool);
    memory.0.store(3 * 1024 * 1024 * 1024, Ordering::SeqCst);
    let error = probe(&pool, &scratch).unwrap_err();
    assert!(
        matches!(&error, JobError::Memory(why) if why.contains("3072 MiB")),
        "{error:?}"
    );
}

#[test]
fn a_crash_fails_its_job_and_the_helper_starts_again() {
    let scratch = Scratch::new("crash");
    let fake = fake(|config| config.job = FakeJob::Crash(None));
    let pool = start(&fake, config());
    ready(&pool);
    let error = probe(&pool, &scratch).unwrap_err();
    assert!(
        matches!(&error, JobError::Crashed(why) if why.contains("ended")),
        "{error:?}"
    );
    assert_eq!(scratch.jobs_left(), 0);
    fake.configure(|config| config.job = FakeJob::Answer);
    wait_for("started again", || pool.spawns() == 2);
    ready(&pool);
    probe(&pool, &scratch).unwrap();
    let status = pool.status();
    assert_eq!((status.completed, status.failed), (1, 1));
    // the helper's error answers as its code
    fake.configure(|config| config.job = FakeJob::Fail(moqui_media::proto::ErrorCode::BadInput));
    let error = probe(&pool, &scratch).unwrap_err();
    assert_eq!(error.reason_code(), "badInput");
}

/// A helper process that ends at once, saying nothing: a moqui-gpl-helper with no `media` subcommand.
struct Silent;

struct Ended;

impl HelperChild for Ended {
    fn try_exit(&mut self) -> Option<Option<i32>> {
        Some(Some(2))
    }

    fn kill(&mut self) {}
}

impl Spawn for Silent {
    fn spawn(&self, _args: &[String]) -> io::Result<HelperProcess> {
        Ok(HelperProcess {
            stdin: Box::new(io::sink()),
            stdout: Box::new(io::empty()),
            stderr: None,
            child: Box::new(Ended),
        })
    }

    fn program(&self) -> String {
        "silent".to_string()
    }
}

#[test]
fn a_helper_not_installed_or_not_speaking_the_protocol_is_not_available() {
    let scratch = Scratch::new("missing");
    let memory: Arc<dyn ResidentMemory> = Arc::new(FixedMemory::default());
    let missing = CommandSpawn {
        program: scratch.path().join("no-such-helper").to_string_lossy().into_owned(),
        env: Vec::new(),
    };
    for spawn in [Arc::new(missing) as Arc<dyn Spawn>, Arc::new(Silent)] {
        let pool = start_with(spawn, config(), Arc::clone(&memory));
        let Availability::Unavailable(why) = pool.settle(WAIT) else {
            panic!("not unavailable")
        };
        let error = probe(&pool, &scratch).unwrap_err();
        assert_eq!(error, JobError::NotAvailable(why.clone()));
        assert_eq!(error.reason_code(), "notAvailable");
        assert!(
            why.contains("not found") || why.contains("before it said hello"),
            "{why}"
        );
        let status = pool.status();
        assert_eq!(status.state, "unavailable");
        assert_eq!(
            status.failures.first().map(|failure| failure.kind.as_str()),
            Some("helper")
        );
        // the readiness check names it under Needs attention
        let (state, reason, message) = readiness_of(
            &MediaStatus {
                built: true,
                enabled: true,
                program: "moqui-gpl-helper".to_string(),
                pool: Some(PoolStatusView {
                    state: status.state.clone(),
                    reason: status.reason.clone(),
                    ..PoolStatusView::default()
                }),
                settings: None,
            },
            true,
        );
        assert_eq!((state, reason), ("warning", Some("NO_HELPER")));
        assert!(message.contains("no media helper answers"), "{message}");
    }
    // a helper of another protocol version is refused the same way
    let fake = fake(|config| config.version_error = true);
    let pool = start(&fake, config());
    assert!(matches!(pool.settle(WAIT), Availability::Unavailable(why) if why.contains("protocol version")));
    // off, or not built: ready, nothing to attend to
    for (built, enabled) in [(false, true), (true, false)] {
        let status = MediaStatus {
            built,
            enabled,
            ..MediaStatus::default()
        };
        assert_eq!(readiness_of(&status, true).0, "ready");
    }
}

/// A server that stops waits for no job that waits for a helper: its service worker is free within seconds, however long
/// the job may wait.
#[test]
fn a_stop_waits_for_no_job_that_waits_for_a_helper() {
    use moqui_core::context::ExecutionContextFactory;
    let scratch = Scratch::new("stop-waits");
    let fake = fake(|config| config.job = FakeJob::Hang);
    let pool = Arc::new(start(&fake, config()));
    ready(&pool);
    let first = {
        let (pool, base) = (Arc::clone(&pool), base(&scratch));
        let source = scratch.source("one.webm");
        std::thread::spawn(move || jobs(&pool, &base).probe(input_of(&source)).map(|_| ()))
    };
    wait_for("the first job runs", || pool.status().running == 1);
    let conf = r#"<moqui-conf><tools worker-pool-max="2"/><service-facade scheduled-job-check-time="0"/></moqui-conf>"#;
    let pools = moqui_core::service::start_pools(conf).unwrap();
    let context = ExecutionContextFactory::test_context_in(conf, pools, PathBuf::from("."));
    let outcome = Arc::new(std::sync::Mutex::new(None));
    {
        let (pool, base, outcome) = (Arc::clone(&pool), base(&scratch), Arc::clone(&outcome));
        context.factory().service_pools().spawn("the job that waits", move || {
            let made = |held: &Held<'_>| Ok((JobDir::new(held.root, 1024)?, Command::Shutdown));
            let ended = pool.run(Duration::from_secs(600), &base, made, None).map(|_| ());
            *outcome.lock().unwrap() = Some(ended);
            Ok(())
        });
    }
    wait_for("the second waits", || pool.status().queued == 1);
    let started = Instant::now();
    context.factory().shutdown();
    assert!(started.elapsed() < Duration::from_secs(10), "{:?}", started.elapsed());
    let ended = outcome.lock().unwrap().take();
    assert!(matches!(ended, Some(Err(JobError::NotAvailable(_)))), "{ended:?}");
    pool.close();
    assert!(first.join().unwrap().is_err());
}

/// What does not hold the helper goes from its hello to the readiness check: told anywhere, and in production to attend to.
#[test]
fn what_does_not_hold_the_helper_is_a_warning_in_production() {
    let fake = fake(|config| config.missing = vec!["not held to its roots by Landlock".to_string()]);
    let pool = start(&fake, config());
    assert_eq!(pool.settle(WAIT), Availability::Ready);
    let status = |missing: bool| {
        let mut view = super::view(pool.status());
        if !missing {
            view.missing.clear();
        }
        MediaStatus {
            built: true,
            enabled: true,
            pool: Some(view),
            ..MediaStatus::default()
        }
    };
    for (missing, production, expected) in [
        (true, true, ("warning", Some("HELPER_NOT_HELD"))),
        (true, false, ("ready", None)),
        (false, true, ("ready", None)),
    ] {
        let (state, reason, message) = readiness_of(&status(missing), production);
        assert_eq!((state, reason), expected);
        assert_eq!(message.contains("by Landlock"), missing, "{message}");
    }
}

/// A job writes at most what its source's size allows: past it a running one is ended, and a finished one's file is not
/// taken, in a way that says the file cannot be made so.
#[test]
fn a_job_writes_at_most_what_its_kind_allows() {
    let scratch = Scratch::new("most");
    let dir = JobDir::new(&base(&scratch), 1024).unwrap().writing_at_most(1024);
    let watch = dir.output_watch().unwrap();
    let asked = dir.output("output", "webm");
    std::fs::write(&asked, vec![0; 1024]).unwrap();
    assert_eq!(watch.over(), None);
    assert!(dir.take_output(&asked, &asked).is_ok());
    std::fs::write(&asked, vec![0; 1025]).unwrap();
    assert_eq!(watch.over().map(|why| why.reason_code()), Some("unsupported"));
    assert_eq!(
        dir.take_output(&asked, &asked).unwrap_err().reason_code(),
        "unsupported"
    );

    let fake = fake(|config| {
        config.progress = 200;
        config.step = Duration::from_millis(50);
    });
    let pool = start(&fake, config());
    ready(&pool);
    let started = Instant::now();
    let outcome = pool.run(
        Duration::from_secs(5),
        &base(&scratch),
        |held| {
            let dir = JobDir::new(held.root, 1024)?.writing_at_most(8);
            std::fs::write(dir.output("part", "webm"), b"longer than eight").unwrap();
            let probe = moqui_media::proto::Probe {
                dirs: dir.dirs(),
                input: dir.output("input", "webm"),
            };
            Ok((dir, Command::Probe(probe)))
        },
        None,
    );
    assert_eq!(outcome.map(|_| ()).unwrap_err().reason_code(), "unsupported");
    assert!(started.elapsed() < Duration::from_secs(8), "ended while it ran");
    pool.close();
}

/// One user's jobs take half of the queue, and the rest of them wait outside it, so another's still find room; a wait that
/// ends there is answered busy.
#[test]
fn a_users_jobs_take_at_most_half_of_the_queue() {
    let scratch = Scratch::new("share");
    let fake = fake(|config| config.job = FakeJob::Hang);
    let pool = Arc::new(start(&fake, config()));
    ready(&pool);
    let mut asked = vec![ask_as(&pool, &scratch, "ann", 10_000)];
    wait_for("the first job runs", || pool.status().running == 1);
    for waiting in 1..=5 {
        asked.push(ask_as(&pool, &scratch, "ann", 10_000));
        wait_for("it waits", || pool.status().queued == waiting);
    }
    assert_eq!(ask_as(&pool, &scratch, "ann", 100).join().unwrap(), Err(JobError::Busy));
    // two of the four places are left, and the third of others is refused as the queue is full
    for (waiting, who) in [(6, "bob"), (7, "")] {
        asked.push(ask_as(&pool, &scratch, who, 10_000));
        wait_for("another's waits", || pool.status().queued == waiting);
    }
    assert_eq!(
        ask_as(&pool, &scratch, "cy", 10_000).join().unwrap(),
        Err(JobError::Busy)
    );
    pool.close();
    for job in asked {
        assert!(job.join().unwrap().is_err());
    }
}

/// One user's waits for a helper and for variants come to three quarters of the request workers together, and another's
/// wait beside them; those that ended are counted no more.
#[test]
fn a_users_waits_leave_places_of_the_requests_for_others() {
    let scratch = Scratch::new("places");
    let fake = fake(|config| config.job = FakeJob::Hang);
    let config = PoolConfig { queue: 32, ..config() };
    let waits = Arc::clone(&config.user_waits);
    let pool = Arc::new(start(&fake, config));
    ready(&pool);
    let mut asked = vec![ask_as(&pool, &scratch, "", 10_000)];
    wait_for("the first job runs", || pool.status().running == 1);
    let for_variants: Vec<_> = (0..4).map(|_| waits.take("ann").unwrap()).collect();
    for count in 5..=12 {
        asked.push(ask_as(&pool, &scratch, "ann", 10_000));
        wait_for("it waits", || waits.of("ann") == count);
    }
    let refused = ask_as(&pool, &scratch, "ann", 10_000);
    assert_eq!(refused.join().unwrap(), Err(JobError::Busy));
    asked.push(ask_as(&pool, &scratch, "bob", 10_000));
    wait_for("another's waits", || waits.of("bob") == 1);
    drop(for_variants);
    asked.push(ask_as(&pool, &scratch, "ann", 10_000));
    wait_for("a next one waits", || waits.of("ann") == 9);
    pool.close();
    for job in asked {
        assert!(job.join().unwrap().is_err());
    }
    assert_eq!((waits.of("ann"), waits.of("bob")), (0, 0));
}

/// Every job of one user who sends more at once than their share is done, and those of no user beside them.
#[test]
fn more_jobs_of_one_user_than_their_share_are_all_done() {
    let scratch = Scratch::new("many");
    let fake = fake(|config| {
        config.progress = 1;
        config.step = Duration::from_millis(10);
    });
    let pool = Arc::new(start(&fake, config()));
    ready(&pool);
    let mut asked: Vec<_> = (0..12)
        .map(|n| ask_as(&pool, &scratch, if n % 2 == 0 { "ann" } else { "" }, 30_000))
        .collect();
    for job in asked.drain(..) {
        assert_eq!(job.join().unwrap(), Ok(()));
    }
    assert_eq!((pool.status().queued, pool.status().failed), (0, 0));
    pool.close();
}

/// A request that waits for a helper lends its worker's place: the pool's only worker, and the next request runs.
#[test]
fn a_requests_wait_for_a_helper_lends_its_workers_place() {
    let scratch = Scratch::new("lent");
    let fake = fake(|config| config.job = FakeJob::Hang);
    let pool = Arc::new(start(&fake, config()));
    ready(&pool);
    let first = ask_as(&pool, &scratch, "ann", 10_000);
    wait_for("the first job runs", || pool.status().running == 1);
    let requests = moqui_core::service::RequestPool::idle();
    requests.start(1, 4).unwrap();
    let ctx = moqui_core::context::ExecutionContextFactory::test_context();
    let waits = {
        let (pool, base) = (Arc::clone(&pool), base(&scratch));
        let source = scratch.source("waits.webm");
        requests
            .try_submit(Arc::clone(ctx.factory()), move || {
                let jobs = Jobs {
                    who: Some("ann".to_string()),
                    queue_wait: Duration::from_secs(10),
                    ..jobs(&pool, &base)
                };
                Ok(jobs.probe(input_of(&source)).is_ok())
            })
            .unwrap()
    };
    wait_for("the request waits", || pool.status().queued == 1);
    let next = requests.try_submit(Arc::clone(ctx.factory()), || Ok(5)).unwrap();
    assert_eq!(next.recv_timeout(WAIT).unwrap().unwrap(), 5);
    assert_eq!(pool.status().queued, 1);
    pool.close();
    assert!(!waits.recv_timeout(WAIT).unwrap().unwrap());
    assert!(first.join().unwrap().is_err());
}

/// A probe for `who` on a thread of its own, which waits `wait_ms` for its turn.
fn ask_as(
    pool: &Arc<Pool>,
    scratch: &Scratch,
    who: &str,
    wait_ms: u64,
) -> std::thread::JoinHandle<Result<(), JobError>> {
    let (pool, base, who) = (Arc::clone(pool), base(scratch), who.to_string());
    // a file of its own: one written to again while a job reads it fails that job
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let source = scratch.source(&format!("{}.webm", NEXT.fetch_add(1, Ordering::SeqCst)));
    std::thread::spawn(move || {
        let jobs = Jobs {
            who: Some(who),
            queue_wait: Duration::from_millis(wait_ms),
            ..jobs(&pool, &base)
        };
        jobs.probe(input_of(&source)).map(|_| ())
    })
}

/// An administrator's preset may say the most it makes.
#[test]
fn an_admin_preset_may_name_the_most_it_makes() {
    let limits = super::settings::preset_limits(
        r#"<moqui-conf><media><preset name="lossless" container="matroska" max-output-mb="20000"/>
            <preset name="small" container="webm"/><preset name="none" container="webm" max-output-mb="0"/></media></moqui-conf>"#,
    );
    assert_eq!(
        limits.into_iter().collect::<Vec<_>>(),
        [("lossless".to_string(), 20_000 * 1024 * 1024)]
    );
}

#[test]
fn a_thumbnail_is_made_in_a_few_sizes() {
    let made: std::collections::BTreeSet<u32> = (0..=5000).map(super::thumbnail_side).collect();
    assert_eq!(made.into_iter().collect::<Vec<_>>(), super::THUMBNAIL_SIDES);
    assert_eq!((super::thumbnail_side(320), super::thumbnail_side(321)), (320, 480));
}

/// The pictures of a frames job come apart as the helper says, and one that is no JPEG is refused.
#[test]
fn the_frames_of_a_film_are_told_apart() {
    let scratch = Scratch::new("frames");
    let fake = fake(|config| config.write_outputs = true);
    let pool = start(&fake, config());
    ready(&pool);
    let base = base(&scratch);
    let source = scratch.source("clip.webm");
    let ask = |at| jobs(&pool, &base).frames(input_of(&source), &at, 160);
    let even = FramesAt::Even {
        count: 3,
        start_ms: Some(6000),
        end_ms: None,
    };
    let (looks, length) = ask(even).unwrap();
    assert_eq!(length, Some(12_000));
    let times: Vec<u64> = looks.iter().map(|look| look.at_ms).collect();
    assert_eq!(times, [7000, 9000, 11_000]);
    assert!(looks
        .iter()
        .all(|look| look.bytes == fake_picture(look.at_ms) && look.width == 160));
    let (looks, _) = ask(FramesAt::Times(vec![5, 11_999])).unwrap();
    assert_eq!(looks[1].bytes, fake_picture(11_999));
    assert_eq!(
        std::fs::read_dir(&base).unwrap().count(),
        0,
        "nothing is left of the jobs"
    );
    fake.configure(|config| config.write_outputs = false);
    assert!(ask(FramesAt::Times(vec![5])).is_err(), "no file");
}

/// The sound of a part comes as samples, and one longer than what was asked is refused.
#[test]
fn the_sound_of_a_part_is_held_to_its_length() {
    let scratch = Scratch::new("sound");
    let fake = fake(|config| config.write_outputs = true);
    let pool = start(&fake, config());
    ready(&pool);
    let base = base(&scratch);
    let source = scratch.source("clip.webm");
    let samples = jobs(&pool, &base).sound(input_of(&source), 1000, 2000).unwrap();
    assert!(!samples.is_empty() && samples.len().is_multiple_of(2));
    assert_eq!(
        std::fs::read_dir(&base).unwrap().count(),
        0,
        "nothing is left of the job"
    );
    fake.configure(|config| config.write_outputs = false);
    assert!(jobs(&pool, &base).sound(input_of(&source), 0, 1000).is_err(), "no file");
}

#[test]
fn an_output_outside_the_work_directory_is_refused() {
    let scratch = Scratch::new("output");
    let dir = JobDir::new(&base(&scratch), 1024).unwrap();
    let asked = dir.output("thumbnail", "webp");
    std::fs::write(&asked, b"picture").unwrap();
    assert!(dir.take_output(&asked, &asked).is_ok());
    // another path than the one asked for, one outside the work directory, and a link out of it
    let outside = scratch.source("secret.txt");
    let outside = outside.to_string_lossy();
    assert!(dir.take_output(&outside, &asked).is_err());
    assert!(dir.take_output(&outside, &outside).is_err());
    #[cfg(unix)]
    {
        let link = dir.output("link", "webp");
        std::os::unix::fs::symlink(outside.as_ref(), &link).unwrap();
        assert!(matches!(dir.take_output(&link, &link), Err(JobError::Refused(why)) if why.contains("plain file")));
    }
    let root = dir.root().to_path_buf();
    drop(dir);
    assert!(!root.exists(), "the job's directory is removed");
    // the helper naming another output in its answer: refused, the file never stored
    let fake = fake(|config| config.job = FakeJob::Hang);
    let pool = Arc::new(start(&fake, config()));
    ready(&pool);
    let job = {
        let (pool, base) = (Arc::clone(&pool), base(&scratch));
        let source = scratch.source("clip.webm");
        std::thread::spawn(move || {
            let mut stored = false;
            let made =
                jobs(&pool, &base).thumbnail(input_of(&source), FrameAt::TimeMs(0), 320, ImageFormat::Webp, |_, _| {
                    stored = true;
                    Ok(())
                });
            (made, stored)
        })
    };
    wait_for("the thumbnail asked for", || {
        fake.requests()
            .iter()
            .any(|request| matches!(request.command, Command::Thumbnail(_)))
    });
    let request = fake
        .requests()
        .into_iter()
        .find(|request| matches!(request.command, Command::Thumbnail(_)))
        .unwrap();
    assert!(fake.emit(&FromHelper::Thumbnailed(Thumbnailed {
        job: request.job,
        output: outside.to_string(),
        width: 1,
        height: 1,
        at_ms: 0,
        bytes: 1,
    })));
    let (made, stored) = job.join().unwrap();
    assert!(matches!(made, Err(JobError::Refused(why)) if why.contains("not the file asked for")));
    assert!(!stored);
    assert_eq!(scratch.jobs_left(), 0);
}

/// Runs a thumbnail asked for as `format` on a fake that hangs, answering it with `bytes` written at the output asked
/// for: the extension it was stored under.
fn thumbnail_answered_with(scratch: &Scratch, format: ImageFormat, bytes: &'static [u8]) -> Result<String, JobError> {
    let fake = fake(|config| config.job = FakeJob::Hang);
    let pool = Arc::new(start(&fake, config()));
    ready(&pool);
    let job = {
        let (pool, base) = (Arc::clone(&pool), base(scratch));
        let source = scratch.source("clip.webm");
        std::thread::spawn(move || {
            let mut stored = None;
            let made =
                jobs(&pool, &base).thumbnail(input_of(&source), FrameAt::TimeMs(0), 320, format, |_, extension| {
                    stored = Some(extension.to_string());
                    Ok(())
                });
            made.map(|(_, extension)| {
                assert_eq!(stored.as_deref(), Some(extension.as_str()));
                extension
            })
        })
    };
    wait_for("the thumbnail asked for", || {
        fake.requests()
            .iter()
            .any(|request| matches!(request.command, Command::Thumbnail(_)))
    });
    let request = fake
        .requests()
        .into_iter()
        .find(|request| matches!(request.command, Command::Thumbnail(_)))
        .unwrap();
    let Command::Thumbnail(thumbnail) = &request.command else {
        unreachable!()
    };
    std::fs::write(&thumbnail.output, bytes).unwrap();
    assert!(fake.emit(&FromHelper::Thumbnailed(Thumbnailed {
        job: request.job,
        output: thumbnail.output.clone(),
        width: 1,
        height: 1,
        at_ms: 0,
        bytes: bytes.len() as u64,
    })));
    job.join().unwrap()
}

#[test]
fn an_output_is_named_by_what_the_helper_made_not_by_what_was_asked() {
    let scratch = Scratch::new("kind");
    // a PNG asked of a helper that makes JPEG pictures is kept as the JPEG it is
    assert_eq!(
        thumbnail_answered_with(&scratch, ImageFormat::Png, &[0xff, 0xd8, 0xff, 0xe0, 0, 0x10]).unwrap(),
        "jpg"
    );
    assert_eq!(
        thumbnail_answered_with(&scratch, ImageFormat::Jpeg, b"\x89PNG\r\n\x1a\n").unwrap(),
        "png"
    );
    // bytes that are no picture are refused, never stored
    assert!(matches!(
        thumbnail_answered_with(&scratch, ImageFormat::Jpeg, b"not a picture"),
        Err(JobError::Refused(_))
    ));
    // a transcode's file is named by the container the helper reports (the fake's is webm), even asked for as a poster
    let fake = fake(|_| {});
    let pool = start(&fake, config());
    ready(&pool);
    let (encoded, extension) = jobs(&pool, &base(&scratch))
        .transcode(
            input_of(&scratch.source("clip.mov")),
            Preset::Poster,
            TranscodeParams::default(),
            "jpg",
            |_, _| Ok(()),
        )
        .unwrap();
    assert_eq!((encoded.container.as_str(), extension.as_str()), ("webm", "webm"));
    assert_eq!(super::jobs::content_type_of("jpg"), "image/jpeg");
    assert_eq!(super::jobs::extension_of_container("jpeg"), Some("jpg"));
    assert_eq!(scratch.jobs_left(), 0);
}

/// A helper of before the windows is given a copy, at most `media@max-input-mb`.
#[test]
fn a_copied_source_is_bounded_and_its_job_directory_removed() {
    let scratch = Scratch::new("spool");
    let fake = fake(|config| config.protocol = 2);
    let pool = start(&fake, config());
    ready(&pool);
    let jobs_base = base(&scratch);
    let jobs = Jobs {
        max_input: 8,
        ..jobs(&pool, &jobs_base)
    };
    let input = |bytes: &[u8]| SourceInput {
        source: Arc::new(MemorySource::new(bytes.to_vec())),
        extension: "MOV?".to_string(),
    };
    let error = jobs.probe(input(b"012345678")).unwrap_err();
    assert!(
        matches!(&error, JobError::Refused(why) if why.contains("max-input-mb")),
        "{error:?}"
    );
    assert_eq!(scratch.jobs_left(), 0);
    jobs.probe(input(b"01234567")).unwrap();
    let probe = fake
        .requests()
        .into_iter()
        .find_map(|request| match request.command {
            Command::Probe(probe) => Some(probe),
            _ => None,
        })
        .unwrap();
    assert!(probe.input.ends_with("/in/input.mov"), "{}", probe.input);
    assert_eq!(probe.dirs.windowed, None);
    assert_eq!(scratch.jobs_left(), 0);
}

/// Variants kept in a directory, by their location's path.
struct DirStore {
    dir: PathBuf,
    puts: AtomicU32,
}

impl DirStore {
    fn path(&self, location: &str) -> PathBuf {
        self.dir.join(location.trim_start_matches("test://"))
    }
}

impl VariantStore for DirStore {
    fn exists(&self, location: &str) -> Result<bool, JobError> {
        Ok(self.path(location).is_file())
    }

    fn put(&self, location: &str, file: &Path) -> Result<(), JobError> {
        let path = self.path(location);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::copy(file, path).map_err(|error| JobError::Failed(error.to_string()))?;
        self.puts.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn read(&self, location: &str) -> Result<Option<Vec<u8>>, JobError> {
        Ok(std::fs::read(self.path(location)).ok())
    }
}

#[test]
fn peaks_are_made_once_for_a_version_and_its_count_then_kept() {
    let scratch = Scratch::new("peaks");
    let fake = fake(|_| {});
    let pool = start(&fake, config());
    ready(&pool);
    let store = DirStore {
        dir: scratch.path().join("variants"),
        puts: AtomicU32::new(0),
    };
    let variants = Variants::default();
    let source = scratch.source("voicemail.ogg");
    let version = SourceVersion {
        location: "dbresource://voicemail/1.ogg".to_string(),
        version: Some("1".to_string()),
        size: Some(16),
        modified: Some(1),
    };
    let waveforms = || {
        fake.requests()
            .iter()
            .filter(|request| matches!(request.command, Command::Waveform(_)))
            .count()
    };
    let peaks = |count: u32| {
        let base = variant_base(
            "test://variants/",
            &variant_key(b"key", &version, &format!("peaks\n{count}")),
        );
        let local = scratch.path().join(format!("peaks-{count}.json"));
        super::variant::peaks_cached(&variants, &base, &store, &local, WAIT, || {
            jobs(&pool, &self::base(&scratch)).waveform(input_of(&source), count)
        })
        .unwrap()
    };
    // the fake's six peaks repeated to the count, its 12-second duration
    let (first, duration, made) = peaks(16);
    assert!(made);
    assert_eq!((first.len(), duration), (16, 12_000));
    assert_eq!(&first[..6], &[0, 64, 128, 255, 128, 64]);
    let (again, duration, made) = peaks(16);
    assert!(!made, "kept");
    assert_eq!((again, duration), (first, 12_000));
    assert_eq!(waveforms(), 1, "made once");
    let Command::Waveform(asked) = &fake
        .requests()
        .into_iter()
        .find(|request| matches!(request.command, Command::Waveform(_)))
        .unwrap()
        .command
    else {
        unreachable!()
    };
    assert_eq!(asked.peaks, 16);
    // another count is another set of peaks
    let (more, _, made) = peaks(32);
    assert!(made && more.len() == 32);
    assert_eq!(waveforms(), 2);
    assert_eq!(scratch.jobs_left(), 0);
    assert!(
        !scratch.path().join("peaks-16.json").exists(),
        "the local copy is removed"
    );
    assert_eq!(
        super::variant::parse_peaks(b"{\"peaks\":[1,300]}"),
        None,
        "a peak is 0 to 255"
    );
}

#[test]
fn a_variant_is_made_once_for_a_version_and_a_new_version_gets_a_new_one() {
    let scratch = Scratch::new("variant");
    let fake = fake(|_| {});
    let pool = start(&fake, config());
    ready(&pool);
    let store = DirStore {
        dir: scratch.path().join("variants"),
        puts: AtomicU32::new(0),
    };
    let variants = Variants::default();
    let source = scratch.source("clip.mov");
    let make = |version: &str| {
        let version = SourceVersion {
            location: "dbresource://drive/clip.mov".to_string(),
            version: Some(version.to_string()),
            size: Some(16),
            modified: Some(1),
        };
        let base = variant_base(
            "test://variants/",
            &variant_key(b"key", &version, "variant\nweb-video\n{}"),
        );
        let made = variants.get_or_make(&base, &["webm", "mp4"], &store, WAIT, || {
            jobs(&pool, &self::base(&scratch))
                .transcode(
                    input_of(&source),
                    Preset::WebVideo,
                    TranscodeParams::default(),
                    "webm",
                    |file, extension| store.put(&format!("{base}.{extension}"), file),
                )
                .map(|(_, extension)| extension)
        });
        made.unwrap()
    };
    let (made, first) = make("v1");
    assert_eq!(made, Got::Made);
    assert!(
        first.starts_with("test://variants/") && first.ends_with(".webm"),
        "{first}"
    );
    assert_eq!(std::fs::read(store.path(&first)).unwrap(), b"fake media output");
    let (made, again) = make("v1");
    assert_eq!((again.as_str(), made), (first.as_str(), Got::Kept));
    assert_eq!(transcodes(&fake), 1, "made once");
    let (made, newer) = make("v2");
    assert_ne!(newer, first);
    assert_eq!(made, Got::Made);
    assert_eq!(transcodes(&fake), 2);
    assert_eq!(scratch.jobs_left(), 0);
    // two requests for one variant at once share its job
    let shared = Variants::default();
    let calls = AtomicU32::new(0);
    let outcomes = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                let made = shared.get_or_make("test://variants/once", &["webm"], &store, WAIT, || {
                    calls.fetch_add(1, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(200));
                    std::fs::create_dir_all(store.dir.join("variants")).unwrap();
                    std::fs::write(store.path("test://variants/once.webm"), b"made").unwrap();
                    Ok("webm".to_string())
                });
                outcomes.lock().unwrap().push(made.unwrap());
            });
        }
    });
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let mut outcomes = outcomes.into_inner().unwrap();
    outcomes.sort_by_key(|made| format!("{made:?}"));
    let once = "test://variants/once.webm".to_string();
    assert!(
        outcomes == vec![(Got::Made, once.clone()), (Got::Shared, once.clone())]
            || outcomes == vec![(Got::Kept, once.clone()), (Got::Made, once)],
        "{outcomes:?}"
    );
    // a failure is answered to each and nothing is kept, so the next request tries again
    let failed = shared.get_or_make("test://variants/fails", &["webm"], &store, WAIT, || {
        Err(JobError::Failed("no".to_string()))
    });
    assert_eq!(failed, Err(JobError::Failed("no".to_string())));
    assert_eq!(
        shared.get_or_make("test://variants/fails", &["webm"], &store, WAIT, || Ok(
            "webm".to_string()
        )),
        Ok((Got::Made, "test://variants/fails.webm".to_string()))
    );
}

/// A request waits for a variant that another makes as long as its turn says, and so many of one user's at once; the next
/// of theirs is busy, and another user's waits.
#[test]
fn the_waits_for_a_variant_are_limited_by_time_and_by_user() {
    let scratch = Scratch::new("variant-waits");
    let store = DirStore {
        dir: scratch.path().join("variants"),
        puts: AtomicU32::new(0),
    };
    let variants = Variants::default();
    let base = "test://variants/long";
    let ask = |who: &str, wait: Duration| {
        let turn = Turn {
            wait,
            who: Some(who.to_string()),
        };
        variants.get_or_make(base, &["webm"], &store, turn, || panic!("it is being made"))
    };
    let (finish, finished) = std::sync::mpsc::channel::<()>();
    let (variants, store, ask) = (&variants, &store, &ask);
    std::thread::scope(|scope| {
        scope.spawn(move || {
            let made = variants.get_or_make(base, &["webm"], store, WAIT, || {
                let _ = finished.recv();
                Ok("webm".to_string())
            });
            assert_eq!(made.unwrap().0, Got::Made);
        });
        let until = |what: &dyn Fn() -> bool| {
            let most = Instant::now() + WAIT;
            while !what() && Instant::now() < most {
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(what());
        };
        until(&|| variants.making(base));
        assert_eq!(ask("one", Duration::from_millis(20)), Err(JobError::Busy));
        assert_eq!(variants.user_waits.of("one"), 0);
        let wait = |who: &'static str| scope.spawn(move || ask(who, Duration::from_secs(60)).map(|(got, _)| got));
        let mut waits: Vec<_> = (0..12).map(|_| wait("one")).collect();
        until(&|| variants.user_waits.of("one") == 12);
        assert_eq!(ask("one", WAIT), Err(JobError::Busy));
        waits.push(wait("two"));
        until(&|| variants.user_waits.of("two") == 1);
        finish.send(()).unwrap();
        for wait in waits {
            assert_eq!(wait.join().unwrap(), Ok(Got::Shared));
        }
    });
    assert_eq!(variants.user_waits.of("one"), 0);
}

#[test]
fn a_variant_is_stored_whole_or_not_at_all() {
    let scratch = Scratch::new("whole");
    let dir = scratch.path().to_path_buf();
    let target = dir.join("ab").join("variant.webm");
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    let location = target.to_string_lossy().into_owned();
    let exists = |location: &str| Path::new(location).is_file();
    let rename = |from: &str, to: &str| std::fs::rename(from, to).map_err(|error| JobError::Failed(error.to_string()));
    let delete = |part: &str| {
        let _ = std::fs::remove_file(part);
    };
    // a write that stops half way leaves nothing a reader takes for the variant, and no temporary name
    let failed = super::variant::put_whole(
        &location,
        |part| {
            assert!(part.contains(".part-") && part.starts_with(&location));
            std::fs::write(part, b"half").unwrap();
            assert!(!exists(&location), "nothing at the variant's name while it is written");
            Err(JobError::Failed("the disk filled".to_string()))
        },
        rename,
        delete,
        exists,
    );
    assert!(failed.is_err());
    assert!(!target.exists());
    assert_eq!(std::fs::read_dir(target.parent().unwrap()).unwrap().count(), 0);
    // a whole write is renamed into place
    super::variant::put_whole(
        &location,
        |part| std::fs::write(part, b"whole").map_err(|error| JobError::Failed(error.to_string())),
        rename,
        delete,
        exists,
    )
    .unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), b"whole");
    assert_eq!(std::fs::read_dir(target.parent().unwrap()).unwrap().count(), 1);
}

/// A copy that is kept by what is in it is found wherever the file is, by an equal one too; one that has another tag than the
/// caller knows is named by its place, and what a job opened is compared with the quick tag.
#[cfg(unix)]
#[test]
fn a_known_content_has_one_name_wherever_it_is() {
    use super::resources::{source_of_version, source_version};
    use super::{KnownContent, MediaSource};
    use moqui_core::context::ExecutionContextFactory;
    use moqui_core::resource::source::quick_tag;
    let scratch = Scratch::new("content");
    let context = ExecutionContextFactory::test_context_with_conf(&format!(
        r#"<moqui-conf><resource-facade><disk-root name="box" path="{}"/></resource-facade></moqui-conf>"#,
        scratch.path().display()
    ));
    let factory = context.factory();
    let resources = factory.resource();
    moqui_core::resource::disk::install(factory).unwrap();
    for (name, text) in [
        ("lake.mov", "the lake"),
        ("copy.mov", "the lake"),
        ("hill.mov", "the hill"),
    ] {
        std::fs::write(scratch.path().join(name), text).unwrap();
    }
    let known = |name: &str, content: &str| {
        let location = format!("disk://box/{name}");
        MediaSource {
            content: Some(KnownContent {
                name: content.to_string(),
                tag: resources.content_address(&location).unwrap().unwrap().tag,
                quick_tag: Some(quick_tag(&MemorySource::new(content.as_bytes().to_vec())).unwrap()),
            }),
            location,
            ..MediaSource::default()
        }
    };
    let (lake, copy) = (known("lake.mov", "the lake"), known("copy.mov", "the lake"));
    let version = source_version(factory, &lake).unwrap();
    assert!(version.is_by_content() && source_of_version(factory, &lake, &version).is_ok());
    assert_eq!(source_version(factory, &copy).unwrap(), version);
    assert_ne!(
        source_version(factory, &known("hill.mov", "the hill")).unwrap(),
        version
    );
    // what is there is not what it is taken for, though its tag does not say so
    let taken_for_lake = known("hill.mov", "the lake");
    let version = source_version(factory, &taken_for_lake).unwrap();
    assert!(source_of_version(factory, &taken_for_lake, &version).is_err());
    std::fs::write(scratch.path().join("lake.mov"), "another lake").unwrap();
    let version = source_version(factory, &lake).unwrap();
    assert_eq!(version.location, lake.location);
}

#[test]
fn a_variants_name_is_keyed_and_a_callers_message_carries_no_detail() {
    let version = SourceVersion {
        location: "dbresource://drive/clip.mov".to_string(),
        version: Some("3".to_string()),
        size: Some(16),
        modified: Some(1),
    };
    let key = variant_key(b"one", &version, "variant\nweb-video\n{}");
    assert_eq!(key.len(), 40);
    assert_eq!(key, variant_key(b"one", &version, "variant\nweb-video\n{}"));
    assert_ne!(
        key,
        variant_key(b"two", &version, "variant\nweb-video\n{}"),
        "another key, another name"
    );
    let unkeyed: String = {
        use sha2::Digest;
        let digest = sha2::Sha256::digest(b"dbresource://drive/clip.mov\n3\n16\n1\nvariant\nweb-video\n{}\n");
        digest.iter().take(20).map(|byte| format!("{byte:02x}")).collect()
    };
    assert_ne!(key, unkeyed, "not a plain hash anyone can work out");
    let detailed = JobError::NotAvailable(
        "needs moqui-gpl-helper installed: /opt/secret/moqui-gpl-helper was not found".to_string(),
    );
    assert!(!detailed.caller_message().contains('/'));
    let helper = JobError::Helper {
        code: "bad_input".to_string(),
        message: "could not open /srv/runtime/tmp/media/w1/job-1-1/in/input.mov".to_string(),
    };
    assert_eq!(helper.caller_message(), "The file is not media this server can read");
}

#[test]
fn the_settings_take_their_defaults_and_bounds() {
    let defaults = MediaSettings::read(|_| String::new());
    assert!(defaults.enabled);
    assert!(!defaults.require_sandbox);
    assert_eq!((defaults.workers, defaults.queue, defaults.threads), (2, 32, 0));
    assert_eq!(defaults.job_timeout, Duration::from_secs(1800));
    assert_eq!((defaults.memory_limit_mb, defaults.max_input_mb), (4096, 4096));
    assert!(defaults.hwaccel.is_empty());
    assert_eq!(defaults.variant_location, "runtime://tmp/media-variant");
    assert_eq!(defaults.variant_days, 30);
    assert_eq!(
        (defaults.films_at_once(), defaults.conversion_idle),
        (1, Duration::from_secs(600))
    );
    let set = |name: &str| {
        match name {
            "enabled" => "false",
            "require-sandbox" => "true",
            "workers" => "0",
            "hwaccel" => "VAAPI, cuda",
            "web-format" => "mp4",
            "variant-location" => "dbresource://media/variant/",
            "job-timeout-seconds" => "not a number",
            _ => "",
        }
        .to_string()
    };
    let read = MediaSettings::read(set);
    assert!(!read.enabled && read.require_sandbox);
    assert_eq!(read.workers, 1);
    assert_eq!(read.hwaccel, vec!["vaapi".to_string(), "cuda".to_string()]);
    assert_eq!(read.web_format, moqui_media::proto::WebFormat::Mp4);
    assert_eq!(read.variant_location, "dbresource://media/variant");
    assert_eq!(read.job_timeout, Duration::from_secs(1800));
    assert_eq!(
        MediaSettings::read(|name| if name == "hwaccel" {
            "auto".into()
        } else {
            String::new()
        })
        .hwaccel
        .len(),
        3
    );
}

/// The built helper, opt in (plans/archive/Media.md §4): `MOQUI_GPL_HELPER=<moqui-gpl-helper built with --features media> cargo
/// test -p moqui-host --lib media::tests::a_real_helper -- --ignored`. A second of tone as WAV is probed, and a
/// thumbnail made of `MOQUI_MEDIA_FIXTURE` (a small video, such as the helper repository's
/// `tests/fixtures/media/clip.webm`), else of a one-frame PNG this test writes.
#[test]
#[ignore = "needs the built moqui-gpl-helper with media (MOQUI_GPL_HELPER=<path>)"]
fn a_real_helper_probes_and_thumbnails() {
    let program = std::env::var("MOQUI_GPL_HELPER").expect("MOQUI_GPL_HELPER names the built moqui-gpl-helper");
    let scratch = Scratch::new("real");
    let mut config = config();
    config.job_timeout = Duration::from_secs(60);
    config.root_base = Some(base(&scratch));
    config.watch_memory = super::memory::watched_here();
    let pool = start_with(
        Arc::new(CommandSpawn {
            program,
            env: Vec::new(),
        }),
        config,
        Arc::new(super::memory::SystemMemory::new()),
    );
    assert_eq!(
        pool.settle(Duration::from_secs(20)),
        Availability::Ready,
        "{:?}",
        pool.status().reason
    );
    let hello = pool.hello().unwrap();
    assert!(!hello.ffmpeg.is_empty() && hello.encodes("libvpx-vp9"), "{hello:?}");
    let sources = scratch.path().join("sources");
    std::fs::create_dir_all(&sources).unwrap();
    let wav = sources.join("tone.wav");
    std::fs::write(&wav, tone_wav()).unwrap();
    let info = jobs(&pool, &base(&scratch)).probe(input_of(&wav)).unwrap();
    assert_eq!(
        info.streams.first().map(|stream| stream.codec.as_str()),
        Some("pcm_s16le")
    );
    assert!(
        info.duration_ms.is_some_and(|ms| (900..=1100).contains(&ms)),
        "{info:?}"
    );
    let video = std::env::var("MOQUI_MEDIA_FIXTURE")
        .ok()
        .filter(|fixture| !fixture.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let png = sources.join("frame.png");
            std::fs::write(&png, frame_png()).unwrap();
            png
        });
    let stored = Mutex::new(None);
    let made = jobs(&pool, &base(&scratch))
        .thumbnail(
            input_of(&video),
            FrameAt::BestOfMs(2000),
            32,
            ImageFormat::Jpeg,
            |file, _| {
                *stored.lock().unwrap() = Some(std::fs::read(file).unwrap());
                Ok(())
            },
        )
        .unwrap_or_else(|error| panic!("{error} (MOQUI_MEDIA_FIXTURE names a small video of another format)"));
    let (made, extension) = made;
    assert_eq!(extension, "jpg");
    assert!(made.width > 0 && made.width <= 32 && made.height <= 32, "{made:?}");
    let bytes = stored.into_inner().unwrap().unwrap();
    assert_eq!(&bytes[..2], [0xff, 0xd8], "a JPEG");
    let first = FramesAt::Times(vec![0]);
    let (looks, _) = jobs(&pool, &base(&scratch))
        .frames(input_of(&video), &first, 32)
        .unwrap();
    assert_eq!((looks.len(), looks[0].at_ms), (1, 0));
    assert_eq!(scratch.jobs_left(), 0);
}

/// A 64×48 gradient as a PNG: one frame the helper reads with its `image_png_pipe` demuxer and `png` decoder.
fn frame_png() -> Vec<u8> {
    let picture = image::RgbImage::from_fn(64, 48, |x, y| {
        let level = u8::try_from((x + y) * 255 / 112).unwrap_or(255);
        image::Rgb([level, 128, 255 - level])
    });
    let mut bytes = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    bytes.into_inner()
}

fn tone_wav() -> Vec<u8> {
    let rate = 16_000u32;
    let samples: Vec<i16> = (0..rate)
        .map(|n| ((f64::from(n) * 440.0 * std::f64::consts::TAU / f64::from(rate)).sin() * 8000.0) as i16)
        .collect();
    let data = samples.len() as u32 * 2;
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&rate.to_le_bytes());
    wav.extend_from_slice(&(rate * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data.to_le_bytes());
    for sample in samples {
        wav.extend_from_slice(&sample.to_le_bytes());
    }
    wav
}

#[test]
fn a_compose_is_cancelled_by_its_caller_at_its_next_progress_and_a_manifest_is_read() {
    let scratch = Scratch::new("compose-cancel");
    let fake = fake(|config| {
        config.progress = 200;
        config.step = Duration::from_millis(20);
    });
    let pool = start(&fake, config());
    ready(&pool);
    let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let heard = Arc::clone(&cancel);
    // the caller cancels once it hears the first progress
    let progress: super::pool::ProgressFn = Arc::new(move |_| heard.store(true, Ordering::SeqCst));
    let started = Instant::now();
    let outcome = pool.run_cancellable(
        Duration::from_secs(5),
        &base(&scratch),
        |held| {
            let dir = JobDir::new(held.root, 1024)?;
            let compose = moqui_media::proto::Compose {
                dirs: dir.dirs(),
                periods: vec![moqui_media::proto::Period {
                    duration_ms: 1000,
                    layout: moqui_media::proto::Layout::Grid,
                    segments: Vec::new(),
                }],
                audio: None,
                width: 640,
                height: 360,
                frame_rate: None,
                periods_file: None,
                preset: Preset::WebVideo,
                params: TranscodeParams::default(),
                output: dir.output("recording", "webm"),
            };
            Ok((dir, Command::Compose(compose)))
        },
        Some(progress),
        Some(Arc::clone(&cancel)),
        None,
    );
    assert!(
        matches!(&outcome, Err(JobError::Helper { code, .. }) if code == "cancelled"),
        "{:?}",
        outcome.map(|_| ())
    );
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "cancelled at a progress line, not at the job's end"
    );
    assert!(fake
        .requests()
        .iter()
        .any(|request| matches!(request.command, Command::Cancel)));
    // a job cancelled before it starts is not sent
    let sent = fake.requests().len();
    let early = pool.run_cancellable(
        Duration::from_secs(5),
        &base(&scratch),
        |held| Ok((JobDir::new(held.root, 1024)?, Command::Shutdown)),
        None,
        Some(Arc::new(std::sync::atomic::AtomicBool::new(true))),
        None,
    );
    assert!(matches!(early, Err(JobError::Helper { code, .. }) if code == "cancelled"));
    assert_eq!(fake.requests().len(), sent);
    pool.close();

    // the manifest compose#Recording takes, as CallRecordings.js writes it
    let (periods, people) = super::services::recording_manifest(
        r#"{"periods": [{"segments": [
            {"location": "dbresource://r/1.webm", "kind": "camera", "name": "Ann", "participant": "p1", "startOffsetMs": 250, "durationMs": 5000},
            {"location": "dbresource://r/2.ogg", "kind": "mix", "name": "Everyone", "participant": null, "startOffsetMs": 0, "durationMs": 5250}]},
            {"segments": []}],
            "people": {"p1": {"name": "Ann Lee", "avatar": "iVBORw0KGgo="}, "p2": {"name": "Bob", "avatar": "not base64!"}}}"#,
    )
    .unwrap();
    assert_eq!(periods.len(), 2);
    assert_eq!(periods[0].parts[0].kind, super::PartKind::Camera);
    assert_eq!(periods[0].parts[0].start_offset_ms, 250);
    assert_eq!(periods[0].parts[0].participant.as_deref(), Some("p1"));
    assert_eq!(periods[0].parts[1].kind, super::PartKind::Mix);
    assert_eq!(periods[0].parts[1].participant, None);
    assert_eq!(people["p1"].avatar.as_deref(), Some(&b"\x89PNG\r\n\x1a\n"[..]));
    assert_eq!(people["p2"].avatar, None);
    assert!(super::services::recording_manifest("not json").is_err());
    assert!(super::services::recording_manifest(
        r#"{"periods": [{"segments": [{"location": "x", "kind": "hologram"}]}]}"#
    )
    .is_err());
}

#[test]
fn a_job_waiting_for_a_helper_leaves_the_queue_when_cancelled_and_a_callers_time_limit_holds() {
    let scratch = Scratch::new("queue-cancel");
    let fake = fake(|config| config.job = FakeJob::Hang);
    let pool = Arc::new(start(&fake, config()));
    ready(&pool);
    // the one helper held by a job that hangs
    let first = {
        let (pool, base) = (Arc::clone(&pool), base(&scratch));
        let source = scratch.source("one.webm");
        std::thread::spawn(move || jobs(&pool, &base).probe(input_of(&source)).map(|_| ()))
    };
    wait_for("the first job runs", || pool.status().running == 1);
    let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let waiting = {
        let (pool, base, cancel) = (Arc::clone(&pool), base(&scratch), Arc::clone(&cancel));
        std::thread::spawn(move || {
            pool.run_cancellable(
                Duration::from_secs(5),
                &base,
                |held| Ok((JobDir::new(held.root, 1024)?, Command::Shutdown)),
                None,
                Some(cancel),
                None,
            )
            .map(|_| ())
        })
    };
    wait_for("the second waits", || pool.status().queued == 1);
    let started = Instant::now();
    cancel.store(true, Ordering::SeqCst);
    let outcome = waiting.join().unwrap();
    assert!(
        matches!(&outcome, Err(JobError::Helper { code, .. }) if code == "cancelled"),
        "{outcome:?}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "left the queue at once, not at its wait's end"
    );
    pool.close();
    assert!(first.join().unwrap().is_err());

    // a caller's time limit in place of the pool's (10 s here)
    let pool = start(&fake, config());
    ready(&pool);
    let started = Instant::now();
    let outcome = pool.run_cancellable(
        Duration::from_secs(5),
        &base(&scratch),
        |held| {
            let dir = JobDir::new(held.root, 1024)?;
            let probe = moqui_media::proto::Probe {
                dirs: dir.dirs(),
                input: dir.output("input", "webm"),
            };
            Ok((dir, Command::Probe(probe)))
        },
        None,
        None,
        Some(Duration::from_millis(300)),
    );
    assert!(
        matches!(&outcome, Err(JobError::Timeout(_))),
        "{:?}",
        outcome.map(|_| ())
    );
    assert!(started.elapsed() < Duration::from_secs(5));
    pool.close();
}

/// What a source's makers keep (a probe, a poster, a variant in its web format, peaks, a failure mark) is all named by
/// `kept_locations` and taken away by `forget`'s removal, a link removed and never followed, and another source's kept
/// files stay (plans/archive/Media.md §2.5 "Chat": a chat file's derived files leave nothing in the media cache).
#[test]
fn forgetting_a_source_takes_away_what_was_kept_of_it_and_nothing_else() {
    use super::{
        kept_locations, peaks_what, remove_kept_file, thumbnail_what, transcode_params, variant_what, Made, MediaParams,
    };
    use moqui_media::proto::{Preset, WebFormat};
    let scratch = Scratch::new("forget");
    let root = scratch.path().join("variants").to_string_lossy().into_owned();
    let key = b"key".to_vec();
    let version = |location: &str| SourceVersion {
        location: location.to_string(),
        version: None,
        size: Some(16),
        modified: Some(1),
    };
    let (mine, other) = (
        version("dbresource://chat/R1/A1/clip.3gp"),
        version("dbresource://chat/R1/A2/clip.3gp"),
    );
    let named = |source: &SourceVersion, what: &str, extension: &str| {
        format!("{}.{extension}", variant_base(&root, &variant_key(&key, source, what)))
    };
    let mut web = transcode_params(&MediaParams::default());
    web.web_format = Some(WebFormat::Webm);
    let kept = [
        super::probe_cache::location(&root, &key, &mine),
        named(&mine, &thumbnail_what(640, None, "jpg"), "jpg"),
        named(&mine, &variant_what(&Preset::WebVideo, &web), "webm"),
        named(&mine, &variant_what(&Preset::WebAudio, &web), "mp3"),
        named(&mine, &peaks_what(64), "json"),
        super::probe_cache::mark_location(&root, &key, &mine, &variant_what(&Preset::WebVideo, &web)),
    ];
    let outside = scratch.path().join("outside.txt");
    std::fs::write(&outside, b"not the cache's").unwrap();
    for (index, location) in kept.iter().enumerate() {
        std::fs::create_dir_all(Path::new(location).parent().unwrap()).unwrap();
        if index == 1 {
            // a link where a poster would be: the link goes, what it points at stays
            #[cfg(unix)]
            std::os::unix::fs::symlink(&outside, location).unwrap();
            #[cfg(not(unix))]
            std::fs::write(location, b"kept").unwrap();
        } else {
            std::fs::write(location, b"kept").unwrap();
        }
    }
    let others = named(&other, &thumbnail_what(640, None, "jpg"), "jpg");
    std::fs::create_dir_all(Path::new(&others).parent().unwrap()).unwrap();
    std::fs::write(&others, b"another file's poster").unwrap();

    let params = MediaParams::default();
    let made = [
        Made::Probe,
        Made::Thumbnail {
            side: 640,
            format: "jpeg",
        },
        Made::Variant {
            preset: "web-audio",
            params: &params,
        },
        Made::Variant {
            preset: "web-video",
            params: &params,
        },
        Made::Peaks { count: 64 },
    ];
    let locations: Vec<String> = made
        .iter()
        .flat_map(|item| kept_locations(&root, &key, &mine, item))
        .collect();
    for location in &kept {
        assert!(locations.contains(location), "{location} is not named");
    }
    let removed = locations
        .iter()
        .filter(|location| remove_kept_file(Path::new(location)))
        .count();
    assert_eq!(removed, kept.len());
    for location in &kept {
        assert!(std::fs::symlink_metadata(location).is_err(), "{location} is left");
    }
    assert!(outside.exists(), "a link is never followed");
    assert!(Path::new(&others).exists(), "another source's poster stays");
}
