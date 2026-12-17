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

//! Which of the models' files were found to have the SHA-256 the catalog gives, so one that did not change since is not
//! read whole again at each start (Qwen4's 37 GB take half a minute).
//!
//! A file is unchanged when it is the same file ([`FileIdentity`]): the device, the mount and the inode, the size, the time
//! of its last write and that of its last change of any kind, which no copy and no `touch` sets back; and the system has
//! not started again since ([`boot`]), as a disk can be written beneath the file system while it is not running. That is known on file
//! systems of this machine whose inodes and change times are the disk's own; on any other (a network mount, FUSE, FAT)
//! a file has no identity, and it is checked as if it was never seen. So is one that changed less than [`SETTLED`]
//! before its check, whose times may be too coarse to tell a later write.
//!
//! The record ([`Checks`]) is the server's alone, by what the server read itself: a file in the runtime's `db/`, which the
//! model helper may not write and which is not beside the models. It is no guard against one who writes as the server's
//! user or as root: they could write the record, or the server's program.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// How long a file must be unchanged before its check for that to be kept.
pub const SETTLED: Duration = Duration::from_secs(10);
/// How often one that waits for a check looks at its own bounds.
const POLL: Duration = Duration::from_millis(50);
/// The most files read at once: one takes a core, and few disks give more than this many of them their rate.
const AT_ONCE: usize = 4;

/// What tells whether a file is the one it was, and unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileIdentity {
    pub device: u64,
    /// The mount, where the system tells it (Linux's `statx`), so the same disk mounted anew is another; else 0.
    #[serde(default)]
    pub mount: u64,
    /// The inode, or both halves of a Windows file id.
    pub file: [u64; 2],
    pub size: u64,
    /// The last write and the last change, in nanoseconds since 1970 (a Windows time as it is).
    pub modified: i64,
    pub changed: i64,
}

impl FileIdentity {
    /// The identity of an open file; `None` where its file system gives none that holds.
    pub fn of(file: &File) -> Option<Self> {
        let meta = file.metadata().ok()?;
        meta.is_file().then(|| system::identity(file, &meta)).flatten()
    }

    /// [`FileIdentity::of`] the file that `path` leads to.
    pub fn of_path(path: &Path) -> Option<Self> {
        Self::of(&File::open(path).ok()?)
    }
}

/// A file of a model with the hash it was found to have while it was `identity`: what the server tells the helper, which
/// checks any other itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckedFile {
    /// Relative to the model's directory, as the catalog names it.
    pub file: String,
    pub sha256: String,
    pub identity: FileIdentity,
}

impl CheckedFile {
    /// Whether `path` is still the file that was found to have the hash `expected`.
    pub fn holds(&self, path: &Path, expected: &str) -> bool {
        self.sha256.eq_ignore_ascii_case(expected) && FileIdentity::of_path(path) == Some(self.identity)
    }
}

/// What a file was found to have.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Found {
    sha256: String,
    identity: FileIdentity,
    /// When, in milliseconds since 1970.
    checked: i64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Record {
    /// The start of the system it was made in ([`boot`]).
    #[serde(default)]
    boot: Option<String>,
    files: BTreeMap<PathBuf, Found>,
}

#[derive(Debug, Default)]
struct State {
    /// By the file's path with every link followed.
    found: BTreeMap<PathBuf, Found>,
    running: BTreeSet<PathBuf>,
    reading: usize,
}

/// The server's record of the files checked, and the checks that run.
#[derive(Debug)]
pub struct Checks {
    record: PathBuf,
    settled: Duration,
    state: Mutex<State>,
    /// A check ended, or a place to read is free.
    changed: Condvar,
    /// One writes the record at a time.
    writing: Mutex<()>,
    stop: AtomicBool,
}

impl Checks {
    /// The checks kept in the file `record`. One that others than its owner may write, or that is another user's, counts
    /// for nothing.
    pub fn open(record: PathBuf) -> Arc<Self> {
        Self::with_settled(record, SETTLED)
    }

    /// [`Checks::open`] with another [`SETTLED`], for a test.
    pub fn with_settled(record: PathBuf, settled: Duration) -> Arc<Self> {
        let found = match read(&record) {
            Ok(found) => found,
            Err(error) if error.kind() == io::ErrorKind::NotFound => BTreeMap::new(),
            Err(error) => {
                tracing::warn!(
                    "the record of the models' checked files {} is not used, so they are checked again: {error}",
                    record.display()
                );
                BTreeMap::new()
            }
        };
        Arc::new(Self {
            record,
            settled,
            state: Mutex::new(State {
                found,
                ..State::default()
            }),
            changed: Condvar::new(),
            writing: Mutex::new(()),
            stop: AtomicBool::new(false),
        })
    }

