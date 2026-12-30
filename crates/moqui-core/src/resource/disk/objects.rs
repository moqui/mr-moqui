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

//! Content on the disk by its SHA-256, in the layout git-lfs has in a repository: `lfs/objects/aa/bb/<sha256>` in a
//! folder ([`ObjectFiles`]). The Git LFS objects of a repository on disk are kept so
//! (docs/interfaces/Git-Hosting.md, "Large files"); who has which object is for the caller's records.
//!
//! - **An id is a name only once it is 64 hex digits.** Any other is an error before a path is made of it.
//! - **Beneath the folder.** Every step below it is taken in the open folder above, never through a link
//!   ([`super::beneath`]): a link put in the place of `lfs`, or of a folder or file in it, is not followed.
//! - **Whole or not there.** What is written goes to a new name in `lfs/objects` ([`WRITING`]), so on the disk the
//!   object will be on, is checked by its hash and size and forced onto the disk, and only then takes its name. A
//!   write that fails takes its file away; what a server that ended in the middle left goes with
//!   [`ObjectFiles::sweep`].
//! - **The time of a file is when it was last asked for by a writer** ([`ObjectFiles::freshen`]), which a collection
//!   goes by.
//!
//! The errors are the file system's own, so a caller can tell a full disk ([`is_full`]) from another; [`words`] says one
//! to people, with no path of the disk in it.

use std::fs::File;
use std::io::{self, Read, Write as _};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sha2::{Digest as _, Sha256};

use super::beneath::{is_missing, read_at, Existing, Folder, Kind};
use super::WRITING;
use crate::resource::blob::is_blob_id;
use crate::resource::source::ByteSource;

/// The folders of the objects, from the one that is given.
const OBJECTS: [&str; 2] = ["lfs", "objects"];

/// The bytes one read of a check takes.
const CHECK_WINDOW: usize = 1024 * 1024;

/// What an error says to people: never a path of the disk.
#[must_use]
pub fn words(err: &io::Error) -> String {
    super::said(err).1
}

/// Whether the error says that the disk has no room.
#[must_use]
pub fn is_full(err: &io::Error) -> bool {
    matches!(err.kind(), io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded)
}

/// The content is not what it was to be: another hash or size.
fn not_it(why: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

fn checked(id: &str) -> io::Result<()> {
    if is_blob_id(id) {
        return Ok(());
    }
    Err(io::Error::new(io::ErrorKind::InvalidInput, "not the id of an object"))
}

fn hex(hash: Sha256) -> String {
    moqui_lib::codec::hex_encode(&hash.finalize())
}

fn millis(modified: i128) -> i64 {
    super::millis(modified).unwrap_or(0)
}

/// The files of the objects in a folder. Making one asks nothing of the disk.
#[derive(Clone, Debug)]
pub struct ObjectFiles {
    root: PathBuf,
}

/// An object's file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectFile {
    pub id: String,
    pub size: u64,
    /// When it was written or last freshened, in milliseconds.
    pub modified: i64,
}

/// What reading an object's file whole says of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Condition {
    Good,
    Missing,
    /// Another size, or other content than its name says.
    Damaged,
}

impl ObjectFiles {
    /// The objects in the folder `root`, a path of the server's own.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// The path of the object `id`, for the server's log.
    #[must_use]
    pub fn path(&self, id: &str) -> PathBuf {
        let mut path = self.root.clone();
        path.extend(OBJECTS);
        if is_blob_id(id) {
            path.extend([&id[..2], &id[2..4], id]);
        }
        path
    }

