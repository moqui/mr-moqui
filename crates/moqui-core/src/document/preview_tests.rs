//! What a preview shows of an archive, a message, a mailbox and a SQLite file, and that a process of its own gives the same.

use std::io::{Cursor, Write};

use super::*;

const MOST: Most = Most {
    rows: 100,
    chars: 50_000,
};

/// The preview, which a process of its own makes the same.
fn shown(name: &str, bytes: &[u8]) -> Result<Preview> {
    let make = || preview(name, bytes, "", MOST);
    let here = make();
    assert_eq!(crate::apart::tests::apart(make), here, "{name} apart");
    here
}

/// The cells of each row, with a space between.
fn listed(rows: &[Vec<Value>]) -> Vec<String> {
    let row = |row: &Vec<Value>| row.iter().map(to_plain_string).collect::<Vec<_>>().join(" ");
    rows.iter().map(row).collect()
}

fn zipped(files: impl Iterator<Item = (String, usize)>) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, size) in files {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        std::io::copy(&mut std::io::Read::take(std::io::repeat(0), size as u64), &mut zip).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn refused(name: &str, bytes: &[u8], request: &Json) -> Option<&'static str> {
    crate::document::decode(name, "", bytes, request, Arc::new(|| false)).err()
}

/// A list unpacks nothing, so the limits of what is unpacked are those of a read alone.
#[test]
fn a_zip_past_the_limits_of_a_read_is_listed() {
    const LARGE: usize = 40 * 1024 * 1024;
    let large = zipped([("a/one.bin".to_string(), LARGE), ("two.bin".to_string(), LARGE)].into_iter());
    let made = shown("large.zip", &large).unwrap();
    assert_eq!((made.kind, made.truncated), ("archive", false));
    assert_eq!(
        listed(&made.rows),
        [format!("a/one.bin {LARGE}"), format!("two.bin {LARGE}")]
    );
    let many = zipped((0..1_001).map(|n| (format!("{n}.txt"), 1)));
    let made = shown("many.zip", &many).unwrap();
    assert_eq!((made.rows.len(), made.truncated), (1_000, true));
    for zip in [&large, &many] {
        for request in [
            json!({}),
            json!({"range": {"member": "m1"}}),
            json!({"op": "info", "range": {"member": "m1"}}),
        ] {
            assert_eq!(refused("a.zip", zip, &request), Some("limit"), "{request}");
        }
    }
    let made = preview("many.zip", &many, "", Most { rows: 100, chars: 7 }).unwrap();
    assert_eq!(
        (listed(&made.rows), made.truncated),
        (vec!["0.txt 1".to_string(), "1. 1".to_string()], true)
    );
    let twice = zipped([("a.txt".to_string(), 1), ("A.txt".to_string(), 1)].into_iter());
    assert_eq!(shown("a.zip", &twice), Err("malformed"));
    assert_eq!(shown("a.doc", &many), Err("unsupportedFormat"));
}

/// As programs write them: with a link, and a long name in an entry of its own. A read refuses both.
#[test]
fn a_tar_is_listed_as_programs_write_it() {
    let long = format!("{}/end.txt", "folder".repeat(30));
    let mut tar = tar::Builder::new(Vec::new());
    let mut header = tar::Header::new_gnu();
    header.set_size(3);
    header.set_mode(0o600);
    tar.append_data(&mut header, &long, &b"abc"[..]).unwrap();
    let mut link = tar::Header::new_gnu();
    link.set_entry_type(tar::EntryType::Symlink);
    link.set_size(0);
    tar.append_link(&mut link, "link", "end.txt").unwrap();
    let tar = tar.into_inner().unwrap();
    let gz = |bytes: &[u8]| {
        let mut out = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        out.write_all(bytes).unwrap();
        out.finish().unwrap()
    };
    for (name, bytes) in [("a.tar", tar.clone()), ("a.tgz", gz(&tar)), ("a.tar.gz", gz(&tar))] {
        let made = shown(name, &bytes).unwrap();
        assert_eq!(listed(&made.rows), [format!("{long} 3")], "{name}");
        assert!(made.truncated, "{name} has a link that is not listed");
    }
    assert_eq!(refused("a.tar", &tar, &json!({})), Some("malformed"));
    let made = shown("dump.sql.gz", &gz(b"abc")).unwrap();
    assert_eq!(
        (listed(&made.rows), made.truncated),
        (vec!["dump.sql 3".to_string()], false)
    );
}

