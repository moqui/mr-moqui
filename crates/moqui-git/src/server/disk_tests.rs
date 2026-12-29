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

//! What a repository on the disk is given is forced onto the disk, and in the order that a power cut leaves no ref at what
//! is not there ([`crate::durable`]): a push, a write, a mirror's fetch, gc and a fork. Each is skipped when git is not
//! installed.

use std::path::{Path, PathBuf};

use super::shallow_tests::Mirror;
use super::tests::*;
use crate::durable::tests::{Watch, What};
use moqui_core::resource::malware::stand_in::StandIn;

type Seen = [(What, PathBuf)];

fn at(seen: &Seen, what: What, matches: impl Fn(&str) -> bool) -> Option<usize> {
    seen.iter()
        .position(|(found, path)| *found == what && matches(&path.to_string_lossy().replace('\\', "/")))
}

/// The bytes of `files`, by the end of their names, were forced before `then`, and so was the directory they are in.
fn forced_before(seen: &Seen, files: &[&str], dir: &str, then: usize) {
    let before = &seen[..then];
    for file in files {
        assert!(
            at(before, What::File, |path| path.ends_with(file)).is_some(),
            "{file}: {seen:#?}"
        );
    }
    assert!(
        at(before, What::Names, |path| path.ends_with(dir)).is_some(),
        "{dir}: {seen:#?}"
    );
}

/// The first time refs moved, with what the ref `name` is to hold forced before it and its name after.
fn ref_forced(seen: &Seen, name: &str) -> usize {
    let moved = at(seen, What::Refs, |_| true).unwrap_or_else(|| panic!("no ref moved: {seen:#?}"));
    let lock = format!("{name}.lock");
    assert!(
        at(&seen[..moved], What::File, |path| path.ends_with(&lock)).is_some(),
        "{name}: {seen:#?}"
    );
    let dir = Path::new(name).parent().unwrap().to_string_lossy().into_owned();
    assert!(
        at(&seen[moved..], What::Names, |path| path.ends_with(&dir)).is_some(),
        "{name}: {seen:#?}"
    );
    moved
}

#[test]
fn a_push_a_write_a_gc_and_a_fork_are_on_the_disk_in_order() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let fixture = fixture("disk-push");
    define(&fixture, "disk", "local");
    let path = fixture.dir.join("disk.git");
    let watch = Watch::of(&path);
    let base = http_server(fixture.context.factory());
    let home = fixture.dir.join("home-disk");
    std::fs::create_dir_all(&home).unwrap();
    let work = fixture.dir.join("work-disk");
    let url = url_with(&base, WRITER, "disk");
    git_ok(&fixture.dir, &home, &["clone", &url, &work.to_string_lossy()]);

    // the repository itself: its HEAD, and its directory in the one above
    let made = watch.seen();
    assert!(
        at(&made, What::File, |path| path.ends_with("/HEAD.moqui-new")).is_some(),
        "{made:#?}"
    );
    assert!(
        at(&made, What::File, |path| path.ends_with("/config")).is_some(),
        "{made:#?}"
    );

    // a push: the pack and its index, then the ref
    for round in 0..2 {
        write_file(&work, &format!("notes/{round}.md"), &format!("note {round}\n"));
        git_ok(&work, &home, &["add", "."]);
        git_ok(&work, &home, &["commit", "-m", &format!("Note {round}")]);
        git_ok(&work, &home, &["push", "origin", "main"]);
        let seen = watch.seen();
        let moved = ref_forced(&seen, "refs/heads/main");
        forced_before(&seen, &[".pack", ".idx"], "objects/pack", moved);
    }

    // a branch deleted, whose name must not come back
    git_ok(&work, &home, &["push", "origin", "main:gone"]);
    watch.seen();
    git_ok(&work, &home, &["push", "origin", "--delete", "gone"]);
    let seen = watch.seen();
    let moved = at(&seen, What::Refs, |_| true).unwrap();
    assert!(
        at(&seen[moved..], What::Names, |path| path.ends_with("refs/heads")).is_some(),
        "{seen:#?}"
    );

    // a write through Moqui: the loose objects of the blob, its trees and the commit, then the ref
    {
        let _entered = fixture.context.enter();
        fixture
            .context
            .factory()
            .resource()
            .write_bytes("git://disk/web/page.md", b"from the web\n")
            .unwrap();
    }
    let seen = watch.seen();
    let moved = ref_forced(&seen, "refs/heads/main");
    let loose = seen[..moved]
        .iter()
        .filter(|(what, path)| *what == What::File && path.starts_with(path_of_objects(&fixture.dir)))
        .count();
    assert_eq!(loose, 4, "a blob, two trees and a commit: {seen:#?}");

    // gc: the new pack before the packs and objects it takes the place of are deleted
    settled(&fixture);
    let provider = crate::provider(fixture.context.factory()).unwrap();
    let options = crate::gc::GcOptions::from_conf(false, std::time::Duration::from_secs(120));
    {
        let _entered = fixture.context.enter();
        let outcome = provider.gc(Some("disk"), &options).unwrap();
        assert!(outcome[0].1.as_ref().unwrap().repacked > 0);
    }
    let seen = watch.seen();
    let removed = at(&seen, What::Removed, |path| path.ends_with(".idx")).expect("gc deletes the packs");
    forced_before(&seen, &[".pack", ".idx"], "objects/pack", removed);

    // a fork: where its objects are, before its refs
    let fork = fixture.dir.join("fork.git");
    let forked = Watch::of(&fork);
    {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        provider
            .fork("disk", "fork", None, Some(&fork.to_string_lossy()))
            .unwrap();
    }
    let seen = forked.seen();
    let moved = ref_forced(&seen, "refs/heads/main");
    forced_before(&seen, &["info/alternates.moqui-new"], "objects/info", moved);
}

