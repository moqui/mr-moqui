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

//! A folder that a container wrote, walked, read and deleted by this server. What is in it is the run's doing: a hundred
//! thousand nested folders, paths longer than any the system takes, folders nobody may list, links that lead out. So
//! nothing here recurses or holds more than a few descriptors, every folder is opened from the top with no link followed on
//! the way, and what cannot be looked at is said, never passed over.

use std::io::{Error, ErrorKind, Result};
use std::path::Path;
#[cfg(unix)]
use std::time::Duration;
use std::time::Instant;

/// The longest path under the top that is walked: what the system takes in one call.
pub(super) const PATH_BYTES: usize = 4095;
/// The most entries a walk looks at, and the most it holds of the paths of folders it has yet to open.
const ENTRIES: usize = 1_000_000;
const PENDING_BYTES: usize = 64 * 1024 * 1024;
/// The most descriptors of a container's processes that are looked at.
#[cfg(unix)]
const DESCRIPTORS: usize = 100_000;
/// How long a deletion may take, which something that goes on writing the folder would keep from ending.
#[cfg(unix)]
const REMOVAL: Duration = Duration::from_secs(60);

/// What a walk meets.
pub(super) enum Met<'a> {
    /// A file, folder, link or anything else, by its path under the top and its name in the folder it is in.
    Entry(&'a Entry<'a>),
    /// A folder that cannot be listed: no right to, or its path is too long.
    Shut(&'a [u8]),
    /// More entries than a walk looks at, or its time is over: it ends here.
    TooMany,
}

/// What the files of a run take on the disk, as far as it was learned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Size {
    Bytes(u64),
    /// Something shuts it: a folder that cannot be listed, a process whose descriptors cannot be seen.
    Unknown,
    /// There was more to look at than the time allowed.
    Late,
}

/// What tells that a file, folder or link is as it was left: a program may set the time it was modified, and not the time it
/// was changed in any way, as by another text, a new name or that time itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Left {
    pub inode: u64,
    /// Seconds and nanoseconds.
    pub changed: (i64, i64),
    pub modified: (i64, i64),
}

#[cfg(unix)]
pub(super) use unix::*;

#[cfg(unix)]
mod unix {
    use std::ffi::{CStr, CString};
    use std::fs::File;
    use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
    use std::os::unix::ffi::OsStrExt;

    use rustix::fs::{
        fchmod, fstat, openat, renameat, statat, unlinkat, AtFlags, Dir, FileType, Mode, OFlags, Stat, CWD,
    };
    use rustix::io::Errno;

    use super::{
        Duration, Error, ErrorKind, Instant, Met, Path, Result, Size, DESCRIPTORS, ENTRIES, PATH_BYTES, PENDING_BYTES,
        REMOVAL,
    };

