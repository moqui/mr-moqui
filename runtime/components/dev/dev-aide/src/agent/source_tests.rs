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

#[test]
fn element_lines_and_outline() {
    let text = "<entities>\n    <entity entity-name=\"A\" package=\"p\">\n        <field name=\"x\"/>\n    </entity>\n</entities>\n";
    assert_eq!(element_lines(text, 2), Some((2, 4)));
    let shown = outline(text, 3);
    assert_eq!(shown[1], "    2    <entity entity-name=\"A\" package=\"p\">");
    assert_eq!(shown[2], "    3      <field name=\"x\">");
}

#[test]
fn a_page_fits_the_cap_and_says_where_to_read_on() {
    let lines: Vec<String> = (1..=900)
        .map(|n| format!("line {n} with \"quotes\" and a tab\t"))
        .collect();
    let mut from = 1;
    let mut read = Vec::new();
    loop {
        let page = Page::of(&lines, from, None, 4000);
        let mut out = json!({"file": "component://my-site/entity/SiteEntities.xml", "lines": 900});
        page.put(&mut out, "lines");
        assert!(out.to_string().chars().count() <= 4000);
        read.extend(page.lines.clone());
        match page.more("lines") {
            Some(more) => {
                assert!(more.ends_with(&format!("from={}", page.to + 1)), "{more}");
                from = page.to + 1;
            }
            None => break,
        }
    }
    assert_eq!(read, lines, "each line once");

    assert_eq!(Page::of(&lines, 1, None, 0).lines.len(), MAX_LINES, "no cap");
    let range = Page::of(&lines, 5, Some(7), 4000);
    assert_eq!((range.from, range.to, range.more("lines")), (5, 7, None));
    // past the end there is nothing, and nothing to read on for
    let past = Page::of(&lines, 1000, None, 4000);
    assert_eq!((past.lines.len(), past.more("lines")), (0, None));
    // a line longer than the cap is cut, and the reading goes on after it
    let long = vec!["x".repeat(9000), "y".to_string()];
    assert!(Page::of(&long, 1, None, 4000)
        .more("lines")
        .unwrap()
        .ends_with("from=2"));
}

#[test]
fn grep_numbers_the_lines_and_marks_the_matches_among_those_around() {
    let text = "a\n## One\nb\nc\nd\n## Two\n## three";
    let (count, plain) = grep_lines(text, "## t", 0);
    assert_eq!(
        (count, plain),
        (2, vec!["    6  ## Two".to_string(), "    7  ## three".to_string()])
    );
    let (count, around) = grep_lines(text, "## ", 1);
    assert_eq!(count, 3);
    assert_eq!(
        around,
        [
            "    1  a",
            "    2> ## One",
            "    3  b",
            "--",
            "    5  d",
            "    6> ## Two",
            "    7> ## three"
        ]
    );
}
