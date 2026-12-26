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
//! (plans/archive/Candle-Vulkan.md §6, RH3; build.rs lists them), for a helper with no server to name its script directories.
//!
//! A session reads its script and `ec.ml.require` its libraries as files (the engine takes no script text), so they are
//! written out to a directory of the user's own: `ml-<hash of the files>` in the user's cache (`$XDG_CACHE_HOME` or
//! `~/.cache`, `~/Library/Caches` on macOS, `%LOCALAPPDATA%` on Windows, then `moqui-ml-helper`), else in the models
//! location's `.scripts`. The scripts run in the helper and answer its clients, so:
//!
//! - **At start** a place is used only when it and every directory above it are safe ([`safe_path`], OpenSSH's rule:
//!   each owned by the helper's user or root, and written by no one else unless sticky; group write is allowed only
//!   for a group that is the user's alone, [`private_group`]), and the copy only when it is exactly the binary's files,
//!   every entry a real directory or file of the user's alone (Unix: made 0700, files 0600). A copy that is not is
//!   written again: written aside under a new name, renamed into place, and only when that fails (a copy there) and
//!   the copy there is still not right, moved aside first. (Two starts can still each find the other's copy not right
//!   at the same moment and each replace it; the last rename stands, a whole copy either way.)
//! - **At use** each model's script is pinned to its SHA-256 (the session checks the bytes it runs) and every library
//!   of the copy too (`moqui_ml::js::pin_libraries`: `ec.ml.require` checks the bytes it runs, and refuses the copy
//!   altogether once it resolves elsewhere than at the start), so a file changed after the start's check does not run.
//!   The copy is named by its resolved path everywhere (the pins, the configure's roots, each spec), so no link on its
//!   path is followed later.
//! - A serving helper holds a shared lock on `ml-<hash>.lock` beside its copy for as long as it runs; another build's
//!   copy is removed only when it can take that lock alone and the copy is unused for 30 days (the current one is
//!   marked used at each start), and the copies in the places after the one used (an older `.scripts`) only when it
//!   can take their locks. The lock is `flock` on Unix and `LockFileEx` on Windows (std's `File::lock`); a lock taken
//!   is kept only when the file locked is still the one at its path (a cleanup may have removed it), and on Windows a
//!   lock file is never removed. The locks hold among helpers of one machine on a local file system: on a network or
//!   user-space one (NFS, SMB, FUSE and the like, found on Linux) nothing is cleaned up, and elsewhere a copy shared
//!   across machines should not be. Work directories over an hour old that the user left are removed.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use moqui_ml_meta::catalog::Catalog;
use sha2::{Digest, Sha256};

include!(concat!(env!("OUT_DIR"), "/framework_ml.rs"));

/// Where the scripts are written in the models location when the user has no cache directory to use.
pub const SCRIPTS_DIR: &str = ".scripts";

/// The catalog's name as the server knows it, for its messages.
pub const CATALOG_SOURCE: &str = "component://framework/ml/catalog.json";

/// A copy of another build's scripts not used for this long, and not locked by a running helper, is removed.
const STALE_COPY: Duration = Duration::from_secs(30 * 24 * 3600);
/// A work directory (a copy being written, a bad one moved aside) this old was left by a start that stopped.
const STALE_WORK: Duration = Duration::from_secs(3600);

/// The locks this process holds on the copies it uses, for its life.
static HELD: Mutex<Vec<fs::File>> = Mutex::new(Vec::new());

/// The files carried, each by its path relative to the framework's `ml/` (`chat.js`, `lib/transformer.js`).
pub fn files() -> &'static [(&'static str, &'static [u8])] {
    FRAMEWORK_ML
}

/// The bytes of the carried file at `path` (relative to `ml/`).
pub fn file(path: &str) -> Option<&'static [u8]> {
    FRAMEWORK_ML.iter().find(|(at, _)| *at == path).map(|(_, bytes)| *bytes)
}

