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

//! Books made here, and fragments of their pages: what comes out is clean, and each place in it counts as it did.

use std::collections::HashMap;
use std::io::{Cursor, Write};

use zip::write::SimpleFileOptions;
use zip::CompressionMethod;

use super::bounds::{self, Scope, Size};
use super::looks::Looks;
use super::refs::{Found, Refs};
use super::sheets::{Sheet, Sheets};
use super::tree::{Rules, Tree, What};
use super::*;
use crate::apart::tests::apart;
use crate::context::ExecutionContextFactory;
use crate::resource::source::MemorySource;

const XHTML: &str = "<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\">";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n and the rest";

fn refs() -> Refs {
    let members = [
        ("OEBPS/text/one.xhtml", Kind::Markup),
        ("OEBPS/text/two.xhtml", Kind::Markup),
        ("OEBPS/images/a map.png", Kind::Picture),
        ("OEBPS/images/plan.svg", Kind::Drawing),
        ("OEBPS/styles/book.css", Kind::Style),
        ("OEBPS/fonts/serif.otf", Kind::Font),
        ("OEBPS/notes.js", Kind::Other),
    ];
    let members = members.map(|(path, kind)| (path.to_string(), kind));
    Refs::new("OEBPS/text/one.xhtml", HashMap::from(members))
}

/// A page with `body`, cleaned.
fn page(body: &str) -> String {
    let source = format!("{XHTML}<head><title>One</title></head><body>{body}</body></html>");
    pages::cleaned(source.as_bytes(), Kind::Markup, &refs())
        .unwrap()
        .write()
}

/// What is within the body of a page written.
fn body(page: &str) -> &str {
    let (_, rest) = page.split_once("<body>").unwrap();
    rest.rsplit_once("</body>").unwrap().0
}

/// The texts of `id` between its elements, each as one, and its elements.
fn chunks(tree: &Tree, id: usize) -> (Vec<String>, Vec<usize>) {
    let mut texts = vec![String::new()];
    let mut elements = Vec::new();
    for child in &tree.nodes[id].children {
        match &tree.nodes[*child].what {
            What::Text(text) => texts.last_mut().unwrap().push_str(text),
            What::Element(_) => {
                elements.push(*child);
                texts.push(String::new());
            }
            What::Nothing => {}
        }
    }
    (texts, elements)
}

/// Compare each step of `source`, as a browser reads it, with that of its cleaned page, as a browser reads that: the same
/// elements by the same steps, the same characters between them, and nothing in one that was refused. The names of the refused.
fn same_steps(source: &str, kind: Kind) -> Vec<String> {
    let cleaned = pages::cleaned(source.as_bytes(), kind, &refs()).unwrap().write();
    // what is written is read by the rules of XML
    let after = Tree::of_xml(&cleaned, Rules::Kept).unwrap();
    let before = match kind {
        Kind::Drawing => Tree::of_xml(source, Rules::Kept).unwrap(),
        _ => pages::read(source).unwrap(),
    };
    let mut refused = Vec::new();
    let mut next = vec![(before.root().unwrap(), after.root().unwrap())];
    while let Some((one, two)) = next.pop() {
        let (was, is) = (before.element(one).unwrap(), after.element(two).unwrap());
        assert_eq!(was.attr("id"), is.attr("id"), "{source}\n{cleaned}");
        let (texts, elements) = chunks(&before, one);
        let (new_texts, new_elements) = chunks(&after, two);
        if let Some(name) = is
            .attr("data-moqui-was")
            .filter(|_| new_elements.is_empty() && new_texts == [""])
        {
            refused.push(name.to_string());
            continue;
        }
        if is.name != "style" {
            assert_eq!(texts, new_texts, "{source}\n{cleaned}");
        }
        assert_eq!(elements.len(), new_elements.len(), "{source}\n{cleaned}");
        next.extend(elements.into_iter().zip(new_elements));
    }
    refused.sort();
    refused
}

fn in_page(body: &str) -> Vec<String> {
    same_steps(
        &format!("{XHTML}<head><title>One</title></head><body>{body}</body></html>"),
        Kind::Markup,
    )
}

#[test]
fn a_refused_element_is_empty_and_all_else_has_its_step() {
    for (refused, name) in [
        ("<script src=\"notes.js\"/>", "script"),
        ("<script>if (a) { go() }</script>", "script"),
        ("<iframe src=\"two.xhtml\"><p>Not shown</p></iframe>", "iframe"),
        ("<frameset><frame src=\"two.xhtml\"/></frameset>", "frameset"),
        ("<object data=\"two.xhtml\"><p>In its place</p></object>", "object"),
        ("<embed src=\"two.xhtml\"/>", "embed"),
        ("<applet code=\"a\"><param name=\"a\" value=\"b\"/></applet>", "applet"),
        ("<base href=\"https://example.com/\"/>", "base"),
        (
            "<meta http-equiv=\"refresh\" content=\"0;url=https://example.com/\"/>",
            "meta",
        ),
        ("<link rel=\"prefetch\" href=\"two.xhtml\"/>", "link"),
        ("<input name=\"a\" value=\"b\"/>", "input"),
        ("<button formaction=\"two.xhtml\">Go</button>", "button"),
        ("<select><option>One</option></select>", "select"),
        ("<textarea>Words</textarea>", "textarea"),
        ("<template><p>Later</p></template>", "template"),
    ] {
        let found = in_page(&format!(
            "<p id=\"a\">Be<!-- a note -->fore</p>{refused} between <div id=\"b\">{refused}<i id=\"c\">in</i> it</div><p id=\"d\">After</p>"
        ));
        assert_eq!(found, [name, name], "{refused}");
    }
    // SVG and MathML in a page
    let drawing = |inner: &str| {
        format!("<svg xmlns=\"http://www.w3.org/2000/svg\" id=\"a\">{inner}<g id=\"b\"/></svg><p id=\"c\"/>")
    };
    for (refused, name) in [
        ("<script>go()</script>", "script"),
        ("<set attributeName=\"href\" to=\"two.xhtml\"/>", "set"),
        ("<animate attributeName=\"x\" values=\"1;2\"/>", "animate"),
        ("<handler type=\"a\">go()</handler>", "handler"),
        ("<metadata><a xmlns=\"urn:x\">b</a></metadata>", "metadata"),
        ("<b xmlns=\"urn:x\"><c/></b>", "b"),
        (
            "<foreignObject><iframe xmlns=\"http://www.w3.org/1999/xhtml\" src=\"two.xhtml\"/></foreignObject>",
            "iframe",
        ),
    ] {
        assert_eq!(in_page(&drawing(refused)), [name], "{refused}");
    }
    let formula = "<math xmlns=\"http://www.w3.org/1998/Math/MathML\" id=\"a\"><semantics><mrow id=\"b\"><mi>x</mi></mrow>\
        <annotation-xml encoding=\"text/html\"><p>x</p></annotation-xml></semantics><mfrac id=\"c\"><mn>1</mn><mglyph src=\"a.png\"/></mfrac></math>";
    assert_eq!(in_page(formula), ["annotation-xml", "mglyph"]);
    // a drawing of its own
    let drawing = drawing("<script>go()</script><path id=\"d\" d=\"M0 0\"/>").replace("<p id=\"c\"/>", "");
    assert_eq!(same_steps(&drawing, Kind::Drawing), ["script"]);
}

#[test]
fn what_only_holds_other_things_keeps_them() {
    for (held, name) in [
        (
            "<form action=\"two.xhtml\"><p id=\"a\">What is <b>this</b>?</p></form>",
            "form",
        ),
        ("<noscript><p id=\"a\">Words</p></noscript>", "noscript"),
        ("<video src=\"a.mp4\"><p id=\"a\">A film</p></video>", "video"),
        ("<unknown><p id=\"a\">Words</p></unknown>", "unknown"),
    ] {
        assert!(in_page(held).is_empty(), "{held}");
        let page = page(held);
        assert!(
            body(&page).starts_with(&format!("<x-part data-moqui-was=\"{name}\"><p id=\"a\">")),
            "{page}"
        );
    }
}

