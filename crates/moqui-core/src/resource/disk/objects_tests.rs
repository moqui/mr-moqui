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
use crate::resource::blob::blob_id;

/// A folder under `target/`, taken away when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-scratch")
            .join(format!("objects-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path.canonicalize().unwrap())
    }

    /// The objects of a folder in it.
    fn files(&self, name: &str) -> ObjectFiles {
        std::fs::create_dir_all(self.0.join(name)).unwrap();
        ObjectFiles::new(self.0.join(name))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn put(files: &ObjectFiles, content: &[u8]) -> String {
    let id = blob_id(content);
    let arrived = files
        .receive(&mut &content[..], Some(&id), Some(content.len() as u64))
        .unwrap();
    arrived.place().unwrap();
    id
}

fn ids(files: &ObjectFiles) -> Vec<String> {
    let mut found = Vec::new();
    files
        .each(&mut |file| {
            found.push(file.id);
            true
        })
        .unwrap();
    found
}

/// What is in `lfs/objects` beside the folders of the objects.
fn drafts(files: &ObjectFiles) -> usize {
    std::fs::read_dir(files.path("")).map_or(0, |entries| {
        entries
            .flatten()
            .filter(|entry| entry.file_type().unwrap().is_file())
            .count()
    })
}

#[test]
fn an_object_is_in_the_layout_of_git_lfs_and_is_read_by_range() {
    let scratch = Scratch::new("layout");
    let files = scratch.files("a.git");
    let content: Vec<u8> = (0..700_000u32).map(|n| (n * 31 % 251) as u8).collect();
    let id = blob_id(&content);
    assert_eq!(files.stat(&id).unwrap(), None);
    assert_eq!(files.check(&id, 700_000).unwrap(), Condition::Missing);

    // with no name it is read, by who received it, and is no object yet
    let arrived = files.receive(&mut &content[..], None, None).unwrap();
    assert_eq!((arrived.id.as_str(), arrived.size), (id.as_str(), 700_000));
    assert_eq!(
        arrived.source().unwrap().read_at(699_990, 100).unwrap(),
        content[699_990..]
    );
    assert!(ids(&files).is_empty());
    arrived.place().unwrap();

    let path = scratch
        .0
        .join("a.git/lfs/objects")
        .join(&id[..2])
        .join(&id[2..4])
        .join(&id);
    assert_eq!(files.path(&id), path);
    assert!(std::fs::read(&path).unwrap() == content);
    assert_eq!((ids(&files), drafts(&files)), (vec![id.clone()], 0));
    let source = files.open(&id, 700_000).unwrap().unwrap();
    assert_eq!(source.len(), 700_000);
    assert_eq!(source.tag(), Some(format!("sha256-{id}")));
    assert_eq!(source.read_at(1000, 50).unwrap(), content[1000..1050]);
    assert_eq!(files.check(&id, 700_000).unwrap(), Condition::Good);
    // the same content again is the same object
    assert_eq!(put(&files, &content), id);
    assert_eq!((ids(&files).len(), drafts(&files)), (1, 0));

    assert!(files.remove(&id).unwrap());
    assert!(!files.remove(&id).unwrap());
    assert!(
        !path.parent().unwrap().parent().unwrap().exists(),
        "its empty folders go"
    );
}

#[test]
fn content_that_is_not_what_was_said_is_no_object_and_leaves_nothing() {
    let scratch = Scratch::new("refused");
    let files = scratch.files("a.git");
    let id = blob_id(b"these bytes");
    let refused = [
        files.receive(&mut &b"other bytes"[..], Some(&id), Some(11)),
        files.receive(&mut &b"these"[..], Some(&id), Some(11)),
        files.receive(&mut &b"these bytes and more"[..], Some(&id), Some(11)),
        files.receive(&mut &b"these bytes"[..], Some("../../config"), None),
    ];
    for refused in refused {
        assert!(refused.is_err());
    }
    drop(files.receive(&mut &b"these bytes"[..], Some(&id), Some(11)).unwrap());
    assert_eq!((ids(&files).len(), drafts(&files)), (0, 0));
    // an id is 64 hex digits, whatever is asked
    for name in ["", "../../HEAD", "ABCDEF", &id[..63]] {
        assert!(files.stat(name).is_err(), "{name}");
        assert!(files.open(name, 11).is_err(), "{name}");
        assert!(files.remove(name).is_err(), "{name}");
    }
}

#[test]
fn a_damaged_file_is_told_from_a_good_one() {
    let scratch = Scratch::new("damaged");
    let files = scratch.files("a.git");
    let (short, turned) = (put(&files, b"the first file"), put(&files, b"the other file"));
    std::fs::write(files.path(&short), b"the first").unwrap();
    std::fs::write(files.path(&turned), b"the OTHER file").unwrap();
    assert_eq!(files.check(&short, 14).unwrap(), Condition::Damaged);
    assert_eq!(files.check(&turned, 14).unwrap(), Condition::Damaged);
    let err = files.open(&short, 14).err().unwrap();
    assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    assert!(!files.freshen(&short, 14).unwrap(), "to be sent again");
    // the content sent again takes its place
    assert_eq!(put(&files, b"the first file"), short);
    assert_eq!(files.check(&short, 14).unwrap(), Condition::Good);
}

#[test]
fn an_object_is_given_to_another_folder_and_each_keeps_its_own() {
    let scratch = Scratch::new("given");
    let (parent, fork) = (scratch.files("parent.git"), scratch.files("fork.git"));
    let id = put(&parent, b"a film");
    assert!(fork.take_from(&parent, &id, 6).unwrap());
    assert!(fork.take_from(&parent, &id, 6).unwrap(), "again is the same");
    assert!(!fork.take_from(&parent, &blob_id(b"none"), 4).unwrap());
    assert_eq!((ids(&fork), drafts(&fork)), (vec![id.clone()], 0));
    assert!(parent.remove(&id).unwrap());
    assert_eq!(fork.check(&id, 6).unwrap(), Condition::Good);
}

#[test]
fn a_disk_with_too_little_room_takes_nothing() {
    let scratch = Scratch::new("room");
    let files = scratch.files("a.git");
    if files.available().is_none() {
        return;
    }
    files.room_for(1, 0).unwrap();
    files.room_for(1, 1).unwrap();
    let err = files.room_for(1, u64::MAX).unwrap_err();
    assert!(is_full(&err));
    assert!(!words(&err).is_empty());
}

#[test]
fn what_an_upload_left_goes_once_it_is_old() {
    let scratch = Scratch::new("sweep");
    let files = scratch.files("a.git");
    let id = put(&files, b"kept");
    let mut writer = files.begin(100).unwrap();
    writer.write(b"half").unwrap();
    let left = files.path("").join(format!("{WRITING}left"));
    let file = File::create(&left).unwrap();
    file.set_modified(SystemTime::now() - Duration::from_secs(3 * 24 * 60 * 60))
        .unwrap();
    assert_eq!(files.sweep(Duration::from_secs(24 * 60 * 60)).unwrap(), 1);
    assert!(!left.exists());
    // the one that is being written now is another's
    let arrived = writer.finish(None, None).unwrap();
    assert_eq!(arrived.size, 4);
    drop(arrived);
    assert_eq!((ids(&files), drafts(&files)), (vec![id], 0));
}

#[cfg(unix)]
#[test]
fn a_link_in_the_place_of_a_folder_or_a_file_is_not_followed() {
    let scratch = Scratch::new("links");
    let (files, elsewhere) = (scratch.files("a.git"), scratch.files("b.git"));
    let id = put(&elsewhere, b"elsewhere");
    std::os::unix::fs::symlink(scratch.0.join("b.git/lfs"), scratch.0.join("a.git/lfs")).unwrap();
    assert_eq!(files.stat(&id).unwrap(), None);
    assert!(files.open(&id, 9).unwrap().is_none());
    assert!(ids(&files).is_empty());
    assert!(!files.remove(&id).unwrap());
    assert!(files.begin(10).is_err());
    assert_eq!(ids(&elsewhere), [id]);
}