    /// The folder at `parts` below the root; `None` when it is not there, or a link is in the place of one.
    fn folder(&self, parts: &[&str]) -> io::Result<Option<Folder>> {
        let mut folder = match Folder::root(&self.root) {
            Ok(folder) => folder,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err),
        };
        for part in parts {
            folder = match folder.folder(part) {
                Ok(below) => below,
                Err(err) if is_missing(&err) => return Ok(None),
                Err(err) => return Err(err),
            };
        }
        Ok(Some(folder))
    }

    /// The folder at `parts` below the root, made with those above it where it is not there. The root itself is not made.
    fn folder_made(&self, parts: &[&str]) -> io::Result<Folder> {
        let mut folder = Folder::root(&self.root)?;
        for part in parts {
            let below = match folder.folder(part) {
                Err(err) if err.kind() == io::ErrorKind::NotFound => {
                    match folder.make_folder(part) {
                        Ok(()) => folder.sync(),
                        // another made it just now
                        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
                        Err(err) => return Err(err),
                    }
                    folder.folder(part)
                }
                found => found,
            };
            folder = below.map_err(|err| {
                if is_missing(&err) {
                    io::Error::other("a folder of the large files is a link, or no folder")
                } else {
                    err
                }
            })?;
        }
        Ok(folder)
    }

    /// The folder the object `id` is in.
    fn folder_of(&self, id: &str) -> io::Result<Option<Folder>> {
        checked(id)?;
        self.folder(&[OBJECTS[0], OBJECTS[1], &id[..2], &id[2..4]])
    }

    fn folder_for(&self, id: &str) -> io::Result<Folder> {
        checked(id)?;
        self.folder_made(&[OBJECTS[0], OBJECTS[1], &id[..2], &id[2..4]])
    }

    fn file(&self, id: &str) -> io::Result<Option<(File, super::beneath::Meta)>> {
        let Some(folder) = self.folder_of(id)? else {
            return Ok(None);
        };
        match folder.file(id) {
            Err(err) if is_missing(&err) => Ok(None),
            found => found,
        }
    }

    /// The file of the object `id`, when there is one.
    ///
    /// # Errors
    ///
    /// The disk does not answer or refuses, or `id` is no object id; so for the others.
    pub fn stat(&self, id: &str) -> io::Result<Option<ObjectFile>> {
        let Some(folder) = self.folder_of(id)? else {
            return Ok(None);
        };
        Ok(folder
            .meta(id)?
            .filter(|meta| meta.kind == Kind::File)
            .map(|meta| ObjectFile {
                id: id.to_string(),
                size: meta.len,
                modified: millis(meta.modified),
            }))
    }

    /// The content of the object `id` of `size` bytes, read by range from the file that is open from here on; `None`
    /// when it is not there. A file of another size is an error.
    pub fn open(&self, id: &str, size: u64) -> io::Result<Option<Arc<dyn ByteSource>>> {
        let Some((file, meta)) = self.file(id)? else {
            return Ok(None);
        };
        if meta.len != size {
            return Err(not_it(format!("the file has {} bytes, not {size}", meta.len)));
        }
        Ok(Some(Arc::new(ObjectSource {
            file,
            size,
            id: id.to_string(),
        })))
    }

    /// Note that a writer needs the object `id` of `size` bytes again, so a collection keeps it for a while. False when
    /// no such file is there, or the time could not be set: the caller then stores the content again.
    pub fn freshen(&self, id: &str, size: u64) -> io::Result<bool> {
        let Some(folder) = self.folder_of(id)? else {
            return Ok(false);
        };
        let file = match folder.file_to_write(id) {
            Ok(Some(file)) => file,
            Ok(None) => return Ok(false),
            Err(err) if is_missing(&err) => return Ok(false),
            Err(err) => return Err(err),
        };
        if Folder::file_meta(&file)?.len != size {
            return Ok(false);
        }
        if let Err(err) = file.set_modified(SystemTime::now()) {
            tracing::warn!("cannot set the time of {}: {err}", self.path(id).display());
            return Ok(false);
        }
        Ok(true)
    }

    /// Read the object `id` whole and compare it with its name and `size`.
    pub fn check(&self, id: &str, size: u64) -> io::Result<Condition> {
        let Some((mut file, meta)) = self.file(id)? else {
            return Ok(Condition::Missing);
        };
        if meta.len != size {
            return Ok(Condition::Damaged);
        }
        let mut hash = Sha256::new();
        let mut buf = vec![0u8; CHECK_WINDOW];
        loop {
            match file.read(&mut buf) {
                Ok(0) => break,
                Ok(count) => hash.update(&buf[..count]),
                Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                Err(err) => return Err(err),
            }
        }
        Ok(if hex(hash) == id {
            Condition::Good
        } else {
            Condition::Damaged
        })
    }

    /// The bytes the disk of the folder has left; `None` where the system does not say.
    #[must_use]
    pub fn available(&self) -> Option<u64> {
        crate::context::resources::space_of(&self.root).map(|(_, available)| available)
    }

    /// The bytes the disk of the folder has in all, and those it has left; `None` where the system does not say.
    #[must_use]
    pub fn space(&self) -> Option<(u64, u64)> {
        crate::context::resources::space_of(&self.root)
    }

    /// Whether the folder `other` is on the same disk.
    #[must_use]
    pub fn is_on_the_disk_of(&self, other: &std::path::Path) -> bool {
        let both = [(String::new(), self.root.clone()), (String::new(), other.to_path_buf())];
        other.is_dir() && crate::context::resources::filesystems(&both).len() == 1
    }

    /// An error of the kind of a full disk when `size` more bytes would leave the disk fewer than `reserve`.
    pub fn room_for(&self, size: u64, reserve: u64) -> io::Result<()> {
        if reserve > 0
            && self
                .available()
                .is_some_and(|available| available < size.saturating_add(reserve))
        {
            return Err(io::ErrorKind::StorageFull.into());
        }
        Ok(())
    }

    /// Begin an object whose content comes now, at most `max` bytes.
    pub fn begin(&self, max: u64) -> io::Result<ObjectWriter> {
        let folder = self.folder_made(&OBJECTS)?;
        let name = format!("{WRITING}{}", moqui_lib::private_fs::random_suffix()?);
        let file = folder.create(&name)?;
        Ok(ObjectWriter {
            draft: Draft {
                files: self.clone(),
                folder,
                name,
                live: true,
            },
            file,
            hash: Sha256::new(),
            received: 0,
            max,
        })
    }

    /// Store what `input` gives, of `size` bytes and the hash `id` where they are known: an object that has no name yet.
    pub fn receive(&self, input: &mut dyn Read, id: Option<&str>, size: Option<u64>) -> io::Result<Arrived> {
        let mut writer = self.begin(size.unwrap_or(u64::MAX))?;
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            match input.read(&mut buf) {
                Ok(0) => break,
                Ok(count) => writer.write(&buf[..count])?,
                Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                Err(err) => return Err(err),
            }
        }
        writer.finish(id, size)
    }

    /// Have the object `id` of `size` bytes that `other` has: the same file under a second name, where the two are on
    /// one disk that can, else a copy, checked as any object. False when `other` has none of that size.
    pub fn take_from(&self, other: &Self, id: &str, size: u64) -> io::Result<bool> {
        let Some(from) = other.folder_of(id)? else {
            return Ok(false);
        };
        if !from
            .meta(id)?
            .is_some_and(|meta| meta.kind == Kind::File && meta.len == size)
        {
            return Ok(false);
        }
        let objects = self.folder_made(&OBJECTS)?;
        let draft = Draft {
            files: self.clone(),
            folder: objects,
            name: format!("{WRITING}{}", moqui_lib::private_fs::random_suffix()?),
            live: true,
        };
        if from.link(id, &draft.folder, &draft.name).is_ok() {
            draft.take(id)?;
            if self.freshen(id, size)? {
                return Ok(true);
            }
            // a file this server may read and not change: a copy of its own
        } else {
            draft.forget();
        }
        let Some((mut file, _)) = other.file(id)? else {
            return Ok(false);
        };
        self.receive(&mut file, Some(id), Some(size))?.place()?;
        Ok(true)
    }

    /// Take the object `id` away; false when it was not there.
    pub fn remove(&self, id: &str) -> io::Result<bool> {
        let Some(folder) = self.folder_of(id)? else {
            return Ok(false);
        };
        match folder.remove_file(id) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(err) => return Err(err),
        }
        folder.sync();
        drop(folder);
        // its folders go when they are empty
        if let Some(above) = self.folder(&[OBJECTS[0], OBJECTS[1], &id[..2]])? {
            let empty = above.remove_folder(&id[2..4]).is_ok();
            drop(above);
            if let Some(objects) = self.folder(&OBJECTS)?.filter(|_| empty) {
                let _ = objects.remove_folder(&id[..2]);
            }
        }
        Ok(true)
    }

    /// Each object's file, to `take`, until it answers false. What is no object in these folders is passed over.
    pub fn each(&self, take: &mut dyn FnMut(ObjectFile) -> bool) -> io::Result<()> {
        let Some(objects) = self.folder(&OBJECTS)? else {
            return Ok(());
        };
        for first in short_names(&objects)? {
            let above = match objects.folder(&first) {
                Err(err) if is_missing(&err) => continue,
                opened => opened?,
            };
            for second in short_names(&above)? {
                let folder = match above.folder(&second) {
                    Err(err) if is_missing(&err) => continue,
                    opened => opened?,
                };
                let mut ids = Vec::new();
                folder.names(|name| {
                    if name.whole
                        && name.kind == Kind::File
                        && is_blob_id(&name.text)
                        && name.text.starts_with(&first)
                        && name.text[2..].starts_with(&second)
                    {
                        ids.push(name.text);
                    }
                    true
                })?;
                for id in ids {
                    let Some(meta) = folder.meta(&id)?.filter(|meta| meta.kind == Kind::File) else {
                        continue;
                    };
                    let found = ObjectFile {
                        id,
                        size: meta.len,
                        modified: millis(meta.modified),
                    };
                    if !take(found) {
                        return Ok(());
                    }
                }
            }
        }
        Ok(())
    }

    /// Take away what a server that ended in the middle of a write left, untouched for `age` (another server on the same
    /// disk may be writing the others now): how many files.
    pub fn sweep(&self, age: Duration) -> io::Result<usize> {
        let Some(objects) = self.folder(&OBJECTS)? else {
            return Ok(0);
        };
        let mut drafts = Vec::new();
        objects.names(|name| {
            if name.whole && name.kind == Kind::File && name.text.starts_with(WRITING) {
                drafts.push(name.text);
            }
            true
        })?;
        let before = SystemTime::now()
            .checked_sub(age)
            .and_then(|at| at.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |at| i128::try_from(at.as_nanos()).unwrap_or(0));
        let mut gone = 0;
        for draft in drafts {
            if !matches!(objects.meta(&draft), Ok(Some(meta)) if meta.modified < before) {
                continue;
            }
            match objects.remove_file(&draft) {
                Ok(()) => gone += 1,
                Err(err) => tracing::warn!(
                    "the file {draft} of an upload that never ended is not taken away in {}: {err}",
                    self.path("").display()
                ),
            }
        }
        Ok(gone)
    }
}