/// The SHA-256 (lower-case hex) of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Every carried file's SHA-256 by its path: what `ec.ml.require` holds a copy's libraries to.
pub fn pins() -> BTreeMap<String, String> {
    FRAMEWORK_ML
        .iter()
        .map(|(path, bytes)| ((*path).to_string(), sha256_hex(bytes)))
        .collect()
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
/// written when it is not there or is not exactly the binary's copy, checked, and locked (shared) for this process's
/// life. The copies left in the later places are removed when no helper holds them.
///
/// # Errors
///
/// None of them could, each said with why: `--scripts` names a directory of one's own.
pub fn write_out(places: &[PathBuf]) -> Result<PathBuf, String> {
    let mut why = Vec::new();
    for (at, place) in places.iter().enumerate() {
        match write_in(place) {
            Ok(dir) => {
                for later in &places[at + 1..] {
                    remove_unheld(later);
                }
                return Ok(dir);
            }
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
    // held before it is checked or written, so no cleanup removes it meanwhile
    hold(place, &name)?;
    if !holds_them(&target) {
        replace(place, &target)?;
    }
    remove_stale(place, &name);
    touch(&target);
    if !holds_them(&target) {
        return Err(format!("{} changed as it was written", target.display()));
    }
    // the copy as resolved now: the pins, the roots and the specs all name it so, and the pins refuse it once it
    // resolves elsewhere
    target
        .canonicalize()
        .map_err(|error| format!("{}: {error}", target.display()))
}

/// Writes the carried files aside and puts them at `target`: the rename first (it fails when a copy is there), and only
/// when that copy is still not the binary's, it is moved aside and the rename tried again.
fn replace(place: &Path, target: &Path) -> Result<(), String> {
    let temp = work_dir(place, "tmp")?;
    if let Err(error) = write_files(&temp) {
        let _ = fs::remove_dir_all(&temp);
        return Err(error);
    }
    if fs::rename(&temp, target).is_ok() {
        return Ok(());
    }
    // another helper's good copy, made meanwhile: kept
    if holds_them(target) {
        let _ = fs::remove_dir_all(&temp);
        return Ok(());
    }
    tracing::warn!(
        "{} is not the binary's copy of the model scripts (changed, a link, or not this user's alone): it is written \
         again",
        target.display()
    );
    let aside = work_name(place, "bad");
    let moved = fs::rename(target, &aside);
    let renamed = fs::rename(&temp, target);
    if moved.is_ok() {
        // removes a link itself, never what it points to
        let _ = fs::remove_dir_all(&aside);
    }
    if let Err(error) = renamed {
        let _ = fs::remove_dir_all(&temp);
        if !holds_them(target) {
            return Err(format!("{}: {error}", target.display()));
        }
    }
    Ok(())
}

/// A name for a work directory in `place` no other process (in this container or another) picks:
/// `.ml-<hash>.<pid>.<time>.<n>.<what>`.
fn work_name(place: &Path, what: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    place.join(format!(".ml-{}.{}.{nanos}.{n}.{what}", hash(), std::process::id()))
}

/// A new work directory in `place`, made private; never one that was there (another name is tried).
fn work_dir(place: &Path, what: &str) -> Result<PathBuf, String> {
    let mut last = String::new();
    for _ in 0..8 {
        let dir = work_name(place, what);
        match make_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(error) => last = error,
        }
    }
    Err(last)
}

/// The carried files written under `dir` (made new): the directories private, the files the user's alone.
fn write_files(dir: &Path) -> Result<(), String> {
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
/// refused when it is a link or not a directory, not the user's alone, or anything above it is not safe
/// ([`safe_path`]).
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
    own_alone(dir, &meta)?;
    safe_path(dir)
}

/// Every directory above `dir` (resolved) up to the root is one no one but the user and root may change: owned by the
/// helper's user or root, and not written by its group or others unless sticky (OpenSSH's `safe_path`; a group that
/// is the user's own, its id the user's, counts as the user). Anyone who could write one could move `dir` away and put
/// their own in its place. Elsewhere than Unix the system's own rights stand.
///
/// # Errors
///
/// The first that is not, named.
pub fn safe_path(dir: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let real = dir
            .canonicalize()
            .map_err(|error| format!("{}: {error}", dir.display()))?;
        let me = rustix::process::geteuid().as_raw();
        for above in real.ancestors().skip(1) {
            let meta = fs::symlink_metadata(above).map_err(|error| format!("{}: {error}", above.display()))?;
            if meta.uid() != me && meta.uid() != 0 {
                return Err(format!(
                    "{} (above {}) is owned by user {}, not this helper's ({me}) or root",
                    above.display(),
                    dir.display(),
                    meta.uid()
                ));
            }
            let sticky = meta.mode() & 0o1000 != 0;
            if !sticky && others_write(&meta) {
                return Err(format!(
                    "{} (above {}) may be written by its group or others (mode {:o}), who could replace it",
                    above.display(),
                    dir.display(),
                    meta.mode() & 0o7777
                ));
            }
        }
    }
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

/// Whether others than the user may write what `meta` describes: anyone, or its group unless that group is the user's
/// alone ([`private_group`]).
#[cfg(unix)]
fn others_write(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    meta.mode() & 0o002 != 0 || (meta.mode() & 0o020 != 0 && !private_group(meta.gid()))
}

/// Whether group `gid` is the helper's user's alone, as Debian's OpenSSH (its user-group-modes rule) takes a user
/// private group: the helper's user is not root and the group is not root's; the user is in it (its primary group in
/// `/etc/passwd`, or named a member in `/etc/group`); every `/etc/group` line of the gid names no member but the user;
/// and no other account in `/etc/passwd` has it as its primary group. Members that only a name service knows (LDAP,
/// SSSD, NIS through NSS) are not seen, so where groups come from one, keep directories above the copy free of group
/// write; either file not read, or holding NIS compat lines (`+`, `-`), is no.
#[cfg(unix)]
fn private_group(gid: u32) -> bool {
    let (Ok(passwd), Ok(groups)) = (fs::read_to_string("/etc/passwd"), fs::read_to_string("/etc/group")) else {
        return false;
    };
    private_group_in(gid, rustix::process::geteuid().as_raw(), &passwd, &groups)
}

/// [`private_group`] for user `me` with `passwd` and `group` as those files read.
#[cfg(unix)]
pub(crate) fn private_group_in(gid: u32, me: u32, passwd: &str, groups: &str) -> bool {
    if me == 0 || gid == 0 {
        return false;
    }
    // NIS compat entries (`+`, `-`) bring members and accounts these files do not show
    let compat = |text: &str| text.lines().any(|line| line.starts_with('+') || line.starts_with('-'));
    if compat(passwd) || compat(groups) {
        return false;
    }
    let mut user = None;
    let mut primary_here = false;
    for line in passwd.lines() {
        let fields: Vec<&str> = line.split(':').collect();
        let (Some(name), Some(uid), Some(primary)) = (fields.first(), fields.get(2), fields.get(3)) else {
            continue;
        };
        let uid: Option<u32> = uid.parse().ok();
        let primary: Option<u32> = primary.parse().ok();
        if uid == Some(me) {
            user = Some((*name).to_string());
            primary_here = primary == Some(gid);
        } else if primary == Some(gid) {
            return false;
        }
    }
    let Some(user) = user else {
        return false;
    };
    // every line of the gid (a gid may be listed twice): none names a member but the user
    let entries: Vec<Vec<&str>> = groups
        .lines()
        .map(|line| line.split(':').collect::<Vec<&str>>())
        .filter(|fields| fields.get(2).and_then(|id| id.parse::<u32>().ok()) == Some(gid))
        .collect();
    if entries.is_empty() {
        return false;
    }
    let mut named = false;
    for entry in &entries {
        for member in entry.get(3).copied().unwrap_or("").split(',').map(str::trim) {
            if member == user {
                named = true;
            } else if !member.is_empty() {
                return false;
            }
        }
    }
    // and the user is in it: its primary group, or named
    primary_here || named
}

/// A directory made for the user alone (0700 on Unix).
fn make_dir(dir: &Path) -> Result<(), String> {
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = fs::DirBuilder::new();
        builder.mode(0o700);
        builder
    };
    #[cfg(not(unix))]
    let builder = fs::DirBuilder::new();
    builder
        .create(dir)
        .map_err(|error| format!("{}: {error}", dir.display()))
}

/// A new file for the user alone (0600 on Unix).
fn write_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    #[cfg(unix)]
    let options = {
        use std::os::unix::fs::OpenOptionsExt;
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true).mode(0o600);
        options
    };
    #[cfg(not(unix))]
    let options = {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        options
    };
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
        if others_write(meta) {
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

/// Whether `dir` holds the carried files exactly and nothing else (no other file or directory, an empty one too):
/// every entry, the directory too, looked at without following a link, a real directory or file of the user's alone.
fn holds_them(dir: &Path) -> bool {
    let mut found = 0;
    walk(dir, "", &mut found) && found == FRAMEWORK_ML.len()
}

/// Whether `relative` is a directory of the carried files (`lib`, `lib/codec`).
fn carried_dir(relative: &str) -> bool {
    FRAMEWORK_ML
        .iter()
        .any(|(path, _)| path.strip_prefix(relative).is_some_and(|rest| rest.starts_with('/')))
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
            if !carried_dir(&at) || !walk(&path, &at, found) {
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

/// The lock file of copy `name` in `place`: `<name>.lock` beside it.
fn lock_file(place: &Path, name: &str) -> Result<fs::File, String> {
    let path = place.join(format!("{name}.lock"));
    // the place is the user's alone with safe directories above it ([`private_dir`]): no one else can put a link here
    #[cfg(unix)]
    let options = {
        use std::os::unix::fs::OpenOptionsExt;
        let mut options = fs::OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false).mode(0o600);
        options
    };
    #[cfg(not(unix))]
    let options = {
        let mut options = fs::OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        options
    };
    options
        .open(&path)
        .map_err(|error| format!("{}: {error}", path.display()))
}

/// Whether `file` (open, locked) is still the file at `path`: a cleanup that held it may have removed it meanwhile,
/// and a lock on a file no longer there guards nothing (Unix: device and inode; elsewhere lock files are never
/// removed).
fn still_there(file: &fs::File, path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match (file.metadata(), fs::metadata(path)) {
            (Ok(open), Ok(named)) => open.dev() == named.dev() && open.ino() == named.ino(),
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (file, path);
        true
    }
}

/// Holds copy `name` of `place` (a shared lock on its lock file) for this process's life.
fn hold(place: &Path, name: &str) -> Result<(), String> {
    let path = place.join(format!("{name}.lock"));
    for _ in 0..8 {
        let file = lock_file(place, name)?;
        file.lock_shared()
            .map_err(|error| format!("{}: {error}", path.display()))?;
        if still_there(&file, &path) {
            HELD.lock().unwrap_or_else(PoisonError::into_inner).push(file);
            return Ok(());
        }
    }
    Err(format!("{} kept being replaced as it was locked", path.display()))
}

/// Whether no helper holds copy `name` of `place`: its lock taken alone, the lock returned for as long as it is kept.
fn unheld(place: &Path, name: &str) -> Option<fs::File> {
    let file = lock_file(place, name).ok()?;
    file.try_lock().ok()?;
    still_there(&file, &place.join(format!("{name}.lock"))).then_some(file)
}

/// Whether `place` is on a network or user-space file system (NFS, SMB and CIFS, FUSE, AFS and kAFS, 9P, Ceph, Lustre,
/// GPFS), where another machine's helper may use a copy without this machine's locks seeing it: nothing there is
/// cleaned up. Linux's `statfs`; elsewhere no (documented: keep a copy shared across machines out of cleanup's way with
/// `--scripts`).
fn network_fs(place: &Path) -> bool {
    #[cfg(target_os = "linux")]
    {
        const NETWORK: [u32; 11] = [
            0x6969,      // NFS
            0x517B,      // SMB
            0xFF53_4D42, // CIFS
            0xFE53_4D42, // SMB2
            0x6573_5546, // FUSE
            0x5346_414F, // AFS
            0x0102_1997, // 9P
            0x00C3_6400, // Ceph
            0x0BD0_0BD0, // Lustre
            0x6B41_4653, // kAFS
            0x4750_4653, // GPFS
        ];
        match rustix::fs::statfs(place) {
            // the magic is 32 bits in a field of the target's width (a long, or a 32-bit word, signed on some): its low
            // 32 bits compared, so CIFS's and SMB2's do not sign-extend
            #[allow(clippy::unnecessary_cast)]
            Ok(stat) => NETWORK.contains(&(stat.f_type as u32)),
            Err(_) => true,
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = place;
        false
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

/// How long ago `meta`'s modification time was.
fn age(meta: &fs::Metadata) -> Duration {
    meta.modified()
        .ok()
        .and_then(|modified| SystemTime::now().duration_since(modified).ok())
        .unwrap_or_default()
}

/// Removes copy `name` of `place` (and its lock file) when this user owns it and no helper holds it.
/// With `unused_for`, only when the copy is still that old once its lock is taken (a helper may have used it meanwhile).
fn remove_copy(place: &Path, name: &str, unused_for: Option<Duration>) {
    let Some(_held) = unheld(place, name) else {
        return;
    };
    let path = place.join(name);
    if let Some(unused_for) = unused_for {
        if !fs::symlink_metadata(&path).is_ok_and(|meta| age(&meta) >= unused_for) {
            return;
        }
    }
    match fs::remove_dir_all(&path) {
        Ok(()) => {
            // removed while held, so a helper that opened it meanwhile sees it gone and locks the new one
            // ([`still_there`]); on Windows an open lock file cannot be removed, and none is
            #[cfg(unix)]
            let _ = fs::remove_file(place.join(format!("{name}.lock")));
            tracing::info!("removed {}, model scripts no helper uses", path.display());
        }
        Err(error) => tracing::warn!("{} was not removed: {error}", path.display()),
    }
}

/// The copies and work directories in `place` this user owns, by name, each with its metadata.
fn owned_entries(place: &Path) -> Vec<(String, fs::Metadata)> {
    let Ok(entries) = fs::read_dir(place) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            let meta = fs::symlink_metadata(entry.path()).ok()?;
            mine(&meta).then_some((name, meta))
        })
        .collect()
}

/// Whether `name` is a copy (`ml-<hash>`, not its lock file).
fn is_copy(name: &str) -> bool {
    name.starts_with("ml-") && !name.ends_with(".lock")
}

/// Removes from `place` what this user left there and no longer uses: another build's copy not used for
/// [`STALE_COPY`] that no helper holds, and a work directory older than [`STALE_WORK`]. `current` is kept.
fn remove_stale(place: &Path, current: &str) {
    if network_fs(place) {
        tracing::debug!(
            "{} is on a network file system: no copy there is cleaned up",
            place.display()
        );
        return;
    }
    for (name, meta) in owned_entries(place) {
        let work = name.starts_with(".ml-") && (name.ends_with(".tmp") || name.ends_with(".bad"));
        if work && age(&meta) >= STALE_WORK {
            let path = place.join(&name);
            if let Err(error) = fs::remove_dir_all(&path) {
                tracing::warn!("{} was not removed: {error}", path.display());
            }
        } else if is_copy(&name) && name != current && age(&meta) >= STALE_COPY {
            remove_copy(place, &name, Some(STALE_COPY));
        }
    }
}

/// Removes the copies in `place`, one passed over for an earlier place (an older `.scripts` once the cache is used),
/// that this user owns and no helper holds; nothing when the place is not safe.
fn remove_unheld(place: &Path) {
    let safe = fs::symlink_metadata(place).is_ok_and(|meta| meta.is_dir() && own_alone(place, &meta).is_ok());
    if !safe || safe_path(place).is_err() || network_fs(place) {
        return;
    }
    for (name, _) in owned_entries(place) {
        if is_copy(&name) {
            remove_copy(place, &name, None);
        }
    }
}