    /// The identity of `path` when it is unchanged since it was found to have the hash `expected`.
    pub fn unchanged(&self, path: &Path, expected: &str) -> Option<FileIdentity> {
        self.last(path, expected).map(|found| found.identity)
    }

    /// When `path`, unchanged since, was found to have the hash `expected`, in milliseconds since 1970.
    pub fn checked_at(&self, path: &Path, expected: &str) -> Option<i64> {
        self.last(path, expected).map(|found| found.checked)
    }

    /// The hash `path`, unchanged since, was found to have, whatever is expected.
    pub fn has(&self, path: &Path) -> Option<String> {
        let real = path.canonicalize().ok()?;
        let found = self.state().found.get(&real).cloned()?;
        (FileIdentity::of_path(&real) == Some(found.identity)).then_some(found.sha256)
    }

    fn last(&self, path: &Path, expected: &str) -> Option<Found> {
        let real = path.canonicalize().ok()?;
        let found = self.state().found.get(&real).cloned()?;
        (found.sha256.eq_ignore_ascii_case(expected) && FileIdentity::of_path(&real) == Some(found.identity))
            .then_some(found)
    }

    /// Reads whole each of `paths` that changed since it was read last, or every one with `anew`, several at once and each
    /// once for all who ask, and waits for that while `go_on`. One that has no identity, or changed just now, is
    /// not read here. What is read is read to its end, also when nobody waits any more.
    pub fn check(self: &Arc<Self>, paths: &[PathBuf], anew: bool, go_on: &dyn Fn() -> bool) {
        let mut asked = Vec::new();
        for path in paths {
            let Ok(real) = path.canonicalize() else { continue };
            let Some(identity) = FileIdentity::of_path(&real).filter(|identity| self.is_settled(identity)) else {
                continue;
            };
            let mut state = self.state();
            let known = state.found.get(&real).is_some_and(|found| found.identity == identity);
            if !state.running.contains(&real) {
                if known && !anew {
                    continue;
                }
                state.running.insert(real.clone());
                drop(state);
                self.start(real.clone());
            }
            asked.push(real);
        }
        let mut state = self.state();
        while asked.iter().any(|path| state.running.contains(path)) && go_on() {
            state = self
                .changed
                .wait_timeout(state, POLL)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Ends the checks that run, as the server stops.
    pub fn shutdown(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.changed.notify_all();
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn is_settled(&self, identity: &FileIdentity) -> bool {
        let before = SystemTime::now().checked_sub(self.settled);
        before.is_some_and(|before| identity.changed <= system::time(before))
    }

    fn start(self: &Arc<Self>, real: PathBuf) {
        let (checks, path) = (Arc::clone(self), real.clone());
        let started = std::thread::Builder::new()
            .name("ml-check-file".to_string())
            .spawn(move || {
                let _running = Running(&checks, &path);
                match checks.found_in(&path) {
                    Ok(Some(found)) => {
                        checks.state().found.insert(path.clone(), found);
                        checks.save();
                    }
                    Ok(None) => {}
                    Err(error) => tracing::warn!("{} was not checked: {error}", path.display()),
                }
            });
        if let Err(error) = started {
            tracing::error!("{} was not checked: {error}", real.display());
            self.state().running.remove(&real);
        }
    }

    /// What `path` has, read whole; `None` when it changed meanwhile or the server stops.
    fn found_in(&self, path: &Path) -> io::Result<Option<Found>> {
        let _place = self.place();
        let mut file = File::open(path)?;
        let Some(identity) = FileIdentity::of(&file).filter(|identity| self.is_settled(identity)) else {
            return Ok(None);
        };
        let mut hasher = Sha256::new();
        let mut piece = vec![0u8; 1 << 20];
        loop {
            if self.stop.load(Ordering::SeqCst) {
                return Ok(None);
            }
            match file.read(&mut piece)? {
                0 => break,
                read => hasher.update(&piece[..read]),
            }
        }
        #[cfg(all(test, unix))]
        tests::read_whole(path);
        // written, or another file in its place, while it was read
        if FileIdentity::of(&file) != Some(identity) || FileIdentity::of_path(path) != Some(identity) {
            return Ok(None);
        }
        Ok(Some(Found {
            sha256: hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect(),
            identity,
            checked: millis(SystemTime::now()),
        }))
    }

    /// One of the places to read, held until it is dropped.
    fn place(&self) -> Reading<'_> {
        let most = std::thread::available_parallelism()
            .map_or(1, |cores| cores.get() / 2)
            .clamp(1, AT_ONCE);
        let mut state = self.state();
        while state.reading >= most {
            state = self.changed.wait(state).unwrap_or_else(PoisonError::into_inner);
        }
        state.reading += 1;
        Reading(self)
    }

    /// Writes the record, without the files that are gone.
    fn save(&self) {
        let _writing = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        let record = {
            let mut state = self.state();
            state.found.retain(|path, _| path.exists());
            Record {
                boot: boot(),
                files: state.found.clone(),
            }
        };
        if let Err(error) = write(&self.record, &record) {
            tracing::warn!(
                "the record of the models' checked files {} was not written: {error}",
                self.record.display()
            );
        }
    }
}

struct Running<'a>(&'a Checks, &'a PathBuf);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.state().running.remove(self.1);
        self.0.changed.notify_all();
    }
}