/// The folders of two hex digits in a folder.
fn short_names(folder: &Folder) -> io::Result<Vec<String>> {
    let mut found = Vec::new();
    folder.names(|name| {
        let digits = |text: &str| text.len() == 2 && text.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
        if name.whole && name.kind == Kind::Folder && digits(&name.text) {
            found.push(name.text);
        }
        true
    })?;
    found.sort();
    Ok(found)
}

/// A file with a name nobody looks for, taken away when it is dropped before it is given one.
struct Draft {
    files: ObjectFiles,
    folder: Folder,
    name: String,
    live: bool,
}

impl Draft {
    /// Give it the name of the object `id`, over what has it: content by its hash is the same content, or was damaged.
    fn take(mut self, id: &str) -> io::Result<()> {
        let folder = self.files.folder_for(id)?;
        self.folder.rename(&self.name, &folder, id, Existing::Replace)?;
        folder.sync();
        // a second name of the file that has the name already stays as it is, so it is taken away
        self.live = self.folder.meta(&self.name)?.is_some();
        Ok(())
    }

    /// It was never made.
    fn forget(mut self) {
        self.live = false;
    }
}

impl Drop for Draft {
    fn drop(&mut self) {
        if !self.live {
            return;
        }
        if let Err(err) = self.folder.remove_file(&self.name) {
            if err.kind() != io::ErrorKind::NotFound {
                tracing::warn!(
                    "the file {} of an upload that failed is left in {}: {err}",
                    self.name,
                    self.files.path("").display()
                );
            }
        }
    }
}

