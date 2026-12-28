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

//! A file made a page (plans/File-Opening.md, step A4): what each format keeps, the pictures, what is told, the limits, and that
//! a process of its own gives the same.

use std::io::{Cursor, Write};

use super::markup::PAGE;
#[cfg(feature = "image")]
use super::markup::{ALL_PICTURES, PICTURE, PICTURES};
use super::*;

#[path = "office_convert_tests.rs"]
mod office;
#[path = "rtf_convert_tests.rs"]
mod rtf;

const TIME: Duration = Duration::from_secs(60);

fn made(name: &str, bytes: &[u8]) -> Result<Converted> {
    convert(name, "", bytes, false, TIME)
}

/// The one page's Markdown.
fn page(name: &str, bytes: &[u8]) -> String {
    let made = made(name, bytes).unwrap();
    assert_eq!(made.sections.len(), 1);
    made.sections[0].markdown.clone()
}

#[cfg(feature = "image")]
fn notes(made: &Converted) -> Vec<(&str, usize)> {
    made.notes.iter().map(|(code, count)| (*code, *count)).collect()
}

#[cfg(feature = "image")]
fn filenames(made: &Converted) -> Vec<&str> {
    made.pictures.iter().map(|picture| picture.filename.as_str()).collect()
}

/// A picture of one color, whose bytes are its own.
#[cfg(feature = "image")]
fn picture(color: u8, format: ::image::ImageFormat) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    ::image::RgbImage::from_pixel(2, 2, ::image::Rgb([color, 0, 9]))
        .write_to(&mut out, format)
        .unwrap();
    out.into_inner()
}

#[cfg(feature = "image")]
fn png(color: u8) -> Vec<u8> {
    picture(color, ::image::ImageFormat::Png)
}

#[cfg(feature = "image")]
fn data(kind: &str, bytes: &[u8]) -> String {
    use base64::Engine as _;
    let coded = base64::engine::general_purpose::STANDARD.encode(bytes);
    format!("data:{kind};base64,{coded}")
}

/// The Markdown of a page is read again while other files are read; a file that takes memory waits its turn.
#[test]
fn only_a_small_text_is_read_without_a_place() {
    for (kind, size, takes) in [
        ("md", 2 * PAGE, false),
        ("txt", 0, false),
        ("md", 5 * PAGE, true),
        ("html", 1, true),
        ("docx", 1, true),
    ] {
        assert_eq!(takes_place(kind, size), takes, "{kind} {size}");
    }
}

