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

//! §9 step 3 of plans/archive/Data-Model-Review.md, the clean import, with the disposable Java source of
//! scripts/data-model/java.py (a PostgreSQL container: init, seed, fixtures, freeze; the import README's
//! Reproduce): 200,017 login rows crossed with an interruption after a committed page, a failed dependency isolated
//! while the unrelated rows go on, corrected and retried, compared with an uninterrupted target sharing the key map,
//! seeded twice, the next ids allocated past the reservations, and the catalog's keys and constraints checked. The
//! steps after it are [`super::import_evidence`]. Without that source (target/data-model/java/container) it
//! prints `SKIPPED:` and passes, or fails with `MOQUI_REQUIRE_IMPORT_EVIDENCE=1`; the binary is as
//! [`super::import_evidence`] takes it.

#[test]
#[ignore = "CleanImportRestart: opt-in frozen Java fixture and two fresh PostgreSQL clusters"]
fn clean_import_restart() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let binary = super::import_evidence::binary(&root);
    if !root.join("target/data-model/java/container").is_file() {
        return super::import_evidence::skip(
            "CleanImportRestart",
            "no Java source of scripts/data-model/java.py (Docker; init, seed, fixtures, freeze: the import README's Reproduce)",
        );
    }
    if !binary.is_file() {
        return super::import_evidence::skip("CleanImportRestart", &format!("no moqui at {}", binary.display()));
    }
    let status = std::process::Command::new("python3")
        .arg("crates/moqui-host/tests/fixtures/import/CleanImportRestart.py")
        .arg(binary)
        .current_dir(root)
        .status()
        .expect("run the restart rehearsal");
    assert!(status.success(), "CleanImportRestart failed: {status}");
}
