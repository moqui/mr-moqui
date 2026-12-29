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
use std::path::Path;
use std::sync::Arc;

use super::{carry, check, current, enter, refuse, services_held};
use crate::vfs;

/// A held thread reads what its filter lets it and nothing by another way there: a link, `..`, a directory's list. The hold
/// goes with the work to another thread, and is gone with its guard.
#[test]
fn a_held_thread_reads_its_own_files_alone() {
    let base = crate::private_fs::new_dir_in(&std::env::temp_dir(), "moqui-proposal").unwrap();
    let base = base.canonicalize().unwrap();
    let (open, shut) = (base.join("open"), base.join("shut"));
    for dir in [&open, &shut] {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("a.txt"), "text").unwrap();
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(shut.join("a.txt"), open.join("link.txt")).unwrap();
    let reads = |path: &Path| vfs::read_to_string(path).is_ok() && vfs::read(path).is_ok() && vfs::open(path).is_ok();
    assert!(check(&shut).is_ok() && reads(&shut.join("a.txt")) && current().is_none());
    let within = open.clone();
    {
        let _held = enter(Arc::new(move |path| path.starts_with(&within)), false);
        assert!(reads(&open.join("a.txt")) && vfs::read_dir(&open).is_ok());
        for path in [shut.join("a.txt"), open.join("../shut/a.txt"), shut.join("none.txt")] {
            assert!(!reads(&path), "{}", path.display());
            assert_eq!(
                vfs::read(&path).unwrap_err().kind(),
                std::io::ErrorKind::PermissionDenied
            );
        }
        #[cfg(unix)]
        assert!(!reads(&open.join("link.txt")));
        assert!(vfs::read_dir(&shut).is_err());
        assert!(!services_held() && refuse("SQL").is_ok());
        let _inner = enter(Arc::new(|_| true), true);
        assert!(!reads(&shut.join("a.txt")), "a hold within another adds to it");
        assert!(services_held() && refuse("SQL").is_err());
        let hold = current().unwrap();
        let shut = shut.clone();
        std::thread::spawn(move || {
            let _held = carry(hold);
            assert!(services_held() && vfs::read(shut.join("a.txt")).is_err());
        })
        .join()
        .unwrap();
    }
    assert!(reads(&shut.join("a.txt")) && !services_held());
    std::fs::remove_dir_all(base).unwrap();
}
