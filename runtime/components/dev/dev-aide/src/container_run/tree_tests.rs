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

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::{fill, folder_bytes, remove_folder, secret_name, Checkout, Entry, Loaded, Size, Swap, TreeCopy, What};
use crate::git::Git;

/// git in `dir`, isolated from the desktop's config and credential helpers.
pub(crate) fn git_in(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args([
            "-c",
            "credential.helper=",
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
        ])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "false")
        .env("SSH_ASKPASS", "false")
        .env_remove("XDG_CONFIG_HOME")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

pub(crate) fn git() -> Git {
    Git {
        command: "git".into(),
        read_timeout: Duration::from_secs(30),
        network_timeout: Duration::from_secs(30),
        write_timeout: Duration::from_secs(30),
    }
}

/// A folder for a test, deleted when it is dropped.
pub(crate) struct Scratch(pub PathBuf);

impl Scratch {
    pub(crate) fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("dev-aide-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(std::fs::canonicalize(dir).unwrap())
    }

    pub(crate) fn write(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // one that a test shut goes too
        remove_folder(&self.0);
    }
}

fn commit(dir: &Path) {
    git_in(dir, &["init", "-q", "-b", "main"]);
    git_in(dir, &["add", "."]);
    git_in(dir, &["commit", "-q", "-m", "Start"]);
}

pub(crate) const ADDON: &str = "runtime/components/addon";

/// A small checkout: the framework's repository with a component of its own, and two add-ons in repositories of their own,
/// `shop` (which needs `stock`) and `stock`, beside `other`; and what a live one has that git ignores.
pub(crate) fn checkout(scratch: &Scratch) -> Checkout {
    scratch.write(
        "app/.gitignore",
        "/target\n/runtime/.env\n/runtime/db\n/runtime/cert\n/runtime/components/addon/*\n/runtime/worktrees\n\
         /runtime/components/base/webroot/screen/webroot/libs/*\n*.wasm\n",
    );
    for name in ["framework", "webroot"] {
        scratch.write(
            &format!("app/runtime/components/base/{name}/component.xml"),
            "<component/>",
        );
    }
    scratch.write("app/runtime/components/dev/example/component.xml", "<component/>");
    scratch.write("app/runtime/conf/MoquiDevConf.xml", "<moqui-conf/>");
    scratch.write("app/moq", "#!/bin/sh\n");
    let webroot = "app/runtime/components/base/webroot";
    scratch.write(
        &format!("{webroot}/build/js-build.json"),
        r#"{"output": "screen/webroot/libs"}"#,
    );
    commit(&scratch.0.join("app"));
    // made by a build, and needed
    scratch.write(&format!("{webroot}/screen/webroot/libs/qvt/qvt.js"), "qvt");
    scratch.write(&format!("{webroot}/screen/webroot/js/vault/moqui_vault.wasm"), "wasm");
    // of this instance, and never in a run
    scratch.write("app/runtime/.env", "SECRET=env");
    scratch.write("app/runtime/db/postgres/base", "SECRET database");
    scratch.write("app/runtime/cert/key.pem", "SECRET cert");
    scratch.write("app/target/debug/moqui", "SECRET build");
    scratch.write("app/untracked.txt", "new");
    scratch.write("app/deploy.pem", "SECRET untracked key");
    scratch.write("app/runtime/conf/MoquiDevConf.xml", "<moqui-conf password=\"SECRET\"/>");
    scratch.write("app/runtime/conf/MyConf.xml", "<moqui-conf password=\"SECRET\"/>");
    for name in ["shop", "stock", "other"] {
        scratch.write(&format!("app/{ADDON}/{name}/component.xml"), "<component/>");
        scratch.write(&format!("app/{ADDON}/{name}/service/{name}.xml"), "main");
        commit(&scratch.0.join(format!("app/{ADDON}/{name}")));
    }
    let top = scratch.0.join("app");
    let loaded = |name: &str, dir: &str, depends: &[&str]| Loaded {
        name: name.into(),
        dir: top.join("runtime/components").join(dir),
        depends_on: depends.iter().map(|name| (*name).to_string()).collect(),
    };
    Checkout {
        loaded: vec![
            loaded("framework", "base/framework", &[]),
            loaded("webroot", "base/webroot", &[]),
            loaded("example", "dev/example", &[]),
            loaded("stock", "addon/stock", &[]),
            loaded("shop", "addon/shop", &["stock"]),
            loaded("other", "addon/other", &[]),
        ],
        top,
    }
}