#[test]
fn a_page_that_is_not_well_formed_is_read_as_html() {
    for source in [
        "<html><body><p id=\"a\">One<p id=\"b\">Two<br>lines<script>if (a < b) { go() }</script><i id=\"c\">in",
        "<p id=\"a\">No body & no head<table><b id=\"b\">out</b><tr><td id=\"c\">cell</table><p id=\"d\">end",
        "<html><head><title>One</title></head><body><b><p id=\"a\">Crossed</b> tags</p><svg id=\"b\"><script>go()</script><path></svg>",
        "<div id=\"a\" id=\"b\" <p>broken</div><form><form><input></form><p id=\"c\">x</p>",
    ] {
        assert_eq!(Tree::of_xml(source, Rules::Kept).err(), Some(Fault::Damaged), "{source}");
        same_steps(source, Kind::Markup);
    }
    // what is well formed is no HTML: an element that ends itself holds nothing
    let page = page("<p><a id=\"p12\"/>Words&nbsp;here</p>");
    assert_eq!(body(&page), "<p><a id=\"p12\"></a>Words\u{a0}here</p>");
}

#[test]
fn a_page_with_a_document_type_of_its_own_is_still_xml() {
    let page = |subset: &str, body: &str| {
        let source =
            format!("<!DOCTYPE html PUBLIC \"a\" \"b.dtd\" [{subset}]>{XHTML}<head/><body>{body}</body></html>");
        Tree::of_xml(&source, Rules::Kept)?;
        let page = pages::cleaned(source.as_bytes(), Kind::Markup, &refs())?.write();
        Ok::<_, Fault>(body_of(&page))
    };
    fn body_of(page: &str) -> String {
        body(page).to_string()
    }
    let subset = "<!-- ]> <!ENTITY dash 'x'> --><!ELEMENT p (#PCDATA)><!ATTLIST p a CDATA \"]>\">\n<!ENTITY dash \"&#8212;\"><!ENTITY dash 'b'>\
        <!ENTITY who 'Bob'><!ENTITY amp '&#38;#38;'><!ENTITY % more SYSTEM 'more.dtd'><!ENTITY long 'more than a few characters'>\
        <!ENTITY two '&dash;&dash;'><!ENTITY file SYSTEM 'two.xhtml'><!ENTITY tag '&#60;b/>'>";
    assert_eq!(
        page(
            subset,
            "<p><a id=\"p1\"/>&who; &dash; &nbsp;&amp;</p><p title=\"&who;\"/>"
        ),
        Ok("<p><a id=\"p1\"></a>Bob \u{2014} \u{a0}&amp;</p><p title=\"Bob\"></p>".to_string())
    );
    // one that stands for more than a few characters is not known
    for name in ["long", "two", "file", "tag", "other"] {
        assert_eq!(page(subset, &format!("<p>&{name};</p>")), Err(Fault::Damaged), "{name}");
    }
}

#[test]
fn a_meta_that_stays_says_the_size_of_the_page() {
    let source = format!(
        "{XHTML}<head><meta NAME=\"referrer\" name=\"viewport\" content=\"width=8, height=6\"/></head><body/></html>"
    );
    let page = pages::cleaned(source.as_bytes(), Kind::Markup, &refs())
        .unwrap()
        .write();
    assert!(
        page.contains("<head><meta name=\"viewport\" content=\"width=8, height=6\"/></head>"),
        "{page}"
    );
}

#[test]
fn an_attribute_that_is_not_known_goes() {
    let page = page(
        "<p id=\"a\" class=\"b\" epub:type=\"note\" xml:lang=\"de\" data-type=\"tip\" aria-label=\"c\" onclick=\"go()\" \
         contenteditable=\"true\" data-moqui-href=\"x\" is=\"x-y\" style=\"color: red; behavior: url(a.htc)\">One</p>",
    );
    assert_eq!(
        body(&page),
        "<p id=\"a\" class=\"b\" epub:type=\"note\" xml:lang=\"de\" data-type=\"tip\" aria-label=\"c\" style=\"color:red;\">One</p>"
    );
}

#[test]
fn an_address_is_a_member_or_goes() {
    let refs = refs();
    let member = |kind, address: &str| Found::Member(kind, address.to_string());
    for (address, found) in [
        (
            "two.xhtml#n%C3%A91",
            member(Kind::Markup, "book:OEBPS/text/two.xhtml#n%C3%A91"),
        ),
        (
            "../images/a%20map.png",
            member(Kind::Picture, "book:OEBPS/images/a%20map.png"),
        ),
        (
            "../images/a map.png",
            member(Kind::Picture, "book:OEBPS/images/a%20map.png"),
        ),
        (
            "/OEBPS/styles/book.css",
            member(Kind::Style, "book:OEBPS/styles/book.css"),
        ),
        ("#here", Found::Own("here".to_string())),
        ("one.xhtml#here", Found::Own("here".to_string())),
        (
            " https://example.com/a?b#c ",
            Found::Outside("https://example.com/a?b#c".to_string()),
        ),
        (
            "mailto:bob@example.com",
            Found::Outside("mailto:bob@example.com".to_string()),
        ),
        ("missing.xhtml", Found::Nothing),
        ("../../../etc/passwd", Found::Nothing),
        ("..\\images\\a map.png", Found::Nothing),
        ("//example.com/a.png", Found::Nothing),
        ("java\nscript:go()", Found::Nothing),
        ("data:text/html,a", Found::Nothing),
        ("file:///a", Found::Nothing),
        ("book:OEBPS/text/two.xhtml", Found::Nothing),
        ("", Found::Nothing),
    ] {
        assert_eq!(refs.find(address), found, "{address}");
    }
    let page = page(
        "<a href=\"two.xhtml#a\">1</a><a href=\"https://example.com/\">2</a><a href=\"javascript:go()\">3</a><a href=\"#b\">4</a>\
         <img src=\"../images/a%20map.png\" alt=\"Map\"/><img src=\"https://example.com/a.png\" alt=\"Far\"/><img src=\"../styles/book.css\"/>\
         <svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\"><image xlink:href=\"../images/plan.svg\"/>\
         <use href=\"https://example.com/a.svg#b\"/><use href=\"#c\"/><rect fill=\"url(https://example.com/a)\" stroke=\"url(#d)\"/></svg>",
    );
    assert_eq!(
        body(&page),
        "<a href=\"book:OEBPS/text/two.xhtml#a\">1</a><a data-moqui-href=\"https://example.com/\">2</a><a>3</a><a href=\"#b\">4</a>\
         <img src=\"book:OEBPS/images/a%20map.png\" alt=\"Map\"/><img alt=\"Far\"/><img/>\
         <svg xmlns=\"http://www.w3.org/2000/svg\"><image href=\"book:OEBPS/images/plan.svg\"/>\
         <use/><use href=\"#c\"/><rect fill=\"none\" stroke=\"url(&quot;#d&quot;)\"/></svg>"
    );
}

#[test]
fn a_page_keeps_its_styles_and_its_size() {
    let source = format!(
        "{XHTML}<head><meta name=\"viewport\" content=\"width=800, height=600\"/><link rel=\"stylesheet\" href=\"../styles/book.css\" media=\"screen\"/>\
         <link rel=\"alternate stylesheet\" href=\"../styles/book.css\"/><style>p &gt; b {{ color: red }} @import url(https://example.com/a.css);</style>\
         </head><body/></html>"
    );
    let tree = pages::cleaned(source.as_bytes(), Kind::Markup, &refs()).unwrap();
    assert_eq!(pages::size(&tree), Some((800, 600)));
    let page = tree.write();
    let head = page.split_once("<head>").unwrap().1.split_once("</head>").unwrap().0;
    assert_eq!(
        head,
        "<meta name=\"viewport\" content=\"width=800, height=600\"/><link rel=\"stylesheet\" href=\"book:OEBPS/styles/book.css\" media=\"screen\"/>\
         <x-removed data-moqui-was=\"link\"></x-removed><style>p &gt; b{color:red;}\n</style>"
    );
}

