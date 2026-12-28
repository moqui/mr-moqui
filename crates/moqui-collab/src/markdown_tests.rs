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

fn round(markdown: &str) -> String {
    let doc = Doc::new();
    seed(&doc, markdown);
    text_of(&doc)
}

/// The markdown of `doc`, which is within its bounds.
fn text_of(doc: &Doc) -> String {
    render(doc).unwrap()
}

/// The structure y-prosemirror reads: element names, attributes and the marks of each text run.
fn outline(doc: &Doc) -> String {
    fn walk<T: ReadTxn>(txn: &T, node: &impl XmlFragment, out: &mut String) {
        for child in node.children(txn) {
            match child {
                XmlOut::Element(element) => {
                    out.push('<');
                    out.push_str(element.tag());
                    let mut attributes: Vec<(String, String)> = element
                        .attributes(txn)
                        .map(|(key, value)| (key.to_string(), value.to_string(txn)))
                        .collect();
                    attributes.sort();
                    for (key, value) in attributes {
                        out.push_str(&format!(" {key}={value}"));
                    }
                    out.push('>');
                    walk(txn, &element, out);
                    out.push_str(&format!("</{}>", element.tag()));
                }
                XmlOut::Text(text) => {
                    for diff in text.diff(txn, |_| ()) {
                        let mut names: Vec<String> = diff
                            .attributes
                            .map(|map| map.keys().map(|key| key.to_string()).collect())
                            .unwrap_or_default();
                        names.sort();
                        out.push_str(&format!("[{}]{}", names.join(","), diff.insert.to_string(txn)));
                    }
                }
                XmlOut::Fragment(_) => {}
            }
        }
    }
    let fragment = doc.get_or_insert_xml_fragment(FRAGMENT);
    let txn = doc.transact();
    let mut out = String::new();
    walk(&txn, &fragment, &mut out);
    out
}

#[test]
fn the_editor_structure_of_a_page() {
    let doc = Doc::new();
    seed(
        &doc,
        "# Title\n\nSome **bold** and [a link](https://example.com).\n\n- one\n- two\n",
    );
    assert_eq!(
        outline(&doc),
        "<heading level=1>[]Title</heading><paragraph>[]Some [bold]bold[] and [link]a link[].</paragraph>\
         <bulletList><listItem><paragraph>[]one</paragraph></listItem><listItem><paragraph>[]two</paragraph></listItem></bulletList>"
    );
}

#[test]
fn normalized_markdown_reads_back_as_it_was() {
    for text in [
        "# Title\n\nA paragraph with **bold**, *italic*, ~~gone~~ and `code`.\n",
        "## Lists\n\n- one\n- two\n  - nested\n\n1. first\n2. second\n",
        "> A quote\n>\n> - in a list\n",
        "```rust\nfn main() {}\n```\n",
        "Line one\\\nline two\n",
        "---\n\n![A cat](/img/cat.png)\n",
        "| A | B |\n| --- | --- |\n| 1 | 2 |\n",
        "A [[Wiki Link]] and [text](Other/Page) and <u>under</u> and snake_case_name.\n",
        "**bold *both* bold**\n",
    ] {
        assert_eq!(round(text), text, "{text}");
    }
}

#[test]
fn markdown_is_normalized_once_then_stable() {
    let source = "Title\n=====\n\n* star bullet\n+ plus bullet\n\n__strong__ and _em_\n\n    indented code\n";
    let once = round(source);
    assert_eq!(
        once,
        "# Title\n\n- star bullet\n\n* plus bullet\n\n**strong** and *em*\n\n```\nindented code\n```\n"
    );
    assert_eq!(round(&once), once);
}

