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

//! The reflink workspace path (agent-code 03 §3.1, IP-2.4): the quota estimate for a retained seed copy and the
//! file-by-file `FICLONE` clone of a seed copy into a work root.
//!
//! | Rule | Why |
//! |---|---|
//! | Source and destination resolve under one configured mount | The node agent refuses paths outside its key's mount |
//! | Every entry is on the mount's device | `FICLONE` cannot cross devices; a nested mount is refused, not copied |
//! | A file that cannot be cloned fails the clone; there is no copy fallback | A silent copy breaks the start time and the `df` budget |
//! | Links are not followed; only files, directories and symlinks are cloned | A seed holds no devices, FIFOs or sockets |
//! | The clone stops at the booking's bytes or inodes and removes the partial copy | The booking is the limit, before the XFS hard quota |
//! | Modes and times are kept; owners are not | The node agent applies ownership after the clone (03 §3.4) |

#[cfg(unix)]
use std::fs::{self, File, OpenOptions};
#[cfg(not(unix))]
use std::fs;
use std::io;
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
#[cfg(unix)]
use std::path::{Component, Path, PathBuf};
#[cfg(not(unix))]
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
#[cfg(not(unix))]
use std::time::Duration;

const MIB: u64 = 1024 * 1024;

/// The filesystem sizes the estimate uses.
#[derive(Clone, Copy, Debug)]
pub struct Geometry {
    /// File allocation unit.
    pub block: u64,
    /// Directory block size.
    pub dir_block: u64,
    /// The longest symlink target stored inline.
    pub inline_symlink: u64,
}

impl Geometry {
    /// XFS defaults: 4 KiB blocks and directory blocks; short targets live in the inode.
    pub const XFS: Geometry = Geometry {
        block: 4096,
        dir_block: 4096,
        inline_symlink: 156,
    };
}

/// The quota for a retained copy or a work root (03 §3.1 steps 1–6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Estimate {
    /// The byte hard limit.
    pub bytes: u64,
    /// The inode hard limit.
    pub inodes: u64,
    /// Files, directories and symlinks, the root included.
    pub entries: u64,
}

fn round_up(value: u64, unit: u64) -> u64 {
    value.div_ceil(unit.max(1)) * unit.max(1)
}

/// The quota estimate for the tree at `root`. `project_bytes` is the measured XFS project use from the seed row.
pub fn estimate(root: &Path, geometry: &Geometry, project_bytes: Option<u64>) -> io::Result<Estimate> {
    let mut files = 0u64;
    let mut dirs = 0u64;
    let mut symlinks = 0u64;
    let mut entries = 1u64;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let mut dir_bytes = 0u64;
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            entries += 1;
            let name = entry.file_name().len() as u64;
            dir_bytes += 8 * (name + 12).div_ceil(8);
            let meta = entry.path().symlink_metadata()?;
            if meta.is_dir() {
                stack.push(entry.path());
            } else if meta.file_type().is_symlink() {
                let target = fs::read_link(entry.path())?.as_os_str().len() as u64;
                if target > geometry.inline_symlink {
                    symlinks += geometry.block;
                }
            } else {
                files += round_up(meta.len(), geometry.block);
            }
        }
        dirs += round_up(dir_bytes, geometry.dir_block);
    }
    let mut bytes = files + 2 * dirs + symlinks;
    bytes += (bytes / 10).max(64 * MIB);
    if let Some(measured) = project_bytes {
        bytes = bytes.max(measured + measured / 10);
    }
    Ok(Estimate {
        bytes: round_up(bytes, geometry.block),
        inodes: entries + entries.div_ceil(10).max(1024),
        entries,
    })
}

/// The booked limits for one clone.
#[derive(Clone, Copy, Debug)]
pub struct Booking {
    pub bytes: u64,
    pub inodes: u64,
}

impl From<Estimate> for Booking {
    fn from(estimate: Estimate) -> Self {
        Booking {
            bytes: estimate.bytes,
            inodes: estimate.inodes,
        }
    }
}

