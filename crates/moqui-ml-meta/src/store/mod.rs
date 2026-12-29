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

//! The model store (plans/archive/Machine-Learning.md §2.3, "How catalog models arrive" and "A model added by hand";
//! D6, D13, D15): the models kept under `ml@models-location`, one directory per model id with its files at their
//! repository-relative paths, which is exactly the layout `hf download <repository> --local-dir <location>/<id>` makes
//! (so files copied in by hand on an air-gapped server are found as they are). Reference: docs/ai/Built-In-Models.md.
//!
//! - [`Store::list`] what is there, [`Store::status`] how a catalog entry stands by size, [`Store::verify`] it by size
//!   and then SHA-256 (a file that does not match is removed and the model refused), [`Store::remove`] a model.
//! - [`Store::fetch`] a catalog entry's files through a [`Fetch`] the host supplies (the server's HTTP client): the free
//!   disk space is checked first, each file is streamed into `<file>.part`, resumed from where it stopped with a
//!   `Range` request, and renamed into place only when its SHA-256 matches; a mismatch is removed and refused.
//! - A model's vision tower (`vision`) is optional: [`Store::status`] and [`Store::fetch`] of the entry know nothing of
//!   it, and take [`CatalogEntry::of_vision`] for it; [`Store::verify`] and [`Store::remove_entry`] take it along where it
//!   is there ([`Store::has_vision`]).
//! - Only safetensors, GGUF and small JSON and text files are fetched; a pickle never is.
//! - Every path is held to `ml@models-location` and `ml@model-roots`, symbolic links resolved.
//! - **A catalog model's own files location** ([`Store::set_files_location`], its `LlmLocalModel.filesLocation`): its
//!   files are read from, checked in, fetched into and removed from that directory in place of `<location>/<id>`, held
//!   to it as the store's own are held to the store. The directory is the admin's: only the catalog's files are listed
//!   there, a file there is never replaced or removed unless it is the catalog's (by its SHA-256), and the directory is
//!   never made. A catalog file there is made read-only once fetched or verified, as in the store (the engine maps a
//!   loaded model's weights: `read_only`); the admin's other files are left as they are. The host checks the directory
//!   before it is set (it widens what the helper reads, [`Store::check_files_use`] for what the store needs of it); one
//!   it refused leaves the model with no files at all ([`StoreError::FilesLocation`]), never the store's. The store's
//!   clones share the locations.
//! - [`download`]: the [`Fetch`] the server's outbound client and the standalone helper's `pull` share, over the
//!   host's HTTP [`download::Transport`] (redirects followed https only, a resumed range checked, a stalled or stopped
//!   download closed).
//! - [`location`]: what may be a catalog model's own files location, checked by the server and the standalone helper.
//! - [`hand`]: a model an admin adds from disk, and the hash its script is confirmed by.
//! - [`need`]: the memory a model's weights take at the dtype it runs in, for the engine's admission check.
//! - [`gguf`]: a GGUF's metadata, for a chat model's working memory.

pub mod checked;
pub mod download;
pub mod gguf;
pub mod hand;
pub mod location;
pub mod need;
mod shared;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock};

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::catalog::{self, CatalogEntry, ModelFile};

/// The suffix of a file being fetched.
pub const PART: &str = ".part";

/// How a host fetches a URL for [`Store::fetch`]: a [`download::Download`] over the server's or the helper's HTTP
/// client, the desktop's own, a test's fake.
pub trait Fetch {
    /// GETs `url` from byte `offset`: a `Range: bytes=<offset>-` request when `offset` is not 0. Before any data it
    /// calls [`Sink::begin`] with the offset the body starts at: `offset` when the server answered the range (206),
    /// 0 when it sent the whole file (200). Then the body in [`Sink::write`]s. An error is the fetch's text (a status,
    /// a network failure); a sink's error is returned as it is.
    fn get(&self, url: &str, offset: u64, sink: &mut dyn Sink) -> Result<(), String>;
}

/// Where [`Fetch::get`] writes a body.
pub trait Sink {
    fn begin(&mut self, from: u64) -> io::Result<()>;
    fn write(&mut self, bytes: &[u8]) -> io::Result<()>;
}

/// A fetch's progress, after each write.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Progress {
    pub id: String,
    /// The file being fetched, relative to the model's directory.
    pub file: String,
    pub file_done: u64,
    pub file_total: u64,
    /// Across the files this fetch has to get.
    pub done: u64,
    pub total: u64,
}

