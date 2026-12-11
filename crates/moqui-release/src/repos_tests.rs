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
use crate::testutil::{commit, init_repo, scratch, sh_git};

#[test]
fn the_repositories_are_found_as_moq_git_finds_them_and_their_tags_are_read() {
    let root = scratch("repos");
    init_repo(&root);
    commit(&root, "A <a@example.com>", "first", &[("README.md", "x")]);
    let addon = root.join("runtime/components/addon/mr-thing");
    init_repo(&addon);
    commit(
        &addon,
        "A <a@example.com>",
        "first",
        &[("component.xml", "<component/>")],
    );
    sh_git(&addon, &["tag", "v1.2.0"]);
    sh_git(&addon, &["tag", "v1.10.0"]);
    sh_git(&addon, &["tag", "vnext"]);
    commit(&addon, "A <a@example.com>", "second", &[]);
    // a directory that is not a repository of its own is part of the root's
    std::fs::create_dir_all(root.join("runtime/components/base/framework")).unwrap();
    let helper = root.join("helpers/gpl");
    init_repo(&helper);
    commit(&helper, "A <a@example.com>", "first", &[]);

    let repos = discover(&root);
    let rels: Vec<&str> = repos.iter().map(|r| r.rel.as_str()).collect();
    assert_eq!(rels, [".", "helpers/gpl", "runtime/components/addon/mr-thing"]);
    assert_eq!(repos[2].name, "mr-thing");

    let st = state(&addon).unwrap();
    assert_eq!(st.last_tag.as_deref(), Some("v1.10.0"), "semver order, not text order");
    assert_eq!(st.since_tag, 1);
    assert!(st.clean());
    assert_eq!(st.branch.as_deref(), Some("master"));
    assert_eq!(st.default_branch.as_deref(), Some("master"));
    assert!(tag_exists(&addon, "v1.2.0"));
    assert!(!tag_exists(&addon, "v9.0.0"));
    assert_eq!(commits_since(&addon, st.last_tag.as_deref(), 10).len(), 1);

    std::fs::write(addon.join("new.txt"), "x").unwrap();
    assert_eq!(state(&addon).unwrap().changes, ["?? new.txt"]);
}
