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

//! HTML to markdown (plans/archive/Autofill-Tools.md §3.10), by table: the blocks and marks kept, links made absolute and only
//! of the schemes kept, no raw HTML out, a page's chrome dropped, the article picked.

use url::Url;

use super::{Converted, Options, Pick, Target};

/// With room enough for any page of these tests.
fn convert(html: &str, base: &Url, pick: Pick) -> Converted {
    super::convert(html, base, pick, 1 << 20).unwrap()
}

fn md(html: &str) -> String {
    convert(html, &Url::parse("https://example.com/a/page.html").unwrap(), Pick::All).markdown
}

#[test]
fn the_blocks_and_marks_are_kept() {
    for (html, want) in [
        (
            "<h1>Title</h1><p>One <b>bold</b> and <em>it</em>.</p>",
            "# Title\n\nOne **bold** and *it*.\n",
        ),
        ("<h3>Small</h3>text", "### Small\n\ntext\n"),
        ("<p>a<br>b</p>", "a  \nb\n"),
        ("<p>Use <code>cargo test</code>.</p>", "Use `cargo test`.\n"),
        (
            "<pre><code>fn main() {\n    x < 1\n}</code></pre>",
            "```\nfn main() {\n    x < 1\n}\n```\n",
        ),
        (
            "<blockquote><p>Said.</p></blockquote><p>After.</p>",
            "> Said.\n>\n\nAfter.\n",
        ),
        (
            "<ul><li>one</li><li>two<ul><li>deep</li></ul></li></ul><p>x</p>",
            "- one\n- two\n  - deep\n\nx\n",
        ),
        ("<ol start=\"3\"><li>c</li><li>d</li></ol>", "3. c\n4. d\n"),
        ("<p>a</p><hr><p>b</p>", "a\n\n---\n\nb\n"),
        (
            "<table><tr><th>Name</th><th>Qty</th></tr><tr><td>Bolt</td><td>4</td></tr></table>",
            "| Name | Qty |\n| --- | --- |\n| Bolt | 4 |\n",
        ),
        ("<p>  lots   of\n\n  space  </p>", "lots of space\n"),
    ] {
        assert_eq!(md(html), want, "{html}");
    }
}

#[test]
fn links_are_absolute_and_only_of_the_schemes_kept() {
    for (html, want) in [
        ("<a href=\"/b\">B</a>", "[B](https://example.com/b)\n"),
        ("<a href=\"c.html#x\">C</a>", "[C](https://example.com/a/c.html#x)\n"),
        (
            "<a href=\"mailto:ann@example.com\">mail</a>",
            "[mail](mailto:ann@example.com)\n",
        ),
        ("<a href=\"javascript:alert(1)\">click</a>", "click\n"),
        ("<a href=\"data:text/html,x\">d</a>", "d\n"),
        (
            "<a href=\"https://x.example/\"></a>",
            "[https://x.example/](https://x.example/)\n",
        ),
        (
            "<img src=\"/i.png\" alt=\"A pic\">",
            "![A pic](https://example.com/i.png)\n",
        ),
        ("<img src=\"javascript:x\" alt=\"no\">", ""),
    ] {
        assert_eq!(md(html), want, "{html}");
    }
    let converted = convert(
        "<img src=\"/i.png\"><img src=\"/i.png\"><img src=\"https://cdn.example/j.jpg\">",
        &Url::parse("https://example.com/").unwrap(),
        Pick::All,
    );
    assert_eq!(
        converted.images,
        ["https://example.com/i.png", "https://cdn.example/j.jpg"]
    );
}

/// No raw HTML comes out: a tag in text is text, and markdown's marks in text are escaped.
#[test]
fn no_raw_html_and_no_markdown_of_the_page_s_own() {
    for (html, want) in [
        (
            "<p>&lt;script&gt;alert(1)&lt;/script&gt;</p>",
            "\\<script\\>alert(1)\\</script\\>\n",
        ),
        (
            "<p>*not bold* [not](a link) # no heading</p>",
            "\\*not bold\\* \\[not\\](a link) \\# no heading\n",
        ),
        ("<p>a\u{7}b\u{1b}[31m</p>", "a b \\[31m\n"),
        (
            "<p onclick=\"x()\">p</p><script>evil()</script><style>p{}</style>",
            "p\n",
        ),
    ] {
        assert_eq!(md(html), want, "{html}");
    }
}