#[test]
fn css_keeps_its_looks_and_names_members_only() {
    let refs = refs();
    for (css, clean) in [
        // ordinary
        (
            "h1, h2.title::before { font: italic bold .8em/1.2 \"Sans\", serif; margin: 0 -1px !important }",
            "h1,h2.title::before{font:italic bold 0.8em/1.2 \"Sans\", serif;margin:0 -1px !important;}",
        ),
        ("@media (min-width: 30em) { a[href='x'] { color: #FFF } }", "@media (min-width: 30em){a[href=\"x\"]{color:#FFF;}\n}"),
        ("@charset \"utf-8\"; p { position: fixed; width: calc(100% - 2em) }", "p{position:fixed;width:calc(100% - 2em);}"),
        ("@namespace epub \"http://www.idpf.org/2007/ops\"; [epub|type~='note'] { color: red }", "@namespace epub \"http://www.idpf.org/2007/ops\";\n[epub|type~=\"note\"]{color:red;}"),
        ("@page :first { margin: 1cm }", "@page :first{margin:1cm;}"),
        (
            "@font-face { font-family: S; unicode-range: U+0025-00FF, u+4??,\n U+1E00 }",
            "@font-face {font-family:S;unicode-range:U+0025-00FF, u+4??, U+1E00;}",
        ),
        ("@font-face { unicode-range: U+26 url(a.otf); font-family: S }", "@font-face {font-family:S;}"),
        (".a\\  { color: red } .b\\:c > i { color: red }", ".a\\ {color:red;}\n.b\\:c > i{color:red;}"),
        // members
        ("@import '../styles/book.css' screen;", "@import url(\"book:OEBPS/styles/book.css\") screen;"),
        ("p { background: #fff url(../images/a%20map.png) }", "p{background:#fff url(\"book:OEBPS/images/a%20map.png\");}"),
        (
            "@font-face { font-family: S; src: local('S'), url(res:///S.otf), url('../fonts/serif.otf') format('opentype') }",
            "@font-face {font-family:S;src:local(\"S\"),url(\"book:OEBPS/fonts/serif.otf\") format(\"opentype\");}",
        ),
        // anything else that loads
        ("p { background: red url(https://example.com/a.png) }", "p{background:red none;}"),
        ("p { background: red u\\72l(//example.com/a.png) }", "p{background:red none;}"),
        ("p { background: image-set('https://example.com/a.png' 1x); color: red }", "p{color:red;}"),
        ("@import url(https://example.com/a.css); p { color: red }", "p{color:red;}"),
        ("@font-face { font-family: S; src: url(https://example.com/a.otf) }", "@font-face {font-family:S;}"),
        ("p { width: expression(go()); -moz-binding: url(a.xml#b); BEHAVIOR: url(a.htc); color: red }", "p{color:red;}"),
        ("@unknown x { p { color: red } } b { color: red }", "b{color:red;}"),
        // broken
        (".a\\\n{ color: red } b { width: 1px \\\n; color: red }", "b{color:red;}"),
        ("p { color: red; background: url('a.png\n) ; width: 1px } b { color: red }", "p{color:red;width:1px;}\nb{color:red;}"),
        ("p { color: red", "p{color:red;}"),
        ("p { content: \"</style><script>\" } /* open", "p{content:\"</style><script>\";}"),
        ("} p { color: red } b { color: red }", "b{color:red;}"),
        ("p { color: red } <!-- b { color: red } -->", "p{color:red;}\nb{color:red;}"),
    ] {
        let (found, _) = css::sheet(css, &refs, css::Place::Page);
        assert_eq!(found.trim_end(), clean, "{css}");
    }
    let deep = format!(
        "p {{ width: {}1px{} }} b {{ color: red }}",
        "calc(".repeat(5000),
        ")".repeat(5000)
    );
    assert_eq!(
        css::sheet(&deep, &refs, css::Place::Page).0.trim_end(),
        "p{}\nb{color:red;}"
    );
}

#[test]
fn a_page_takes_in_each_style_sheet_once() {
    let link = "<link rel=\"stylesheet\" href=\"../styles/book.css\"/>";
    let source = format!(
        "{XHTML}<head>{link}{link}<style>@import '../styles/book.css'; p {{ color: red }}</style></head><body><p>a</p></body></html>"
    );
    let refs = refs();
    let written = pages::cleaned(source.as_bytes(), Kind::Markup, &refs).unwrap().write();
    assert!(
        written.contains(
            "<link rel=\"stylesheet\" href=\"book:OEBPS/styles/book.css\"/><link rel=\"stylesheet\"/><style>p{color:red;}"
        ),
        "{written}"
    );
    assert_eq!(refs.sheets(), ["OEBPS/styles/book.css"]);
}

/// Sheets that take in others, each of `bytes`.
fn sheets(bytes: u64, imports: &[(&str, &[&str])]) -> Sheets {
    let sheet = |imports: &[&str]| Sheet {
        bytes,
        rules: 1,
        tables: false,
        looks: Looks::default(),
        imports: imports.iter().map(ToString::to_string).collect(),
    };
    Sheets::of(
        &imports
            .iter()
            .map(|(path, imports)| (path.to_string(), sheet(imports)))
            .collect(),
    )
}

#[test]
fn style_sheets_take_in_so_much_of_each_other() {
    // in a circle each has the others in it, but for the way back
    let circle = sheets(10, &[("a", &["b"]), ("b", &["a", "c"]), ("c", &[])]);
    assert_eq!(circle.imports("a"), ["b"]);
    assert_eq!(circle.imports("b"), ["c"]);
    // each has the next two in it, which have the two after them
    let names: Vec<String> = (0..40).map(|at| format!("{at:02}")).collect();
    let layers: Vec<(&str, Vec<&str>)> = (0..40)
        .map(|at| {
            (
                names[at].as_str(),
                names.iter().skip(at / 2 * 2 + 2).take(2).map(String::as_str).collect(),
            )
        })
        .collect();
    let layers: Vec<(&str, &[&str])> = layers.iter().map(|(path, next)| (*path, next.as_slice())).collect();
    let layers = sheets(10, &layers);
    let count = |path: &str| {
        let mut next = vec![path.to_string()];
        let mut count = 0;
        while let Some(path) = next.pop() {
            count += 1;
            assert!(count <= 64, "{path}");
            next.extend(layers.imports(&path).iter().cloned());
        }
        count
    };
    assert_eq!((count("38"), count("36"), count("34")), (1, 3, 7));
    assert!(names.iter().all(|path| count(path) <= 64));
    // of a page's sheets those stay for which there is room
    let large = sheets(3 << 20, &[("a", &["b"]), ("b", &[])]);
    assert!(large.imports("a").is_empty());
    let named = ["a", "b", "small"].map(String::from);
    let (over, page) = large.over(&named, Size::default());
    assert_eq!((over, page.rules), (vec!["b".to_string()], 1));
}

/// A page with `body` as it is to be shown, and whether it is too much with its styles.
fn shown(body: &str) -> Result<String, Fault> {
    let source = format!("{XHTML}<head/><body>{body}</body></html>");
    let (tree, size) = pages::settled(source.as_bytes(), Kind::Markup, &refs(), Looks::default())?;
    if size.is_over() {
        return Err(Fault::TooComplicated);
    }
    Ok(tree.write())
}

fn drawn(inner: &str) -> String {
    shown(&format!("<svg xmlns=\"http://www.w3.org/2000/svg\">{inner}</svg>")).unwrap()
}

#[test]
fn a_value_is_held_to_its_range() {
    let value = |name: &str, value: &str| bounds::value(name, value, Scope::default());
    for (name, given, kept) in [
        ("height", "30000000px", Some("4000px")),
        ("margin", "-9999px auto 1.5em", Some("-4000px auto 1.5em")),
        ("font", "bold 9000px/1000 serif", Some("bold 400px/10 serif")),
        ("line-height", "1.4", Some("1.4")),
        ("width", "calc(100% - 1e9px)", Some("calc(100% - 4000px)")),
        ("width", "calc(9px*9*9)", None),
        ("width", "calc(9px/0.001)", None),
        ("color", "rgb(0 0 0 / 0.5)", Some("rgb(0 0 0 / 0.5)")),
        ("color", "#25408f", Some("#25408f")),
        ("z-index", "99999", Some("10000")),
        ("content", "\"word\" counter(a)", Some("\"word\" counter(a)")),
        ("--a", "9000px", None),
        ("color", "var(--a, red)", None),
        ("-webkit-hyphens", "auto", Some("auto")),
        ("column-count", "2", None),
        ("will-change", "transform", None),
        ("fill", "url(\"#a\")", Some("url(\"#a\")")),
        ("display", "table-cell", Some("table-cell")),
        ("display", "flex", None),
        ("position", "sticky", None),
        ("height", "50%", None),
        ("max-height", "calc(100% - 2em)", None),
        ("width", "50%", Some("50%")),
        ("width", "min-content", None),
        ("background-size", "1px 0 cover", Some("4px 0 cover")),
        ("background-size", ".5em", None),
        (
            "background",
            "url(\"#a\") 1px 2px / 1px, red",
            Some("url(\"#a\") 1px 2px / 4px, red"),
        ),
        (
            "background-image",
            "linear-gradient(red, blue)",
            Some("linear-gradient(red, blue)"),
        ),
        ("background-image", "repeating-linear-gradient(red, blue 9px)", None),
        ("filter", "url(\"#a\") url(\"#b\")", None),
    ] {
        assert_eq!(value(name, given).as_deref(), kept, "{name}: {given}");
    }
    // a page of a fixed layout has a size of its own, and pictures have what is around them
    let fixed = |name: &str, value: &str| {
        let scope = Scope {
            is_fixed: true,
            ..Scope::default()
        };
        bounds::value(name, value, scope)
    };
    assert_eq!(fixed("width", "10800px").as_deref(), Some("10800px"));
    assert_eq!(fixed("left", "9e9px").as_deref(), Some("100000px"));
    assert_eq!(fixed("height", "100%").as_deref(), Some("100%"));
    let picture = Scope {
        is_picture: true,
        ..Scope::default()
    };
    assert_eq!(bounds::value("max-height", "100%", picture).as_deref(), Some("100%"));
    assert_eq!(value("content", &format!("\"{}\"", "a".repeat(300))), None);
    assert_eq!(value("box-shadow", &["0 0 1px red"; 9].join(",")), None);
}

