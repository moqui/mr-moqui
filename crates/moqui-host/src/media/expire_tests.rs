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

//! The sweep removes only its own names and never follows a link a helper planted.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::{sweep_jobs, sweep_variants, variant_name};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("moqui-media-expire-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.canonicalize().unwrap()
}

fn file(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, b"x").unwrap();
}

/// A time after everything made here: all of it counts as old.
fn later() -> SystemTime {
    SystemTime::now() + Duration::from_secs(3600)
}

#[cfg(unix)]
#[test]
fn old_job_directories_go_and_a_planted_link_is_never_followed() {
    let dir = scratch("jobs");
    let (base, outside) = (dir.join("media"), dir.join("db"));
    file(&outside.join("job-keep").join("precious"));
    file(&outside.join("precious"));
    file(&base.join("w1").join("job-1-1").join("in").join("input.webm"));
    file(&base.join("job-1-2").join("work").join("output.webm"));
    file(&base.join("w1").join("notes"));
    // links a helper could plant in its root: a job directory, and a root, naming the database's directory
    std::os::unix::fs::symlink(&outside, base.join("w1").join("job-evil")).unwrap();
    std::os::unix::fs::symlink(&outside, base.join("w2")).unwrap();
    assert_eq!(sweep_jobs(&base, later()), 2);
    assert!(!base.join("w1").join("job-1-1").exists() && !base.join("job-1-2").exists());
    assert!(base.join("w1").join("notes").exists(), "only job-* directories go");
    assert!(outside.join("precious").exists() && outside.join("job-keep").join("precious").exists());
    assert!(std::fs::symlink_metadata(base.join("w1").join("job-evil")).is_ok());
    // nothing young goes
    file(&base.join("w1").join("job-1-3").join("in").join("x"));
    assert_eq!(sweep_jobs(&base, SystemTime::now() - Duration::from_secs(3600)), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn old_variants_and_temporary_names_go_and_nothing_else() {
    let dir = scratch("variants");
    let (root, outside) = (dir.join("variants"), dir.join("db"));
    let key = "ab".to_string() + &"0".repeat(38);
    file(&root.join("ab").join(format!("{key}.webm")));
    file(&root.join("ab").join(format!("{key}.webm.part-1-1")));
    file(&root.join("ab").join("notes.txt"));
    file(&root.join("cd").join(format!("cd{}.jpg", "1".repeat(38))));
    file(&outside.join(format!("ef{}.jpg", "2".repeat(38))));
    std::os::unix::fs::symlink(&outside, root.join("ef")).unwrap();
    std::os::unix::fs::symlink(
        outside.join("x"),
        root.join("ab").join(format!("ab{}.mp4", "3".repeat(38))),
    )
    .unwrap();
    // a temporary name is kept until its own, shorter, age
    assert_eq!(
        sweep_variants(&root, later(), SystemTime::now() - Duration::from_secs(3600)),
        2
    );
    assert!(root.join("ab").join(format!("{key}.webm.part-1-1")).exists());
    assert!(
        root.join("ab").join("notes.txt").exists(),
        "a name that is not a variant's stays"
    );
    assert!(!root.join("cd").exists(), "a folder left empty goes");
    assert!(
        outside.join(format!("ef{}.jpg", "2".repeat(38))).exists(),
        "a linked folder is not followed"
    );
    assert_eq!(sweep_variants(&root, later(), later()), 1);
    assert!(!root.join("ab").join(format!("{key}.webm.part-1-1")).exists());
    assert!(variant_name(&format!("{key}.webm")) && !variant_name(&format!("{key}.webm.part-1-1")));
    assert!(!variant_name("ABCD.webm") && !variant_name(&format!("{key}.we/bm")));
    let _ = std::fs::remove_dir_all(&dir);
}