#[test]
fn html_of_several_lines_stays_as_it_is_written() {
    for text in [
        "<p>first line\nsecond line</p>\n",
        "<div\nclass=\"x_y\">\n# no heading, 2*3\n</div>\n",
        "<pre>\na  b\n\n- c\\d\n</pre>\n",
        "<!-- one\n\n* two\n-->\n\nAfter it.\n",
        "> <div>\n> - x_y_\n> </div>\n",
        "Before <img src=\"/x/_attachments/a*b*.png\"> and after, 2\\*3\\*4.\n",
    ] {
        assert_eq!(round(text), text, "{text}");
    }
    // after the words of a list item
    assert_eq!(
        round("- one\n  <div>\n  x\n  </div>\n- two\n"),
        "- one\n\n  <div>\n  x\n  </div>\n- two\n"
    );
    assert_eq!(round("- one\n  # Two\n"), "- one\n\n  # Two\n");
}

#[test]
fn text_that_looks_like_markdown_is_escaped() {
    let doc = Doc::new();
    let fragment = doc.get_or_insert_xml_fragment(FRAGMENT);
    {
        let mut txn = doc.transact_mut();
        let paragraph = fragment.push_back(&mut txn, XmlElementPrelim::empty("paragraph"));
        paragraph.push_back(
            &mut txn,
            XmlTextPrelim::new("# not a heading, 2*3*4, [x](y) and 1. not a list"),
        );
    }
    let text = text_of(&doc);
    assert_eq!(text, "\\# not a heading, 2\\*3\\*4, \\[x](y) and 1. not a list\n");
    assert_eq!(round(&text), text);
}

#[test]
fn a_bracket_is_escaped_where_a_link_would_follow() {
    for (text, written) in [
        ("[one](a) [two] (b) [three](c)", "\\[one](a) [two] (b) \\[three](c)"),
        ("[a [b](c)", "\\[a \\[b](c)"),
        ("a list [1] and an open [ bracket", "a list [1] and an open [ bracket"),
        ("ü[é](x) 12. ", "ü\\[é](x) 12. "),
        ("12. twelve\n3) three", "12\\. twelve\n3\\) three"),
    ] {
        assert_eq!(escape_text(text), written);
    }
}

/// A document of one table, each row with as many cells as `rows` says, the first the header.
fn table(rows: &[usize]) -> Doc {
    let doc = Doc::new();
    let fragment = doc.get_or_insert_xml_fragment(FRAGMENT);
    {
        let mut txn = doc.transact_mut();
        let table = fragment.push_back(&mut txn, XmlElementPrelim::empty("table"));
        for (at, cells) in rows.iter().enumerate() {
            let row = table.push_back(&mut txn, XmlElementPrelim::empty("tableRow"));
            for cell in 0..*cells {
                let kind = if at == 0 { "tableHeader" } else { "tableCell" };
                let cell_node = row.push_back(&mut txn, XmlElementPrelim::empty(kind));
                let paragraph = cell_node.push_back(&mut txn, XmlElementPrelim::empty("paragraph"));
                paragraph.push_back(&mut txn, XmlTextPrelim::new(format!("{at}{cell}")));
            }
        }
    }
    doc
}

#[test]
fn a_table_with_short_rows_keeps_every_cell() {
    // a few short rows are filled out
    let text = text_of(&table(&[3, 1, 2]));
    assert_eq!(
        text,
        "| 00 | 01 | 02 |\n| --- | --- | --- |\n| 10 |  |  |\n| 20 | 21 |  |\n"
    );
    assert_eq!(round(&text), text);
    // a row longer than the header: the header and its rule take its columns, so the cells are read
    assert_eq!(text_of(&table(&[1, 2])), "| 00 |  |\n| --- | --- |\n| 10 | 11 |\n");
    // one wide row among many short ones: each row is as long as its own cells
    let mut rows = vec![1; 50];
    rows[0] = 40;
    let text = text_of(&table(&rows));
    assert!(text.ends_with("| 480 |\n| 490 |\n"), "{text}");
    assert_eq!(text.lines().count(), 51);
}

#[test]
fn a_link_over_differently_marked_text_is_one_link() {
    let source = "[one **two** three](https://example.com/a) and [four](https://example.com/b)\n";
    assert_eq!(round(source), source);
}