#[test]
fn a_selector_is_one_that_books_use() {
    let kept = |head: &str| selectors::selectors(head).map(|(head, _)| head);
    for head in [
        "h1 + p",
        "a:not(.b)",
        "li:nth-child(2n + 1)",
        "div.a > p#b",
        "h2 ~ p",
        "td:first-child::before",
        "[title]",
        "nav[data-type=\"toc\"] li",
        "[epub|type~=\"landmarks\"]",
        "*|p",
        ".caf\u{e9}",
    ] {
        assert_eq!(kept(head).as_deref(), Some(head));
    }
    for head in [
        "p:has(a)",
        "p:is(.a, .b)",
        "a[href^=\"x\"]",
        "[title*=\"x\" i]",
        "[title=\"x\" i]",
        "[title~=\"x\"]",
        "[a][b][c]",
        "p::before b",
        "a b c d e f g h i",
        "p::part(x)",
    ] {
        assert_eq!(kept(head), None, "{head}");
    }
    assert_eq!(kept("p:has(a), b, c").as_deref(), Some("b,c"));
    // a first line is only of an element that is in none with one
    let first = "p:not([data-moqui-within])::first-line";
    assert_eq!(kept("p::first-line").as_deref(), Some(first));
    assert_eq!(kept(first).as_deref(), Some(first));
}

#[test]
fn what_is_deep_in_each_other_has_its_plain_form() {
    let count = |text: &str, part: &str| text.matches(part).count();
    let nested = |css: &str, start: &str, end: &str, deep: usize| {
        shown(&format!(
            "<style>{css}</style>{}a{}",
            start.repeat(deep),
            end.repeat(deep)
        ))
        .unwrap()
    };
    let plain = "display:block!important";
    // eight boxes, whether a rule, the element or its own style makes them; a table with its parts is one
    for (css, start, end, parts) in [
        ("div{display:inline-table}", "<div>", "</div>", 1),
        ("p + div, body .a{float:left}", "<div class=\"a\">", "</div>", 1),
        ("", "<div style=\"overflow:auto\">", "</div>", 1),
        ("", "<table><tr><td>", "</td></tr></table>", 3),
    ] {
        assert_eq!(count(&nested(css, start, end, 8), plain), 0, "{start}");
        assert_eq!(count(&nested(css, start, end, 11), plain), 3 * parts, "{start}");
    }
    assert_eq!(count(&nested("div{color:red}", "<div>", "</div>", 40), plain), 0);
    let turned = nested("", "<span dir=\"rtl\">", "</span>", 22);
    assert_eq!(count(&turned, "direction:inherit!important"), 2);
    let first = nested("div::first-line{color:red}", "<div>", "</div>", 5);
    assert_eq!(count(&first, "data-moqui-within=\"\""), 4, "{first}");
    // the looks of the sheets that a page takes in count too
    let mut looks = Looks::default();
    looks.rule("div", "display:table;");
    let source = page(&format!("{}{}", "<div>".repeat(10), "</div>".repeat(10)));
    let (tree, _) = pages::settled(source.as_bytes(), Kind::Markup, &refs(), looks).unwrap();
    assert_eq!(count(&tree.write(), plain), 2);
}

#[test]
fn the_parts_of_a_drawing_take_in_so_much_of_each_other() {
    let count = |text: &str, part: &str| text.matches(part).count();
    // a drawing as they are: each part named a few times, by an attribute, a class or an element around them
    let plain = "<defs><g id=\"a\"><path d=\"M0 0L1 1\"/></g><linearGradient id=\"b\"><stop/></linearGradient><clipPath id=\"c\"><rect/></clipPath></defs>\
        <style>.x{fill:url(#b)}</style><use href=\"#a\"/><use href=\"#a\"/><rect class=\"x\" clip-path=\"url(#c)\"/>";
    let written = drawn(plain);
    assert_eq!(
        (count(&written, "href=\"#a\""), count(&written, "none!important")),
        (2, 0),
        "{written}"
    );
    assert!(written.contains("clip-path=\"url(&quot;#c&quot;)\""), "{written}");
    // each group has the one before it twice, so it is twice as much
    let groups: String = (1..20)
        .map(|at| format!("<g id=\"g{at}\"><use href=\"#g{0}\"/><use href=\"#g{0}\"/></g>", at - 1))
        .collect();
    let left = count(&drawn(&format!("<path id=\"g0\"/>{groups}")), "href=");
    assert!((10..38).contains(&left), "{left}");
    // one in itself, by a class too
    let circle = drawn(
        "<style>.x{mask:url(#m)}</style><mask id=\"m\"><rect class=\"x\"/></mask><g id=\"a\"><use href=\"#a\"/></g>",
    );
    assert_eq!(
        (count(&circle, "href="), count(&circle, "mask:none!important")),
        (0, 1),
        "{circle}"
    );
    // of any namespace, and of all that an element draws again
    let shown = "<style>@namespace s \"http://www.w3.org/2000/svg\"; s|use{fill:url(#p)}</style><pattern id=\"p\"><rect/></pattern>";
    let parts = format!("<g id=\"a\">{}</g><use href=\"#a\"/>", "<path/>".repeat(2000));
    assert_eq!(count(&drawn(&format!("{shown}{parts}")), "fill:none!important"), 1);
    // a marker is drawn at each point
    let line = "L1 1".repeat(40);
    let marked = |parts: usize| {
        let marker = format!("<marker id=\"m\">{}</marker>", "<path/>".repeat(parts));
        count(
            &drawn(&format!("{marker}<path d=\"M0 0{line}\" marker-mid=\"url(#m)\"/>")),
            "marker-mid=",
        )
    };
    assert_eq!((marked(5), marked(2000)), (1, 0));
}

#[test]
fn the_lines_of_drawings_are_so_many() {
    let count = |text: &str, part: &str| text.matches(part).count();
    let line = |points: usize| format!("M0 0{}", "L1.5.5".repeat(points));
    let svg = |inner: &str| format!("<svg xmlns=\"http://www.w3.org/2000/svg\">{inner}</svg>");
    // a map as they are: many lines of some thousand points, of which the long ones are thin then
    let country = format!("<path d=\"{}\"/>", line(4000));
    let (thin, away) = ("stroke-width:1px!important", "display:none!important");
    let few = shown(&svg(&country.repeat(4))).unwrap();
    assert_eq!((count(&few, thin), count(&few, away)), (0, 0));
    let map = shown(&svg(&format!("{}<path d=\"{}\"/>", country.repeat(20), line(9)))).unwrap();
    assert_eq!((count(&map, thin), count(&map, away)), (20, 0));
    // more than a drawing has, by a part that is drawn again too, and more than a page has
    assert_eq!(count(&shown(&svg(&country.repeat(26))).unwrap(), away), 1);
    let again = format!("<g id=\"a\">{country}</g>{}", "<use href=\"#a\"/>".repeat(25));
    assert_eq!(count(&shown(&svg(&again)).unwrap(), away), 1);
    assert_eq!(count(&shown(&svg(&country.repeat(20)).repeat(3)).unwrap(), away), 2);
    // commands count without a number too
    assert_eq!(
        count(
            &shown(&svg(&format!("<path d=\"M0 0{}\"/>", "z".repeat(100_001)))).unwrap(),
            away
        ),
        1
    );
    // dashes, by a rule or an attribute of what is around: a few stay, letters have an outline too
    let plain = "stroke-dasharray:none!important";
    let dashed = |inner: &str| {
        let ruled = shown(&format!(
            "<style>.d{{stroke-dasharray:3 2}}</style>{}",
            svg(&format!("<g class=\"d\">{inner}</g>"))
        ))
        .unwrap();
        let said = shown(&svg(&format!("<g stroke-dasharray=\"3 2\">{inner}</g>"))).unwrap();
        assert_eq!(count(&ruled, plain), count(&said, plain));
        count(&said, plain) > 0
    };
    assert!(
        !dashed("<path d=\"M0 0L1 1\"/>") && dashed(&country) && dashed(&format!("<text>{}</text>", "a ".repeat(500)))
    );
}