/// An object being written. Dropped before [`ObjectWriter::finish`], it takes away what it wrote.
pub struct ObjectWriter {
    // the file is closed before the draft takes it away: Windows has it so
    file: File,
    draft: Draft,
    hash: Sha256,
    received: u64,
    max: u64,
}

impl ObjectWriter {
    /// Add `bytes`; an error of the kind [`io::ErrorKind::FileTooLarge`] past the limit.
    pub fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.received = self.received.saturating_add(bytes.len() as u64);
        if self.received > self.max {
            return Err(io::Error::new(
                io::ErrorKind::FileTooLarge,
                format!("the content is over {} bytes", self.max),
            ));
        }
        self.hash.update(bytes);
        self.file.write_all(bytes)
    }

    /// Check the content against its hash `id` and `size`, where they are known, and force it onto the disk.
    pub fn finish(self, id: Option<&str>, size: Option<u64>) -> io::Result<Arrived> {
        let Self {
            file,
            draft,
            hash,
            received,
            ..
        } = self;
        let found = hex(hash);
        if let Some(size) = size.filter(|size| *size != received) {
            return Err(not_it(format!("the content is {received} bytes, not {size}")));
        }
        if let Some(id) = id.filter(|id| *id != found) {
            return Err(not_it(format!("the content's SHA-256 is {found}, not {id}")));
        }
        file.sync_all()?;
        Ok(Arrived {
            draft,
            id: found,
            size: received,
        })
    }
}