#[test]
fn a_text_past_its_bound_is_refused_as_a_whole() {
    let doc = Doc::new();
    seed(&doc, "> - one\n>   two\n> - three\n");
    let text = text_of(&doc);
    assert_eq!(text, "> - one two\n> - three\n");
    // the quote's mark before each line but the first, which the quote itself writes
    assert_eq!(render_within(&doc, 64).unwrap(), text);
    assert!(render_within(&doc, 1).is_err());
}

/// A document of `levels` elements named `tag`, each in the one before, the last holding the text `deep`.
fn nested(tag: &str, levels: usize) -> Doc {
    let doc = Doc::new();
    let fragment = doc.get_or_insert_xml_fragment(FRAGMENT);
    {
        let mut txn = doc.transact_mut();
        let mut node = fragment.push_back(&mut txn, XmlElementPrelim::empty(tag));
        for _ in 1..levels {
            node = node.push_back(&mut txn, XmlElementPrelim::empty(tag));
        }
        node.push_back(&mut txn, XmlTextPrelim::new("deep"));
    }
    doc
}

/// `body` on a thread with a small stack, as a worker's: a recursion once a level would overflow it.
fn on_small_stack<R: Send + 'static>(body: impl FnOnce() -> R + Send + 'static) -> R {
    std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(body)
        .expect("a thread")
        .join()
        .expect("no panic")
}

#[test]
fn quotes_nested_past_the_cap_are_written_as_text() {
    // one past the cap: the innermost quote is its text, inside the quotes the cap allows
    let doc = nested("blockquote", MAX_DEPTH + 1);
    assert_eq!(text_of(&doc), format!("{}deep\n", "> ".repeat(MAX_DEPTH)));
    // at the cap every quote is written
    let doc = nested("blockquote", MAX_DEPTH);
    assert_eq!(text_of(&doc), format!("{}deep\n", "> ".repeat(MAX_DEPTH)));
    // inline elements in a paragraph past the cap: their text, escaped
    let doc = nested("paragraph", MAX_DEPTH + 2);
    assert_eq!(text_of(&doc), "deep\n");
}

#[test]
fn a_document_nested_far_past_the_cap_renders_in_a_small_stack() {
    // an editor's update may nest elements to any depth; the render does not recurse past the cap
    let text = on_small_stack(|| {
        let quotes = text_of(&nested("blockquote", 50_000));
        let unknown = text_of(&nested("panel", 50_000));
        (quotes, unknown)
    });
    assert_eq!(text.0, format!("{}deep\n", "> ".repeat(MAX_DEPTH)));
    assert_eq!(text.1, "deep\n");
}

#[test]
fn a_page_text_nested_past_the_cap_is_read_in_a_small_stack() {
    // one past the cap: the innermost quote is a paragraph of the one around it
    let text = format!("{}deep\n", "> ".repeat(MAX_DEPTH + 1));
    assert_eq!(round(&text), format!("{}deep\n", "> ".repeat(MAX_DEPTH)));
    // lists, each item holding the next list
    let mut lists = String::new();
    for level in 0..=MAX_DEPTH {
        lists.push_str(&format!("{}- level {level}\n", "  ".repeat(level)));
    }
    let out = round(&lists);
    assert!(out.contains("level 32"), "{out}");
    // a list and its item are two levels
    assert_eq!(
        out.lines().filter(|line| line.trim_start().starts_with("- ")).count(),
        MAX_DEPTH / 2,
        "{out}"
    );
    // far past it
    let deep = on_small_stack(|| round(&format!("{}deep\n", ">".repeat(20_000))));
    assert_eq!(deep, format!("{}deep\n", "> ".repeat(MAX_DEPTH)));
}

#[test]
fn an_empty_page_is_one_empty_paragraph() {
    let doc = Doc::new();
    seed(&doc, "");
    assert_eq!(outline(&doc), "<paragraph></paragraph>");
    assert_eq!(text_of(&doc), "");
}

