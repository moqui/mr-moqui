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

use super::*;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::seal::{file, Keeper, Mode, SealConf};

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "moqui-v2only-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The "v2 only" mark is kept in seal.json, where a writer of the database cannot clear it: a keeper opened again on
/// the same file still has it, and only a clear (a database replaced under the seal) removes it (S1.5).
#[test]
fn the_v2_only_mark_is_kept_in_the_seal_file() {
    let scratch = Scratch::new();
    let path = file::path_in(&scratch.0);
    let keeper = Keeper::open(&path, SealConf::with_purpose("dev")).unwrap();
    keeper.start(Mode::Unattended).unwrap();
    assert!(!keeper.is_v2_only("moqui.test.TestSecret"));
    keeper.mark_v2_only("moqui.test.TestSecret").unwrap();
    keeper.mark_v2_only("moqui.test.TestSecret").unwrap();
    let on_disk = file::load(&path).unwrap().unwrap();
    assert!(on_disk.v2_only.contains("moqui.test.TestSecret"));

    let again = Arc::new(Keeper::open(&path, SealConf::with_purpose("dev")).unwrap());
    again.start(Mode::Unattended).unwrap();
    let facade = crate::testing::open();
    install(&facade, Arc::clone(&again));
    assert!(facade.is_v2_only("moqui.test.TestSecret"));
    again.clear_v2_only().unwrap();
    assert!(!facade.is_v2_only("moqui.test.TestSecret"));
}
