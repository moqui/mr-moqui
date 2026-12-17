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

//! The parsers of git's output and the commit trailers.

use super::*;

#[test]
fn blame_groups_lines_by_commit() {
    let a = "a".repeat(40);
    let b = "b".repeat(40);
    let out = format!(
        "{a} 1 1 2\nauthor Jane\nauthor-time 1700000000\nsummary First\nfilename f.txt\n\tone\n{a} 2 2\n\ttwo\n\
         {b} 3 3 1\nauthor Raj\nauthor-time 1700000100\nsummary Second\nfilename f.txt\n\tthree\n{a} 4 4 1\n\tfour\n"
    );
    let ranges = super::parse_blame(&out);
    assert_eq!(ranges.len(), 3, "{ranges:?}");
    assert_eq!(
        (ranges[0].from, ranges[0].to, ranges[0].author.as_str()),
        (1, 2, "Jane")
    );
    assert_eq!(
        (ranges[1].from, ranges[1].summary.as_str(), ranges[1].time),
        (3, "Second", 1_700_000_100)
    );
    assert_eq!((ranges[2].from, ranges[2].summary.as_str()), (4, "First"));
}

#[test]
fn status_v2_with_every_kind_of_entry() {
    let out = "# branch.oid 1234abcd\0# branch.head main\0# branch.upstream origin/main\0# branch.ab +2 -1\0\
        1 .M N... 100644 100644 100644 aaa aaa service/A.xml\0\
        1 A. N... 000000 100644 100644 000 bbb entity/New Entities.xml\0\
        2 R. N... 100644 100644 100644 ccc ccc R100 screen/B.xml\0screen/Old.xml\0\
        u UU N... 100644 100644 100644 100644 d1 d2 d3 data/Seed.xml\0\
        ? notes/todo.md\0! target/x\0";
    let status = parse_status(out);
    assert_eq!(status.branch.as_deref(), Some("main"));
    assert_eq!(status.upstream.as_deref(), Some("origin/main"));
    assert_eq!((status.ahead, status.behind), (2, 1));
    let summary: Vec<(&str, char, bool, bool)> = status
        .entries
        .iter()
        .map(|entry| (entry.path.as_str(), entry.letter(), entry.staged(), entry.unstaged()))
        .collect();
    assert_eq!(
        summary,
        [
            ("service/A.xml", 'M', false, true),
            ("entity/New Entities.xml", 'A', true, false),
            ("screen/B.xml", 'R', true, false),
            ("data/Seed.xml", 'U', false, false),
            ("notes/todo.md", '?', false, false),
            ("target/x", '!', false, false),
        ]
    );
    assert_eq!(status.entries[2].original.as_deref(), Some("screen/Old.xml"));
    let detached = parse_status("# branch.oid (initial)\0# branch.head (detached)\0");
    assert_eq!((detached.oid, detached.branch), (None, None));
}

#[test]
fn log_branches_and_remotes() {
    let log = parse_log(
        "a1\u{1f}a\u{1f}Ann\u{1f}ann@x.com\u{1f}2026-10-24T10:00:00+00:00\u{1f}First, with a comma\u{1e}\n\
        b2\u{1f}b\u{1f}Bo\u{1f}bo@x.com\u{1f}2026-10-23T09:00:00+00:00\u{1f}Second\u{1e}\n",
    );
    assert_eq!(log.len(), 2);
    assert_eq!(log[0].subject, "First, with a comma");
    assert_eq!(log[1].author_email, "bo@x.com");
    let branches = parse_branches("main\u{1f}origin/main\u{1f}*\nfeature\u{1f}\u{1f} \n");
    assert!(branches[0].current);
    assert_eq!(branches[1].upstream, None);
    let remotes = parse_remotes(
        "origin\tgit@host:me/site.git (fetch)\norigin\tgit@host:me/site.git (push)\nup\thttps://x/y (fetch)\n",
    );
    assert_eq!(
        remotes,
        [
            ("origin".into(), "git@host:me/site.git".into()),
            ("up".into(), "https://x/y".into())
        ]
    );
}

#[test]
fn a_trailer_once() {
    assert_eq!(
        with_trailer("Add a field", Some("PROJ-12")),
        "Add a field\n\nTask: PROJ-12\n"
    );
    assert_eq!(
        with_trailer("Add\n\nTask: PROJ-12", Some("PROJ-12")),
        "Add\n\nTask: PROJ-12\n"
    );
    assert_eq!(with_trailer("Add  \n", None), "Add\n");
    // an issue by its number closes it; a closing keyword stays as written
    assert_eq!(
        with_trailer("Fix the total", Some("#12")),
        "Fix the total\n\nFixes #12\n"
    );
    assert_eq!(with_trailer("Fix\n\nFixes #12", Some("#12")), "Fix\n\nFixes #12\n");
    assert_eq!(with_trailer("Fix", Some("Closes PROJ-3")), "Fix\n\nCloses PROJ-3\n");
    assert_eq!(with_trailer("Fix", Some("#12a")), "Fix\n\nTask: #12a\n");
    // a key is one short line: a newline would add a trailer of its own
    assert!(task_key_valid("PROJ-12") && task_key_valid("#12"));
    assert!(!task_key_valid("PROJ-12\nSigned-off-by: Someone <x@example.com>"));
    assert!(!task_key_valid("A\rB") && !task_key_valid(&"x".repeat(101)) && !task_key_valid(" "));
}

