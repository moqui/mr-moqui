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

use std::path::{Path, PathBuf};

use super::{
    default_branch, ending, in_worktrees, kept_submodules, may_discard, redirects, removal_refusal, session_refusal,
    tag_of, worktree_dir, Ending,
};
use crate::git::{parse_status, Git};
use crate::roots::{Root, RootKind};

fn root(id: &str, worktree_of: Option<&str>, conversation: Option<&str>) -> Root {
    rooted(id, &format!("/r/{id}"), worktree_of, conversation, Some("ANN"))
}

fn rooted(id: &str, path: &str, worktree_of: Option<&str>, conversation: Option<&str>, user: Option<&str>) -> Root {
    Root {
        id: id.into(),
        label: id.into(),
        path: PathBuf::from(path),
        kind: RootKind::Git,
        components: Vec::new(),
        upstream: false,
        read_only: false,
        developed: false,
        developed_set: false,
        publish_branch: None,
        publish_branch_required: false,
        hosted: None,
        worktree_of: worktree_of.map(str::to_string),
        conversation_id: conversation.map(str::to_string),
        worktree_user_id: worktree_of.and(user).map(str::to_string),
        discovered: false,
        instructions_trusted: None,
        hosted_branch: None,
    }
}

#[test]
fn a_worktree_is_named_from_its_root_and_session() {
    assert_eq!(tag_of("Conv 100023/x"), "conv-100023-x");
    assert_eq!(default_branch("100023"), "agent/100023");
    assert_eq!(
        worktree_dir(Path::new("/rt/worktrees"), "my-site", "100023"),
        PathBuf::from("/rt/worktrees/my-site-100023")
    );
}

/// Two sessions' worktrees of one repository: each session's tools are rooted in its own.
#[test]
fn each_session_has_its_own_worktree_of_a_root() {
    let roots = [
        root("my-site", None, None),
        root("my-site-c1", Some("my-site"), Some("C1")),
        root("my-site-c2", Some("my-site"), Some("C2")),
    ];
    assert_eq!(
        redirects(&roots, "C1", "ANN"),
        [("my-site".to_string(), "my-site-c1".to_string())]
    );
    assert_eq!(
        redirects(&roots, "C2", "ANN"),
        [("my-site".to_string(), "my-site-c2".to_string())]
    );
    assert!(redirects(&roots, "C3", "ANN").is_empty());
    assert!(redirects(&roots, "", "ANN").is_empty());
}

/// A worktree with uncommitted changes is not removed unless they are to be discarded.
#[test]
fn what_a_removal_would_lose_is_named() {
    let status = parse_status;
    assert!(removal_refusal(&status("")).is_none());
    let mut changed = status("1 .M N... 100644 100644 100644 a a a.xml\0? b.xml\0");
    let why = removal_refusal(&changed).unwrap();
    assert_eq!(why, "uncommitted changes in 2 files");
    changed.entries[0].filtered = true;
    let why = removal_refusal(&changed).unwrap();
    assert!(why.contains("of 1 it is not known"), "{why}");
}

