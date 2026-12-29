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

use super::super::tests::{base, config, fake, jobs, ready, start, Scratch};
use super::*;
use moqui_media::proto::Command;

fn store(scratch: &Scratch, max_mb: u64) -> Store {
    Store::at(
        scratch.path().join("store"),
        "runtime://tmp/media-plain".to_string(),
        max_mb,
    )
}

/// `<two hex digits>/<key>`, a key of `digit`s.
fn name(digit: &str) -> String {
    format!("{0}{0}/{1}", digit, digit.repeat(40))
}

/// The job's one output goes into the store under what the helper says it is, and nothing of the job is left.
#[test]
fn a_copy_is_made_by_the_helper_and_kept() {
    let scratch = Scratch::new("plain");
    let fake = fake(|_| {});
    let pool = start(&fake, config());
    ready(&pool);
    let store = store(&scratch, 1);
    let source = jobs::SourceInput::file(&scratch.source("trip.mov")).unwrap();
    jobs(&pool, &base(&scratch))
        .strip(source, |file, extension| {
            store.put(&name("a"), extension, file, |_| None)
        })
        .unwrap();
    assert!(fake
        .requests()
        .iter()
        .any(|request| matches!(&request.command, Command::Strip(strip) if strip.input.ends_with(".mov"))));
    let kept = store.kept(&name("a")).unwrap();
    assert_eq!(kept.content_type, "video/webm");
    assert_eq!(kept.location, format!("runtime://tmp/media-plain/{}.webm", name("a")));
    assert_eq!(scratch.jobs_left(), 0);
}

/// Past the limit the copy played longest ago goes, a copy over the limit is refused, and 0 makes none.
#[test]
fn the_store_holds_its_limit() {
    let scratch = Scratch::new("plain-limit");
    let store = store(&scratch, 1);
    let file = scratch.source("copy");
    std::fs::write(&file, vec![1; 400 * 1024]).unwrap();
    for (digit, hours) in [("a", 2), ("b", 3), ("c", 1)] {
        store.put(&name(digit), "mp4", &file, |_| None).unwrap();
        let path = store.folder.join(format!("{}.mp4", name(digit)));
        let then = SystemTime::now() - Duration::from_secs(hours * 3600);
        let times = FileTimes::new().set_accessed(then).set_modified(then);
        File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_times(times)
            .unwrap();
    }
    let there = |digit: &str| store.kept(&name(digit)).is_some();
    // the third had made room for itself, by the first of two put as late as each other
    assert!(there("c") && (there("a") ^ there("b")));
    store.put(&name("d"), "mp4", &file, |_| None).unwrap();
    assert!(there("d") && store.settle(0) == 0);
    let full = store.put(&name("e"), "mp4", &file, |_| Some(1024));
    assert_eq!(full, Err(JobError::NoSpace));
    assert!(matches!(store.takes(2 * 1024 * 1024), Err(JobError::Refused(_))));
    let none = Store::at(store.folder.clone(), String::new(), 0);
    assert!(matches!(none.takes(1), Err(JobError::NotAvailable(_))));
}

/// One job for a copy, a few for a user; a failure is remembered, but not that a helper was busy.
#[test]
fn copies_are_made_a_few_at_a_time() {
    let making = Making::default();
    let at = |n: usize| PathBuf::from(format!("copy-{n}"));
    assert_eq!(making.take(&at(0), "bob"), Ok(true));
    assert_eq!(making.take(&at(0), "carol"), Ok(false));
    for n in 1..MOST_OF_USER {
        assert_eq!(making.take(&at(n), "bob"), Ok(true));
    }
    assert_eq!(making.take(&at(9), "bob"), Err(JobError::Busy));
    assert_eq!(making.take(&at(9), "carol"), Ok(true));
    making.done(&at(0), Err(JobError::NoSpace));
    making.done(&at(1), Err(JobError::Busy));
    assert_eq!(making.failed_lately(&at(0)), Some(JobError::NoSpace));
    assert_eq!(making.failed_lately(&at(1)), None);
    assert_eq!(making.take(&at(9), "bob"), Ok(false));
}