/// A page's chrome is dropped; the article is its first article, else its main, else all of it.
#[test]
fn the_article_is_picked_and_the_chrome_dropped() {
    let page = "<html><head><title>T</title></head><body><nav><a href=\"/\">Home</a></nav><header>Site</header>\
                <main><article><h1>Story</h1><p>Body.</p></article><aside>Ads</aside></main>\
                <article><p>Another</p></article><footer>©</footer></body></html>";
    let base = Url::parse("https://example.com/").unwrap();
    assert_eq!(convert(page, &base, Pick::Article).markdown, "# Story\n\nBody.\n");
    let all = convert(page, &base, Pick::All).markdown;
    assert!(all.contains("# Story") && all.contains("Another"), "{all}");
    assert!(
        !all.contains("Home") && !all.contains("Site") && !all.contains("Ads") && !all.contains('©'),
        "{all}"
    );
    let main_only = "<body><p>Lead</p><main><p>Main text.</p></main></body>";
    assert_eq!(convert(main_only, &base, Pick::Article).markdown, "Main text.\n");
    let neither = "<body><p>Just text.</p></body>";
    assert_eq!(convert(neither, &base, Pick::Article).markdown, "Just text.\n");
}

/// Text with fences of its own stays one block, in a fence longer than any of them.
#[test]
fn a_preformatted_text_with_fences_stays_one_block() {
    let page = "<pre>Write:\n```\ncode\n```\nor\n~~~~\ncode\n~~~~</pre><p>After.</p>";
    assert_eq!(
        md(page),
        "````\nWrite:\n```\ncode\n```\nor\n~~~~\ncode\n~~~~\n````\n\nAfter.\n"
    );
}

/// A page is converted when its markdown fits, a wide table and nested lists in it too, and not at all when it does not.
#[test]
fn the_markdown_has_a_limit() {
    let base = Url::parse("https://example.com/").unwrap();
    let row = format!("<tr>{}</tr>", "<td>1</td>".repeat(40));
    let page = format!(
        "<ul><li>a<ul><li>b<ul><li>c</li></ul></li></ul></li></ul><table>{}</table>",
        row.repeat(50)
    );
    let whole = super::convert(&page, &base, Pick::All, 100_000).unwrap().markdown;
    assert!(whole.starts_with("- a\n  - b\n    - c\n"), "{whole}");
    assert_eq!(whole.lines().filter(|line| line.starts_with("| 1 |")).count(), 50);
    assert_eq!(super::convert(&page, &base, Pick::All, whole.len() / 2), None);
}

/// A link's address is one destination whatever is in it.
#[test]
fn an_address_is_written_as_one_destination() {
    assert_eq!(
        md(
            r#"<p><a href="mailto:a@example.com?subject=Plan (draft)">write</a> <a href="/w/Plan_(draft)">read</a></p>"#
        ),
        "[write](mailto:a@example.com?subject=Plan%20%28draft%29) [read](https://example.com/w/Plan_%28draft%29)\n"
    );
}

/// A document, whose images are its attachments and whose links go to the web.
fn doc(html: &str) -> String {
    let resolve = |given: &str, target: Target| match target {
        Target::Link => given.starts_with("https:").then(|| given.to_string()),
        Target::Image => given
            .ends_with(".png")
            .then(|| format!("_attachments/{}", given.rsplit('/').next().unwrap_or_default())),
    };
    let options = Options {
        pick: Pick::All,
        most: 1 << 20,
        document: true,
        resolve: &resolve,
    };
    super::convert_with(html, options).unwrap().markdown
}

