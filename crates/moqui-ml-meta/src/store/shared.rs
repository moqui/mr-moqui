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

//! Reuse a managed file by SHA-256 (plans/archive/Qwen4-Local.md QV2). A model directory holds a small hint per
//! digest naming its copy. Removing the directory drops both the hint and the file's link. The last unlink
//! frees the bytes, even after a crash, with no reference count to reconcile. The hint is never proof:
//! we verify the linked bytes again before publishing. Custom locations neither contribute nor take links.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use super::{io_error, part_path, sha256_file, Store, StoreError, StoreLock};
use crate::catalog::{check_id, check_relative_path, ModelFile};

pub(super) fn check_dir(dir: &Path) -> Result<(), StoreError> {
    if fs::symlink_metadata(dir).map_err(io_error(dir))?.is_dir() {
        return Ok(());
    }
    Err(StoreError::Outside {
        path: dir.to_path_buf(),
        message: "expected a directory in the model store, not a link".into(),
    })
}

fn lock_file(store: &Store, name: &str) -> Result<File, StoreError> {
    let dir = store.location().join(".locks");
    fs::create_dir_all(&dir).map_err(io_error(&dir))?;
    check_dir(&dir)?;
    let path = dir.join(name);
    let mut opts = OpenOptions::new();
    opts.create(true).truncate(false).write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut opts, rustix::fs::OFlags::NOFOLLOW.bits().cast_signed());
    opts.open(&path).map_err(io_error(&path))
}

/// A second lock outside the model directory. Removing that directory also removes the fetch lock inside it.
pub(super) fn model_lock(store: &Store, id: &str) -> Result<StoreLock, StoreError> {
    let lock = lock_file(store, &format!("model-{id}"))?;
    match lock.try_lock() {
        Ok(()) => Ok(StoreLock(lock)),
        Err(fs::TryLockError::WouldBlock) => Err(StoreError::Busy { id: id.to_string() }),
        Err(fs::TryLockError::Error(e)) => Err(io_error(store.location())(e)),
    }
}

pub(super) fn hash_lock(
    store: &Store,
    file: &ModelFile,
    id: &str,
    mut waiting: impl FnMut() -> bool,
) -> Result<StoreLock, StoreError> {
    let lock = lock_file(store, &file.sha256)?;
    loop {
        match lock.try_lock() {
            Ok(()) => return Ok(StoreLock(lock)),
            Err(fs::TryLockError::WouldBlock) if waiting() => std::thread::sleep(std::time::Duration::from_millis(100)),
            Err(fs::TryLockError::WouldBlock) => return Err(StoreError::Cancelled { id: id.to_string() }),
            Err(fs::TryLockError::Error(error)) => return Err(io_error(store.location())(error)),
        }
    }
}

fn hint(dir: &Path, file: &ModelFile) -> PathBuf {
    dir.join(format!(".sha256-{}", file.sha256))
}

pub(super) fn remember(dir: &Path, file: &ModelFile) {
    let path = hint(dir, file);
    let write = || {
        if path.symlink_metadata().is_ok() {
            fs::remove_file(&path)?;
        }
        File::create_new(&path)?.write_all(file.path.as_bytes())
    };
    if let Err(error) = write() {
        tracing::warn!("{} will not be shared: {error}", dir.join(&file.path).display());
    }
}

fn source(store: &Store, entry: fs::DirEntry, file: &ModelFile) -> Option<PathBuf> {
    let id = entry.file_name().into_string().ok()?;
    if check_id(&id).is_err() || store.own(&id).is_some() || !entry.file_type().ok()?.is_dir() {
        return None;
    }
    let dir = entry.path();
    let hint = hint(&dir, file);
    let meta = hint.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > 4096 {
        return None;
    }
    let name = fs::read_to_string(hint).ok()?;
    check_relative_path(&name).ok()?;
    let path = dir.join(name);
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() != file.size || store.held(&path, &dir).is_err() {
        return None;
    }
    Some(path)
}

fn link_or_copy(from: &Path, to: &Path) -> io::Result<()> {
    // A copy still saves the download on a filesystem without hard links, or across mounts.
    #[cfg(unix)]
    let can_link = from.metadata()?.permissions().readonly();
    #[cfg(not(unix))]
    let can_link = true;
    if !can_link || fs::hard_link(from, to).is_err() {
        let mut input = File::open(from)?;
        let mut output = File::create_new(to)?;
        io::copy(&mut input, &mut output)?;
        super::read_only(to);
    }
    Ok(())
}

/// Install through a separate temporary name. A resumed download must never write through a shared link.
pub(super) fn reuse(store: &Store, dir: &Path, file: &ModelFile, path: &Path) -> Result<bool, StoreError> {
    let entries = fs::read_dir(store.location()).map_err(io_error(store.location()))?;
    let temp = dir.join(format!(".reuse-{}", file.sha256));
    for entry in entries.filter_map(Result::ok) {
        let Some(from) = source(store, entry, file).filter(|from| from != path) else {
            continue;
        };
        let _ = fs::remove_file(&temp);
        if let Err(error) = link_or_copy(&from, &temp) {
            let _ = fs::remove_file(&temp);
            tracing::warn!("{} could not be shared: {error}", from.display());
            continue;
        }
        if !temp
            .symlink_metadata()
            .is_ok_and(|meta| meta.is_file() && meta.len() == file.size)
            || !sha256_file(&temp).is_ok_and(|digest| digest == file.sha256)
        {
            fs::remove_file(&temp).map_err(io_error(&temp))?;
            tracing::warn!("{} does not match its SHA-256, skipped", from.display());
            continue;
        }
        fs::rename(&temp, path).map_err(io_error(path))?;
        let _ = fs::remove_file(part_path(path));
        remember(dir, file);
        return Ok(true);
    }
    Ok(false)
}