/// Marks that go on beside a link, or end at a space, are written so that they read the same.
#[test]
fn marks_beside_a_link_and_a_space_read_the_same_again() {
    for text in [
        "**Built in [ML](a.md) since:** x.\n",
        "**See [the guide](b.md).** It says\n",
        "**Named <Name>** and [the <kbd>K</kbd> key](k.md)\n",
        "A [**bold**](c.md) link, *slanted [**both**](d.md) here* and **[one](e.md), [two](f.md)**\n",
    ] {
        assert_eq!(round(text), text, "{text}");
    }
    let marked = |runs: &[(&str, bool)]| {
        let doc = Doc::new();
        let fragment = doc.get_or_insert_xml_fragment(FRAGMENT);
        let mut txn = doc.transact_mut();
        let paragraph = fragment.push_back(&mut txn, XmlElementPrelim::empty("paragraph"));
        let text = paragraph.push_back(&mut txn, XmlTextPrelim::new(""));
        for (words, bold) in runs {
            let marks = Marks {
                bold: *bold,
                ..Marks::default()
            };
            let at = text.len(&txn);
            text.insert_with_attributes(&mut txn, at, words, mark_attributes(&marks));
        }
        drop(txn);
        render(&doc).unwrap()
    };
    assert_eq!(
        marked(&[("one ", true), ("two", false), (" three", true)]),
        "**one** two **three**\n"
    );
    assert_eq!(
        marked(&[("one", true), (" ", false), (" ", true), ("two", false)]),
        "**one**  two\n"
    );
}

/// A block of HTML that begins with an indent is one too, and is written as it stands.
#[test]
fn indented_html_of_several_lines_stays_as_it_is_written() {
    for (text, written) in [
        (
            "<table>\n\n  <tr>\n    <td>x</td>\n  </tr>\n\n</table>\n",
            "<table>\n\n<tr>\n    <td>x</td>\n  </tr>\n\n</table>\n",
        ),
        (
            "Before.\n\n   <!-- a note\n   of two lines -->\n\nAfter.\n",
            "Before.\n\n<!-- a note\n   of two lines -->\n\nAfter.\n",
        ),
        // else it would be a part of the item
        (
            "1)  one\n\n   <!-- a note\n   of two lines -->\n",
            "1. one\n\n<!-- a note\n   of two lines -->\n",
        ),
        (
            "- one\n\n    <!-- a note\n    of two lines -->\n- two\n",
            "- one\n\n  <!-- a note\n    of two lines -->\n- two\n",
        ),
        (
            "> <table>\n>\n>  <tr>\n>  <td>x</td></tr>\n>\n> </table>\n",
            "> <table>\n>\n> <tr>\n>  <td>x</td></tr>\n>\n> </table>\n",
        ),
    ] {
        assert_eq!(round(text), written, "{text}");
        assert_eq!(round(written), written, "{text}");
        assert_eq!(
            round(&text.replace('\n', "\r\n")),
            written,
            "with other line ends: {text}"
        );
    }
    // as a document has it that was made from such a page before
    let of_before = [Block::Paragraph(vec![
        Inline::Text("  <tr>".into(), Marks::default()),
        Inline::HardBreak,
        Inline::Text("  </tr>".into(), Marks::default()),
    ])];
    let doc = Doc::new();
    seed_blocks(&doc, &of_before);
    assert_eq!(render(&doc).unwrap(), "<tr>\n  </tr>\n");
}

/// A mark that ends or begins between a letter and a sign is read as one again.
#[test]
fn marks_between_a_letter_and_a_sign_read_the_same_again() {
    for text in [
        "*slanted***<u>under</u>**\n",
        "one**(two)**three *four***`five`** **six!***seven*\n",
        "~~gone~~**\"said\"** and **a**~~(b)~~c\n",
        "~~gone.~~&#97;nd\n",
    ] {
        let marked = parse(text);
        let written = round(text);
        assert_eq!(round(&written), written, "{text}");
        assert_eq!(parse(&written), parse(&round(&written)), "{text}");
        assert!(!marked.is_empty());
    }
    let read = |runs: &[(&str, bool, bool)]| {
        let inlines: Vec<Inline> = runs
            .iter()
            .map(|(text, bold, italic)| {
                let marks = Marks {
                    bold: *bold,
                    italic: *italic,
                    ..Marks::default()
                };
                Inline::Text((*text).to_string(), marks)
            })
            .collect();
        let blocks = [Block::Paragraph(inlines)];
        let doc = Doc::new();
        seed_blocks(&doc, &blocks);
        let written = render(&doc).unwrap();
        assert_eq!(parse(&written), blocks, "{written}");
    };
    read(&[("slanted", false, true), ("<u>under</u>", true, false)]);
    read(&[("a", false, false), ("(b)", true, false), ("c", false, false)]);
    read(&[("a.", true, false), ("b", false, true), (" c", false, false)]);
    read(&[
        ("a", false, false),
        ("\u{201c}b\u{201d}", false, true),
        ("\u{e9}", false, false),
    ]);
}