/// A store's error: it names the model or the path.
#[derive(Debug)]
pub enum StoreError {
    Io {
        path: PathBuf,
        source: io::Error,
    },
    /// A path outside `ml@models-location` and `ml@model-roots`, or a bad id or relative path.
    Outside {
        path: PathBuf,
        message: String,
    },
    /// A file kind the store will not take (a pickle, an executable, an oversized text file).
    Refused {
        path: String,
        reason: String,
    },
    /// Not enough free disk space for a fetch.
    DiskSpace {
        id: String,
        need: u64,
        free: u64,
    },
    /// Files missing, removed for not matching the catalog, or (in a model's own files location, which is not the
    /// store's to clear) left there not matching it.
    Verify {
        id: String,
        missing: Vec<String>,
        removed: Vec<(String, String)>,
        kept: Vec<(String, String)>,
    },
    /// A fetched file whose SHA-256 is not the catalog's: removed.
    Mismatch {
        id: String,
        file: String,
        expected: String,
        actual: String,
    },
    /// The fetch failed (the host's message) or stopped short; what arrived is kept for a resume.
    Fetch {
        id: String,
        file: String,
        message: String,
    },
    /// The progress callback asked to stop; what arrived is kept for a resume.
    Cancelled {
        id: String,
    },
    /// A script's hash differs from the one it was confirmed with.
    Unconfirmed {
        path: PathBuf,
        expected: String,
        actual: String,
    },
    /// A directory that holds no model the engine can load.
    NoModel {
        path: PathBuf,
        message: String,
    },
    /// A fetch of the model is already running in this process.
    Busy {
        id: String,
    },
    /// The model's own files location was refused: it has no files until that is put right or cleared.
    FilesLocation {
        id: String,
        message: String,
    },
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::Io { path, source } => write!(f, "{}: {source}", path.display()),
            StoreError::Outside { path, message } => write!(f, "{}: {message}", path.display()),
            StoreError::Refused { path, reason } => write!(f, "{path}: refused: {reason}"),
            StoreError::DiskSpace { id, need, free } => write!(
                f,
                "model '{id}': not enough disk space: the fetch needs {} and {} is free",
                mib(*need),
                mib(*free)
            ),
            StoreError::Verify {
                id,
                missing,
                removed,
                kept,
            } => {
                write!(f, "model '{id}' does not verify")?;
                if !missing.is_empty() {
                    write!(f, "; missing: {}", missing.join(", "))?;
                }
                for (file, why) in removed {
                    write!(f, "; {file} removed: {why}")?;
                }
                for (file, why) in kept {
                    write!(f, "; {file} is not the catalog's ({why}) and is left in the model's files location")?;
                }
                Ok(())
            }
            StoreError::Mismatch { id, file, expected, actual } => write!(
                f,
                "model '{id}': {file}: SHA-256 {actual} is not the catalog's {expected}; the file was removed"
            ),
            StoreError::Fetch { id, file, message } => write!(f, "model '{id}': {file}: {message}"),
            StoreError::Cancelled { id } => write!(f, "model '{id}': the fetch was stopped"),
            StoreError::Unconfirmed { path, expected, actual } => write!(
                f,
                "{}: the script changed since it was confirmed (SHA-256 {actual}, confirmed {expected}); confirm it again",
                path.display()
            ),
            StoreError::NoModel { path, message } => write!(f, "{}: {message}", path.display()),
            StoreError::FilesLocation { id, message } => {
                write!(f, "model '{id}' has no files to read: {message}")
            }
            StoreError::Busy { id } => write!(
                f,
                "model '{id}': a fetch of it is already running (in this process or another, such as moqui models fetch)"
            ),
        }
    }
}

impl std::error::Error for StoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            StoreError::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

pub(crate) fn io_error(path: &Path) -> impl FnOnce(io::Error) -> StoreError + '_ {
    move |source| StoreError::Io {
        path: path.to_path_buf(),
        source,
    }
}

/// Bytes as MiB with one decimal, for messages.
pub fn mib(bytes: u64) -> String {
    format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0))
}

/// A model directory as [`Store::list`] finds it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Installed {
    pub id: String,
    pub dir: PathBuf,
    /// Relative paths and sizes, sorted; hidden files and directories (`hf`'s `.cache`) left out.
    pub files: Vec<(String, u64)>,
    pub bytes: u64,
    /// A fetch stopped part way: some `.part` file is there.
    pub partial: bool,
}

/// How a catalog entry stands in the store, by the files' sizes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase", tag = "state")]
pub enum Status {
    Missing,
    Partial { have: u64, need: u64 },
    Present,
}

/// How much free space a directory's filesystem has; `None` when the system does not say.
pub type FreeSpace = Arc<dyn Fn(&Path) -> Option<u64> + Send + Sync>;

/// The model store at `ml@models-location`, with the other directories models may be added from, and the catalog
/// models whose files are in a directory of their own.
#[derive(Clone)]
pub struct Store {
    location: PathBuf,
    roots: Vec<PathBuf>,
    /// Catalog models' own files locations by id, shared by the store's clones.
    files: Arc<RwLock<BTreeMap<String, Own>>>,
    free_space: FreeSpace,
}

/// A catalog model's own files location, as the host set it.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Own {
    /// The directory, the catalog's files (relative paths), which alone are listed there, and whether the directory
    /// was a mount point (another disk's) when it was set.
    At {
        dir: PathBuf,
        files: Vec<String>,
        mount: bool,
        in_place: bool,
    },
    /// Refused, and why: the model has no files.
    Refused(String),
}

/// A catalog model's own files location as the host checked it: the directory, resolved, and whether it was a mount
/// point (another disk's) then, so it is refused while nothing is mounted on it ([`is_mount_point`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnLocation {
    pub dir: PathBuf,
    pub mount: bool,
}

/// Whether `dir` is a mount point: on another device than its parent (Unix; never elsewhere).
pub fn is_mount_point(dir: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match (fs::metadata(dir), fs::metadata(dir.join(".."))) {
            (Ok(here), Ok(parent)) => here.dev() != parent.dev(),
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
        false
    }
}

impl fmt::Debug for Store {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Store")
            .field("location", &self.location)
            .field("roots", &self.roots)
            .field("files", &*self.files.read().unwrap_or_else(PoisonError::into_inner))
            .finish_non_exhaustive()
    }
}

impl Store {
    /// The store at `location` (made when a model is first fetched), with `roots`, the other directories a model may
    /// be added from by hand (`ml@model-roots`).
    pub fn new(location: impl Into<PathBuf>, roots: Vec<PathBuf>) -> Store {
        Store {
            location: location.into(),
            roots,
            files: Arc::new(RwLock::new(BTreeMap::new())),
            free_space: Arc::new(free_space),
        }
    }

