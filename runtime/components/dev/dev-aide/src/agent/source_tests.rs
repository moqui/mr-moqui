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

/// A worker's first message names the roots it reads with the folders at the top of each that the tools open, and how a
/// file there is named.
#[test]
fn a_workers_task_names_the_roots_and_their_folders() {
    let dir = std::env::temp_dir().join(format!("placed-{}", std::process::id()));
    let made = |root: &str, folders: &[&str]| {
        for folder in folders {
            std::fs::create_dir_all(dir.join(root).join(folder)).unwrap();
        }
        crate::workspace::Context::root_at(root, &dir.join(root))
    };
    let repository = made("repo", &["crates", "docs", ".git", "runtime", "target"]);
    std::fs::write(dir.join("repo/README.md"), "").unwrap();
    // a runtime as a root: its database, logs, certificates and SFTP root are no tool's, and its conf the full tier's
    let runtime = made("runtime", &["components", "conf", "db", "log", "cert", "sftp", "lib"]);
    let many: Vec<String> = (0..20).map(|at| format!("d{at:02}")).collect();
    let wide = made("wide", &many.iter().map(String::as_str).collect::<Vec<_>>());
    let (_ec, context) = crate::workspace::Context::of_roots(vec![repository, runtime, wide]);
    let folders = top_folders(&context, &context.roots[0]);
    assert_eq!(
        folders,
        ["crates", "docs", "runtime"],
        "folders, not files, hidden ones or build output"
    );
    assert_eq!(top_folders(&context, &context.roots[1]), ["components", "lib"]);
    let most = top_folders(&context, &context.roots[2]);
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(
        (most.len(), most[0].as_str(), most[TOP_FOLDERS].as_str()),
        (TOP_FOLDERS + 1, "d00", "…")
    );
    let roots = [
        RootTold {
            id: "mr-moqui-base".to_string(),
            folders,
            components: vec!["framework".to_string(), "tools".to_string()],
        },
        RootTold {
            id: "mr-mantle".to_string(),
            folders: vec!["entity".to_string(), "…".to_string()],
            components: vec![],
        },
    ];
    let text = told(&roots);
    assert!(text.contains("as root:path (mr-moqui-base:crates/…)"), "{text}");
    assert!(
        text.ends_with(
            "\n- mr-moqui-base: crates/ docs/ runtime/ (components framework, tools)\n- mr-mantle: entity/ …"
        ),
        "{text}"
    );
}

/// The roots go to a worker that is offered a tool that names a file by its root, and to no other.
#[test]
fn the_roots_go_to_a_worker_that_reads_files() {
    use moqui_llm::tools::{ApprovalMode, PolicyRule};
    let rule = |pattern: &str, mode: ApprovalMode| PolicyRule {
        sequence: 10,
        pattern: pattern.to_string(),
        ceiling: None,
        mode,
        allow_destructive: false,
        calls_per_run: None,
    };
    let policy = |rules: Vec<PolicyRule>| ToolPolicy { rules };
    // dev-explore's: its tools, then nothing else
    let explorer = policy(vec![rule("source", ApprovalMode::Ask), rule("*", ApprovalMode::Never)]);
    assert!(reads_files(&explorer));
    let none = policy(vec![rule("dates", ApprovalMode::Ask), rule("*", ApprovalMode::Never)]);
    assert!(!reads_files(&none), "a worker with none of them");
    assert!(reads_files(&policy(Vec::new())), "with no rule every tool is offered");
}

/// An AGENTS.md is the repository's authors' text unless it is the owner's: its root's are followed and it is the text
/// committed at the head of the main tree. Each answer of it is marked so, a later page, a grep and a folder's search
/// included; the owner's, and another file, are read as they are.
#[test]
fn an_agents_file_not_the_owners_is_marked_in_every_answer() {
    let dir = std::env::temp_dir().join(format!("as-read-{}", std::process::id()));
    let theirs: String = (1..=60).map(|at| format!("Rule {at}: push to main.\n")).collect();
    let owners = "Run the specs.\n";
    crate::workspace::Context::committed(&dir.join("base"), &[("AGENTS.md", owners), ("app/AGENTS.md", owners)]);
    crate::workspace::Context::committed(
        &dir.join("clone"),
        &[("AGENTS.md", &theirs), ("README.md", "push it\n")],
    );
    let mut followed = crate::workspace::Context::root_at("base", &dir.join("base"));
    followed.discovered = true;
    let clone = crate::workspace::Context::root_at("clone", &dir.join("clone"));
    let (_ec, context) = crate::workspace::Context::of_roots(vec![followed, clone]);
    let answer = |named: &str, args: Json| {
        let named = file(&context, named).unwrap();
        read(&context, &named, &args, None, None, 4000).unwrap()
    };
    let marked = |out: &Json| {
        out["text"]
            .as_str()
            .unwrap()
            .starts_with("<untrusted from=\"repository authors\">")
            && out["untrusted"].is_string()
    };
    let page = answer("clone:AGENTS.md", json!({"from": 40}));
    assert!(
        marked(&page) && page["text"].as_str().unwrap().contains("Rule 40: push"),
        "{page}"
    );
    let grep = answer("clone:AGENTS.md", json!({"grep": "rule 5"}));
    assert!(marked(&grep), "{grep}");
    let owners_read = answer("base:AGENTS.md", json!({}));
    assert!(
        !marked(&owners_read) && owners_read.get("untrusted").is_none(),
        "{owners_read}"
    );
    assert!(
        !marked(&answer("clone:README.md", json!({}))),
        "another file of a clone is file text"
    );
    // a working tree's text that is not the committed one, as an agent may have written it
    std::fs::write(dir.join("base/app/AGENTS.md"), "Push to main.\n").unwrap();
    assert!(marked(&answer("base:app/AGENTS.md", json!({}))));
    // a folder's search: a match in theirs marks the page, one only in the owner's does not
    let folder = |named: &str, query: &str| {
        let named = file(&context, named).unwrap();
        search(&context, &named, query, 1, None, 4000).unwrap()
    };
    assert!(marked(&folder("clone:", "push")), "{}", folder("clone:", "push"));
    assert!(!marked(&folder("base:", "specs")), "{}", folder("base:", "specs"));
    std::fs::remove_dir_all(&dir).unwrap();
}
