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
    // LibreOffice hides a slide by its style
    let odp = package(&[(
        "content.xml",
        r#"<office:document-content><office:automatic-styles><style:style style:name="dp1"><style:drawing-page-properties/></style:style><style:style style:name="dp2"><style:drawing-page-properties presentation:visibility="hidden"/></style:style></office:automatic-styles><office:body><draw:page draw:style-name="dp2"><text:p>secret</text:p></draw:page><draw:page draw:style-name="dp1"><text:p>Second</text:p></draw:page></office:body></office:document-content>"#,
    )]);
    let doc = read("odp", &odp, json!({})).unwrap();
    assert_eq!(doc.parts.len(), 1);
    assert_eq!(doc.parts[0]["text"], "Second");
    assert_eq!(doc.parts[0]["at"]["slides"], json!([2, 2]));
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

/// A book of one chapter, its manifest and its chapter with the document types given, and the parts given besides.
fn book(types: [&str; 2], body: &str, more: &[(&str, &str)]) -> Vec<u8> {
    let [of_manifest, of_chapter] = types;
    let manifest = format!(
        r#"{of_manifest}<package><manifest><item id="x" media-type="application/xhtml+xml" href="c.xhtml"/></manifest>
        <spine><itemref idref="x"/></spine></package>"#
    );
    let chapter = format!("<?xml version=\"1.0\"?>\n{of_chapter}<html><head/><body>{body}</body></html>");
    let mut parts = vec![
        (
            "META-INF/container.xml",
            r#"<container><rootfile full-path="Book/m.opf"/></container>"#,
        ),
        ("Book/m.opf", &manifest),
        ("Book/c.xhtml", &chapter),
    ];
    parts.extend(more);
    package(&parts)
}

fn texts(doc: &Document) -> Vec<&str> {
    doc.parts.iter().map(|part| part["text"].as_str().unwrap()).collect()
}

/// A chapter is XHTML, which names its document type: the type is never fetched, and its entities are HTML's own. A
/// type that declares anything itself is refused.
#[test]
fn a_book_names_its_document_types_and_declares_nothing_in_them() {
    let body = r#"<p title="caf&eacute;">a&nbsp;b&mdash;c &#233; &amp;</p><p>an <s>old</s> price</p>"#;
    for doctype in [
        "",
        "<!DOCTYPE html>",
        r#"<!DOCTYPE html PUBLIC "-//W3C//DTD XHTML 1.1//EN" "http://www.w3.org/TR/xhtml11/DTD/xhtml11.dtd">"#,
    ] {
        let doc = read("epub", &book([doctype, doctype], body, &[]), json!({})).unwrap();
        assert_eq!(texts(&doc), ["a\u{a0}b\u{2014}c é &", "an old price"], "{doctype}");
    }
    for doctype in [
        r#"<!DOCTYPE html [<!ENTITY x "y">]>"#,
        r#"<!DOCTYPE html [<!ENTITY x SYSTEM "file:///etc/passwd">]>"#,
        r#"<!DOCTYPE html SYSTEM "a.dtd" [ ]>"#,
    ] {
        let of_manifest = book([doctype, ""], "<p>a</p>", &[]);
        assert_eq!(
            read("epub", &of_manifest, json!({})).err(),
            Some("malformed"),
            "{doctype}"
        );
        // a chapter's own fault leaves out the chapter
        let doc = read("epub", &book(["", doctype], "<p>&x;</p>", &[]), json!({})).unwrap();
        assert!(doc.parts.is_empty(), "{doctype}: {:?}", doc.parts);
        assert_eq!(doc.warnings, ["Part 1 could not be read"], "{doctype}");
    }
    for body in ["<p>&unheard;</p>", "<!DOCTYPE html><p>late</p>"] {
        let doc = read("epub", &book(["", ""], body, &[]), json!({})).unwrap();
        assert!(doc.parts.is_empty(), "{body}: {:?}", doc.parts);
    }
    // an Office part names none
    for doctype in ["<!DOCTYPE x>", r#"<!DOCTYPE x [<!ENTITY y "z">]>"#] {
        let text = format!("{doctype}<w:document><w:body><w:p><w:t>a</w:t></w:p></w:body></w:document>");
        let word = package(&[("word/document.xml", text.as_str())]);
        assert_eq!(read("docx", &word, json!({})).err(), Some("malformed"), "{doctype}");
    }
}

