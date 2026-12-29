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

fn big_table() -> String {
    let mut lines = vec!["enumId | description | enumTypeId".to_string()];
    for n in 0..300 {
        lines.push(format!("E{n} | Enumeration number {n} | TestType"));
    }
    lines.join("\n")
}

/// A service's answer with a file of `count` lines in it, as `run_tool` writes it.
fn file_answer(count: usize) -> (String, Vec<String>) {
    let file: Vec<String> = (1..=count)
        .map(|n| {
            if n % 50 == 0 {
                format!("## Section {n}")
            } else {
                format!("Line {n} of the plan, with some words of its own.")
            }
        })
        .collect();
    let answer = serde_json::json!({"ok": true, "tool": "devaide_get_file",
        "result": {"path": "plans/Plan.md", "size": 40229, "text": file.join("\n")}});
    (answer.to_string(), file)
}

/// Every page of `lines` from the start at `budget`, read on by the offset each gives.
fn pages(lines: &[String], budget: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut offset = 0;
    loop {
        let page = read_lines(
            lines,
            "A7",
            &Page {
                offset,
                limit: 400,
                budget,
                ..Page::default()
            },
        );
        assert!(page.chars().count() <= budget, "{} over {budget}", page.chars().count());
        let next = page
            .lines()
            .last()
            .and_then(|line| line.strip_prefix("more: data artifact=A7 offset="))
            .map(|next| next.parse::<usize>().unwrap());
        out.push(page);
        match next {
            Some(next) => {
                assert!(next > offset, "a page goes on");
                offset = next;
            }
            None => return out,
        }
    }
}

/// The lines of the pages, without each page's title and how to read on.
fn read_back(pages: &[String]) -> Vec<&str> {
    pages
        .iter()
        .flat_map(|page| page.lines().skip(1).filter(|line| !line.starts_with("more: ")))
        .collect()
}

#[test]
fn a_preview_keeps_the_header_and_says_how_to_read_on() {
    let text = big_table();
    let preview = preview(&text, 1000, "A7");
    assert!(preview.chars().count() <= 1000, "{}", preview.chars().count());
    assert!(
        preview.starts_with("enumId | description | enumTypeId\nE0 |"),
        "{preview}"
    );
    let footer = preview.lines().last().unwrap();
    assert!(
        footer.starts_with("artifact A7 (301 rows, ") && footer.contains("data artifact=A7 offset="),
        "{footer}"
    );
    let json = serde_json::json!({"error": "x", "rows": (0..500).collect::<Vec<_>>()}).to_string();
    let shrunk = super::preview(&json, 600, "A8");
    assert!(
        shrunk.contains("\"error\":\"x\"") && shrunk.contains("more)"),
        "{shrunk}"
    );
    assert_eq!(grouped(48210), "48,210");
    assert_eq!(tool_call_of("A12"), "12");
}

#[test]
fn lines_are_read_by_offset_and_grep_with_the_header_first() {
    let lines = lines_of(&big_table());
    let page = read_lines(
        &lines,
        "A7",
        &Page {
            offset: 100,
            limit: 3,
            ..Page::default()
        },
    );
    let read: Vec<&str> = page.lines().collect();
    assert_eq!(read[0], "artifact A7 lines (showing 3 of 301, from 100)");
    assert_eq!(read[1], "enumId | description | enumTypeId");
    assert_eq!(read[2], "E99 | Enumeration number 99 | TestType");
    assert_eq!(read.last().unwrap(), &"more: data artifact=A7 offset=103");
    let found = read_lines(
        &lines,
        "A7",
        &Page {
            limit: 10,
            grep: Some("number 25 |"),
            ..Page::default()
        },
    );
    assert!(found.contains("(showing 1 of 1, from 0)"), "{found}");
    assert!(found.contains("26: E25 | Enumeration number 25"), "{found}");
    assert!(!found.contains("more:"), "{found}");
}