    /// The same store with another free-space reading (for tests, or a host that knows better).
    #[must_use]
    pub fn with_free_space(mut self, free_space: FreeSpace) -> Store {
        self.free_space = free_space;
        self
    }

    pub fn location(&self) -> &Path {
        &self.location
    }

    pub fn roots(&self) -> &[PathBuf] {
        &self.roots
    }

    /// The directory of model `id` (whether or not it is there): its own files location when it has one, else its
    /// directory in the store; none when its own location was refused.
    pub fn model_dir(&self, id: &str) -> Result<PathBuf, StoreError> {
        catalog::check_id(id).map_err(|message| StoreError::Outside {
            path: PathBuf::from(id),
            message,
        })?;
        match self.own(id) {
            Some(Own::At { dir, .. }) => Ok(dir),
            Some(Own::Refused(message)) => Err(StoreError::FilesLocation {
                id: id.to_string(),
                message,
            }),
            None => Ok(self.location.join(id)),
        }
    }

    fn own(&self, id: &str) -> Option<Own> {
        self.files
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(id)
            .cloned()
    }

    /// The directory a path of model `id` is held to: its own files location, else the store.
    fn root_of(&self, id: &str) -> PathBuf {
        self.files_location(id).unwrap_or_else(|| self.location.clone())
    }

    /// The directory catalog model `id`'s files are read from in place of its directory in the store, when it has one.
    pub fn files_location(&self, id: &str) -> Option<PathBuf> {
        match self.own(id)? {
            Own::At { dir, .. } => Some(dir),
            Own::Refused(_) => None,
        }
    }

    /// Why catalog model `id`'s own files location was refused, when it was: it has no files until that changes.
    pub fn files_refused(&self, id: &str) -> Option<String> {
        match self.own(id)? {
            Own::Refused(why) => Some(why),
            Own::At { .. } => None,
        }
    }

    /// Sets catalog model `entry`'s own files location: `Some(Ok(location))` a directory the host has checked,
    /// `Some(Err(why))` one it refused (the model then has no files), `None` its directory in the store. Whether that
    /// changed anything.
    pub fn set_files_location(&self, entry: &CatalogEntry, location: Option<Result<OwnLocation, String>>) -> bool {
        self.set_location(entry, location, false)
    }

    /// A directory supplied for reading alone. Neither fetch, verify nor remove may modify the owner's files.
    /// Detach by calling this with `None`; the managed copy, if any, becomes visible again.
    pub fn set_files_in_place(&self, entry: &CatalogEntry, location: Option<Result<OwnLocation, String>>) -> bool {
        self.set_location(entry, location, true)
    }

    pub fn is_in_place(&self, id: &str) -> bool {
        matches!(self.own(id), Some(Own::At { in_place: true, .. }))
    }

    fn writable(&self, id: &str) -> Result<(), StoreError> {
        if self.is_in_place(id) {
            return Err(StoreError::Refused {
                path: id.to_string(),
                reason: "its files are used in place, read-only. Detach them to use the managed store".to_string(),
            });
        }
        Ok(())
    }

    // Keep the choice of directory and whether we may write to it together throughout an operation,
    // even if an administrator changes the setting on another thread.
    fn snapshot(&self) -> Self {
        Self {
            files: Arc::new(RwLock::new(
                self.files.read().unwrap_or_else(PoisonError::into_inner).clone(),
            )),
            ..self.clone()
        }
    }

    fn set_location(
        &self,
        entry: &CatalogEntry,
        location: Option<Result<OwnLocation, String>>,
        in_place: bool,
    ) -> bool {
        let mut files = self.files.write().unwrap_or_else(PoisonError::into_inner);
        let own = location.map(|location| match location {
            Ok(OwnLocation { dir, mount }) => Own::At {
                dir,
                files: entry
                    .files
                    .iter()
                    .chain(&entry.vision)
                    .map(|file| file.path.clone())
                    .collect(),
                mount,
                in_place,
            },
            Err(why) => Own::Refused(why),
        });
        match own {
            Some(own) => files.insert(entry.id.clone(), own.clone()) != Some(own),
            None => files.remove(&entry.id).is_some(),
        }
    }

    /// Every catalog model's own files location that the helper could not read already, sorted, each once: those in
    /// the store or one of `ml@model-roots` are read with them.
    pub fn files_locations(&self) -> Vec<PathBuf> {
        let readable: Vec<PathBuf> = std::iter::once(&self.location)
            .chain(self.roots.iter())
            .map(|root| root.canonicalize().unwrap_or_else(|_| root.clone()))
            .collect();
        let files = self.files.read().unwrap_or_else(PoisonError::into_inner);
        let mut locations: Vec<PathBuf> = files
            .values()
            .filter_map(|own| match own {
                Own::At { dir, .. } => Some(dir.clone()),
                Own::Refused(_) => None,
            })
            .filter(|dir| !readable.iter().any(|root| dir.starts_with(root)))
            .collect();
        locations.sort();
        locations.dedup();
        locations
    }