#[test]
fn a_page_that_is_too_much_is_refused() {
    let is_over = |body: &str| shown(body) == Err(Fault::TooComplicated);
    assert!(!is_over(&format!(
        "<table>{}</table>",
        "<tr><td colspan=\"2\">a</td><td>b</td></tr>".repeat(500)
    )));
    let wide = shown("<table><tr><td colspan=\"9000\" rowspan=\"9000\">a</td></tr></table>").unwrap();
    assert!(wide.contains("<td colspan=\"100\" rowspan=\"100\">"), "{wide}");
    for body in [
        "<b/>".repeat(25_001),
        format!("{}{}", "<b>".repeat(60), "</b>".repeat(60)),
        "\u{202e}".repeat(21),
        format!("<style>{}</style>{}", "b{color:red}".repeat(9000), "<b/>".repeat(9000)),
        format!("<table><tr>{}</tr></table>", "<td/>".repeat(1001)),
        "\u{202e}".repeat(2001),
        "a".repeat(20_001),
    ] {
        assert!(is_over(&body), "{}", &body[..20]);
    }
}

#[test]
fn the_reader_has_the_same_lists() {
    let path = "../../runtime/components/base/webroot/screen/webroot/js/WebrootBookBounds.js";
    let script = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(path)).unwrap();
    let words = |text: &str| {
        text.split([' ', '\\', '\n'])
            .filter(|word| !word.is_empty())
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    for (name, list) in [
        ("PROPERTIES", bounds::PROPERTIES),
        ("FUNCTIONS", bounds::FUNCTIONS),
        ("WORDS", bounds::WORDS),
        ("PSEUDO", selectors::PSEUDO),
    ] {
        let (_, after) = script.split_once(&format!("const {name} = ")).unwrap();
        let (_, after) = after.split_once('"').unwrap();
        assert_eq!(words(after.split('"').next().unwrap()), words(list), "{name}");
    }
    for (name, most) in [
        ("MOST_DEPTH", bounds::MOST_DEPTH),
        ("MOST_BOXES", looks::MOST_BOXES as usize),
        ("MOST_TURNED", looks::MOST_TURNED as usize),
        ("MOST_COMPOUNDS", selectors::MOST_COMPOUNDS),
        ("MOST_ATTRIBUTES", selectors::MOST_ATTRIBUTES),
        ("MOST_LINES_DRAWN", bounds::MOST_LINES_DRAWN as usize),
        ("MOST_LINES_OF_ALL", bounds::MOST_LINES_OF_ALL as usize),
        ("MOST_LINES_WIDE", bounds::MOST_LINES_WIDE as usize),
        ("MOST_LINES_DASHED", bounds::MOST_LINES_DASHED as usize),
    ] {
        assert!(script.contains(&format!("{name} = {most}")), "{name}");
    }
}

#[test]
fn a_picture_in_an_address_is_one_by_its_bytes() {
    use base64::prelude::{Engine, BASE64_STANDARD};
    let refs = refs();
    let data = |kind: &str, bytes: &[u8]| format!("data:{kind};base64,{}", BASE64_STANDARD.encode(bytes));
    let png = data("image/png", PNG);
    assert_eq!(refs.load(&data("text/html", PNG), Kind::Picture), Some(png.clone()));
    assert_eq!(refs.load(&png, Kind::Font), None);
    assert_eq!(
        refs.load(&data("image/png", b"<svg onload=\"go()\"/>"), Kind::Picture),
        None
    );
    assert_eq!(refs.load("data:image/svg+xml,<svg/>", Kind::Picture), None);
}

#[test]
fn words_are_found_with_their_places() {
    let source = format!(
        "{XHTML}<head><title>coffee</title></head><body><h1>Tea</h1><p id=\"a;b\">Some <i>Cof</i>fee\u{ad} in the\n   Caf\u{e9}<!-- x --> now. </p>\
         <script>coffee</script><p>cof</p><p>fee and <span>\u{1f600} \u{201c}tea\u{201d}</span></p></body></html>"
    );
    let tree = pages::cleaned(source.as_bytes(), Kind::Markup, &refs()).unwrap();
    let find = |words: &str| search::find(&tree, &search::folded(words), &mut room(0, 10, 10_000));
    let hits = find("COFFEE  in");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].at, "/4/4[a^;b],/2/1:0,/3:7");
    assert_eq!(
        (hits[0].before.as_str(), hits[0].words.as_str()),
        ("Some ", "Coffee\u{ad} in")
    );
    assert_eq!(hits[0].after, " the Caf\u{e9} now. ");
    // the text goes on after a comment, and accents and quotes make no difference
    assert_eq!(find("cafe now")[0].at, "/4/4[a^;b],/3:15,/3:23");
    assert_eq!(find("\"tea\"")[0].at, "/4/10/2,/1:3,/1:8");
    // words of two paragraphs are not one, and those of a script are none
    assert_eq!(find("coffee").len(), 1);
    assert!(find("coffee fee").is_empty());

    // as many as there is room for, and the others after those
    let mut one = room(0, 1, 10_000);
    let first = search::find(&tree, "tea", &mut one);
    assert_eq!((first.len(), one.is_full), (1, true));
    let mut small = room(0, 10, first[0].size());
    assert_eq!(search::find(&tree, "tea", &mut small), first);
    assert!(small.is_full);
    let mut rest = room(1, 10, 10_000);
    assert_eq!(search::find(&tree, "tea", &mut rest)[0].at, "/4/10/2,/1:4,/1:7");
    assert!(!rest.is_full);
}

fn room(skip: usize, finds: usize, bytes: usize) -> Room {
    Room {
        skip,
        finds,
        bytes,
        is_full: false,
    }
}

#[test]
fn a_place_says_an_id_that_is_not_long() {
    let id = "a".repeat(200);
    let source = format!("{XHTML}<head/><body><p id=\"{id}\">tea</p><p id=\"{id}b\">tea</p></body></html>");
    let tree = pages::cleaned(source.as_bytes(), Kind::Markup, &refs()).unwrap();
    let hits = search::find(&tree, "tea", &mut room(0, 10, 10_000));
    assert_eq!(hits[0].at, format!("/4/2[{id}],/1:0,/1:3"));
    assert_eq!(hits[1].at, "/4/4,/1:0,/1:3");
}

#[test]
fn a_search_goes_on_after_what_an_answer_gave() {
    assert_eq!(cursor(""), Some((0, 0)));
    assert_eq!(cursor("12.3"), Some((12, 3)));
    for after in ["12", "a.b", "-1.0", "1.18446744073709551615"] {
        assert_eq!(cursor(after), None, "{after}");
    }
}

#[test]
fn a_file_is_read_in_the_letters_it_says() {
    assert_eq!(pages::text_of("\u{feff}<p>\u{e9}</p>".as_bytes()), "<p>\u{e9}</p>");
    assert_eq!(
        pages::text_of(b"<?xml version=\"1.0\" encoding=\"iso-8859-1\"?><p>\xe9</p>")
            .chars()
            .rev()
            .nth(4),
        Some('\u{e9}')
    );
    assert_eq!(pages::text_of(b"p { content: '\xe9' }"), "p { content: '\u{e9}' }");
    let utf16: Vec<u8> = "\u{feff}<p>x</p>".encode_utf16().flat_map(u16::to_le_bytes).collect();
    assert_eq!(pages::text_of(&utf16), "<p>x</p>");
}

/// A book of files in their order.
struct Made(Vec<(String, Vec<u8>)>);

const CONTAINER: &str = "<container xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\"><rootfiles>\
    <rootfile full-path=\"OEBPS/book.opf\" media-type=\"application/oebps-package+xml\"/></rootfiles></container>";
