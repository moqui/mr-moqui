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

//! The probe cache and the failure marks: a probe on the fake helper kept and answered again with no job, one probe
//! for requests at once, a file the helper cannot read marked and answered so again for a while, the names a listing
//! computes the same as those a probe writes, and both swept as variants are.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

use moqui_helper::process::Backoff;
use moqui_lib::object::{Value, ValueMap};
use moqui_media::fake::{FakeJob, FakeMedia, FakeMediaConfig};
use moqui_media::proto::{ClientHello, Command, ErrorCode};

use super::super::expire::variant_name;
use super::super::jobs::{Jobs, SourceInput};
use super::super::memory::ResidentMemory;
use super::super::pool::{Availability, JobError, Pool, PoolConfig};
use super::super::resources::version_of_change;
use super::super::variant::{SourceVersion, VariantStore, Variants};
use super::super::{probe_result, ProbeResult};
use super::{
    cached, decode, encode, failure_json, failure_of, location, mark_location, marked, now_ms, version_of_row,
    FAILED_FOR,
};

/// How long a request waits at most.
const WAIT: Duration = Duration::from_secs(5);

fn input_of(path: &Path) -> SourceInput {
    SourceInput::file(path).unwrap()
}

struct NoMemory;

impl ResidentMemory for NoMemory {
    fn resident_bytes(&self, _pid: Option<u32>) -> Option<u64> {
        None
    }
}

/// A scratch directory, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "moqui-media-probe-cache-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir.canonicalize().unwrap())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Kept files in a directory, by their location's path.
struct DirStore(PathBuf);

impl DirStore {
    fn path(&self, location: &str) -> PathBuf {
        self.0.join(location.trim_start_matches("test://"))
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
        Ok(())
    }

    fn read(&self, location: &str) -> Result<Option<Vec<u8>>, JobError> {
        Ok(std::fs::read(self.path(location)).ok())
    }
}

fn pool(fake: &FakeMedia) -> Pool {
    let mut hello = ClientHello::new("mr-moqui", "test");
    hello.memory_limit_mb = Some(1024);
    let config = PoolConfig {
        workers: 2,
        queue: 4,
        job_timeout: Duration::from_secs(10),
        quiet: Duration::from_secs(10),
        memory_limit: Some(1024 * 1024 * 1024),
        watch_memory: false,
        hello,
        backoff: Backoff::new(Duration::from_millis(20), Duration::from_millis(100)),
        hello_wait: Duration::from_secs(2),
        thread: "moqui-media-probe-cache-test".to_string(),
        answer_slack: Duration::from_secs(30),
        root_base: None,
        require_sandbox: false,
        user_waits: Arc::default(),
    };
    let pool = Pool::start(config, Arc::new(fake.clone()), Arc::new(NoMemory));
    assert_eq!(pool.settle(Duration::from_secs(5)), Availability::Ready);
    pool
}

fn jobs<'a>(pool: &'a Pool, base: &'a Path) -> Jobs<'a> {
    Jobs {
        pool,
        base,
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

fn probes(fake: &FakeMedia) -> usize {
    fake.requests()
        .iter()
        .filter(|request| matches!(request.command, Command::Probe(_)))
        .count()
}

fn version(name: &str) -> SourceVersion {
    SourceVersion {
        location: "dbresource://drive/spec/clip.webm".to_string(),
        version: Some(name.to_string()),
        size: Some(16),
        modified: Some(1),
    }
}

#[test]
fn a_probe_is_kept_by_version_and_requests_at_once_share_one_job() {
    let scratch = Scratch::new("kept");
    let source = scratch.0.join("clip.webm");
    std::fs::write(&source, b"not really media").unwrap();
    let fake = FakeMedia::new(FakeMediaConfig {
        progress: 5,
        step: Duration::from_millis(40),
        ..FakeMediaConfig::default()
    });
    let pool = pool(&fake);
    let job_base = scratch.0.join("jobs");
    let store = DirStore(scratch.0.join("kept"));
    let variants = Variants::default();
    let base = "test://variants/ab/probe";
    let probe = |n: u32| {
        cached(
            &variants,
            base,
            &store,
            &scratch.0.join(format!("scratch-{n}.json")),
            WAIT,
            || {
                jobs(&pool, &job_base)
                    .probe_told(input_of(&source))
                    .map(|(info, whole)| (probe_result(&info), whole))
            },
            || true,
        )
    };
    // two at once (a preview and its thumbnail): one probe
    let outcomes = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for n in 0..2 {
            let probe = &probe;
            let outcomes = &outcomes;
            scope.spawn(move || outcomes.lock().unwrap().push(probe(n).unwrap()));
        }
    });
    let outcomes = outcomes.into_inner().unwrap();
    assert_eq!(probes(&fake), 1, "one job for both");
    assert_eq!(outcomes.iter().filter(|(_, ran)| *ran).count(), 1);
    let first = &outcomes[0].0;
    assert_eq!(
        (
            first.duration_ms,
            first.has_video,
            first.has_audio,
            first.width,
            first.height
        ),
        (Some(12_000), true, true, Some(1280), Some(720))
    );
    assert_eq!(outcomes[0].0, outcomes[1].0);
    // later: kept, no job
    let (again, ran) = probe(2).unwrap();
    assert!(!ran);
    assert_eq!(&again, first);
    assert_eq!(probes(&fake), 1);
    // a failed probe keeps nothing
    let failed = cached(
        &variants,
        "test://variants/cd/other",
        &store,
        &scratch.0.join("s.json"),
        WAIT,
        || Err(JobError::Busy),
        || true,
    );
    assert_eq!(failed, Err(JobError::Busy));
    assert!(!store.exists("test://variants/cd/other.json").unwrap());
}