    /// What the store needs of `real`, a resolved directory, as catalog model `id`'s own files location: not the
    /// store itself nor holding it, not in the store's directory of another model (`is_model`) or a hidden one of the
    /// store's (its `.kernels`), and not another model's own files location, in one or holding one.
    pub fn check_files_use(&self, id: &str, real: &Path, is_model: impl Fn(&str) -> bool) -> Result<(), String> {
        let store = self.location.canonicalize().unwrap_or_else(|_| self.location.clone());
        let shown = real.display();
        if store.starts_with(real) {
            return Err(format!(
                "the files location {shown} is the models location {} or holds it",
                store.display()
            ));
        }
        if let Ok(inside) = real.strip_prefix(&store) {
            let first = inside
                .components()
                .next()
                .map(|part| part.as_os_str().to_string_lossy().to_string())
                .unwrap_or_default();
            if first.starts_with('.') || (first != id && is_model(&first)) {
                return Err(format!(
                    "the files location {shown} is in the models location's {first}, which is another model's"
                ));
            }
        }
        let files = self.files.read().unwrap_or_else(PoisonError::into_inner);
        for (other, own) in files.iter().filter(|(other, _)| *other != id) {
            if let Own::At { dir, .. } = own {
                if dir.starts_with(real) || real.starts_with(dir) {
                    return Err(format!(
                        "the files location {shown} is, is in or holds the files location of model {other} ({})",
                        dir.display()
                    ));
                }
            }
        }
        Ok(())
    }

    /// The path of a catalog file in model `id`'s directory.
    pub fn file_path(&self, id: &str, file: &str) -> Result<PathBuf, StoreError> {
        let dir = self.model_dir(id)?;
        catalog::check_relative_path(file).map_err(|message| StoreError::Outside {
            path: PathBuf::from(file),
            message,
        })?;
        Ok(dir.join(file))
    }