struct Reading<'a>(&'a Checks);

impl Drop for Reading<'_> {
    fn drop(&mut self) {
        self.0.state().reading -= 1;
        self.0.changed.notify_all();
    }
}

fn millis(time: SystemTime) -> i64 {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
}

fn read(path: &Path) -> io::Result<BTreeMap<PathBuf, Found>> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    // the record itself, never where a link would lead
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, rustix::fs::OFlags::NOFOLLOW.bits().cast_signed());
    let mut file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("it is not a file"));
    }
    system::is_ours(&file)?;
    let mut text = String::new();
    file.read_to_string(&mut text)?;
    let record: Record = serde_json::from_str(&text)?;
    // of another start of the system, when a disk may have been written beneath its file system; none where it is not known
    if record.boot != boot() {
        return Ok(BTreeMap::new());
    }
    Ok(record.files)
}

/// The start of this system: Linux's boot id; `None` where it is not known.
fn boot() -> Option<String> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let id = fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
        Some(id.trim().to_string()).filter(|id| !id.is_empty())
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    None
}

/// In place at once, and its owner's alone.
fn write(path: &Path, record: &Record) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let part = path.with_extension(format!("{}.part", std::process::id()));
    let _ = fs::remove_file(&part);
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let written = options.open(&part).and_then(|mut file| {
        file.write_all(&serde_json::to_vec_pretty(record)?)?;
        file.sync_all()
    });
    let placed = written.and_then(|()| fs::rename(&part, path));
    if placed.is_err() {
        let _ = fs::remove_file(&part);
    }
    placed
}

#[cfg(unix)]
mod system {
    use std::fs::{File, Metadata};
    use std::io;
    use std::os::unix::fs::MetadataExt;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::FileIdentity;

    pub(super) fn identity(file: &File, meta: &Metadata) -> Option<FileIdentity> {
        if !is_own_disk(file) || meta.ino() == 0 {
            return None;
        }
        Some(FileIdentity {
            device: meta.dev(),
            mount: mount_of(file),
            file: [meta.ino(), 0],
            size: meta.len(),
            modified: nanos(meta.mtime(), meta.mtime_nsec())?,
            changed: nanos(meta.ctime(), meta.ctime_nsec())?,
        })
    }

    /// Linux's id of the mount the file is on (`statx`, since 5.8), 0 where it does not tell.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    fn mount_of(file: &File) -> u64 {
        use rustix::fs::{statx, AtFlags, StatxFlags};
        statx(file, "", AtFlags::EMPTY_PATH, StatxFlags::MNT_ID)
            .ok()
            .filter(|stat| stat.stx_mask & StatxFlags::MNT_ID.bits() != 0)
            .map_or(0, |stat| stat.stx_mnt_id)
    }

    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    fn mount_of(_file: &File) -> u64 {
        0
    }

    fn nanos(seconds: i64, nanos: i64) -> Option<i64> {
        seconds.checked_mul(1_000_000_000)?.checked_add(nanos)
    }

    /// `time` as [`FileIdentity::changed`] has it.
    pub(super) fn time(time: SystemTime) -> i64 {
        let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
        i64::try_from(since.as_nanos()).unwrap_or(i64::MAX)
    }

    /// A file system whose inodes stay and whose change time the kernel sets: the ones known to be so.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    fn is_own_disk(file: &File) -> bool {
        // linux/magic.h: ext2 to ext4, XFS, Btrfs, F2FS, bcachefs, tmpfs, overlayfs; and OpenZFS's
        const KNOWN: [u64; 8] = [
            0xef53,
            0x5846_5342,
            0x9123_683e,
            0xf2f5_2010,
            0xca45_1a4e,
            0x0102_1994,
            0x794c_7630,
            0x2fc1_2fc1,
        ];
        rustix::fs::fstatfs(file).is_ok_and(|stat| {
            // its type's width and sign are the architecture's
            let kind = u64::try_from(stat.f_type).unwrap_or_default() & 0xffff_ffff;
            KNOWN.contains(&kind)
        })
    }

    #[cfg(any(target_os = "macos", target_os = "ios"))]
    fn is_own_disk(file: &File) -> bool {
        rustix::fs::fstatfs(file).is_ok_and(|stat| {
            let name: Vec<u8> = stat
                .f_fstypename
                .iter()
                .take_while(|ch| **ch != 0)
                .filter_map(|ch| u8::try_from(*ch).ok())
                .collect();
            name == b"apfs" || name == b"hfs"
        })
    }

    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos", target_os = "ios")))]
    fn is_own_disk(_file: &File) -> bool {
        false
    }

    /// Refuses a record that another user could have written.
    pub(super) fn is_ours(file: &File) -> io::Result<()> {
        let meta = file.metadata()?;
        if meta.uid() != rustix::process::geteuid().as_raw() || meta.mode() & 0o022 != 0 {
            return Err(io::Error::other(
                "others than its owner, the server's user, may write it",
            ));
        }
        Ok(())
    }
}

