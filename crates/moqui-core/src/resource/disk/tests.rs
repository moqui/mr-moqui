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

use std::path::Path;

use super::*;
use crate::context::{ExecutionContext, ResourceChange, ResourceFacade};
use crate::resource::source::read_all;

/// A folder under `target/`, taken away when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-scratch")
            .join(format!("disk-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(path.join("root")).unwrap();
        Self(path.canonicalize().unwrap())
    }

    /// Where a file of the root is on the disk.
    fn at(&self, path: &str) -> PathBuf {
        self.0.join("root").join(path)
    }

    fn put(&self, path: &str, text: &str) {
        let path = self.at(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn conf(&self) -> String {
        let root = self.0.join("root");
        format!(
            r#"<moqui-conf><resource-facade>
                <disk-root name="box" path="{root}" read-only="false"/>
                <disk-root name="shelf" path="{root}"/>
                <disk-root name="away" path="{away}" read-only="false"/>
                <disk-root name="near" path="relative/folder" read-only="false"/>
            </resource-facade></moqui-conf>"#,
            root = root.display(),
            away = self.0.join("not-mounted").display(),
        )
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A context whose factory has the scheme and the roots of `scratch`: `box`, `shelf` (read only, the same folder) and
/// `away` (no folder).
fn world(scratch: &Scratch) -> ExecutionContext {
    let context = ExecutionContextFactory::test_context();
    let factory = context.factory();
    factory.replace_conf(scratch.conf());
    install(factory).unwrap();
    context
}

fn names(resources: &ResourceFacade, location: &str) -> Vec<String> {
    let found = resources.list(location).unwrap();
    found.into_iter().map(|entry| entry.name).collect()
}

/// Nothing outside the root is reached, by `..` or by a link, and a link, a socket and a hidden name are nothing here.
#[cfg(unix)]
#[test]
fn only_files_and_folders_beneath_the_root_are_there() {
    use std::os::unix::fs::symlink;
    let scratch = Scratch::new("beneath");
    std::fs::write(scratch.0.join("outside.txt"), "outside").unwrap();
    scratch.put("films/one.mp4", "film");
    scratch.put("films/.hidden", "hidden");
    scratch.put(".config/key", "key");
    symlink(scratch.0.join("outside.txt"), scratch.at("films/link.txt")).unwrap();
    symlink("one.mp4", scratch.at("films/same.mp4")).unwrap();
    symlink(&scratch.0, scratch.at("up")).unwrap();
    // bound by a short name of the folder, as the path of a socket may have about 100 characters and macOS has long ones for
    // temporary files
    let short = Path::new("/tmp").join(format!("moqui-disk-{}", std::process::id()));
    symlink(scratch.at("films"), &short).unwrap();
    let socket = std::os::unix::net::UnixListener::bind(short.join("s"));
    std::fs::remove_file(&short).unwrap();
    let _socket = socket.unwrap();
    let context = world(&scratch);
    let resources = context.factory().resource();

    assert_eq!(names(resources, "disk://box"), ["films"]);
    assert_eq!(names(resources, "disk://box/films/"), ["one.mp4"]);
    let changes = resources.child_changes("disk://box/films").unwrap();
    assert_eq!((changes.len(), changes[0].1.size), (1, Some(4)));
    for nothing in [
        "films/link.txt",
        "films/same.mp4",
        "films/s",
        "films/.hidden",
        ".config/key",
        "up/outside.txt",
        "films/one.mp4/x",
        "films/two.mp4",
    ] {
        let location = format!("disk://box/{nothing}");
        assert_eq!(resources.stat(&location).unwrap(), None, "{nothing}");
        assert!(resources.open(&location).unwrap().is_none(), "{nothing}");
        assert!(!resources.get(&location).unwrap().exists(), "{nothing}");
        let err = resources.get(&location).unwrap().read_bytes().unwrap_err();
        assert_eq!(err.kind(), ErrorKind::NotFound, "{nothing}");
    }
    for refused in [
        "disk://box/../outside.txt",
        "disk://box/films/../../outside.txt",
        "disk://../root/films",
    ] {
        assert_eq!(
            resources.stat(refused).unwrap_err().kind(),
            ErrorKind::BadRequest,
            "{refused}"
        );
    }
    // what is there and not shown is not written over, nor a folder made or a file put through it
    for refused in [
        "films/link.txt",
        "films/s",
        "films",
        "up/new.txt",
        "films/.new",
        "films/one.mp4/x",
    ] {
        assert!(
            resources.write_bytes(&format!("disk://box/{refused}"), b"new").is_err(),
            "{refused}"
        );
    }
    assert!(resources.make_directory("disk://box/up/new").is_err());
    assert_eq!(std::fs::read(scratch.0.join("outside.txt")).unwrap(), b"outside");
    assert_eq!(std::fs::read_dir(&scratch.0).unwrap().count(), 2);
}

/// A folder is what was opened, whatever has its name by the next step.
#[cfg(unix)]
#[test]
fn a_link_put_in_the_place_of_a_folder_is_not_followed() {
    let scratch = Scratch::new("swapped");
    std::fs::create_dir(scratch.0.join("other")).unwrap();
    std::fs::write(scratch.0.join("other/a.txt"), "other").unwrap();
    scratch.put("in/a.txt", "own");
    let root = Folder::root(&scratch.0.join("root")).unwrap();
    let held = root.folder("in").unwrap();
    std::fs::rename(scratch.at("in"), scratch.at("was")).unwrap();
    std::os::unix::fs::symlink(scratch.0.join("other"), scratch.at("in")).unwrap();

    let (_, meta) = held.file("a.txt").unwrap().unwrap();
    assert_eq!(meta.len, 3);
    assert!(is_missing(&root.folder("in").err().unwrap()));
}

/// A write takes the name once it is whole: one that fails leaves the file as it was and nothing beside it.
#[test]
fn a_write_that_fails_leaves_the_file_as_it_was() {
    struct Broken(usize);
    impl Read for Broken {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.0 == 0 {
                return Err(io::Error::other("the line was cut"));
            }
            self.0 -= 1;
            buf[0] = b'x';
            Ok(1)
        }
    }
    let scratch = Scratch::new("write");
    let context = world(&scratch);
    let resources = context.factory().resource();
    let location = "disk://box/new/folder/a.txt";
    resources.write_from(location, &mut &b"first"[..], Some(5)).unwrap();
    assert!(resources.write_from(location, &mut Broken(3), None).is_err());
    let short = resources.write_from(location, &mut &b"abc"[..], Some(9)).unwrap_err();
    assert!(short.message().contains("ended after 3 bytes"), "{short}");
    assert_eq!(resources.location_bytes(location).unwrap().unwrap(), b"first");
    assert_eq!(std::fs::read_dir(scratch.at("new/folder")).unwrap().count(), 1);
    resources.write_bytes(location, b"second").unwrap();
    assert_eq!(std::fs::read(scratch.at("new/folder/a.txt")).unwrap(), b"second");
}

/// A file that arrives in parts: nothing of it is seen until it is whole, and then the draft itself is the file.
#[test]
fn a_draft_is_seen_by_nobody_until_it_has_the_files_name() {
    let scratch = Scratch::new("draft");
    scratch.put("drive/there.txt", "there");
    let context = world(&scratch);
    let resources = context.factory().resource();
    let provider = resources.draft_provider("disk://box/drive").unwrap().unwrap();
    let draft = |key: &str| Draft {
        folder: "disk://box/drive".to_string(),
        key: key.to_string(),
    };
    let add = |key: &str, offset: u64, text: &str| {
        provider.write_draft(&draft(key), offset, &mut |out| {
            out.write_all(text.as_bytes())
                .map_err(|err| Error::new(err.to_string()))
        })
    };
    let place = |key: &str, path: &str, is_new: bool| {
        let source = provider.open_draft(&draft(key)).unwrap().unwrap();
        resources.write_source(&format!("disk://box/drive/{path}"), source, None, is_new)
    };
    assert!(provider.begin_draft(&draft("k1")).unwrap());
    add("k1", 0, "first ").unwrap();
    // a part that was cut off begins again where the last whole one ended
    add("k1", 6, "xx").unwrap();
    add("k1", 6, "second").unwrap();
    assert!(add("k1", 20, "past what is there").is_err());
    assert_eq!(names(resources, "disk://box/drive"), ["there.txt"]);
    assert!(resources.unlisted("disk://box/drive", 10).unwrap().is_empty());
    assert_eq!(resources.tree_size("disk://box/drive").unwrap(), 5);

    // nothing that came to the name since is written over
    let refused = place("k1", "there.txt", true).unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::Conflict);
    assert_eq!(std::fs::read(scratch.at("drive/there.txt")).unwrap(), b"there");
    place("k1", "new/folder/a.txt", true).unwrap();
    assert_eq!(
        std::fs::read(scratch.at("drive/new/folder/a.txt")).unwrap(),
        b"first second"
    );
    assert!(
        provider.open_draft(&draft("k1")).unwrap().is_none(),
        "moved, not copied"
    );
    assert!(add("k1", 0, "gone").is_err());

    assert!(provider.begin_draft(&draft("k2")).unwrap());
    add("k2", 0, "newer").unwrap();
    place("k2", "there.txt", false).unwrap();
    assert_eq!(std::fs::read(scratch.at("drive/there.txt")).unwrap(), b"newer");
    assert!(provider.begin_draft(&draft("k3")).unwrap());
    provider.drop_draft(&draft("k3")).unwrap();
    provider.drop_draft(&draft("k3")).unwrap();
    assert_eq!(std::fs::read_dir(scratch.at("drive")).unwrap().count(), 2);
    for refused in ["", "../k", "a/b", "a.b"] {
        assert!(provider.begin_draft(&draft(refused)).is_err(), "{refused:?}");
    }
}

/// The changes of the drive services: a move into the drive's trash and back, and a delete for good, which takes what is
/// not shown too, links themselves and never what they lead to.
#[test]
fn a_change_set_moves_to_the_trash_and_deletes_whole_folders() {
    let scratch = Scratch::new("changes");
    scratch.put("drive/album/one.jpg", "one");
    scratch.put("drive/album/.hidden", "hidden");
    scratch.put("drive/two.jpg", "two");
    std::fs::write(scratch.0.join("outside.txt"), "outside").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&scratch.0, scratch.at("drive/album/link")).unwrap();
    let context = world(&scratch);
    let resources = context.factory().resource();
    let apply = |change: ResourceChange| {
        let outcome = resources.apply_change_set("disk://box/drive", &[change], None).unwrap();
        outcome.failures.into_iter().map(|(_, why)| why).collect::<String>()
    };
    let shift = |from: &str, to: &str| ResourceChange::Move {
        from: from.to_string(),
        to: to.to_string(),
    };
    assert_eq!(apply(shift("album", ".trash/T1/album")), "");
    assert_eq!(names(resources, "disk://box/drive"), ["two.jpg"]);
    // it takes room until it is deleted
    assert_eq!(resources.tree_size("disk://box/drive").unwrap(), 6);
    assert_eq!(resources.tree_file_count("disk://box/drive").unwrap(), 2);
    assert_eq!(apply(shift(".trash/T1/album", "album")), "");
    assert_eq!(names(resources, "disk://box/drive/album"), ["one.jpg"]);
    assert!(apply(shift("two.jpg", "album/one.jpg")).contains("already"));
    assert!(resources
        .rename("disk://box/drive/two.jpg", "disk://box/drive/album/one.jpg")
        .is_err());
    let delete = ResourceChange::Delete {
        path: "album".to_string(),
    };
    assert_eq!(apply(delete), "");
    assert!(!scratch.at("drive/album").exists());
    assert_eq!(std::fs::read(scratch.0.join("outside.txt")).unwrap(), b"outside");
}

/// A read only root is read as any and refuses each change, in words that name it.
#[test]
fn a_read_only_root_refuses_every_change() {
    let scratch = Scratch::new("read-only");
    scratch.put("a.txt", "text");
    let context = world(&scratch);
    let resources = context.factory().resource();
    assert_eq!(resources.location_text("disk://shelf/a.txt").unwrap(), "text");
    let deleted = ResourceChange::Delete {
        path: "a.txt".to_string(),
    };
    let set = resources.apply_change_set("disk://shelf", &[deleted], None).unwrap();
    let refused = [
        resources
            .write_bytes("disk://shelf/a.txt", b"x")
            .unwrap_err()
            .to_string(),
        resources
            .write_from("disk://shelf/b.txt", &mut io::empty(), None)
            .unwrap_err()
            .to_string(),
        resources.make_directory("disk://shelf/new").unwrap_err().to_string(),
        resources
            .rename("disk://shelf/a.txt", "disk://shelf/b.txt")
            .unwrap_err()
            .to_string(),
        resources.delete("disk://shelf/a.txt").unwrap_err().to_string(),
        set.failures[0].1.clone(),
    ];
    for why in refused {
        assert_eq!(why, "This storage is read only: shelf");
    }
    assert!(resources.storage_read_only("disk://shelf").unwrap());
    assert!(!resources.storage_read_only("disk://box").unwrap());
}

/// A storage this server does not have is no file that is not there, and says so by its name, never by its path.
#[test]
fn a_storage_that_is_not_here_is_told_from_a_file_that_is_not_there() {
    let scratch = Scratch::new("away");
    let context = world(&scratch);
    let resources = context.factory().resource();
    for name in ["away", "near", "unknown"] {
        let location = format!("disk://{name}/a/b.txt");
        let expected = format!("This storage is not available here: {name}");
        for err in [
            resources.stat(&location).unwrap_err(),
            resources.last_change(&location).unwrap_err(),
            resources.list(&location).unwrap_err(),
            resources.open(&location).err().unwrap(),
            resources.tree_size(&location).unwrap_err(),
            resources.content_address(&location).unwrap_err(),
        ] {
            assert_eq!((err.kind(), err.message()), (ErrorKind::Unavailable, expected.as_str()));
        }
        let status = resources.storage_status(&location).unwrap();
        assert_eq!(status.unavailable, Some(expected));
    }
    assert_eq!(resources.stat("disk://box/a/b.txt").unwrap(), None);
    let there = resources.storage_status("disk://box/a/b.txt").unwrap();
    assert_eq!(there, StorageStatus::default());
    let missing = resources.list("disk://box/a").unwrap_err();
    assert_eq!(missing.kind(), ErrorKind::NotFound);
    let root = scratch.0.display().to_string();
    assert!(!missing.message().contains(&root));
    // `near` has no absolute path, so it is no root
    let roots = disk_roots(context.factory());
    let shown: Vec<_> = roots
        .iter()
        .map(|root| (root.name.as_str(), root.read_only, root.available))
        .collect();
    assert_eq!(
        shown,
        [("away", false, false), ("box", false, true), ("shelf", true, true)]
    );
    assert_eq!(roots[0].space, None);
    #[cfg(unix)]
    assert!(roots[1]
        .space
        .is_some_and(|space| space.total > 0 && space.total >= space.available));
    // the conf is read again after a reload
    context.factory().replace_conf("<moqui-conf/>".to_string());
    assert!(resources.stat("disk://box/a/b.txt").is_err());
}

/// Two roots of the conf that are one folder have the same places, whatever they are called.
#[test]
fn locations_are_compared_by_where_they_are_on_the_disk() {
    let scratch = Scratch::new("within");
    scratch.put("films/a/b.txt", "b");
    let context = world(&scratch);
    let within = |location: &str, folder: &str| is_within(context.factory(), location, folder).unwrap();
    assert!(within("disk://box/films/a", "disk://shelf/films"));
    assert!(within("disk://box/films", "disk://shelf/films"));
    assert!(!within("disk://shelf/films", "disk://box/films/a"));
    // one that is not there yet, too
    assert!(within("disk://box/new/one", "disk://shelf/new"));
    assert!(!within("disk://box/films", "disk://shelf/film"));
    assert!(!within("disk://box/films", "disk://unknown"));
    assert!(is_within(context.factory(), "disk://box", "dbresource://box").is_err());
}

/// A file is pinned by its size and time: one changed to as many bytes answers 409, and an open one is not read on.
#[test]
fn a_changed_file_of_the_same_size_is_another_content() {
    use crate::web::{send_pinned_response, FileDisposition, Pinned};
    let scratch = Scratch::new("tag");
    scratch.put("a.txt", "one");
    let past = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
    let set_time = |path: PathBuf, time| {
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(time)
    };
    set_time(scratch.at("a.txt"), past).unwrap();
    let _lock = crate::user::session::cookie_property_lock();
    moqui_lib::env::set_property(
        "moqui_conf__webapp_list__webapp__WEBROOT__session_config__cookie_key",
        base64::Engine::encode(&base64::engine::general_purpose::STANDARD, [7; 32]),
    );
    let context = world(&scratch);
    let resources = context.factory().resource();
    let location = "disk://box/a.txt";
    let address = resources.content_address(location).unwrap().unwrap();
    let opened = resources.open(location).unwrap().unwrap();
    assert_eq!((address.kind.name(), address.size), ("file-time", 3));
    assert_eq!(opened.source.tag(), Some(address.tag.clone()));
    assert!(!resources.supports_version(location));

    let pinned = |method: &str| {
        let _web = crate::web::install(Default::default());
        crate::web::set_conditional(&crate::web::WebRequest::new(method, "/f"));
        let file = resources.open(location).unwrap().unwrap();
        let sent = send_pinned_response(&file, "a.txt", FileDisposition::Inline, &address.tag, address.size).unwrap();
        let response = crate::web::take_response();
        // the name that an address has too, and not its size and time
        let name = super::public_tag(&address.tag).unwrap();
        assert!(name.starts_with("file-") && name.len() == 37, "{name}");
        assert!(response.header("ETag").is_none_or(|etag| etag == format!("\"{name}\"")));
        (sent, response.status)
    };
    assert_eq!(pinned("GET"), (Pinned::Sent, 200));

    // one put in its place: the open one is still the file it was
    resources.write_bytes(location, b"two").unwrap();
    assert_eq!(read_all(opened.source.as_ref()).unwrap(), b"one");
    assert_eq!(pinned("GET"), (Pinned::Changed, 409));

    // written in place, as another program may
    let opened = resources.open(location).unwrap().unwrap();
    std::fs::write(scratch.at("a.txt"), "six").unwrap();
    set_time(scratch.at("a.txt"), past).unwrap();
    let err = opened.source.read_at(0, 2).unwrap_err();
    assert!(err.message().contains("changed while it was read"), "{err}");
}

/// Two files of one size and time, as of a camera's burst on a card, that swap their names: each name has another tag, by which
/// nobody who was given one is sent the other. One that is open goes on under a new name, or with new rights.
#[cfg(unix)]
#[test]
fn files_of_one_size_and_time_that_swap_names_have_other_tags() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new("swap");
    let past = std::time::SystemTime::now() - Duration::from_secs(60);
    for (path, text) in [("1.tif", "one"), ("2.tif", "two")] {
        scratch.put(path, text);
        let file = File::options().write(true).open(scratch.at(path)).unwrap();
        file.set_modified(past).unwrap();
    }
    let context = world(&scratch);
    let resources = context.factory().resource();
    let tags = || {
        ["1.tif", "2.tif"].map(|path| {
            let location = format!("disk://box/{path}");
            let tag = resources.content_address(&location).unwrap().unwrap().tag;
            assert_eq!(
                resources.open(&location).unwrap().unwrap().source.tag(),
                Some(tag.clone())
            );
            tag
        })
    };
    let before = tags();
    // the same at every look
    assert_eq!(tags(), before);
    assert!(before.iter().all(|tag| is_marked(tag)));
    assert!(is_marked("disk-3--5-7") && !is_marked("disk-3-5") && !is_marked("disk-3--5"));
    let opened = resources.open("disk://box/1.tif").unwrap().unwrap();
    // past the tick that the files were made in
    std::thread::sleep(Duration::from_millis(50));
    for (from, to) in [("1.tif", "3.tif"), ("2.tif", "1.tif"), ("3.tif", "2.tif")] {
        std::fs::rename(scratch.at(from), scratch.at(to)).unwrap();
    }
    let after = tags();
    assert!(before.iter().all(|tag| !after.contains(tag)), "{before:?} {after:?}");
    std::fs::set_permissions(scratch.at("2.tif"), std::fs::Permissions::from_mode(0o640)).unwrap();
    assert_eq!(read_all(opened.source.as_ref()).unwrap(), b"one");
}