#[test]
fn a_files_text_in_a_services_answer_previews_and_pages_as_its_lines() {
    let (answer, file) = file_answer(800);
    let preview = preview(&answer, 8000, "A7");
    assert!(preview.chars().count() <= 8000);
    assert!(preview.contains("\nresult.path: plans/Plan.md\n"), "{preview}");
    assert!(
        preview.contains("\nresult.text (800 lines):\nLine 1 of the plan"),
        "{preview}"
    );

    let lines = lines_of(&answer);
    // the preview's offset is the line after the last it shows
    let offset: usize = preview
        .rsplit_once("offset=")
        .and_then(|(_, rest)| rest.split_once(','))
        .map(|(offset, _)| offset.parse().unwrap())
        .unwrap();
    assert_eq!(preview.lines().rev().nth(1).unwrap(), lines[offset - 1]);

    for budget in [3000, 8000] {
        let pages = pages(&lines, budget);
        let read = read_back(&pages);
        assert_eq!(read, lines.iter().map(String::as_str).collect::<Vec<_>>());
        let text = read.iter().position(|line| line.starts_with("result.text (")).unwrap();
        assert_eq!(
            read[text + 1..=text + file.len()],
            file[..],
            "each line of the file once"
        );
        assert_eq!(read[text + file.len() + 1], "(end of result.text)");
    }

    // the line an approval puts first stays first
    let approved = lines_of(&format!("The user approved it.\n{answer}"));
    assert_eq!(approved[0], "The user approved it.");
    assert_eq!(approved[1..], lines[..]);
}

#[test]
fn grep_gives_the_matching_lines_with_the_numbers_offset_counts_by() {
    let lines: Vec<String> = ["a", "## one", "b", "## two", "## three"].map(str::to_string).to_vec();
    let read = |offset, limit, grep| {
        read_lines(
            &lines,
            "A7",
            &Page {
                offset,
                limit,
                grep,
                budget: 8000,
            },
        )
    };
    assert_eq!(
        read(0, 10, Some("## ")),
        "artifact A7 lines with \"##\" (showing 3 of 3, from 0)\n1: ## one\n3: ## two\n4: ## three"
    );
    assert_eq!(
        read(1, 1, Some("##")).lines().last().unwrap(),
        "more: data artifact=A7 offset=2 grep=##"
    );
    assert_eq!(read(3, 1, None).lines().nth(1).unwrap(), "## two");
}

#[test]
fn a_long_line_is_read_in_pieces_and_a_list_by_its_items() {
    let long = "é".repeat(40_000);
    let lines = lines_of(&long);
    assert!(lines.iter().all(|line| line.chars().count() <= PIECE));
    assert_eq!(read_back(&pages(&lines, 3000)).concat(), long, "nothing is lost");

    let rows: Vec<Json> = (0..200)
        .map(|n| serde_json::json!({"id": n, "name": format!("Row {n}")}))
        .collect();
    let lines = lines_of(&serde_json::json!({"ok": true, "result": {"rows": rows}}).to_string());
    assert_eq!(lines.len(), 201);
    assert!(
        lines.contains(&"result.rows[7]: {\"id\":7,\"name\":\"Row 7\"}".to_string()),
        "{lines:?}"
    );
}

#[test]
fn a_budget_too_small_for_a_line_still_goes_on() {
    let lines = vec!["x".repeat(500), "y".to_string()];
    let page = read_lines(
        &lines,
        "A7",
        &Page {
            limit: 400,
            budget: 200,
            ..Page::default()
        },
    );
    assert!(page.contains("more: data artifact=A7 offset=1"), "{page}");
}

/// What a remote server answered, as the tool that called it writes the result.
fn remote_answer(count: usize) -> String {
    let body: Vec<String> = (0..count).map(|n| format!("Remote line {n}")).collect();
    format!(
        "docs on the MCP server Docs answered:\n{}",
        crate::prompt::untrusted("mcp:docs", &body.join("\n"))
    )
}

