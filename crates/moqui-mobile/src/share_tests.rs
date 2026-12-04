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

//! A share kept for the shell: clean and clipped, at most a few, told again while fresh, each with an id the shell
//! takes once; its files taken only from the share folder within the caps, their copies deleted when sent, dropped or
//! stale, and sent as a multipart upload or a note's images (plans/archive/Autofill-Tools.md §3.12).

use std::path::{Path, PathBuf};

use super::{
    clean_name, clean_type, files_keep, files_of, multipart, note_body, note_fits, told, Kept, SharedFile,
    FILES_KEEP_MS, FILES_MAX, FILE_MAX, FILE_TYPES, KEEP_MS, KEPT_MAX, NOTE_IMAGE_MAX, TEXT_MAX,
};

/// A scratch share folder (`.../<name>/share`), empty.
fn share_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir()
        .join(format!("moqui-mobile-share-{name}-{}", std::process::id()))
        .join("share");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn copy(dir: &Path, name: &str, size: usize) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, vec![7_u8; size]).unwrap();
    path
}

fn file(path: &Path, content_type: &str, size: u64) -> SharedFile {
    SharedFile {
        path: path.to_path_buf(),
        name: "photo.jpg".to_string(),
        content_type: content_type.to_string(),
        size,
    }
}

#[test]
fn a_share_is_kept_clean_and_told_while_fresh() {
    let mut kept = Kept::default();
    assert_eq!(kept.add("  \u{7} ", "", Vec::new(), 0), None, "nothing to share");
    let first = kept
        .add(
            "Look at this\u{0}\nhttps://example.com/a",
            " A\u{1b}page ",
            Vec::new(),
            0,
        )
        .unwrap();
    assert_eq!(first.text, "Look at this\nhttps://example.com/a");
    assert_eq!(first.subject, "Apage");
    let long = kept.add(&"x".repeat(TEXT_MAX + 50), "", Vec::new(), 10).unwrap();
    assert_eq!(long.text.chars().count(), TEXT_MAX);
    assert!(long.id > first.id);
    let shown = told(&first);
    assert_eq!(shown["id"], first.id);
    assert_eq!(shown["text"], "Look at this\nhttps://example.com/a");
    assert_eq!(shown["files"].as_array().map(Vec::len), Some(0));
    for at in 0..10 {
        kept.add("more", "", Vec::new(), 20 + at);
    }
    assert_eq!(kept.fresh(30).len(), KEPT_MAX);
    assert!(
        kept.fresh(KEEP_MS + 100).is_empty(),
        "a share is told again only for a while"
    );
}

#[test]
fn a_shared_file_is_taken_only_from_the_share_folder_within_the_caps() {
    let dir = share_dir("taken");
    let photo = copy(&dir, "1-0", 100);
    let empty = copy(&dir, "1-1", 0);
    let outside = dir.parent().unwrap().join("secret");
    std::fs::write(&outside, b"not shared").unwrap();
    let json = serde_json::json!([
        { "path": photo, "name": "../../Pictures/Beach #1.JPG", "contentType": "Image/JPEG; q=1" },
        { "path": empty, "name": "empty.txt", "contentType": "text/plain" },
        { "path": outside, "name": "secret", "contentType": "text/plain" },
        { "path": "share/relative", "name": "relative", "contentType": "text/plain" },
        { "name": "no path" },
    ]);
    let files = files_of(&json.to_string());
    assert_eq!(files.len(), 1, "{files:?}");
    assert_eq!(files[0].name, "Beach _1.JPG");
    assert_eq!(files[0].content_type, "image/jpeg");
    assert_eq!(files[0].size, 100, "the size is the copy's own");
    assert!(!empty.exists(), "a copy not taken is deleted");
    assert!(
        outside.exists(),
        "a file outside the share folder is neither taken nor touched"
    );

    // at most FILES_MAX files; the rest's copies deleted
    let many: Vec<serde_json::Value> = (0..FILES_MAX + 2)
        .map(|at| serde_json::json!({ "path": copy(&dir, &format!("2-{at}"), 10), "name": "a", "contentType": "x" }))
        .collect();
    let files = files_of(&serde_json::Value::Array(many).to_string());
    assert_eq!(files.len(), FILES_MAX);
    assert_eq!(files[0].content_type, "application/octet-stream");
    assert!(!dir.join(format!("2-{}", FILES_MAX + 1)).exists());
    assert_eq!(files_of("not json"), Vec::new());
}

// the server's capture#File limit
const _: () = assert!(FILE_MAX == 20 * 1024 * 1024);

#[test]
fn names_and_types_are_cleaned() {
    assert_eq!(clean_name("C:\\Users\\me\\report.pdf"), "report.pdf");
    assert_eq!(clean_name("..hidden"), "hidden");
    assert_eq!(clean_name("  \u{0}"), "file");
    assert_eq!(clean_name(&"n".repeat(500)).chars().count(), 120);
    assert_eq!(clean_name("say \"hi\".txt"), "say _hi_.txt");
    assert_eq!(
        clean_type("application/vnd.openxmlformats-officedocument.wordprocessingml.document"),
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
    );
    for bad in ["", "image", "text/html\r\nX-Evil: 1", "a/b/c", "image/*x"] {
        assert_eq!(clean_type(bad), "application/octet-stream", "{bad:?}");
    }
}