#[test]
fn a_read_tool_of_an_agent_is_answered_and_keeps_nothing() {
    let scratch = Scratch::new("fenced");
    let store = DirStore(scratch.0.join("kept"));
    let variants = Variants::default();
    let base = "test://variants/ab/fenced";
    let probed = || ProbeResult {
        has_video: true,
        ..ProbeResult::default()
    };
    let ask = || {
        cached(
            &variants,
            base,
            &store,
            &scratch.0.join("s.json"),
            WAIT,
            || Ok((probed(), true)),
            || true,
        )
    };
    {
        let fence = moqui_core::entity::fence::enter("a read tool");
        assert_eq!(
            [ask(), ask()].map(|got| got.unwrap()),
            [(probed(), true), (probed(), true)]
        );
        let cannot = || JobError::Helper {
            code: "bad_input".to_string(),
            message: String::new(),
        };
        let mark = "test://variants/ab/mark.json";
        let failed = marked(&store, mark, &scratch.0.join("m.json"), now_ms(), || {
            Err::<(), _>(cannot())
        });
        assert_eq!(failed, Err(cannot()));
        assert!(!store.exists(mark).unwrap() && !store.exists(&format!("{base}.json")).unwrap());
        assert!(fence.violations().is_empty());
    }
    assert!(ask().unwrap().1);
    let _fence = moqui_core::entity::fence::enter("a read tool");
    assert!(!ask().unwrap().1, "what is kept is answered");
}

/// A probe of a helper that tells less is answered while that helper is there, and made again once a newer one is.
#[test]
fn a_probe_of_an_older_helper_is_made_again_by_a_newer_one() {
    let scratch = Scratch::new("older");
    let source = scratch.0.join("song.ogg");
    std::fs::write(&source, b"not really media").unwrap();
    let store = DirStore(scratch.0.join("kept"));
    let variants = Variants::default();
    let job_base = scratch.0.join("jobs");
    let ask = |protocol: u32| {
        let fake = FakeMedia::new(FakeMediaConfig {
            protocol,
            ..FakeMediaConfig::default()
        });
        let pool = pool(&fake);
        let (_, ran) = cached(
            &variants,
            "test://variants/ab/older",
            &store,
            &scratch.0.join("s.json"),
            WAIT,
            || {
                jobs(&pool, &job_base)
                    .probe_told(input_of(&source))
                    .map(|(info, whole)| (probe_result(&info), whole))
            },
            || pool.hello().is_some_and(|hello| hello.has_subtitles()),
        )
        .unwrap();
        ran
    };
    assert_eq!([4, 4, 5, 5, 4].map(ask), [true, false, true, false, false]);
}

