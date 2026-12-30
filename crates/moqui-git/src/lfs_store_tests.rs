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

//! Large files of a repository on disk: each way in and out of `lfs/objects`, forks, the collection, the check and the
//! move out of the database.

use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use serde_json::Value as Json;

use super::*;
use crate::gc::GcOptions;
use crate::server::hosting_tests::{call, framework_rules, grant_entities, ok};
use crate::server::tests::{
    define, fixture, fixture_in, fixture_with, git_available, git_in, git_ok, http, http_server, lfs_key, settled,
    url_with, write_file, Fixture, PASSWORD, READER, WRITER,
};
use crate::service::commit::tests::internal;
use moqui_core::resource::blob::{blob_id, BlobInfo, CONTENT_BLOB};

const DAY: u64 = 24 * 60 * 60;

fn film(seed: u32) -> Vec<u8> {
    (0..300_000u32).map(|n| (n * seed % 251) as u8).collect()
}

fn s(text: &str) -> Value {
    Value::string(text)
}

/// Where the repository `id` has the object `oid`.
fn file_of(fixture: &Fixture, id: &str, oid: &str) -> PathBuf {
    let objects = fixture.dir.join(format!("{id}.git/lfs/objects"));
    objects.join(&oid[..2]).join(&oid[2..4]).join(oid)
}

fn rows(fixture: &Fixture, entity: &str) -> Vec<EntityValue> {
    let _authz = fixture.context.disable_authz();
    let found = fixture.entity.find(entity).unwrap().list().unwrap();
    found.iter().cloned().collect()
}

fn recorded(fixture: &Fixture, id: &str, oid: &str) -> Option<Recorded> {
    crate::provider(fixture.context.factory())
        .unwrap()
        .lfs_recorded(id, oid)
        .unwrap()
}

/// As if the object had been stored, and last asked for, `days` ago.
fn aged(fixture: &Fixture, id: &str, oid: &str, days: u64) {
    let then = SystemTime::now() - Duration::from_secs(days * DAY);
    if let Ok(file) = std::fs::File::options().write(true).open(file_of(fixture, id, oid)) {
        file.set_modified(then).unwrap();
    }
    let _authz = fixture.context.disable_authz();
    let provider = crate::provider(fixture.context.factory()).unwrap();
    if let Some(mut row) = provider.lfs_row(id, oid).unwrap() {
        let millis = then.duration_since(SystemTime::UNIX_EPOCH).unwrap().as_millis();
        let date = moqui_lib::object::basic_convert(&Value::I64(i64::try_from(millis).unwrap()), "Timestamp");
        row.set("uploadedDate", date.value);
        row.update(&fixture.entity).unwrap();
    }
}

fn soon() -> Instant {
    Instant::now() + Duration::from_secs(120)
}

/// The repository `id` of `kind`, with `*.mp4` in LFS.
fn with_lfs(fixture: &Fixture, id: &str, kind: &str) {
    define(fixture, id, kind);
    crate::provider(fixture.context.factory())
        .unwrap()
        .setup_lfs(id, &["*.mp4"])
        .unwrap();
}