#[test]
fn a_shares_copies_go_when_sent_dropped_or_stale_and_a_failed_one_stays() {
    let dir = share_dir("copies");
    let mut kept = Kept::default();
    let a = copy(&dir, "a", 10);
    let b = copy(&dir, "b", 10);
    let shared = kept
        .add("", "", vec![file(&a, "image/jpeg", 10), file(&b, "image/jpeg", 10)], 0)
        .expect("a share of files alone is kept");
    // a file that failed stays as the share's; the one sent goes
    kept.done(shared.id, &[file(&b, "image/jpeg", 10)]);
    assert!(!a.exists() && b.exists());
    assert_eq!(kept.get(shared.id, 1).map(|left| left.files.len()), Some(1));
    // told only for KEEP_MS, kept for the pick until FILES_KEEP_MS, then its copy goes
    assert!(kept.fresh(KEEP_MS + 1).is_empty());
    assert!(kept.get(shared.id, KEEP_MS + 1).is_some());
    assert!(kept.get(shared.id, FILES_KEEP_MS + 1).is_none());
    assert!(!b.exists());

    // dropped (Cancel): every copy goes
    let c = copy(&dir, "c", 10);
    let dropped = kept.add("", "", vec![file(&c, "image/png", 10)], 0).unwrap();
    kept.done(dropped.id, &[]);
    assert!(!c.exists() && kept.get(dropped.id, 1).is_none());

    // pushed out past KEPT_MAX: its copy goes
    let d = copy(&dir, "d", 10);
    kept.add("", "", vec![file(&d, "image/png", 10)], 0).unwrap();
    for at in 0..KEPT_MAX {
        kept.add("text", "", Vec::new(), at as i64);
    }
    assert!(!d.exists());
}

#[test]
fn images_fit_a_note_within_its_limits_and_go_as_its_files() {
    let dir = share_dir("note");
    let jpeg = file(&copy(&dir, "n1", 3), "image/jpeg", 3);
    assert!(note_fits(std::slice::from_ref(&jpeg)));
    assert!(!note_fits(&[]));
    assert!(
        !note_fits(&[file(&jpeg.path, "application/pdf", 3)]),
        "a PDF goes to Files"
    );
    assert!(!note_fits(&[file(&jpeg.path, "image/heic", 3)]));
    assert!(!note_fits(&[file(&jpeg.path, "image/png", NOTE_IMAGE_MAX + 1)]));
    let four: Vec<SharedFile> = (0..4).map(|_| file(&jpeg.path, "image/png", NOTE_IMAGE_MAX)).collect();
    assert!(!note_fits(&four), "more than the JSON body carries");
    let mut kept = Kept::default();
    let shared = kept.add("A *bold* claim", "", vec![jpeg.clone()], 0).unwrap();
    assert_eq!(told(&shared)["note"], true);
    assert!(
        told(&shared).to_string().find("n1").is_none(),
        "the page never sees a path"
    );
    let body = note_body(&shared, &|_| Ok(vec![1, 2, 3])).unwrap();
    let url = format!("https://shared.invalid/{}/0", shared.id);
    assert_eq!(body["markdown"], format!("A \\*bold\\* claim\n\n![photo.jpg]({url})"));
    assert_eq!(body["images"][0]["url"], url);
    assert_eq!(body["images"][0]["data"], "AQID");
    assert_eq!(body["sourceTitle"], "photo.jpg");
}

/// Share to offers Files only for what `capture#File` keeps: its list of a shared file's types is this one.
#[test]
fn files_are_offered_only_for_the_types_the_server_keeps() {
    let services =
        include_str!("../../../runtime/components/base/framework/service/org/moqui/resource/FileServices.xml");
    let capture = &services[services.find("<service verb=\"capture\" noun=\"File\">").unwrap()..];
    let capture = &capture[..capture.find("</service>").unwrap()];
    let server: Vec<&str> = capture
        .split('\'')
        .collect::<Vec<_>>()
        .windows(2)
        .filter(|pair| pair[1].trim_start().starts_with(": {extension"))
        .map(|pair| pair[0])
        .collect();
    let mut ours: Vec<&str> = FILE_TYPES.to_vec();
    let mut theirs = server.clone();
    ours.sort_unstable();
    theirs.sort_unstable();
    theirs.dedup();
    assert_eq!(ours, theirs, "share.rs FILE_TYPES and capture#File's types");
    assert!(files_keep("image/heic") && !files_keep("video/mp4") && !files_keep("application/zip"));
    assert!(!files_keep("application/octet-stream"));
    let dir = share_dir("types");
    let mut kept = Kept::default();
    let shared = kept
        .add(
            "",
            "",
            vec![
                file(&copy(&dir, "t1", 3), "video/mp4", 3),
                file(&copy(&dir, "t2", 3), "application/pdf", 3),
            ],
            0,
        )
        .unwrap();
    let shown = told(&shared);
    assert_eq!(shown["files"][0]["files"], false, "a video is not kept in Files");
    assert_eq!(shown["files"][1]["files"], true);
}

#[test]
fn a_file_goes_as_one_multipart_part_with_its_fields() {
    let body = multipart(
        "XX",
        &[("contentType", "image/png"), ("fileName", "a.png")],
        ("a\"\r\nb.png", "image/png", b"PNG"),
    );
    let text = String::from_utf8(body).unwrap();
    assert_eq!(
        text,
        "--XX\r\nContent-Disposition: form-data; name=\"contentType\"\r\n\r\nimage/png\r\n\
         --XX\r\nContent-Disposition: form-data; name=\"fileName\"\r\n\r\na.png\r\n\
         --XX\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a___b.png\"\r\nContent-Type: image/png\r\n\r\nPNG\r\n\
         --XX--\r\n"
    );
}
