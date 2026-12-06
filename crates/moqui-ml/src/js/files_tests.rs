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

//! `read_text` and `read_json`: a model's own files, and nothing outside its directory.

use super::super::test_util::runtime_with;

#[test]
fn a_script_reads_its_models_text_and_json_files_and_nothing_else() {
    let dir = std::env::temp_dir().join(format!("moqui-ml-files-{}", std::process::id()));
    let model = dir.join("model");
    std::fs::create_dir_all(model.join("sub")).unwrap();
    std::fs::write(
        model.join("config.json"),
        r#"{"hidden_size": 64, "rope_scaling": null, "names": ["a", "b"]}"#,
    )
    .unwrap();
    std::fs::write(model.join("sub/notes.txt"), "héllo\n").unwrap();
    std::fs::write(model.join("bad.json"), "{not json").unwrap();
    std::fs::write(dir.join("secret.txt"), "outside").unwrap();
    let js = runtime_with(64 * 1024 * 1024, Some(model.clone()));
    assert_eq!(
        js.text("const c = ec.ml.read_json('config.json'); `${c.hidden_size} ${c.rope_scaling} ${c.names.join()}`"),
        "64 null a,b"
    );
    let absolute = model.join("sub/notes.txt").display().to_string();
    assert_eq!(js.text(&format!("ec.ml.read_text({absolute:?})")), "héllo\n");
    assert!(js.error("ec.ml.read_json('bad.json')").contains("is not JSON"));
    assert!(js.error("ec.ml.read_text('../secret.txt')").contains("outside"));
    assert!(js.error("ec.ml.read_text('missing.txt')").contains("missing.txt"));
    let none = runtime_with(64 * 1024 * 1024, None);
    assert!(none
        .error("ec.ml.read_text('config.json')")
        .contains("no model directory"));
    let _ = std::fs::remove_dir_all(&dir);
}
