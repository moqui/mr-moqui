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

//! [`Folder`] by `openat`: every name is taken in an open folder, with `O_NOFOLLOW`.

use std::fs::File;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::fs::{FileExt as _, MetadataExt as _};
use std::path::Path;
use std::sync::OnceLock;

use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags};
use rustix::io::Errno;

use super::{Existing, Kind, Meta, Name};

pub(in super::super) struct Folder {
    fd: OwnedFd,
    /// Whether the files here have a status change time to go by ([`keeps_change_time`]), once it was asked.
    keeps: OnceLock<bool>,
}

const FOLDER: OFlags = OFlags::RDONLY.union(OFlags::DIRECTORY).union(OFlags::CLOEXEC);

/// `O_NOFOLLOW` on a link: `ELOOP`, and `EMLINK` or `EFTYPE` on some BSDs.
pub(super) fn is_link_error(err: &io::Error) -> bool {
    let errno = Errno::from_io_error(err);
    #[cfg(any(target_os = "freebsd", target_os = "netbsd", target_os = "openbsd"))]
    if matches!(errno, Some(Errno::MLINK | Errno::FTYPE)) {
        return true;
    }
    errno == Some(Errno::LOOP)
}

fn kind_of(kind: FileType) -> Kind {
    match kind {
        FileType::RegularFile => Kind::File,
        FileType::Directory => Kind::Folder,
        _ => Kind::Other,
    }
}

/// Whether the file system keeps the time a file's status changed, the same at every look. A FUSE one answers what its
/// program says, which may be made up anew at each look or when its cache is dropped, and an SMB client its own time
/// until it asks the server again: a tag with it would name another content each time. FAT keeps none, and Linux answers
/// the modification time there: a tag without a mark says that it does not tell two such files apart.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn keeps_change_time(fd: &OwnedFd) -> bool {
    const FUSE: u32 = 0x6573_5546;
    const SMB: [u32; 3] = [0x517b, 0xff53_4d42, 0xfe53_4d42];
    const FAT: [u32; 2] = [0x4d44, 0x2011_bab0];
    #[allow(clippy::unnecessary_cast, clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    // another integer on each system
    rustix::fs::fstatfs(fd).is_ok_and(|stat| {
        let kind = stat.f_type as u32;
        kind != FUSE && !SMB.contains(&kind) && !FAT.contains(&kind)
    })
}
#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn keeps_change_time(_fd: &OwnedFd) -> bool {
    true
}

fn nanos(seconds: i128, nanos: i128) -> i128 {
    seconds * 1_000_000_000 + nanos
}

/// Up to `buf.len()` bytes of `file` from `offset`, without moving a position another reader uses.
pub(in super::super) fn read_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<usize> {
    file.read_at(buf, offset)
}

impl Folder {
    fn of(fd: OwnedFd) -> Self {
        Self {
            fd,
            keeps: OnceLock::new(),
        }
    }

    /// `mark` where the file system keeps it.
    fn kept(&self, mark: i128) -> i128 {
        if *self.keeps.get_or_init(|| keeps_change_time(&self.fd)) {
            mark
        } else {
            0
        }
    }

    /// The folder at a path of the server's own configuration, whose links are followed as its writer meant them.
    pub(in super::super) fn root(path: &Path) -> io::Result<Self> {
        Ok(Self::of(rustix::fs::open(path, FOLDER, Mode::empty())?))
    }

    pub(in super::super) fn folder(&self, name: &str) -> io::Result<Self> {
        Ok(Self::of(rustix::fs::openat(
            &self.fd,
            name,
            FOLDER | OFlags::NOFOLLOW,
            Mode::empty(),
        )?))
    }

    /// What has the name; `None` for nothing.
    pub(in super::super) fn meta(&self, name: &str) -> io::Result<Option<Meta>> {
        let stat = match rustix::fs::statat(&self.fd, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(stat) => stat,
            Err(Errno::NOENT) => return Ok(None),
            Err(err) => return Err(err.into()),
        };
        Ok(Some(Meta {
            kind: kind_of(FileType::from_raw_mode(stat.st_mode)),
            len: u64::try_from(stat.st_size).unwrap_or(0),
            modified: nanos(stat.st_mtime.into(), stat.st_mtime_nsec.into()),
            mark: self.kept(nanos(stat.st_ctime.into(), stat.st_ctime_nsec.into())),
        }))
    }