/// A walk gives what a listing shows, with the tag a response is pinned to, and nothing hidden, also by a cursor.
#[cfg(unix)]
#[test]
fn a_walk_gives_the_files_that_are_shown() {
    use crate::resource::walk::WalkRequest;
    use std::os::unix::ffi::OsStrExt;
    let scratch = Scratch::new("walk");
    for path in [
        "films/b.mp4",
        "films/a/1.mp4",
        "films/.hidden/x",
        "films/.trash/T1/x",
        "films/n#1.mp4",
    ] {
        scratch.put(path, path);
    }
    std::os::unix::fs::symlink(&scratch.0, scratch.at("films/up")).unwrap();
    // a name that is no text, which macOS does not take
    let odd = std::fs::write(scratch.at("films").join(std::ffi::OsStr::from_bytes(b"\xff.mp4")), "x").is_ok();
    assert!(odd || cfg!(target_os = "macos"));
    let context = world(&scratch);
    let resources = context.factory().resource();
    let walk = |location: &str, after: Option<&str>| {
        let request = WalkRequest {
            after: after.map(str::to_string),
            ..WalkRequest::default()
        };
        resources.walk_changes(location, &request)
    };
    let page = walk("disk://shelf/films", None).unwrap();
    let paths: Vec<_> = page.files.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(
        (paths, &page.after, page.problems.len()),
        (vec!["b.mp4", "a/1.mp4"], &None, 1 + usize::from(odd))
    );
    let address = resources.content_address("disk://box/films/b.mp4").unwrap().unwrap();
    assert_eq!(
        (page.files[0].size, page.files[0].tag.clone()),
        (Some(11), Some(address.tag))
    );
    assert!(page.files[0].date.is_some());
    // a cursor somebody made up: what is hidden is no folder of the walk
    let mark = first_mark(resources, "disk://box/films");
    let made_up = walk("disk://box/films", Some(&format!("{mark}:.hidden/"))).unwrap();
    assert!(made_up.files.iter().all(|file| !file.path.contains("hidden")));
    assert_eq!(
        walk("disk://box/films", Some("a/")).unwrap_err().kind(),
        ErrorKind::BadRequest
    );
    assert_eq!(walk("disk://box/none", None).unwrap_err().kind(), ErrorKind::NotFound);
    assert_eq!(
        walk("disk://away/films", None).unwrap_err().kind(),
        ErrorKind::Unavailable
    );
}