#[test]
fn large_files_of_a_repository_on_disk_are_files_beside_it() {
    let fixture = fixture("lfs-disk-files");
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    with_lfs(&fixture, "disk", "local");
    with_lfs(&fixture, "kept", "db");
    let resources = fixture.context.factory().resource();
    let (first, second) = (film(17), film(19));
    let oid = blob_id(&first);
    let location = "git://disk/films/one.mp4";
    resources.write_bytes(location, &first).unwrap();

    assert!(std::fs::read(file_of(&fixture, "disk", &oid)).unwrap() == first);
    assert_eq!(
        recorded(&fixture, "disk", &oid),
        Some(Recorded {
            size: 300_000,
            on_disk: true
        })
    );
    assert!(rows(&fixture, CONTENT_BLOB).is_empty(), "nothing of it in the database");
    assert_eq!(resources.stat(location).unwrap().unwrap().size, 300_000);
    let opened = resources.open(location).unwrap().unwrap();
    assert_eq!(opened.source.tag(), Some(format!("sha256-{oid}")));
    assert_eq!(opened.source.read_at(299_990, 100).unwrap(), first[299_990..]);
    let address = resources.content_address(location).unwrap().unwrap();
    assert_eq!((address.id, address.size), (oid.clone(), 300_000));

    // another version of the file: the first one is read as it was
    let pinned = resources.current_version(location).unwrap().unwrap().version_name;
    resources.write_bytes(location, &second).unwrap();
    let old = resources.open(&format!("{location}#{pinned}")).unwrap().unwrap();
    assert_eq!(old.source.read_at(1000, 50).unwrap(), first[1000..1050]);

    // a copy in the repository is the same object, one to a repository in the database a blob
    let copied = resources.open(location).unwrap().unwrap().source;
    for to in ["git://disk/copy.mp4", "git://kept/copy.mp4"] {
        resources.write_source(to, copied.clone(), None, true).unwrap();
        assert!(resources.location_bytes(to).unwrap().unwrap() == second, "{to}");
    }
    assert_eq!(rows(&fixture, GIT_LFS_OBJECT).len(), 3);
    assert_eq!(rows(&fixture, CONTENT_BLOB).len(), 1);

    // counted once: as LFS objects, not as files of the directory too
    let provider = crate::provider(fixture.context.factory()).unwrap();
    let usage = &provider.usage(&["disk".to_string()]).unwrap()[0];
    assert_eq!((usage.lfs_bytes, usage.lfs_object_count), (600_000, 2));
    assert!(usage.stored_bytes < 300_000, "{}", usage.stored_bytes);
}

#[test]
fn a_file_that_is_gone_or_damaged_is_a_plain_error_and_the_others_are_read() {
    let fixture = fixture("lfs-disk-gone");
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    with_lfs(&fixture, "disk", "local");
    let resources = fixture.context.factory().resource();
    let (gone, cut, turned, good) = (film(3), film(5), film(7), film(11));
    for (name, content) in [("gone", &gone), ("cut", &cut), ("turned", &turned), ("good", &good)] {
        resources
            .write_bytes(&format!("git://disk/{name}.mp4"), content)
            .unwrap();
    }
    std::fs::remove_file(file_of(&fixture, "disk", &blob_id(&gone))).unwrap();
    std::fs::write(file_of(&fixture, "disk", &blob_id(&cut)), &cut[..1000]).unwrap();
    std::fs::write(file_of(&fixture, "disk", &blob_id(&turned)), &good).unwrap();

    for (name, why) in [("gone", "is missing"), ("cut", "is damaged")] {
        let location = format!("git://disk/{name}.mp4");
        assert_eq!(resources.stat(&location).unwrap().unwrap().size, 300_000, "{name}");
        let err = resources.location_bytes(&location).unwrap_err();
        assert!(err.message().contains(why), "{}", err.message());
        assert!(!err.message().contains("lfs/objects"), "{}", err.message());
    }
    assert!(resources.location_bytes("git://disk/good.mp4").unwrap().unwrap() == good);
    assert_eq!(resources.list("git://disk/").unwrap().len(), 5);

    let provider = crate::provider(fixture.context.factory()).unwrap();
    let check = |read: bool| {
        provider
            .check_lfs(Some("disk"), read, soon())
            .unwrap()
            .remove(0)
            .1
            .unwrap()
    };
    let found = check(true);
    assert!(!found.is_good());
    assert_eq!(found.missing.oids, [blob_id(&gone)]);
    let mut damaged = vec![blob_id(&cut), blob_id(&turned)];
    damaged.sort();
    assert_eq!(found.damaged.oids, damaged);
    assert_eq!(check(false).damaged.oids, [blob_id(&cut)], "by the sizes alone");

    // written again, the content is there again
    for (name, content) in [("gone", &gone), ("cut", &cut), ("turned", &turned)] {
        resources
            .write_bytes(&format!("git://disk/again/{name}.mp4"), content)
            .unwrap();
    }
    assert!(check(true).is_good());
    assert!(resources.location_bytes("git://disk/gone.mp4").unwrap().unwrap() == gone);
}