    /// The model directories there are, by id, with each catalog model's own files location that is there in place of
    /// its directory in the store (only the catalog's files there, each with a fetch's part); a directory whose name is
    /// not an id, and hidden ones, are left out.
    pub fn list(&self) -> Vec<Installed> {
        let installed_at = |id: String, dir: PathBuf, mut files: Vec<(String, u64)>| {
            files.sort();
            let bytes = files.iter().map(|(_, size)| size).sum();
            let partial = files.iter().any(|(path, _)| path.ends_with(PART));
            Installed {
                id,
                dir,
                files,
                bytes,
                partial,
            }
        };
        let own = self.files.read().unwrap_or_else(PoisonError::into_inner).clone();
        let mut installed: Vec<Installed> = fs::read_dir(&self.location)
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .filter(|entry| entry.file_type().is_ok_and(|t| t.is_dir()))
                    .filter_map(|entry| {
                        let id = entry.file_name().to_str()?.to_string();
                        catalog::check_id(&id).ok()?;
                        if matches!(own.get(&id), Some(Own::At { .. })) {
                            return None;
                        }
                        let mut files = Vec::new();
                        walk(&entry.path(), "", &mut files);
                        Some(installed_at(id, entry.path(), files))
                    })
                    .collect()
            })
            .unwrap_or_default();
        for (id, own) in own {
            let Own::At { dir, files: names, .. } = own else {
                continue;
            };
            if !dir.is_dir() {
                continue;
            }
            let mut files = Vec::new();
            let real_dir = dir.canonicalize().ok();
            for name in names {
                let path = dir.join(&name);
                if !held_in(&path, real_dir.as_deref()) {
                    continue;
                }
                for (shown, at) in [
                    (name.clone(), path.clone()),
                    (format!("{name}{PART}"), part_path(&path)),
                ] {
                    if let Some(meta) = fs::symlink_metadata(&at).ok().filter(|meta| meta.is_file()) {
                        files.push((shown, meta.len()));
                    }
                }
            }
            installed.push(installed_at(id, dir, files));
        }
        installed.sort_by(|a, b| a.id.cmp(&b.id));
        installed
    }

    /// How `entry` stands by its files' sizes (quick: no hashing).
    pub fn status(&self, entry: &CatalogEntry) -> Status {
        match self.model_dir(&entry.id) {
            Ok(dir) => self.status_in(&dir, entry, self.files_location(&entry.id).is_some()),
            Err(_) => Status::Missing,
        }
    }

    /// Whether `entry`'s vision tower is here, whole by its size.
    pub fn has_vision(&self, entry: &CatalogEntry) -> bool {
        entry
            .of_vision()
            .is_some_and(|tower| self.status(&tower) == Status::Present)
    }

    /// How `entry` stands in its directory in the store, whatever its own files location: what is left there.
    pub fn status_in_store(&self, entry: &CatalogEntry) -> Status {
        match catalog::check_id(&entry.id) {
            Ok(()) => self.status_in(&self.location.join(&entry.id), entry, false),
            Err(_) => Status::Missing,
        }
    }

    /// How `entry` stands in `dir`; in a model's own files location (`own`) a link is not one of its files, nor is a
    /// file whose directory leads out of it (as Verify and the helper find them).
    fn status_in(&self, dir: &Path, entry: &CatalogEntry, own: bool) -> Status {
        let mut have = 0;
        let mut complete = true;
        let real_dir = own.then(|| dir.canonicalize().ok()).flatten();
        for file in &entry.files {
            if catalog::check_relative_path(&file.path).is_err() {
                return Status::Missing;
            }
            let path = dir.join(&file.path);
            if own && !held_in(&path, real_dir.as_deref()) {
                complete = false;
                continue;
            }
            let meta = if own {
                fs::symlink_metadata(&path).ok().filter(fs::Metadata::is_file)
            } else {
                fs::metadata(&path).ok()
            };
            match meta {
                Some(meta) if meta.len() == file.size => have += file.size,
                _ => {
                    complete = false;
                    have += part_len(&path).min(file.size);
                }
            }
        }
        match (complete, have) {
            (true, _) => Status::Present,
            (false, 0) => Status::Missing,
            (false, have) => Status::Partial {
                have,
                need: entry.download_bytes(),
            },
        }
    }

    /// Checks each of `entry`'s files by size and then SHA-256. A file of the wrong size or hash is removed (left in
    /// place in the model's own files location), and the model refused naming each file and why.
    pub fn verify(&self, entry: &CatalogEntry) -> Result<(), StoreError> {
        self.snapshot().verify_files(entry)
    }

    fn verify_files(&self, entry: &CatalogEntry) -> Result<(), StoreError> {
        let own = self.files_location(&entry.id).is_some();
        let mut missing = Vec::new();
        let mut removed = Vec::new();
        let mut kept = Vec::new();
        for file in entry.files.iter().chain(&entry.vision) {
            let path = self.file_path(&entry.id, &file.path)?;
            if entry.vision.as_ref() == Some(file) && fs::symlink_metadata(&path).is_err() {
                // the vision tower is optional
                continue;
            }
            if own && fs::symlink_metadata(&path).is_ok_and(|meta| meta.file_type().is_symlink()) {
                kept.push((
                    file.path.clone(),
                    "a symbolic link, which is not read in a files location".to_string(),
                ));
                continue;
            }
            let meta = match fs::metadata(&path) {
                Ok(meta) => meta,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    missing.push(file.path.clone());
                    continue;
                }
                Err(e) => return Err(io_error(&path)(e)),
            };
            self.held(&path, &self.root_of(&entry.id))?;
            let why = if meta.len() == file.size {
                let actual = sha256_file(&path)?;
                (actual != file.sha256).then(|| format!("SHA-256 {actual} is not the catalog's {}", file.sha256))
            } else {
                Some(format!("{} bytes, the catalog says {}", meta.len(), file.size))
            };
            let Some(why) = why else {
                // a catalog file checked, made read-only as a fetch leaves one (a file fetched before that did)
                if !self.is_in_place(&entry.id) {
                    read_only(&path);
                }
                continue;
            };
            if own {
                kept.push((file.path.clone(), why));
            } else {
                fs::remove_file(&path).map_err(io_error(&path))?;
                removed.push((file.path.clone(), why));
            }
        }
        if missing.is_empty() && removed.is_empty() && kept.is_empty() {
            Ok(())
        } else {
            Err(StoreError::Verify {
                id: entry.id.clone(),
                missing,
                removed,
                kept,
            })
        }
    }

    /// Removes model `id`'s directory in the store and everything in it. A model with its own files location is
    /// refused: [`Store::remove_entry`] removes its catalog files there.
    pub fn remove(&self, id: &str) -> Result<(), StoreError> {
        if let Some(own) = self.files_location(id) {
            return Err(StoreError::Outside {
                path: own,
                message: format!("the files location of model '{id}', not a directory of the store"),
            });
        }
        catalog::check_id(id).map_err(|message| StoreError::Outside {
            path: PathBuf::from(id),
            message,
        })?;
        // its directory in the store, also when its own files location was refused (what is left there)
        let dir = self.location.join(id);
        if !dir.exists() {
            return Ok(());
        }
        let location = self.location.canonicalize().map_err(io_error(&self.location))?;
        let real = dir.canonicalize().map_err(io_error(&dir))?;
        if real != location.join(id) {
            return Err(StoreError::Outside {
                path: real,
                message: format!("not a model directory of {}", location.display()),
            });
        }
        let _running = FetchGuard::take(&dir, id)?;
        let _managed = shared::model_lock(self, id)?;
        let _locked = lock_fetch(&dir, id)?;
        fs::remove_dir_all(&real).map_err(io_error(&real))
    }

    /// Removes `entry`'s files: its directory in the store, or in its own files location only the catalog's files (by
    /// size and SHA-256), with a fetch's parts and lock, leaving the directory and anything else in it. Answers the
    /// files left there for not being the catalog's, and why.
    pub fn remove_entry(&self, entry: &CatalogEntry) -> Result<Vec<(String, String)>, StoreError> {
        self.snapshot().remove_files(entry)
    }

    fn remove_files(&self, entry: &CatalogEntry) -> Result<Vec<(String, String)>, StoreError> {
        self.writable(&entry.id)?;
        let Some(own) = self.files_location(&entry.id) else {
            return self.remove(&entry.id).map(|()| Vec::new());
        };
        let mut kept = Vec::new();
        if !own.is_dir() {
            return Ok(kept);
        }
        self.still_mounted(&entry.id, &own)?;
        let _running = FetchGuard::take(&own, &entry.id)?;
        let _locked = lock_fetch(&own, &entry.id)?;
        let gone = |path: &Path| match fs::remove_file(path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(io_error(path)(e)),
            _ => Ok(()),
        };
        for file in entry.files.iter().chain(&entry.vision) {
            let path = self.file_path(&entry.id, &file.path)?;
            if let Some(parent) = path.parent().filter(|parent| parent.exists()) {
                self.held(parent, &own)?;
            }
            match fs::symlink_metadata(&path) {
                Ok(meta) if !meta.is_file() => kept.push((file.path.clone(), "not a file".to_string())),
                Ok(meta) if meta.len() != file.size => kept.push((
                    file.path.clone(),
                    format!("{} bytes, the catalog says {}", meta.len(), file.size),
                )),
                Ok(_) => {
                    let actual = sha256_memo(&path)?;
                    if actual == file.sha256 {
                        gone(&path)?;
                    } else {
                        kept.push((
                            file.path.clone(),
                            format!("SHA-256 {actual} is not the catalog's {}", file.sha256),
                        ));
                    }
                }
                Err(_) => {}
            }
            gone(&part_path(&path))?;
        }
        gone(&own.join(FETCH_LOCK))?;
        Ok(kept)
    }

    /// Refuses a model's own files location `dir` that was another disk's mount point when it was set and is no longer
    /// one (nothing is mounted on it: its directory is the disk's beneath).
    fn still_mounted(&self, id: &str, dir: &Path) -> Result<(), StoreError> {
        match self.own(id) {
            Some(Own::At { mount: true, .. }) if !is_mount_point(dir) => Err(StoreError::FilesLocation {
                id: id.to_string(),
                message: format!(
                    "its files location {} was another disk's mount point when it was set, and nothing is mounted on \
                     it now",
                    dir.display()
                ),
            }),
            _ => Ok(()),
        }
    }

    /// The own files location of catalog model `id` as it was set, when it has one.
    pub fn own_location(&self, id: &str) -> Option<OwnLocation> {
        match self.own(id)? {
            Own::At { dir, mount, .. } => Some(OwnLocation { dir, mount }),
            Own::Refused(_) => None,
        }
    }

    /// Fetches `entry`'s files that are not already there and right, each into `<file>.part`, resuming a part left
    /// by an earlier fetch, and renamed into place when its SHA-256 matches. `progress` is called after each write;
    /// returning false stops the fetch, keeping what arrived.
    pub fn fetch(
        &self,
        entry: &CatalogEntry,
        fetch: &dyn Fetch,
        progress: &mut dyn FnMut(&Progress) -> bool,
    ) -> Result<(), StoreError> {
        self.snapshot().fetch_files(entry, fetch, progress)
    }

    fn fetch_files(
        &self,
        entry: &CatalogEntry,
        fetch: &dyn Fetch,
        progress: &mut dyn FnMut(&Progress) -> bool,
    ) -> Result<(), StoreError> {
        self.writable(&entry.id)?;
        let dir = self.model_dir(&entry.id)?;
        let _running = FetchGuard::take(&dir, &entry.id)?;
        for file in &entry.files {
            if file.sha256.len() != 64 || !file.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(StoreError::Refused {
                    path: file.path.clone(),
                    reason: "invalid SHA-256".into(),
                });
            }
            catalog::check_file_kind(&file.path, file.size).map_err(|reason| StoreError::Refused {
                path: file.path.clone(),
                reason,
            })?;
        }
        // a files location of its own is made by its owner, never here (a disk not mounted leaves an empty directory
        // where it would be)
        self.still_mounted(&entry.id, &dir)?;
        let own = self.files_location(&entry.id).is_some();
        let _managed = if own {
            if !dir.is_dir() {
                return Err(StoreError::Outside {
                    path: dir,
                    message: format!("the files location of model '{}' is not a directory", entry.id),
                });
            }
            None
        } else {
            let lock = shared::model_lock(self, &entry.id)?;
            fs::create_dir_all(&dir).map_err(io_error(&dir))?;
            shared::check_dir(&dir)?;
            Some(lock)
        };
        self.held(&dir, &self.root_of(&entry.id))?;
        // Another process (the server and `moqui models fetch`) never writes the same parts: an OS lock on the
        // model's lock file, held until the fetch returns.
        let _locked = lock_fetch(&dir, &entry.id)?;
        // What is to fetch: a file of the right size and hash is kept; any other is fetched again.
        let mut todo: Vec<(&ModelFile, PathBuf)> = Vec::new();
        for file in &entry.files {
            let path = self.file_path(&entry.id, &file.path)?;
            if let Some(parent) = path.parent() {
                // held before anything is made under it, and again once made (a link made meanwhile)
                let mut existing = parent;
                while !existing.exists() {
                    existing = existing.parent().unwrap_or(&dir);
                }
                self.held(existing, &dir)?;
                // never a directory made on the disk beneath an unmounted one
                self.still_mounted(&entry.id, &dir)?;
                fs::create_dir_all(parent).map_err(io_error(parent))?;
                self.held(parent, &dir)?;
            }
            match fs::symlink_metadata(&path) {
                Ok(meta) if meta.is_file() && meta.len() == file.size && sha256_file(&path)? == file.sha256 => {
                    if !own {
                        shared::remember(&dir, file);
                    }
                    continue;
                }
                // the model's own files location is the admin's: a file there that is not the catalog's is theirs
                Ok(_) if own => {
                    return Err(StoreError::Refused {
                        path: file.path.clone(),
                        reason: format!(
                            "{} is in the files location of model '{}' and is not the catalog's file, so it is not \
                             replaced: move it away, or clear the location",
                            path.display(),
                            entry.id
                        ),
                    })
                }
                _ if !own && shared::reuse(self, &dir, file, &path)? => continue,
                _ => todo.push((file, path)),
            }
        }
        let total: u64 = todo.iter().map(|(file, _)| file.size).sum();
        let need: u64 = todo
            .iter()
            .map(|(file, path)| file.size - part_len(path).min(file.size))
            .sum();
        if let Some(free) = (self.free_space)(&dir) {
            if free < need {
                return Err(StoreError::DiskSpace {
                    id: entry.id.clone(),
                    need,
                    free,
                });
            }
        }
        let mut done_before = 0;
        for (file, path) in todo {
            // a disk taken away during a long download is not filled beneath, file by file
            self.still_mounted(&entry.id, &dir)?;
            // A second variant may have finished the same download since the disk-space check.
            // Hold one digest at a time, even if two variants list their files in a different order.
            let _hash = if own {
                None
            } else {
                Some(shared::hash_lock(self, file, &entry.id, || {
                    progress(&Progress {
                        id: entry.id.clone(),
                        file: file.path.clone(),
                        file_done: 0,
                        file_total: file.size,
                        done: done_before,
                        total,
                    })
                })?)
            };
            if own || !shared::reuse(self, &dir, file, &path)? {
                self.fetch_file(entry, file, &path, fetch, done_before, total, progress)?;
                if !own {
                    shared::remember(&dir, file);
                }
            } else if !progress(&Progress {
                id: entry.id.clone(),
                file: file.path.clone(),
                file_done: file.size,
                file_total: file.size,
                done: done_before + file.size,
                total,
            }) {
                return Err(StoreError::Cancelled { id: entry.id.clone() });
            }
            done_before += file.size;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn fetch_file(
        &self,
        entry: &CatalogEntry,
        file: &ModelFile,
        path: &Path,
        fetch: &dyn Fetch,
        done_before: u64,
        total: u64,
        progress: &mut dyn FnMut(&Progress) -> bool,
    ) -> Result<(), StoreError> {
        let part = part_path(path);
        // A link at the part's name is not ours to write through: it goes (the link alone), and the fetch starts over;
        // anything else there that is not a file (a directory) is not the store's to remove.
        match fs::symlink_metadata(&part) {
            Ok(meta) if meta.file_type().is_symlink() => fs::remove_file(&part).map_err(io_error(&part))?,
            Ok(meta) if !meta.is_file() => {
                return Err(StoreError::Refused {
                    path: file.path.clone(),
                    reason: format!(
                        "{} is there and is not a file, so the download is not written",
                        part.display()
                    ),
                })
            }
            _ => {}
        }
        let mut offset = part_len(path);
        if offset > file.size {
            fs::remove_file(&part).map_err(io_error(&part))?;
            offset = 0;
        }
        if offset < file.size {
            let mut options = OpenOptions::new();
            options.create(true).write(true).truncate(false);
            // never through a link put at the part's name after the check above
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.custom_flags(rustix::fs::OFlags::NOFOLLOW.bits().cast_signed());
            }
            let mut out = options.open(&part).map_err(io_error(&part))?;
            out.set_len(offset).map_err(io_error(&part))?;
            out.seek(SeekFrom::Start(offset)).map_err(io_error(&part))?;
            let mut sink = PartSink {
                out,
                offset,
                written: offset,
                size: file.size,
                cancelled: false,
                progress: &mut *progress,
                report: Progress {
                    id: entry.id.clone(),
                    file: file.path.clone(),
                    file_done: offset,
                    file_total: file.size,
                    done: done_before + offset,
                    total,
                },
                done_before,
            };
            let result = fetch.get(&file.url, offset, &mut sink);
            let cancelled = sink.cancelled;
            let written = sink.written;
            sink.out.flush().map_err(io_error(&part))?;
            drop(sink);
            if cancelled {
                return Err(StoreError::Cancelled { id: entry.id.clone() });
            }
            if let Err(message) = result {
                return Err(StoreError::Fetch {
                    id: entry.id.clone(),
                    file: file.path.clone(),
                    message,
                });
            }
            if written != file.size {
                return Err(StoreError::Fetch {
                    id: entry.id.clone(),
                    file: file.path.clone(),
                    message: format!("stopped at {written} of {} bytes; fetch again to resume", file.size),
                });
            }
        }
        let actual = sha256_file(&part)?;
        if actual != file.sha256 {
            fs::remove_file(&part).map_err(io_error(&part))?;
            return Err(StoreError::Mismatch {
                id: entry.id.clone(),
                file: file.path.clone(),
                expected: file.sha256.clone(),
                actual,
            });
        }
        fs::rename(&part, path).map_err(io_error(path))?;
        read_only(path);
        Ok(())
    }

    /// `path`, which exists, resolved and held inside `within` (itself resolved).
    fn held(&self, path: &Path, within: &Path) -> Result<PathBuf, StoreError> {
        let real = path.canonicalize().map_err(io_error(path))?;
        let within = within.canonicalize().map_err(io_error(within))?;
        if real.starts_with(&within) {
            Ok(real)
        } else {
            Err(StoreError::Outside {
                path: real,
                message: format!("not inside {}", within.display()),
            })
        }
    }

    /// `path` resolved and held inside `ml@models-location` or one of `ml@model-roots`: the check a path an admin
    /// gives (§2.3, "A model added by hand") must pass.
    pub fn allowed(&self, path: &Path) -> Result<PathBuf, StoreError> {
        let real = path.canonicalize().map_err(io_error(path))?;
        let roots = std::iter::once(&self.location).chain(self.roots.iter());
        for root in roots {
            if let Ok(root) = root.canonicalize() {
                if real.starts_with(&root) {
                    return Ok(real);
                }
            }
        }
        Err(StoreError::Outside {
            path: real,
            message: "not inside ml@models-location or ml@model-roots".to_string(),
        })
    }
}