/// An image is a block of the editor, and in a cell one of the cell's: the table and the page around it are there.
#[test]
fn an_image_in_a_table_is_kept_with_the_table() {
    let text = "# Page\n\n| a | ![of b](/b.png \"The b\") |\n| --- | --- |\n| x ![i](/i.png) y | ![one](/1.png)![two](/2.png) |\n|  | z<br>y |\n\nAfter.\n";
    assert_eq!(round(text), text);
    // one put in at an editor, between two paragraphs of the cell
    let doc = Doc::new();
    seed(&doc, "| a |\n| --- |\n| x |\n");
    let fragment = doc.get_or_insert_xml_fragment(FRAGMENT);
    let mut txn = doc.transact_mut();
    let within = |txn: &mut TransactionMut, node: XmlOut, at: u32| match node {
        XmlOut::Element(node) => node.get(txn, at).unwrap(),
        other => other,
    };
    let table = fragment.get(&txn, 0).unwrap();
    let row = within(&mut txn, table, 1);
    let XmlOut::Element(cell) = within(&mut txn, row, 0) else {
        panic!("no cell")
    };
    let image = cell.push_back(&mut txn, XmlElementPrelim::empty("image"));
    image.insert_attribute(&mut txn, "src", Any::String("/i.png".into()));
    drop(txn);
    assert_eq!(render(&doc).unwrap(), "| a |\n| --- |\n| x![](/i.png) |\n");
}

/// What a document has in an item that is empty, or begins so, is a part of the item still, and goes when it is taken out.
#[test]
fn an_empty_item_is_changed_and_taken_out_as_any() {
    for (from, to) in [
        ("- one\n- \n", "- one\n- two\n"),
        ("- one\n- \n- three\n", "- one\n- three\n"),
        ("1. \n   - nested\n", "1. words\n"),
        ("- \n", "- a\n- b\n"),
    ] {
        let doc = Doc::new();
        seed(&doc, from);
        rewrite(&doc, to);
        assert_eq!(render(&doc).unwrap(), to, "from {from:?}");
    }
    let blocks = [Block::BulletList(vec![vec![
        Block::Paragraph(Vec::new()),
        Block::Paragraph(Vec::new()),
        Block::Paragraph(vec![Inline::Text("two".into(), Marks::default())]),
    ]])];
    let doc = Doc::new();
    seed_blocks(&doc, &blocks);
    assert_eq!(normal(&render(&doc).unwrap()), "- two\n");
    // words that would be the address of a link
    let doc = Doc::new();
    seed_blocks(
        &doc,
        &[Block::Paragraph(vec![Inline::Text(
            "[note]: later".into(),
            Marks::default(),
        )])],
    );
    assert_eq!(parse(&render(&doc).unwrap()).len(), 1);
}