#[test]
fn activity_trailers_each_once() {
    let a = "my-site:story/FulfilOrder#a7k2".to_string();
    let b = "my-site:story/FulfilOrder#a4tc".to_string();
    // with the task's line in one last paragraph, each once
    assert_eq!(
        with_trailers("Pack it", Some("PROJ-12"), &[a.clone(), b.clone(), a.clone()]),
        "Pack it\n\nTask: PROJ-12\nActivity: my-site:story/FulfilOrder#a7k2\nActivity: my-site:story/FulfilOrder#a4tc\n"
    );
    // a message with the task and one activity already: only the other is added, to its paragraph
    assert_eq!(
        with_trailers(
            "Pack it\n\nThe body.\n\nTask: PROJ-12\nActivity: my-site:story/FulfilOrder#a7k2\n",
            Some("PROJ-12"),
            &[a.clone(), b.clone()]
        ),
        "Pack it\n\nThe body.\n\nTask: PROJ-12\nActivity: my-site:story/FulfilOrder#a7k2\nActivity: my-site:story/FulfilOrder#a4tc\n"
    );
    // a closing keyword in a paragraph of its own, so git's trailer parsing still reads the activities
    assert_eq!(
        with_trailers("Fix the total", Some("#12"), std::slice::from_ref(&a)),
        "Fix the total\n\nFixes #12\n\nActivity: my-site:story/FulfilOrder#a7k2\n"
    );
    // a body paragraph of prose is never joined; a subject alone is never a trailer paragraph
    assert_eq!(
        with_trailers("Pack it\n\nWhy it changed.", None, std::slice::from_ref(&a)),
        "Pack it\n\nWhy it changed.\n\nActivity: my-site:story/FulfilOrder#a7k2\n"
    );
    assert_eq!(
        with_trailers("Signed-off-by: x", None, std::slice::from_ref(&a)),
        "Signed-off-by: x\n\nActivity: my-site:story/FulfilOrder#a7k2\n"
    );
    assert_eq!(with_trailers("Pack it", None, &[]), "Pack it\n");
    // an indented line names no activity, so the trailer is still written
    assert_eq!(
        with_trailers(
            "Pack it\n\n    Activity: my-site:story/FulfilOrder#a7k2",
            None,
            std::slice::from_ref(&a)
        ),
        "Pack it\n\n    Activity: my-site:story/FulfilOrder#a7k2\n\nActivity: my-site:story/FulfilOrder#a7k2\n"
    );
    // a reference is one activity's, with its component, on one line
    assert!(activity_reference_valid(&a));
    for bad in [
        "story/FulfilOrder#a7k2",
        "my-site:story/FulfilOrder",
        "my-site:outline/Pack#e3m9",
        "my-site:story/FulfilOrder#a7k2\nSigned-off-by: x",
        "my-site:story/Fulfil Order#a7k2",
        "",
    ] {
        assert!(!activity_reference_valid(bad), "{bad:?}");
    }
}

/// Whole lines of the body: not the subject, not an indented line, not a mention in prose, the value whole (`#a7k` is
/// not `#a7k2`), each once; a `Fixes #12` line in the same paragraph changes nothing.
#[test]
fn activities_are_read_from_whole_lines() {
    let message =
        "Pack it\n\nThe body names Activity: my-site:story/X#a1b2 in prose.\n    Activity: my-site:story/X#a9zz\n\n\
        Fixes #12\nActivity: my-site:story/FulfilOrder#a7k2\nActivity: my-site:story/FulfilOrder#a7k2  \r\n\
        Activity:  my-site:story/Other#a1aa\nActivity: my-site:story/FulfilOrder#a7k\n";
    assert_eq!(
        activity_lines(message),
        ["my-site:story/FulfilOrder#a7k2", "my-site:story/FulfilOrder#a7k"]
    );
    assert!(activity_lines("Activity: my-site:story/X#a1b2").is_empty());
}

/// The server looks at a worktree by itself, after each save and when its conversation ends, so neither its status nor its
/// removal runs a filter that the main repository's config has in the tree: nobody looked at that file.
#[cfg(unix)]
#[test]
fn a_look_at_a_worktree_and_its_removal_run_no_filter_of_it() {
    use crate::container_run::tree::tests::{git, git_in, Scratch};
    let scratch = Scratch::new("git-filter");
    scratch.write("main/a.txt", "a");
    scratch.write("main/.gitattributes", "*.txt filter=tidy\n");
    let main = scratch.0.join("main");
    let ran = scratch.0.join("ran");
    git_in(&main, &["init", "-q"]);
    git_in(&main, &["add", "."]);
    git_in(&main, &["commit", "-q", "-m", "Start"]);
    let tree = scratch.0.join("tree");
    let location = tree.display().to_string();
    git_in(&main, &["worktree", "add", "-q", "-b", "one", &location]);
    git_in(&main, &["config", "filter.tidy.clean", "sh tidy.sh"]);
    scratch.write("tree/tidy.sh", &format!("touch {}\ncat\n", ran.display()));
    scratch.write("tree/a.txt", "b");
    let status = git().read(&tree, &["status", "--porcelain"]).unwrap();
    assert_eq!(status, " M a.txt\n?? tidy.sh\n");
    let remove = |args: &[&str]| git().run(&main, Mode::QuietWrite, args, &[], None).unwrap().success();
    assert!(!remove(&["worktree", "remove", &location]), "it has changes");
    assert!(!ran.exists());
    git_in(&tree, &["status", "--porcelain"]);
    assert!(
        std::fs::remove_file(&ran).is_ok(),
        "an ordinary status does not run it, so nothing is proven"
    );
    assert!(remove(&["worktree", "remove", "--force", &location]));
    assert!(!ran.exists() && !tree.exists());
}