struct PartSink<'a> {
    out: File,
    offset: u64,
    written: u64,
    size: u64,
    cancelled: bool,
    progress: &'a mut dyn FnMut(&Progress) -> bool,
    report: Progress,
    done_before: u64,
}

impl Sink for PartSink<'_> {
    fn begin(&mut self, from: u64) -> io::Result<()> {
        if from > self.offset {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("the body starts at {from}, past the {} bytes kept", self.offset),
            ));
        }
        // A server that ignored the range sends the whole file: start again.
        self.out.set_len(from)?;
        self.out.seek(SeekFrom::Start(from))?;
        self.written = from;
        Ok(())
    }

    fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        if self.written + bytes.len() as u64 > self.size {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("more than the catalog's {} bytes", self.size),
            ));
        }
        self.out.write_all(bytes)?;
        self.written += bytes.len() as u64;
        self.report.file_done = self.written;
        self.report.done = self.done_before + self.written;
        if !(self.progress)(&self.report) {
            self.cancelled = true;
            return Err(io::Error::new(io::ErrorKind::Interrupted, "the fetch was stopped"));
        }
        Ok(())
    }
}

/// Whether the directory of `path` resolves inside `real_dir` (itself resolved; none is never): a link on the way out
/// of it is not followed.
fn held_in(path: &Path, real_dir: Option<&Path>) -> bool {
    let Some(real_dir) = real_dir else {
        return false;
    };
    path.parent()
        .and_then(|parent| parent.canonicalize().ok())
        .is_some_and(|parent| parent.starts_with(real_dir))
}