/// Word splits a word into runs, and a page has spaces and signs at a mark's edge: each mark is still one mark.
#[test]
fn marks_are_written_so_that_they_are_read() {
    for (html, want) in [
        ("<b>Hel</b><b>lo</b> all", "**Hello** all\n"),
        ("<b>one </b><b>two</b> x", "**one two** x\n"),
        ("a<b> b </b>c", "a **b** c\n"),
        ("<b>Note:</b>text", "**Note**:text\n"),
        ("<b>Note:</b> text", "**Note:** text\n"),
        ("Price<b>: 10 dollars</b>", "Price: **10 dollars**\n"),
        ("<b>Attention :</b>texte", "**Attention** :texte\n"),
        ("Item<i>- note</i>", "Item- *note*\n"),
        ("A<s>. Old text</s>", "A. ~~Old text~~\n"),
        ("a<i>(b)</i>c", "a(*b*)c\n"),
        ("<b> </b>x<b></b>", "x\n"),
        (
            "<s>old</s> <del>older</del> <strike>x</strike>",
            "~~old~~ ~~older~~ ~~x~~\n",
        ),
        ("<b>a <i>b</i></b> <i>c</i>", "**a *b*** *c*\n"),
        ("<i>un<b>believ</b>able</i>", "*un**believ**able*\n"),
        ("<b><i>a</i> b</b>", "***a* b**\n"),
        // a star within a word would be read as the end of the bold, whose stars are three with those of the italic
        ("<b><i>a</i> b<i>c</i></b>", "***a*** **b*c***\n"),
        ("a<b><code>x</code></b>b", "&#97;**`x`**&#98;\n"),
        ("<b>a<br><br>b</b>", "**a**\n\n**b**\n"),
        (
            "<b>see <a href=\"https://x.example/\">it</a> now</b>",
            "**see [it](https://x.example/) now**\n",
        ),
        (
            "<a href=\"https://x.example/\"><b>it</b></a>",
            "[**it**](https://x.example/)\n",
        ),
        (
            "Look!<a href=\"https://x.example/\">it</a>",
            "Look\\![it](https://x.example/)\n",
        ),
        ("<h2>One<br><b>two</b></h2>", "## One **two**\n"),
        ("<p><b>x</p><p>y</b> z</p>", "**x**\n\n**y** z\n"),
    ] {
        assert_eq!(md(html), want, "{html}");
    }
}

/// Pieces of text with any marks, with and without a space between them, read as they were written: the marks of each letter,
/// but for italic within a word that is bold in a part too, which may be left out and is never added.
#[test]
fn any_marks_read_the_same_again() {
    use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
    /// Each letter with whether it is struck, bold and italic; a sign may be written beside a mark's edge.
    type Letters = Vec<(char, [bool; 3])>;
    let read = |markdown: &str| -> Letters {
        let mut out = Vec::new();
        let mut on = [false; 3];
        for event in Parser::new_ext(markdown, Options::ENABLE_STRIKETHROUGH) {
            match event {
                Event::Start(Tag::Strikethrough) => on[0] = true,
                Event::End(TagEnd::Strikethrough) => on[0] = false,
                Event::Start(Tag::Strong) => on[1] = true,
                Event::End(TagEnd::Strong) => on[1] = false,
                Event::Start(Tag::Emphasis) => on[2] = true,
                Event::End(TagEnd::Emphasis) => on[2] = false,
                Event::Text(text) | Event::Code(text) => out.extend(text.chars().map(|c| (c, on))),
                _ => {}
            }
        }
        out
    };
    let check = |mut case: u64, pieces: usize| {
        let mut next = |of: u64| {
            let one = case % of;
            case /= of;
            one
        };
        let (mut html, mut want) = (String::new(), Letters::new());
        let mut within_words = false;
        for at in 0..pieces {
            let marks = next(8);
            let on = [marks & 1 > 0, marks & 2 > 0, marks & 4 > 0];
            let (before, shown, after) = [
                ("", "a", ""),
                ("", "(b)", ""),
                ("<code>", "c", "</code>"),
                ("", ": d", ""),
                ("", "e :", ""),
                ("", "- f.", ""),
            ][next(6) as usize];
            let tags = |end: &str| -> String {
                let names = ["s", "b", "i"].into_iter().zip(on).filter(|(_, on)| *on);
                names.map(|(name, _)| format!("<{end}{name}>")).collect()
            };
            html.push_str(&format!("{}{before}{shown}{after}{}", tags(""), tags("/")));
            want.extend(shown.chars().map(|c| (c, on)));
            if at + 1 < pieces {
                let gap = next(3);
                match gap {
                    0 => within_words = true,
                    1 => html.push(' '),
                    // a space with the marks of what is before it
                    _ => html.insert(html.len() - tags("/").len(), ' '),
                }
                if gap > 0 {
                    want.push((' ', [false; 3]));
                }
            }
        }
        let markdown = md(&html);
        let got = read(&markdown);
        let chars = |all: &Letters| all.iter().map(|(c, _)| *c).collect::<String>();
        assert_eq!(chars(&got), chars(&want), "{html} as {markdown}");
        let is_bold = want.iter().any(|(_, on)| on[1]);
        for ((c, got), (_, want)) in got.iter().zip(&want).filter(|((c, _), _)| c.is_alphanumeric()) {
            assert_eq!(got[..2], want[..2], "{c} of {html} as {markdown}");
            assert!(want[2] || !got[2], "{c} of {html} as {markdown}");
            assert!(
                got[2] || !want[2] || (within_words && is_bold),
                "{c} of {html} as {markdown}"
            );
        }
    };
    // some of all the ways that three pieces can be, and of longer rows
    for case in (0..8 * 8 * 8 * 6 * 6 * 6 * 9).step_by(499) {
        check(case, 3);
    }
    for case in 1..=3_000_u64 {
        check(case.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 8, 5 + (case % 4) as usize);
    }
}