#[test]
fn large_files_nothing_names_are_collected_after_the_grace_time() {
    let fixture = fixture("lfs-disk-gc");
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    with_lfs(&fixture, "disk", "local");
    let resources = fixture.context.factory().resource();
    let provider = crate::provider(fixture.context.factory()).unwrap();
    let named = film(17);
    resources.write_bytes("git://disk/named.mp4", &named).unwrap();
    let definition = provider.definition("disk").unwrap();
    // uploaded, and no commit came of them
    let upload = |content: &[u8]| {
        let arrived = provider
            .lfs_to_file(&definition, &mut &content[..], None, content.len() as u64)
            .unwrap();
        let oid = arrived.id.clone();
        assert!(provider.link_lfs(&definition, Incoming::Disk(arrived)).unwrap());
        oid
    };
    let (old, asked, new) = (upload(b"left alone"), upload(b"asked for again"), upload(b"just now"));
    for oid in [&blob_id(&named), &old, &asked] {
        aged(&fixture, "disk", oid, 30);
    }
    // a batch was told that it is there: its push may be on its way
    assert!(provider.lfs_is_there(&definition, &asked, recorded(&fixture, "disk", &asked).unwrap()));
    // a file with no record, as a refused upload leaves it
    let stray = blob_id(b"no record");
    let path = file_of(&fixture, "disk", &stray);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"no record").unwrap();
    aged(&fixture, "disk", &stray, 30);

    let gc = |dry_run: bool| {
        let options = GcOptions::from_conf(dry_run, Duration::from_secs(120));
        let report = provider.gc(Some("disk"), &options).unwrap().remove(0).1.unwrap();
        (report.lfs_deleted, report.lfs_deleted_bytes)
    };
    let there = |oid: &str| file_of(&fixture, "disk", oid).exists();
    assert_eq!(gc(true), (2, 19));
    assert!(there(&old) && there(&stray), "a dry run removes nothing");
    let check = provider
        .check_lfs(Some("disk"), true, soon())
        .unwrap()
        .remove(0)
        .1
        .unwrap();
    assert_eq!((check.not_needed.count, check.not_needed.bytes), (2, 19));

    assert_eq!(gc(false), (2, 19));
    assert!(!there(&old) && !there(&stray));
    assert_eq!(recorded(&fixture, "disk", &old), None);
    for oid in [&blob_id(&named), &asked, &new] {
        assert!(there(oid) && recorded(&fixture, "disk", oid).is_some(), "{oid}");
    }
    assert_eq!(gc(false), (0, 0));
    assert!(resources.location_bytes("git://disk/named.mp4").unwrap().unwrap() == named);
}