/// `encryption.xml` also lists the fonts that a book only obscures. Any other algorithm, or none named, is a protected book.
#[test]
fn a_book_with_obscured_fonts_is_no_protected_one() {
    let read_with = |methods: &str| {
        let list = format!("<encryption>{methods}</encryption>");
        read(
            "epub",
            &book(["", ""], "<p>hello</p>", &[("META-INF/encryption.xml", list.as_str())]),
            json!({}),
        )
        .map(|doc| texts(&doc).join("|"))
    };
    let data = |algorithm: &str| {
        format!(
            r#"<enc:EncryptedData><enc:EncryptionMethod Algorithm="{algorithm}"/><enc:CipherData>
            <enc:CipherReference URI="Book/f.otf"/></enc:CipherData></enc:EncryptedData>"#
        )
    };
    let font = data("http://www.idpf.org/2008/embedding");
    let adobe = data("http://ns.adobe.com/pdf/enc#RC");
    let aes = data("http://www.w3.org/2001/04/xmlenc#aes256-cbc");
    assert_eq!(read_with(&format!("{font}{adobe}")), Ok("hello".to_string()));
    for protected in [
        format!("{font}{aes}"),
        format!("{font}<enc:EncryptedData><enc:CipherData/></enc:EncryptedData>"),
        "<enc:EncryptedKey><enc:EncryptionMethod Algorithm=\"rsa\"/></enc:EncryptedKey>".to_string(),
    ] {
        assert_eq!(read_with(&protected), Err("encrypted"), "{protected}");
    }
}

/// RTF writes the usual quotes and the bullet as words, and has a page's header, footer and notes within its body.
#[test]
fn rtf_quotes_are_text_and_headers_and_notes_are_not() {
    let doc = read(
        "rtf",
        br"{\rtf1\ansi{\header Confidential\par}{\headerf First}{\footerr Page 1\par}
\ldblquote It\rquote s\rdblquote  \lquote so\rquote{\super\chftn}{\footnote\pard{\super\chftn} See B.\par}.\par
\bullet\tab one\emdash two\par}",
        json!({}),
    )
    .unwrap();
    assert_eq!(texts(&doc), ["“It’s” ‘so’.", "•\tone—two"]);
    assert_eq!(doc.warnings, ["Headers, footers and note parts were omitted"]);
}

/// Text that ends a paragraph, is hidden, or is written in a way of its own, as other programs have it.
#[test]
fn rtf_of_other_programs_is_read_whole() {
    let doc = read(
        "rtf",
        b"{\\rtf1\\ansi{\\fonttbl\\f0\\fcharset204 Arial;\\f1\\fcharset2 Symbol;}\\f0 \\'cf\\'f0\\f1 \\'b7\\u-3913?\\
\\plain{\\v no}\\v no\\plain yes{\\deleted gone}{\\xe {\\v term}}\\
A{\\shp{\\*\\shpinst{\\sp{\\sn a}{\\sv 1}}{\\shptxt in a box\\par}}{\\shprslt again}}\\
\\intbl b\\nestcell{\\*\\nesttableprops\\nestrow}{\\nonesttables\\par}c\\cell\\row}\0",
        json!({}),
    )
    .unwrap();
    assert_eq!(texts(&doc), ["Пр••", "yes", "in a box", "A", "b\t\nc\t\n"]);
    assert_eq!(doc.warnings, [""; 0]);
    let doc = read("rtf", br"{\rtf1\ansicpg437 \'81}", json!({})).unwrap();
    assert_eq!(doc.warnings, ["Unsupported code page read as Windows-1252"]);
}