    /// An entry of a walk.
    pub(in super::super) struct Entry<'a> {
        pub path: &'a [u8],
        name: &'a CStr,
        dir: BorrowedFd<'a>,
        stat: Stat,
    }

    impl Entry<'_> {
        fn kind(&self) -> FileType {
            FileType::from_raw_mode(self.stat.st_mode)
        }

        pub(in super::super) fn is_dir(&self) -> bool {
            self.kind() == FileType::Directory
        }

        pub(in super::super) fn is_file(&self) -> bool {
            self.kind() == FileType::RegularFile
        }

        /// Where a link leads; `None` for anything else.
        pub(in super::super) fn link(&self) -> Option<std::path::PathBuf> {
            if self.kind() != FileType::Symlink {
                return None;
            }
            let to = rustix::fs::readlinkat(self.dir, self.name, Vec::new()).ok()?;
            Some(std::ffi::OsStr::from_bytes(to.to_bytes()).into())
        }

        /// Its permissions, with the bits that run it as another user.
        #[allow(clippy::unnecessary_cast)] // another width on another system
        pub(in super::super) fn mode(&self) -> u32 {
            self.stat.st_mode as u32 & 0o7777
        }

        pub(in super::super) fn size(&self) -> u64 {
            u64::try_from(self.stat.st_size).unwrap_or(0)
        }

        /// What it takes on the disk: at least half a kilobyte, so files with nothing in them count.
        pub(in super::super) fn bytes(&self) -> u64 {
            u64::try_from(self.stat.st_blocks)
                .unwrap_or(0)
                .saturating_mul(512)
                .max(512)
        }

        /// What tells a file with more names than one from another; `None` for one with a single name.
        pub(in super::super) fn shared(&self) -> Option<u64> {
            (self.is_file() && self.stat.st_nlink > 1).then_some(self.stat.st_ino)
        }

        /// [`Left`] of it now.
        #[allow(clippy::unnecessary_cast)] // another width on another system
        pub(in super::super) fn left(&self) -> super::Left {
            let stat = &self.stat;
            super::Left {
                inode: stat.st_ino as u64,
                changed: (stat.st_ctime as i64, stat.st_ctime_nsec as i64),
                modified: (stat.st_mtime as i64, stat.st_mtime_nsec as i64),
            }
        }

        /// The file itself, when it still is one.
        pub(in super::super) fn open(&self) -> Option<File> {
            plain_file(openat(self.dir, self.name, FILE, Mode::empty()).ok()?).ok()
        }

        pub(in super::super) fn modified(&self) -> Option<std::time::SystemTime> {
            self.open()?.metadata().ok()?.modified().ok()
        }
    }

    const FOLDER: OFlags = OFlags::RDONLY
        .union(OFlags::DIRECTORY)
        .union(OFlags::NOFOLLOW)
        .union(OFlags::CLOEXEC);
    /// Not blocking, so a pipe with no writer is not waited for.
    const FILE: OFlags = OFlags::RDONLY
        .union(OFlags::NOFOLLOW)
        .union(OFlags::NONBLOCK)
        .union(OFlags::CLOEXEC);

    fn plain_file(fd: OwnedFd) -> Result<File> {
        let file = File::from(fd);
        if file.metadata()?.is_file() {
            Ok(file)
        } else {
            Err(Error::new(ErrorKind::InvalidInput, "not a plain file"))
        }
    }

    /// Open `path` under `top` with no link followed on the way ("" is the top itself).
    fn open_under(top: BorrowedFd<'_>, path: &[u8], flags: OFlags) -> std::result::Result<OwnedFd, Errno> {
        let path = if path.is_empty() { b".".as_slice() } else { path };
        #[cfg(target_os = "linux")]
        {
            use rustix::fs::{openat2, ResolveFlags};
            let within = ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS;
            match openat2(top, path, flags, Mode::empty(), within) {
                // a kernel or a sandbox without it: a folder at a time below
                Err(Errno::NOSYS | Errno::PERM) => {}
                answer => return answer,
            }
        }
        if path.len() > PATH_BYTES {
            return Err(Errno::NAMETOOLONG);
        }
        let mut parts = path.split(|byte| *byte == b'/').peekable();
        let mut at: Option<OwnedFd> = None;
        while let Some(part) = parts.next() {
            if part == b".." {
                return Err(Errno::INVAL);
            }
            let from = at.as_ref().map_or(top, AsFd::as_fd);
            let flags = if parts.peek().is_some() { FOLDER } else { flags };
            at = Some(openat(from, part, flags, Mode::empty())?);
        }
        at.ok_or(Errno::NOENT)
    }

    fn open_top(dir: &Path) -> std::result::Result<OwnedFd, Errno> {
        openat(CWD, dir, FOLDER, Mode::empty())
    }

    /// Meet everything under `dir`, until `meets` answers false or `until` comes. What goes away meanwhile is no matter.
    ///
    /// # Errors
    ///
    /// When `dir` itself is not there.
    pub(in super::super) fn walk(dir: &Path, until: Instant, meets: &mut dyn FnMut(Met<'_>) -> bool) -> Result<()> {
        let top = match open_top(dir) {
            Ok(top) => top,
            Err(Errno::ACCESS) => {
                meets(Met::Shut(b""));
                return Ok(());
            }
            Err(err) => return Err(err.into()),
        };
        let mut pending: Vec<Vec<u8>> = vec![Vec::new()];
        let (mut held, mut seen) = (0usize, 0usize);
        while let Some(path) = pending.pop() {
            held -= path.len();
            if Instant::now() > until {
                meets(Met::TooMany);
                return Ok(());
            }
            let listing = open_under(top.as_fd(), &path, FOLDER).and_then(|fd| Ok((Dir::read_from(&fd)?, fd)));
            let (mut entries, folder) = match listing {
                Ok(listing) => listing,
                Err(Errno::NOENT | Errno::NOTDIR | Errno::LOOP) => continue,
                Err(_) => {
                    if meets(Met::Shut(&path)) {
                        continue;
                    }
                    return Ok(());
                }
            };
            while let Some(entry) = entries.read() {
                let Ok(entry) = entry else {
                    if !meets(Met::Shut(&path)) {
                        return Ok(());
                    }
                    break;
                };
                let name = entry.file_name();
                if matches!(name.to_bytes(), b"." | b"..") {
                    continue;
                }
                let Ok(stat) = statat(&folder, name, AtFlags::SYMLINK_NOFOLLOW) else {
                    continue;
                };
                seen += 1;
                if seen > ENTRIES || held > PENDING_BYTES || (seen.is_multiple_of(256) && Instant::now() > until) {
                    meets(Met::TooMany);
                    return Ok(());
                }
                let mut below = path.clone();
                if !below.is_empty() {
                    below.push(b'/');
                }
                below.extend_from_slice(name.to_bytes());
                let entry = Entry {
                    path: &below,
                    name,
                    dir: folder.as_fd(),
                    stat,
                };
                if !meets(Met::Entry(&entry)) {
                    return Ok(());
                }
                if entry.is_dir() {
                    held += below.len();
                    pending.push(below);
                }
            }
        }
        Ok(())
    }

    /// The plain file at `path` under `dir`, no link followed on the way.
    ///
    /// # Errors
    ///
    /// When it is not there, is something else, or cannot be read.
    pub(in super::super) fn open_file(dir: &Path, path: &str) -> Result<File> {
        plain_file(open_under(open_top(dir)?.as_fd(), path.as_bytes(), FILE)?)
    }

    /// The bytes free to this user where `dir` is.
    pub(in super::super) fn free_bytes(dir: &Path) -> Option<u64> {
        let room = rustix::fs::statvfs(dir).ok()?;
        Some(room.f_bavail.saturating_mul(room.f_frsize))
    }

    /// How many files more may be made where `dir` is, and how many there may be in all; `None` where that has no limit.
    #[allow(clippy::unnecessary_cast, clippy::useless_conversion)] // another width on another system
    pub(in super::super) fn free_files(dir: &Path) -> Option<(u64, u64)> {
        let room = rustix::fs::statvfs(dir).ok()?;
        (room.f_files > 0).then_some((room.f_favail as u64, room.f_files as u64))
    }

    /// The bytes of the files on `dir`'s disk that the processes of container `id` hold open and have taken out of their
    /// folders, so that no walk meets them. [`Size::Unknown`] when one of them shuts its descriptors to this user
    /// (`PR_SET_DUMPABLE`). 0 where the system does not say: only Linux does.
    pub(in super::super) fn unlinked_bytes(dir: &Path, id: &str, until: Instant) -> Size {
        use std::os::unix::fs::MetadataExt;
        let Ok(disk) = std::fs::metadata(dir).map(|meta| meta.dev()) else {
            return Size::Bytes(0);
        };
        let mut files = std::collections::BTreeMap::new();
        let mut looked = 0usize;
        for process in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
            if Instant::now() > until {
                return Size::Late;
            }
            let number = process.file_name();
            if !number.to_string_lossy().bytes().all(|byte| byte.is_ascii_digit()) {
                continue;
            }
            let process = process.path();
            if !std::fs::read_to_string(process.join("cgroup")).is_ok_and(|groups| groups.contains(id)) {
                continue;
            }
            if let Some(why) = taken_out(&process, disk, &mut files, &mut looked, until) {
                return why;
            }
        }
        Size::Bytes(files.values().sum())
    }

    /// Add the files on `disk` that `process` (its folder in `/proc`) holds open and that are in no folder any more to `files`, by
    /// their inodes with their bytes; `looked` counts the descriptors of all. Why the bytes are not known, when they are not; a
    /// process that is gone holds none.
    pub(in super::super) fn taken_out(
        process: &Path,
        disk: u64,
        files: &mut std::collections::BTreeMap<u64, u64>,
        looked: &mut usize,
        until: Instant,
    ) -> Option<Size> {
        use std::os::unix::fs::MetadataExt;
        let open = match descriptors(process) {
            Ok(open) => open,
            Err(err) if err.kind() == ErrorKind::PermissionDenied => return Some(Size::Unknown),
            Err(_) => return None,
        };
        for open in open {
            *looked += 1;
            if *looked > DESCRIPTORS || (looked.is_multiple_of(256) && Instant::now() > until) {
                return Some(Size::Late);
            }
            if let Ok(meta) = std::fs::metadata(open) {
                if meta.is_file() && meta.nlink() == 0 && meta.dev() == disk {
                    files.insert(meta.ino(), meta.blocks().saturating_mul(512));
                }
            }
        }
        None
    }

    /// The descriptors of `process` (its folder in `/proc`), by the threads it has left: its first one may have ended while
    /// another writes on, and a thread may have files of its own. Threads whose descriptors have the same numbers share them.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::PermissionDenied`] when a thread that goes on shuts them, and another when the process is gone.
    pub(in super::super) fn descriptors(process: &Path) -> Result<Vec<std::path::PathBuf>> {
        let mut tables: std::collections::BTreeMap<Vec<std::ffi::OsString>, std::path::PathBuf> = Default::default();
        for thread in std::fs::read_dir(process.join("task"))?.flatten() {
            let thread = thread.path();
            let open = match of_thread(&thread) {
                Ok(open) => open,
                Err(err) if err.kind() == ErrorKind::PermissionDenied => return Err(err),
                Err(_) => continue,
            };
            let mut numbers: Vec<std::ffi::OsString> = open.flatten().map(|open| open.file_name()).collect();
            numbers.sort();
            tables.entry(numbers).or_insert_with(|| thread.join("fd"));
        }
        let of = |(numbers, folder): (Vec<std::ffi::OsString>, std::path::PathBuf)| {
            numbers.into_iter().map(move |number| folder.join(number))
        };
        Ok(tables.into_iter().flat_map(of).collect())
    }

    /// Whether the thread that `/proc/<pid>/stat` or a thread's own says this of has ended, or is ending: from when it gives back its memory,
    /// which takes a large one a tenth of a second, its descriptors are shut to everyone, though it writes no more.
    pub(in super::super) fn ended(stat: &str) -> bool {
        const EXITING: u32 = 0x4;
        // `<pid> (<name>) <state> <ppid> <pgrp> <session> <tty> <tpgid> <flags> ...`, where a name may hold anything
        let mut fields = stat
            .rsplit_once(')')
            .map_or("", |(_, rest)| rest)
            .split_ascii_whitespace();
        let state = fields.next();
        let flags = fields.nth(5).and_then(|flags| flags.parse::<u32>().ok());
        matches!(state, Some("Z" | "X") | None) || flags.is_some_and(|flags| flags & EXITING != 0)
    }

    /// The descriptors of a thread (its folder in `/proc`). One that [`ended`] has none to count.
    fn of_thread(process: &Path) -> Result<std::fs::ReadDir> {
        for _ in 0..3 {
            match std::fs::read_dir(process.join("fd")) {
                Err(err) if err.kind() == ErrorKind::PermissionDenied => {}
                opened => return opened,
            }
            if ended(&String::from_utf8_lossy(&std::fs::read(process.join("stat"))?)) {
                return Err(ErrorKind::NotFound.into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Err(ErrorKind::PermissionDenied.into())
    }

    /// Open folder `name` of `dir`, which a run may have shut to its owner: it is opened to this user first.
    fn open_own(dir: BorrowedFd<'_>, name: &CStr) -> std::result::Result<OwnedFd, Errno> {
        let all = Mode::RWXU;
        let folder = match openat(dir, name, FOLDER, Mode::empty()) {
            Err(Errno::ACCESS) => {
                let_in(dir, name)?;
                openat(dir, name, FOLDER, Mode::empty())?
            }
            opened => opened?,
        };
        if !Mode::from_raw_mode(fstat(&folder)?.st_mode).contains(all) {
            fchmod(&folder, all)?;
        }
        Ok(folder)
    }

    /// Give this user every right to folder `name` of `dir`, never to what a link there leads to.
    fn let_in(dir: BorrowedFd<'_>, name: &CStr) -> std::result::Result<(), Errno> {
        #[cfg(target_os = "linux")]
        {
            use std::os::fd::AsRawFd;
            use std::os::unix::fs::PermissionsExt;
            let folder = openat(
                dir,
                name,
                OFlags::PATH | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )?;
            let itself = format!("/proc/self/fd/{}", folder.as_raw_fd());
            std::fs::set_permissions(itself, std::fs::Permissions::from_mode(0o700))
                .map_err(|err| Errno::from_io_error(&err).unwrap_or(Errno::ACCESS))
        }
        #[cfg(not(target_os = "linux"))]
        rustix::fs::chmodat(dir, name, Mode::RWXU, AtFlags::SYMLINK_NOFOLLOW)
    }

    /// Delete `dir` with everything in it. The folders in a folder are moved up to the top before it goes, so no depth takes
    /// more of the stack, of the descriptors or of a path's length than one level does. What cannot be deleted does not keep
    /// the rest.
    ///
    /// # Errors
    ///
    /// When something in it stays, which the error names, or something goes on writing it.
    pub(in super::super) fn remove(dir: &Path) -> Result<()> {
        remove_within(dir, REMOVAL)
    }

    /// [`remove`] with the time it may take.
    pub(in super::super) fn remove_within(dir: &Path, most: Duration) -> Result<()> {
        let name = CString::new(dir.as_os_str().as_bytes())?;
        let top = open_own(CWD, &name)?;
        let until = Instant::now() + most;
        let (mut moved, mut idle) = (0u64, 0);
        loop {
            let (mut left, mut gone) = (0usize, 0usize);
            let mut stays = None;
            let mut entries = Dir::read_from(&top)?;
            while let Some(entry) = entries.read() {
                let entry = entry?;
                if matches!(entry.file_name().to_bytes(), b"." | b"..") {
                    continue;
                }
                if Instant::now() > until {
                    return Err(Error::new(
                        ErrorKind::TimedOut,
                        "something goes on writing it, or it holds too much",
                    ));
                }
                left += 1;
                match remove_level(top.as_fd(), entry.file_name(), &mut moved) {
                    Ok(()) => gone += 1,
                    Err(stay) if stay.why == Errno::NOENT => gone += 1,
                    Err(stay) => stays = Some(stay),
                }
            }
            if left == 0 {
                return std::fs::remove_dir(dir);
            }
            // a listing may miss what was moved while it was read, so one look that gets nowhere is not the last
            idle = if gone == 0 { idle + 1 } else { 0 };
            if idle == 5 {
                return Err(stays.map_or_else(|| Errno::NOTEMPTY.into(), Error::from));
            }
        }
    }

    /// An entry that could not be deleted, and why.
    struct Stays {
        name: CString,
        why: Errno,
    }

    impl From<Stays> for Error {
        fn from(stays: Stays) -> Self {
            let why = Error::from(stays.why);
            Error::new(why.kind(), format!("{} stays: {why}", stays.name.to_string_lossy()))
        }
    }

    fn is_folder(dir: BorrowedFd<'_>, name: &CStr) -> std::result::Result<bool, Errno> {
        let stat = statat(dir, name, AtFlags::SYMLINK_NOFOLLOW)?;
        Ok(FileType::from_raw_mode(stat.st_mode) == FileType::Directory)
    }

    /// Delete `name` of `top`: when it is a folder, its files with it, and its folders moved to `top`.
    fn remove_level(top: BorrowedFd<'_>, name: &CStr, moved: &mut u64) -> std::result::Result<(), Stays> {
        let itself = |why| Stays {
            name: name.to_owned(),
            why,
        };
        if !is_folder(top, name).map_err(itself)? {
            return unlinkat(top, name, AtFlags::empty()).map_err(itself);
        }
        let folder = open_own(top, name).map_err(itself)?;
        let mut entries = Dir::read_from(&folder).map_err(itself)?;
        let mut stays = None;
        while let Some(entry) = entries.read() {
            let entry = entry.map_err(itself)?;
            let inner = entry.file_name();
            if matches!(inner.to_bytes(), b"." | b"..") {
                continue;
            }
            let gone = is_folder(folder.as_fd(), inner).and_then(|is_folder| {
                if !is_folder {
                    unlinkat(&folder, inner, AtFlags::empty())
                } else if unlinkat(&folder, inner, AtFlags::REMOVEDIR).is_err() {
                    move_up(folder.as_fd(), inner, top, moved)
                } else {
                    Ok(())
                }
            });
            match gone {
                Ok(()) | Err(Errno::NOENT) => {}
                Err(why) => {
                    stays = Some(Stays {
                        name: inner.to_owned(),
                        why,
                    });
                }
            }
        }
        drop(entries);
        match stays {
            Some(stays) => Err(stays),
            None => unlinkat(top, name, AtFlags::REMOVEDIR).map_err(itself),
        }
    }

    /// Move folder `name` of `from` to `top`, under a name nothing there has.
    fn move_up(
        from: BorrowedFd<'_>,
        name: &CStr,
        top: BorrowedFd<'_>,
        moved: &mut u64,
    ) -> std::result::Result<(), Errno> {
        let mut opened = false;
        for _ in 0..1000 {
            *moved += 1;
            match renameat(from, name, top, format!(".moqui-removed-{moved}")) {
                Err(Errno::EXIST | Errno::NOTEMPTY | Errno::NOTDIR) => {}
                // a folder that is moved is written, for its `..`
                Err(Errno::ACCESS) if !opened => {
                    opened = true;
                    let_in(from, name)?;
                }
                answer => return answer,
            }
        }
        Err(Errno::EXIST)
    }
}

// No container writes the server's disk where these are asked, but the copies are made and deleted there too.
#[cfg(not(unix))]
pub(super) use other::*;

#[cfg(not(unix))]
mod other {
    use std::fs::{File, Metadata};

    use super::{Error, ErrorKind, Instant, Met, Path, Result, Size, ENTRIES, PATH_BYTES, PENDING_BYTES};

    pub(in super::super) struct Entry<'a> {
        pub path: &'a [u8],
        at: &'a Path,
        meta: Metadata,
    }

    impl Entry<'_> {
        pub(in super::super) fn is_dir(&self) -> bool {
            self.meta.is_dir()
        }

        pub(in super::super) fn is_file(&self) -> bool {
            self.meta.is_file()
        }

        pub(in super::super) fn link(&self) -> Option<std::path::PathBuf> {
            std::fs::read_link(self.at).ok()
        }

        pub(in super::super) fn mode(&self) -> u32 {
            0o644
        }

        pub(in super::super) fn size(&self) -> u64 {
            self.meta.len()
        }

        pub(in super::super) fn bytes(&self) -> u64 {
            self.meta.len().max(512)
        }

        pub(in super::super) fn shared(&self) -> Option<u64> {
            None
        }

        pub(in super::super) fn left(&self) -> super::Left {
            let nanos = self.meta.modified().ok().and_then(|time| {
                let since = time.duration_since(std::time::UNIX_EPOCH).ok()?;
                i64::try_from(since.as_secs())
                    .ok()
                    .map(|secs| (secs, i64::from(since.subsec_nanos())))
            });
            super::Left {
                inode: 0,
                changed: nanos.unwrap_or_default(),
                modified: nanos.unwrap_or_default(),
            }
        }

        pub(in super::super) fn open(&self) -> Option<File> {
            File::open(self.at).ok()
        }

        pub(in super::super) fn modified(&self) -> Option<std::time::SystemTime> {
            self.meta.modified().ok()
        }
    }

    pub(in super::super) fn walk(dir: &Path, until: Instant, meets: &mut dyn FnMut(Met<'_>) -> bool) -> Result<()> {
        std::fs::symlink_metadata(dir)?;
        let mut pending = vec![dir.to_path_buf()];
        let (mut held, mut seen) = (0usize, 0usize);
        while let Some(at) = pending.pop() {
            let name = |path: &Path| {
                let relative = path.strip_prefix(dir).unwrap_or(path);
                relative.to_string_lossy().replace('\\', "/")
            };
            held = held.saturating_sub(at.as_os_str().len());
            let Ok(entries) = std::fs::read_dir(&at) else {
                if meets(Met::Shut(name(&at).as_bytes())) {
                    continue;
                }
                return Ok(());
            };
            for entry in entries.flatten() {
                let Ok(meta) = entry.metadata() else {
                    continue;
                };
                let path = entry.path();
                seen += 1;
                if seen > ENTRIES || held > PENDING_BYTES || (seen.is_multiple_of(256) && Instant::now() > until) {
                    meets(Met::TooMany);
                    return Ok(());
                }
                let folder = meta.is_dir();
                let relative = name(&path);
                let entry = Entry {
                    path: relative.as_bytes(),
                    at: &path,
                    meta,
                };
                if !meets(Met::Entry(&entry)) {
                    return Ok(());
                }
                if folder {
                    held += path.as_os_str().len();
                    pending.push(path);
                }
            }
        }
        Ok(())
    }

    pub(in super::super) fn open_file(dir: &Path, path: &str) -> Result<File> {
        if path.len() > PATH_BYTES {
            return Err(Error::new(ErrorKind::InvalidInput, "its path is too long"));
        }
        let mut at = dir.to_path_buf();
        for part in path.split('/') {
            at.push(part);
            if std::fs::symlink_metadata(&at)?.file_type().is_symlink() {
                return Err(Error::new(ErrorKind::InvalidInput, "not a plain file"));
            }
        }
        if std::fs::metadata(&at)?.is_file() {
            File::open(at)
        } else {
            Err(Error::new(ErrorKind::InvalidInput, "not a plain file"))
        }
    }

    pub(in super::super) fn free_bytes(_dir: &Path) -> Option<u64> {
        None
    }

    pub(in super::super) fn free_files(_dir: &Path) -> Option<(u64, u64)> {
        None
    }

    pub(in super::super) fn unlinked_bytes(_dir: &Path, _id: &str, _until: Instant) -> Size {
        Size::Bytes(0)
    }

    pub(in super::super) fn remove(dir: &Path) -> Result<()> {
        std::fs::remove_dir_all(dir)
    }
}
