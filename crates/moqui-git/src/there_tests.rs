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

//! Repositories whose disk is not there: nothing is made in their place and nothing of them is collected, and all is as it
//! was once the disk is back.

use std::path::PathBuf;
use std::time::Duration;

use super::*;
use crate::gc::GcOptions;
use crate::server::tests::{
    define, fixture, git_available, git_in, git_ok, http_server, url_with, write_file, Fixture, WRITER,
};
use moqui_core::resource::blob::{blob_id, BlobStore};

fn directory(fixture: &Fixture, id: &str) -> PathBuf {
    fixture.dir.join(format!("{id}.git"))
}

/// The repository `id` with a commit, and with two large files that no commit names, uploaded a month ago: one on the disk
/// and one in the database.
fn filled(fixture: &Fixture, id: &str) -> [String; 2] {
    define(fixture, id, "local");
    let provider = crate::provider(fixture.context.factory()).unwrap();
    let resources = fixture.context.factory().resource();
    resources
        .write_bytes(&format!("git://{id}/readme.md"), b"# A repository\n")
        .unwrap();
    let definition = provider.definition(id).unwrap();
    let mut content = format!("a film of {id}").into_bytes();
    let on_disk = blob_id(&content);
    let arrived = provider
        .lfs_to_file(&definition, &mut &content[..], None, content.len() as u64)
        .unwrap();
    provider
        .link_lfs(&definition, crate::lfs_store::Incoming::Disk(arrived))
        .unwrap();
    content.push(b'!');
    let info = BlobStore::new(fixture.entity.clone()).put_bytes(&content).unwrap();
    let in_database = info.id.clone();
    provider
        .link_lfs(&definition, crate::lfs_store::Incoming::Database(info))
        .unwrap();
    let old = jiff::Timestamp::now().as_millisecond() - 30 * 24 * 60 * 60 * 1000;
    for oid in [&on_disk, &in_database] {
        let mut row = provider.lfs_row(id, oid).unwrap().unwrap();
        row.set(
            "uploadedDate",
            moqui_lib::object::basic_convert(&Value::I64(old), "Timestamp").value,
        );
        row.update(&fixture.entity).unwrap();
    }
    let file = directory(fixture, id).join(format!("lfs/objects/{}/{}/{on_disk}", &on_disk[..2], &on_disk[2..4]));
    let then = std::time::SystemTime::now() - Duration::from_secs(30 * 24 * 60 * 60);
    std::fs::File::options()
        .write(true)
        .open(file)
        .unwrap()
        .set_modified(then)
        .unwrap();
    [on_disk, in_database]
}

/// What a collection of all repositories says of `id`, on a server that was started just now.
fn collected(fixture: &Fixture, id: &str) -> Result<crate::gc::GcReport, Error> {
    let provider = crate::provider(fixture.context.factory()).unwrap();
    provider.refresh(id);
    let options = GcOptions::from_conf(false, Duration::from_secs(120));
    let mut outcomes = provider.gc(None, &options).unwrap();
    let at = outcomes.iter().position(|(found, _)| found == id).unwrap();
    outcomes.remove(at).1
}

#[test]
fn a_repository_whose_disk_is_not_there_keeps_all_that_is_recorded() {
    let fixture = fixture("there-one");
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    let oids = filled(&fixture, "art");
    let provider = crate::provider(fixture.context.factory()).unwrap();
    let resources = fixture.context.factory().resource();
    let (path, aside) = (directory(&fixture, "art"), fixture.dir.join("aside"));
    let kept = || {
        for oid in &oids {
            assert!(provider.lfs_row("art", oid).unwrap().is_some(), "{oid}");
        }
    };
    std::fs::rename(&path, &aside).unwrap();
    // the folder is missing, then there and empty, as a mount point is
    for empty in [false, true] {
        if empty {
            std::fs::create_dir(&path).unwrap();
        }
        let err = collected(&fixture, "art").unwrap_err();
        assert!(err.message().contains("may not be mounted"), "{}", err.message());
        assert!(resources.stat("git://art/readme.md").is_err());
        assert!(provider.init("art").is_err());
        assert!(!is_made(&path));
        kept();
    }
    // an empty repository in its place says nothing of what is needed
    FsStore::init(&path, "main").unwrap();
    assert!(collected(&fixture, "art").is_err());
    kept();

    std::fs::remove_dir_all(&path).unwrap();
    std::fs::rename(&aside, &path).unwrap();
    let report = collected(&fixture, "art").unwrap();
    assert_eq!(report.lfs_deleted, 2, "nothing names them: {report:?}");
    assert!(resources.location_bytes("git://art/readme.md").unwrap().is_some());
}

#[test]
fn a_root_that_lacks_several_repositories_is_not_collected_nor_written_to() {
    let fixture = fixture("there-root");
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    filled(&fixture, "one");
    filled(&fixture, "two");
    let oids = filled(&fixture, "three");
    let provider = crate::provider(fixture.context.factory()).unwrap();
    let resources = fixture.context.factory().resource();
    let aside = |id: &str| fixture.dir.join(format!("{id}.aside"));
    for id in ["one", "two"] {
        std::fs::rename(directory(&fixture, id), aside(id)).unwrap();
        provider.refresh(id);
    }
    assert!(collected(&fixture, "three").is_err());
    for oid in &oids {
        assert!(provider.lfs_row("three", oid).unwrap().is_some());
    }
    // a new one waits for the disk too
    define(&fixture, "new", "local");
    assert!(resources.write_bytes("git://new/a.txt", b"a").is_err());
    assert!(!directory(&fixture, "new").exists());

    // one that nothing was ever put in is made at its first use
    std::fs::rename(aside("one"), directory(&fixture, "one")).unwrap();
    resources.write_bytes("git://new/a.txt", b"a").unwrap();
    assert_eq!(collected(&fixture, "three").unwrap().lfs_deleted, 2);
}

