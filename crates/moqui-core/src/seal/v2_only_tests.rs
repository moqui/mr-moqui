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
use moqui_lib::object::Value;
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

/// A start names the first value that is not `v2`, as what it is and with the setting that reads it, and marks a database
/// that has none, so no later start looks; one that reads Java's formats looks each time, and an import has the next
/// one look again.
#[test]
fn a_start_looks_for_old_values_until_it_finds_none() {
    const JAVA: &str = "entity-facade@crypt-read-java";
    let facade = crate::testing::open();
    let store = |value: Option<&str>| {
        let entity = "moqui.test.TestSecret";
        let tx = facade.transactions_for(entity).unwrap();
        tx.with_reserve(|conn| {
            conn.execute("DELETE FROM \"test_secret\"", &[])?;
            match value {
                Some(value) => conn.execute(
                    "INSERT INTO \"test_secret\" (\"foo_id\", \"secret_text\") VALUES (?, ?)",
                    &[Value::string("R1"), Value::string(value)],
                ),
                None => Ok(0),
            }
        })
        .unwrap();
    };
    let start = || check_old_values(&facade).unwrap();
    store(Some("00112233445566778899aabbccddeeff"));
    for _ in 0..2 {
        let (error, line) = start().unwrap();
        assert!(error && line.contains("is in a format of Moqui Java"), "{line}");
        assert!(
            line.contains("secretText of moqui.test.TestSecret") && line.contains(JAVA),
            "{line}"
        );
    }
    store(Some("never encrypted"));
    let (error, line) = start().unwrap();
    assert!(error && line.contains("is plain text"), "{line}");
    assert!(
        line.contains("entity-facade@crypt-read-plain") && !line.contains(JAVA),
        "{line}"
    );

    store(None);
    assert_eq!(start(), None);
    store(Some("never encrypted"));
    assert_eq!(start(), None, "the database is marked, so it is not read again");
    forget_checked(&facade).unwrap();
    assert!(start().is_some(), "after an import");

    store(None);
    assert_eq!(start(), None);
    facade.set_crypt_read_java(true);
    let (error, line) = start().unwrap();
    assert!(
        !error && line.contains("no value is in a format of Moqui Java"),
        "{line}"
    );
    facade.set_crypt_read_java(false);
    store(Some("00112233445566778899aabbccddeeff"));
    assert!(start().is_some(), "a start that read Java's formats took the mark away");
}
