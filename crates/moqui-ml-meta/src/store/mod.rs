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
//! - Only safetensors, GGUF and small JSON and text files are fetched; a pickle never is.
//! - Every path is held to `ml@models-location` and `ml@model-roots`, symbolic links resolved.
//! - **A catalog model's own files location** ([`Store::set_files_location`], its `LlmLocalModel.filesLocation`): its
//!   files are read from, checked in, fetched into and removed from that directory in place of `<location>/<id>`, held
//!   to it as the store's own are held to the store. The host checks the directory before it is set (it widens what the
//!   helper reads); the store's clones share the locations, so a change shows in each.
//! - [`hand`]: a model an admin adds from disk, and the hash its script is confirmed by.
//! - [`need`]: the memory a model's weights take at the dtype it runs in, for the engine's admission check.
//! - [`gguf`]: a GGUF's metadata, for a chat model's working memory.

pub mod gguf;
pub mod hand;
pub mod need;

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

/// How a host fetches a URL for [`Store::fetch`]: the server's HTTP client, a test's fake.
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
    /// Files missing or removed for not matching the catalog.
    Verify {
        id: String,
        missing: Vec<String>,
        removed: Vec<(String, String)>,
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
            StoreError::Verify { id, missing, removed } => {
                write!(f, "model '{id}' does not verify")?;
                if !missing.is_empty() {
                    write!(f, "; missing: {}", missing.join(", "))?;
                }
                for (file, why) in removed {
                    write!(f, "; {file} removed: {why}")?;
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
    files: Arc<RwLock<BTreeMap<String, PathBuf>>>,
    free_space: FreeSpace,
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
    /// directory in the store.
    pub fn model_dir(&self, id: &str) -> Result<PathBuf, StoreError> {
        catalog::check_id(id).map_err(|message| StoreError::Outside {
            path: PathBuf::from(id),
            message,
        })?;
        Ok(self.files_location(id).unwrap_or_else(|| self.location.join(id)))
    }

    /// The directory a path of model `id` is held to: its own files location, else the store.
    fn root_of(&self, id: &str) -> PathBuf {
        self.files_location(id).unwrap_or_else(|| self.location.clone())
    }

    /// The directory catalog model `id`'s files are read from in place of its directory in the store, when it has one.
    pub fn files_location(&self, id: &str) -> Option<PathBuf> {
        self.files
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(id)
            .cloned()
    }

    /// Sets (or with `None` clears) catalog model `id`'s own files location, a directory the host has checked.
    /// Whether that changed anything.
    pub fn set_files_location(&self, id: &str, location: Option<PathBuf>) -> bool {
        let mut files = self.files.write().unwrap_or_else(PoisonError::into_inner);
        match location {
            Some(location) => files.insert(id.to_string(), location.clone()) != Some(location),
            None => files.remove(id).is_some(),
        }
    }

    /// Every catalog model's own files location, sorted, each once: what the helper reads besides the store and
    /// `ml@model-roots`.
    pub fn files_locations(&self) -> Vec<PathBuf> {
        let files = self.files.read().unwrap_or_else(PoisonError::into_inner);
        let mut locations: Vec<PathBuf> = files.values().cloned().collect();
        locations.sort();
        locations.dedup();
        locations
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
    /// its directory in the store; a directory whose name is not an id, and hidden ones, are left out.
    pub fn list(&self) -> Vec<Installed> {
        let installed_at = |id: String, dir: PathBuf| {
            let mut files = Vec::new();
            walk(&dir, "", &mut files);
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
                        (!own.contains_key(&id)).then(|| installed_at(id, entry.path()))
                    })
                    .collect()
            })
            .unwrap_or_default();
        for (id, dir) in own {
            if dir.is_dir() {
                installed.push(installed_at(id, dir));
            }
        }
        installed.sort_by(|a, b| a.id.cmp(&b.id));
        installed
    }

    /// How `entry` stands by its files' sizes (quick: no hashing).
    pub fn status(&self, entry: &CatalogEntry) -> Status {
        let mut have = 0;
        let mut complete = true;
        for file in &entry.files {
            let Ok(path) = self.file_path(&entry.id, &file.path) else {
                return Status::Missing;
            };
            match fs::metadata(&path) {
                Ok(meta) if meta.len() == file.size => have += file.size,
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

    /// Checks each of `entry`'s files by size and then SHA-256. A file of the wrong size or hash is removed, and the
    /// model refused naming each file and why.
    pub fn verify(&self, entry: &CatalogEntry) -> Result<(), StoreError> {
        let mut missing = Vec::new();
        let mut removed = Vec::new();
        for file in &entry.files {
            let path = self.file_path(&entry.id, &file.path)?;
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
            if let Some(why) = why {
                fs::remove_file(&path).map_err(io_error(&path))?;
                removed.push((file.path.clone(), why));
            }
        }
        if missing.is_empty() && removed.is_empty() {
            Ok(())
        } else {
            Err(StoreError::Verify {
                id: entry.id.clone(),
                missing,
                removed,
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
        let dir = self.model_dir(id)?;
        if !dir.exists() {
            return Ok(());
        }
        let location = self.location.canonicalize().map_err(io_error(&self.location))?;
        let real = dir.canonicalize().map_err(io_error(&dir))?;
        if real.parent() != Some(location.as_path()) {
            return Err(StoreError::Outside {
                path: real,
                message: format!("not a model directory of {}", location.display()),
            });
        }
        fs::remove_dir_all(&real).map_err(io_error(&real))
    }

    /// Removes `entry`'s files: its directory in the store, or in its own files location the catalog's files alone
    /// (each with a fetch's part and lock), leaving the directory and anything else in it.
    pub fn remove_entry(&self, entry: &CatalogEntry) -> Result<(), StoreError> {
        let Some(own) = self.files_location(&entry.id) else {
            return self.remove(&entry.id);
        };
        if !own.is_dir() {
            return Ok(());
        }
        let gone = |path: &Path| match fs::remove_file(path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(io_error(path)(e)),
            _ => Ok(()),
        };
        for file in &entry.files {
            let path = self.file_path(&entry.id, &file.path)?;
            if let Some(parent) = path.parent().filter(|parent| parent.exists()) {
                self.held(parent, &own)?;
            }
            gone(&path)?;
            gone(&part_path(&path))?;
        }
        gone(&own.join(FETCH_LOCK))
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
        let dir = self.model_dir(&entry.id)?;
        let _running = FetchGuard::take(&dir, &entry.id)?;
        for file in &entry.files {
            catalog::check_file_kind(&file.path, file.size).map_err(|reason| StoreError::Refused {
                path: file.path.clone(),
                reason,
            })?;
        }
        // a files location of its own is made by its owner, never here (a disk not mounted leaves an empty directory
        // where it would be)
        if self.files_location(&entry.id).is_some() {
            if !dir.is_dir() {
                return Err(StoreError::Outside {
                    path: dir,
                    message: format!("the files location of model '{}' is not a directory", entry.id),
                });
            }
        } else {
            fs::create_dir_all(&dir).map_err(io_error(&dir))?;
        }
        self.held(&dir, &self.root_of(&entry.id))?;
        // Another process (the server and `moqui models fetch`) never writes the same parts: an OS lock on the
        // model's lock file, held until the fetch returns.
        let _locked = lock_fetch(&dir, &entry.id)?;
        // What is to fetch: a file of the right size and hash is kept; any other is fetched again.
        let mut todo: Vec<(&ModelFile, PathBuf)> = Vec::new();
        for file in &entry.files {
            let path = self.file_path(&entry.id, &file.path)?;
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(io_error(parent))?;
                self.held(parent, &dir)?;
            }
            if fs::metadata(&path).is_ok_and(|m| m.len() == file.size) && sha256_file(&path)? == file.sha256 {
                continue;
            }
            todo.push((file, path));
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
            self.fetch_file(entry, file, &path, fetch, done_before, total, progress)?;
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
        // A link or a directory at the part's name is not ours to write through: it goes, and the fetch starts over.
        if fs::symlink_metadata(&part).is_ok_and(|m| !m.file_type().is_file()) {
            fs::remove_file(&part)
                .or_else(|_| fs::remove_dir_all(&part))
                .map_err(io_error(&part))?;
        }
        let mut offset = part_len(path);
        if offset > file.size {
            fs::remove_file(&part).map_err(io_error(&part))?;
            offset = 0;
        }
        if offset < file.size {
            let mut out = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(false)
                .open(&part)
                .map_err(io_error(&part))?;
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
        fs::rename(&part, path).map_err(io_error(path))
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

fn part_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(PART);
    PathBuf::from(name)
}

/// The bytes of a regular `.part` file (a link counts as none).
fn part_len(path: &Path) -> u64 {
    fs::symlink_metadata(part_path(path)).map_or(0, |m| if m.file_type().is_file() { m.len() } else { 0 })
}

/// The model directories being fetched in this process: a second fetch of one is refused while the first runs.
fn fetching() -> &'static Mutex<HashSet<PathBuf>> {
    static FETCHING: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    FETCHING.get_or_init(|| Mutex::new(HashSet::new()))
}

/// The file whose OS lock a fetch of a model holds, in its directory (hidden, so [`Store::list`] leaves it out).
pub const FETCH_LOCK: &str = ".fetch.lock";

/// Takes the OS lock of model `id`'s [`FETCH_LOCK`] in `dir`, released when the file is dropped (or the process ends).
fn lock_fetch(dir: &Path, id: &str) -> Result<File, StoreError> {
    let path = dir.join(FETCH_LOCK);
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .map_err(io_error(&path))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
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