/// Text is text: code is not escaped, and what would begin a block or name a character is.
#[test]
fn text_stays_text_and_code_stays_code() {
    for (html, want) in [
        ("<code>a_b * [c] | &lt;d&gt;</code>", "`a_b * [c] | <d>`\n"),
        ("<code>a``b</code> <code>`c`</code>", "```a``b``` `` `c` ``\n"),
        ("<code>a</code><code>b</code>", "`ab`\n"),
        (
            "<p>1. text</p><p>- text</p><p>+ x</p><p>2) y</p>",
            "1\\. text\n\n\\- text\n\n\\+ x\n\n2\\) y\n",
        ),
        ("<p>a<br>===<br>--<br>1.5 -x</p>", "a  \n\\===  \n\\--  \n1.5 -x\n"),
        ("<ul><li>1. x</li></ul>", "- 1\\. x\n"),
        (
            "<p>~~no~~ &amp;copy; &amp;#169; R&amp;D</p>",
            "\\~\\~no\\~\\~ \\&copy; &\\#169; R&D\n",
        ),
        ("<pre>a\n\n\n  b  \n</pre>", "```\na\n\n\n  b  \n```\n"),
        ("<pre>a<br>b</pre>", "```\na\nb\n```\n"),
        ("<pre>a<pre>b</pre>c</pre>d", "```\na\nb\nc\n```\n\nd\n"),
    ] {
        assert_eq!(md(html), want, "{html}");
    }
}

