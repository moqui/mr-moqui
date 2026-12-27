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

//! The commits that name each activity: the log's records parsed, the activities by whole line, and a scratch
//! repository read with the real git command, kept from the desktop (no global or system config, a scratch home, no
//! prompt or credential helper). Without git on the PATH the CLI test says so and passes.

use std::time::Duration;

use super::*;
use crate::git::Mode;

const PACK: &str = "my-site:story/FulfilOrder#a7k2";
const PREFIX: &str = "my-site:story/FulfilOrder#a7k";

fn record(id: &str, subject: &str, body: &str) -> String {
    record_at(id, 1_764_583_200, subject, body)
}

fn record_at(id: &str, time: i64, subject: &str, body: &str) -> String {
    format!(
        "{id}\u{1f}{}\u{1f}Ann\u{1f}ann@example.com\u{1f}2026-12-01T10:00:00+00:00\u{1f}{time}\u{1f}{subject}\u{1f}{body}\u{1e}\n",
        &id[..3]
    )
}

#[test]
fn a_log_gives_the_commits_that_name_an_activity() {
    let out = [
        record("aaa1", "Pack", &format!("Fixes #12\nActivity: {PACK}\n")),
        record("bbb2", "Prefix", &format!("Activity: {PREFIX}\n")),
        record(
            "ccc3",
            "Prose",
            &format!("It mentions Activity: {PACK} in a line.\n    Activity: {PACK}\n"),
        ),
        record("ddd4", &format!("Activity: {PACK}"), ""),
        record("eee5", "Cut off", "Activity: my-site:story/Fulfil"),
    ]
    .concat();
    let (named, count) = parse_activity_log(&out, true);
    assert_eq!(count, 4, "the cut record is left out");
    let ids: Vec<(&str, &[String])> = named
        .iter()
        .map(|each| (each.commit.id.as_str(), each.activities.as_slice()))
        .collect();
    assert_eq!(
        ids,
        [("aaa1", &[PACK.to_string()][..]), ("bbb2", &[PREFIX.to_string()][..])]
    );
    // by activity: exact (a7k is not a7k2), each commit once over a root and its worktree
    let roots = vec![
        ("site".to_string(), Arc::new(named.clone())),
        ("site (worktree)".to_string(), Arc::new(named)),
    ];
    let found = by_activity(&roots, &|activity| activity == PACK);
    assert_eq!(found.len(), 1);
    assert_eq!(found[PACK].len(), 1);
    assert_eq!(
        (found[PACK][0].short_id.as_str(), found[PACK][0].root.as_str()),
        ("aaa", "site")
    );
    let story = by_activity(&roots, &|activity| activity.starts_with("my-site:story/FulfilOrder#"));
    assert_eq!(story.keys().collect::<Vec<_>>(), [PREFIX, PACK]);
}

/// The commits of an activity in two repositories, newest first across them.
#[test]
fn an_activitys_commits_are_newest_first_across_roots() {
    let body = format!("Activity: {PACK}\n");
    let (site, _) = parse_activity_log(
        &[
            record_at("aaa1", 300, "Third", &body),
            record_at("bbb2", 100, "First", &body),
        ]
        .concat(),
        false,
    );
    let (other, _) = parse_activity_log(&record_at("ccc3", 200, "Second", &body), false);
    let roots = vec![
        ("site".to_string(), Arc::new(site)),
        ("other".to_string(), Arc::new(other)),
    ];
    let found = by_activity(&roots, &|activity| activity == PACK);
    let subjects: Vec<(&str, &str)> = found[PACK]
        .iter()
        .map(|listed| (listed.subject.as_str(), listed.root.as_str()))
        .collect();
    assert_eq!(subjects, [("Third", "site"), ("Second", "other"), ("First", "site")]);
}