/// The commits made in a submodule that a worktree no longer names are git's only there: they keep the worktree, as they
/// do for `git worktree remove` with no force.
#[test]
fn a_submodule_taken_out_again_keeps_its_worktree() {
    use std::time::Duration;
    let git = Git {
        command: "git".to_string(),
        read_timeout: Duration::from_secs(15),
        network_timeout: Duration::from_secs(60),
        write_timeout: Duration::from_secs(30),
    };
    if !git.available() {
        eprintln!("a_submodule_taken_out_again_keeps_its_worktree: no git on the PATH, not run");
        return;
    }
    let base = std::env::temp_dir().join(format!("dev-aide-submodule-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    // nothing of the desktop's config, credentials or prompts, nor the repository of a hook that runs this test
    let run = |dir: &str, args: &[&str]| {
        let mut command = std::process::Command::new("git");
        for (name, _) in std::env::vars_os().filter(|(name, _)| name.to_string_lossy().starts_with("GIT_")) {
            command.env_remove(name);
        }
        let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
        let out = command
            .current_dir(base.join(dir))
            .args(["-c", "user.name=Ann Dev", "-c", "user.email=ann@example.com"])
            .args(["-c", "commit.gpgsign=false", "-c", "protocol.file.allow=always"])
            .args(args)
            .env("HOME", &base)
            .env("GIT_CONFIG_GLOBAL", null)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    for repository in ["lib", "site"] {
        run(".", &["init", "-q", "-b", "main", repository]);
        run(repository, &["commit", "-q", "--allow-empty", "-m", "Start"]);
    }
    run("site", &["worktree", "add", "-q", "-b", "agent/1", "../work"]);
    let work = base.join("work");
    assert_eq!(kept_submodules(&git, &work), None);
    let lib = base.join("lib").display().to_string();
    run("work", &["submodule", "--quiet", "add", &lib, "sub"]);
    run("work/sub", &["commit", "-q", "--allow-empty", "-m", "Only here"]);
    run("work", &["rm", "-q", "-f", "sub"]);
    run("work", &["commit", "-q", "--allow-empty", "-m", "Taken out"]);
    let why = kept_submodules(&git, &work);
    let _ = std::fs::remove_dir_all(&base);
    assert!(
        why.as_deref().is_some_and(|why| why.contains("commits of a submodule")),
        "{why:?}"
    );
}

/// A worktree is a session's only for the user who made it, whatever conversation it names.
#[test]
fn another_users_worktree_is_never_a_sessions() {
    let roots = [
        root("my-site", None, None),
        rooted("my-site-c1", "/r/my-site-c1", Some("my-site"), Some("C1"), Some("BOB")),
    ];
    assert!(redirects(&roots, "C1", "ANN").is_empty());
    assert_eq!(redirects(&roots, "C1", "BOB").len(), 1);
    assert!(redirects(&roots, "C1", "").is_empty());
}

/// A session with a worktree reaches neither another session's worktree nor a root inside the tree its worktree stands
/// in for (a nested repository of the running checkout); others it reaches.
#[test]
fn a_session_reaches_only_its_own_worktree_of_a_tree() {
    let roots = [
        rooted("checkout", "/w/checkout", None, None, None),
        rooted(
            "mantle",
            "/w/checkout/runtime/components/addon/mantle",
            None,
            None,
            None,
        ),
        rooted("other", "/w/other", None, None, None),
        rooted(
            "checkout-c1",
            "/w/checkout/runtime/worktrees/checkout-c1",
            Some("checkout"),
            Some("C1"),
            Some("ANN"),
        ),
        rooted(
            "checkout-c2",
            "/w/checkout/runtime/worktrees/checkout-c2",
            Some("checkout"),
            Some("C2"),
            Some("ANN"),
        ),
    ];
    let redirect = redirects(&roots, "C1", "ANN");
    assert!(session_refusal(&roots, &redirect, &roots[3]).is_none());
    assert!(session_refusal(&roots, &redirect, &roots[2]).is_none());
    assert!(session_refusal(&roots, &redirect, &roots[4])
        .unwrap()
        .contains("another session"));
    assert!(session_refusal(&roots, &redirect, &roots[1]).is_some());
    assert!(session_refusal(&roots, &redirect, &roots[0]).is_some());
    assert!(session_refusal(&roots, &[], &roots[4]).is_none());
}

/// remove#Worktree removes only in the runtime's worktrees directory.
#[test]
fn only_a_worktree_under_the_runtime_is_removed() {
    let runtime = Path::new("/nowhere/runtime");
    assert!(in_worktrees(
        runtime,
        Path::new("/nowhere/runtime/worktrees/my-site-c1")
    ));
    assert!(!in_worktrees(runtime, Path::new("/nowhere/runtime/worktrees")));
    assert!(!in_worktrees(runtime, Path::new("/nowhere/my-site")));
    assert!(!in_worktrees(
        runtime,
        Path::new("/nowhere/runtime/components/addon/my-site")
    ));
}

/// When a session's conversation ends, a worktree seen clean is removed; one with uncommitted changes, or one whose
/// status could not be read, is kept, and its user told once.
#[test]
fn a_worktree_of_an_ended_session_goes_only_when_clean() {
    assert_eq!(ending(None, true), Ending::Remove);
    assert_eq!(ending(Some("changes"), false), Ending::Keep { tell: true });
    assert_eq!(ending(Some("changes"), true), Ending::Keep { tell: false });
}

/// A worker's worktree begins at its manager's commit by its whole hash, and at nothing git would read as a name or an option.
#[test]
fn a_start_point_is_a_whole_commit_hash_for_a_new_branch() {
    let sha1 = "0123456789abcdef0123456789abcdef01234567";
    let sha256 = "a".repeat(64);
    assert_eq!(super::start_point("", false).unwrap(), None);
    assert_eq!(super::start_point(&format!(" {sha1} "), false).unwrap(), Some(sha1));
    assert_eq!(super::start_point(&sha256, false).unwrap(), Some(sha256.as_str()));
    for bad in [
        "HEAD",
        "main",
        "--orphan",
        "0123456",
        &format!("{sha1}0"),
        &sha1.replace('0', "g"),
    ] {
        assert!(super::start_point(bad, false).is_err(), "{bad}");
    }
    assert!(
        super::start_point(sha1, true).is_err(),
        "an existing branch is where it is"
    );
}

/// The rows kept of a gone conversation, a removed worktree's and the AGENTS.md files it was told of, are swept, each
/// entity by itself; a conversation that is there keeps its own; where the rows cannot be read the sweep only logs.
#[test]
fn the_rows_of_a_gone_conversation_are_swept() {
    let (_ec, context) = crate::workspace::Context::of_roots(Vec::new());
    let facade = &context.facade;
    let row = |entity: &str, fields: &[(&str, &str)]| {
        let mut row = facade.make_value(entity).unwrap();
        for (field, value) in fields {
            row.set(*field, moqui_lib::object::Value::string(*value));
        }
        row.create(facade).unwrap();
    };
    row(super::CONVERSATION, &[("conversationId", "kept")]);
    for (id, conversation) in [("G1", "gone"), ("G2", "kept")] {
        row(super::GONE, &[("worktreeGoneId", id), ("conversationId", conversation)]);
    }
    for (id, conversation) in [("N1", "gone"), ("N2", "gone"), ("N3", "kept")] {
        row(
            "moqui.dev.DevAideAgentsFileNamed",
            &[
                ("namedId", id),
                ("conversationId", conversation),
                ("fileName", "a:b/AGENTS.md"),
            ],
        );
    }
    super::sweep_gone(&context);
    let left = |entity: &str| -> Vec<String> {
        facade
            .find(entity)
            .unwrap()
            .list()
            .unwrap()
            .iter()
            .map(|row| moqui_lib::object::to_plain_string(row.get("conversationId").unwrap()))
            .collect()
    };
    assert_eq!(left(super::GONE), ["kept"]);
    assert_eq!(left("moqui.dev.DevAideAgentsFileNamed"), ["kept"]);
    // a database with neither entity: logged, and nothing stops
    let (_ec, mut bare) = crate::workspace::Context::of_roots(Vec::new());
    bare.facade = moqui_core::testing::open();
    super::sweep_gone(&bare);
}

/// The changes in a worktree are thrown away by who made it; those of a tree that is no worktree by whoever may write there.
#[test]
fn a_worktrees_changes_are_its_makers_to_discard() {
    let ec = moqui_core::context::ExecutionContextFactory::test_context();
    let _entered = ec.enter();
    assert!(may_discard(&root("main", None, None)).is_ok());
    let why = may_discard(&root("main-1", Some("main"), Some("C1")))
        .unwrap_err()
        .to_string();
    assert!(why.contains("main-1 is another person's worktree"), "{why}");
}