#[test]
fn what_the_database_has_moves_to_the_disk_and_is_read_all_the_while() {
    let fixture = with_room("lfs-disk-move");
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    with_lfs(&fixture, "disk", "local");
    let resources = fixture.context.factory().resource();
    let provider = crate::provider(fixture.context.factory()).unwrap();
    let definition = provider.definition("disk").unwrap();
    let blobs = BlobStore::new(fixture.entity.clone());
    let (one, two) = (film(17), film(19));
    for (name, content) in [("one", &one), ("two", &two)] {
        // as a server before this one stored it
        let info = blobs.put_bytes(content).unwrap();
        provider.link_lfs(&definition, Incoming::Database(info)).unwrap();
        resources
            .write_bytes(
                &format!("git://disk/{name}.txt"),
                crate::server::lfs::pointer_text(&blob_id(content), 300_000).as_bytes(),
            )
            .unwrap();
    }
    let read = || {
        assert!(resources.location_bytes("git://disk/one.txt").unwrap().unwrap() == one);
        assert!(resources.location_bytes("git://disk/two.txt").unwrap().unwrap() == two);
    };
    read();
    let moving = |dry_run: bool| {
        let moved = provider.move_lfs(None, dry_run, soon()).unwrap();
        assert_eq!(moved.len(), 1);
        let report = moved[0].1.as_ref().unwrap().clone();
        assert_eq!((report.failed.count, report.stopped), (0, None));
        (report.moved.count, report.moved.bytes)
    };
    assert_eq!(moving(true), (2, 600_000));
    assert!(!recorded(&fixture, "disk", &blob_id(&one)).unwrap().on_disk);
    // broken off before the first one: nothing is half done
    let none = provider.move_lfs(None, false, Instant::now()).unwrap();
    assert!(none[0].1.as_ref().unwrap().stopped.is_some());
    read();
    assert_eq!(moving(false), (2, 600_000));
    assert_eq!(moving(false), (0, 0), "run again, there is nothing to do");
    read();
    for content in [&one, &two] {
        let oid = blob_id(content);
        assert!(recorded(&fixture, "disk", &oid).unwrap().on_disk);
        assert!(std::fs::read(file_of(&fixture, "disk", &oid)).unwrap() == *content);
    }

    // the database's copies go with gc#ContentBlobs, not before its own time
    let now = i64::try_from(
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap();
    let collect = |cutoff: i64| {
        let whole = |info: &BlobInfo| provider.lfs_files_are_whole(info);
        blobs.collect_with(cutoff, false, Some(&whole)).unwrap().blobs
    };
    assert_eq!(collect(now - 60_000), 0);
    // while it is there, a file that is gone or damaged is read from it
    std::fs::remove_file(file_of(&fixture, "disk", &blob_id(&one))).unwrap();
    std::fs::write(file_of(&fixture, "disk", &blob_id(&two)), &two[..1000]).unwrap();
    read();
    // and is made anew from it, which stays for another round; nor does it go with nobody to read the files
    assert_eq!(blobs.collect(now + 60_000, false).unwrap().blobs, 0);
    assert_eq!(collect(now + 60_000), 0);
    for content in [&one, &two] {
        assert!(std::fs::read(file_of(&fixture, "disk", &blob_id(content))).unwrap() == *content);
    }
    assert_eq!(collect(now + 60_000), 2);
    read();
}

/// A server whose move out of the database takes the disk as it is.
fn with_room(name: &str) -> Fixture {
    fixture_with(name, PathBuf::from("."), r#"<git-server lfs-move-reserve-bytes="0"/>"#)
}

#[test]
fn a_move_leaves_room_on_the_disk_and_says_so() {
    let (gb, reserve) = (1_000_000_000, 1 << 30);
    assert_eq!(move_reserve(500 * gb, false, reserve), 50 * gb);
    assert_eq!(move_reserve(500 * gb, true, reserve), 100 * gb);
    assert_eq!(move_reserve(16_000 * gb, false, reserve), 100 * gb);
    assert_eq!(move_reserve(5 * gb, false, reserve), 2 * reserve);

    let fixture = fixture_with(
        "lfs-disk-reserve",
        PathBuf::from("."),
        r#"<git-server lfs-move-reserve-bytes="9000000000000000000"/>"#,
    );
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    with_lfs(&fixture, "disk", "local");
    let provider = crate::provider(fixture.context.factory()).unwrap();
    let definition = provider.definition("disk").unwrap();
    let info = BlobStore::new(fixture.entity.clone()).put_bytes(&film(17)).unwrap();
    provider
        .link_lfs(&definition, Incoming::Database(info.clone()))
        .unwrap();
    let report = provider.move_lfs(None, false, soon()).unwrap().remove(0).1.unwrap();
    assert_eq!((report.moved.count, report.failed.count), (0, 0));
    assert!(report.stopped.unwrap().contains("whole in the database"));
    assert!(!recorded(&fixture, "disk", &info.id).unwrap().on_disk);
}

#[test]
fn content_that_comes_to_the_database_is_read_there_when_the_file_is_gone() {
    let fixture = fixture("lfs-back-to-db");
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    with_lfs(&fixture, "disk", "local");
    let resources = fixture.context.factory().resource();
    let provider = crate::provider(fixture.context.factory()).unwrap();
    let definition = provider.definition("disk").unwrap();
    let (gone, kept) = (film(3), film(5));
    for (name, content) in [("gone", &gone), ("kept", &kept)] {
        resources
            .write_bytes(&format!("git://disk/{name}.mp4"), content)
            .unwrap();
    }
    std::fs::remove_file(file_of(&fixture, "disk", &blob_id(&gone))).unwrap();
    // sent again to a server that keeps large files in the database
    let blobs = BlobStore::new(fixture.entity.clone());
    for content in [&gone, &kept] {
        let info = blobs.put_bytes(content).unwrap();
        assert!(!provider.link_lfs(&definition, Incoming::Database(info)).unwrap());
    }
    assert!(!recorded(&fixture, "disk", &blob_id(&gone)).unwrap().on_disk);
    assert!(recorded(&fixture, "disk", &blob_id(&kept)).unwrap().on_disk);
    assert!(resources.location_bytes("git://disk/gone.mp4").unwrap().unwrap() == gone);
}

#[test]
fn links_are_for_the_address_the_request_was_made_to_and_ssh_needs_the_conf() {
    let fixture = fixture("lfs-address");
    let _lfs_key = lfs_key("the key of the lfs address test");
    with_lfs_entered(&fixture, "art");
    let base = http_server(fixture.context.factory());
    let answer = batch(&base, "art", "upload", &film(7));
    for action in ["upload", "verify"] {
        let href = answer["actions"][action]["href"].as_str().unwrap();
        assert!(href.starts_with(&format!("{base}/git/art.git/")), "{href}");
    }
    let context = fixture.context.factory().new_context();
    let _entered = context.enter();
    let (mut output, mut errors) = (Vec::new(), Vec::new());
    let status = crate::server::serve_ssh(
        WRITER,
        "git-lfs-authenticate 'art.git' upload",
        None,
        &mut &b""[..],
        &mut output,
        &mut errors,
    );
    let errors = String::from_utf8_lossy(&errors);
    assert!(status != 0 && output.is_empty(), "no token for a guess");
    assert!(errors.contains("git-server public-url"), "{errors}");
}

fn basic(user: &str) -> String {
    use base64::Engine as _;
    let text = format!("{user}:{PASSWORD}");
    format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(text))
}

/// What a batch answers for one object.
fn batch(base: &str, id: &str, operation: &str, content: &[u8]) -> Json {
    let body = serde_json::json!({ "operation": operation, "transfers": ["basic"],
        "objects": [{ "oid": blob_id(content), "size": content.len() }] });
    let (status, _, body) = http(
        base,
        "POST",
        &format!("/git/{id}.git/info/lfs/objects/batch"),
        &[("Authorization", &basic(WRITER))],
        body.to_string().as_bytes(),
    );
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    serde_json::from_slice::<Json>(&body).unwrap()["objects"][0].clone()
}

#[test]
fn git_lfs_uploads_to_the_disk_and_downloads_from_it() {
    let fixture = fixture("lfs-disk-http");
    let _lfs_key = lfs_key("the key of the lfs disk test");
    define(&fixture, "art", "local");
    {
        // its directory is made with the first write
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        let resources = fixture.context.factory().resource();
        resources.write_bytes("git://art/readme.md", b"# Art\n").unwrap();
    }
    let base = http_server(fixture.context.factory());
    let content = film(7);
    let oid = blob_id(&content);
    let send = |method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]| {
        let writer = basic(WRITER);
        let mut all = vec![("Authorization", writer.as_str())];
        all.extend_from_slice(headers);
        http(&base, method, &format!("/git/art.git/info/lfs/{path}"), &all, body)
    };
    let object = format!("objects/{oid}");
    assert!(batch(&base, "art", "upload", &content)["actions"]["upload"].is_object());
    let (status, _, _) = send("PUT", &object, &[], b"other bytes");
    assert_eq!(status, 422);
    assert!(!file_of(&fixture, "art", &oid).exists());
    let (status, _, body) = send("PUT", &object, &[], &content);
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    let verify = serde_json::json!({ "oid": oid, "size": content.len() }).to_string();
    assert_eq!(send("POST", "verify", &[], verify.as_bytes()).0, 200);
    assert!(std::fs::read(file_of(&fixture, "art", &oid)).unwrap() == content);
    assert!(batch(&base, "art", "upload", &content).get("actions").is_none());
    assert!(batch(&base, "art", "download", &content)["actions"]["download"].is_object());
    let (status, _, body) = send("GET", &object, &[], b"");
    assert!(status == 200 && body == content);
    let (status, _, body) = send("GET", &object, &[("Range", "bytes=1000-1999")], b"");
    assert_eq!((status, body.as_slice()), (206, &content[1000..2000]));

    // gone from the disk: said so, and asked for again from who has it
    std::fs::remove_file(file_of(&fixture, "art", &oid)).unwrap();
    assert_eq!(batch(&base, "art", "download", &content)["error"]["code"], 404);
    assert_eq!(send("POST", "verify", &[], verify.as_bytes()).0, 404);
    assert!(batch(&base, "art", "upload", &content)["actions"]["upload"].is_object());
    assert_eq!(send("PUT", &object, &[], &content).0, 200);
    let (status, _, body) = send("GET", &object, &[], b"");
    assert!(status == 200 && body == content);
}

