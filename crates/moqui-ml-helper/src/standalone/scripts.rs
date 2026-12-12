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

//! The framework's model scripts and catalog (`runtime/components/base/framework/ml`) carried in the binary
//! (plans/Candle-Vulkan.md §6, RH3; build.rs lists them), for a helper with no server to name its script directories.
//!
//! A session reads its script and `ec.ml.require` its libraries as files (the engine takes no script text), so they are
//! written out to a directory of the user's own: `ml-<hash of the files>` in the user's cache (`$XDG_CACHE_HOME` or
//! `~/.cache`, `~/Library/Caches` on macOS, `%LOCALAPPDATA%` on Windows, then `moqui-ml-helper`), else in the models
//! location's `.scripts`. The scripts run in the helper and answer its clients, so the copy is trusted only as this
//! user's alone: on Unix the directories are made 0700 and the files 0600, and a directory or file that is a symbolic
//! link, is not owned by the helper's user, or that its group or others may write, is never used (a directory there that
//! is not exactly the binary's copy is written again, the bad one renamed aside first). The copy is checked again just
//! before it is used, and each model's script is pinned to its SHA-256 besides, which the session checks on the bytes it
//! runs. Copies of other builds not used for 30 days, and work directories left by a stopped start, are removed.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use moqui_ml_meta::catalog::Catalog;
use sha2::{Digest, Sha256};

include!(concat!(env!("OUT_DIR"), "/framework_ml.rs"));

/// Where the scripts are written in the models location when the user has no cache directory.
pub const SCRIPTS_DIR: &str = ".scripts";

/// The catalog's name as the server knows it, for its messages.
pub const CATALOG_SOURCE: &str = "component://framework/ml/catalog.json";

/// A copy of another build's scripts not used for this long is removed.
const STALE_COPY: Duration = Duration::from_secs(30 * 24 * 3600);
/// A work directory (a copy being written, a bad one renamed aside) this old was left by a start that stopped.
const STALE_WORK: Duration = Duration::from_secs(3600);

/// The files carried, each by its path relative to the framework's `ml/` (`chat.js`, `lib/transformer.js`).
pub fn files() -> &'static [(&'static str, &'static [u8])] {
    FRAMEWORK_ML
}

/// The bytes of the carried file at `path` (relative to `ml/`).
pub fn file(path: &str) -> Option<&'static [u8]> {
    FRAMEWORK_ML.iter().find(|(at, _)| *at == path).map(|(_, bytes)| *bytes)
}

/// The framework's catalog as carried. An entry that does not check is left out by the catalog, said in the log.
///
/// # Errors
///
/// The carried catalog does not read (a build from a broken checkout).
pub fn catalog() -> Result<Catalog, String> {
    let bytes = file("catalog.json").ok_or("the binary carries no framework catalog")?;
    let text = std::str::from_utf8(bytes).map_err(|error| format!("{CATALOG_SOURCE}: {error}"))?;
    Catalog::parse(text, CATALOG_SOURCE).map_err(|error| error.message)
}