/// What an item or a quote holds is in it: a further paragraph, a table, code, a list and a quote.
#[test]
fn an_item_keeps_its_blocks() {
    for (html, want) in [
        (
            "<ol><li><p>a</p><p>b</p><ul><li>c</li></ul></li><li>d</li></ol>",
            "1. a\n\n   b\n   - c\n2. d\n",
        ),
        (
            "<ol start=\"9\"><li>a</li><li>b<ul><li>c</li></ul>d</li></ol>",
            "9. a\n10. b\n    - c\n\n    d\n",
        ),
        (
            "<ul><li>a<pre>x\n\ny</pre></li><li><table><tr><td>t</td></tr></table></li></ul>",
            "- a\n\n  ```\n  x\n\n  y\n  ```\n- | t |\n  | --- |\n",
        ),
        (
            "<ul><li><blockquote><p>q</p><p>r</p></blockquote></li><li><h2>H</h2>p</li></ul>",
            "- > q\n  >\n  > r\n  >\n- ## H\n\n  p\n",
        ),
        (
            "<blockquote><table><tr><td>t</td></tr></table><ul><li>a</li></ul></blockquote>",
            "> | t |\n> | --- |\n>\n> - a\n>\n",
        ),
        (
            "<ul><li><ul><li>a</li></ul></li><li></li><li>b</li></ul>",
            "- - a\n-\n- b\n",
        ),
        ("<ul><li>a<ul><li></li><li>b</li></ul></li></ul>", "- a\n\n  -\n  - b\n"),
        ("<ul><li><hr></li></ul>", "- ***\n"),
        (
            "<ul><li>a</li></ul><ul><li><hr></li><li><ul><li><hr></li></ul></li></ul>",
            "- a\n\n* ---\n* - ***\n",
        ),
        // a list right in a list is in the item before it, and what is between them parts them
        (
            "<ul><li>a</li><ul><li>b</li><li>c</li><ul><li>d</li></ul></ul><li>e</li></ul>",
            "- a\n  - b\n  - c\n    - d\n- e\n",
        ),
        (
            "<ol><li>a</li><ol><li>x</li></ol><li>b</li></ol>",
            "1. a\n   1. x\n2. b\n",
        ),
        (
            "<ul><li>a</li><ul><li>b</li></ul><ul><li>c</li></ul><li></li><ol><li>d</li></ol></ul>",
            "- a\n  - b\n\n  * c\n-\n  1. d\n",
        ),
        ("<ul><li>a</li>x<ul><li>b</li></ul></ul>", "- a\n\nx\n\n- b\n"),
        ("<li>a</li><ul><li>b</li></ul><p>c</p>", "- a\n\n* b\n\nc\n"),
        // three of the same mark on a line are a rule
        (
            "<ul><li><ul><li><ul><li></li><li>a</li></ul></li></ul></li></ul>",
            "- - *\n    * a\n",
        ),
        // a list whose number is not 1 does not end a paragraph, and two lists of a kind would be one
        ("<ul><li>a<ol start=\"3\"><li>b</li></ol></li></ul>", "- a\n\n  3. b\n"),
        (
            "<ol><li>a</li></ol><ol><li>b</li></ol><ol><li>c</li></ol>",
            "1. a\n\n1) b\n\n1. c\n",
        ),
        (
            "<ol><li>a</li><li value=\"7\">b</li><li>c</li></ol>",
            "1. a\n7. b\n8. c\n",
        ),
        // ends left out, and an item in no list
        ("<ul><li>a<li>b</ul>c", "- a\n- b\n\nc\n"),
        ("<li>a</li><li>b</li><p>c</p>", "- a\n- b\n\nc\n"),
        ("<ul>x<li>a</li>y<li>b</li></ul>", "x\n\n- a\n\ny\n\n- b\n"),
    ] {
        assert_eq!(md(html), want, "{html}");
    }
}

/// A cell is one line whatever is in it, and a cell over several columns or rows keeps the others in their places.
#[test]
fn a_cell_is_one_line_in_its_own_column() {
    for (html, want) in [
        (
            "<table><tr><td><h2>a</h2><p>b</p><ul><li>c</li><li>d</li></ul></td><td>e<br><br>f</td></tr></table>",
            "| a<br>b<br>c<br>d | e<br>f |\n| --- | --- |\n",
        ),
        (
            "<table><tr><td colspan=\"2\">a</td><td>b</td></tr><tr><td rowspan=\"2\">c</td><td>d</td><td>e</td></tr>\
             <tr><td>f</td><td>g</td></tr></table>",
            "| a |  | b |\n| --- | --- | --- |\n| c | d | e |\n|  | f | g |\n",
        ),
        (
            "<table><tr><td>a</td><td>x <table><tr><td>b</td><td>c</td></tr><tr><td>d</td></tr></table> y</td></tr></table>z",
            "| a | x<br>b c<br>d<br>y |\n| --- | --- |\n\nz\n",
        ),
        (
            "<table><caption>Prices</caption><tr><td><code>a|b</code></td><td>c|d</td></tr></table>",
            "Prices\n\n| `a\\|b` | c\\|d |\n| --- | --- |\n",
        ),
        ("<table><tr><td>a<td><b>b<tr><td>c</table>d", "| a | **b** |\n| --- | --- |\n| c |  |\n\nd\n"),
        ("<table><tr><td><pre>a\n  b</pre></td></tr></table>", "| `a`<br>`b` |\n| --- |\n"),
        ("<table></table>x", "x\n"),
    ] {
        assert_eq!(doc(html), want, "{html}");
    }
    // a captured page has a space, as not every reader of it shows a break there
    assert_eq!(
        md("<table><tr><td><p>a</p><p>b</p></td></tr></table>"),
        "| a b |\n| --- |\n"
    );
}

