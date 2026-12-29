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

//! The files of the store: `<two hex digits>/<key>` in a folder of the server's disk (`media/derived-pictures@location`).
//!
//! - **A key** is 40 hex digits of an HMAC of what it names, with a key made of a secret of the server's: nobody who has a
//!   photo can work out from it where its pictures are, and servers that share a database and a folder agree on it.
//! - **`<key>.json`** says what is known of a content ([`Entry::Picture`]), or of a name that a storage gives a file which
//!   content that is ([`Entry::Of`]), or why there is no picture ([`Entry::Failed`]).
//! - **`<key>.book-<n>.json`** is what was read of an e-book ([`crate::service::book`]), under the key of its name.
//! - **`<key>-<size>.jpg`** (or `.webp`) is a picture. It is written under a temporary name and renamed, so it is there whole
//!   or not at all, and two servers that make the same one leave one.
//! - **Last used** is the file's access time, set when a view finds one that is over a day old. The time of change stays, by
//!   which browsers and pins know a file, and a view as a rule writes nothing.
//! - **The limit** (`@max-mb`) is held for each of the 256 folders, with an even part of it: the keys spread evenly. Who adds
//!   a file looks through its folder alone and removes what was not used for longest until it fits ([`Store::settle`]), so
//!   the limit holds with any number of writers on any number of servers, and nothing is counted anywhere else.

use std::cmp::Reverse;
use std::fs::{File, FileTimes, Metadata};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use hmac::{Hmac, KeyInit, Mac};
#[cfg(feature = "image")]
use serde::{Deserialize, Serialize};
use sha2::Sha256;

use crate::context::{conf_env, ExecutionContext};

/// The folders the store is spread over.
const FOLDERS: u64 = 256;
/// The least the store may take: a megabyte for a folder.
const LEAST_MB: u64 = 256;
/// `@max-mb` where the conf has no number.
const DEFAULT_MB: u64 = 5120;
/// What a file takes on the disk is counted in these.
const BLOCK: u64 = 4096;
const DAY: Duration = Duration::from_secs(24 * 3600);
/// A file made or used this lately goes last: it may be on its way to somebody.
const JUST_NOW: Duration = Duration::from_secs(10 * 60);
/// How long a failure is answered again without another try.
pub(in crate::service) const FAILED_FOR: Duration = Duration::from_secs(6 * 3600);
/// The mark of a temporary name.
const PART: &str = ".part-";

/// What is known under a key.
#[cfg(feature = "image")]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Entry {
    /// Another key has the content.
    Of(String),
    Picture(Picture),
    Failed {
        code: String,
        message: String,
    },
}

/// What the pictures of a content are made of.
#[cfg(feature = "image")]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Picture {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) placeholder: String,
    /// `jpg` or `webp`.
    pub(super) suffix: String,
}

/// The store as the conf has it now.
pub(in crate::service) struct Store {
    folder: PathBuf,
    #[cfg_attr(
        not(feature = "image"),
        expect(dead_code, reason = "only pictures are answered by their location")
    )]
    location: String,
    secret: Vec<u8>,
    max_bytes: u64,
}

impl Store {
    /// # Errors
    ///
    /// Why there is no store: its location is no folder of this server's disk.
    pub(in crate::service) fn open() -> Result<Self, String> {
        let location = match conf_env::setting("media/derived-pictures@location").trim() {
            "" => "runtime://tmp/derived-picture".to_string(),
            location => location.trim_end_matches('/').to_string(),
        };
        let folder = ExecutionContext::with_current(|ctx| ctx.factory().resource().get(&location))
            .ok_or("no execution context is entered")?
            .map_err(|err| err.message().to_string())?
            .file_path()
            .map(Path::to_path_buf)
            .ok_or_else(|| format!("media/derived-pictures@location {location} is no folder of this server's disk"))?;
        let mb = conf_env::setting("media/derived-pictures@max-mb")
            .trim()
            .parse::<u64>()
            .ok()
            .filter(|mb| *mb > 0)
            .unwrap_or(DEFAULT_MB)
            .max(LEAST_MB);
        let secret = conf_env::secret("entity-facade@crypt-pass");
        let secret = secret.as_ref().map_or("", |secret| secret.as_str());
        Ok(Self::at(folder, location, secret.as_bytes(), mb << 20))
    }