/// Why a clone was refused or failed. Every failure after the destination exists removes it.
#[derive(Debug)]
pub enum CloneError {
    /// A path resolves outside the mount, or the destination name is not one plain component.
    Outside,
    /// An entry is on another device than the mount.
    OtherDevice(PathBuf),
    /// The destination exists.
    Exists,
    /// An entry is not a file, directory or symlink.
    Unsupported(PathBuf),
    /// The filesystem refused `FICLONE` for a file.
    NoReflink(PathBuf, io::Error),
    /// The tree is larger than the booking.
    OverBooking,
    Io(io::Error),
}

impl From<io::Error> for CloneError {
    fn from(error: io::Error) -> Self {
        CloneError::Io(error)
    }
}

impl std::fmt::Display for CloneError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CloneError::Outside => write!(f, "path outside the mount"),
            CloneError::OtherDevice(path) => write!(f, "{} is on another device", path.display()),
            CloneError::Exists => write!(f, "the destination exists"),
            CloneError::Unsupported(path) => write!(f, "{} is not a file, directory or symlink", path.display()),
            CloneError::NoReflink(path, error) => write!(f, "no reflink for {}: {error}", path.display()),
            CloneError::OverBooking => write!(f, "the tree is larger than the booking"),
            CloneError::Io(error) => write!(f, "{error}"),
        }
    }
}

/// What one clone made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cloned {
    pub files: u64,
    pub dirs: u64,
    pub symlinks: u64,
    /// Logical file bytes, each rounded up to 4 KiB, as the booking counts them.
    pub bytes: u64,
    pub elapsed: Duration,
}

/// Clone the seed copy at `src` into the new directory `dst`. Both resolve under `mount`.
#[cfg(unix)]
pub fn clone_tree(mount: &Path, src: &Path, dst: &Path, booking: &Booking) -> Result<Cloned, CloneError> {
    let started = Instant::now();
    let mount = mount.canonicalize()?;
    let device = fs::metadata(&mount)?.dev();
    let src = src.canonicalize()?;
    let name = match dst.components().next_back() {
        Some(Component::Normal(name)) => name.to_owned(),
        _ => return Err(CloneError::Outside),
    };
    let parent = dst.parent().ok_or(CloneError::Outside)?.canonicalize()?;
    if !src.starts_with(&mount) || !parent.starts_with(&mount) || src == mount {
        return Err(CloneError::Outside);
    }
    let dst = parent.join(name);
    if dst.symlink_metadata().is_ok() {
        return Err(CloneError::Exists);
    }
    if dst.starts_with(&src) {
        return Err(CloneError::Outside);
    }
    for path in [&src, &parent] {
        if fs::metadata(path)?.dev() != device {
            return Err(CloneError::OtherDevice(path.clone()));
        }
    }
    let mut copy = Copy {
        device,
        booking: *booking,
        made: Cloned::default(),
        dirs: Vec::new(),
    };
    match copy.tree(&src, &dst) {
        Ok(()) => {
            copy.made.elapsed = started.elapsed();
            Ok(copy.made)
        }
        Err(error) => {
            remove_partial(&dst);
            Err(error)
        }
    }
}

/// Make the partial copy writable and remove it. A read-only directory would stop `remove_dir_all`.
#[cfg(unix)]
fn remove_partial(dst: &Path) {
    let mut stack = vec![dst.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(meta) = dir.symlink_metadata() else { continue };
        if !meta.is_dir() {
            continue;
        }
        let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
        if let Ok(entries) = fs::read_dir(&dir) {
            stack.extend(entries.flatten().map(|entry| entry.path()));
        }
    }
    let _ = fs::remove_dir_all(dst);
}

#[cfg(unix)]
struct Copy {
    device: u64,
    booking: Booking,
    made: Cloned,
    /// Directories whose mode and times are set after their children.
    dirs: Vec<(PathBuf, fs::Metadata)>,
}

#[cfg(unix)]
impl Copy {
    fn count(&mut self, bytes: u64) -> Result<(), CloneError> {
        self.made.bytes += round_up(bytes, 4096);
        let entries = self.made.files + self.made.dirs + self.made.symlinks;
        if self.made.bytes > self.booking.bytes || entries > self.booking.inodes {
            return Err(CloneError::OverBooking);
        }
        Ok(())
    }

