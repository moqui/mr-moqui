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

//! Run alone with the disposable Java source. See plans/data-model-review/import.

#[test]
#[ignore = "CleanImportRestart: opt-in frozen Java fixture and two fresh PostgreSQL clusters"]
fn clean_import_restart() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let binary = std::env::var_os("MOQUI_IMPORT_REHEARSAL_BINARY")
        .expect("CleanImportRestart needs MOQUI_IMPORT_REHEARSAL_BINARY and the disposable Java source");
    let status = std::process::Command::new("python3")
        .arg("plans/data-model-review/import/CleanImportRestart.py")
        .arg(binary)
        .current_dir(root)
        .status()
        .expect("run the restart rehearsal");
    assert!(status.success(), "CleanImportRestart failed: {status}");
}