fn text_of(tree: &TreeCopy) -> BTreeMap<String, String> {
    tree.entries()
        .keys()
        .map(|path| {
            (
                path.clone(),
                std::fs::read_to_string(tree.dir.join(path)).unwrap_or_default(),
            )
        })
        .collect()
}

/// A run's tree is what git lists of the framework and of the components asked for, with the built libraries: nothing that
/// git ignores, no `.git`, no untracked key, and the conf as it was committed.
#[test]
fn a_runs_tree_has_what_git_lists_and_never_a_secret() {
    let scratch = Scratch::new("tree");
    let checkout = checkout(&scratch);
    let mut tree = TreeCopy::new(scratch.0.join("run"), 1 << 20, "agent-run-disk-mb").unwrap();
    let made = fill(&mut tree, &git(), &checkout, Some("shop"), &[]).unwrap();
    let files = text_of(&tree);
    for here in [
        "moq",
        "untracked.txt",
        "runtime/components/dev/example/component.xml",
        "runtime/components/addon/shop/service/shop.xml",
        "runtime/components/addon/stock/service/stock.xml",
        "runtime/components/base/webroot/screen/webroot/libs/qvt/qvt.js",
        "runtime/components/base/webroot/screen/webroot/js/vault/moqui_vault.wasm",
    ] {
        assert!(files.contains_key(here), "{here}: {:?}", files.keys());
    }
    assert_eq!(files["runtime/conf/MoquiDevConf.xml"], "<moqui-conf/>");
    for (path, text) in &files {
        assert!(!text.contains("SECRET"), "{path}");
        assert!(!path.split('/').any(|part| part == ".git"), "{path}");
        assert!(!path.contains("addon/other"), "{path}");
    }
    assert_eq!(made.components, ["stock", "shop"]);
    for left_out in [
        "deploy.pem is not in",
        "runtime/conf/MyConf.xml is not in",
        "runtime/conf/MoquiDevConf.xml is as it was",
    ] {
        assert!(
            made.notes.iter().any(|note| note.starts_with(left_out)),
            "{:?}",
            made.notes
        );
    }
    // what is on the disk is what it says it put there
    assert_eq!(tree.changes().unwrap(), []);
    let dir = tree.dir.clone();
    drop(tree);
    assert!(!dir.exists());
}

/// The components of a run are those it needs when that is declared, else all that are loaded.
#[test]
fn a_run_has_every_component_unless_what_it_needs_is_declared() {
    let scratch = Scratch::new("needed");
    let checkout = checkout(&scratch);
    let needed = |asked: Option<&str>| {
        checkout
            .needed(asked)
            .map(|needed| needed.into_iter().collect::<Vec<_>>().join(" "))
    };
    assert_eq!(needed(Some("shop")).as_deref(), Some("framework shop stock webroot"));
    // a component of the framework's repository needs no repository beside it
    assert_eq!(needed(Some("example")).as_deref(), Some("example framework webroot"));
    assert_eq!(needed(Some("stock")), None, "it may need others and not say so");
    assert_eq!(needed(None), None);
    assert_eq!(needed(Some("gone")), None);
    let mut lacking = checkout.clone();
    lacking.loaded.retain(|component| component.name != "stock");
    assert_eq!(lacking.needed(Some("shop")), None, "what it declares is not loaded");
}

