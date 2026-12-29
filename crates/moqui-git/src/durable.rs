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

//! What a repository on the disk is given, forced onto the disk before anyone is told it is there. A file written, or
//! moved to its place, is in memory for about half a minute before the system writes it: a server that loses power in
//! that time loses it, or keeps its name with nothing in it, while the database has its rows. gitoxide forces nothing.
//!
//! The order is what matters, as git has it: the bytes of a file, then its name (the directory it is in), and a ref
//! after every object it can reach. A power cut then leaves a ref where it was or where it was moved, never at an
//! object that is not there. So [`FsStore::update_refs`](crate::fs::FsStore) forces the loose objects written since the
//! last time ([`written`]) and the refs' new contents beside them, then moves those to their names, then forces the
//! names; a pack is forced by who puts it in its place (a push, a fetch, gc, which deletes what the new pack has only
//! after that).
//!
//! On Windows a directory cannot be forced, nor a file that is read only, as gitoxide leaves a pack; the rest is.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use gix::ObjectId;
use moqui_core::context::Error;

/// More files than this are forced with everything else of their file system (`syncfs`), where the system can: each file
/// alone waits for the disk.
pub(crate) const MANY: usize = 32;

/// The loose objects of one repository that wait for a ref: with more, they are forced without one.
const MOST_WAITING: usize = 4096;

fn failed(path: &Path, err: &std::io::Error) -> Error {
    Error::new(format!("cannot force {} onto the disk: {err}", path.display()))
}

/// Force the bytes of `path`; one that is not there (a ref that was deleted, an object that is in a pack) is none to force.
pub(crate) fn file(path: &Path) -> Result<(), Error> {
    #[cfg(test)]
    tests::note(tests::What::File, path);
    // Windows forces a file only through a handle that may write it
    let opened = std::fs::OpenOptions::new().read(true).write(cfg!(windows)).open(path);
    match opened.and_then(|file| file.sync_all()) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) if cfg!(windows) && err.kind() == std::io::ErrorKind::PermissionDenied => Ok(()),
        done => done.map_err(|err| failed(path, &err)),
    }
}

/// Force the names in the directory `path`, where the system can.
pub(crate) fn names(path: &Path) -> Result<(), Error> {
    #[cfg(test)]
    tests::note(tests::What::Names, path);
    if cfg!(not(unix)) {
        return Ok(());
    }
    match std::fs::File::open(path).and_then(|dir| dir.sync_all()) {
        // a directory that went with its last ref; a file system that forces no directory
        Err(err)
            if matches!(
                err.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::InvalidInput | std::io::ErrorKind::Unsupported
            ) =>
        {
            Ok(())
        }
        done => done.map_err(|err| failed(path, &err)),
    }
}

/// Force everything of the file system that `root` is on, where the system can; whether it did.
fn all(root: &Path) -> Result<bool, Error> {
    #[cfg(target_os = "linux")]
    {
        #[cfg(test)]
        tests::note(tests::What::All, root);
        let dir = std::fs::File::open(root).map_err(|err| failed(root, &err))?;
        rustix::fs::syncfs(&dir).map_err(|err| failed(root, &err.into()))?;
        Ok(true)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = root;
        Ok(false)
    }
}

/// Force `files` of the repository at `root`, and their names.
pub(crate) fn files(root: &Path, files: &[PathBuf]) -> Result<(), Error> {
    if files.len() > MANY && all(root)? {
        return Ok(());
    }
    files.iter().try_for_each(|path| file(path))?;
    places(root, files)
}

/// Force the bytes of `files` of the repository at `root`, which are about to be moved to their names.
pub(crate) fn bytes(root: &Path, files: &[PathBuf]) -> Result<(), Error> {
    if files.len() > MANY && all(root)? {
        return Ok(());
    }
    files.iter().try_for_each(|path| file(path))
}

/// Force the names of `files`: of each in its directory, and of those up to the repository's, `root`.
pub(crate) fn places(root: &Path, files: &[PathBuf]) -> Result<(), Error> {
    let dirs: BTreeSet<&Path> = files
        .iter()
        .flat_map(|path| path.ancestors().skip(1).take_while(|dir| dir.starts_with(root)))
        .collect();
    if dirs.len() > MANY && all(root)? {
        return Ok(());
    }
    // the deepest first: a name is forced after what it names
    dirs.into_iter().rev().try_for_each(names)
}

/// Write `bytes` as the file `path`, whole or not at all: beside it, forced, then moved over it.
pub(crate) fn replace(path: &Path, bytes: &[u8]) -> Result<(), Error> {
    let mut beside = path.as_os_str().to_owned();
    beside.push(".moqui-new");
    let beside = PathBuf::from(beside);
    std::fs::write(&beside, bytes).map_err(|err| Error::new(format!("cannot write {}: {err}", beside.display())))?;
    file(&beside)?;
    std::fs::rename(&beside, path).map_err(|err| Error::new(format!("cannot write {}: {err}", path.display())))?;
    path.parent().map_or(Ok(()), names)
}

/// Move `from` to `to` in the repository at `root`, its bytes forced before it has the name. The names of the directory are
/// for the caller to force, once for all it moves there.
pub(crate) fn take(from: &Path, to: &Path) -> Result<(), Error> {
    file(from)?;
    std::fs::rename(from, to)
        .map_err(|err| Error::new(format!("cannot move {} into the repository: {err}", from.display())))
}

/// The loose objects written and not forced yet, by their repository's directory: of the process and not of a store's
/// handle, as one may write an object and another move the ref to it.
struct Waiting(HashMap<PathBuf, HashSet<ObjectId>>);

static WAITING: LazyLock<Mutex<Waiting>> = LazyLock::new(|| Mutex::new(Waiting(HashMap::new())));

/// The loose object `id` was written to the repository at `root`: it is forced with the next ref that moves there.
pub(crate) fn written(root: &Path, id: ObjectId) -> Result<(), Error> {
    let many = {
        let mut waiting = moqui_lib::sync::lock(&WAITING);
        let ids = waiting.0.entry(root.to_path_buf()).or_default();
        ids.insert(id);
        ids.len() > MOST_WAITING
    };
    if many {
        objects(root)?;
    }
    Ok(())
}

/// Force the loose objects of the repository at `root` that wait for it. Its writers take turns, so what one takes from
/// the list here is on the disk before the next moves a ref.
pub(crate) fn objects(root: &Path) -> Result<(), Error> {
    let Some(ids) = moqui_lib::sync::lock(&WAITING).0.remove(root) else {
        return Ok(());
    };
    let paths: Vec<PathBuf> = ids
        .iter()
        .map(|id| {
            let hex = id.to_string();
            let (directory, file) = hex.split_at(2);
            root.join("objects").join(directory).join(file)
        })
        .collect();
    files(root, &paths).inspect_err(|_| {
        // still not on the disk: the next ref asks for them again
        moqui_lib::sync::lock(&WAITING)
            .0
            .entry(root.to_path_buf())
            .or_default()
            .extend(ids);
    })
}

#[cfg(test)]
#[path = "durable_tests.rs"]
pub(crate) mod tests;
