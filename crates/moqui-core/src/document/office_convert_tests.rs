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

/// An OpenDocument file: the styles it wrote for its own paragraphs, its body, and its other parts.
#[cfg(feature = "image")]
fn open_document(styles: &str, body: &str, parts: &[(&str, &[u8])]) -> Vec<u8> {
    let content = format!(
        "<office:document-content><office:automatic-styles>{styles}</office:automatic-styles><office:body>{body}</office:body>\
         </office:document-content>"
    );
    let mut all = vec![("content.xml", content.as_bytes())];
    all.extend_from_slice(parts);
    zipped(&all)
}

#[cfg(feature = "image")]
#[test]
fn an_open_document_text_keeps_its_structure() {
    let all_styles = r#"<office:document-styles><office:styles>
        <style:style style:name="Heading" style:family="paragraph"><style:text-properties fo:font-weight="bold"/></style:style>
        <style:style style:name="Title" style:family="paragraph" style:parent-style-name="Heading"/>
        <style:style style:name="Strong" style:family="text"><style:text-properties fo:font-weight="700"/></style:style>
        <text:outline-style><text:outline-level-style text:level="2" style:num-format="1"/></text:outline-style></office:styles>
        <office:automatic-styles><style:style style:name="P1" style:family="paragraph" style:parent-style-name="Quotations"/>
        </office:automatic-styles><office:master-styles><style:footer><text:p>Page</text:p></style:footer></office:master-styles>
        </office:document-styles>"#;
    let styles = r#"<style:style style:name="P1" style:family="paragraph" style:parent-style-name="Title"/>
        <style:style style:name="P2" style:family="paragraph" style:parent-style-name="Preformatted_20_Text"/>
        <style:style style:name="T1" style:family="text" style:parent-style-name="Strong"/>
        <style:style style:name="T2" style:family="text"><style:text-properties fo:font-weight="normal" fo:font-style="italic"
            style:text-line-through-style="solid"/></style:style>
        <style:style style:name="T3" style:family="text"><style:text-properties text:display="none"/></style:style>
        <text:list-style style:name="L1"><text:list-level-style-number text:level="1" style:num-format="1" style:num-suffix="." text:start-value="2"/>
        <text:list-level-style-bullet text:level="2"/><text:list-level-style-number text:level="3" style:num-format="a"/></text:list-style>"#;
    let body = r##"<office:text><text:tracked-changes><text:changed-region><text:deletion><office:change-info><dc:creator>Me</dc:creator>
        </office:change-info><text:p>gone</text:p></text:deletion></text:changed-region></text:tracked-changes>
        <text:p text:style-name="P1">Our <text:span text:style-name="T1">terms</text:span></text:p>
        <text:table-of-content><text:index-body><text:p>Contents</text:p></text:index-body></text:table-of-content>
        <text:h text:outline-level="2">Money</text:h><text:h text:outline-level="2" text:is-list-header="true">More</text:h>
        <text:p>A <text:span text:style-name="T1">bold <text:span text:style-name="T2">not</text:span></text:span><text:span
        text:style-name="T3">secret</text:span> &amp;<text:s text:c="2"/><text:a xlink:href="https://x.example/">there</text:a>
        <text:a xlink:href="#a">here</text:a><text:line-break/><text:span text:style-name="Source_20_Text">x = 1</text:span></text:p>
        <text:p>All <text:hidden-paragraph text:is-hidden="true"/> hidden</text:p>
        <text:list xml:id="one" text:style-name="L1"><text:list-item><text:p>two</text:p><text:p>more</text:p><text:list><text:list-item><text:p>point</text:p>
        <text:list><text:list-item><text:p>letter</text:p></text:list-item></text:list></text:list-item></text:list></text:list-item>
        <text:list-item><text:p>three</text:p></text:list-item></text:list><text:p>Between</text:p>
        <text:list text:style-name="L1"><text:list-item text:start-value="9"><text:p>nine</text:p></text:list-item></text:list><text:p>And</text:p>
        <text:list text:continue-list="one" text:style-name="L1"><text:list-item><text:list><text:list-item><text:p>deep</text:p></text:list-item></text:list>
        </text:list-item><text:list-item><text:p>four</text:p></text:list-item></text:list>
        <text:p text:style-name="P2">if x {</text:p><text:p text:style-name="P2"><text:s text:c="4"/>y</text:p>
        <table:table><table:table-row><table:table-cell table:number-columns-spanned="2"><text:p>wide</text:p></table:table-cell>
        <table:covered-table-cell><text:p>covered</text:p></table:covered-table-cell></table:table-row>
        <table:table-row table:number-rows-repeated="2"><table:table-cell table:number-columns-repeated="2"><text:p>a</text:p></table:table-cell></table:table-row>
        <table:table-row><table:table-cell table:number-rows-spanned="2"><text:p>tall</text:p></table:table-cell><table:table-cell table:number-columns-repeated="16384"/></table:table-row>
        </table:table>
        <text:p>Noted<text:note text:note-class="footnote"><text:note-citation>1</text:note-citation><text:note-body><text:p>See it</text:p></text:note-body></text:note>
        <draw:frame><draw:text-box><text:p>In the box</text:p></draw:text-box></draw:frame>here<office:annotation><text:p>why</text:p></office:annotation></text:p>
        <text:p><draw:a xlink:href="https://x.example/p"><draw:frame><draw:image xlink:href="Pictures/a.svg"/><draw:image
        xlink:href="Pictures/0123456789abcdef0123456789abcdef.png"><text:p/></draw:image><svg:title>T</svg:title><svg:desc>A map</svg:desc></draw:frame></draw:a></text:p>
        <text:p>Of <text:title>Our terms</text:title><draw:g><svg:title>G</svg:title><draw:measure><svg:desc>M</svg:desc><text:p><text:measure
        text:kind="value">5 cm</text:measure></text:p></draw:measure></draw:g><draw:frame><draw:text-box><text:p>by <text:title>Our
        terms</text:title></text:p></draw:text-box><svg:title>Box</svg:title></draw:frame></text:p>
        <text:p>Sum<draw:frame><table:table><table:title>S</table:title><table:table-row><table:table-cell><text:p>9</text:p></table:table-cell></table:table-row>
        </table:table></draw:frame> of it</text:p>
        <text:p>So <draw:frame><draw:object xlink:href="./Object 1"/><draw:image xlink:href="./ObjectReplacements/Object 1"/></draw:frame></text:p>
        <draw:frame><draw:object xlink:href="./Object 2"/><draw:image xlink:href="./ObjectReplacements/Object 2"/></draw:frame></office:text>"##;
    let math =
        br#"<math><semantics><mi>a</mi><annotation encoding="StarMath 5.0">a over 2</annotation></semantics></math>"#;
    let one = png(1);
    let parts: [(&str, &[u8]); 5] = [
        ("styles.xml", all_styles.as_bytes()),
        ("Object 1/content.xml", math),
        ("Object 2/content.xml", b"<office:document-content/>"),
        ("Pictures/0123456789abcdef0123456789abcdef.png", &one),
        ("META-INF/manifest.xml", b"<manifest/>"),
    ];
    let file = open_document(styles, body, &parts);
    let made = made("a.odt", &file).unwrap();
    assert_eq!((made.format.as_str(), made.title.as_str()), ("odt", "Our terms"));
    assert_eq!(
        made.sections[0].markdown,
        format!(
            "# Our terms\n\n## Money\n\n## More\n\nA **bold** ~~*not*~~ & [there](https://x.example/) here  \n`x = 1`\n\n\
             2. two\n\n   more\n   - point\n     1. letter\n3. three\n\nBetween\n\n9. nine\n\nAnd\n\n- deep\n\n4. four\n\n\
             ```\nif x {{\n    y\n```\n\n| wide |{0}\n|{1}\n| a | a |{2}\n| a | a |{2}\n| tall |{0}\n\n\
             Noted\\[1\\] here\n\nIn the box\n\n[![A map](_attachments/picture.png)](https://x.example/p)\n\nOf Our terms\n\n5 cm\n\nby Our terms\n\n\
             Sum of it\n\n| 9 |\n| --- |\n\nSo a over 2\n\n\
             ---\n\n1. See it\n",
            "  |".repeat(10),
            " --- |".repeat(11),
            "  |".repeat(9)
        )
    );
    assert_eq!(filenames(&made), ["picture.png"]);
    assert_eq!(
        notes(&made),
        [
            ("comments", 1),
            ("deleted", 1),
            ("equations", 1),
            ("headers", 1),
            ("headingNumbers", 1),
            ("hidden", 1),
            ("linksAsWords", 1),
            ("numbering", 1),
            ("objects", 1),
        ]
    );
    let apart = crate::apart::tests::apart(|| super::made("a.odt", &file));
    assert_eq!(apart, Ok(made));
    let locked = open_document(
        "",
        "",
        &[("META-INF/manifest.xml", b"<manifest><encryption-data/></manifest>")],
    );
    assert_eq!(super::made("a.odt", &locked).err(), Some("encrypted"));
    let row = r#"<office:text><table:table><table:table-row table:number-rows-repeated="9999999"><table:table-cell>"#;
    let rows = format!("{row}<text:p>a</text:p></table:table-cell></table:table-row></table:table></office:text>");
    assert_eq!(
        super::made("a.odt", &open_document("", &rows, &[])).err(),
        Some("limit")
    );
}

#[cfg(feature = "image")]
#[test]
fn a_presentation_is_its_slides_under_their_titles() {
    let shape = |properties: &str, text: &str| {
        format!(
            "<p:sp><p:nvSpPr><p:cNvPr id=\"2\"/><p:nvPr>{properties}</p:nvPr></p:nvSpPr><p:txBody>{text}</p:txBody></p:sp>"
        )
    };
    let ph = |kind: &str| format!("<p:ph type=\"{kind}\"/>");
    let p =
        |properties: &str, text: &str| format!("<a:p><a:pPr {properties}</a:pPr><a:r><a:t>{text}</a:t></a:r></a:p>");
    let plain = |text: &str| p(">", text);
    let slide = |shapes: &str| {
        format!("<p:sld><p:cSld><p:bg><a:blip r:embed=\"a\"/></p:bg><p:spTree>{shapes}</p:spTree></p:cSld></p:sld>")
    };
    let first = slide(
        &[
            shape("<p:ph idx=\"1\"/>", &(plain("One") + &p("lvl=\"1\">", "under it") + &p("><a:buNone/>", "apart") + "<a:p/>")),
            shape(
                &ph("ctrTitle"),
                r#"<a:p><a:r><a:rPr b="1"/><a:t>Our</a:t></a:r><a:br/><a:r><a:rPr i="1"/><a:t>plan</a:t></a:r></a:p>"#,
            ),
            shape(&ph("body"), &plain("A line alone")),
            shape(&ph("sldNum"), &plain("1")),
            r#"<p:grpSp><p:nvGrpSpPr><p:cNvPr id="9"/></p:nvGrpSpPr>"#.to_string(),
            shape(
                "",
                &(p("><a:buAutoNum type=\"arabicPeriod\" startAt=\"3\"/>", "three") + &p("><a:buAutoNum type=\"arabicPeriod\"/>", "four")
                    + r#"<a:p><a:r><a:rPr strike="sngStrike"><a:hlinkClick r:id="web"/></a:rPr><a:t>gone</a:t></a:r><a:r><a:t> on</a:t></a:r></a:p>"#),
            ),
            shape("", &p("><a:buAutoNum type=\"romanUcPeriod\"/>", "first")),
            r#"</p:grpSp><p:sp><p:nvSpPr><p:cNvPr id="3" hidden="1"/></p:nvSpPr><p:txBody><a:p><a:r><a:t>secret</a:t></a:r></a:p></p:txBody></p:sp>"#
                .to_string(),
            r#"<p:pic><p:nvPicPr><p:cNvPr id="4" descr="A map"><a:hlinkClick r:id="web"/></p:cNvPr></p:nvPicPr><p:blipFill><a:blip
                r:embed="a"/></p:blipFill></p:pic>"#
                .to_string(),
        ]
        .concat(),
    );
    let cell = |properties: &str, text: &str| format!("<a:tc {properties}><a:txBody>{}</a:txBody></a:tc>", plain(text));
    let second = slide(&format!(
        "<p:graphicFrame><a:tbl><a:tr>{}{}{}</a:tr><a:tr>{}{}{}</a:tr></a:tbl></p:graphicFrame>\
         <mc:AlternateContent><mc:Choice><p:graphicFrame><c:chart r:id=\"c\"/></p:graphicFrame></mc:Choice>\
         <mc:Fallback>{}</mc:Fallback></mc:AlternateContent>",
        cell("gridSpan=\"2\"", "wide"),
        cell("hMerge=\"1\"", ""),
        cell("rowSpan=\"2\"", "tall"),
        cell("", "a"),
        cell("", "b"),
        cell("vMerge=\"1\"", "covered"),
        shape("", &plain("a chart")),
    ));
    let hidden = "<p:sld show=\"0\"><p:cSld/></p:sld>";
    let spoken = format!(
        "<p:notes>{}{}</p:notes>",
        shape(&ph("sldNum"), &plain("1")),
        shape(&ph("body"), &plain("Say so"))
    );
    let silent = format!("<p:notes>{}</p:notes>", shape(&ph("sldNum"), &plain("2")));
    let ids: String = ["1", "2", "3", "4", "none"]
        .iter()
        .map(|id| format!("<p:sldId r:id=\"{id}\"/>"))
        .collect();
    let main = format!("<p:presentation>{ids}</p:presentation>");
    let slides = relations(&[
        ("1", "slide", "slides/slide7.xml", false),
        ("2", "slide", "slides/slide2.xml", false),
        ("3", "slide", "slides/slide3.xml", false),
        ("4", "slide", "slides/slide4.xml", false),
    ]);
    let of_first = relations(&[
        ("a", "image", "../media/map.png", false),
        ("web", "hyperlink", "https://x.example/", true),
        ("n", "notesSlide", "../notesSlides/n1.xml", false),
        ("k", "comments", "../comments/c.xml", false),
    ]);
    let of_third = relations(&[("n", "notesSlide", "../notesSlides/n2.xml", false)]);
    let one = png(1);
    let file = zipped(&[
        ("ppt/presentation.xml", main.as_bytes()),
        ("ppt/_rels/presentation.xml.rels", slides.as_bytes()),
        ("ppt/slides/slide7.xml", first.as_bytes()),
        ("ppt/slides/_rels/slide7.xml.rels", of_first.as_bytes()),
        ("ppt/slides/slide2.xml", hidden.as_bytes()),
        ("ppt/slides/slide3.xml", second.as_bytes()),
        ("ppt/slides/_rels/slide3.xml.rels", of_third.as_bytes()),
        ("ppt/slides/slide4.xml", b"<p:sld><p:cSld>"),
        ("ppt/notesSlides/n1.xml", spoken.as_bytes()),
        ("ppt/notesSlides/n2.xml", silent.as_bytes()),
        (
            "ppt/comments/c.xml",
            b"<p:cmLst><p:cm><p:text>Why</p:text></p:cm></p:cmLst>",
        ),
        ("ppt/media/map.png", &one),
    ]);
    let made = made("a.pptx", &file).unwrap();
    assert_eq!((made.format.as_str(), made.title.as_str()), ("pptx", "Our plan"));
    assert_eq!(
        made.sections[0].markdown,
        "## Our *plan*\n\n- One\n  - under it\n\napart\n\nA line alone\n\n3. three\n4. four\n\n\
         [~~gone~~](https://x.example/) on\n\n1. first\n\n[![A map](_attachments/map.png)](https://x.example/)\n\n\
         ## Slide 3\n\n| wide |  | tall |\n| --- | --- | --- |\n| a | b |  |\n"
    );
    assert_eq!(filenames(&made), ["map.png"]);
    assert_eq!(
        notes(&made),
        [
            ("comments", 1),
            ("hidden", 1),
            ("hiddenSlides", 1),
            ("numbering", 1),
            ("objects", 1),
            ("partsUnread", 2),
            ("speakerNotes", 1),
        ]
    );
    let apart = crate::apart::tests::apart(|| super::made("a.pptx", &file));
    assert_eq!(apart, Ok(made));
    let none = zipped(&[
        ("ppt/presentation.xml", main.as_bytes()),
        ("ppt/_rels/presentation.xml.rels", slides.as_bytes()),
    ]);
    assert_eq!(super::made("a.pptx", &none).err(), Some("malformed"));
}

#[cfg(feature = "image")]
#[test]
fn an_open_document_presentation_is_its_slides_too() {
    let styles = r#"<style:style style:name="dp1" style:family="drawing-page"><style:drawing-page-properties/></style:style>
        <style:style style:name="dp2" style:family="drawing-page"><style:drawing-page-properties presentation:visibility="hidden"/></style:style>"#;
    let frame = |properties: &str, inside: &str| format!("<draw:frame {properties}>{inside}</draw:frame>");
    let text = |properties: &str, words: &str| {
        frame(
            properties,
            &format!("<draw:text-box><text:p>{words}</text:p></draw:text-box>"),
        )
    };
    let slide = |properties: &str, inside: &str| format!("<draw:page {properties}>{inside}</draw:page>");
    let first = [
        frame(
            r#"presentation:class="outline""#,
            "<draw:text-box><text:list><text:list-item><text:p>One</text:p><text:list><text:list-item><text:p>under it</text:p></text:list-item>\
             </text:list></text:list-item></text:list></draw:text-box>",
        ),
        text(r#"presentation:class="title""#, "Our<text:line-break/>plan"),
        text(r#"presentation:class="footer""#, "Firm"),
        frame("", "<draw:text-box><text:list><text:list-item><text:p>another</text:p></text:list-item></text:list></draw:text-box>"),
        "<draw:custom-shape><text:p>in a shape</text:p></draw:custom-shape>".to_string(),
        format!("<presentation:notes>{}</presentation:notes>", text("", "Say so")),
    ]
    .concat();
    let second = [
        frame(
            "",
            "<table:table><table:table-row><table:table-cell><text:p>a</text:p></table:table-cell></table:table-row></table:table>\
             <draw:image xlink:href=\"Pictures/preview.svm\"/>",
        ),
        frame("", "<draw:image xlink:href=\"Pictures/map.png\"/><svg:desc>A map</svg:desc>"),
        format!("<presentation:notes>{}</presentation:notes>", frame("", "<draw:text-box/>")),
    ]
    .concat();
    let slides = [
        slide(r#"draw:style-name="dp1""#, &first),
        slide(r#"draw:style-name="dp2""#, &text("", "secret")),
        slide(r#"presentation:visibility="hidden""#, &text("", "secret")),
        slide("", &second),
    ]
    .concat();
    let file = open_document(
        styles,
        &format!("<office:presentation>{slides}</office:presentation>"),
        &[("Pictures/map.png", &png(1))],
    );
    let made = made("a.odp", &file).unwrap();
    assert_eq!((made.format.as_str(), made.title.as_str()), ("odp", "Our plan"));
    assert_eq!(
        made.sections[0].markdown,
        "## Our plan\n\n- One\n  - under it\n\n* another\n\nin a shape\n\n## Slide 4\n\n| a |\n| --- |\n\n![A map](_attachments/map.png)\n"
    );
    assert_eq!(notes(&made), [("hiddenSlides", 2), ("speakerNotes", 1)]);
    let apart = crate::apart::tests::apart(|| super::made("a.odp", &file));
    assert_eq!(apart, Ok(made));
}