/// A session's worktree stands in for its repository alone: its files, its new ones, and none that it deleted; a worktree
/// of the framework leaves the add-ons, which are no part of it, as they are.
#[test]
fn a_sessions_worktree_is_in_the_tree_in_place_of_its_main_tree() {
    let scratch = Scratch::new("swap");
    let checkout = checkout(&scratch);
    let worktree = |main: &Path, name: &str| {
        let dir = scratch.0.join(name);
        git_in(main, &["worktree", "add", "-q", "-b", name, &dir.display().to_string()]);
        Swap {
            main: main.to_path_buf(),
            worktree: std::fs::canonicalize(dir).unwrap(),
        }
    };
    let stock = checkout.top.join(ADDON).join("stock");
    let swaps = [worktree(&stock, "wt-stock"), worktree(&checkout.top, "wt-top")];
    scratch.write("wt-stock/service/stock.xml", "session");
    scratch.write("wt-stock/service/new.xml", "new");
    scratch.write("wt-top/moq", "session");
    std::fs::remove_file(scratch.0.join("wt-top/runtime/components/dev/example/component.xml")).unwrap();
    let mut tree = TreeCopy::new(scratch.0.join("run"), 1 << 20, "agent-run-disk-mb").unwrap();
    let made = fill(&mut tree, &git(), &checkout, None, &swaps).unwrap();
    let files = text_of(&tree);
    assert_eq!(files["runtime/components/addon/stock/service/stock.xml"], "session");
    assert_eq!(files["runtime/components/addon/stock/service/new.xml"], "new");
    assert_eq!(files["runtime/components/addon/shop/service/shop.xml"], "main");
    assert_eq!(files["moq"], "session");
    assert!(!files.contains_key("untracked.txt"), "a file of the main tree alone");
    assert!(files.contains_key("runtime/components/base/webroot/screen/webroot/libs/qvt/qvt.js"));
    assert!(
        made.notes
            .iter()
            .any(|note| note.starts_with("example is not in the tree")),
        "{:?}",
        made.notes
    );
    let session = tree.hash();
    let mut main = TreeCopy::new(scratch.0.join("main"), 1 << 20, "agent-run-disk-mb").unwrap();
    fill(&mut main, &git(), &checkout, None, &[]).unwrap();
    let mut again = TreeCopy::new(scratch.0.join("again"), 1 << 20, "agent-run-disk-mb").unwrap();
    fill(&mut again, &git(), &checkout, None, &swaps).unwrap();
    assert_eq!(again.hash(), session, "the same tree, the same hash");
    assert_ne!(main.hash(), session);
}

/// A copy has the files listed and nothing else: no `.git` part, no path through a link out of the tree, a link as a link, no
/// directory; one over its size is refused.
#[test]
fn a_copy_follows_no_link_out_of_the_tree() {
    let scratch = Scratch::new("copy");
    for (path, text) in [
        ("site/a.txt", "a\n"),
        ("site/.git/config", "[core]\n"),
        ("site/sub/.git", "gitdir: x\n"),
        ("site/sub/b.txt", "b\n"),
        ("site/module/c.txt", "c\n"),
        ("outside/x", "outside\n"),
    ] {
        scratch.write(path, text);
    }
    let tree = scratch.0.join("site");
    std::os::unix::fs::symlink("/", tree.join("rootlink")).unwrap();
    std::os::unix::fs::symlink(scratch.0.join("outside"), tree.join("linkdir")).unwrap();
    let listed = [
        "a.txt",
        ".git/config",
        "sub/.git",
        "sub/b.txt",
        "rootlink",
        "linkdir/x",
        "module",
        "../a.txt",
        "",
    ];
    let mut copy = TreeCopy::new(scratch.0.join("copy"), 1024, "local-run-copy-mb").unwrap();
    copy.add(&tree, listed, "").unwrap();
    assert_eq!(copy.bytes(), 4);
    let names: Vec<&str> = copy.entries().keys().map(String::as_str).collect();
    assert_eq!(names, ["a.txt", "rootlink", "sub/b.txt"]);
    assert_eq!(copy.entries()["rootlink"], Entry::Link("/".into()));
    assert_eq!(copy.changes().unwrap(), []);
    let mut small = TreeCopy::new(scratch.0.join("small"), 2, "local-run-copy-mb").unwrap();
    let refused = small.add(&tree, listed, "").unwrap_err();
    assert!(refused.contains("local-run-copy-mb"), "{refused}");
}