    fn tree(&mut self, src: &Path, dst: &Path) -> Result<(), CloneError> {
        let mut stack = vec![(src.to_path_buf(), dst.to_path_buf())];
        while let Some((from, to)) = stack.pop() {
            let meta = from.symlink_metadata()?;
            if meta.dev() != self.device {
                return Err(CloneError::OtherDevice(from));
            }
            let kind = meta.file_type();
            if kind.is_dir() {
                fs::DirBuilder::new().mode(0o700).create(&to)?;
                self.made.dirs += 1;
                self.count(0)?;
                for entry in fs::read_dir(&from)? {
                    let entry = entry?;
                    stack.push((entry.path(), to.join(entry.file_name())));
                }
                self.dirs.push((to, meta));
            } else if kind.is_symlink() {
                std::os::unix::fs::symlink(fs::read_link(&from)?, &to)?;
                self.made.symlinks += 1;
                self.count(0)?;
            } else if kind.is_file() {
                self.made.files += 1;
                self.count(meta.len())?;
                clone_file(&from, &to, &meta)?;
            } else {
                return Err(CloneError::Unsupported(from));
            }
        }
        // Children first, so a read-only directory does not stop its own children.
        while let Some((dir, meta)) = self.dirs.pop() {
            let file = File::open(&dir)?;
            file.set_permissions(fs::Permissions::from_mode(meta.mode() & 0o7777))?;
            file.set_times(times(&meta))?;
        }
        Ok(())
    }
}

#[cfg(unix)]
fn times(meta: &fs::Metadata) -> fs::FileTimes {
    let at = |secs: i64, nanos: i64| {
        let offset = Duration::new(secs.unsigned_abs(), nanos.clamp(0, 999_999_999) as u32);
        if secs >= 0 {
            UNIX_EPOCH + offset
        } else {
            UNIX_EPOCH.checked_sub(offset).unwrap_or(SystemTime::UNIX_EPOCH)
        }
    };
    fs::FileTimes::new()
        .set_accessed(at(meta.atime(), meta.atime_nsec()))
        .set_modified(at(meta.mtime(), meta.mtime_nsec()))
}

#[cfg(unix)]
fn clone_file(from: &Path, to: &Path, meta: &fs::Metadata) -> Result<(), CloneError> {
    // limit: workspace.clone
    let source = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(from)?;
    // limit: workspace.clone
    let target = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(to)?;
    ficlone(&source, &target).map_err(|error| CloneError::NoReflink(from.to_path_buf(), error))?;
    target.set_permissions(fs::Permissions::from_mode(meta.mode() & 0o7777))?;
    target.set_times(times(meta))?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn ficlone(source: &File, target: &File) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    // SAFETY: both descriptors are open for the life of the call; FICLONE takes the source descriptor as its argument.
    let rc = unsafe { libc::ioctl(target.as_raw_fd(), libc::FICLONE, source.as_raw_fd()) };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(all(unix, not(target_os = "linux")))]
fn ficlone(_source: &File, _target: &File) -> io::Result<()> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

/// Clone the seed copy at `src` into the new directory `dst`. Unsupported on non-Unix platforms.
#[cfg(not(unix))]
pub fn clone_tree(_mount: &Path, _src: &Path, _dst: &Path, _booking: &Booking) -> Result<Cloned, CloneError> {
    Err(CloneError::Io(io::Error::from(io::ErrorKind::Unsupported)))
}

/// Free bytes on the filesystem that holds `path`, for the `df` check.
#[cfg(unix)]
pub fn free_bytes(path: &Path) -> io::Result<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c_path = std::ffi::CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    // SAFETY: statvfs writes only into the zeroed struct; the path is a valid C string.
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c_path.as_ptr(), &mut stat) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(stat.f_bavail as u64 * stat.f_frsize as u64)
}

/// Free bytes on the filesystem that holds `path`. Unsupported on non-Unix platforms.
#[cfg(not(unix))]
pub fn free_bytes(_path: &Path) -> io::Result<u64> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}