/// An object that is whole and on the disk, and has no name yet: nobody finds it before [`Arrived::place`]. Dropped, it is
/// taken away.
pub struct Arrived {
    draft: Draft,
    pub id: String,
    pub size: u64,
}

impl Arrived {
    /// Its content, for a look at it before it is placed.
    pub fn source(&self) -> io::Result<Arc<dyn ByteSource>> {
        let (file, meta) = self
            .draft
            .folder
            .file(&self.draft.name)?
            .filter(|(_, meta)| meta.len == self.size)
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        Ok(Arc::new(ObjectSource {
            file,
            size: meta.len,
            id: self.id.clone(),
        }))
    }

    /// Give it its name, over a file that has it already.
    pub fn place(self) -> io::Result<()> {
        self.draft.take(&self.id)
    }
}

/// An object's open file: another that takes its name, or a removal, does not change what is read.
struct ObjectSource {
    file: File,
    size: u64,
    id: String,
}

impl ByteSource for ObjectSource {
    fn len(&self) -> u64 {
        self.size
    }

    fn tag(&self) -> Option<String> {
        Some(format!("sha256-{}", self.id))
    }

    fn read_at(&self, offset: u64, max: usize) -> Result<Vec<u8>, moqui_lib::error::Error> {
        let failed = |why: &str| moqui_lib::error::Error::new(format!("the large file {}: {why}", self.id));
        if offset >= self.size {
            return Ok(Vec::new());
        }
        let want = usize::try_from((self.size - offset).min(max as u64)).unwrap_or(max);
        let mut buf = vec![0u8; want];
        let mut filled = 0;
        while filled < want {
            match read_at(&self.file, &mut buf[filled..], offset + filled as u64) {
                Ok(0) => return Err(failed("its file was cut short")),
                Ok(count) => filled += count,
                Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                Err(err) => return Err(failed(&words(&err))),
            }
        }
        Ok(buf)
    }
}

#[cfg(test)]
#[path = "objects_tests.rs"]
mod tests;
