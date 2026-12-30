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

//! A job's source in windows, on the fake helper (`cargo test -p moqui-host --lib media::window`): the parts it asks for
//! and no copy, one version of the content or no answer, and a source that is slow held to the job's limits.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use moqui_core::resource::source::{ByteSource, MemorySource};
use moqui_lib::error::Error;
use moqui_media::fake::FakeJob;
use moqui_media::proto::{FrameAt, FromHelper, ImageFormat, ReadWindow};

use super::super::jobs::{Jobs, SourceInput};
use super::super::pool::JobError;
use super::super::tests::{base, config, fake, jobs, ready, start, Scratch};
use super::{JobSource, LocalFile};

const CONTENT: &[u8] = b"0123456789abcdef";

fn input(source: impl ByteSource + 'static) -> SourceInput {
    SourceInput {
        source: Arc::new(source),
        extension: "mp4".to_string(),
    }
}

/// [`CONTENT`], another version of it from read `changes_at` on, each read taking `slow`.
#[derive(Default)]
struct Moving {
    reads: AtomicU32,
    changes_at: Option<u32>,
    slow: Duration,
}

impl ByteSource for Moving {
    fn len(&self) -> u64 {
        CONTENT.len() as u64
    }

    fn tag(&self) -> Option<String> {
        let changed = self
            .changes_at
            .is_some_and(|at| self.reads.load(Ordering::SeqCst) >= at);
        Some(if changed { "2" } else { "1" }.to_string())
    }

    fn read_at(&self, offset: u64, max: usize) -> Result<Vec<u8>, Error> {
        std::thread::sleep(self.slow);
        self.reads.fetch_add(1, Ordering::SeqCst);
        MemorySource::new(CONTENT.to_vec()).read_at(offset, max)
    }
}

#[test]
fn a_helper_reads_the_parts_it_asks_for_of_a_source_too_large_to_copy() {
    let scratch = Scratch::new("windows");
    let fake = fake(|config| config.reads = vec![(0, 4), (10, 100), (100, 4)]);
    let pool = start(&fake, config());
    ready(&pool);
    let jobs_base = base(&scratch);
    let jobs = Jobs {
        max_input: 8,
        ..jobs(&pool, &jobs_base)
    };
    jobs.probe(input(MemorySource::new(CONTENT.to_vec()))).unwrap();
    // each whole but at the end, none past it
    assert_eq!(fake.windows(), [&b"0123"[..], b"abcdef", b""]);
    assert_eq!(scratch.jobs_left(), 0);
}

#[test]
fn a_source_that_changes_fails_its_job_and_nothing_is_kept() {
    let scratch = Scratch::new("windows-changed");
    let fake = fake(|config| config.reads = vec![(0, 4), (4, 4)]);
    let pool = start(&fake, config());
    ready(&pool);
    let stored = AtomicBool::new(false);
    let source = Moving {
        changes_at: Some(2),
        ..Moving::default()
    };
    let made =
        jobs(&pool, &base(&scratch)).thumbnail(input(source), FrameAt::TimeMs(0), 320, ImageFormat::Jpeg, |_, _| {
            stored.store(true, Ordering::SeqCst);
            Ok(())
        });
    assert!(
        matches!(&made, Err(JobError::Failed(why)) if why.contains("changed")),
        "{made:?}"
    );
    assert!(!stored.load(Ordering::SeqCst));
    assert_eq!(fake.windows().len(), 1, "the window of the old version alone");
    // the helper goes on to the next job
    jobs(&pool, &base(&scratch))
        .probe(input(MemorySource::new(CONTENT.to_vec())))
        .unwrap();
    assert_eq!((pool.spawns(), scratch.jobs_left()), (1, 0));
}

/// What opened it keeps the file it opened, whatever is put in its place, and gives none of it once it was written to.
#[test]
fn a_local_file_is_read_as_the_one_version_it_was_opened_as() {
    let scratch = Scratch::new("windows-file");
    let path = scratch.source("clip.mp4");
    let source = JobSource::new(Arc::new(LocalFile::open(&path).unwrap()));
    let other = scratch.source("other.mp4");
    std::fs::write(&other, b"another file").unwrap();
    std::fs::rename(&other, &path).unwrap();
    assert_eq!(source.read(4, 6).unwrap(), b"really");
    let source = JobSource::new(Arc::new(LocalFile::open(&path).unwrap()));
    std::fs::write(&path, b"another file, longer").unwrap();
    assert!(matches!(source.read(0, 4), Err(JobError::Failed(_))));
    let missing = LocalFile::open(&scratch.path().join("none.mp4")).map(|_| ());
    assert_eq!(missing, Err(JobError::NotFound));
}

#[test]
fn a_source_that_gives_nothing_ends_its_job_by_the_quiet_time_or_the_time_limit() {
    let scratch = Scratch::new("windows-slow");
    let slow = || {
        input(Moving {
            slow: Duration::from_millis(700),
            ..Moving::default()
        })
    };
    for (quiet, limit, reason) in [(200, 10_000, "failed"), (10_000, 200, "timeout")] {
        let fake = fake(|_| {});
        let mut config = config();
        config.quiet = Duration::from_millis(quiet);
        config.job_timeout = Duration::from_millis(limit);
        let pool = start(&fake, config);
        ready(&pool);
        let started = Instant::now();
        let error = jobs(&pool, &base(&scratch)).probe(slow()).unwrap_err();
        assert_eq!(error.reason_code(), reason, "{error:?}");
        assert!(started.elapsed() < Duration::from_secs(5));
        assert_eq!(scratch.jobs_left(), 0);
    }
}

/// A job has one window asked for at a time: a helper that asks for the next before it has the last is ended.
#[test]
fn a_helper_that_asks_for_two_windows_at_once_is_ended() {
    let scratch = Scratch::new("windows-two");
    let fake = fake(|config| {
        config.reads = Vec::new();
        config.job = FakeJob::Hang;
    });
    let pool = start(&fake, config());
    ready(&pool);
    let source = input(Moving {
        slow: Duration::from_millis(500),
        ..Moving::default()
    });
    let error = std::thread::scope(|scope| {
        let job = scope.spawn(|| jobs(&pool, &base(&scratch)).probe(source).map(|_| ()));
        let until = Instant::now() + Duration::from_secs(5);
        let job_id = loop {
            let requests = fake.requests();
            let probe = requests.iter().find(|request| request.command.dirs().is_some());
            if let Some(request) = probe {
                break request.job;
            }
            assert!(Instant::now() < until, "the job was not sent");
            std::thread::sleep(Duration::from_millis(5));
        };
        for read in [1, 2] {
            fake.emit(&FromHelper::Read(ReadWindow {
                job: job_id,
                read,
                offset: 0,
                bytes: 4,
            }));
        }
        job.join().unwrap().unwrap_err()
    });
    assert!(
        matches!(&error, JobError::Failed(why) if why.contains("before it had the last")),
        "{error:?}"
    );
}
