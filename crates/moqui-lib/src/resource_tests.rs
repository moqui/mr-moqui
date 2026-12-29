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

#[test]
fn path_helpers_split_at_the_last_slash() {
    assert_eq!(split_relative("a/b/c.xml"), ("a/b", "c.xml"));
    assert_eq!(split_relative("c.xml"), ("", "c.xml"));
    assert_eq!(parent_path("a/b"), "a");
    assert_eq!(parent_path("a"), "");
    assert_eq!(file_tail("a/b"), "b");
    assert_eq!(file_tail(r"a\b"), if cfg!(windows) { "b" } else { r"a\b" });
    assert_eq!(file_tail("b"), "b");
    assert_eq!(file_tail("a/"), "");
    assert_eq!(strip_extension_after_slash("a/b.c/d.tar.gz"), "a/b.c/d");
    assert_eq!(strip_extension_after_slash("d.xml"), "d");
    assert_eq!(strip_extension_after_slash("a.b/"), "a.b/");
    assert_eq!(strip_extension_after_slash("noext"), "noext");
}

#[test]
fn memory_tree_finds_children_under_a_matching_directory() {
    let root = MemoryResource::new_root("memory");
    let screen = root.make_directory("screen").unwrap();
    screen.make_file("sub.xml").unwrap().write_text("<screen/>").unwrap();
    let nested = screen.make_directory("nested").unwrap();
    nested.make_file("deep.xml").unwrap().write_text("deep").unwrap();
    let screen_file = root.make_file("screen.xml").unwrap();
    screen_file.write_text("<file/>").unwrap();

    let found = screen_file.find_child_file("sub.xml");
    assert!(found.exists() && found.is_file());
    assert_eq!(found.read_text().unwrap(), "<screen/>");
    let deep = screen_file.find_child_file("deep.xml");
    assert_eq!(deep.read_text().unwrap(), "deep");
    let nested_dir = screen_file.find_child_directory("nested");
    assert!(nested_dir.is_directory());
    let missing = screen_file.find_child_file("nope.xml");
    assert!(!missing.exists());
    let children = screen_file.children().unwrap();
    assert!(children.iter().any(|child| child.file_name() == "sub.xml"));
    assert!(screen_file.is_text());
    assert_eq!(content_type_for_name("page.xml"), Some("application/xml"));
    // a chat's voice notes and clips play with their type (WebKit sniffs none)
    for (name, content_type) in [
        ("Voice note.webm", "video/webm"),
        ("Voice note.ogg", "audio/ogg"),
        ("note.opus", "audio/ogg"),
        ("Voice note.m4a", "audio/mp4"),
        ("song.MP3", "audio/mpeg"),
        ("clip.mp4", "video/mp4"),
        ("memo.wav", "audio/wav"),
        ("photo.webp", "image/webp"),
        ("IMG_0001.HEIC", "image/heic"),
        ("photo.heif", "image/heif"),
        ("scan.tif", "image/tiff"),
        ("scan.tiff", "image/tiff"),
        ("icon.bmp", "image/bmp"),
        // a map archive, binary so never compressed (is_text_content_type)
        ("us.pmtiles", "application/vnd.pmtiles"),
        // media most browsers cannot play: Files previews them and plays a web variant (plans/archive/Media.md §2.5)
        ("Holiday.MKV", "video/x-matroska"),
        ("old.avi", "video/x-msvideo"),
        ("talk.wmv", "video/x-ms-wmv"),
        ("phone.3gp", "video/3gpp"),
        ("album.flac", "audio/flac"),
        ("mms.amr", "audio/amr"),
        ("track.wma", "audio/x-ms-wma"),
        // the rest of what a library of HOME has
        ("Lane.epub", "application/epub+zip"),
        ("Lane.m4b", "audio/mp4"),
        ("tape.mpg", "video/mpeg"),
        ("00001.MTS", "video/mp2t"),
        ("Film.en.vtt", "text/vtt"),
    ] {
        assert_eq!(content_type_for_name(name), Some(content_type), "{name}");
    }
    assert!(!super::is_text_content_type("application/vnd.pmtiles"));
    assert!(super::is_binary_content_type("video/x-matroska"));
}