/// The first 8 bytes of the SHA-256 of the files' paths and contents, in hex: the copy's name.
pub fn hash() -> String {
    let mut digest = Sha256::new();
    for (path, bytes) in FRAMEWORK_ML {
        digest.update(path.as_bytes());
        digest.update([0u8]);
        digest.update((bytes.len() as u64).to_le_bytes());
        digest.update(bytes);
    }
    digest
        .finalize()
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The user's cache directory for the scripts: `$XDG_CACHE_HOME` (absolute) or `~/.cache`, `~/Library/Caches` on
/// macOS, `%LOCALAPPDATA%` on Windows, with `moqui-ml-helper`; `None` when the environment names none.
pub fn user_cache() -> Option<PathBuf> {
    let env = |name: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let base = if cfg!(windows) {
        env("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|home| home.join("Library/Caches"))
    } else {
        env("XDG_CACHE_HOME").or_else(|| env("HOME").map(|home| home.join(".cache")))
    };
    base.map(|base| base.join("moqui-ml-helper"))
}

/// Where the scripts may be written, in order: the user's cache, then the models location's `.scripts`.
pub fn places(models_location: &Path) -> Vec<PathBuf> {
    user_cache()
        .into_iter()
        .chain(std::iter::once(models_location.join(SCRIPTS_DIR)))
        .collect()
}

/// The carried scripts as a directory in the first of `places` that can hold a private copy: `<place>/ml-<hash>`,
/// written when it is not there or is not exactly the binary's copy, and checked again before it is returned.
///
/// # Errors
///
/// None of them could, each said with why: `--scripts` names a directory of one's own.
pub fn write_out(places: &[PathBuf]) -> Result<PathBuf, String> {
    let mut why = Vec::new();
    for place in places {
        match write_in(place) {
            Ok(dir) => return Ok(dir),
            Err(error) => {
                tracing::warn!("the model scripts were not written out in {}: {error}", place.display());
                why.push(format!("{}: {error}", place.display()));
            }
        }
    }
    Err(format!(
        "the model scripts were written out nowhere ({}); give --scripts <dir> (or scripts in the settings), a \
         directory of the framework's ml/ scripts",
        why.join("; ")
    ))
}

/// [`write_out`] in `place`.
fn write_in(place: &Path) -> Result<PathBuf, String> {
    private_dir(place)?;
    let name = format!("ml-{}", hash());
    let target = place.join(&name);
    if !holds_them(&target) {
        replace(place, &target)?;
    }
    remove_stale(place, &name);
    touch(&target);
    // checked again as close to its use as it can be (each script is pinned to its hash besides)
    if !holds_them(&target) {
        return Err(format!("{} changed as it was written", target.display()));
    }
    Ok(target)
}

/// Writes the carried files aside and puts them at `target`: a directory there that is still not the binary's copy is
/// renamed aside first (another helper may have just written a good one, which is kept).
fn replace(place: &Path, target: &Path) -> Result<(), String> {
    let work = |what: &str| place.join(format!(".ml-{}.{}.{what}", hash(), std::process::id()));
    let temp = work("tmp");
    let _ = fs::remove_dir_all(&temp);
    if let Err(error) = write_files(&temp) {
        let _ = fs::remove_dir_all(&temp);
        return Err(error);
    }
    // another helper's good copy, made while this one wrote: kept
    if holds_them(target) {
        let _ = fs::remove_dir_all(&temp);
        return Ok(());
    }
    let aside = work("bad");
    let moved = fs::symlink_metadata(target).is_ok();
    if moved {
        tracing::warn!(
            "{} is not the binary's copy of the model scripts (changed, a link, or not this user's alone): it is \
             written again",
            target.display()
        );
        let _ = fs::remove_dir_all(&aside);
        fs::rename(target, &aside).map_err(|error| format!("{}: {error}", target.display()))?;
    }
    let renamed = fs::rename(&temp, target);
    if moved {
        // removes a link itself, never what it points to
        let _ = fs::remove_dir_all(&aside);
    }
    if let Err(error) = renamed {
        let _ = fs::remove_dir_all(&temp);
        // another helper put its copy there first
        if !holds_them(target) {
            return Err(format!("{}: {error}", target.display()));
        }
    }
    Ok(())
}

/// The carried files written under `dir`, made new: the directories private, the files the user's alone.
fn write_files(dir: &Path) -> Result<(), String> {
    make_dir(dir)?;
    for (path, bytes) in FRAMEWORK_ML {
        let file = dir.join(path);
        let mut parent = dir.to_path_buf();
        if let Some((dirs, _)) = path.rsplit_once('/') {
            for part in dirs.split('/') {
                parent.push(part);
                if fs::symlink_metadata(&parent).is_err() {
                    make_dir(&parent)?;
                }
            }
        }
        write_file(&file, bytes).map_err(|error| format!("{}: {error}", file.display()))?;
    }
    Ok(())
}

/// `dir`, the place copies are kept: made private when it is not there (its parents as the system makes them), and
/// refused when it is a link, not a directory, or not the user's alone.
fn private_dir(dir: &Path) -> Result<(), String> {
    if fs::symlink_metadata(dir).is_err() {
        if let Some(parent) = dir.parent() {
            fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
        }
        if let Err(error) = make_dir(dir) {
            // made meanwhile by another helper
            if fs::symlink_metadata(dir).is_err() {
                return Err(error);
            }
        }
    }
    let meta = fs::symlink_metadata(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    if !meta.is_dir() {
        return Err(format!("{} is not a directory (or is a link)", dir.display()));
    }
    own_alone(dir, &meta)
}

/// A directory made for the user alone (0700 on Unix).
fn make_dir(dir: &Path) -> Result<(), String> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .create(dir)
        .map_err(|error| format!("{}: {error}", dir.display()))
}

/// A new file for the user alone (0600 on Unix).
fn write_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(bytes)
}

/// Whether `meta` (of `path`, not followed) is owned by the helper's user and written by no one else (Unix; elsewhere
/// the system's own rights stand).
fn own_alone(path: &Path, meta: &fs::Metadata) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let me = rustix::process::geteuid().as_raw();
        if meta.uid() != me {
            return Err(format!(
                "{} is owned by user {}, not this helper's ({me})",
                path.display(),
                meta.uid()
            ));
        }
        if meta.mode() & 0o022 != 0 {
            return Err(format!(
                "{} may be written by its group or others (mode {:o})",
                path.display(),
                meta.mode() & 0o7777
            ));
        }
    }
    #[cfg(not(unix))]
    let _ = (path, meta);
    Ok(())
}