#[test]
fn a_disk_with_no_room_refuses_the_large_file_and_takes_the_others() {
    let fixture = fixture_with(
        "lfs-disk-full",
        PathBuf::from("."),
        r#"<git-server lfs-disk-reserve-bytes="9000000000000000000"/>"#,
    );
    let _lfs_key = lfs_key("the key of the full disk test");
    with_lfs_entered(&fixture, "art");
    let base = http_server(fixture.context.factory());
    let content = film(7);
    let (status, _, body) = http(
        &base,
        "PUT",
        &format!("/git/art.git/info/lfs/objects/{}", blob_id(&content)),
        &[("Authorization", &basic(WRITER))],
        &content,
    );
    assert_eq!(status, 507, "{}", String::from_utf8_lossy(&body));
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    let resources = fixture.context.factory().resource();
    let before = resources.current_version("git://art/.gitattributes").unwrap();
    let err = resources.write_bytes("git://art/film.mp4", &content).unwrap_err();
    assert!(err.message().contains("could not be written"), "{}", err.message());
    assert!(resources.stat("git://art/film.mp4").unwrap().is_none());
    assert!(rows(&fixture, GIT_LFS_OBJECT).is_empty());
    assert!(before.is_some());
    resources.write_bytes("git://art/notes.txt", b"small").unwrap();
}