fn path_of_objects(dir: &Path) -> PathBuf {
    dir.join("disk.git").join("objects")
}

/// A mirror's fetch, straight to the mirror and by way of a scan: the pack, its index and where the history was cut, then
/// the refs.
#[test]
fn a_fetch_is_on_the_disk_before_its_refs() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let scanner = StandIn::start().unwrap();
    for (name, extra) in [
        ("disk-fetch", String::new()),
        (
            "disk-scan",
            format!(
                r#"<resource-facade><malware-scan address="{}"/></resource-facade>"#,
                scanner.address()
            ),
        ),
    ] {
        let mirror = Mirror::new(name, &extra);
        mirror.set(&[("fetchDepth", moqui_lib::object::Value::I64(2))]);
        let watch = Watch::of(&mirror.path());
        for round in 0..2 {
            mirror.fetch().unwrap();
            let seen = watch.seen();
            let moved = ref_forced(&seen, "refs/heads/master");
            forced_before(&seen, &[".pack", ".idx", "/shallow"], "objects/pack", moved);
            mirror.commit(30 + round);
        }
        mirror.refs();
    }
}

/// What a power cut leaves of a pack that was not forced: its name with its end gone, or with zeros in it.
#[test]
fn a_fetch_removes_a_pack_that_is_not_whole() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let mirror = Mirror::new("disk-broken", "");
    mirror.fetch().unwrap();
    let whole = mirror.packs();
    let pack = whole.iter().find(|path| path.extension().unwrap() == "pack").unwrap();
    let (bytes, index) = (
        std::fs::read(pack).unwrap(),
        std::fs::read(pack.with_extension("idx")).unwrap(),
    );
    let zeros = |length: usize| vec![0u8; length];
    let half_zero = [&bytes[..bytes.len() / 2], &zeros(bytes.len() - bytes.len() / 2)[..]].concat();
    for (number, (pack, index)) in [
        (Some(bytes[..bytes.len() - 7].to_vec()), index.clone()),
        (Some(half_zero), index.clone()),
        (Some(zeros(bytes.len())), zeros(index.len())),
        (Some(Vec::new()), Vec::new()),
        (None, index.clone()),
    ]
    .into_iter()
    .enumerate()
    {
        let to = whole[0].with_file_name(format!("pack-{number:040}.pack"));
        std::fs::write(to.with_extension("idx"), index).unwrap();
        if let Some(pack) = pack {
            std::fs::write(&to, pack).unwrap();
        }
    }
    // and a ref of the fetch's own, at an object that never came
    let own = mirror.path().join("refs/moqui-incoming/heads/master");
    std::fs::create_dir_all(own.parent().unwrap()).unwrap();
    std::fs::write(&own, "1234567890123456789012345678901234567890\n").unwrap();
    mirror.commit(40);
    mirror.fetch().unwrap();
    assert!(!own.exists());
    let left = mirror.packs();
    assert!(whole.iter().all(|path| left.contains(path)), "{left:?}");
    assert!(
        !left.iter().any(|path| path.to_string_lossy().contains("pack-00000000")),
        "{left:?}"
    );
    assert_eq!(left.len(), whole.len() + 2, "the new commit's pack: {left:?}");
    mirror.refs();
}

/// Many refs at once are one transaction, forced once, and each is its own when one of them cannot be made.
#[cfg(target_os = "linux")]
#[test]
fn many_refs_are_forced_at_once_and_a_stale_one_stops_no_other() {
    use crate::store::{GitStore as _, RefEdit, RefOutcome};
    let fixture = fixture("disk-many");
    let path = fixture.dir.join("many.git");
    let store = crate::fs::FsStore::init(&path, "main").unwrap();
    let tip = store.write(gix::objs::Kind::Blob, b"a").unwrap();
    let edits = |group: &str| -> Vec<RefEdit> {
        (0..40)
            .map(|number| RefEdit {
                name: format!("refs/tags/{group}/{number}"),
                expected: None,
                new: Some(tip),
            })
            .collect()
    };
    let watch = Watch::of(&path);
    let outcomes = store.update_refs(&edits("a"), false).unwrap();
    assert!(outcomes.iter().all(|outcome| *outcome == RefOutcome::Updated));
    let seen = watch.seen();
    let count = |what: What| seen.iter().filter(|(found, _)| *found == what).count();
    assert_eq!((count(What::Refs), count(What::All)), (1, 1), "{seen:#?}");

    let mut mixed = edits("b");
    mixed[7].expected = Some(tip);
    let outcomes = store.update_refs(&mixed, false).unwrap();
    for (number, outcome) in outcomes.iter().enumerate() {
        let expected = if number == 7 {
            RefOutcome::Stale
        } else {
            RefOutcome::Updated
        };
        assert_eq!(*outcome, expected, "{number}");
    }
    assert_eq!(store.list_refs("refs/tags/b/").unwrap().len(), 39);
}
