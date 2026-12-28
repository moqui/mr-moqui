//! Office files made a page (plans/File-Opening.md, steps A5 and A6): what of each is kept, and what is told of the rest.

use super::*;

/// A part that names others: id, the last word of the type, target, and whether it is outside the file.
#[cfg(feature = "image")]
fn relations(list: &[(&str, &str, &str, bool)]) -> String {
    let list: String = list
        .iter()
        .map(|(id, kind, target, external)| {
            let mode = if *external { " TargetMode=\"External\"" } else { "" };
            format!(r#"<Relationship Id="{id}" Type="http://x.example/{kind}" Target="{target}"{mode}/>"#)
        })
        .collect();
    format!("<Relationships>{list}</Relationships>")
}

/// A paragraph with these properties and runs.
fn p(properties: &str, runs: &str) -> String {
    format!("<w:p><w:pPr>{properties}</w:pPr>{runs}</w:p>")
}

#[cfg(feature = "image")]
fn style(id: &str) -> String {
    format!(r#"<w:pStyle w:val="{id}"/>"#)
}

#[cfg(feature = "image")]
fn list(number: u32, level: u32) -> String {
    format!(r#"<w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="{number}"/></w:numPr>"#)
}

/// A run with these properties and this text.
fn r(properties: &str, text: &str) -> String {
    format!(r#"<w:r><w:rPr>{properties}</w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>"#)
}

fn word(body: &str, parts: &[(&str, &[u8])]) -> Vec<u8> {
    let body = format!("<w:document><w:body>{body}</w:body></w:document>");
    let mut all = vec![("word/document.xml", body.as_bytes())];
    all.extend_from_slice(parts);
    zipped(&all)
}

#[cfg(feature = "image")]
const STYLES: &str = r#"<w:styles>
    <w:style w:type="paragraph" w:default="1" w:styleId="Standard"><w:name w:val="Normal"/></w:style>
    <w:style w:type="paragraph" w:styleId="Titel"><w:name w:val="Title"/><w:rPr><w:b/></w:rPr></w:style>
    <w:style w:type="paragraph" w:styleId="berschrift1"><w:name w:val="heading 1"/>
        <w:pPr><w:numPr><w:numId w:val="3"/></w:numPr></w:pPr><w:rPr><w:b/></w:rPr></w:style>
    <w:style w:type="paragraph" w:styleId="Own"><w:name w:val="Own"/><w:basedOn w:val="berschrift1"/>
        <w:pPr><w:outlineLvl w:val="2"/></w:pPr></w:style>
    <w:style w:type="paragraph" w:styleId="NoHead"><w:name w:val="TOC Heading"/><w:basedOn w:val="berschrift1"/>
        <w:pPr><w:numPr><w:numId w:val="0"/></w:numPr><w:outlineLvl w:val="9"/></w:pPr></w:style>
    <w:style w:type="paragraph" w:styleId="Dots"><w:name w:val="List Bullet"/><w:pPr><w:numPr><w:numId w:val="2"/></w:numPr></w:pPr></w:style>
    <w:style w:type="paragraph" w:styleId="Strong"><w:name w:val="Lead"/><w:rPr><w:b/>
        <w:rPrChange><w:rPr><w:i/></w:rPr></w:rPrChange></w:rPr></w:style>
    <w:style w:type="paragraph" w:styleId="Q"><w:name w:val="Quote"/><w:rPr><w:i/></w:rPr></w:style>
    <w:style w:type="paragraph" w:styleId="Pre"><w:name w:val="HTML Preformatted"/></w:style>
    <w:style w:type="paragraph" w:styleId="LP"><w:name w:val="List Paragraph"/></w:style>
    <w:style w:type="character" w:styleId="Fett"><w:name w:val="Strong"/><w:rPr><w:b/></w:rPr></w:style>
    <w:style w:type="character" w:styleId="Loop"><w:name w:val="Loop"/><w:basedOn w:val="Loop"/></w:style>
    </w:styles>"#;

#[cfg(feature = "image")]
/// Numbers 1 and 4 share theirs, 4 from 7 on; 2 is of points; 3 of headings; 5 is a numbering style's, 6 as a contract has them.
const NUMBERS: &str = r#"<w:numbering>
    <w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl>
        <w:lvl w:ilvl="1"><w:numFmt w:val="bullet"/><w:lvlText w:val="o"/></w:lvl></w:abstractNum>
    <w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/></w:lvl>
        <w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%2)"/></w:lvl></w:abstractNum>
    <w:abstractNum w:abstractNumId="2"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="upperRoman"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum>
    <w:abstractNum w:abstractNumId="3"><w:numStyleLink w:val="None"/></w:abstractNum>
    <w:abstractNum w:abstractNumId="4"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl>
        <w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1.%2"/></w:lvl>
        <w:lvl w:ilvl="2"><w:start w:val="1"/><w:numFmt w:val="lowerLetter"/><w:lvlText w:val="(%3)"/></w:lvl></w:abstractNum>
    <w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num><w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num>
    <w:num w:numId="3"><w:abstractNumId w:val="2"/></w:num>
    <w:num w:numId="4"><w:abstractNumId w:val="0"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="7"/></w:lvlOverride></w:num>
    <w:num w:numId="5"><w:abstractNumId w:val="3"/></w:num><w:num w:numId="6"><w:abstractNumId w:val="4"/></w:num></w:numbering>"#;

#[cfg(feature = "image")]
#[test]
fn a_word_document_keeps_its_structure() {
    let field = |instruction: &str, shown: &str| {
        format!(
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>{instruction}</w:instrText></w:r>
            <w:r><w:fldChar w:fldCharType="separate"/></w:r>{shown}<w:r><w:fldChar w:fldCharType="end"/></w:r>"#
        )
    };
    let picture = |id: &str, said: &str| {
        format!(
            r#"<w:r><w:drawing><wp:inline><wp:docPr id="1" name="n" descr="{said}"/><a:graphic><pic:pic><a:blip r:embed="{id}"/></pic:pic>
            </a:graphic></wp:inline></w:drawing></w:r>"#
        )
    };
    let cell = |properties: &str, inside: &str| format!("<w:tc><w:tcPr>{properties}</w:tcPr>{inside}</w:tc>");
    let boxed = format!(
        "<w:r><mc:AlternateContent><mc:Choice Requires=\"wps\"><w:drawing><w:txbxContent>{0}</w:txbxContent></w:drawing></mc:Choice>\
         <mc:Fallback><w:pict><w:txbxContent>{0}</w:txbxContent></w:pict></mc:Fallback></mc:AlternateContent></w:r>",
        p("", &r("", "In the box"))
    );
    let ink = format!(
        "<mc:AlternateContent><mc:Choice Requires=\"wpi\"><w:contentPart/></mc:Choice><mc:Fallback>{}</mc:Fallback></mc:AlternateContent>",
        picture("a", "Signed")
    );
    let body = [
        p("", &r("", "Draft")),
        p(&style("Titel"), &(r("", "Our ") + &r("<w:i/>", "terms"))),
        format!(
            r#"<w:sdt><w:sdtPr><w:docPartObj><w:docPartGallery w:val="Table of Contents"/></w:docPartObj></w:sdtPr>
            <w:sdtContent>{}</w:sdtContent></w:sdt>"#,
            p(&style("NoHead"), &r("", "Inhalt"))
        ),
        p("", &field("TOC \\o", &r("", "Money 1"))),
        p(&style("berschrift1"), &r("", "Money")),
        p(
            "",
            &(r("<w:b/>", "He") + &r(r#"<w:b w:val="1"/><w:color/>"#, "llo ") + &r(r#"<w:rStyle w:val="Fett"/>"#, "you") + &r("", " &amp; ")
                + &r(r#"<w:rStyle w:val="Fett"/><w:b w:val="0"/><w:strike/>"#, "me") + &r("<w:vanish/>", "secret")
                + r#"<w:r><w:tab/><w:t>x</w:t><w:noBreakHyphen/><w:t>y</w:t><w:br/><w:sym w:font="Wingdings" w:char="F0FC"/>
                <w:sym w:font="Wingdings" w:char="F021"/></w:r>"#),
        ),
        p(&style("Strong"), &(r("", "All ") + &r(r#"<w:rStyle w:val="Fett"/>"#, "but"))),
        p(
            r#"<w:pPrChange><w:pPr><w:pStyle w:val="berschrift1"/></w:pPr></w:pPrChange>"#,
            &format!(
                "<w:ins>{}</w:ins><w:del>{}</w:del><w:hyperlink r:id=\"web\" w:anchor=\"p2\">{}</w:hyperlink>{}<w:hyperlink w:anchor=\"_Toc1\">{}</w:hyperlink>",
                r("", "New. "),
                r("", "Old. "),
                r("", "Our ") + &r("<w:b/>", "site"),
                r("", " ") + &field(r#" HYPERLINK "https://x.example/a?b=1" \o "tip" "#, &r("", "there")) + &r("", " "),
                r("", "below"),
            ),
        ),
        p(&list(1, 0), &r("", "one")),
        p(&style("Dots"), &r("", "point")),
        p(&list(2, 1), &r("", "first of it")),
        p(&list(2, 1), &r("", "second")),
        p("", &r("", "Between")),
        p(&list(1, 0), &r("", "two")),
        p(&list(1, 1), &r("", "under it")),
        p(&style("LP"), &r("", "more")),
        p(&list(4, 0), &r("", "seven")),
        p(&list(5, 0), &r("", "of a style that is gone")),
        p(&style("Own"), &r("", "Deep")),
        p(&list(6, 0), &r("", "clause")),
        p(&list(6, 1), &r("", "part")),
        p(&list(6, 2), &r("", "piece")),
        p(&style("Q"), &r("", "Quoted")),
        p(&style("Q"), &r("", "twice")),
        p(&style("Pre"), &r("", "if x {")),
        p(&style("Pre"), &r("", "    <w:tab/>y")).replace("<w:tab/>", ""),
        format!(
            "<w:tbl><w:tr>{}{}</w:tr><w:tr>{}{}{}</w:tr><w:tr>{}{}{}</w:tr><w:tr><w:trPr><w:del/></w:trPr>{}</w:tr></w:tbl>",
            cell(r#"<w:gridSpan w:val="2"/>"#, &p("", &r("", "wide"))),
            cell("", "<w:p/>"),
            cell(r#"<w:vMerge w:val="restart"/>"#, &p("", &r("", "tall"))),
            cell("", &(p("", &r("", "a|b")) + &p(&list(4, 0), &r("", "eight")))),
            cell("", &p("", &picture("a", "In a cell"))),
            cell("<w:vMerge/>", &p("", &r("", "covered"))),
            cell("", &format!("<w:tbl><w:tr>{}</w:tr></w:tbl><w:p/>", cell("", &p("", &r("", "nested"))))),
            cell("", &p("", &r("", "z"))),
            cell("", &p("", &r("", "gone"))),
        ),
        p(
            "",
            &(r("", "Noted") + r#"<w:r><w:footnoteReference w:id="2"/></w:r><w:r><w:endnoteReference w:id="2"/></w:r>"#
                + "<w:r><w:commentReference w:id=\"0\"/></w:r>" + &boxed + &r("", " here") + &ink),
        ),
        p("", &(picture("emf", "Plan") + &picture("none", "Lost") + "<w:r><w:object><v:imagedata r:id=\"a\"/></w:object></w:r>")),
        p("", r#"<m:oMath><m:f><m:num><m:r><m:t>1</m:t></m:r></m:num><m:den><m:r><m:t>2</m:t></m:r></m:den></m:f></m:oMath>"#),
        r#"<w:p><w:r><w:pict><v:rect o:hr="t"/></w:pict></w:r></w:p>"#.to_string(),
        p("", &r("", "End")),
        r#"<w:sectPr><w:headerReference r:id="h"/></w:sectPr>"#.to_string(),
    ]
    .concat();
    let named = relations(&[
        ("s", "styles", "styles.xml", false),
        ("n", "numbering", "/word/numbering.xml", false),
        ("f", "footnotes", "footnotes.xml", false),
        ("e", "endnotes", "endnotes.xml", false),
        ("h", "header", "header1.xml", false),
        ("a", "image", "media/Image 1.png", false),
        ("emf", "image", "media/plan.emf", false),
        ("web", "hyperlink", "https://x.example/", true),
    ]);
    let part = |kind: &str, text: &str| {
        format!(
            r#"<w:{kind}s><w:{kind} w:type="separator" w:id="0"><w:p><w:r><w:separator/></w:r></w:p></w:{kind}>
            <w:{kind} w:id="2">{text}</w:{kind}><w:{kind} w:id="3">{text}</w:{kind}></w:{kind}s>"#
        )
    };
    let foot = part(
        "footnote",
        &p(
            "",
            &(r("", " See ") + &format!("<w:hyperlink r:id=\"x\">{}</w:hyperlink>", r("", "it"))),
        ),
    );
    let end = part("endnote", &(p("", &r("", "Last")) + &p("", &r("", "of all"))));
    let foot_named = relations(&[("x", "hyperlink", "mailto:a@x.example", true)]);
    let root = relations(&[
        ("d", "officeDocument", "word/document.xml", false),
        ("c", "core-properties", "docProps/core.xml", false),
    ]);
    let one = png(1);
    let file = word(
        &body,
        &[
            ("_rels/.rels", root.as_bytes()),
            ("docProps/core.xml", b"<x><dc:title>Other</dc:title></x>"),
            ("word/_rels/document.xml.rels", named.as_bytes()),
            ("word/styles.xml", STYLES.as_bytes()),
            ("word/numbering.xml", NUMBERS.as_bytes()),
            ("word/footnotes.xml", foot.as_bytes()),
            ("word/_rels/footnotes.xml.rels", foot_named.as_bytes()),
            ("word/endnotes.xml", end.as_bytes()),
            (
                "word/header1.xml",
                b"<w:hdr><w:p><w:r><w:t>Secret firm</w:t></w:r></w:p></w:hdr>",
            ),
            ("word/media/Image 1.png", &one),
            ("word/media/plan.emf", b"\x01\0\0\0"),
        ],
    );
    let made = made("a.docx", &file).unwrap();
    assert_eq!((made.format.as_str(), made.title.as_str()), ("docx", "Our terms"));
    assert_eq!(
        made.sections[0].markdown,
        "Draft\n\n# Our *terms*\n\n# Money\n\n**Hello you** & ~~me~~ x-y  \n✓\n\n**All** but\n\n\
         New. [Our **site**](https://x.example/#p2) [there](https://x.example/a?b=1) below\n\n\
         1. one\n\n- point\n  1. first of it\n  2. second\n\nBetween\n\n2. two\n   - under it\n\n     more\n\n7) seven\n\n\
         of a style that is gone\n\n### Deep\n\n1. clause\n   1. part\n      1. piece\n\n> Quoted\n>\n> twice\n>\n\n\
         ```\nif x {\n    y\n```\n\n\
         | wide |  |  |\n| --- | --- | --- |\n| tall | a\\|b<br>8. eight | ![In a cell](_attachments/image-1.png) |\n\
         |  | nested | z |\n\n\
         Noted\\[1\\]\\[2\\] here![Signed](_attachments/image-1.png)\n\nIn the box\n\nPlanLost\n\n1/2\n\n---\n\nEnd\n\n\
         ---\n\n1. See [it](mailto:a@x.example)\n2. Last\n\n   of all\n"
    );
    assert_eq!(filenames(&made), ["image-1.png"]);
    assert_eq!(
        notes(&made),
        [
            ("comments", 1),
            ("deleted", 2),
            ("equations", 1),
            ("headers", 1),
            ("headingNumbers", 2),
            ("hidden", 1),
            ("linksAsWords", 1),
            ("numbering", 2),
            ("objects", 1),
            ("picturesMissing", 1),
            ("picturesRefused", 1),
            ("symbols", 1),
        ]
    );
    let apart = crate::apart::tests::apart(|| super::made("a.docx", &file));
    assert_eq!(apart, Ok(made));
}

/// A file with its main part elsewhere, or without a part it can do without, is read; one that ends within a field, which
/// may have hidden the rest of it, is not.
#[test]
fn a_word_document_that_lacks_a_part() {
    let text = "<w:document><w:body><w:p><w:pPr><w:pStyle w:val=\"Heading1\"/></w:pPr><w:r><w:t>A</w:t></w:r></w:p></w:body></w:document>";
    let root =
        r#"<Relationships><Relationship Id="d" Type="t/officeDocument" Target="/word/document2.xml"/></Relationships>"#;
    let named = r#"<Relationships><Relationship Id="s" Type="t/styles" Target="styles.xml"/></Relationships>"#;
    let file = zipped(&[
        ("_rels/.rels", root.as_bytes()),
        ("word/document2.xml", text.as_bytes()),
        ("word/_rels/document2.xml.rels", named.as_bytes()),
        ("word/styles.xml", b"<w:styles><w:style>"),
    ]);
    let read = made("a.docx", &file).unwrap();
    assert_eq!((read.sections[0].markdown.as_str(), read.title.as_str()), ("A\n", ""));
    assert_eq!(read.notes, Notes::from([(markup::PARTS_UNREAD, 1)]));
    let open = p(
        "",
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:t>lost</w:t></w:r>"#,
    );
    assert_eq!(made("a.docx", &word(&open, &[])).err(), Some("malformed"));
    assert_eq!(made("a.docx", &zipped(&[("a", b"")])).err(), Some("malformed"));
    let long = p("", &r("", &"word ".repeat(PAGE / 4)));
    assert_eq!(made("a.docx", &word(&long, &[])).err(), Some("limit"));
}