#[test]
fn a_file_the_helper_cannot_read_is_marked_and_answered_so_again_for_a_while() {
    let scratch = Scratch::new("marked");
    let source = scratch.0.join("broken.mp4");
    std::fs::write(&source, b"not media at all").unwrap();
    let fake = FakeMedia::new(FakeMediaConfig {
        job: FakeJob::Fail(ErrorCode::BadInput),
        ..FakeMediaConfig::default()
    });
    let pool = pool(&fake);
    let job_base = scratch.0.join("jobs");
    let store = DirStore(scratch.0.join("kept"));
    let mark = "test://variants/ef/failed.json";
    let now = 1_000_000_000;
    let probe = |at: i64| {
        marked(&store, mark, &scratch.0.join("s.json"), at, || {
            jobs(&pool, &job_base).probe(input_of(&source))
        })
    };
    let first = probe(now).unwrap_err();
    assert_eq!(first.reason_code(), "badInput");
    assert_eq!(probe(now + 60_000).unwrap_err().reason_code(), "badInput");
    assert_eq!(probes(&fake), 1, "answered from the mark with no job");
    // past the time a mark is kept, the file is tried again
    let later = now + i64::try_from(FAILED_FOR.as_millis()).unwrap() + 1;
    assert_eq!(probe(later).unwrap_err().reason_code(), "badInput");
    assert_eq!(probes(&fake), 2);
    // a failure a retry may mend (busy) is not marked
    let other = "test://variants/ef/busy.json";
    let busy = marked(
        &store,
        other,
        &scratch.0.join("s.json"),
        now,
        || -> Result<(), JobError> { Err(JobError::Busy) },
    );
    assert_eq!(busy, Err(JobError::Busy));
    assert!(!store.exists(other).unwrap());
    // a mark says the helper's code and message, and none when it is old or not one
    let bytes = failure_json(
        &JobError::Helper {
            code: "unsupported".to_string(),
            message: "no".to_string(),
        },
        now,
    );
    assert_eq!(
        failure_of(&bytes, now + 1, FAILED_FOR).unwrap().reason_code(),
        "unsupported"
    );
    assert_eq!(failure_of(&bytes, later, FAILED_FOR), None);
    assert_eq!(failure_of(b"{}", now, FAILED_FOR), None);
}

#[test]
fn a_listings_names_are_those_a_probe_writes_and_the_sweep_takes_them() {
    // the change a probe reads (last_change) and the row list#Folder makes of the same change (getChildChanges, as a
    // script has it, numbers maybe come back as decimals) name the same kept probe
    let change = moqui_core::context::ResourceChangeInfo {
        is_file: true,
        size: Some(4421),
        version_name: Some("v3".to_string()),
        date: Some(1_765_000_000_123),
        ..Default::default()
    };
    let at = "dbresource://drive/spec/D1/clip.webm";
    let written = location("runtime://tmp/media-variant", b"key", &version_of_change(at, &change));
    let script = change.to_value();
    let Value::Map(script) = script else { panic!("a map") };
    for (size, modified) in [
        (
            script.get("size").cloned().unwrap(),
            script.get("date").cloned().unwrap(),
        ),
        (Value::F64(4421.0), Value::F64(1_765_000_000_123.0)),
        (Value::string("4421"), Value::string("1765000000123")),
    ] {
        let mut row = ValueMap::default();
        row.insert("location".to_string(), Value::string(at));
        row.insert("versionName".to_string(), script.get("versionName").cloned().unwrap());
        row.insert("size".to_string(), size);
        row.insert("modified".to_string(), modified);
        assert_eq!(
            location("runtime://tmp/media-variant", b"key", &version_of_row(&row)),
            written
        );
    }
    // a new version, another key or a mark are other names; each is a name the sweep takes
    let first = location("runtime://tmp/media-variant", b"key", &version("v1"));
    assert_ne!(first, location("runtime://tmp/media-variant", b"key", &version("v2")));
    assert_ne!(first, location("runtime://tmp/media-variant", b"other", &version("v1")));
    let mark = mark_location("runtime://tmp/media-variant", b"key", &version("v1"), "probe");
    assert_ne!(first, mark);
    for name in [&first, &mark] {
        assert!(
            name.starts_with("runtime://tmp/media-variant/") && name.ends_with(".json"),
            "{name}"
        );
        let file = name.rsplit('/').next().unwrap();
        assert!(variant_name(file), "the sweep takes {file}");
    }
    // a probe's figures round-trip; another file's bytes are not a probe
    let result = super::super::ProbeResult {
        info: serde_json::json!({"container": "mp3"}),
        duration_ms: Some(3_000),
        has_video: false,
        has_audio: true,
        width: None,
        height: None,
    };
    assert_eq!(decode(&encode(&result, true)), Some(result));
    assert_eq!(decode(b"[1, 2]"), None);
    assert_eq!(decode(b"{\"durationMs\": 3}"), None);
}
