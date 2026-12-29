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

//! Mirrors that keep only the last commits of each branch and tag (`GitRepository.fetchDepth`), or only some branches and
//! tags (`fetchRefPattern`), over a `file://` source: what they fetch, and that the git command line clones them over
//! protocol v0 and v2 and over a stateful conversation. Each is skipped when git is not installed.

use std::path::{Path, PathBuf};

use super::tests::*;
use moqui_core::entity::EntityValue;
use moqui_core::resource::malware::stand_in::StandIn;
use moqui_lib::object::{to_plain_string, Value};

pub(super) struct Mirror {
    fixture: Fixture,
    home: PathBuf,
    source: PathBuf,
    base: String,
    daemon: String,
}

impl Mirror {
    /// A source whose default branch is `master`, with five commits, the tag `v1` on the third and the branch `other`
    /// from the second, and the row of a mirror of it that names no branch.
    pub(super) fn new(name: &str, extra: &str) -> Self {
        let fixture = fixture_with(
            name,
            PathBuf::from("."),
            &format!(r#"{extra}<git-server webhook-private-network="true"/>"#),
        );
        let home = fixture.dir.join("home");
        let source = fixture.dir.join("source");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&source).unwrap();
        git_ok(&source, &home, &["init", "-b", "master"]);
        let base = http_server(fixture.context.factory());
        let daemon = daemon(fixture.context.factory(), READER);
        let mirror = Self {
            fixture,
            home,
            source,
            base,
            daemon,
        };
        mirror.commit(1);
        mirror.commit(2);
        mirror.git(&["branch", "other"]);
        mirror.commit(3);
        mirror.git(&["tag", "-a", "v1", "-m", "The first"]);
        mirror.commit(4);
        mirror.commit(5);
        mirror.git(&["checkout", "-q", "other"]);
        mirror.commit(20);
        mirror.git(&["checkout", "-q", "master"]);
        mirror.make_row();
        mirror
    }

    fn make_row(&self) {
        let _entered = self.fixture.context.enter();
        let _authz = self.fixture.context.disable_authz();
        let mut row = EntityValue::make(&self.fixture.entity, crate::GIT_REPOSITORY).unwrap();
        row.set("repositoryId", Value::string("mirror"));
        row.set("repositoryKind", Value::string("remote"));
        row.set("localPath", Value::string(self.path().to_string_lossy()));
        row.set("remoteUrl", Value::string(format!("file://{}", self.source.display())));
        row.create(&self.fixture.entity).unwrap();
    }

    pub(super) fn path(&self) -> PathBuf {
        self.fixture.dir.join("mirror.git")
    }

    fn git(&self, args: &[&str]) -> String {
        git_ok(&self.source, &self.home, args)
    }

    pub(super) fn commit(&self, number: usize) {
        write_file(&self.source, &format!("docs/{number}.txt"), &format!("page {number}\n"));
        self.git(&["add", "."]);
        self.git(&["commit", "-q", "-m", &format!("Commit {number}")]);
    }

    /// Set fields of the mirror's row, as a screen does.
    pub(super) fn set(&self, fields: &[(&str, Value)]) {
        let _entered = self.fixture.context.enter();
        let _authz = self.fixture.context.disable_authz();
        let mut row = self.row(crate::GIT_REPOSITORY);
        for (name, value) in fields {
            row.set(*name, value.clone());
        }
        row.update(&self.fixture.entity).unwrap();
    }

    fn row(&self, entity: &str) -> EntityValue {
        self.fixture
            .entity
            .find(entity)
            .unwrap()
            .eq("repositoryId", Value::string("mirror"))
            .one()
            .unwrap()
            .unwrap()
    }

    fn state(&self, field: &str) -> String {
        let _entered = self.fixture.context.enter();
        let _authz = self.fixture.context.disable_authz();
        self.row(crate::GIT_REPOSITORY_STATE)
            .get(field)
            .map(to_plain_string)
            .unwrap_or_default()
    }

    pub(super) fn fetch(&self) -> Result<Option<String>, String> {
        let _entered = self.fixture.context.enter();
        let _authz = self.fixture.context.disable_authz();
        let provider = crate::provider(self.fixture.context.factory()).unwrap();
        provider.fetch("mirror").map_err(|err| err.to_string())
    }

    /// The branches and tags of the mirror's own repository, which git finds whole.
    pub(super) fn refs(&self) -> Vec<String> {
        let path = self.path();
        git_ok(&path, &self.home, &["fsck", "--full", "--strict"]);
        git_ok(&path, &self.home, &["for-each-ref", "--format=%(refname)"])
            .lines()
            .map(str::to_string)
            .collect()
    }