fn part_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(PART);
    PathBuf::from(name)
}

/// The bytes of a regular `.part` file (a link counts as none).
fn part_len(path: &Path) -> u64 {
    fs::symlink_metadata(part_path(path)).map_or(0, |m| if m.file_type().is_file() { m.len() } else { 0 })
}

/// Makes a file the store wrote and checked read-only (0444, Unix): the engine maps a loaded model's weights, and a file
/// overwritten in place under a map faults the process (docs/ai/Built-In-Models.md, The store). A copy over it by
/// someone not root then fails, or with `cp -f` unlinks it first, which a map outlives; the store itself replaces a file
/// by renaming over it and removes one by unlinking, both of which the directory's permissions decide. Not on Windows,
/// where a read-only file cannot be removed. A failure is logged and the file left as it is.
fn read_only(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(error) = fs::set_permissions(path, fs::Permissions::from_mode(0o444)) {
            tracing::warn!("{} is left writable: {error}", path.display());
        }
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// The model directories being fetched in this process: a second fetch of one is refused while the first runs.
fn fetching() -> &'static Mutex<HashSet<PathBuf>> {
    static FETCHING: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    FETCHING.get_or_init(|| Mutex::new(HashSet::new()))
}

/// The file whose OS lock a fetch of a model holds, in its directory (hidden, so [`Store::list`] leaves it out).
pub const FETCH_LOCK: &str = ".fetch.lock";