/// What a run did is read from its folder against what the server put there: each kind of change, a link never followed, a
/// file written again with its own text no change; and only a plain file is read out.
#[test]
fn what_a_run_changed_is_found_with_no_link_followed() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let scratch = Scratch::new("changes");
    for name in ["same", "edited", "gone", "mode", "linked", "dir/in"] {
        scratch.write(&format!("site/{name}"), "text\n");
    }
    scratch.write("secret", "SECRET");
    let mut copy = TreeCopy::new(scratch.0.join("copy"), 1024, "agent-run-disk-mb").unwrap();
    copy.add(
        &scratch.0.join("site"),
        ["same", "edited", "gone", "mode", "linked", "dir/in"],
        "",
    )
    .unwrap();
    let at = |name: &str| copy.dir.join(name);
    std::fs::write(at("same"), "text\n").unwrap();
    std::fs::write(at("edited"), "other\n").unwrap();
    std::fs::remove_file(at("gone")).unwrap();
    std::fs::set_permissions(at("mode"), std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::remove_file(at("linked")).unwrap();
    symlink(scratch.0.join("secret"), at("linked")).unwrap();
    symlink(&scratch.0, at("folder")).unwrap();
    std::fs::write(at("new"), "12345").unwrap();
    std::fs::create_dir(at("shut")).unwrap();
    std::fs::set_permissions(at("shut"), std::fs::Permissions::from_mode(0o000)).unwrap();
    std::fs::write(at("runs-as"), "x").unwrap();
    std::fs::set_permissions(at("runs-as"), std::fs::Permissions::from_mode(0o4755)).unwrap();
    let found: Vec<(String, What)> = copy
        .changes()
        .unwrap()
        .into_iter()
        .map(|change| (change.path, change.what))
        .collect();
    let found: Vec<(&str, What)> = found.iter().map(|(path, what)| (path.as_str(), *what)).collect();
    assert_eq!(
        found,
        [
            ("edited", What::Modified),
            ("folder", What::Link),
            ("gone", What::Deleted),
            ("linked", What::Link),
            ("mode", What::Mode),
            ("new", What::Added),
            ("runs-as", What::Special),
            ("shut", What::Special),
        ]
    );
    assert_eq!(copy.read("edited", 100).unwrap(), b"other\n");
    for refused in ["linked", "folder/secret", "../secret", "dir", "shut/x", ".git/config"] {
        assert!(copy.read(refused, 100).is_err(), "{refused}");
    }
    assert!(copy.read("edited", 3).is_err(), "more than was asked for");
    // deleted all the same, with the folder it shut
    let dir = copy.dir.clone();
    drop(copy);
    assert!(!dir.exists());
    assert!(scratch.0.join("secret").exists());
}