/// The environment that keeps git from the desktop, with a fixed identity, in the scratch tree `root`.
fn isolated(home: &Path, root: &Path) -> Vec<(&'static str, String)> {
    let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let home = home.display().to_string();
    let root = moqui_lib::fs_link::plain_path(root);
    let git_dir = root.join(".git");
    vec![
        ("GIT_DIR", git_dir.display().to_string()),
        ("GIT_WORK_TREE", root.display().to_string()),
        ("GIT_INDEX_FILE", git_dir.join("index").display().to_string()),
        ("GIT_COMMON_DIR", git_dir.display().to_string()),
        ("GIT_OBJECT_DIRECTORY", git_dir.join("objects").display().to_string()),
        ("HOME", home.clone()),
        ("USERPROFILE", home.clone()),
        ("XDG_CONFIG_HOME", home),
        ("GIT_CONFIG_GLOBAL", null.to_string()),
        ("GIT_CONFIG_NOSYSTEM", "1".to_string()),
        ("GIT_TERMINAL_PROMPT", "0".to_string()),
        ("GIT_ASKPASS", "false".to_string()),
        ("SSH_ASKPASS", "false".to_string()),
        ("GIT_AUTHOR_NAME", "Ann Dev".to_string()),
        ("GIT_AUTHOR_EMAIL", "ann@example.com".to_string()),
        ("GIT_COMMITTER_NAME", "Ann Dev".to_string()),
        ("GIT_COMMITTER_EMAIL", "ann@example.com".to_string()),
    ]
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Commits made with the trailers [`crate::git::with_trailers`] writes and one written by hand with a `Fixes #12` line
/// in the trailers' paragraph, read back by the log's arguments and parser: every activity by whole line. Git's own
/// trailer parsing (`git interpret-trailers --parse`) of the hand-written message is never more than this reads
/// (plans/archive/Dev-HEMP.md §12 has what it gave).
#[test]
fn the_commits_of_a_scratch_repository() {
    let git = Git {
        command: "git".to_string(),
        read_timeout: Duration::from_secs(15),
        network_timeout: Duration::from_secs(60),
        write_timeout: Duration::from_secs(30),
    };
    if !git.available() {
        let ci = ["CI", "GITHUB_ACTIONS"]
            .iter()
            .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()));
        assert!(!ci, "no git on the PATH of a CI run");
        eprintln!("the_commits_of_a_scratch_repository: no git on the PATH, not run");
        return;
    }
    let base = std::env::temp_dir().join(format!("dev-aide-activity-commits-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let _scratch = Scratch(base.clone());
    let home = base.join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(base.join("site")).unwrap();
    let root = base.join("site").canonicalize().unwrap();
    let env = isolated(&home, &root);
    let run = |args: &[&str], stdin: Option<&str>| {
        git.run(&root, Mode::Write, args, &env, stdin)
            .unwrap()
            .checked(args[0])
            .unwrap_or_else(|err| panic!("git {args:?}: {err}"))
            .stdout
    };
    run(&["init", "-q", "-b", "main"], None);
    let by_hand = format!(
        "Fix the total\n\nThe body.\n\nFixes #12\nActivity: {PACK}\nActivity: my-site:story/FulfilOrder#a4tc\n"
    );
    let messages = [
        crate::git::with_trailers("Pack it", Some("PROJ-12"), &[PACK.to_string()]),
        by_hand.clone(),
        crate::git::with_trailers("Prefix", Some("#12"), &[PREFIX.to_string()]),
        "No activity\n\nActivity:\n".to_string(),
    ];
    for (at, message) in messages.iter().enumerate() {
        std::fs::write(root.join("f.txt"), format!("{at}\n")).unwrap();
        run(&["add", "-A"], None);
        run(
            &["-c", "commit.gpgsign=false", "commit", "-q", "-F", "-"],
            Some(message),
        );
    }
    let args = log_args(MAX_COMMITS);
    let argv: Vec<&str> = args.iter().map(String::as_str).collect();
    let output = git
        .run(&root, Mode::Read, &argv, &env, None)
        .unwrap()
        .checked("log")
        .unwrap();
    let (named, count) = parse_activity_log(&output.stdout, false);
    assert_eq!(count, 4);
    let read: Vec<(&str, Vec<&str>)> = named
        .iter()
        .map(|each| {
            (
                each.commit.subject.as_str(),
                each.activities.iter().map(String::as_str).collect(),
            )
        })
        .collect();
    assert_eq!(
        read,
        [
            ("Prefix", vec![PREFIX]),
            ("Fix the total", vec![PACK, "my-site:story/FulfilOrder#a4tc"]),
            ("Pack it", vec![PACK]),
        ]
    );
    assert_eq!(named[2].commit.author_name, "Ann Dev");
    // of_root reads it once for its HEAD, by the same arguments
    let (first, cut) = of_root(&git, &root);
    let (again, _) = of_root(&git, &root);
    assert_eq!((first.len(), cut), (3, false));
    assert!(Arc::ptr_eq(&first, &again), "read once for one HEAD");
    // git's own parsing of the hand-written message reads no more than the whole lines do
    let parsed = run(&["interpret-trailers", "--parse"], Some(&by_hand));
    let ours = crate::git::activity_lines(&by_hand);
    for line in parsed.lines().filter_map(|line| line.strip_prefix("Activity: ")) {
        assert!(ours.iter().any(|have| have == line.trim()), "{parsed}");
    }
    // and the log's trailers of that commit, by the same rules
    let logged = run(
        &["log", "-1", "--format=%(trailers:key=Activity,valueonly)", "HEAD~2"],
        None,
    );
    for line in logged.lines().filter(|line| !line.trim().is_empty()) {
        assert!(ours.iter().any(|have| have == line.trim()), "{logged}");
    }
    // with_trailers puts the Fixes line in a paragraph of its own, so git reads the activities of its messages
    let written = run(
        &["log", "-1", "--format=%(trailers:key=Activity,valueonly)", "HEAD~1"],
        None,
    );
    assert_eq!(written.trim(), PREFIX);
    eprintln!(
        "beside a Fixes #12 line git interpret-trailers --parse gave {:?} and %(trailers:key=Activity) {:?}",
        parsed.trim(),
        logged.trim()
    );
}