    pub(super) fn packs(&self) -> Vec<PathBuf> {
        let mut packs: Vec<PathBuf> = std::fs::read_dir(self.path().join("objects/pack"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        packs.sort();
        packs
    }

    /// Clone the mirror each way a client may; `(commits of the default branch, commits of all, whether it is shallow)`,
    /// which every way agrees on.
    fn clones(&self, name: &str) -> (usize, usize, bool) {
        let http = url_with(&self.base, READER, "mirror");
        let ssh = format!("{}/mirror.git", self.daemon);
        let mut found = Vec::new();
        for (way, version, url) in [
            ("v0", "0", &http),
            ("v2", "2", &http),
            ("s0", "0", &ssh),
            ("s2", "2", &ssh),
        ] {
            let dir = self.fixture.dir.join(format!("clone-{name}-{way}"));
            let protocol = format!("protocol.version={version}");
            git_ok(
                &self.fixture.dir,
                &self.home,
                &["-c", &protocol, "clone", url, &dir.to_string_lossy()],
            );
            git_ok(&dir, &self.home, &["fsck", "--full", "--strict"]);
            found.push((
                count(&dir, &self.home, &["HEAD"]),
                count(&dir, &self.home, &["--all"]),
                dir.join(".git/shallow").is_file(),
            ));
        }
        assert!(found.iter().all(|one| *one == found[0]), "{name}: {found:?}");
        found[0]
    }
}

fn count(dir: &Path, home: &Path, of: &[&str]) -> usize {
    let mut args = vec!["rev-list", "--count"];
    args.extend(of);
    git_ok(dir, home, &args).trim().parse().unwrap()
}

fn text(value: &str) -> Value {
    Value::string(value)
}

/// One history of a mirror: made at depth 1, refreshed, made deeper, made whole, and cut again.
fn a_life_of(mirror: &Mirror) {
    mirror.set(&[("fetchDepth", Value::I64(1))]);
    mirror.fetch().unwrap().expect("a head");
    assert_eq!(mirror.refs(), ["refs/heads/master", "refs/heads/other", "refs/tags/v1"]);
    assert_eq!(mirror.state("fetchedDepth"), "1");
    // the row named no branch: the mirror's is the source's
    assert_eq!(mirror.state("remoteBranch"), "master");
    let head = std::fs::read_to_string(mirror.path().join("HEAD")).unwrap();
    assert_eq!(head.trim(), "ref: refs/heads/master");
    // one commit of each: master's, other's and the tag's
    assert_eq!(mirror.clones("one"), (1, 3, true));

    // nothing new: no pack, and the mirror is as it was
    let packs = mirror.packs();
    mirror.fetch().unwrap();
    assert_eq!(mirror.packs(), packs);

    // two more on master: still the last one of each, and a clone made before takes it up when it accepts a new cut
    mirror.commit(6);
    mirror.commit(7);
    mirror.fetch().unwrap();
    assert_eq!(mirror.clones("two"), (1, 3, true));
    let before = mirror.fixture.dir.join("clone-one-v2");
    git_ok(&before, &mirror.home, &["fetch", "--update-shallow", "origin"]);
    git_ok(
        &before,
        &mirror.home,
        &["checkout", "-q", "-B", "master", "origin/master"],
    );
    git_ok(&before, &mirror.home, &["fsck", "--full"]);
    assert!(before.join("docs/7.txt").is_file());

    // deeper: 7, 6, 5 of master; 20, 2, 1 of other; 3, 2, 1 of the tag
    mirror.set(&[("fetchDepth", Value::I64(3))]);
    mirror.fetch().unwrap();
    assert_eq!(mirror.state("fetchedDepth"), "3");
    assert_eq!(mirror.clones("three"), (3, 7, true));

    // whole, then cut once more
    mirror.set(&[("fetchDepth", Value::Null)]);
    mirror.fetch().unwrap();
    assert_eq!(mirror.state("fetchedDepth"), "0");
    assert!(!mirror.path().join("shallow").is_file());
    assert_eq!(mirror.clones("whole"), (7, 8, false));
    mirror.set(&[("fetchDepth", Value::I64(2))]);
    mirror.fetch().unwrap();
    // 7 and 6 of master, 20 and 2 of other, 3 and 2 of the tag
    assert_eq!(mirror.clones("cut"), (2, 5, true));
}

#[test]
fn a_mirror_with_a_depth_is_cloned_refreshed_deepened_and_made_whole() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    a_life_of(&Mirror::new("mirror-cut", ""));
}

#[test]
fn a_mirror_with_a_depth_is_the_same_when_its_files_are_checked_for_malware() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let scanner = StandIn::start().unwrap();
    a_life_of(&Mirror::new(
        "mirror-cut-scanned",
        &format!(
            r#"<resource-facade><malware-scan address="{}"/></resource-facade>"#,
            scanner.address()
        ),
    ));
}