/// A folder's size is what its files take on the disk, with no link followed, and empty files count.
#[test]
fn a_folders_size_counts_what_is_in_it() {
    let scratch = Scratch::new("size");
    scratch.write("run/a/big", &"x".repeat(100_000));
    for n in 0..20 {
        scratch.write(&format!("run/empty/{n}"), "");
    }
    scratch.write("huge", &"x".repeat(1_000_000));
    std::os::unix::fs::symlink(scratch.0.join("huge"), scratch.0.join("run/link")).unwrap();
    let run = scratch.0.join("run");
    let size = || folder_bytes(&run, u64::MAX, Instant::now() + Duration::from_secs(30));
    let Size::Bytes(bytes) = size() else {
        panic!("{:?}", size());
    };
    assert!((100_000 + 20 * 512..500_000).contains(&bytes), "{bytes}");
    // one that cannot be listed hides what is in it
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(run.join("empty"), std::fs::Permissions::from_mode(0o311)).unwrap();
    assert_eq!(size(), Size::Unknown);
    let dir = scratch.0.clone();
    drop(scratch);
    assert!(!dir.exists(), "with the folder that is shut");
}

/// Folders nested past what a path may say and what a function that calls itself has stack for are deleted.
#[test]
fn deeply_nested_folders_are_deleted() {
    // Without Linux's openat2, each visit reopens every ancestor. Cross the same path limit
    // with longer names and fewer levels so the walk completes before its deadline.
    nested_folders_are_deleted(if cfg!(target_os = "linux") { 5_000 } else { 256 });
}

/// As deep as a run makes them in a moment: a second on Linux, and far longer on some systems.
#[test]
#[ignore = "slow on some file systems: run it after a change of how a run's folder is walked"]
fn fifty_thousand_nested_folders_are_deleted() {
    nested_folders_are_deleted(50_000);
}

/// Folders nested `levels` deep take no stack and no more descriptors than one does: they are deleted, with the folders on
/// the way shut, and a tree that has them is neither measured nor looked through past where a path may lead.
fn nested_folders_are_deleted(levels: usize) {
    use rustix::fs::{fchmod, mkdirat, open, openat, Mode, OFlags};
    let scratch = Scratch::new(&format!("deep-{levels}"));
    let mut copy = TreeCopy::new(scratch.0.join("copy"), 1024, "agent-run-disk-mb").unwrap();
    copy.put("a.txt", b"a").unwrap();
    std::os::unix::fs::symlink(&scratch.0, copy.dir.join("out")).unwrap();
    scratch.write("kept.txt", "kept");
    let folder = OFlags::RDONLY | OFlags::DIRECTORY;
    let mut at = open(&copy.dir, folder, Mode::empty()).unwrap();
    let name = "d".repeat((super::folder::PATH_BYTES + 1).div_ceil(levels));
    for level in 0..levels {
        mkdirat(&at, name.as_str(), Mode::RWXU).unwrap();
        let below = openat(&at, name.as_str(), folder, Mode::empty()).unwrap();
        if (level + 1).is_multiple_of(1000) || level + 1 == levels {
            rustix::fs::symlinkat(&scratch.0, &below, "link").unwrap();
            fchmod(&at, Mode::empty()).unwrap();
        }
        at = below;
    }
    drop(at);
    let soon = || Instant::now() + Duration::from_secs(30);
    assert_eq!(folder_bytes(&copy.dir, u64::MAX, soon()), Size::Unknown);
    let changes = copy.changes().unwrap();
    assert!(
        changes.iter().any(|change| change.what == What::Special),
        "{}",
        changes.len()
    );
    let dir = copy.dir.clone();
    // on a thread's small stack, as the server's are
    std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(move || drop(copy))
        .unwrap()
        .join()
        .unwrap();
    assert!(!dir.exists());
    assert!(scratch.0.join("kept.txt").exists(), "nothing a link leads to");
    assert!(remove_folder(&dir), "one that is gone is gone");
}

/// A deletion ends while something goes on writing the folder, and the next one deletes what stayed.
#[test]
fn a_deletion_ends_while_something_writes_the_folder() {
    let scratch = Scratch::new("stays");
    for name in ["a/1", "a/b/2", "c/3"] {
        scratch.write(&format!("run/{name}"), "x");
    }
    let dir = scratch.0.join("run");
    let stop = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let mut n = 0u64;
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                let _ = std::fs::write(dir.join(format!("w{n}")), "x");
                n += 1;
            }
        });
        let began = Instant::now();
        let _ = crate::container_run::folder::remove_within(&dir, Duration::from_millis(300));
        assert!(began.elapsed() < Duration::from_secs(5));
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
    });
    assert!(!dir.join("a").exists() && !dir.join("c").exists());
    assert!(remove_folder(&dir));
}

