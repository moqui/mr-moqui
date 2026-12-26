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

//! Reader fidelity, nested members and refusal cases for plans/archive/Document-Reading.md.
use super::*;
use std::io::{Cursor, Write};

fn package(entries: &[(&str, &str)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in entries {
        zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(data.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}
fn read(ext: &str, data: &[u8], range: Value) -> Result<Document> {
    let mut doc = Document {
        range: range.clone(),
        ..Document::default()
    };
    parse(ext, data, &range, &mut doc)?;
    Ok(doc)
}

#[test]
fn paragraphs_tables_and_edits() {
    let word = package(&[(
        "word/document.xml",
        r#"<w:document><w:body>
        <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:t>A &amp; B</w:t></w:p>
        <w:tbl><w:tr><w:tc><w:p><w:del><w:t>old</w:t></w:del><w:t>net</w:t><w:tab/><w:t>42</w:t></w:p></w:tc></w:tr></w:tbl>
        </w:body></w:document>"#,
    )]);
    let doc = read("docx", &word, json!({})).unwrap();
    assert_eq!(doc.parts[0]["text"], "A & B");
    assert_eq!(doc.outline[0]["path"], json!(["s1"]));
    assert_eq!(doc.parts[1]["text"], "net\t42");
    assert_eq!(doc.parts[1]["at"]["cell"], 1);
    assert_eq!(doc.parts[1]["at"]["section"], "s1");
    assert_eq!(
        read("zip", &word, json!({"member":"m1"})).err(),
        Some("unsupportedFormat")
    );
    let odt=package(&[("content.xml","<office:document-content><office:body><text:h>Terms</text:h><text:p>Before<text:tab/>tax</text:p></office:body></office:document-content>")]);
    let doc = read("odt", &odt, json!({"paragraphs":[2,2]})).unwrap();
    assert_eq!(doc.parts[0]["text"], "Before\ttax");
}

#[test]
fn slide_order_hidden_and_notes() {
    let pptx = package(&[
        (
            "ppt/presentation.xml",
            r#"<p:presentation><p:sldId r:id="x"/><p:sldId r:id="y"/></p:presentation>"#,
        ),
        (
            "ppt/_rels/presentation.xml.rels",
            r#"<Relationships>
            <Relationship Id="y" Type="test/slide" Target="slides/slide1.xml"/>
            <Relationship Id="x" Type="test/slide" Target="slides/slide2.xml"/>
            </Relationships>"#,
        ),
        (
            "ppt/slides/slide1.xml",
            r#"<p:sld show="0"><a:p><a:t>hidden</a:t></a:p></p:sld>"#,
        ),
        (
            "ppt/slides/slide2.xml",
            r#"<p:sld><p:sp><p:nvSpPr><p:cNvPr hidden="1"/></p:nvSpPr>
            <a:p><a:t>private shape</a:t></a:p></p:sp><a:p><a:t>first</a:t></a:p></p:sld>"#,
        ),
        (
            "ppt/slides/_rels/slide2.xml.rels",
            r#"<Relationships><Relationship Id="y" Type="test/notesSlide" Target="../notesSlides/n.xml"/></Relationships>"#,
        ),
        ("ppt/notesSlides/n.xml", "<p:notes><a:p><a:t>note</a:t></a:p></p:notes>"),
    ]);
    let doc = read("pptx", &pptx, json!({})).unwrap();
    assert_eq!(doc.parts.len(), 1);
    assert_eq!(doc.parts[0]["text"], "first");
    let full = read("pptx", &pptx, json!({"includeHidden":true,"includeNotes":true})).unwrap();
    assert_eq!(full.parts[1]["at"]["notes"], true);
    assert_eq!(full.parts[2]["at"]["slides"], json!([2, 2]));
    assert_eq!(full.parts[2]["at"]["hidden"], true);
    let odp=package(&[("content.xml","<office:document-content><office:body><draw:page><text:p>First</text:p><presentation:notes><text:p>secret</text:p></presentation:notes></draw:page></office:body></office:document-content>")]);
    let doc = read("odp", &odp, json!({})).unwrap();
    assert_eq!(doc.parts.len(), 1);
    assert_eq!(doc.parts[0]["text"], "First");
}

#[test]
fn chapter_order_and_rtf_skip_embedded_objects() {
    let epub = package(&[
        (
            "META-INF/container.xml",
            r#"<container><rootfile full-path="Book/manifest.opf"/></container>"#,
        ),
        (
            "Book/manifest.opf",
            r#"<package><manifest><item id="x" media-type="application/xhtml+xml" href="chapter.xhtml"/></manifest>
            <spine><itemref idref="x"/></spine></package>"#,
        ),
        (
            "Book/chapter.xhtml",
            r#"<html><body><script>ignore</script><p hidden="hidden">private</p><p style="display: none">ignore</p><p>hello</p></body></html>"#,
        ),
    ]);
    let doc = read("epub", &epub, json!({})).unwrap();
    assert_eq!(doc.parts[0]["text"], "hello");
    let rtf = read(
        "rtf",
        br"{\rtf1\ansi A{\object hidden}\tab \u945? \u946?\par B{\*\unknown omit}}",
        json!({}),
    )
    .unwrap();
    assert_eq!(rtf.parts[0]["text"], "A\tα β");
    assert_eq!(rtf.parts[1]["text"], "B");
    assert_eq!(read("rtf", br"{\rtf1\bin100 x}", json!({})).err(), Some("malformed"));
}

#[test]
fn zip_selects_a_member_and_rejects_aliases_and_overruns() {
    let file = package(&[("a.txt", "first"), ("b.txt", "second")]);
    let doc = read("zip", &file, json!({"member":"m2"})).unwrap();
    assert_eq!(doc.member, Some(("b.txt".to_owned(), b"second".to_vec())));
    let mut doc = Document {
        expanded: EXPANDED - 1,
        ..Document::default()
    };
    assert_eq!(parse("zip", &file, &json!({}), &mut doc), Err("limit"));
    for name in ["../a.txt", "A.txt"] {
        let file = package(&[("a.txt", "x"), (name, "y")]);
        assert_eq!(read("zip", &file, json!({})).err(), Some("malformed"));
    }
    let dtd = package(&[("word/document.xml", "<!DOCTYPE x><document/>")]);
    assert_eq!(read("docx", &dtd, json!({})).err(), Some("malformed"));
}

#[test]
fn tar_gz_and_tgz() {
    let mut builder = tar::Builder::new(Vec::new());
    let mut h = tar::Header::new_gnu();
    h.set_size(3);
    h.set_mode(0o600);
    h.set_cksum();
    builder.append_data(&mut h, "foo.txt", &b"abc"[..]).unwrap();
    let tar = builder.into_inner().unwrap();
    let gz = |input: &[u8]| {
        let mut out = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        out.write_all(input).unwrap();
        out.finish().unwrap()
    };
    for (kind, data) in [("tgz", gz(&tar)), ("tar", tar), ("gz", gz(b"abc"))] {
        assert_eq!(
            read(kind, &data, json!({"member":"m1"})).unwrap().member.unwrap().1,
            b"abc"
        );
    }
}

#[test]
fn message_bodies_and_attachment() {
    let mail=b"From: Ada <a@example.com>\r\nSubject: Budget\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=abc\r\n\r\n--abc\r\nContent-Type: text/plain\r\n\r\nTerms\r\n--abc\r\nContent-Type: text/plain\r\nContent-Disposition: attachment; filename=offer.txt\r\nContent-Transfer-Encoding: base64\r\n\r\nY29zdA==\r\n--abc--\r\n";
    let doc = read("eml", mail, json!({})).unwrap();
    let body = doc.parts[0]["text"].as_str().unwrap();
    assert!(body.contains("Terms") && !body.contains("cost"));
    let doc = read("eml", mail, json!({"member":"m1"})).unwrap();
    assert_eq!(doc.member, Some(("offer.txt".to_owned(), b"cost".to_vec())));
    let mbox=b"From a@example.com Mon Jan  1 00:00:00 2024\nSubject: First\n\nOne\nFrom b@example.com Mon Jan  1 00:00:00 2024\nSubject: Other\n\nTwo\n";
    let doc = read("mbox", mbox, json!({"message":2})).unwrap();
    assert_eq!(doc.parts.len(), 1);
    assert!(doc.parts[0]["text"].as_str().unwrap().contains("Other"));
}

#[test]
fn contacts_without_photos_and_calendar_events() {
    let doc = read(
        "vcf",
        b"BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Ada\r\nPHOTO;VALUE=URI:https://example.com/photo.png\r\nEND:VCARD\r\n",
        json!({}),
    )
    .unwrap();
    let body = doc.parts[0]["text"].as_str().unwrap();
    assert!(body.contains("Ada") && !body.contains("photo"));
    let doc=read("ics",b"BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nSUMMARY:Lunch\r\nDTSTART:20261221T120000Z\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",json!({})).unwrap();
    assert!(doc.parts[0]["text"].as_str().unwrap().contains("Lunch"));
}

#[test]
#[cfg(feature = "xlsx")]
fn formulas_without_saved_values_leave_search_incomplete() {
    for (value, missing) in [("<v>12</v>", false), ("<v/>", true), ("", true)] {
        let xml = format!("<worksheet><c><f>A1*2</f>{value}</c></worksheet>");
        let book = package(&[("xl/worksheets/sheet1.xml", &xml)]);
        let mut doc = Document {
            format: "xlsx".into(),
            ..Document::default()
        };
        check_package(&book, &mut doc).unwrap();
        assert_eq!(!doc.warnings.is_empty(), missing);
    }
}

#[test]
fn directly_hidden_runs_and_sections_are_not_indexed() {
    let word = package(&[(
        "word/document.xml",
        r#"<w:document><w:body><w:p>
        <w:r><w:rPr><w:vanish/></w:rPr><w:t>hidden</w:t></w:r>
        <w:r><w:rPr><w:vanish w:val="false"/></w:rPr><w:t>shown</w:t></w:r>
        <w:r><w:rPr><w:webHidden/></w:rPr><w:t>hidden</w:t></w:r>
        </w:p></w:body></w:document>"#,
    )]);
    let odt = package(&[(
        "content.xml",
        r#"<office:document-content><office:body>
        <text:section text:display="none"><text:p>hidden</text:p></text:section>
        <text:p>before<text:hidden-paragraph/>after</text:p>
        <text:p>shown<text:hidden-text>hidden</text:hidden-text></text:p>
        </office:body></office:document-content>"#,
    )]);
    for (ext, data) in [("docx", word), ("odt", odt)] {
        let doc = read(ext, &data, json!({})).unwrap();
        assert_eq!(doc.parts.len(), 1);
        assert_eq!(doc.parts[0]["text"].as_str().unwrap().trim(), "shown");
        assert!(!doc.warnings.is_empty());
    }
}

/// Read by a process of its own, a document gives what it gives here: its text, its member and its refusal.
#[test]
fn a_document_read_apart_is_the_one_read_here() {
    let docx = package(&[(
        "word/document.xml",
        r#"<w:document xmlns:w="w"><w:body><w:p><w:r><w:t>First ä</w:t></w:r></w:p></w:body></w:document>"#,
    )]);
    let zip = package(&[("inner.rtf", r"{\rtf1 Within}"), ("note.txt", "a\nb")]);
    let mail = b"From: a@example.com\r\nSubject: Hi\r\n\r\nBody\r\n";
    let files: [(&str, &[u8], Value); 7] = [
        ("a.docx", &docx, json!({})),
        ("a.zip", &zip, json!({})),
        ("a.zip", &zip, json!({"range": {"member": "m1"}})),
        ("a.zip", &zip, json!({"range": {"member": "m9"}})),
        ("a.eml", mail, json!({})),
        ("a.docx", b"not a zip", json!({})),
        ("a.docx", &docx, json!({"op": "info"})),
    ];
    for (name, bytes, request) in files {
        let read = || crate::document::read(name, "", bytes, &request, std::sync::Arc::new(|| false));
        let (here, apart) = (read(), crate::apart::tests::apart(read));
        assert_eq!(format!("{here:?}"), format!("{apart:?}"), "{name} {request}");
    }
}
