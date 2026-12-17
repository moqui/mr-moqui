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

//! The record of checked files: what counts as unchanged, and what is read whole again.

use std::os::unix::fs::{symlink, PermissionsExt};

use super::*;

/// What a test does to a file of its own name as soon as it was read whole, before it is recorded.
static WHILE_READ: Mutex<Vec<WhileRead>> = Mutex::new(Vec::new());

/// A file, and what is done to it.
type WhileRead = (PathBuf, fn(&Path));

pub(super) fn read_whole(path: &Path) {
    let then = WHILE_READ
        .lock()
        .unwrap()
        .iter()
        .find(|(of, _)| of == path)
        .map(|(_, then)| *then);
    if let Some(then) = then {
        then(path);
    }
}

struct Dir(PathBuf);

impl Dir {
    /// Beside the build, on a disk of this machine.
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("moqui-ml-checked-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("db")).unwrap();
        Self(dir.canonicalize().unwrap())
    }

    fn file(&self, name: &str, text: &str) -> PathBuf {
        fs::write(self.0.join(name), text).unwrap();
        self.0.join(name)
    }

    fn checks(&self) -> Arc<Checks> {
        Checks::with_settled(self.0.join("db/ml-checked.json"), Duration::ZERO)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn sha(text: &str) -> String {
    Sha256::digest(text).iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A pause past the clock tick that file times are taken from.
fn tick() {
    std::thread::sleep(Duration::from_millis(30));
}

const ALWAYS: &dyn Fn() -> bool = &|| true;

#[test]
fn a_file_is_unchanged_only_while_it_is_the_same_one() {
    let dir = Dir::new("same");
    let path = dir.file("a.gguf", "weights");
    let right = sha("weights");
    let checks = dir.checks();
    assert_eq!(checks.unchanged(&path, &right), None, "a first use is checked");
    checks.check(std::slice::from_ref(&path), false, ALWAYS);
    let was = checks.unchanged(&path, &right).unwrap();
    assert_eq!(checks.unchanged(&path, &sha("other")), None, "another hash is expected");
    // another start of the server
    assert_eq!(dir.checks().unchanged(&path, &right), Some(was));
    let told = CheckedFile {
        file: "a.gguf".to_string(),
        sha256: right.clone(),
        identity: was,
    };
    assert!(told.holds(&path, &right) && !told.holds(&path, &sha("other")));

    // other bytes of the same size with the old time of the last write
    let modified = fs::metadata(&path).unwrap().modified().unwrap();
    tick();
    fs::write(&path, "WEIGHTS").unwrap();
    File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    let now = FileIdentity::of_path(&path).unwrap();
    assert_eq!((now.size, now.modified, now.file), (was.size, was.modified, was.file));
    assert_eq!(dir.checks().unchanged(&path, &right), None, "its change time tells");
    assert!(!told.holds(&path, &right));

    // another file in its place, with the same bytes
    fs::write(&path, "weights").unwrap();
    let checks = dir.checks();
    checks.check(std::slice::from_ref(&path), false, ALWAYS);
    assert!(checks.unchanged(&path, &right).is_some());
    let copy = dir.file("copy", "weights");
    fs::rename(&copy, &path).unwrap();
    assert_eq!(checks.unchanged(&path, &right), None);

    // a link is the file it leads to
    let (one, two) = (dir.file("one", "weights"), dir.file("two", "WEIGHTS"));
    let link = dir.0.join("link");
    symlink(&one, &link).unwrap();
    checks.check(std::slice::from_ref(&link), false, ALWAYS);
    assert!(checks.unchanged(&link, &right).is_some() && checks.unchanged(&one, &right).is_some());
    fs::remove_file(&link).unwrap();
    symlink(&two, &link).unwrap();
    assert_eq!(checks.unchanged(&link, &right), None);
}

#[test]
fn a_file_changed_just_now_is_not_recorded() {
    let dir = Dir::new("now");
    let path = dir.file("a.gguf", "weights");
    let checks = Checks::open(dir.0.join("db/ml-checked.json"));
    checks.check(std::slice::from_ref(&path), true, ALWAYS);
    assert_eq!(checks.unchanged(&path, &sha("weights")), None);
    assert!(!dir.0.join("db/ml-checked.json").exists());
}

#[test]
fn a_record_that_others_may_write_counts_for_nothing() {
    let dir = Dir::new("others");
    let path = dir.file("a.gguf", "weights");
    let record = dir.0.join("db/ml-checked.json");
    dir.checks().check(std::slice::from_ref(&path), false, ALWAYS);
    let mode = |mode| fs::set_permissions(&record, fs::Permissions::from_mode(mode)).unwrap();
    assert_eq!(fs::metadata(&record).unwrap().permissions().mode() & 0o777, 0o600);
    mode(0o620);
    assert_eq!(dir.checks().unchanged(&path, &sha("weights")), None);
    mode(0o600);
    assert!(dir.checks().unchanged(&path, &sha("weights")).is_some());
    fs::write(&record, "{").unwrap();
    assert_eq!(dir.checks().unchanged(&path, &sha("weights")), None);
}

/// Nobody who waits holds a check up, and a check asked for anew reads a file that did not change.
#[test]
fn a_check_goes_on_without_those_who_wait() {
    let dir = Dir::new("waits");
    let paths: Vec<PathBuf> = (0..6)
        .map(|n| dir.file(&format!("{n}"), &"x".repeat(1 << 20)))
        .collect();
    let right = sha(&"x".repeat(1 << 20));
    let checks = dir.checks();
    checks.check(&paths, false, &|| false);
    let until = std::time::Instant::now() + Duration::from_secs(20);
    while paths.iter().any(|path| checks.unchanged(path, &right).is_none()) {
        assert!(std::time::Instant::now() < until);
        tick();
    }
    let first = checks.checked_at(&paths[0], &right).unwrap();
    tick();
    checks.check(&paths[..1], false, ALWAYS);
    assert_eq!(checks.checked_at(&paths[0], &right), Some(first));
    checks.check(&paths[..1], true, ALWAYS);
    assert!(checks.checked_at(&paths[0], &right).unwrap() > first);
}

/// A file written while it is read whole is not recorded, whatever it has after.
#[test]
fn a_file_written_while_it_is_read_is_not_recorded() {
    let dir = Dir::new("while");
    let path = dir.file("a.gguf", "weights");
    WHILE_READ.lock().unwrap().push((path.clone(), |path| {
        tick();
        fs::write(path, "weights").unwrap();
    }));
    let checks = dir.checks();
    checks.check(std::slice::from_ref(&path), false, ALWAYS);
    assert_eq!(checks.unchanged(&path, &sha("weights")), None);
    assert!(!dir.0.join("db/ml-checked.json").exists(), "nothing was kept of it");
    WHILE_READ.lock().unwrap().clear();
    checks.check(std::slice::from_ref(&path), false, ALWAYS);
    assert!(checks.unchanged(&path, &sha("weights")).is_some());
}

/// The record holds for one start of the system, and only the record itself is read: not where a link in its place leads.
#[test]
fn the_record_is_of_this_start_and_is_no_link() {
    let dir = Dir::new("boot");
    let path = dir.file("a.gguf", "weights");
    let record = dir.0.join("db/ml-checked.json");
    dir.checks().check(std::slice::from_ref(&path), false, ALWAYS);
    assert!(dir.checks().unchanged(&path, &sha("weights")).is_some());
    let kept: serde_json::Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
    if let Some(boot) = boot() {
        assert_eq!(kept["boot"], boot.as_str());
        let mut other = kept.clone();
        other["boot"] = serde_json::json!("another start");
        fs::write(&record, other.to_string()).unwrap();
        assert_eq!(dir.checks().unchanged(&path, &sha("weights")), None);
    }
    let elsewhere = dir.0.join("elsewhere.json");
    fs::write(&elsewhere, kept.to_string()).unwrap();
    fs::set_permissions(&elsewhere, fs::Permissions::from_mode(0o600)).unwrap();
    fs::remove_file(&record).unwrap();
    symlink(&elsewhere, &record).unwrap();
    assert_eq!(dir.checks().unchanged(&path, &sha("weights")), None);
}