fn zipped(parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in parts {
        zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// A book with a manifest of `items` (id, href, media type and properties) and a spine of `spine`, and its parts.
fn book(items: &[[&str; 4]], spine: &[&str], parts: &[(&str, &[u8])]) -> Vec<u8> {
    let items: String = items
        .iter()
        .map(|[id, href, kind, properties]| {
            format!(r#"<item id="{id}" href="{href}" media-type="{kind}" properties="{properties}"/>"#)
        })
        .collect();
    let spine: String = spine.iter().map(|id| format!(r#"<itemref idref="{id}"/>"#)).collect();
    let manifest = format!(
        "<package><metadata><dc:title>The\n Book &amp; more</dc:title><dc:title>Other</dc:title></metadata>\
         <manifest>{items}</manifest><spine>{spine}</spine></package>"
    );
    let container = r#"<container><rootfiles><rootfile full-path="OPS/m.opf"/></rootfiles></container>"#;
    let mut all = vec![
        ("META-INF/container.xml", container.as_bytes()),
        ("OPS/m.opf", manifest.as_bytes()),
    ];
    all.extend_from_slice(parts);
    zipped(&all)
}

const XHTML: &str = "application/xhtml+xml";

fn chapter(body: &str) -> Vec<u8> {
    format!("<?xml version=\"1.0\"?>\n<!DOCTYPE html>\n<html><head><title>x</title></head><body>{body}</body></html>")
        .into_bytes()
}

#[cfg(feature = "image")]
#[test]
fn an_html_file_is_a_page_with_its_pictures() {
    let (one, bmp) = (png(1), picture(2, ::image::ImageFormat::Bmp));
    let svg = "data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciLz4=";
    let html = format!(
        r##"<html><head><title>Of &amp; the
        head</title></head><body><p><b>Hi</b> <a href="https://x.example/a">out</a> <a href="#n">note</a>
        <a href="JavaScript:alert(1)">run</a> <a href="file:///etc/x">disk</a> <a href="tel:+1555">call</a></p>
        <img src="{one}" alt="A"><img src="{one}" alt="again"><img src="{bmp}" alt="B">
        <img src="{svg}" alt="drawn"> <img src="data:image/png,x" alt="bare"> <img src="data:image/png;base64,iVBORw0KGgo=" alt="cut">
        <img src="pics/a.png" alt="near"> <img src="https://x.example/i.png" alt="far"></body></html>"##,
        one = data("image/png", &one),
        // its type is that of its bytes
        bmp = data("image/svg+xml", &bmp),
    );
    let made = made("Notes.HTM", html.as_bytes()).unwrap();
    assert_eq!((made.format.as_str(), made.title.as_str()), ("html", "Of & the head"));
    let page = &made.sections[0];
    assert_eq!(
        page.markdown,
        "**Hi** [out](https://x.example/a) note run disk [call](tel:+1555)\n\n\
         ![A](_attachments/picture.png)![again](_attachments/picture.png)![B](_attachments/picture-2.png) \
         drawn bare cut near ![far](https://x.example/i.png)\n"
    );
    assert_eq!(page.files, ["picture.png", "picture-2.png"]);
    assert_eq!(filenames(&made), ["picture.png", "picture-2.png"]);
    assert_eq!(made.pictures[0].bytes, one);
    assert_eq!(made.pictures[1].content_type, "image/png");
    assert_eq!(
        notes(&made),
        [
            ("linksAsWords", 3),
            ("picturesElsewhere", 1),
            ("picturesMissing", 1),
            ("picturesRefused", 3)
        ]
    );
}

#[test]
fn an_html_file_s_article_is_kept_alone_when_there_is_one() {
    for (html, text, title, article) in [
        (
            "<title>T</title><p>menu</p><main>m<article><h1>A <i>b</i></h1></article></main>",
            "# A *b*\n",
            "A b",
            true,
        ),
        ("<title>T</title><p>menu</p><main>m</main>", "m\n", "T", true),
        ("<article>a</article><article>b</article>", "a\n\nb\n", "", false),
        ("<articles>a</articles>b", "ab\n", "", false),
    ] {
        let made = made("a.html", html.as_bytes()).unwrap();
        assert_eq!((made.sections[0].markdown.as_str(), made.title.as_str()), (text, title));
        assert_eq!(made.notes.contains_key(markup::ARTICLE), article, "{html}");
    }
}

/// How a text is written is what its mark, its type or the page itself says, and one that says nothing is read as UTF-8, or
/// else as a browser does, with a word on it.
#[test]
fn a_text_s_encoding_is_the_one_it_names() {
    for (mime, bytes, text, told) in [
        ("text/html", &b"<p>\xc3\xa9</p>"[..], "é\n", false),
        ("text/html", b"<meta charset='windows-1252'><p>\xe9</p>", "é\n", false),
        ("text/html; charset=\"iso-8859-2\"", b"<p>\xb1</p>", "ą\n", false),
        (
            "text/html",
            b"<?xml version='1.0' encoding='iso-8859-2'?><p>\xb1</p>",
            "ą\n",
            false,
        ),
        ("text/html", b"\xff\xfe<\0p\0>\0\xe9\0", "é\n", false),
        // it names one it could not be read in as far as that name
        ("text/html", b"<meta charset=utf-16><p>\xc3\xa9</p>", "é\n", false),
        ("text/html", b"<p>\xe9</p>", "é\n", true),
        ("text/html", b"<meta charset=utf-8><p>\xe9</p>", "\u{fffd}\n", true),
    ] {
        let made = convert("a.html", mime, bytes, false, TIME).unwrap();
        assert_eq!(made.sections[0].markdown, text);
        assert_eq!(made.notes.contains_key(markup::CHARACTERS), told, "{text}");
    }
}

#[test]
fn a_plain_text_keeps_its_lines_and_is_no_markup() {
    let text = b"# one\r\n- two <b> &amp; *x*\r\n\r\n\r\n1. three\rfour\n";
    assert_eq!(
        page("a.txt", text),
        "\\# one  \n\\- two \\<b\\> \\&amp; \\*x\\*\n\n1\\. three  \nfour\n"
    );
    let made = convert("Readme", "text/plain", b"a", false, TIME).unwrap();
    assert_eq!((made.format.as_str(), made.title.as_str()), ("txt", ""));
}

#[cfg(feature = "image")]
#[test]
fn a_markdown_file_is_as_it_was_but_for_its_pictures_and_links() {
    let (one, two) = (data("image/png", &png(1)), data("image/png", &png(2)));
    let text = format!(
        "---\ntitle: \"My: notes\"\ntags: [a]\n---\n\n# Head\n\n![A *b*]({one} \"t\") and ![][image1]\n\n\
         | a | b |\n|---|---|\n| ![c][Image1] | [\\*x](javascript:go) |\n\n\
         [![badge](https://x.example/b.png)](https://x.example/) [![in]({one})](vbscript:x) <data:text/html,x>\n\n\
         [to](Other.md#x) [mail](mailto:a@b.example) ![near](a.png) [ref][bad] [ok][good]\n\n\
         ```\n![no]({one}) [x](javascript:x)\n```\n\n<b>raw</b>\n\n\
         [image1]: <{two}>\n[bad]: javascript:go\n[good]: https://x.example/g\n"
    );
    let made = made("a.markdown", text.as_bytes()).unwrap();
    assert_eq!((made.format.as_str(), made.title.as_str()), ("md", "My: notes"));
    let page = &made.sections[0];
    let want = format!(
        "```yaml\ntitle: \"My: notes\"\ntags: [a]\n```\n\n# Head\n\n![A *b*](_attachments/picture.png) and \
         ![](_attachments/picture-2.png)\n\n\
         | a | b |\n|---|---|\n| ![c](_attachments/picture-2.png) | \\*x |\n\n\
         [![badge](https://x.example/b.png)](https://x.example/) ![in](_attachments/picture.png) data:text/html,x\n\n\
         [to](Other.md#x) [mail](mailto:a@b.example) near ref [ok][good]\n\n\
         ```\n![no]({one}) [x](javascript:x)\n```\n\n<b>raw</b>\n\n\
         \n\n[good]: https://x.example/g\n"
    );
    assert_eq!(page.markdown, want);
    assert_eq!(page.files, ["picture.png", "picture-2.png"]);
    assert_eq!(
        notes(&made),
        [("linksAsWords", 4), ("picturesElsewhere", 1), ("picturesMissing", 1)]
    );
}

#[test]
fn the_data_before_a_markdown_text_is_told_from_a_rule() {
    for (text, title, want) in [
        (
            "---\r\ntitle: 'It''s'\r\n---\r\nx\r\n",
            "It''s",
            "```yaml\ntitle: 'It''s'\n```\n\nx\n",
        ),
        ("---\na: `````\n...\nx", "", "``````yaml\na: `````\n``````\n\nx"),
        ("---\nSome text\n---\nmore", "", "---\nSome text\n---\nmore"),
        ("---\n\n# A `b`\n", "", "---\n\n# A `b`\n"),
        (
            "![x](https://x.example/i)\n\n# A `b` &amp; c #\n",
            "A b & c",
            "![x](https://x.example/i)\n\n# A `b` &amp; c #\n",
        ),
        ("", "", ""),
    ] {
        let made = made("a.md", text.as_bytes()).unwrap();
        assert_eq!((made.title.as_str(), made.sections[0].markdown.as_str()), (title, want));
    }
}

/// The parts of a small book: a cover that is a drawing with a picture, a page no contents name, two chapters, one of them in two
/// files, a note and a file that is not there.
#[cfg(feature = "image")]
fn small_book(contents: (&str, [&str; 4], &str)) -> Vec<u8> {
    let (contents_id, contents_item, contents) = contents;
    let cover = chapter(r#"<svg viewBox="0 0 1 1"><image xlink:href="Images/Cover%20Art.png"/></svg>"#);
    let imprint = chapter("<p>Printed by us</p>");
    let first = chapter(
        r#"<h2>I</h2><p>He <i>said</i>&nbsp;so.<a href="c2.xhtml#n1">1</a></p><p hidden="">secret</p>
        <img src="../Images/a.png" alt="Map"/><img src="Images/Cover%20Art.png" alt=""/> <img src="Images/none.png" alt="Gone"/>"#,
    );
    let more = chapter("<p>It went on.</p>");
    let second = chapter(r#"<h1>Two</h1><p>The end.</p><img src="Images/a.gif" alt="G"/>"#);
    let (picture, other, gif) = (png(1), png(2), picture(3, ::image::ImageFormat::Gif));
    book(
        &[
            contents_item,
            ["cover", "cover.xhtml", XHTML, ""],
            ["imprint", "imprint.xhtml", XHTML, ""],
            ["c1", "c%201.xhtml", XHTML, ""],
            ["c1b", "c1b.xhtml", XHTML, ""],
            ["c2", "c2.xhtml", XHTML, ""],
            ["gone", "gone.xhtml", XHTML, ""],
            ["font", "https://x.example/f.otf", "font/otf", ""],
        ],
        &[
            "cover",
            contents_id,
            "imprint",
            "c1",
            "c1b",
            "c2",
            "gone",
            "unknown",
            "c2",
        ],
        &[
            (contents_item[1], b""),
            ("OPS/contents", contents.as_bytes()),
            ("OPS/cover.xhtml", &cover),
            ("OPS/imprint.xhtml", &imprint),
            ("OPS/c 1.xhtml", &first),
            ("OPS/c1b.xhtml", &more),
            ("OPS/c2.xhtml", &second),
            ("OPS/Images/Cover Art.png", &picture),
            ("Images/a.png", &other),
            ("OPS/Images/a.gif", &gif),
        ],
    )
}

#[cfg(feature = "image")]
#[test]
fn a_book_is_a_page_or_one_for_each_chapter() {
    let nav = r##"<html><body><nav epub:type="landmarks"><a href="c%201.xhtml">Start</a></nav>
        <nav epub:type="toc"><ol><li><a href="c%201.xhtml#top">Chapter <b>One</b> &mdash; x</a><ol><li><a href="c%201.xhtml#b">Part b</a>
        </li></ol></li></ol></nav></body></html>"##;
    let ncx = r#"<!DOCTYPE ncx PUBLIC "-//NISO//DTD ncx 2005-1//EN" "http://www.daisy.org/z3986/2005/ncx-2005-1.dtd">
        <ncx><docTitle><text>B</text></docTitle><navMap><navPoint><navLabel><text>Chapter One &#8212; x</text></navLabel>
        <content src="c%201.xhtml"/></navPoint></navMap><pageList><pageTarget><navLabel><text>9</text></navLabel>
        <content src="c1b.xhtml"/></pageTarget></pageList></ncx>"#;
    for contents in [
        ("contents", ["contents", "contents", XHTML, "nav scripted"], nav),
        ("none", ["ncx", "contents", "application/x-dtbncx+xml", ""], ncx),
    ] {
        let file = small_book(contents);
        let split = convert("b.epub", "", &file, true, TIME).unwrap();
        assert_eq!(
            (split.format.as_str(), split.title.as_str()),
            ("epub", "The Book & more")
        );
        let pages: Vec<(&str, &str)> = split
            .sections
            .iter()
            .map(|section| (section.title.as_str(), section.markdown.as_str()))
            .collect();
        assert_eq!(
            pages,
            [
                ("", "![](_attachments/cover-art.png)\n\nPrinted by us\n"),
                (
                    "Chapter One — x",
                    "## I\n\nHe *said* so.1\n\n![Map](_attachments/a.png)![](_attachments/cover-art.png) Gone\n\nIt went on.\n"
                ),
                ("Two", "# Two\n\nThe end.\n\n![G](_attachments/a.gif)\n"),
            ]
        );
        assert_eq!(split.sections[1].files, ["a.png", "cover-art.png"]);
        assert_eq!(filenames(&split), ["cover-art.png", "a.png", "a.gif"]);
        let unread = if contents.0 == "none" { 3 } else { 2 };
        assert_eq!(
            notes(&split),
            [("linksAsWords", 1), ("partsUnread", unread), ("picturesMissing", 1)]
        );
        let whole = convert("b.epub", "", &file, false, TIME).unwrap();
        assert_eq!(whole.sections.len(), 1);
        let joined: Vec<&str> = pages.iter().map(|(_, markdown)| *markdown).collect();
        assert_eq!(whole.sections[0].markdown, joined.join("\n"));
        assert_eq!(whole.sections[0].files, ["cover-art.png", "a.png", "a.gif"]);
        assert_eq!((&whole.title, &whole.notes), (&split.title, &split.notes));
        // read by a process of its own it is the same, its pictures too
        let apart = crate::apart::tests::apart(|| convert("b.epub", "", &file, true, TIME));
        assert_eq!(apart, Ok(split));
    }
}

/// The page of contents may have more in it than the contents: only they are left out, and a heading over nothing else.
#[test]
fn a_page_of_contents_keeps_the_rest_of_its_text() {
    let nav = r#"<h1>X</h1><nav epub:type="toc"><ol><li><a href="a.xhtml">All of it</a></li></ol></nav>"#;
    for (rest, titled, text) in [("<p>The book</p>", "All of it", "# X\n\nThe book\n"), ("", "", "")] {
        let parts: [(&str, &[u8]); 1] = [("OPS/a.xhtml", &chapter(&format!("{nav}{rest}")))];
        let file = book(&[["a", "a.xhtml", XHTML, "nav"]], &["a"], &parts);
        let made = convert("b.epub", "", &file, true, TIME).unwrap();
        let [section] = &made.sections[..] else {
            panic!("{made:?}")
        };
        assert_eq!((section.title.as_str(), section.markdown.as_str()), (titled, text));
        assert!(made.notes.is_empty());
    }
}

/// Read apart, a file gives what it gives here: its page, its pictures or its refusal.
#[cfg(feature = "image")]
#[test]
fn a_file_converted_apart_is_the_one_converted_here() {
    let html = format!("<h1>A</h1><img src=\"{}\"><a href=x>b</a>", data("image/png", &png(1)));
    let list = b"<encryption><EncryptedKey/></encryption>";
    let locked = book(&[], &["x"], &[("META-INF/encryption.xml", list)]);
    let unread = book(&[["c", "c.xhtml", XHTML, ""]], &["c"], &[]);
    let long = format!("<p>{}more", "word ".repeat(PAGE / 5));
    for (name, bytes, refused) in [
        ("a.html", html.as_bytes(), None),
        ("a.html", b"", None),
        ("a.html", long.as_bytes(), Some("limit")),
        ("a.html", b"a\0b", Some("unsupportedFormat")),
        ("a.epub", &locked, Some("encrypted")),
        ("a.epub", &unread, Some("malformed")),
        ("a.epub", b"not a zip", Some("malformed")),
    ] {
        let read = || made(name, bytes);
        let (here, apart) = (read(), crate::apart::tests::apart(read));
        assert_eq!(here, apart, "{name}");
        assert_eq!(here.err(), refused, "{name}");
    }
}

#[test]
fn a_file_that_makes_no_page_says_why() {
    let ole = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1".to_vec();
    let mut wrapped = ole.clone();
    wrapped.resize(512, 0);
    wrapped.extend("EncryptedPackage\0".encode_utf16().flat_map(u16::to_le_bytes));
    wrapped.resize(640, 0);
    for (name, bytes, code, text) in [
        (
            "a.doc",
            &ole[..],
            "unsupportedFormat",
            "Save it as DOCX or ODT to read or import it here",
        ),
        (
            "a.docx",
            &wrapped,
            "encrypted",
            "The file is protected. Save a copy without a password and use that.",
        ),
        (
            "a.md",
            b"%PDF-1.7",
            "unsupportedFormat",
            "A file of this kind cannot be made a page.",
        ),
        (
            "a.txt",
            b"a\0",
            "unsupportedFormat",
            "A file of this kind cannot be made a page.",
        ),
        (
            "a.png",
            b"\x89PNG",
            "unsupportedFormat",
            "A file of this kind cannot be made a page.",
        ),
    ] {
        assert_eq!(made(name, bytes).err(), Some(code), "{name}");
        assert_eq!(refusal(code, name), text, "{name}");
    }
    assert_eq!(convert("a.md", "", b"a", false, Duration::ZERO).err(), Some("timeout"));
    assert_eq!(
        convert("a.epub", "", &book(&[], &["x"], &[]), false, Duration::ZERO).err(),
        Some("timeout")
    );
    assert_eq!(notes_told(&Notes::new(), true).len(), 0);
    let notes = Notes::from([(markup::PICTURES_MISSING, 3)]);
    let told: Vec<String> = notes_told(&notes, false).iter().map(to_plain_string).collect();
    assert_eq!(told, [NO_TEXT, "Pictures left out, as they are not in the file: 3"]);
}

/// A text past a limit is refused, never cut.
#[test]
fn a_text_too_long_for_a_page_is_refused() {
    let words = "word ".repeat(PAGE / 5);
    for name in ["a.md", "a.txt", "a.html"] {
        let text = words[..PAGE - 10].trim_end();
        assert_eq!(page(name, text.as_bytes()).trim_end(), text, "{name}");
        assert_eq!(
            made(name, format!("{words}more").as_bytes()).err(),
            Some("limit"),
            "{name}"
        );
    }
    // half a page a chapter: too long as one, and as pages of their own not
    let half = chapter(&format!("<h1>A</h1>{}", &words[..PAGE / 2]));
    let ids: Vec<String> = (0..17).map(|n| format!("c{n}")).collect();
    let names: Vec<String> = ids.iter().map(|id| format!("{id}.xhtml")).collect();
    let paths: Vec<String> = names.iter().map(|name| format!("OPS/{name}")).collect();
    let of = |count: usize| {
        let items: Vec<[&str; 4]> = (0..count).map(|n| [ids[n].as_str(), &names[n], XHTML, ""]).collect();
        let spine: Vec<&str> = ids[..count].iter().map(String::as_str).collect();
        let parts: Vec<(&str, &[u8])> = paths[..count].iter().map(|path| (path.as_str(), &half[..])).collect();
        book(&items, &spine, &parts)
    };
    let two = of(2);
    assert_eq!(made("a.epub", &two).err(), Some("limit"));
    assert_eq!(convert("a.epub", "", &two, true, TIME).unwrap().sections.len(), 2);
    // and all of them are more than is given at once
    assert_eq!(convert("a.epub", "", &of(17), true, TIME).err(), Some("limit"));
}

/// A picture past a limit is left out and counted, and its words stay.
#[cfg(feature = "image")]
#[test]
fn pictures_past_a_limit_are_counted() {
    // what follows a picture's end is not read
    let sized = |color: u8, size: usize| {
        let mut bytes = png(color);
        bytes.resize(size, color);
        bytes
    };
    let mut text = String::new();
    for n in 0..PICTURES + 2 {
        let picture = data("image/png", &sized(1, 100 + n));
        text.push_str(&format!("<img alt=\"p{n}\" src=\"{picture}\"> "));
    }
    let many = made("a.html", text.as_bytes()).unwrap();
    assert_eq!(many.pictures.len(), PICTURES);
    assert_eq!(notes(&many), [("picturesBeyond", 2)]);
    assert!(many.sections[0].markdown.ends_with("p200 p201\n"));

    let most = PICTURE / 1024 / 1024;
    assert_eq!((most, ALL_PICTURES / 1024 / 1024), (10, 32));
    let large: Vec<Vec<u8>> = (0..5)
        .map(|n| sized(n, if n == 0 { PICTURE + 1 } else { PICTURE }))
        .collect();
    let names: Vec<String> = (0..5).map(|n| format!("OPS/{n}.png")).collect();
    let body: String = (0..5)
        .map(|n| format!("<img src=\"{n}.png\" alt=\"p{n}\"/> "))
        .collect();
    let body = chapter(&body);
    let mut parts: Vec<(&str, &[u8])> = vec![("OPS/c.xhtml", &body)];
    parts.extend(
        names
            .iter()
            .zip(&large)
            .map(|(name, bytes)| (name.as_str(), &bytes[..])),
    );
    let made = made("a.epub", &book(&[["c", "c.xhtml", XHTML, ""]], &["c"], &parts)).unwrap();
    assert_eq!(
        made.sections[0].markdown,
        "p0 ![p1](_attachments/1.png) ![p2](_attachments/2.png) ![p3](_attachments/3.png) p4\n"
    );
    assert_eq!(notes(&made), [("picturesBeyond", 2)]);
}
