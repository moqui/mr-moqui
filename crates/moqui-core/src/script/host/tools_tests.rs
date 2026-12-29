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

use super::script_write_place;

#[test]
fn a_script_writes_data_only_under_export_or_the_snapshot_directory() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!("moqui-write-place-{}-{nanos}", std::process::id()));
    let root = dir.as_path();
    // a name goes under runtime/export, its parents made
    let place = script_write_place(root, "monthly/orders.xml").expect("a name");
    assert_eq!(place, root.join("export/monthly/orders.xml"));
    assert!(root.join("export/monthly").is_dir());
    // the absolute place the Export screen and the snapshot service give
    let export = root.join("export/a.json");
    assert_eq!(
        script_write_place(root, &export.display().to_string()).expect("export"),
        export
    );
    let snapshot = root.join("db/snapshot/s.zip");
    assert_eq!(
        script_write_place(root, &snapshot.display().to_string()).expect("snapshot"),
        snapshot
    );
    // the Export screen's zip of a CSV export of more than one entity, in the user's temporary place
    let zip = root.join("tmp/entity-export/EX_JOHN_DOE/EntityExport_1.zip");
    assert_eq!(script_write_place(root, &zip.display().to_string()).expect("zip"), zip);
    // a path of its own, one that leaves a root, or a name that leaves export
    for path in [
        root.join("tmp/other/x.zip").display().to_string(),
        "/etc/moqui/x.xml".to_string(),
        root.join("components/x/data/y.xml").display().to_string(),
        root.join("export/../components/y.xml").display().to_string(),
        "../db/z.xml".to_string(),
        String::new(),
    ] {
        assert!(script_write_place(root, &path).is_err(), "{path} is refused");
    }
    let _ = std::fs::remove_dir_all(root);
}

/// A link a writer put under runtime/export does not carry a write out of it: a directory link to elsewhere and a file
/// link are refused, and no directory is made through the link (plans/archive/Sealed-Secrets.md §3.7).
#[cfg(unix)]
#[test]
fn a_link_under_export_does_not_carry_a_write_out_of_it() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!("moqui-write-link-{}-{nanos}", std::process::id()));
    let outside = dir.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::create_dir_all(dir.join("export")).unwrap();
    std::os::unix::fs::symlink(&outside, dir.join("export/out")).unwrap();
    std::os::unix::fs::symlink(outside.join("file.xml"), dir.join("export/file.xml")).unwrap();

    assert!(script_write_place(&dir, "out/x.xml").is_err());
    assert!(script_write_place(&dir, "out/deeper/x.xml").is_err());
    assert!(
        !outside.join("deeper").exists(),
        "no directory is made through the link"
    );
    assert!(script_write_place(&dir, "file.xml").is_err());
    let absolute = dir.join("export/out/y.xml");
    assert!(script_write_place(&dir, &absolute.display().to_string()).is_err());
    // a plain name beside them still goes
    assert!(script_write_place(&dir, "plain/z.xml").is_ok());
    let _ = std::fs::remove_dir_all(&dir);
}