const PACKAGE: &str = r##"<?xml version="1.0"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id">
<metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
  <dc:identifier id="id">urn:uuid:01234567-89ab-cdef-0123-456789abcdef</dc:identifier>
  <dc:identifier>978-0-306-40615-7</dc:identifier>
  <dc:title id="t1">The Garden &amp; the Lane</dc:title><meta refines="#t1" property="title-type">main</meta>
  <dc:creator id="c1">Carol Jones</dc:creator><meta refines="#c1" property="role" scheme="marc:relators">aut</meta>
  <meta refines="#c1" property="file-as">Jones, Carol</meta>
  <dc:contributor id="c2">Sam Jones</dc:contributor><meta refines="#c2" property="role">ill</meta>
  <dc:language>en-GB</dc:language><dc:publisher>Lane Press</dc:publisher><dc:date>2026-05-03T00:00:00Z</dc:date>
  <dc:description>&lt;p&gt;About a &lt;b&gt;garden&lt;/b&gt;.&lt;/p&gt;&lt;p&gt;And a lane.&lt;/p&gt;</dc:description>
  <meta property="belongs-to-collection" id="s">Lanes</meta><meta refines="#s" property="collection-type">series</meta>
  <meta refines="#s" property="group-position">2.50</meta>
</metadata>
<manifest>
  <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
  <item id="cover" href="images/cover.png" media-type="image/png" properties="cover-image"/>
  <item id="one" href="text/one.xhtml" media-type="application/xhtml+xml" media-overlay="smil"/>
  <item id="two" href="text/two.xhtml" media-type="application/xhtml+xml"/>
  <item id="css" href="styles/book.css" media-type="text/css"/>
  <item id="font" href="fonts/serif.otf" media-type="application/vnd.ms-opentype"/>
  <item id="js" href="notes.js" media-type="text/javascript"/>
  <item id="smil" href="one.smil" media-type="application/smil+xml"/>
  <item id="gone" href="gone.xhtml" media-type="application/xhtml+xml"/>
  <item id="up" href="../../up.xhtml" media-type="application/xhtml+xml"/>
</manifest>
<spine page-progression-direction="rtl"><itemref idref="one" id="r1"/><itemref idref="gone"/><itemref idref="two" linear="no" properties="page-spread-left"/></spine>
</package>"##;

impl Made {
    fn new() -> Self {
        let page = |words: &str| format!("{XHTML}<head/><body>{words}</body></html>").into_bytes();
        let files = [
            ("mimetype", b"application/epub+zip".to_vec()),
            ("META-INF/container.xml", CONTAINER.as_bytes().to_vec()),
            ("OEBPS/book.opf", PACKAGE.as_bytes().to_vec()),
            (
                "OEBPS/nav.xhtml",
                page(
                    "<nav epub:type=\"toc\"><ol><li><a href=\"text/one.xhtml\">One</a><ol><li><a href=\"text/one.xhtml#b\">Within</a></li></ol></li>\
                     <li><span>Two</span><ol><li><a href=\"https://example.com/\">Out</a></li><li><a href=\"text/two.xhtml\">Two</a></li></ol></li></ol></nav>\
                     <nav epub:type=\"page-list\"><ol><li><a href=\"text/two.xhtml#p9\">9</a></li></ol></nav>",
                ),
            ),
            ("OEBPS/images/cover.png", PNG.to_vec()),
            ("OEBPS/text/one.xhtml", page("<p>In the garden</p><script>go()</script><p id=\"b\">a garden</p>")),
            ("OEBPS/text/two.xhtml", page("<p>The lane by the garden</p>")),
            ("OEBPS/styles/book.css", b"p { color: red }".to_vec()),
            ("OEBPS/fonts/serif.otf", [b"OTTO".to_vec(), vec![7; 2000]].concat()),
            ("OEBPS/notes.js", b"go()".to_vec()),
            ("OEBPS/one.smil", b"<smil/>".to_vec()),
            ("up.xhtml", page("<p>Up</p>")),
        ];
        Self(files.map(|(name, bytes)| (name.to_string(), bytes)).to_vec())
    }

    fn with(mut self, name: &str, bytes: impl AsRef<[u8]>) -> Self {
        let bytes = bytes.as_ref().to_vec();
        match self.0.iter_mut().find(|(known, _)| known == name) {
            Some((_, old)) => *old = bytes,
            None => self.0.push((name.to_string(), bytes)),
        }
        self
    }

    fn package(self, from: &str, to: &str) -> Self {
        assert!(PACKAGE.contains(from), "{from}");
        self.with("OEBPS/book.opf", PACKAGE.replace(from, to))
    }

