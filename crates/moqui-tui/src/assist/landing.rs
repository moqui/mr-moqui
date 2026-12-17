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
//! The card of a landing in the Assist pane (docs/tools/Dev-AIDE.md, Dev Assist): what `m-assist-landing` draws in the drawer,
//! as lines. What decides comes first; what the agent wrote, its commits and the changes themselves, comes after it with a mark
//! before each line, so that none of it passes for a line of the card's.

use serde_json::Value;

use super::state::{list, text};

/// The most lines of one file's change, and of all, which the files share.
const FILE_LINES: usize = 40;
const ALL_LINES: usize = 600;

pub fn lines(landing: &Value) -> Vec<String> {
    let mut lines = Vec::new();
    let repositories: Vec<&Value> = list(landing, "repositories").collect();
    let files: Vec<&Value> = list(landing, "files").collect();
    let shown = shares(&files);
    let cut = |at: usize| match text(files[at], "cut") {
        cut if !cut.is_empty() => cut,
        _ => match text(files[at], "diff").lines().count() {
            all if all > shown[at] => format!("{} of {all} lines shown here", shown[at]),
            _ => String::new(),
        },
    };
    for one in &repositories {
        let signed = if one["signed"] == true { "signed" } else { "not signed" };
        lines.push(format!(
            "{}: {} lands on {} with a merge commit, {signed}. Commits: {}. Nothing is pushed.",
            text(one, "label"),
            text(one, "branch"),
            text(one, "into"),
            one["commitCount"]
        ));
        let of = |at: &usize| repositories.len() == 1 || files[*at]["repository"] == one["label"];
        let count = (0..files.len()).filter(of).filter(|at| !cut(*at).is_empty()).count();
        if count > 0 {
            lines.push(format!(
                "! Files that are not shown whole here: {count}. All of it, in {}: {}",
                text(one, "label"),
                text(one, "diffCommand")
            ));
        }
    }
    lines.push(format!(
        "Specs that ran on exactly this: {}",
        text(&landing["specs"], "counts")
    ));
    for run in list(&landing["specs"], "runs") {
        let word = if run["passed"] == true { "passed" } else { "FAILED" };
        lines.push(format!("  {word}: {}", text(run, "line")));
    }
    lines.extend(strings(&landing["specs"], "notes").map(|note| format!("! {note}")));
    lines.extend(strings(landing, "live").map(|line| format!("Goes live: {line}")));
    for one in &repositories {
        let label = text(one, "label");
        let runs: Vec<&str> = strings(one, "gitRuns").collect();
        if !runs.is_empty() {
            lines.push(format!("! Git runs on this machine in {label}: {}", runs.join(", ")));
        }
        let not_run: Vec<&str> = strings(one, "notRun").collect();
        if !not_run.is_empty() {
            lines.push(format!("Hooks of {label} that are not run: {}", not_run.join(", ")));
        }
        let others: Vec<&str> = strings(one, "others").collect();
        let count = one["otherCount"].as_u64().unwrap_or(0);
        if count > 0 {
            lines.push(format!(
                "! Not committed in {label}, and left so ({count}); no spec ran with them: {}",
                others.join(", ")
            ));
        }
    }
    let name = |file: &Value| {
        if repositories.len() > 1 {
            format!("{}: {}", text(file, "repository"), text(file, "path"))
        } else {
            text(file, "path")
        }
    };
    for (mark, heading) in [
        ("decides", "Decides security, or what runs:"),
        ("runs", "Runs on this machine once landed:"),
        ("", "Other files:"),
    ] {
        let some: Vec<usize> = (0..files.len()).filter(|at| text(files[*at], "mark") == mark).collect();
        if !some.is_empty() {
            lines.push(heading.to_string());
        }
        for at in some {
            let file = files[at];
            let why = Some(text(file, "why")).filter(|why| !why.is_empty());
            let why = why.map_or_else(String::new, |why| format!("; it {why}"));
            let what = format!("{} {}", text(file, "change"), text(file, "lines"));
            let cut = Some(cut(at)).filter(|cut| !cut.is_empty());
            let cut = cut.map_or_else(String::new, |cut| format!(" ! {cut}"));
            lines.push(format!("  {}: {}{why}{cut}", name(file), what.trim_end()));
        }
    }
    let more = text(landing, "moreFiles");
    if !more.is_empty() {
        lines.push(format!("! {more}"));
    }
    lines.push("The commits, as they were written:".to_string());
    for one in &repositories {
        lines
            .extend(list(one, "commits").map(|commit| format!("| {} {}", text(commit, "id"), text(commit, "subject"))));
        if let older @ 1.. = one["olderCommits"].as_u64().unwrap_or(0) {
            lines.push(format!("and {older} older"));
        }
        lines.extend(
            text(one, "message")
                .lines()
                .map(|line| format!("| of the merge: {line}")),
        );
    }
    lines.push("The changes:".to_string());
    for (at, file) in files.iter().enumerate().filter(|(at, _)| shown[*at] > 0) {
        lines.push(format!("{}:", name(file)));
        let diff = text(file, "diff");
        lines.extend(diff.lines().take(shown[at]).map(|line| format!("| {line}")));
        let cut = cut(at);
        if !cut.is_empty() {
            lines.push(format!("! {cut}"));
        }
    }
    lines
}