#[test]
fn a_mirror_keeps_the_branches_and_tags_its_pattern_names() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let mirror = Mirror::new("mirror-pattern", "");
    // the source's default branch, whatever its name
    mirror.set(&[("fetchRefPattern", text("HEAD"))]);
    mirror.fetch().unwrap();
    assert_eq!(mirror.refs(), ["refs/heads/master"]);
    assert_eq!(mirror.clones("head"), (5, 5, false));
    // a wider one brings the rest, a narrower one drops what it no longer names
    mirror.set(&[("fetchRefPattern", text("master, refs/heads/oth*, refs/tags/v*"))]);
    mirror.fetch().unwrap();
    assert_eq!(mirror.refs(), ["refs/heads/master", "refs/heads/other", "refs/tags/v1"]);
    mirror.set(&[("fetchRefPattern", text("master,refs/tags/w*"))]);
    mirror.fetch().unwrap();
    assert_eq!(mirror.refs(), ["refs/heads/master"]);
    // a pattern that is none is the fetch's error, and nothing of the mirror changes
    mirror.set(&[("fetchRefPattern", text("master:main"))]);
    let err = mirror.fetch().unwrap_err();
    assert!(err.contains("gives a branch or tag another name"), "{err}");
    assert_eq!(mirror.refs(), ["refs/heads/master"]);
}

/// The first fetch of `HEAD` alone, for which gitoxide moves no ref: its pack is not kept from a garbage collection for good.
#[test]
fn a_mirror_of_the_default_branch_alone_leaves_no_keep_file() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let mirror = Mirror::new("mirror-head", "");
    mirror.set(&[("fetchRefPattern", text("HEAD")), ("fetchDepth", Value::I64(1))]);
    mirror.fetch().unwrap();
    assert_eq!(mirror.refs(), ["refs/heads/master"]);
    let files: Vec<String> = std::fs::read_dir(mirror.path().join("objects").join("pack"))
        .unwrap()
        .map(|file| file.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(files.iter().any(|name| name.ends_with(".pack")), "{files:?}");
    assert!(!files.iter().any(|name| name.ends_with(".keep")), "{files:?}");
}

#[test]
fn a_mirror_follows_the_default_branch_until_a_person_names_one() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let mirror = Mirror::new("mirror-follow", "");
    let head = || {
        std::fs::read_to_string(mirror.path().join("HEAD"))
            .unwrap()
            .trim()
            .to_string()
    };
    mirror.fetch().unwrap();
    assert_eq!(head(), "ref: refs/heads/master");
    // the source renames it
    mirror.git(&["branch", "-m", "master", "main"]);
    mirror.fetch().unwrap();
    assert_eq!(head(), "ref: refs/heads/main");
    assert_eq!(mirror.refs(), ["refs/heads/main", "refs/heads/other", "refs/tags/v1"]);
    // a person's choice stays
    {
        let _entered = mirror.fixture.context.enter();
        let _authz = mirror.fixture.context.disable_authz();
        let provider = crate::provider(mirror.fixture.context.factory()).unwrap();
        provider.set_default_branch("mirror", "other");
    }
    mirror.git(&["branch", "-m", "main", "trunk"]);
    mirror.fetch().unwrap();
    assert_eq!(head(), "ref: refs/heads/other");
}

/// A clone on the disk outlives its rows (a mirror set's directory with a new database): the row made for it again takes
/// it as it is, a whole one or one with a depth, and its first fetch brings only what is new.
#[test]
fn a_clone_whose_rows_are_gone_is_taken_up_by_a_new_row() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    for (name, depth, commits) in [("mirror-again", None, (5, 6)), ("mirror-again-cut", Some(2), (2, 5))] {
        let mirror = Mirror::new(name, "");
        let depth = depth.map_or(Value::Null, Value::I64);
        mirror.set(&[("fetchDepth", depth.clone())]);
        mirror.fetch().unwrap();
        let packs = mirror.packs();
        {
            let _entered = mirror.fixture.context.enter();
            let _authz = mirror.fixture.context.disable_authz();
            for entity in [crate::GIT_REPOSITORY_STATE, crate::GIT_REPOSITORY] {
                mirror.row(entity).delete(&mirror.fixture.entity).unwrap();
            }
        }
        mirror.make_row();
        mirror.set(&[("fetchDepth", depth)]);
        mirror.fetch().unwrap();
        let after = mirror.packs();
        assert!(packs.iter().all(|pack| after.contains(pack)), "{name}: {after:?}");
        assert_eq!(mirror.state("remoteBranch"), "master");
        let (head, all, _) = mirror.clones(name);
        assert_eq!((head, all), commits, "{name}");
    }
}