/// The mark before the place in the cursors of a walk.
#[cfg(unix)]
fn first_mark(resources: &ResourceFacade, location: &str) -> String {
    let request = crate::resource::walk::WalkRequest {
        limit: Some(1),
        ..Default::default()
    };
    let after = resources.walk_changes(location, &request).unwrap().after.unwrap();
    after.split_once(':').unwrap().0.to_string()
}

/// A walk goes on only in the folder it began in: with another in its place, as when a disk is mounted there or taken away,
/// it is an error that says so, and never a walk at its end.
#[cfg(unix)]
#[test]
fn a_walk_does_not_go_on_in_another_folder() {
    use crate::resource::walk::WalkRequest;
    let scratch = Scratch::new("remounted");
    for path in ["films/a/1.mp4", "films/a/2.mp4", "films/b/1.mp4"] {
        scratch.put(path, path);
    }
    let context = world(&scratch);
    let resources = context.factory().resource();
    let walk = |after: Option<&String>| {
        let request = WalkRequest {
            after: after.cloned(),
            limit: Some(1),
            ..WalkRequest::default()
        };
        resources.walk_changes("disk://box/films", &request)
    };
    let first = walk(None).unwrap();
    assert_eq!(first.files[0].path, "a/1.mp4");
    // a folder of it that goes away is told
    std::fs::rename(scratch.at("films/a"), scratch.at("films/0")).unwrap();
    let page = walk(first.after.as_ref()).unwrap();
    assert_eq!(
        (page.problems[0].path.as_str(), page.problems[0].is_folder),
        ("a", true)
    );
    // its storage, or the folder itself: what is there now is empty, and is not what was walked
    for place in [scratch.at(""), scratch.at("films")] {
        std::fs::rename(&place, scratch.0.join("away")).unwrap();
        std::fs::create_dir_all(scratch.at("films")).unwrap();
        let err = walk(first.after.as_ref()).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Unavailable, "{err}");
        std::fs::remove_dir_all(&place).unwrap();
        std::fs::rename(scratch.0.join("away"), &place).unwrap();
    }
    assert!(walk(first.after.as_ref()).is_ok());
}