fn with_lfs_entered(fixture: &Fixture, id: &str) {
    let _entered = fixture.context.enter();
    let _authz = fixture.context.disable_authz();
    with_lfs(fixture, id, "local");
}

#[test]
fn a_fork_has_large_files_of_its_own_and_a_merge_request_brings_new_ones() {
    let fixture = fixture_in("lfs-disk-fork", moqui_core::context::framework_dir());
    grant_entities(&fixture);
    framework_rules(&fixture);
    define(&fixture, "parent", "local");
    let git = |noun: &str| format!("org.moqui.git.GitServices.{noun}");
    let commit = |repository: &str, message: &str, path: &str, content: Value| {
        ok(
            &fixture,
            WRITER,
            &git("commit#GitFiles"),
            &[
                ("repositoryId", s(repository)),
                ("message", s(message)),
                (
                    "fileMap",
                    Value::Map([(path.to_string(), content)].into_iter().collect()),
                ),
            ],
        )
    };
    let (first, second) = (film(17), film(19));
    commit(
        "parent",
        "Track",
        ".gitattributes",
        s("*.mp4 filter=lfs diff=lfs merge=lfs -text\n"),
    );
    commit("parent", "One", "one.mp4", Value::Bytes(first.clone()));
    let fork_dir = fixture.dir.join("fork.git").to_string_lossy().into_owned();
    let (_, errors) = internal(
        &fixture,
        WRITER,
        &git("fork#GitRepository"),
        &[
            ("sourceRepositoryId", s("parent")),
            ("repositoryId", s("fork")),
            ("localPath", s(&fork_dir)),
        ],
    );
    assert!(errors.trim().is_empty(), "{errors}");
    let provider = crate::provider(fixture.context.factory()).unwrap();
    let has = |id: &str, content: &[u8]| {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        let definition = provider.definition(id).unwrap();
        let Some(object) = provider.lfs_object(&definition, &blob_id(content)).unwrap() else {
            return false;
        };
        let source = provider.lfs_source(&object).unwrap();
        source.read_at(5000, 20).unwrap() == content[5000..5020]
    };
    assert!(has("fork", &first) && file_of(&fixture, "fork", &blob_id(&first)).exists());
    commit("fork", "Two", "two.mp4", Value::Bytes(second.clone()));
    assert!(has("fork", &second) && !has("parent", &second));
    ok(
        &fixture,
        WRITER,
        "org.moqui.git.GitReviewServices.create#MergeRequest",
        &[
            ("repositoryId", s("parent")),
            ("sourceRepositoryId", s("fork")),
            ("sourceRef", s("main")),
            ("title", s("Two")),
        ],
    );
    assert!(
        has("parent", &second),
        "the pointer the merge request adds has its content in the target"
    );
    settled(&fixture);
}

