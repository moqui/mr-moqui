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

//! The tests of a hardened git read (git_read.rs).

use super::*;

/// `git args` in `dir`, kept from the desktop's config, as it is or as a read.
#[cfg(unix)]
fn git_in(dir: &Path, args: &[&str], hardened: bool) -> Result<std::process::Output> {
    let mut command = Command::new("git");
    command
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("HOME", dir)
        .env_remove("XDG_CONFIG_HOME");
    if hardened {
        isolate(&mut command, dir, args)?;
    } else {
        command.args(args).current_dir(dir);
    }
    command.output()
}

#[test]
fn a_read_refuses_every_transport_by_name() {
    let args = read_config();
    assert!(args.contains(&"protocol.allow=never".to_string()));
    assert!(args.contains(&"protocol.ext.allow=never".to_string()));
    assert!(args.contains(&"core.fsmonitor=false".to_string()));
    assert!(args.chunks(2).all(|pair| pair[0] == "-c"), "{args:?}");
}

/// A partial clone whose committed blob is missing, its promisor remote an `ext::` command that touches a marker: a
/// plain `git show` of the blob runs it, a hardened one does not.
#[cfg(unix)]
#[test]
fn a_read_never_fetches_from_a_planted_promisor_remote() {
    let base = std::env::temp_dir().join(format!("moqui-git-read-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let marker = base.join("RAN");
    let git = |args: &[&str], hardened: bool| git_in(&base, args, hardened);
    let Ok(init) = git(&["init", "-q"], false) else {
        let _ = std::fs::remove_dir_all(&base);
        return; // no git here
    };
    assert!(init.status.success());
    std::fs::write(base.join("f.xml"), "<a/>\n").unwrap();
    assert!(git(&["add", "f.xml"], false).unwrap().status.success());
    assert!(git(&["commit", "-q", "-m", "base"], false).unwrap().status.success());
    let blob = String::from_utf8(git(&["rev-parse", "HEAD:f.xml"], false).unwrap().stdout).unwrap();
    let blob = blob.trim();
    std::fs::remove_file(base.join(".git/objects").join(&blob[..2]).join(&blob[2..])).unwrap();
    let url = format!("ext::sh -c touch% {}% >&2", marker.display());
    for (key, value) in [
        ("core.repositoryformatversion", "1"),
        ("extensions.partialClone", "origin"),
        ("remote.origin.url", url.as_str()),
        ("remote.origin.promisor", "true"),
        ("remote.origin.partialclonefilter", "blob:none"),
        ("protocol.ext.allow", "always"),
    ] {
        assert!(git(&["config", key, value], false).unwrap().status.success(), "{key}");
    }
    let hardened = git(&["show", "HEAD:./f.xml"], true).unwrap();
    assert!(!hardened.status.success());
    assert!(!marker.exists(), "a hardened read ran the promisor's command");
    // the plant is real: an ordinary read runs it
    let _ = git(&["show", "HEAD:./f.xml"], false);
    let planted = marker.exists();
    let _ = std::fs::remove_dir_all(&base);
    assert!(
        planted,
        "an ordinary read did not run the planted command, so the test proves nothing"
    );
}

/// The programs that a config names and the tree's own `.gitattributes` chooses: each leaves a mark when an ordinary command
/// runs it, and none does when a read runs. The read's answer is of the files as they lie there.
#[cfg(unix)]
#[test]
fn a_read_runs_no_program_that_the_tree_chooses() {
    let base = std::env::temp_dir().join(format!("moqui-git-programs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let git = |args: &[&str], hardened: bool| git_in(&base, args, hardened).unwrap();
    if git_in(&base, &["init", "-q", "-b", "main"], false).is_err() {
        return; // no git here
    }
    let write = |name: &str, text: &str| std::fs::write(base.join(name), text).unwrap();
    // each a script of the tree, as a formatter is; the first is of a name that `-c` would split
    for name in ["clean", "process", "textconv", "external", "driver", "gpg"] {
        write(
            &format!("{name}.sh"),
            &format!("touch {name}.ran\nif [ -n \"$1\" ]; then cat \"$1\"; else cat; fi\n"),
        );
    }
    write(".gitignore", "*.ran\n");
    for name in ["a.one", "b.two", "c.three", "d.four"] {
        write(name, "base\n");
    }
    git(&["add", "."], false);
    git(&["commit", "-q", "-m", "base"], false);
    git(&["branch", "other"], false);
    for (key, value) in [
        ("filter.a=b.clean", "sh clean.sh"),
        ("filter.a=b.required", "true"),
        ("filter.slow.process", "sh process.sh"),
        ("diff.text.textconv", "sh textconv.sh"),
        ("diff.outside.command", "sh external.sh"),
        ("merge.ours.driver", "sh driver.sh %A"),
        ("log.showSignature", "true"),
    ] {
        assert!(git(&["config", key, value], false).status.success(), "{key}");
    }
    write(
        ".git/info/attributes",
        "*.one filter=a=b\n*.two filter=slow\n*.three diff=text\n*.four diff=outside merge=ours\n",
    );
    for name in ["a.one", "b.two", "c.three", "d.four"] {
        write(name, "mine\n");
    }
    let ran = || -> Vec<String> {
        let mut ran: Vec<String> = std::fs::read_dir(&base)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".ran"))
            .collect();
        ran.sort();
        for name in &ran {
            std::fs::remove_file(base.join(name)).unwrap();
        }
        ran
    };
    let commands: [(&[&str], &[&str]); 6] = [
        (&["status", "--porcelain"], &["clean.ran", "process.ran"]),
        (&["diff"], &["clean.ran", "external.ran", "process.ran", "textconv.ran"]),
        (&["diff", "--stat", "HEAD"], &["clean.ran", "process.ran"]),
        (&["blame", "a.one"], &["clean.ran"]),
        (&["blame", "c.three"], &["textconv.ran"]),
        (&["show", "HEAD"], &["textconv.ran"]),
    ];
    for (args, _) in commands {
        let out = git(args, true);
        assert!(out.status.success(), "{args:?}: {out:?}");
        assert_eq!(ran(), Vec::<String>::new(), "{args:?}");
        let text = String::from_utf8(out.stdout).unwrap();
        match args[0] {
            "status" => assert_eq!(text, " M a.one\n M b.two\n M c.three\n M d.four\n"),
            "diff" if args.len() == 1 => assert_eq!(text.matches("\n+mine\n").count(), 4, "{text}"),
            _ => {}
        }
    }
    // the plants are real
    let mut planted: Vec<String> = Vec::new();
    for (args, expected) in commands {
        git(args, false);
        let ran = ran();
        planted.extend(
            expected
                .iter()
                .filter(|name| !ran.iter().any(|one| one == *name))
                .map(|name| format!("{args:?} {name}")),
        );
        std::fs::write(base.join("b.two"), "mine\n").unwrap();
    }
    // a merge worked out with no working tree runs the driver of the attributes
    git(&["commit", "-q", "-m", "mine", "d.four"], false);
    git(&["stash", "-q"], false);
    git(&["switch", "-q", "other"], false);
    write("d.four", "theirs\n");
    git(&["commit", "-q", "-m", "theirs", "d.four"], false);
    ran();
    let merge = ["merge-tree", "--write-tree", "main", "other"];
    let out = git(&merge, true);
    let merged = ran();
    git(&merge, false);
    let driver = ran();
    let _ = std::fs::remove_dir_all(&base);
    assert_eq!(
        planted,
        Vec::<String>::new(),
        "not run by an ordinary command, so nothing is proven"
    );
    assert_eq!(
        (out.status.code(), merged),
        (Some(1), Vec::new()),
        "a conflict: {out:?}"
    );
    assert_eq!(driver, ["driver.ran"]);
}

/// Git LFS's own commands stay, so a repository that has it reads as before; not another program of its name, nor one that
/// git would find in the tree.
#[cfg(unix)]
#[test]
fn only_git_lfs_itself_is_still_run() {
    let base = std::env::temp_dir().join(format!("moqui-git-lfs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    for folder in ["tree/.git", "tree/bin", "tree/sub", "outside"] {
        std::fs::create_dir_all(base.join(folder)).unwrap();
    }
    std::fs::write(base.join("outside/git-lfs"), "").unwrap();
    let found = |folders: &[&str]| {
        let path = folders.iter().map(|folder| {
            if folder.starts_with('.') {
                PathBuf::from(folder)
            } else {
                base.join(folder)
            }
        });
        outside(path, &base.join("tree/sub"))
    };
    assert!(found(&["none", "tree/bin", "outside"]));
    assert!(!found(&["none"]), "not there");
    assert!(!found(&[".", "outside"]), "relative to the tree");
    std::os::unix::fs::symlink(base.join("outside/git-lfs"), base.join("tree/bin/git-lfs")).unwrap();
    assert!(!found(&["tree/bin", "outside"]));
    std::os::unix::fs::symlink(base.join("tree"), base.join("link")).unwrap();
    assert!(!found(&["link/bin"]));
    let dir = base.join("tree");
    for (key, value) in [
        ("filter.lfs.clean", "git-lfs clean -- %f; sh x.sh"),
        ("filter.lfs.clean", "./git-lfs clean -- %f"),
        ("filter.other.clean", "git-lfs clean -- %f"),
    ] {
        assert!(!is_lfs(key, value, &dir), "{key}={value}");
    }
    let _ = std::fs::remove_dir_all(&base);
}