#[cfg(windows)]
mod system {
    use std::fs::{File, Metadata};
    use std::io;
    use std::os::windows::io::AsRawHandle;
    use std::time::{SystemTime, UNIX_EPOCH};

    use windows_sys::Win32::Storage::FileSystem::{
        FileBasicInfo, FileIdInfo, GetFileInformationByHandleEx, GetVolumeInformationByHandleW, FILE_BASIC_INFO,
        FILE_ID_INFO, FILE_INFO_BY_HANDLE_CLASS,
    };

    use super::FileIdentity;

    /// 1970 in a Windows time, which counts 100 ns from 1601.
    const EPOCH: i64 = 116_444_736_000_000_000;

    pub(super) fn identity(file: &File, meta: &Metadata) -> Option<FileIdentity> {
        if !is_own_disk(file) {
            return None;
        }
        let id: FILE_ID_INFO = told(file, FileIdInfo)?;
        let times: FILE_BASIC_INFO = told(file, FileBasicInfo)?;
        if times.ChangeTime == 0 {
            return None;
        }
        let whole = u128::from_le_bytes(id.FileId.Identifier);
        Some(FileIdentity {
            device: id.VolumeSerialNumber,
            mount: 0,
            file: [(whole & u128::from(u64::MAX)) as u64, (whole >> 64) as u64],
            size: meta.len(),
            modified: times.LastWriteTime,
            changed: times.ChangeTime,
        })
    }

    /// What Windows tells of an open file in `class`, whose structure is `T`.
    fn told<T: Default>(file: &File, class: FILE_INFO_BY_HANDLE_CLASS) -> Option<T> {
        let mut told = T::default();
        let size = u32::try_from(std::mem::size_of::<T>()).ok()?;
        // SAFETY: the handle is the open file's, and `told` is the structure of `class`, plain numbers, with its size
        // (GetFileInformationByHandleEx's contract; both callers name the pair).
        let done = unsafe {
            GetFileInformationByHandleEx(file.as_raw_handle(), class, std::ptr::from_mut(&mut told).cast(), size)
        };
        (done != 0).then_some(told)
    }

    /// NTFS and ReFS, whose file ids stay and which keep a change time.
    fn is_own_disk(file: &File) -> bool {
        let mut name = [0u16; 32];
        let length = u32::try_from(name.len()).unwrap_or_default();
        // SAFETY: the handle is the open file's, `name` has `length` places, and each other output may be null
        // (GetVolumeInformationByHandleW's contract).
        let done = unsafe {
            GetVolumeInformationByHandleW(
                file.as_raw_handle(),
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                name.as_mut_ptr(),
                length,
            )
        };
        let name = String::from_utf16_lossy(&name);
        done != 0 && ["NTFS", "ReFS"].contains(&name.trim_end_matches('\0'))
    }

    pub(super) fn time(time: SystemTime) -> i64 {
        let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
        i64::try_from(since.as_nanos() / 100).unwrap_or(i64::MAX - EPOCH) + EPOCH
    }

    /// The runtime's `db/` has the rights its owner gave it: Windows has no mode to look at.
    pub(super) fn is_ours(_file: &File) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(not(any(unix, windows)))]
mod system {
    use std::fs::{File, Metadata};
    use std::io;
    use std::time::SystemTime;

    use super::FileIdentity;

    pub(super) fn identity(_file: &File, _meta: &Metadata) -> Option<FileIdentity> {
        None
    }

    pub(super) fn time(_time: SystemTime) -> i64 {
        0
    }

    pub(super) fn is_ours(_file: &File) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(all(test, unix))]
#[path = "checked_tests.rs"]
mod tests;