/// What may be edited as text is told apart from a file's content type, which stays as it was: where a file is kept, served
/// and indexed goes by that.
#[test]
fn an_editable_text_name_is_more_than_a_text_content_type() {
    for name in [
        "a.csv",
        "logo.svg",
        "days.ics",
        "a.tsv",
        "q.sql",
        "Tool.PY",
        "Files.qvue",
        "page.ftl",
        "notes.txt",
    ] {
        assert!(super::is_editable_text_name(name), "{name}");
    }
    for name in [
        "a.docx", "a.xls", "note.eml", "all.mbox", "a.png", "a.pdf", "a.rtf", "README", "sql", "",
    ] {
        assert!(!super::is_editable_text_name(name), "{name}");
    }
    for name in ["days.ics", "q.sql", "a.tsv", "clip.ts"] {
        assert_eq!(content_type_for_name(name), None, "{name}");
    }
}

/// Off Windows `\` is a character of a file name: the location keeps it, and it does not split the name.
#[cfg(not(windows))]
#[test]
fn a_backslash_stays_in_a_unix_file_name() {
    let resource = FileResource::new(r"/tmp/moqui\a.xml");
    assert_eq!(resource.location(), r"/tmp/moqui\a.xml");
    assert_eq!(resource.file_name(), r"moqui\a.xml");
}

#[cfg(windows)]
#[test]
fn windows_file_location_uses_slashes_and_drops_the_verbatim_prefix() {
    let resource = FileResource::new(r"\\?\D:\app\screen\webroot\Login.xml");
    assert_eq!(resource.location(), "D:/app/screen/webroot/Login.xml");
    assert_eq!(resource.file_name(), "Login.xml");
    assert_eq!(
        resource.path(),
        std::path::Path::new(r"D:\app\screen\webroot\Login.xml")
    );
    let child = FileResource::new(r"\\?\D:\app\screen\webroot")
        .child("Login.xml")
        .unwrap();
    assert_eq!(child.location(), "D:/app/screen/webroot/Login.xml");
    assert_eq!(child.file_name(), "Login.xml");
}

#[test]
fn file_resource_round_trips_in_a_temp_directory() {
    let dir = std::env::temp_dir().join(format!("moqui-lib-resource-{}-{}", std::process::id(), now_millis()));
    fs::create_dir_all(&dir).unwrap();
    let root = FileResource::new(dir.to_string_lossy());
    let file = root.make_file("note.txt").unwrap();
    file.write_text("hello").unwrap();
    assert_eq!(file.read_text().unwrap(), "hello");
    assert!(file.size().unwrap() >= 5);
    assert!(file.last_modified().unwrap() > 0);
    let listed = root.children().unwrap();
    assert_eq!(listed.len(), 1);
    assert!(file.delete().unwrap());
    assert!(!file.exists());
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn file_write_replaces_whole_and_delete_reports_failures() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("moqui-lib-replace-{}-{}", std::process::id(), now_millis()));
    fs::create_dir_all(&dir).unwrap();
    let root = FileResource::new(dir.to_string_lossy());
    let file = root.make_file("data.txt").unwrap();
    file.write_text("the first and longer text").unwrap();
    fs::set_permissions(dir.join("data.txt"), fs::Permissions::from_mode(0o640)).unwrap();
    file.write_text("short").unwrap();
    assert_eq!(file.read_text().unwrap(), "short");
    let mode = fs::metadata(dir.join("data.txt")).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o640);
    // No temp file is left beside it.
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);

    // Through a symlink the target is written and the link stays.
    std::os::unix::fs::symlink(dir.join("data.txt"), dir.join("link.txt")).unwrap();
    FileResource::new(dir.join("link.txt").to_string_lossy())
        .write_text("by link")
        .unwrap();
    assert!(fs::symlink_metadata(dir.join("link.txt"))
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(file.read_text().unwrap(), "by link");

    // A directory that is not empty is an error, not a quiet false; a missing file is false.
    let sub = root.make_directory("sub").unwrap();
    sub.make_file("inner.txt").unwrap();
    assert!(sub.delete().is_err());
    assert!(!FileResource::new(dir.join("missing.txt").to_string_lossy())
        .delete()
        .unwrap());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_size_walk_counts_as_many_as_it_may_and_then_says_it_stopped() {
    let mut walk = SizeWalk::new(2, None);
    assert!(walk.count().is_ok() && walk.count().is_ok());
    assert!(!walk.stopped());
    assert!(walk.count().is_err());
    assert!(walk.stopped());
    let mut late = SizeWalk::new(2, Some(Instant::now()));
    assert!(late.count().is_err() && late.stopped());
}