/// Only constructed after taking the lock. Closing our file alone can leave a Unix lock held by a
/// duplicate descriptor, for example in a child between fork and exec on another thread.
struct StoreLock(File);

impl Drop for StoreLock {
    fn drop(&mut self) {
        if let Err(error) = self.0.unlock() {
            tracing::warn!("Could not release a model store lock before closing the file: {error}");
        }
    }
}

/// Takes the OS lock of model `id`'s [`FETCH_LOCK`] in `dir` until the operation ends.
fn lock_fetch(dir: &Path, id: &str) -> Result<StoreLock, StoreError> {
    let path = dir.join(FETCH_LOCK);
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .map_err(io_error(&path))?;
    match file.try_lock() {
        Ok(()) => Ok(StoreLock(file)),
        Err(fs::TryLockError::WouldBlock) => Err(StoreError::Busy { id: id.to_string() }),
        Err(fs::TryLockError::Error(source)) => Err(StoreError::Io { path, source }),
    }
}

struct FetchGuard(PathBuf);

impl FetchGuard {
    fn take(dir: &Path, id: &str) -> Result<FetchGuard, StoreError> {
        let mut running = fetching().lock().unwrap_or_else(PoisonError::into_inner);
        if !running.insert(dir.to_path_buf()) {
            return Err(StoreError::Busy { id: id.to_string() });
        }
        Ok(FetchGuard(dir.to_path_buf()))
    }
}

impl Drop for FetchGuard {
    fn drop(&mut self) {
        fetching()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.0);
    }
}

/// The SHA-256 of a file, computed once for each resolved path, size and modified time in the process: the check a
/// catalog model's files pass before a session first loads them.
pub fn sha256_memo(path: &Path) -> Result<String, StoreError> {
    type Memo = HashMap<(PathBuf, u64, u128), String>;
    static MEMO: OnceLock<Mutex<Memo>> = OnceLock::new();
    let real = path.canonicalize().map_err(io_error(path))?;
    let meta = fs::metadata(&real).map_err(io_error(&real))?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    let key = (real.clone(), meta.len(), modified);
    let memo = MEMO.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(hash) = memo.lock().unwrap_or_else(PoisonError::into_inner).get(&key) {
        return Ok(hash.clone());
    }
    let hash = sha256_file(&real)?;
    memo.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(key, hash.clone());
    Ok(hash)
}

/// Files under `dir` with paths relative to the model directory; hidden entries left out, links not followed.
fn walk(dir: &Path, prefix: &str, out: &mut Vec<(String, u64)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let rel = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        if kind.is_dir() {
            walk(&entry.path(), &rel, out);
        } else if kind.is_file() {
            out.push((rel, entry.metadata().map_or(0, |m| m.len())));
        }
    }
}

/// The SHA-256 of a file, lower case hex.
pub fn sha256_file(path: &Path) -> Result<String, StoreError> {
    let mut file = File::open(path).map_err(io_error(path))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf).map_err(io_error(path))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// The free space of `dir`'s filesystem for an unprivileged writer (`statvfs`), on Unix.
pub fn free_space(dir: &Path) -> Option<u64> {
    #[cfg(unix)]
    {
        let stat = rustix::fs::statvfs(dir).ok()?;
        Some(stat.f_bavail.saturating_mul(stat.f_frsize))
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
        None
    }
}

#[cfg(test)]
pub(crate) mod scratch;

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