    /// What tells this folder from another, also from what is at its path once a disk is mounted there or taken away: the
    /// file system and the number in it.
    #[allow(clippy::unnecessary_cast, clippy::cast_sign_loss)] // another integer on each system
    pub(in super::super) fn identity(&self) -> io::Result<(u64, u64)> {
        let stat = rustix::fs::fstat(&self.fd)?;
        Ok((stat.st_dev as u64, stat.st_ino as u64))
    }

    /// Let `file` be read and written by those who may do so with the one of that name. A file system without modes stays as
    /// it is.
    pub(in super::super) fn take_mode(&self, name: &str, file: &File) {
        if let Ok(stat) = rustix::fs::statat(&self.fd, name, AtFlags::SYMLINK_NOFOLLOW) {
            let _ = rustix::fs::fchmod(file, Mode::from_raw_mode(stat.st_mode & 0o777));
        }
    }

    /// What this folder is itself.
    pub(in super::super) fn own_meta(&self) -> io::Result<Meta> {
        let stat = rustix::fs::fstat(&self.fd)?;
        Ok(Meta {
            kind: Kind::Folder,
            len: 0,
            modified: nanos(stat.st_mtime.into(), stat.st_mtime_nsec.into()),
            mark: 0,
        })
    }

    /// The regular file of that name, open to read, with what it is; `None` for anything else. It is looked at before it
    /// is opened, as opening a device does something, and after, as it may be another by then. `O_NONBLOCK`: a pipe put
    /// there in between does not make the caller wait.
    pub(in super::super) fn file(&self, name: &str) -> io::Result<Option<(File, Meta)>> {
        if self.meta(name)?.is_none_or(|meta| meta.kind != Kind::File) {
            return Ok(None);
        }
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
        let file = File::from(rustix::fs::openat(&self.fd, name, flags, Mode::empty())?);
        let mut meta = Self::file_meta(&file)?;
        meta.mark = self.kept(meta.mark);
        Ok((meta.kind == Kind::File).then_some((file, meta)))
    }

    /// What an open file is now, its mark as the file system says it at this look.
    pub(in super::super) fn file_meta(file: &File) -> io::Result<Meta> {
        let meta = file.metadata()?;
        Ok(Meta {
            kind: if meta.is_file() { Kind::File } else { Kind::Other },
            len: meta.len(),
            modified: nanos(meta.mtime().into(), meta.mtime_nsec().into()),
            mark: nanos(meta.ctime().into(), meta.ctime_nsec().into()),
        })
    }

    /// A new file, which nothing of that name may be there for.
    pub(in super::super) fn create(&self, name: &str) -> io::Result<File> {
        let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        // the operator's umask decides who else may read it, as for any file the server writes
        let mode = Mode::from_raw_mode(0o666);
        Ok(File::from(rustix::fs::openat(&self.fd, name, flags, mode)?))
    }

    /// The regular file of that name, open to write in what it has; `None` for anything else.
    pub(in super::super) fn file_to_write(&self, name: &str) -> io::Result<Option<File>> {
        if self.meta(name)?.is_none_or(|meta| meta.kind != Kind::File) {
            return Ok(None);
        }
        let flags = OFlags::WRONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
        let file = File::from(rustix::fs::openat(&self.fd, name, flags, Mode::empty())?);
        Ok((Self::file_meta(&file)?.kind == Kind::File).then_some(file))
    }

    pub(in super::super) fn make_folder(&self, name: &str) -> io::Result<()> {
        Ok(rustix::fs::mkdirat(&self.fd, name, Mode::from_raw_mode(0o777))?)
    }

    /// Take away a file, or a link itself.
    pub(in super::super) fn remove_file(&self, name: &str) -> io::Result<()> {
        Ok(rustix::fs::unlinkat(&self.fd, name, AtFlags::empty())?)
    }