/// Whether `dir` holds the carried files exactly and nothing else: every entry, the directory too, looked at without
/// following a link, a real directory or file of the user's alone.
fn holds_them(dir: &Path) -> bool {
    let mut found = 0;
    walk(dir, "", &mut found) && found == FRAMEWORK_ML.len()
}

fn walk(dir: &Path, relative: &str, found: &mut usize) -> bool {
    let Ok(meta) = fs::symlink_metadata(dir) else {
        return false;
    };
    if !meta.is_dir() || own_alone(dir, &meta).is_err() {
        return false;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    for entry in entries {
        let Ok(entry) = entry else {
            return false;
        };
        let name = entry.file_name().to_string_lossy().to_string();
        let path = entry.path();
        let at = if relative.is_empty() {
            name
        } else {
            format!("{relative}/{name}")
        };
        let Ok(kind) = entry.file_type() else {
            return false;
        };
        if kind.is_dir() {
            if !walk(&path, &at, found) {
                return false;
            }
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            return false;
        };
        if !kind.is_file() || !meta.is_file() || own_alone(&path, &meta).is_err() {
            return false;
        }
        let same = file(&at).is_some_and(|bytes| fs::read(&path).is_ok_and(|have| have == bytes));
        if !same {
            return false;
        }
        *found += 1;
    }
    true
}

/// Whether `meta` is of something the helper's user owns (Unix; elsewhere the system's own rights stand).
fn mine(meta: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        meta.uid() == rustix::process::geteuid().as_raw()
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        true
    }
}

/// Marks `dir` used now (its modification time), so a cleanup by another build's helper keeps it.
fn touch(dir: &Path) {
    #[cfg(unix)]
    if let Ok(handle) = fs::File::open(dir) {
        let _ = handle.set_modified(SystemTime::now());
    }
    #[cfg(not(unix))]
    let _ = dir;
}

/// Removes from `place` what this user left there and no longer uses: another build's copy (`ml-*`) not used for
/// [`STALE_COPY`], and a work directory (`.ml-*.tmp`, `.ml-*.bad`) older than [`STALE_WORK`]. `current` is kept.
fn remove_stale(place: &Path, current: &str) {
    let Ok(entries) = fs::read_dir(place) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let work = name.starts_with(".ml-") && (name.ends_with(".tmp") || name.ends_with(".bad"));
        let copy = name.starts_with("ml-") && name != current;
        if !work && !copy {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !mine(&meta) {
            continue;
        }
        let age = meta
            .modified()
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .unwrap_or_default();
        if age >= if work { STALE_WORK } else { STALE_COPY } {
            match fs::remove_dir_all(&path) {
                Ok(()) => tracing::info!("removed {}, model scripts not used since {age:?}", path.display()),
                Err(error) => tracing::warn!("{} was not removed: {error}", path.display()),
            }
        }
    }
}
