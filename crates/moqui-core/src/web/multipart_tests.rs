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

fn body(parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    for (headers, data) in parts {
        out.extend_from_slice(b"--XyZ\r\n");
        out.extend_from_slice(headers.as_bytes());
        out.extend_from_slice(b"\r\n\r\n");
        out.extend_from_slice(data);
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(b"--XyZ--\r\n");
    out
}

const TYPE: &str = "multipart/form-data; boundary=XyZ";

#[test]
fn fields_and_files_are_separated_and_keep_their_bytes() {
    let data = body(&[
        (
            "Content-Disposition: form-data; name=\"title\"",
            "Hello \u{e9}".as_bytes(),
        ),
        (
            "Content-Disposition: form-data; name=\"doc\"; filename=\"C:\\tmp\\a b.bin\"\r\nContent-Type: image/png",
            &[0, 1, 2, 13, 10, 45, 45, 255],
        ),
        ("Content-Disposition: form-data; name=\"empty\"", b""),
        ("Content-Disposition: form-data; name=\"title\"", b"again"),
    ]);
    let parsed = parse(TYPE, &data).unwrap();
    assert_eq!(
        parsed.fields,
        vec![
            ("title".to_string(), "Hello \u{e9}".to_string()),
            ("empty".to_string(), String::new()),
            ("title".to_string(), "again".to_string())
        ]
    );
    assert_eq!(parsed.files.len(), 1);
    let file = &parsed.files[0];
    assert_eq!(file.field_name, "doc");
    assert_eq!(file.file_name, "a b.bin");
    assert_eq!(file.content_type, "image/png");
    assert_eq!(file.read_bytes().unwrap(), vec![0, 1, 2, 13, 10, 45, 45, 255]);
}

#[test]
fn an_empty_file_input_posts_nothing_and_quotes_in_names_are_unescaped() {
    let data = body(&[
        (
            "Content-Disposition: form-data; name=\"doc\"; filename=\"\"\r\nContent-Type: application/octet-stream",
            b"",
        ),
        (
            "Content-Disposition: form-data; name=\"a\\\"b\"; filename=\"x\\\\y.txt\"",
            b"t",
        ),
    ]);
    let parsed = parse("multipart/form-data; boundary=\"XyZ\"", &data).unwrap();
    assert!(parsed.fields.is_empty());
    assert_eq!(parsed.files.len(), 1);
    assert_eq!(parsed.files[0].field_name, "a\"b");
    assert_eq!(parsed.files[0].file_name, "y.txt");
    assert_eq!(parsed.files[0].content_type, "application/octet-stream");
}

#[test]
fn a_part_that_looks_like_a_boundary_inside_data_does_not_split() {
    let data = body(&[(
        "Content-Disposition: form-data; name=\"t\"",
        b"line\r\n--Xy not a boundary\r\nend",
    )]);
    let parsed = parse(TYPE, &data).unwrap();
    assert_eq!(parsed.fields[0].1, "line\r\n--Xy not a boundary\r\nend");
}

#[test]
fn bad_bodies_are_errors_not_panics() {
    assert!(parse("multipart/form-data", b"--x\r\n").is_err());
    assert!(parse(TYPE, b"").is_err());
    assert!(parse(
        TYPE,
        b"--XyZ\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\nno end"
    )
    .is_err());
    assert!(parse(TYPE, b"--XyZ\r\nContent-Type: text/plain\r\n\r\ndata\r\n--XyZ--").is_err());
    assert!(parse(TYPE, b"--XyZ junk\r\n").is_err());
    assert!(parse(TYPE, b"--XyZ\r\nContent-Disposition: form-data; name=\"a\"").is_err());
    // The closing marker alone is an empty form.
    assert!(parse(TYPE, b"--XyZ--\r\n").unwrap().fields.is_empty());
}

/// The same body fed in pieces of `size` bytes.
fn fed(data: &[u8], size: usize, spool: Option<Spool>) -> Result<Parsed, MultipartError> {
    let mut reader = MultipartReader::new(TYPE, spool)?;
    for piece in data.chunks(size.max(1)) {
        reader.feed(piece)?;
    }
    reader.finish()
}

#[test]
fn a_body_fed_in_pieces_reads_as_one_in_memory() {
    let file: Vec<u8> = (0..5000u32).map(|n| (n % 251) as u8).collect();
    let data = body(&[
        ("Content-Disposition: form-data; name=\"a\"", b"first"),
        ("Content-Disposition: form-data; name=\"f\"; filename=\"f.bin\"", &file),
        ("Content-Disposition: form-data; name=\"empty\"", b""),
        (
            "Content-Disposition: form-data; name=\"t\"",
            b"line\r\n--Xy not a boundary\r\nx--XyZ- no\r\nend",
        ),
    ]);
    let whole = parse(TYPE, &data).unwrap();
    for size in [1, 2, 3, 5, 7, 13, 64, 1000, data.len()] {
        let parsed = fed(&data, size, None).unwrap();
        assert_eq!(parsed.fields, whole.fields, "pieces of {size}");
        assert_eq!(parsed.files.len(), 1);
        assert_eq!(parsed.files[0].read_bytes().unwrap(), file, "pieces of {size}");
    }
    assert_eq!(whole.fields[2].1, "line\r\n--Xy not a boundary\r\nx--XyZ- no\r\nend");
}

#[test]
fn large_files_are_spooled_with_their_hash_and_removed_when_dropped() {
    let dir = std::env::temp_dir().join(format!("moqui-spool-{}", std::process::id()));
    let spool = Spool {
        dir: dir.clone(),
        memory_limit: 1000,
        field_limit: 100,
        fields_total: usize::MAX,
        memory_total: usize::MAX,
        max_total: u64::MAX,
    };
    let large: Vec<u8> = (0..50_000u32).map(|n| (n * 31 % 253) as u8).collect();
    let data = body(&[
        (
            "Content-Disposition: form-data; name=\"small\"; filename=\"s.txt\"",
            b"small file",
        ),
        (
            "Content-Disposition: form-data; name=\"large\"; filename=\"l.bin\"",
            &large,
        ),
    ]);
    let parsed = fed(&data, 777, Some(spool.clone())).unwrap();
    let (small, big) = (&parsed.files[0], &parsed.files[1]);
    assert!(small.is_in_memory());
    assert!(!big.is_in_memory());
    assert_eq!(big.size(), large.len() as u64);
    assert_eq!(big.sha256(), crate::resource::blob::blob_id(&large));
    assert_eq!(big.read_bytes().unwrap(), large);
    let source = big.source().unwrap();
    assert_eq!(source.read_at(49_990, 100).unwrap(), large[49_990..]);
    let mut read = Vec::new();
    big.reader().unwrap().read_to_end(&mut read).unwrap();
    assert_eq!(read, large);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    drop(source);
    drop(parsed);
    assert_eq!(
        std::fs::read_dir(&dir).unwrap().count(),
        0,
        "the spool file goes with the upload"
    );

    // a field over its limit, and a body cut short in a spooled part, leave nothing
    let field = body(&[("Content-Disposition: form-data; name=\"x\"", &[b'x'; 200])]);
    assert_eq!(
        fed(&field, 50, Some(spool.clone())).unwrap_err(),
        MultipartError::FieldTooLarge("x".to_string(), 100)
    );
    let mut reader = MultipartReader::new(TYPE, Some(spool.clone())).unwrap();
    reader.feed(&data[..data.len() / 2]).unwrap();
    assert!(reader.finish().is_err());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The request owns its spool files: when it ends they go, though a copy of the upload, a source and a stream of it
/// are still held, and each of those then fails to read.
#[test]
fn a_request_end_removes_its_spool_files_while_copies_are_held() {
    let dir = std::env::temp_dir().join(format!("moqui-spool-end-{}", std::process::id()));
    let spool = Spool {
        dir: dir.clone(),
        memory_limit: 100,
        field_limit: 100,
        fields_total: usize::MAX,
        memory_total: usize::MAX,
        max_total: u64::MAX,
    };
    let large = vec![b'z'; 5000];
    let data = body(&[(
        "Content-Disposition: form-data; name=\"large\"; filename=\"l.bin\"",
        &large,
    )]);
    let parsed = std::sync::Arc::new(fed(&data, 1000, Some(spool)).unwrap());
    let copy = parsed.files[0].clone();
    let source = copy.source().unwrap();
    let mut reader = copy.reader().unwrap();
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    drop(ReleaseAtEnd(Some(std::sync::Arc::clone(&parsed))));
    assert_eq!(
        std::fs::read_dir(&dir).unwrap().count(),
        0,
        "the request's end removed the file"
    );
    let gone = "the upload l.bin is no longer available: its request has ended";
    assert_eq!(copy.read_bytes().unwrap_err().message(), gone);
    assert_eq!(source.read_at(0, 10).unwrap_err().message(), gone);
    assert!(copy.source().is_err() && copy.reader().is_err());
    let mut read = Vec::new();
    assert_eq!(reader.read_to_end(&mut read).unwrap_err().to_string(), gone);
    assert_eq!(copy.size(), 5000, "what was taken as it arrived stays");
    drop((parsed, copy, source, reader));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_boundary_is_read_with_or_without_quotes() {
    assert_eq!(boundary_of("multipart/form-data; boundary=abc").as_deref(), Some("abc"));
    assert_eq!(
        boundary_of("multipart/form-data; charset=x; boundary=\"a b\"").as_deref(),
        Some("a b")
    );
    assert_eq!(boundary_of("multipart/form-data"), None);
    assert_eq!(boundary_of("multipart/form-data; boundary="), None);
}

#[test]
fn a_disposition_parameter_is_read_quoted_or_bare() {
    let value = "form-data; name=\"a\\\"b\"; filename=\"x\\\\y.txt\"";
    assert_eq!(disposition_param(value, "name").as_deref(), Some("a\"b"));
    assert_eq!(disposition_param(value, "FileName").as_deref(), Some("x\\y.txt"));
    assert_eq!(disposition_param(value, "size"), None);
    // a semicolon or a parameter inside a quoted value is part of it
    let value = "form-data; name=\"a; filename=b\"; filename=c.txt";
    assert_eq!(disposition_param(value, "name").as_deref(), Some("a; filename=b"));
    assert_eq!(disposition_param(value, "filename").as_deref(), Some("c.txt"));
    assert_eq!(
        disposition_param("form-data;name= bare ;filename=f", "name").as_deref(),
        Some("bare")
    );
    assert_eq!(
        disposition_param("form-data; name=\"open", "name").as_deref(),
        Some("open")
    );
    assert_eq!(
        disposition_param("form-data; name=\"\\n\"", "name").as_deref(),
        Some("\\n")
    );
    assert_eq!(
        disposition_param("form-data; name=\"é\"; x=ü", "x").as_deref(),
        Some("ü")
    );
    assert_eq!(disposition_param("form-data", "name"), None);
    assert_eq!(disposition_param("form-data; name", "name"), None);
}

#[test]
fn programs_are_recognised_by_their_first_bytes() {
    assert!(is_executable(b"MZ\x90\x00"));
    assert!(is_executable(&[0x7f, 0x45, 0x4c, 0x46, 2]));
    assert!(is_executable(&[0xca, 0xfe, 0xba, 0xbe]));
    assert!(is_executable(&[0xcf, 0xfa, 0xed, 0xfe]));
    // The other Mach-O magics from SecurityMisconfigTests. A PNG is not a program.
    assert!(is_executable(&[0xfe, 0xed, 0xfa, 0xce]));
    assert!(is_executable(&[0xfe, 0xed, 0xfa, 0xcf]));
    assert!(is_executable(&[0xce, 0xfa, 0xed, 0xfe]));
    assert!(!is_executable(&[0x89, 0x50, 0x4e, 0x47]));
    assert!(is_executable(b"#!/bin/sh\n"));
    assert!(!is_executable(b"PK\x03\x04"));
    assert!(!is_executable(b"plain text"));
    assert!(!is_executable(b""));
}

/// SEC-RTE-07, SEC-FIL-04: the spool files of the process hold at most `max_total` bytes; an upload that would pass it
/// is refused and leaves no file. A body that is one file (a DAV PUT) is spooled past the memory limit as a part is,
/// and its file goes with the upload.
#[test]
fn the_spool_holds_at_most_its_total_and_a_body_spools_as_a_part_does() {
    let dir = std::env::temp_dir().join(format!("moqui-spool-total-{}", std::process::id()));
    let full = Spool {
        dir: dir.clone(),
        memory_limit: 100,
        field_limit: 100,
        fields_total: usize::MAX,
        memory_total: usize::MAX,
        max_total: 1000,
    };
    let large = vec![b'q'; 3000];
    let data = body(&[(
        "Content-Disposition: form-data; name=\"large\"; filename=\"l.bin\"",
        &large,
    )]);
    assert_eq!(
        fed(&data, 500, Some(full.clone())).unwrap_err(),
        MultipartError::SpoolFull
    );
    let mut put = BodySpool::new(full);
    assert_eq!(put.write(&large).unwrap_err(), MultipartError::SpoolFull);
    drop(put);
    assert_eq!(std::fs::read_dir(&dir).map_or(0, Iterator::count), 0, "nothing left");

    let open = Spool {
        dir: dir.clone(),
        memory_limit: 100,
        field_limit: 100,
        fields_total: usize::MAX,
        memory_total: usize::MAX,
        max_total: u64::MAX,
    };
    let mut put = BodySpool::new(open.clone());
    put.write(&large[..50]).unwrap();
    put.write(&large[50..]).unwrap();
    let file = put.finish("page.html", "text/html").unwrap();
    assert!(!file.is_in_memory());
    assert_eq!((file.size(), file.file_name.as_str()), (3000, "page.html"));
    assert_eq!(file.read_bytes().unwrap(), large);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    drop(file);
    assert_eq!(
        std::fs::read_dir(&dir).unwrap().count(),
        0,
        "the file goes with the upload"
    );
    let mut small = BodySpool::new(open);
    small.write(b"tiny").unwrap();
    assert!(small.finish("t.txt", "text/plain").unwrap().is_in_memory());
    let _ = std::fs::remove_dir_all(&dir);
}

/// SEC-RTE-82: the white space after a boundary is at most `MAX_BOUNDARY_LINE` bytes (it was kept and searched again on
/// each feed, up to the whole upload), the text fields of a request hold at most `fields_total` together, and its file
/// parts keep at most `memory_total` in memory together, the rest spooled. Under each limit the body reads as before.
#[test]
fn a_request_holds_bounded_memory_however_its_parts_are_shaped() {
    let dir = std::env::temp_dir().join(format!("moqui-spool-memory-{}", std::process::id()));
    let spool = Spool {
        dir: dir.clone(),
        memory_limit: 100,
        field_limit: 100,
        // the three fields below with their one-byte names
        fields_total: 253,
        memory_total: 300,
        max_total: u64::MAX,
    };
    let spaced = |spaces: usize| {
        let mut out = b"--XyZ".to_vec();
        out.extend(std::iter::repeat_n(b' ', spaces));
        out.extend_from_slice(b"\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\nv\r\n--XyZ--\r\n");
        out
    };
    assert_eq!(
        fed(&spaced(MAX_BOUNDARY_LINE), 64, Some(spool.clone()))
            .unwrap()
            .fields
            .len(),
        1
    );
    assert_eq!(
        fed(&spaced(MAX_BOUNDARY_LINE + 1), 64, Some(spool.clone())).unwrap_err(),
        MultipartError::Malformed("a boundary line is too long".into())
    );
    assert!(
        fed(&spaced(MAX_BOUNDARY_LINE + 1), 4096, Some(spool.clone())).is_err(),
        "in one piece too"
    );

    let field = |name: &'static str, size: usize| (name, vec![b'f'; size]);
    let form = |fields: &[(&'static str, Vec<u8>)]| {
        let heads: Vec<String> = fields
            .iter()
            .map(|(name, _)| format!("Content-Disposition: form-data; name=\"{name}\""))
            .collect();
        let parts: Vec<(&str, &[u8])> = heads
            .iter()
            .zip(fields)
            .map(|(head, (_, data))| (head.as_str(), data.as_slice()))
            .collect();
        body(&parts)
    };
    let under = form(&[field("a", 100), field("b", 100), field("c", 50)]);
    assert_eq!(fed(&under, 30, Some(spool.clone())).unwrap().fields.len(), 3);
    let over = form(&[field("a", 100), field("b", 100), field("c", 51)]);
    assert_eq!(
        fed(&over, 30, Some(spool.clone())).unwrap_err(),
        MultipartError::FieldTooLarge("c".to_string(), 253)
    );
    // a name counts with the values: a long one is refused at its headers
    let long_name = "n".repeat(254);
    let named = body(&[(
        format!("Content-Disposition: form-data; name=\"{long_name}\"").as_str(),
        b"",
    )]);
    assert_eq!(
        fed(&named, 30, Some(spool.clone())).unwrap_err(),
        MultipartError::FieldTooLarge(long_name, 253)
    );

    let heads: Vec<String> = (0..5)
        .map(|index| format!("Content-Disposition: form-data; name=\"f{index}\"; filename=\"f{index}.bin\""))
        .collect();
    let file = vec![b'b'; 100];
    let parts: Vec<(&str, &[u8])> = heads.iter().map(|head| (head.as_str(), file.as_slice())).collect();
    let parsed = fed(&body(&parts), 40, Some(spool)).unwrap();
    let in_memory: Vec<bool> = parsed.files.iter().map(UploadedFile::is_in_memory).collect();
    assert_eq!(in_memory, [true, true, true, false, false]);
    assert!(parsed
        .files
        .iter()
        .all(|file| file.read_bytes().unwrap() == vec![b'b'; 100]));
    drop(parsed);
    let _ = std::fs::remove_dir_all(&dir);
}

/// An uploaded file's name is its base name with a control character, `#` or `?` made `_`, so a service that puts it in
/// a location writes a file a reference finds again (SEC-PFS-82, SEC-BAP-82).
#[test]
fn an_uploaded_file_name_is_safe_in_a_location() {
    let data = body(&[(
        "Content-Disposition: form-data; name=\"f\"; filename=\"C:\\\\docs\\\\Invoice #12?.pdf\"",
        b"%PDF",
    )]);
    let parsed = parse("multipart/form-data; boundary=\"XyZ\"", &data).unwrap();
    assert_eq!(parsed.files[0].file_name, "Invoice _12_.pdf");
    assert_eq!(safe_file_name("../../a\tb#.txt"), "a_b_.txt");
    assert_eq!(safe_file_name(".."), "..");
    assert_eq!(safe_file_name(""), "");
    assert_eq!(
        UploadedFile::in_memory("f", "C# notes.md", "text/markdown", Vec::new()).file_name,
        "C_ notes.md"
    );
}

/// A file is let by the rules for what arrives as a piece of one only where the pieces are joined and held to them: in the
/// field of that name on that route, and then it is none of `_fileUploadList`, which elFinder keeps every file of.
#[test]
fn only_a_piece_on_its_own_route_waits_for_the_rules() {
    // the start of a zip, which cannot be read as one
    let data = body(&[
        (
            "Content-Disposition: form-data; name=\"chunk\"; filename=\"a.zip\"",
            b"PK\x03\x04 and more",
        ),
        (
            "Content-Disposition: form-data; name=\"note\"; filename=\"b.txt\"",
            b"a text",
        ),
    ]);
    let rules = Rules {
        refuse_archive_links: true,
        remove_image_metadata: false,
        image_max_pixels: None,
    };
    let dir = std::env::temp_dir().join(format!("moqui-spool-piece-{}", std::process::id()));
    let spool = Spool {
        dir: dir.clone(),
        memory_limit: 1000,
        field_limit: 100,
        fields_total: usize::MAX,
        memory_total: usize::MAX,
        max_total: u64::MAX,
    };
    for (path, taken) in [
        ("/apps/BasicComms/Chat/uploadChunk", true),
        ("/apps/BasicComms/Chat/upload", false),
        ("/apps/BasicComms/Chat/uploadChunk/more", false),
        ("/uploadChunk/apps/tools/ElFinder/command", false),
    ] {
        let mut parsed = parse(TYPE, &data).unwrap();
        parsed.arrive(rules, &spool, path);
        assert_eq!(parsed.files[0].refusal().is_none(), taken, "{path}");

        let mut request = crate::web::WebRequest::new("POST", path);
        request.set_header("content-type", TYPE);
        request.body.clone_from(&data);
        let files = match crate::web::parse_body(&request) {
            Ok(read) => read.multipart,
            Err(_) => panic!("{path}: a form with two files"),
        };
        assert!(files.contains_key("chunk") && files.contains_key("note"), "{path}");
        assert!(crate::web::multipart::is_piece("uploadPart", "/qapps/uploadPart"));
        assert!(!crate::web::multipart::is_piece("uploadPart", path));
        let Some(Value::List(all)) = files.get("_fileUploadList") else {
            panic!("{path}: no list of files");
        };
        assert_eq!(all.len(), if taken { 1 } else { 2 }, "{path}");
    }
    let _ = std::fs::remove_dir_all(dir);
}