#[test]
fn the_check_and_the_move_are_for_who_may_change_the_repository() {
    let fixture = fixture_in("lfs-disk-services", moqui_core::context::framework_dir());
    grant_entities(&fixture);
    with_lfs_entered(&fixture, "art");
    let content = film(29);
    {
        let _entered = fixture.context.enter();
        let _authz = fixture.context.disable_authz();
        let resources = fixture.context.factory().resource();
        resources.write_bytes("git://art/film.mp4", &content).unwrap();
        std::fs::remove_file(file_of(&fixture, "art", &blob_id(&content))).unwrap();
    }
    let (check, moves) = (
        "org.moqui.git.GitServices.check#GitLfsObjects",
        "org.moqui.git.GitServices.move#GitLfsObjects",
    );
    let art = [("repositoryId", s("art"))];
    for name in [check, moves] {
        let (_, errors) = call(&fixture, READER, name, &art);
        assert!(errors.contains("you may not"), "{errors}");
        // all of them only as the server's own call
        let (_, errors) = call(&fixture, WRITER, name, &[]);
        assert!(errors.contains("repositoryId is required"), "{errors}");
    }
    let (out, errors) = internal(&fixture, WRITER, check, &[]);
    assert!(errors.contains("1 large files are missing"), "{errors}");
    let results = moqui_lib::json::to_json(out.get("results").unwrap());
    assert_eq!(results[0]["repositoryId"], "art");
    assert_eq!(results[0]["missingCount"], 1);
    assert_eq!(results[0]["missingOidList"][0], blob_id(&content));
    let (out, errors) = internal(&fixture, WRITER, moves, &[("dryRun", s("true"))]);
    assert!(errors.trim().is_empty(), "{errors}");
    assert_eq!(
        moqui_lib::json::to_json(out.get("results").unwrap())[0]["movedCount"],
        0
    );
}

/// With the programs people use, where git-lfs is installed: a push stores the content on the disk, a clone has it.
#[test]
fn a_push_and_a_clone_with_git_lfs() {
    let fixture = fixture("lfs-disk-git");
    if !git_available() || !git_in(&fixture.dir, &fixture.dir, &["lfs", "version"]).0 {
        eprintln!("git-lfs is not installed: skipped");
        return;
    }
    let _lfs_key = lfs_key("the key of the git-lfs test");
    define(&fixture, "art", "local");
    let base = http_server(fixture.context.factory());
    let url = url_with(&base, WRITER, "art");
    let work = fixture.dir.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let git = |args: &[&str]| git_ok(&work, &fixture.dir, args);
    git(&["init", "."]);
    git(&["lfs", "install", "--local"]);
    write_file(&work, ".gitattributes", "*.mp4 filter=lfs diff=lfs merge=lfs -text\n");
    let content = film(23);
    std::fs::write(work.join("film.mp4"), &content).unwrap();
    git(&["add", "."]);
    git(&["commit", "-m", "A film"]);
    git(&["push", &url, "HEAD:refs/heads/main"]);
    assert!(std::fs::read(file_of(&fixture, "art", &blob_id(&content))).unwrap() == content);
    let reader = url_with(&base, READER, "art");
    git_ok(
        &fixture.dir,
        &fixture.dir,
        &["clone", "--no-checkout", &reader, "clone"],
    );
    let clone = fixture.dir.join("clone");
    git_ok(&clone, &fixture.dir, &["lfs", "install", "--local"]);
    git_ok(&clone, &fixture.dir, &["checkout", "main"]);
    assert!(std::fs::read(clone.join("film.mp4")).unwrap() == content);
}