#[test]
fn a_repository_is_not_collected_while_a_fork_of_it_is_not_there() {
    let fixture = fixture("there-fork");
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    let oids = filled(&fixture, "parent");
    let provider = crate::provider(fixture.context.factory()).unwrap();
    let path = directory(&fixture, "fork");
    provider
        .fork("parent", "fork", None, Some(&path.to_string_lossy()))
        .unwrap();
    let aside = fixture.dir.join("aside");
    std::fs::rename(&path, &aside).unwrap();
    provider.refresh("fork");
    // its git objects neither, which the fork may need
    assert!(collected(&fixture, "parent").is_err());
    assert!(provider.lfs_row("parent", &oids[0]).unwrap().is_some());
    assert!(!path.exists());
    std::fs::rename(&aside, &path).unwrap();
    assert!(collected(&fixture, "parent").is_ok());
}

/// Take the directory `path` away and leave an empty one, as a mount point is; and put it back.
struct Unmounted {
    path: PathBuf,
    aside: PathBuf,
}

impl Unmounted {
    fn of(path: PathBuf) -> Self {
        let aside = path.with_extension("aside");
        std::fs::rename(&path, &aside).unwrap();
        std::fs::create_dir(&path).unwrap();
        Self { path, aside }
    }

    /// Nothing was written where the disk was.
    fn back(self) {
        std::fs::remove_dir(&self.path).unwrap();
        std::fs::rename(&self.aside, &self.path).unwrap();
    }
}

#[test]
fn a_disk_that_goes_away_under_an_open_repository_does_not_read_as_empty() {
    let fixture = fixture("there-open");
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    filled(&fixture, "art");
    let provider = crate::provider(fixture.context.factory()).unwrap();
    let resources = fixture.context.factory().resource();
    // as a request holds it to its end
    let held = provider.repo("art").unwrap();
    let main = held.store.read_ref("refs/heads/main").unwrap().unwrap();
    let unknown = ObjectId::from_hex(&[b'7'; 40]).unwrap();
    assert!(held.store.find(&unknown).unwrap().is_none());

    for _ in 0..2 {
        let unmounted = Unmounted::of(directory(&fixture, "art"));
        let gone = held.store.list_refs("refs/").unwrap_err();
        assert_eq!(gone.kind(), ErrorKind::Unavailable, "{}", gone.message());
        assert!(held.store.read_ref("refs/heads/main").is_err());
        assert!(held.store.find(&unknown).is_err());
        assert!(held.store.write(gix::objs::Kind::Blob, b"text").is_err());

        assert!(provider.repo("art").is_err());
        assert!(resources.stat("git://art/readme.md").is_err());
        assert!(resources.last_change("git://art/readme.md").is_err());
        assert!(resources.write_bytes("git://art/new.md", b"new").is_err());
        let definition = provider.definition("art").unwrap();
        assert!(provider.lfs_to_file(&definition, &mut &b"film"[..], None, 4).is_err());
        assert!(provider.receive_lfs(&definition, Some(4), 4).is_err());
        unmounted.back();
        // the same directory is there again
        assert_eq!(held.store.read_ref("refs/heads/main").unwrap(), Some(main));
        assert!(resources.stat("git://art/readme.md").unwrap().is_some());
    }
    resources.write_bytes("git://art/new.md", b"new").unwrap();

    // a fork reads its parent's objects
    let path = directory(&fixture, "fork");
    provider
        .fork("art", "fork", None, Some(&path.to_string_lossy()))
        .unwrap();
    provider.repo("fork").unwrap();
    let unmounted = Unmounted::of(directory(&fixture, "art"));
    assert!(resources.stat("git://fork/readme.md").is_err());
    unmounted.back();
    assert!(resources.stat("git://fork/readme.md").unwrap().is_some());
}

#[test]
fn git_is_refused_while_the_disk_is_away_and_goes_on_after() {
    if !git_available() {
        eprintln!("skipped: git is not on the PATH");
        return;
    }
    let fixture = fixture("there-git");
    define(&fixture, "art", "local");
    let base = http_server(fixture.context.factory());
    let home = fixture.dir.join("home-there");
    std::fs::create_dir_all(&home).unwrap();
    let work = fixture.dir.join("work-there");
    git_ok(
        &fixture.dir,
        &home,
        &["clone", &url_with(&base, WRITER, "art"), &work.to_string_lossy()],
    );
    let commit = |name: &str| {
        write_file(&work, name, name);
        git_ok(&work, &home, &["add", "."]);
        git_ok(&work, &home, &["commit", "-m", name]);
    };
    commit("one.md");
    git_ok(&work, &home, &["push", "origin", "main"]);

    let unmounted = Unmounted::of(directory(&fixture, "art"));
    commit("two.md");
    assert!(!git_in(&work, &home, &["ls-remote", "origin"]).0);
    assert!(!git_in(&work, &home, &["push", "origin", "main"]).0);
    assert!(!git_in(&work, &home, &["remote", "update", "--prune"]).0);
    assert!(git_ok(&work, &home, &["branch", "-r"]).contains("origin/main"));
    unmounted.back();
    git_ok(&work, &home, &["push", "origin", "main"]);
    assert!(git_ok(&work, &home, &["ls-remote", "origin"]).contains("refs/heads/main"));
}