/// However marks, signs and spaces meet, the form a text is compared by is one that stays.
#[test]
fn a_text_with_any_marks_has_one_normal_form() {
    let mut number = 88_172_645_463_325_252_u64;
    let mut below = |count: usize| {
        number ^= number << 13;
        number ^= number >> 7;
        number ^= number << 17;
        (number >> 33) as usize % count
    };
    let words = [
        "a",
        "word",
        "(b)",
        "c ",
        " d",
        "\"e\"",
        "f.",
        "1",
        "\u{e9}",
        "\u{201c}q\u{201d}",
        "x y",
        "-",
    ];
    for _ in 0..3000 {
        let runs = 1 + below(5);
        let run = |_| {
            let marks = Marks {
                bold: below(3) == 0,
                italic: below(3) == 0,
                strike: below(6) == 0,
                underline: below(5) == 0,
                ..Marks::default()
            };
            Inline::Text(words[below(words.len())].to_string(), marks)
        };
        let doc = Doc::new();
        seed_blocks(&doc, &[Block::Paragraph((0..runs).map(run).collect())]);
        let written = render(&doc).unwrap();
        let form = normal(&written);
        assert_eq!(normal(&form), form, "{written:?}");
    }
}

/// A document made a page (`moqui_lib::html_md`, plans/archive/File-Opening.md) is read by the editor with its lists, tables, marks
/// and images, and what the editor writes of it is read the same again.
#[test]
fn the_markdown_of_a_document_keeps_its_structure() {
    use moqui_lib::html_md::{convert_with, Options, Pick};
    let html = "<h1>Terms</h1><p><b>Pr</b><b>ice:</b>net, <s>old</s> <i>new</i>, <code>a_b</code> and \
        <a href=\"https://x.example/\">more</a>.<br>1. no list</p>\
        <ol start=\"2\"><li><p>one</p><p>more</p><ul><li>deep</li></ul></li><li>two<pre>x = 1\n\ny</pre></li></ol>\
        <p><img src=\"a.png\" alt=\"A pic\"></p><blockquote><p>said</p></blockquote>\
        <table><tr><th>Name</th><th>Qty</th></tr><tr><td rowspan=\"2\"><b>Bolt</b></td><td>4|5</td></tr>\
        <tr><td><img src=\"b.png\"></td></tr></table><hr>";
    let resolve = |given: &str, _| Some(given.to_string());
    let options = Options {
        pick: Pick::All,
        most: 10_000,
        document: true,
        resolve: &resolve,
    };
    let markdown = convert_with(html, options).unwrap().markdown;
    let doc = Doc::new();
    seed(&doc, &markdown);
    let text = |text: &str| Inline::Text(text.to_string(), Marks::default());
    let marked = |text: &str, set: &dyn Fn(&mut Marks)| {
        let mut marks = Marks::default();
        set(&mut marks);
        Inline::Text(text.to_string(), marks)
    };
    let image = |src: &str, alt: &str| Block::Image {
        src: src.to_string(),
        alt: alt.to_string(),
        title: String::new(),
    };
    let paragraph = |words: &str| Block::Paragraph(vec![text(words)]);
    let blocks = vec![
        Block::Heading(1, vec![text("Terms")]),
        Block::Paragraph(vec![
            marked("Price", &|marks| marks.bold = true),
            text(":net, "),
            marked("old", &|marks| marks.strike = true),
            text(" "),
            marked("new", &|marks| marks.italic = true),
            text(", "),
            marked("a_b", &|marks| marks.code = true),
            text(" and "),
            marked("more", &|marks| marks.link = Some(Arc::from("https://x.example/"))),
            text("."),
            Inline::HardBreak,
            text("1. no list"),
        ]),
        Block::OrderedList(
            2,
            vec![
                vec![
                    paragraph("one"),
                    paragraph("more"),
                    Block::BulletList(vec![vec![paragraph("deep")]]),
                ],
                vec![paragraph("two"), Block::Code(None, "x = 1\n\ny".to_string())],
            ],
        ),
        image("a.png", "A pic"),
        Block::Blockquote(vec![paragraph("said")]),
        Block::Table {
            header: true,
            rows: vec![
                vec![vec![text("Name")], vec![text("Qty")]],
                vec![vec![marked("Bolt", &|marks| marks.bold = true)], vec![text("4|5")]],
                vec![vec![], vec![Inline::Image(image("b.png", ""))]],
            ],
        },
        Block::Rule,
    ];
    assert_eq!(parse(&markdown), blocks, "{markdown}");
    assert_eq!(parse(&text_of(&doc)), blocks, "{}", text_of(&doc));
}