/// A list of tab stops holds no tab, and a run of spaces in ODF is an element with their count.
#[test]
fn tab_stops_are_no_tabs_and_counted_spaces_are_spaces() {
    let word = package(&[(
        "word/document.xml",
        r#"<w:document><w:body><w:p><w:pPr><w:tabs><w:tab w:val="left" w:pos="720"/><w:tab w:val="right" w:pos="9000"/>
        </w:tabs></w:pPr><w:r><w:t>a</w:t><w:tab/><w:t>b</w:t></w:r></w:p></w:body></w:document>"#,
    )]);
    assert_eq!(texts(&read("docx", &word, json!({})).unwrap()), ["a\tb"]);
    let slides = package(&[
        (
            "ppt/presentation.xml",
            r#"<p:presentation><p:sldId r:id="x"/></p:presentation>"#,
        ),
        (
            "ppt/_rels/presentation.xml.rels",
            r#"<Relationships><Relationship Id="x" Type="test/slide" Target="slides/slide1.xml"/></Relationships>"#,
        ),
        (
            "ppt/slides/slide1.xml",
            r#"<p:sld><a:p><a:pPr><a:tabLst><a:tab pos="1"/><a:tab pos="2"/></a:tabLst></a:pPr>
            <a:r><a:t>a	b</a:t></a:r></a:p></p:sld>"#,
        ),
    ]);
    assert_eq!(texts(&read("pptx", &slides, json!({})).unwrap()), ["a\tb"]);
    for (count, spaces) in [
        ("", 1),
        (r#" text:c="3""#, 3),
        (r#" text:c="0""#, 0),
        (r#" text:c="x""#, 1),
    ] {
        let content = format!(
            "<office:document-content><office:body><text:p>a<text:s{count}/>b</text:p></office:body></office:document-content>"
        );
        let doc = read("odt", &package(&[("content.xml", content.as_str())]), json!({})).unwrap();
        assert_eq!(texts(&doc), [format!("a{}b", " ".repeat(spaces))], "{count}");
    }
    // a count that no person typed makes no text of its size
    let content = "<office:document-content><office:body><text:p>a<text:s text:c=\"4000000000\"/>b</text:p></office:body></office:document-content>";
    let doc = read("odt", &package(&[("content.xml", content)]), json!({})).unwrap();
    assert!(texts(&doc)[0].len() < 2_000);
}

/// A protected Office file is an OLE file that holds the package encrypted, and says so whatever process reads it.
#[test]
fn a_protected_file_is_said_to_be_one() {
    let entry = |name: &str| {
        let mut entry: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        entry.resize(128, 0);
        entry
    };
    let ole = |names: &[&str]| {
        let mut file = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1".to_vec();
        file.resize(512, 0);
        file.extend(names.iter().flat_map(|name| entry(name)));
        file
    };
    let wrapped = ole(&["Root Entry", "EncryptionInfo", "EncryptedPackage"]);
    let old = ole(&["Root Entry", "WordDocument"]);
    let open = package(&[
        ("META-INF/manifest.xml", "<manifest><encryption-data/></manifest>"),
        ("content.xml", "<x/>"),
    ]);
    for (name, bytes, reason) in [
        ("a.docx", &wrapped, "encrypted"),
        ("a.xlsx", &wrapped, "encrypted"),
        ("a.pptx", &wrapped, "encrypted"),
        ("a.docx", &old, "unsupportedFormat"),
        ("a.doc", &wrapped, "unsupportedFormat"),
        ("a.odt", &open, "encrypted"),
        #[cfg(feature = "xlsx")]
        ("a.ods", &open, "encrypted"),
    ] {
        // below the places for readers, which the tests beside this one take
        let read = || crate::document::decode(name, "", bytes, &json!({}), std::sync::Arc::new(|| false)).err();
        assert_eq!(read(), Some(reason), "{name}");
        assert_eq!(crate::apart::tests::apart(read), Some(reason), "{name} apart");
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