    fn zip(&self) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in &self.0 {
            let method = if name == "mimetype" {
                CompressionMethod::Stored
            } else {
                CompressionMethod::Deflated
            };
            zip.start_file(name, SimpleFileOptions::default().compression_method(method))
                .unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn source(&self) -> MemorySource {
        MemorySource::new(self.zip())
    }

    fn book(&self) -> Result<Book, Fault> {
        Book::read(&self.source(), &limits())
    }
}

fn limits() -> Limits {
    let _context = ExecutionContextFactory::test_context();
    Limits::now()
}

#[test]
fn a_book_says_what_it_is() {
    let book = apart(|| Made::new().book()).unwrap();
    let said = book.answer();
    for (name, value) in [
        ("title", json!("The Garden & the Lane")),
        ("language", json!("en-GB")),
        ("publisher", json!("Lane Press")),
        ("publishedDate", json!("2026-05-03")),
        ("isbn", json!("9780306406157")),
        ("description", json!("About a garden.\nAnd a lane.")),
        ("seriesName", json!("Lanes")),
        ("seriesPosition", json!("2.5")),
        ("coverMemberId", json!("cover")),
        ("layout", json!("reflowable")),
        ("direction", json!("rtl")),
        (
            "creatorList",
            json!([
                {"name": "Carol Jones", "role": "aut", "sortName": "Jones, Carol"},
                {"name": "Sam Jones", "role": "ill", "sortName": null},
            ]),
        ),
    ] {
        assert_eq!(said[name], value, "{name}");
    }
    let spine = &said["spineList"];
    assert_eq!(spine[0]["path"], "OEBPS/text/one.xhtml");
    assert_eq!(spine[0]["cfi"], "/6/2[r1]");
    assert_eq!(spine[0]["mediaOverlay"], "OEBPS/one.smil");
    // a page that is not there has its place, and nothing to read
    assert_eq!(spine[1]["path"], Json::Null);
    assert_eq!((&spine[2]["cfi"], &spine[2]["linear"]), (&json!("/6/6"), &json!(false)));
    assert_eq!(spine[2]["pageSpread"], "left");
    let contents = &said["contentsList"];
    assert_eq!(contents[0]["children"][0]["href"], "book:OEBPS/text/one.xhtml#b");
    assert_eq!(contents[1]["label"], "Two");
    assert_eq!(contents[1]["children"][0]["href"], Json::Null, "out of the book");
    assert_eq!(contents[1]["children"][1]["spineIndex"], 2);
    assert_eq!(said["pageList"][0]["fragment"], "p9");
    // what is above the package is none of its members
    assert!(book.member("up", "").is_none());
    assert!(book.member("", "OEBPS/book.opf").is_none());
}

#[test]
fn the_older_ways_are_read_too() {
    let ncx = "<ncx xmlns=\"http://www.daisy.org/z3986/2005/ncx/\"><navMap><navPoint><navLabel><text>One</text></navLabel><content src=\"text/one.xhtml\"/>\
        <navPoint><navLabel><text>Within</text></navLabel><content src=\"text/one.xhtml#b\"/></navPoint></navPoint></navMap></ncx>";
    let package = "<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"2.0\"><metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:opf=\"http://www.idpf.org/2007/opf\">\
        <dc:title>Bread & Butter</dc:title><dc:creator opf:role=\"aut\" opf:file-as=\"Jones, Bob\">Bob Jones</dc:creator><dc:contributor opf:role=\"bkp\">a program</dc:contributor>\
        <dc:identifier opf:scheme=\"ISBN\">0-306-40615-2</dc:identifier><dc:date opf:event=\"modification\">2026-01-01</dc:date><dc:date opf:event=\"publication\">1998-04</dc:date>\
        <meta name=\"cover\" content=\"pic\"/><meta name=\"calibre:series\" content=\"Loaves\"/><meta name=\"calibre:series_index\" content=\"3.0\"/>\
        <meta name=\"fixed-layout\" content=\"true\"/><meta name=\"original-resolution\" content=\"600x800\"/></metadata>\
        <manifest><item id=\"ncx\" href=\"toc.ncx\" media-type=\"application/x-dtbncx+xml\"/><item id=\"pic\" href=\"images/cover.png\" media-type=\"image/png\"/>\
        <item id=\"one\" href=\"text/one.xhtml\" media-type=\"application/xhtml+xml\"/></manifest><spine toc=\"ncx\"><itemref idref=\"one\"/></spine>\
        <guide><reference type=\"text\" title=\"Begin\" href=\"text/one.xhtml\"/></guide></package>";
    let book = Made::new()
        .with("OEBPS/toc.ncx", ncx)
        .with("OEBPS/book.opf", package)
        .book()
        .unwrap();
    let said = book.answer();
    for (name, value) in [
        ("title", json!("Bread & Butter")),
        (
            "creatorList",
            json!([{"name": "Bob Jones", "role": "aut", "sortName": "Jones, Bob"}]),
        ),
        ("isbn", json!("0306406152")),
        ("publishedDate", json!("1998-04")),
        ("seriesName", json!("Loaves")),
        ("seriesPosition", json!("3")),
        ("coverPath", json!("OEBPS/images/cover.png")),
        ("layout", json!("fixed")),
        ("viewportWidth", json!(600)),
    ] {
        assert_eq!(said[name], value, "{name}");
    }
    assert_eq!(said["contentsList"][0]["children"][0]["fragment"], "b");
    assert_eq!(said["landmarkList"][0]["type"], "text");
}

#[test]
fn each_list_is_read_from_the_folder_of_its_file() {
    let ncx = "<ncx><navMap><navPoint><navLabel><text>One</text></navLabel><content src=\"../text/one.xhtml\"/></navPoint></navMap></ncx>";
    let nav = format!("{XHTML}<body><nav epub:type=\"page-list\"><ol><li><a href=\"text/two.xhtml\">9</a></li></ol></nav></body></html>");
    let book = Made::new()
        .package(
            "<item id=\"js\"",
            "<item id=\"ncx\" href=\"lists/toc.ncx\" media-type=\"application/x-dtbncx+xml\"/><item id=\"js\"",
        )
        .with("OEBPS/lists/toc.ncx", ncx)
        .with("OEBPS/nav.xhtml", nav)
        .book()
        .unwrap();
    let said = book.answer();
    assert_eq!(said["contentsList"][0]["path"], "OEBPS/text/one.xhtml");
    assert_eq!(said["contentsList"][0]["spineIndex"], 0);
    assert_eq!(said["pageList"][0]["path"], "OEBPS/text/two.xhtml");
    assert_eq!(book.labels()[0].as_deref(), Some("One"));
}

#[test]
fn the_tag_of_a_book_is_that_of_its_pages() {
    let tag = |made: Made| made.book().unwrap().tag;
    let first = tag(Made::new());
    assert_eq!(tag(Made::new().package("Lane Press", "Another Press")), first);
    assert_eq!(tag(Made::new().with("OEBPS/styles/book.css", "p{}")), first);
    assert_ne!(tag(Made::new().with("OEBPS/text/two.xhtml", "<html/>")), first);
    assert_ne!(tag(Made::new().package("<itemref idref=\"gone\"/>", "")), first);
}

#[test]
fn a_hidden_font_is_as_it_was_and_a_locked_book_is_not_read() {
    let encryption = |method: &str, file: &str| {
        format!(
            "<encryption xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\" xmlns:enc=\"http://www.w3.org/2001/04/xmlenc#\"><enc:EncryptedData>\
             <enc:EncryptionMethod Algorithm=\"{method}\"/><enc:CipherData><enc:CipherReference URI=\"{file}\"/></enc:CipherData></enc:EncryptedData></encryption>"
        )
    };
    let font = [b"OTTO".to_vec(), vec![7; 2000]].concat();
    use sha1::{Digest, Sha1};
    let idpf = Sha1::digest(b"urn:uuid:01234567-89ab-cdef-0123-456789abcdef").to_vec();
    let adobe = 0x0123_4567_89ab_cdef_0123_4567_89ab_cdef_u128.to_be_bytes().to_vec();
    for (method, key, most) in [
        ("http://www.idpf.org/2008/embedding", idpf, 1040),
        ("http://ns.adobe.com/pdf/enc#RC", adobe, 1024),
    ] {
        let key = key.iter().cycle().take(most).chain(std::iter::repeat(&0));
        let hidden: Vec<u8> = font.iter().zip(key).map(|(byte, key)| byte ^ key).collect();
        let made = Made::new()
            .with("OEBPS/fonts/serif.otf", hidden)
            .with("META-INF/encryption.xml", encryption(method, "OEBPS/fonts/serif.otf"));
        let book = made.book().unwrap();
        let member = book.member("font", "").unwrap();
        assert_eq!(book.bytes(&made.source(), member, &limits()).unwrap(), font, "{method}");
    }
    let lock = |file: &str| {
        Made::new().with(
            "META-INF/encryption.xml",
            encryption("http://www.w3.org/2001/04/xmlenc#aes256-cbc", file),
        )
    };
    assert_eq!(lock("OEBPS/text/two.xhtml").book().err(), Some(Fault::Protected));
    let picture = lock("OEBPS/images/cover.png");
    let book = picture.book().unwrap();
    let cover = book.member("cover", "").unwrap();
    assert_eq!(
        book.bytes(&picture.source(), cover, &limits()).err(),
        Some(Fault::Protected)
    );
    let unread = Made::new().with("META-INF/encryption.xml", "no list");
    assert_eq!(unread.book().err(), Some(Fault::Damaged));
}

#[test]
fn a_file_that_is_no_book_is_told_apart() {
    let read = |bytes: Vec<u8>| Book::read(&MemorySource::new(bytes), &limits()).err();
    assert_eq!(read(b"%PDF-1.7".to_vec()), Some(Fault::Unsupported));
    let mut other = Made::new();
    other.0.retain(|(name, _)| name != "META-INF/container.xml");
    assert_eq!(read(other.zip()), Some(Fault::Unsupported));
    let whole = Made::new().zip();
    assert_eq!(read(whole[..whole.len() - 40].to_vec()), Some(Fault::Damaged));
    assert_eq!(
        Made::new().with("OEBPS/book.opf", "<package/>").book().err(),
        Some(Fault::Damaged)
    );
    // a password: the flag of each entry in the directory
    let mut locked = whole;
    let entries: Vec<usize> = (0..locked.len() - 4)
        .filter(|at| locked[*at..].starts_with(b"PK\x01\x02"))
        .collect();
    locked[entries[0] + 8] |= 1;
    assert_eq!(read(locked), Some(Fault::Encrypted));
}

#[test]
fn a_zip_is_read_by_its_directory_and_within_limits() {
    let made = Made::new()
        .with("OEBPS/../../out.xhtml", "x")
        .with("/root.xhtml", "x")
        .with("C:/a.xhtml", "x")
        .with("a#b.xhtml", "x")
        .with("a\\b.xhtml", "x");
    let zip = made.zip();
    let source = MemorySource::new(zip.clone());
    let all = limits();
    let members = archive::members(&source, &all).unwrap();
    assert_eq!(
        members.len(),
        Made::new().0.len(),
        "a name that is no plain path is no member"
    );
    let name = "OEBPS/text/two.xhtml";
    let entry = members[name];
    assert_eq!(
        archive::member(&source, name, &entry, 1000, &all).unwrap(),
        made.0.iter().find(|(known, _)| known == name).unwrap().1
    );
    // limits: the member, the count, the file, and how much is made of little
    assert_eq!(
        archive::member(&source, name, &entry, 10, &all).err(),
        Some(Fault::TooLarge)
    );
    assert_eq!(
        archive::members(&source, &Limits { members: 3, ..all }).err(),
        Some(Fault::TooLarge)
    );
    assert_eq!(
        archive::members(&source, &Limits { bytes: 100, ..all }).err(),
        Some(Fault::TooLarge)
    );
    let blank = Made::new().with("blank", vec![b' '; 3 << 20]).source();
    let entry = archive::members(&blank, &all).unwrap()["blank"];
    assert_eq!(
        archive::member(&blank, "blank", &entry, 4 << 20, &all).err(),
        Some(Fault::TooLarge)
    );
    // two of one name, and a member whose own header has another
    let place = |zip: &[u8], name: &str, from: usize| {
        from + zip[from..]
            .windows(name.len())
            .position(|part| part == name.as_bytes())
            .unwrap()
    };
    let directory = place(&zip, "PK\u{1}\u{2}", 0);
    let mut twice = zip.clone();
    let at = place(&twice, "OEBPS/text/two.xhtml", directory);
    twice[at..at + 20].copy_from_slice(b"OEBPS/text/one.xhtml");
    assert_eq!(
        archive::members(&MemorySource::new(twice), &all).err(),
        Some(Fault::Damaged)
    );
    let mut other = zip;
    let at = place(&other, name, 0);
    other[at] = b'X';
    let other = MemorySource::new(other);
    let entry = archive::members(&other, &all).unwrap()[name];
    assert_eq!(
        archive::member(&other, name, &entry, 1000, &all).err(),
        Some(Fault::Damaged)
    );
}

#[test]
fn a_zip64_is_read() {
    let zip = Made::new().zip();
    let end = zip.len() - 22;
    let (count, size, at) = (
        &zip[end + 10..end + 12],
        &zip[end + 12..end + 16],
        &zip[end + 16..end + 20],
    );
    let mut large = zip[..end].to_vec();
    // the record of a zip64, what tells its place, and the older record that leaves its numbers to them
    large.extend(b"PK\x06\x06");
    large.extend(44_u64.to_le_bytes());
    large.extend([45, 0, 45, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    for number in [count, count, size, at] {
        large.extend(number.iter().copied().chain(std::iter::repeat(0)).take(8));
    }
    large.extend(b"PK\x06\x07\0\0\0\0");
    large.extend((end as u64).to_le_bytes());
    large.extend([1, 0, 0, 0]);
    large.extend(b"PK\x05\x06\0\0\0\0");
    large.extend([0xff; 12]);
    large.extend([0, 0]);
    let book = Book::read(&MemorySource::new(large), &limits()).unwrap();
    assert_eq!(book.answer()["title"], "The Garden & the Lane");
}

/// The bytes that a source was asked for.
struct Counted(MemorySource, std::sync::atomic::AtomicUsize);

impl ByteSource for Counted {
    fn len(&self) -> u64 {
        self.0.len()
    }

    fn read_at(&self, offset: u64, max: usize) -> Result<Vec<u8>, moqui_lib::error::Error> {
        let bytes = self.0.read_at(offset, max)?;
        self.1.fetch_add(bytes.len(), std::sync::atomic::Ordering::Relaxed);
        Ok(bytes)
    }
}

#[test]
fn a_large_book_is_read_in_parts() {
    let noise: Vec<u8> = (0..6_u32 << 20)
        .map(|at| at.wrapping_mul(2_654_435_761).to_be_bytes()[1])
        .collect();
    let made = Made::new().with("OEBPS/images/large.png", [PNG, &noise].concat());
    let source = Counted(made.source(), Default::default());
    Book::read(&source, &limits()).unwrap();
    let read = source.1.load(std::sync::atomic::Ordering::Relaxed);
    assert!(read < 200_000, "{read} bytes of {} were read", source.len());
}

#[test]
fn a_style_sheet_names_those_it_takes_in() {
    let book = Made::new()
        .package(
            "<item id=\"js\"",
            "<item id=\"c1\" href=\"styles/one.css\" media-type=\"text/css\"/><item id=\"c2\" href=\"styles/two.css\" media-type=\"text/css\"/><item id=\"js\"",
        )
        .with("OEBPS/styles/one.css", "@import 'two.css'; @import 'two.css'; p { color: red }")
        .with("OEBPS/styles/two.css", "@import 'one.css'; p { color: blue }");
    let book = apart(|| book.book()).unwrap();
    let named = |path: &str| {
        let named = book.named(book.member("", path).unwrap());
        let sheets = named.into_iter().filter(|(_, kind)| *kind == Kind::Style);
        sheets.map(|(path, _)| path).collect::<Vec<_>>()
    };
    assert_eq!(named("OEBPS/styles/one.css"), ["OEBPS/styles/two.css"]);
    assert!(named("OEBPS/styles/two.css").is_empty());
    assert!(named("OEBPS/text/one.xhtml").len() > 2);
}

#[test]
fn a_book_of_many_style_sheets_keeps_its_imports() {
    let (mut items, mut book) = (String::new(), Made::new());
    for at in 0..260 {
        items += &format!("<item id=\"c{at}\" href=\"styles/c{at}.css\" media-type=\"text/css\"/>");
        let import = if at == 0 { "" } else { "@import 'c0.css';" };
        book = book.with(
            &format!("OEBPS/styles/c{at}.css"),
            format!("{import} p {{ color: red }}"),
        );
    }
    let book = book.package("<item id=\"js\"", &format!("{items}<item id=\"js\""));
    let book = apart(|| book.book()).unwrap();
    for at in 1..260 {
        let named = book.named(book.member("", &format!("OEBPS/styles/c{at}.css")).unwrap());
        assert!(named.contains_key("OEBPS/styles/c0.css"), "{at}: {named:?}");
    }
}

#[test]
fn a_book_is_read_once_and_its_members_as_they_are_now() {
    let _lock = crate::user::session::cookie_property_lock();
    moqui_lib::env::set_property(
        "moqui_conf__webapp_list__webapp__WEBROOT__session_config__cookie_key",
        base64::Engine::encode(&base64::engine::general_purpose::STANDARD, [7; 32]),
    );
    let context = ExecutionContextFactory::test_context();
    let _entered = context.enter();
    let dir = std::env::temp_dir().join(format!("moqui-book-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("lane.epub");
    let location = format!("file:{}", file.display());
    let limits = Limits::now();
    let write = |made: Made| std::fs::write(&file, made.zip()).unwrap();
    write(Made::new());
    let get = |path: &str, tag: &str| apart(|| member(&location, "", path, tag));
    let text = |found: &BTreeMap<String, Value>, name: &str| found.get(name).map(to_plain_string).unwrap_or_default();

    let first = apart(|| opened(&location, &limits)).unwrap();
    let store = Store::open().unwrap();
    let name = Name::of(&location, context.factory().resource(), &store).unwrap();
    assert!(store.beside(&name.key, KEPT).is_some());
    let page = get("OEBPS/text/one.xhtml", &first.book.tag).unwrap();
    assert_eq!(text(&page, "contentType"), "application/xhtml+xml;charset=UTF-8");
    assert_eq!(text(&page, "memberId"), "one");
    assert!(text(&page, "text").contains("<x-removed data-moqui-was=\"script\"></x-removed><p id=\"b\">a garden</p>"));
    assert_eq!(
        get("OEBPS/text/one.xhtml", "").unwrap()["contentTag"],
        page["contentTag"]
    );
    let cover = get("OEBPS/images/cover.png", "").unwrap();
    assert_eq!(text(&cover, "contentType"), "image/png");
    assert!(matches!(&cover["contentBytes"], Value::Bytes(bytes) if bytes == PNG));
    assert_eq!(get("OEBPS/notes.js", "").err(), Some(Fault::Unsupported));
    assert_eq!(get("OEBPS/book.opf", "").err(), Some(Fault::NoMember));

    // found a few at a time, each once
    let mut places = Vec::new();
    let mut after = (0, 0);
    loop {
        let found = apart(|| find(&location, "garden", "", after, 2)).unwrap();
        let Value::List(matches) = &found["matchList"] else {
            panic!("{found:?}")
        };
        places.extend(matches.iter().map(|hit| match hit {
            Value::Map(hit) => (
                hit.get("cfi").map(to_plain_string),
                hit.get("label").map(to_plain_string),
            ),
            _ => (None, None),
        }));
        let next = text(&found, "after");
        if next.is_empty() {
            break;
        }
        after = cursor(&next).unwrap();
    }
    let place = |cfi: &str, label: &str| (Some(format!("epubcfi({cfi})")), Some(label.to_string()));
    assert_eq!(
        places,
        [
            place("/6/2[r1]!/4/2,/1:7,/1:13", "One"),
            place("/6/2[r1]!/4/6[b],/1:2,/1:8", "One"),
            place("/6/6!/4/2,/1:16,/1:22", "Two"),
        ]
    );

    // another book in its place
    write(Made::new().with(
        "OEBPS/text/one.xhtml",
        format!("{XHTML}<head/><body><p>Another</p></body></html>"),
    ));
    assert_eq!(get("OEBPS/text/one.xhtml", &first.book.tag).err(), Some(Fault::Changed));
    assert!(text(&get("OEBPS/text/one.xhtml", "").unwrap(), "text").contains("Another"));
    let _ = std::fs::remove_dir_all(&dir);
}