/// The names that usually hold a secret.
#[test]
fn a_secrets_name_is_known() {
    for name in [
        "credentials",
        "credentials.prod.json",
        ".env",
        "a/.env.local",
        "id_rsa",
        "id_ecdsa.bak",
        ".netrc",
        ".pgpass",
        "b/.npmrc",
        "x.keystore",
        "k.ppk",
        "v.KDBX",
        "secrets.json",
        "credentials.toml",
        "tls/server.key",
        "id_ed25519_work",
        "keys/id_rsa-old",
        "credentials-prod.json",
        "aws_credentials",
        "client-secret.json",
        ".secrets.yml",
        ".env-prod",
        ".env_prod",
        "prod.env",
    ] {
        assert!(secret_name(name), "{name}");
    }
    for name in [
        "env.js",
        "keyboard.js",
        "netrc.md",
        "CredentialServices.xml",
        "credentials.spec.js",
        "secrets.rs",
        "id_rsa_test.js",
        "environment/a.js",
        ".environment",
        "id_ed25519_work.pub",
        "credentials-prod.md",
        "secretsanta.json",
        "grid_rsa.json",
    ] {
        assert!(!secret_name(name), "{name}");
    }
}

/// A process that is ending shuts its descriptors as one that hides them does, and only the second stops a run.
#[test]
fn a_process_that_is_ending_hides_nothing() {
    let ended = crate::container_run::folder::ended;
    assert!(ended("7 (moqui) R 1 7 7 0 -1 4194572 0 0"), "it gives back its memory");
    assert!(ended("7 (moqui) Z 1 7 7 0 -1 4194560 0 0") && ended("7 (moqui) X 1") && ended(""));
    assert!(!ended("7 (moqui) S 1 7 7 0 -1 4194560 0 0"));
    assert!(
        !ended("7 (a) Z 1 1 1 1 1 4 (b) S 1 7 7 0 -1 4194560 0"),
        "a name may hold anything"
    );
}

/// A process whose first thread ended is not over: another thread of it goes on writing a file it has taken out of its folder.
#[cfg(target_os = "linux")]
#[test]
fn a_file_that_another_thread_holds_is_found() {
    use std::io::{BufRead, BufReader};
    use std::os::unix::fs::MetadataExt;
    let scratch = Scratch::new("threads");
    // the call that ends one thread alone, by the machine's number of it
    let script = "import ctypes, os, platform, sys, threading, time\n\
        held = open(sys.argv[1], 'w'); os.unlink(sys.argv[1]); held.write('x' * 100000); held.flush()\n\
        threading.Thread(target=time.sleep, args=(60,)).start()\n\
        print('up', flush=True)\n\
        ctypes.CDLL(None).syscall(60 if platform.machine() == 'x86_64' else 93, 0)\n";
    let child = std::process::Command::new("python3")
        .args(["-c", script])
        .arg(scratch.0.join("held"))
        .stdout(std::process::Stdio::piped())
        .spawn();
    let Ok(mut child) = child else {
        eprintln!("a_file_that_another_thread_holds_is_found: no python3, not run");
        return;
    };
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let process = PathBuf::from(format!("/proc/{}", child.id()));
    let until = Instant::now() + Duration::from_secs(5);
    let first = || std::fs::read_to_string(process.join("stat")).unwrap_or_default();
    while !first().contains(") Z") && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(10));
    }
    let ended = crate::container_run::folder::ended(&first());
    let open = crate::container_run::folder::descriptors(&process).unwrap();
    let held = open
        .iter()
        .filter_map(|open| std::fs::metadata(open).ok())
        .any(|meta| meta.is_file() && meta.nlink() == 0 && meta.len() == 100_000);
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(ended, "its first thread did not end, so nothing is proven");
    assert!(held, "{open:?}");
}