#[test]
fn a_message_is_its_text_and_a_mailbox_its_subjects() {
    let mail = b"From: Ada <a@example.com>\r\nTo: b@example.com\r\nSubject: Budget\r\nMIME-Version: 1.0\r\n\
        Content-Type: multipart/mixed; boundary=abc\r\n\r\n--abc\r\nContent-Type: text/html\r\n\r\n\
        <p>The <b>terms</b></p><script>no()</script><img src=\"https://x.example/i.png\"><p>End</p>\r\n\
        --abc\r\nContent-Type: application/pdf\r\nContent-Disposition: attachment; filename=offer.pdf\r\n\r\nx\r\n--abc--\r\n";
    let made = shown("a.eml", mail).unwrap();
    assert_eq!((made.kind, made.truncated), ("text", false));
    assert_eq!(
        made.text.as_deref(),
        Some(
            "From: a@example.com\nTo: b@example.com\nDate: \nSubject: Budget\nAttachments: offer.pdf\n\nThe terms\nEnd"
        )
    );
    let made = preview("a.eml", mail, "", Most { rows: 1, chars: 9 }).unwrap();
    assert_eq!((made.text.as_deref(), made.truncated), (Some("From: a@e"), true));
    let mbox = |count: usize| -> Vec<u8> {
        let one = |n| format!("From a@example.com Mon Jan  1 00:00:00 2024\nSubject: Note {n}\n\nText\n\n");
        (1..=count).map(one).collect::<String>().into_bytes()
    };
    let made = shown("a.mbox", &mbox(2)).unwrap();
    assert_eq!(made.text.as_deref(), Some("Messages: 2\n\n1. Note 1\n2. Note 2"));
    assert!(!made.truncated);
    // past what is read, all are counted
    let made = shown("a.mbox", &mbox(1_500)).unwrap();
    let text = made.text.unwrap();
    assert!(
        text.starts_with("Messages: 1500\n") && text.ends_with("\n200. Note 200"),
        "{text}"
    );
    assert!(made.truncated);
    assert_eq!(refused("a.mbox", &mbox(1_500), &json!({})), Some("limit"));
}

/// A document is its text, and one that does not open says why, a workbook too.
#[test]
fn a_document_is_its_text_or_says_why_not() {
    let text = br"{\rtf1 One\par Two\par}";
    let made = shown("a.rtf", text).unwrap();
    assert_eq!(
        (made.kind, made.text.as_deref(), made.truncated),
        ("text", Some("One\nTwo"), false)
    );
    let made = preview("a.rtf", text, "", Most { rows: 1, chars: 5 }).unwrap();
    assert_eq!((made.text.as_deref(), made.truncated), (Some("One\nT"), true));
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("word/document.xml", zip::write::SimpleFileOptions::default())
        .unwrap();
    let body = "<w:p><w:t>One</w:t></w:p><w:tbl><w:tr><w:tc><w:p><w:t>Two</w:t></w:p></w:tc></w:tr></w:tbl>";
    write!(zip, "<w:document><w:body>{body}</w:body></w:document>").unwrap();
    let made = shown("a.docx", &zip.finish().unwrap().into_inner()).unwrap();
    assert_eq!((made.text.as_deref(), made.truncated), (Some("One\nTwo"), false));
    let mut kinds = vec!["docx", "odt", "pptx", "odp", "epub"];
    if cfg!(feature = "xlsx") {
        kinds.extend(["xlsx", "xlsm", "xlsb", "ods"]);
    }
    for kind in kinds {
        let name = format!("a.{kind}");
        assert_eq!(shown(&name, b"PK\x03\x04 and no more"), Err("malformed"), "{name}");
    }
}

#[cfg(feature = "sqlite")]
#[test]
fn a_table_is_shown_as_a_sheet_with_its_columns_in_order() {
    let ctx = crate::context::ExecutionContextFactory::test_context();
    let _entered = ctx.enter();
    let path = ctx
        .factory()
        .runtime_dir()
        .join(format!("sample-preview-{}.sqlite", std::process::id()));
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch(
        "CREATE TABLE stock (size INTEGER, item TEXT, photo BLOB, price REAL);
         INSERT INTO stock VALUES (3, 'cup', X'00', 1.5), (NULL, printf('%.*c', 2000, 'w'), NULL, 2), (5, 'x', NULL, 3);
         CREATE TABLE bins (b TEXT, a TEXT); INSERT INTO bins VALUES (1, 2); CREATE TABLE void (x); CREATE VIEW v AS SELECT 1;",
    )
    .unwrap();
    drop(db);
    let bytes = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    // the first table, also for one that is not there any more
    for table in ["", "gone"] {
        let made = preview("a.db", &bytes, table, MOST).unwrap();
        assert_eq!(made.sheets, ["bins", "stock", "void"]);
        assert_eq!(made.sheet.as_deref(), Some("bins"));
        assert_eq!(
            (listed(&made.rows), made.truncated),
            (vec!["b a".to_string(), "1 2".to_string()], false)
        );
    }
    assert_eq!(listed(&preview("a.db", &bytes, "void", MOST).unwrap().rows), ["x"]);
    let make = || preview("a.db", &bytes, "stock", Most { rows: 2, ..MOST });
    let made = make().unwrap();
    assert_eq!(
        listed(&made.rows),
        [
            "size item photo price".to_string(),
            "3 cup [blob omitted] 1.5".to_string(),
            format!(" {}  2.0", "w".repeat(CELL))
        ]
    );
    assert!(made.truncated);
    assert_eq!(crate::apart::tests::apart(make), Ok(made));
    assert_eq!(preview("a.db", b"none", "", MOST), Err("malformed"));
}
