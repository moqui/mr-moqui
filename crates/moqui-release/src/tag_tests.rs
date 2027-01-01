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
use crate::testutil::{commit, sh_git};
use crate::versions::tests::fixture_tree;

fn with_remote(repo: &Path, remotes: &Path, name: &str) {
    let bare = remotes.join(format!("{name}.git"));
    std::fs::create_dir_all(&bare).unwrap();
    sh_git(&bare, &["init", "-q", "--bare", "-b", "master"]);
    sh_git(repo, &["remote", "add", "origin", &bare.to_string_lossy()]);
    sh_git(repo, &["push", "-q", "-u", "origin", "master"]);
}

fn remote_refs(repo: &Path) -> String {
    sh_git(repo, &["ls-remote", "origin", "refs/tags/*", "refs/heads/release*"])
}

#[test]
fn a_release_is_tagged_only_when_every_repository_is_ready_and_pushed_only_when_asked() {
    let root = fixture_tree("tag");
    let remotes = root
        .parent()
        .unwrap()
        .join(format!("{}-remotes", root.file_name().unwrap().to_string_lossy()));
    let thing = root.join("runtime/components/addon/mr-thing");
    let other = root.join("runtime/components/addon/mr-other");
    with_remote(&root, &remotes, "root");
    with_remote(&thing, &remotes, "mr-thing");
    with_remote(&other, &remotes, "mr-other");
    let opts = |push| Options {
        version: None,
        push,
        sign: false,
    };

    // addons.xml has no version for mr-thing yet
    let err = run(&root, &opts(false)).unwrap_err();
    assert!(err.contains("version check addons.xml mr-thing"), "{err}");

    // set it: the root is then dirty, then ahead of its upstream
    let changes = crate::set_version::plan(&root, "0.1.0", &[]).unwrap();
    crate::set_version::apply(&root, &changes).unwrap();
    let err = run(&root, &opts(false)).unwrap_err();
    assert!(err.contains(".: 1 uncommitted changes"), "{err}");
    commit(
        &root,
        "A <a@example.com>",
        "versions",
        &[("addons.xml", &std::fs::read_to_string(root.join("addons.xml")).unwrap())],
    );
    let err = run(&root, &opts(false)).unwrap_err();
    assert!(err.contains(".: 1 commits not pushed"), "{err}");
    assert!(!err.contains("version check"), "{err}");
    assert_eq!(sh_git(&root, &["tag", "-l"]), "", "a refusal tags nothing");
    sh_git(&root, &["push", "-q"]);

    let out = run(&root, &opts(false)).unwrap();
    assert!(out.contains("Tagged v0.1.0 and branched release0.1 in:"), "{out}");
    assert!(out.contains("Not pushed."), "{out}");
    for repo in [&root, &thing, &other] {
        assert_eq!(sh_git(repo, &["tag", "-l"]), "v0.1.0\n");
        assert_eq!(sh_git(repo, &["branch", "--list", "release0.1"]).trim(), "release0.1");
        assert_eq!(remote_refs(repo), "", "nothing pushed without --push");
    }
    let message = sh_git(&other, &["tag", "-l", "--format=%(contents)", "v0.1.0"]);
    assert!(
        message.starts_with("mr-other 0.1.0\n\nFirst.\n\n### Fixes\n\nOne."),
        "{message}"
    );

    let err = run(&root, &opts(true)).unwrap_err();
    assert!(
        err.contains("v0.1.0 exists already") && err.contains("the branch release0.1 exists already"),
        "{err}"
    );

    for repo in [&root, &thing, &other] {
        sh_git(repo, &["tag", "-d", "v0.1.0"]);
        sh_git(repo, &["branch", "-D", "release0.1"]);
    }
    let out = run(&root, &opts(true)).unwrap();
    assert!(
        out.contains("Pushed refs/tags/v0.1.0 refs/heads/release0.1 in runtime/components/addon/mr-thing"),
        "{out}"
    );
    for repo in [&root, &thing, &other] {
        let refs = remote_refs(repo);
        assert!(
            refs.contains("refs/tags/v0.1.0") && refs.contains("refs/heads/release0.1"),
            "{refs}"
        );
    }
}

#[test]
fn the_git_heads_version_is_not_tagged() {
    let root = fixture_tree("tag-head");
    let opts = Options {
        version: Some("0.1.0-head".to_string()),
        push: false,
        sign: false,
    };
    let err = run(&root, &opts).unwrap_err();
    assert!(err.contains("0.1.0-head is the git head's version"), "{err}");
    assert_eq!(sh_git(&root, &["tag", "-l"]), "");
}

#[test]
fn only_a_major_or_minor_release_gets_a_branch() {
    let v = |s| semver::Version::parse(s).unwrap();
    assert_eq!(release_branch(&v("2.1.0")).as_deref(), Some("release2.1"));
    assert_eq!(release_branch(&v("2.1.1")), None);
    assert_eq!(release_branch(&v("3.0.0-rc.1")), None);
}