/// A document's own header and footer are its text, what it hides is not, and an image that is not kept is its words.
#[test]
fn a_document_keeps_its_parts_and_drops_what_it_hides() {
    for (html, want) in [
        (
            "<header>H</header><p>a</p><aside>n</aside><footer>F</footer>",
            "H\n\na\n\nn\n\nF\n",
        ),
        ("<nav>N</nav><form>x<button>b</button></form><p>a</p>", "a\n"),
        ("<p>a <span hidden>no<b>no</span>b</p>", "a b\n"),
        (
            "<div style=\"color:red; DISPLAY : none !important\"><div>x</div></div><p aria-hidden=\"true\">y</p>z",
            "z\n",
        ),
        ("<b>a <b hidden>x</b>c</b> d", "**a c** d\n"),
        ("<p hidden>x<p>a</p>", "a\n"),
        ("<ul><li hidden>x<ul><li>y</li></ul><li>a</ul>", "- a\n"),
        ("<div><p hidden>x</div>a", "a\n"),
        ("<div hidden>x</span>y</div>a", "a\n"),
        ("<body style=\"visibility:hidden\">a", "a\n"),
        ("<head><title>T</title><p>a", "a\n"),
        ("<head><title>T</title></head>a", "a\n"),
        // XHTML's empty elements hold nothing
        (
            "<html><head><title/><script src=\"x\"/></head><body><p><a id=\"p1\"/><b/>a</p><p/>b</body></html>",
            "a\n\nb\n",
        ),
        (
            "<img src=\"i/x.png\" alt=\"A [pic]\"><p><img src=\"x.wmf\" alt=\"Chart\"></p>",
            "![A \\[pic\\]](_attachments/x.png)\n\nChart\n",
        ),
        ("<a href=\"c2.xhtml\">next</a>", "next\n"),
        // of a drawing the pictures alone
        (
            "<div><svg viewBox=\"0 0 9 9\"><title>T</title><image width=\"9\" xlink:href=\"i/c.png\"/><text>x</text></svg></div>a",
            "![](_attachments/c.png)\n\na\n",
        ),
        ("<svg><image href=\"c.png\"></image></svg>", "![](_attachments/c.png)\n"),
        ("<svg><image href=\"c.svg\"/></svg><image href=\"d.png\"/>a", "a\n"),
        ("<svg><g style=\"display:none\"><image href=\"c.png\"/></g></svg>a", "a\n"),
        ("<div hidden><svg><image href=\"c.png\"/></svg></div><svg hidden><image href=\"d.png\"/></svg>a", "a\n"),
    ] {
        assert_eq!(doc(html), want, "{html}");
    }
    assert_eq!(md("<header>H</header><p>a</p><div hidden>b</div>"), "a\n\nb\n");
}

/// Nothing that a page repeats, nests or leaves open makes the markdown or the work much larger than it may be.
#[test]
fn a_page_made_to_be_large_is_given_up() {
    let base = Url::parse("https://example.com/").unwrap();
    let most = 100_000;
    for page in [
        format!("<table>{}</table>", "<tr><td colspan=9999 rowspan=9999>".repeat(20_000)),
        format!("<a href=\"/{}\">{}", "x".repeat(5_000), "<p>y".repeat(20_000)),
        format!("{}{}", "<blockquote>".repeat(50_000), "<p>y".repeat(20_000)),
        "<li><ul>".repeat(50_000),
        format!("{}{}", "<blockquote>".repeat(50_000), "</ul><p>".repeat(50_000)),
        format!("{}{}", "<ul>".repeat(50_000), "<p>y".repeat(5_000)),
        format!("<a href=\"{}\">{}", "x".repeat(most - 100), "<p>".repeat(50_000)),
        "<a href=x>".repeat(100_000),
        // rows without a cell, below cells that reach into the next row alone
        format!(
            "<table><tr>{}{}",
            "<td rowspan=2>".repeat(30_000),
            "<tr>".repeat(200_000)
        ),
        // a star within a word far behind many spaces where one of two marks goes on
        format!("<b>{}x<i>y</i></b>", "<i>a</i> ".repeat(120_000)),
        format!("<i>{}x<b>y</b></i>", "<b>a</b> ".repeat(120_000)),
    ] {
        let converted = super::convert(&page, &base, Pick::All, most);
        assert!(converted.is_none_or(|page| page.markdown.len() <= most));
    }
    let nested = format!("{}x", "<ul><li>".repeat(100));
    assert!(md(&nested).lines().all(|line| line.len() < 300));
}