/// A file that takes the place of another is open to those the other was, and an old draft goes with the next write.
#[cfg(unix)]
#[test]
fn a_write_keeps_the_mode_and_takes_old_drafts_away() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new("mode");
    scratch.put("a.txt", "one");
    scratch.put(".moqui-write-old", "left");
    scratch.put(".moqui-write-new", "being written");
    scratch.put(".other", "not ours");
    let mode = |path: &str| std::fs::metadata(scratch.at(path)).unwrap().permissions().mode() & 0o777;
    std::fs::set_permissions(scratch.at("a.txt"), std::fs::Permissions::from_mode(0o640)).unwrap();
    let past = std::time::SystemTime::now() - DRAFT_AGE - Duration::from_secs(60);
    for path in [".moqui-write-old", ".other"] {
        let file = File::options().write(true).open(scratch.at(path)).unwrap();
        file.set_modified(past).unwrap();
    }
    let context = world(&scratch);
    let resources = context.factory().resource();
    resources.write_bytes("disk://box/a.txt", b"two").unwrap();
    assert_eq!(
        (std::fs::read(scratch.at("a.txt")).unwrap(), mode("a.txt")),
        (b"two".to_vec(), 0o640)
    );
    let mut left: Vec<_> = std::fs::read_dir(scratch.at(""))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    left.sort();
    assert_eq!(left, [".moqui-write-new", ".other", "a.txt"]);
    let mut unlisted = resources.unlisted("disk://box", 10).unwrap();
    unlisted.sort();
    assert_eq!(unlisted, [(".other".to_string(), "a hidden name")]);
}