    /// Take away an empty folder.
    pub(in super::super) fn remove_folder(&self, name: &str) -> io::Result<()> {
        Ok(rustix::fs::unlinkat(&self.fd, name, AtFlags::REMOVEDIR)?)
    }

    /// Give what has `name` here the name `new_name` in `to`.
    pub(in super::super) fn rename(&self, name: &str, to: &Self, new_name: &str, existing: Existing) -> io::Result<()> {
        if existing == Existing::Refuse {
            #[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
            match rustix::fs::renameat_with(&self.fd, name, &to.fd, new_name, rustix::fs::RenameFlags::NOREPLACE) {
                Ok(()) => return Ok(()),
                // a file system without it (many network ones): asked first below
                Err(Errno::INVAL | Errno::NOSYS | Errno::NOTSUP) => {}
                Err(err) => return Err(err.into()),
            }
            if to.meta(new_name)?.is_some() {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
        }
        Ok(rustix::fs::renameat(&self.fd, name, &to.fd, new_name)?)
    }

    /// Give the file that has `name` here the name `new_name` in `to` as well, which nothing may have. An error where the
    /// file system has no such second names, or `to` is on another.
    pub(in super::super) fn link(&self, name: &str, to: &Self, new_name: &str) -> io::Result<()> {
        // with no flag a symbolic link is not followed, it is linked itself
        Ok(rustix::fs::linkat(&self.fd, name, &to.fd, new_name, AtFlags::empty())?)
    }

    /// Write the folder's names to the disk. Some file systems cannot, which changes nothing.
    pub(in super::super) fn sync(&self) {
        let _ = rustix::fs::fsync(&self.fd);
    }

    /// Give each name of the folder to `take`, in the order the file system has them, until it answers false.
    pub(in super::super) fn names(&self, mut take: impl FnMut(Name) -> bool) -> io::Result<()> {
        for entry in Dir::read_from(&self.fd)? {
            let entry = entry?;
            let raw = entry.file_name();
            if matches!(raw.to_bytes(), b"." | b"..") {
                continue;
            }
            // some file systems do not say what a name is
            let kind = match entry.file_type() {
                FileType::Unknown => match rustix::fs::statat(&self.fd, raw, AtFlags::SYMLINK_NOFOLLOW) {
                    Ok(stat) => FileType::from_raw_mode(stat.st_mode),
                    Err(Errno::NOENT) => continue,
                    Err(err) => return Err(err.into()),
                },
                known => known,
            };
            let text = raw.to_string_lossy();
            let name = Name {
                whole: matches!(text, std::borrow::Cow::Borrowed(_)),
                text: text.into_owned(),
                kind: kind_of(kind),
            };
            if !take(name) {
                break;
            }
        }
        Ok(())
    }

    /// Take away everything in the folder: its files, its links themselves and its folders with what is in them.
    pub(in super::super) fn clear(&self, depth: usize) -> io::Result<()> {
        if depth == 0 {
            return Err(io::Error::other("the folders are too deep"));
        }
        let mut names = Vec::new();
        for entry in Dir::read_from(&self.fd)? {
            let entry = entry?;
            if !matches!(entry.file_name().to_bytes(), b"." | b"..") {
                names.push(entry.file_name().to_owned());
            }
        }
        for name in names {
            match rustix::fs::openat(&self.fd, name.as_c_str(), FOLDER | OFlags::NOFOLLOW, Mode::empty()) {
                Ok(below) => {
                    Self::of(below).clear(depth - 1)?;
                    match rustix::fs::unlinkat(&self.fd, name.as_c_str(), AtFlags::REMOVEDIR) {
                        Ok(()) | Err(Errno::NOENT) => {}
                        Err(err) => return Err(err.into()),
                    }
                }
                Err(Errno::NOENT) => {}
                Err(err) if err == Errno::NOTDIR || is_link_error(&err.into()) => {
                    match rustix::fs::unlinkat(&self.fd, name.as_c_str(), AtFlags::empty()) {
                        Ok(()) | Err(Errno::NOENT) => {}
                        Err(err) => return Err(err.into()),
                    }
                }
                Err(err) => return Err(err.into()),
            }
        }
        Ok(())
    }
}