#[test]
fn an_untrusted_result_is_marked_in_its_preview_and_on_every_page() {
    let text = remote_answer(900);
    let preview = preview(&text, 1500, "A7");
    // full, however many lines share the marks
    assert!(
        (1470..=1500).contains(&preview.chars().count()),
        "{}",
        preview.chars().count()
    );
    let (shown, footer) = preview.rsplit_once('\n').unwrap();
    assert!(
        shown.starts_with("docs on the MCP server Docs answered:\n<untrusted from=\"mcp:docs\">Remote line 0\n"),
        "{shown}"
    );
    assert!(shown.ends_with("</untrusted>"), "{shown}");
    assert!(footer.starts_with("artifact A7 (901 rows, "), "{footer}");

    let read = |offset, grep, budget| {
        read_page(
            &text,
            "A7",
            &Page {
                offset,
                limit: 400,
                grep,
                budget,
            },
        )
    };
    let page = read(300, None, 2000);
    assert!(
        (1970..=2000).contains(&page.chars().count()),
        "{}",
        page.chars().count()
    );
    let lines: Vec<&str> = page.lines().collect();
    assert_eq!(lines[1], "<untrusted from=\"mcp:docs\">Remote line 299");
    assert_eq!(lines[2], "Remote line 300");
    assert!(lines[lines.len() - 2].ends_with("</untrusted>"), "{page}");
    assert!(lines.last().unwrap().starts_with("more: data artifact=A7 offset="));
    let found = read(0, Some("line 77"), 2000);
    assert!(
        found.contains("\n78: <untrusted from=\"mcp:docs\">Remote line 77\n771: Remote line 770\n"),
        "{found}"
    );
    assert_eq!(found.matches("</untrusted>").count(), 1, "{found}");

    // short lines that share no marks: of two sources in turn, and with the name of a field before each
    let mark = crate::prompt::untrusted;
    let turns: Vec<String> = (0..600)
        .map(|n| mark(if n % 2 == 0 { "mcp:docs" } else { "mcp:mail" }, &format!("Line {n}")))
        .collect();
    let fields: Vec<String> = (0..600)
        .map(|n| format!("rows[{n}].subject: {}", mark("mail", "Hi")))
        .collect();
    for text in [turns.join("\n"), fields.join("\n")] {
        let page = Page {
            offset: 100,
            limit: 400,
            grep: None,
            budget: 2000,
        };
        for (shown, cap) in [
            (super::preview(&text, 1500, "A9"), 1500),
            (read_page(&text, "A9", &page), 2000),
        ] {
            let length = shown.chars().count();
            assert!((cap * 3 / 4..=cap).contains(&length), "{length} of {cap}: {shown}");
            assert_eq!(
                shown.matches("<untrusted").count(),
                shown.matches("</untrusted>").count()
            );
        }
    }

    // a cut inside a string takes its closing mark: the mark is closed before the line on how to read on
    let mail = crate::prompt::untrusted("mail", &"Hello there. ".repeat(400));
    for text in [
        serde_json::json!({"ok": true, "text": mail}).to_string(),
        mail.replace('\n', " "),
    ] {
        let shown = super::preview(&text, 800, "A8");
        assert!(shown.chars().count() <= 800, "{shown}");
        let (body, footer) = shown.rsplit_once('\n').unwrap();
        assert!(
            body.ends_with("</untrusted>") && footer.starts_with("artifact A8 ("),
            "{shown}"
        );
    }

    let own = big_table();
    assert_eq!(
        read_page(
            &own,
            "A7",
            &Page {
                limit: 5,
                ..Page::default()
            }
        ),
        read_lines(
            &lines_of(&own),
            "A7",
            &Page {
                limit: 5,
                ..Page::default()
            }
        ),
        "the server's own result is given as it is"
    );
}