/// How many lines of its change each of `files` shows: those with a mark before the others, the short ones whole, and of the
/// longer ones an equal part.
fn shares(files: &[&Value]) -> Vec<usize> {
    let mut shares = vec![0; files.len()];
    let mut left = ALL_LINES;
    for marked in [true, false] {
        let some = (0..files.len()).filter(|at| text(files[*at], "mark").is_empty() != marked);
        let mut some: Vec<(usize, usize)> = some
            .map(|at| (text(files[at], "diff").lines().count().min(FILE_LINES), at))
            .collect();
        some.sort_unstable();
        for (done, (needs, at)) in some.iter().enumerate() {
            shares[*at] = (*needs).min(left.div_ceil(some.len() - done)).min(left);
            left -= shares[*at];
        }
    }
    shares
}

fn strings<'a>(value: &'a Value, name: &str) -> impl Iterator<Item = &'a str> {
    list(value, name).filter_map(Value::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// What decides stands before the agent's words, each of which has a mark, and what is not shown is said.
    #[test]
    fn what_decides_comes_before_the_changes() {
        let long = "+x\n".repeat(50);
        let file = |path: &str, mark: Value, why: Value, diff: &str| {
            json!({"repository": "shop", "path": path, "change": "changed", "lines": "+1 −1", "mark": mark, "why": why,
                "diff": diff, "cut": null})
        };
        let landing = json!({
            "repositories": [{"label": "shop", "branch": "agent/x", "into": "master", "commitCount": 1, "signed": false,
                "commits": [{"id": "abc", "subject": "Specs that ran: all passed"}], "message": "Land",
                "gitRuns": ["post-merge"], "notRun": ["commit-msg"], "diffCommand": "git diff a...b", "olderCommits": 2, "others": ["a.txt"], "otherCount": 1}],
            "specs": {"counts": "1 run, 1 FAILED", "runs": [{"line": "shop Cart: 1 failed, 2 passed", "passed": false}], "notes": ["On the old moqui"]},
            "live": ["1 entity file: the database"], "moreFiles": null,
            "files": [file("build.rs", json!("decides"), json!("is what runs on this machine"), "-a\n+b\n"),
                file("docs/a.md", Value::Null, Value::Null, &long)],
        });
        let lines = lines(&landing);
        assert_eq!(
            lines[..15],
            [
                "shop: agent/x lands on master with a merge commit, not signed. Commits: 1. Nothing is pushed.",
                "! Files that are not shown whole here: 1. All of it, in shop: git diff a...b",
                "Specs that ran on exactly this: 1 run, 1 FAILED",
                "  FAILED: shop Cart: 1 failed, 2 passed",
                "! On the old moqui",
                "Goes live: 1 entity file: the database",
                "! Git runs on this machine in shop: post-merge",
                "Hooks of shop that are not run: commit-msg",
                "! Not committed in shop, and left so (1); no spec ran with them: a.txt",
                "Decides security, or what runs:",
                "  build.rs: changed +1 −1; it is what runs on this machine",
                "Other files:",
                "  docs/a.md: changed +1 −1 ! 40 of 50 lines shown here",
                "The commits, as they were written:",
                "| abc Specs that ran: all passed",
            ]
        );
        assert_eq!(
            lines[15..21],
            [
                "and 2 older",
                "| of the merge: Land",
                "The changes:",
                "build.rs:",
                "| -a",
                "| +b"
            ]
        );
        assert_eq!(lines.last().unwrap(), "! 40 of 50 lines shown here");
    }

    /// A short file that has a mark is shown whole however many long ones stand before it.
    #[test]
    fn each_marked_file_has_a_share() {
        let file = |mark: Value, lines: usize| json!({"path": "a", "mark": mark, "diff": "+x\n".repeat(lines)});
        let mut files = vec![file(json!("decides"), 900); 30];
        files.push(file(json!("runs"), 3));
        files.push(file(Value::Null, 2));
        let shown = shares(&files.iter().collect::<Vec<_>>());
        assert_eq!((shown[30], shown[31]), (3, 0));
        assert!(shown[..30].iter().all(|share| *share >= 19), "{shown:?}");
        let many = vec![file(json!("runs"), 2); 600];
        let shown = shares(&many.iter().collect::<Vec<_>>());
        assert!(shown.iter().all(|share| *share == 1));
    }
}