/// The tree a run of a component's specs is told by leaves out the spec files of the other components, which it never runs: a
/// run counts after another component's spec changed, and not after a change of its own specs, of another component's library
/// or fixture, which a spec may load, or of anything else.
#[test]
fn a_spec_runs_tree_leaves_out_the_other_components_specs() {
    let hash = |files: &[(&str, &str)]| {
        let mut tree = TreeCopy::unwritten(1 << 20, "agent-run-disk-mb");
        for (path, text) in files {
            tree.put(path, text.as_bytes()).unwrap();
        }
        tree.spec_hash("runtime/components/dev/example")
    };
    let own = "runtime/components/dev/example/test/Mine.spec.js";
    let other = "runtime/components/base/tools/test/Theirs.spec.js";
    let client = "runtime/components/base/tools/test/client/Theirs.spec.js";
    let library = "runtime/components/base/tools/test/SomeLib.js";
    let code = "runtime/components/base/tools/screen/List.xml";
    let mark = "runtime/components/dev/example/hemp/review/Site.xml";
    let story = "runtime/components/dev/example/hemp/story/Site.xml";
    let all = |changed: &str| {
        let files: Vec<(&str, &str)> = [own, other, client, library, code, mark, story]
            .iter()
            .map(|path| (*path, if *path == changed { "b" } else { "a" }))
            .collect();
        hash(&files)
    };
    let first = all("");
    assert_eq!(all(other), first);
    assert_eq!(all(client), first);
    // a mark of a review, made or changed since, is no other tree
    assert_eq!(all(mark), first);
    assert_eq!(hash(&[(own, "a"), (library, "a"), (code, "a"), (story, "a")]), first);
    for changed in [own, library, code, story] {
        assert_ne!(all(changed), first, "{changed}");
    }
    let example = "runtime/components/dev/example";
    assert!(super::others_spec(other, example) && super::others_spec(client, example));
    assert!(!super::others_spec(own, example));
    assert!(!super::others_spec(library, example), "a library a spec may load");
    assert!(
        !super::others_spec("runtime/components/dev/example-two/x.spec.js", example),
        "not in its test folder"
    );
    assert!(super::others_spec(
        "runtime/components/dev/example-two/test/x.spec.js",
        example
    ));
    assert!(!super::others_spec("runtime/components/x.spec.js", example));
    assert!(!super::review_file("hemp/review/Site.xml"), "in no component");
    assert!(!super::others_spec(other, ""), "not known: all of it counts");
}

/// A page's look at the tree has the hash that a run's look has, also when it reads no file again, and another one after a
/// change that keeps a file's size and its time.
#[test]
fn a_tree_that_is_shown_has_the_hash_of_one_that_is_read() {
    let scratch = Scratch::new("tree-shown");
    let checkout = checkout(&scratch);
    let look = |copy: TreeCopy| {
        let mut copy = copy;
        fill(&mut copy, &git(), &checkout, Some("shop"), &[]).unwrap();
        copy.hash()
    };
    let read = || look(TreeCopy::unwritten(1 << 20, "limit"));
    let shown = || look(TreeCopy::unwritten(1 << 20, "limit").recalling());
    let first = read();
    assert_eq!((shown(), shown()), (first.clone(), first.clone()));
    let service = scratch.0.join(format!("app/{ADDON}/shop/service/shop.xml"));
    let then = std::fs::metadata(&service).unwrap().modified().unwrap();
    std::fs::write(&service, "MAIN").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&service)
        .unwrap()
        .set_modified(then)
        .unwrap();
    let changed = shown();
    assert_ne!(changed, first);
    assert_eq!(changed, read());
}
