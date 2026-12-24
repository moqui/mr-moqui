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

use super::{Converted, Pick};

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