    pub(in crate::service) fn at(folder: PathBuf, location: String, secret: &[u8], max_bytes: u64) -> Self {
        Self {
            folder,
            location,
            secret: [b"moqui derived picture names\n", secret].concat(),
            max_bytes,
        }
    }

    /// The key of what `text` names.
    pub(in crate::service) fn key(&self, text: &str) -> String {
        // a key of any length is taken
        let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(&self.secret) else {
            return String::new();
        };
        mac.update(text.as_bytes());
        mac.finalize()
            .into_bytes()
            .iter()
            .take(20)
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    fn name(key: &str, rest: &str) -> String {
        format!("{}/{key}{rest}", key.get(..2).unwrap_or("00"))
    }

    fn path(&self, name: &str) -> PathBuf {
        self.folder.join(name)
    }

    #[cfg(feature = "image")]
    fn picture_name(key: &str, side: u32, suffix: &str) -> String {
        Self::name(key, &format!("-{side}.{suffix}"))
    }

    /// What is known under `key`; a failure only for as long as it is kept.
    #[cfg(feature = "image")]
    pub(super) fn entry(&self, key: &str) -> Option<Entry> {
        let path = self.path(&Self::name(key, ".json"));
        let meta = std::fs::metadata(&path).ok()?;
        let entry: Entry = serde_json::from_slice(&std::fs::read(&path).ok()?).ok()?;
        match &entry {
            Entry::Failed { .. } if age(meta.modified().ok()) >= FAILED_FOR => return None,
            Entry::Of(content) if !is_key(content) => return None,
            _ => {}
        }
        used(&path, &meta);
        Some(entry)
    }

    /// Where the picture of `side` of the content `key` is, when it is there. It counts as used.
    #[cfg(feature = "image")]
    pub(super) fn picture(&self, key: &str, side: u32, suffix: &str) -> Option<String> {
        let name = Self::picture_name(key, side, suffix);
        let path = self.path(&name);
        let meta = std::fs::metadata(&path)
            .ok()
            .filter(|meta| meta.is_file() && meta.len() > 0)?;
        used(&path, &meta);
        Some(format!("{}/{name}", self.location))
    }

    #[cfg(feature = "image")]
    pub(super) fn put_entry(&self, key: &str, entry: &Entry) -> Result<(), String> {
        let bytes = serde_json::to_vec(entry).map_err(|err| err.to_string())?;
        self.put(&Self::name(key, ".json"), &bytes)
    }

    #[cfg(feature = "image")]
    pub(super) fn put_picture(&self, key: &str, side: u32, suffix: &str, bytes: &[u8]) -> Result<(), String> {
        self.put(&Self::picture_name(key, side, suffix), bytes)
    }

    /// The file `rest` that is kept beside the pictures of `key`, and how long ago it was written. It counts as used.
    pub(in crate::service) fn beside(&self, key: &str, rest: &str) -> Option<(Vec<u8>, Duration)> {
        let path = self.path(&Self::name(key, rest));
        let meta = std::fs::metadata(&path).ok()?;
        let bytes = std::fs::read(&path).ok()?;
        used(&path, &meta);
        Some((bytes, age(meta.modified().ok())))
    }

    /// Keep what a sibling of the pictures made of a file, `rest` being the end of its name.
    pub(in crate::service) fn put_beside(&self, key: &str, rest: &str, bytes: &[u8]) -> Result<(), String> {
        self.put(&Self::name(key, rest), bytes)
    }

    fn put(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let path = self.path(name);
        let part = self.path(&format!(
            "{name}{PART}{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let write = || {
            // the sweep takes an empty folder away
            if let Some(folder) = path.parent() {
                moqui_lib::private_fs::create_dir_all(folder)?;
            }
            std::fs::write(&part, bytes)?;
            std::fs::rename(&part, &path)
        };
        write().map_err(|err| {
            let _ = std::fs::remove_file(&part);
            format!("{} was not written: {err}", path.display())
        })
    }

    /// Remove what was not used for longest from the folder of `key` until it is within its part of the limit, but
    /// nothing of `key`. The files removed.
    pub(in crate::service) fn settle(&self, key: &str) -> usize {
        self.settle_folder(key.get(..2).unwrap_or("00"), Some(key))
    }

    /// Every folder brought within its part of the limit: after the limit was lowered, and for what a stopped server left.
    pub(super) fn sweep(&self) -> usize {
        (0..FOLDERS)
            .map(|folder| self.settle_folder(&format!("{folder:02x}"), None))
            .sum()
    }

    fn settle_folder(&self, folder: &str, keep: Option<&str>) -> usize {
        let folder = self.path(folder);
        let Ok(listed) = std::fs::read_dir(&folder) else {
            return 0;
        };
        let mut removed = 0;
        let mut total = 0;
        let mut kept = Vec::new();
        for entry in listed.filter_map(Result::ok) {
            let name = entry.file_name().to_string_lossy().into_owned();
            // another server may have taken it away
            let Ok(meta) = entry.metadata() else { continue };
            if !meta.is_file() || !is_key(name.get(..40).unwrap_or_default()) {
                continue;
            }
            let unused = age(last_used(&meta));
            if name.contains(PART) {
                if unused >= DAY {
                    removed += usize::from(remove(&entry.path()));
                }
                continue;
            }
            let size = meta.len().div_ceil(BLOCK) * BLOCK;
            total += size;
            if keep.is_none_or(|key| !name.starts_with(key)) {
                // of what was last used on the same day the largest goes first: it holds the room of many small ones
                let turn = if unused < JUST_NOW {
                    (Reverse(0), Reverse(0), Reverse(unused))
                } else {
                    (
                        Reverse(1 + unused.as_secs() / DAY.as_secs()),
                        Reverse(size),
                        Reverse(unused),
                    )
                };
                kept.push((turn, size, entry.path()));
            }
        }
        let most = self.max_bytes / FOLDERS;
        if total > most {
            kept.sort_unstable();
            for (_, size, path) in kept {
                if total <= most {
                    break;
                }
                removed += usize::from(remove(&path));
                total -= size;
            }
        }
        if keep.is_none() {
            // only when it is empty
            let _ = std::fs::remove_dir(&folder);
        }
        removed
    }

    /// Take away all that is under `key`. The files removed.
    pub(super) fn forget(&self, key: &str) -> usize {
        let folder = self.path(key.get(..2).unwrap_or("00"));
        let Ok(listed) = std::fs::read_dir(folder) else {
            return 0;
        };
        listed
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().starts_with(key))
            .filter(|entry| remove(&entry.path()))
            .count()
    }
}

fn is_key(text: &str) -> bool {
    text.len() == 40
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn remove(path: &Path) -> bool {
    match std::fs::remove_file(path) {
        Ok(()) => true,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
        Err(err) => {
            tracing::warn!("A derived picture {} was not removed: {err}", path.display());
            false
        }
    }
}

/// How long ago `at` was; nothing for a time that is not known or not yet come.
fn age(at: Option<SystemTime>) -> Duration {
    at.and_then(|at| at.elapsed().ok()).unwrap_or_default()
}

fn last_used(meta: &Metadata) -> Option<SystemTime> {
    meta.accessed().ok().max(meta.modified().ok())
}

/// The file at `path` was used now: said on the disk at most once a day.
fn used(path: &Path, meta: &Metadata) {
    if age(last_used(meta)) < DAY {
        return;
    }
    let told = File::options()
        .write(true)
        .open(path)
        .and_then(|file| file.set_times(FileTimes::new().set_accessed(SystemTime::now())));
    if let Err(err) = told {
        tracing::debug!("A derived picture's last use was not kept: {err}");
    }
}
