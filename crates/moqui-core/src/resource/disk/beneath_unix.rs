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

use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags};
use rustix::io::Errno;

use super::{Existing, Kind, Meta, Name};

pub(in super::super) struct Folder(OwnedFd);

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

/// Up to `buf.len()` bytes of `file` from `offset`, without moving a position another reader uses.
pub(in super::super) fn read_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<usize> {
    file.read_at(buf, offset)
}

impl Folder {
    /// The folder at a path of the server's own configuration, whose links are followed as its writer meant them.
    pub(in super::super) fn root(path: &Path) -> io::Result<Self> {
        Ok(Self(rustix::fs::open(path, FOLDER, Mode::empty())?))
    }

    pub(in super::super) fn folder(&self, name: &str) -> io::Result<Self> {
        Ok(Self(rustix::fs::openat(
            &self.0,
            name,
            FOLDER | OFlags::NOFOLLOW,
            Mode::empty(),
        )?))
    }

    /// What has the name; `None` for nothing.
    pub(in super::super) fn meta(&self, name: &str) -> io::Result<Option<Meta>> {
        let stat = match rustix::fs::statat(&self.0, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(stat) => stat,
            Err(Errno::NOENT) => return Ok(None),
            Err(err) => return Err(err.into()),
        };
        Ok(Some(Meta {
            kind: kind_of(FileType::from_raw_mode(stat.st_mode)),
            len: u64::try_from(stat.st_size).unwrap_or(0),
            modified: i128::from(stat.st_mtime) * 1_000_000_000 + i128::from(stat.st_mtime_nsec),
        }))
    }

    /// What tells this folder from another, also from what is at its path once a disk is mounted there or taken away: the
    /// file system and the number in it.
    #[allow(clippy::unnecessary_cast, clippy::cast_sign_loss)] // another integer on each system
    pub(in super::super) fn identity(&self) -> io::Result<(u64, u64)> {
        let stat = rustix::fs::fstat(&self.0)?;
        Ok((stat.st_dev as u64, stat.st_ino as u64))
    }

    /// Let `file` be read and written by those who may do so with the one of that name. A file system without modes stays as
    /// it is.
    pub(in super::super) fn take_mode(&self, name: &str, file: &File) {
        if let Ok(stat) = rustix::fs::statat(&self.0, name, AtFlags::SYMLINK_NOFOLLOW) {
            let _ = rustix::fs::fchmod(file, Mode::from_raw_mode(stat.st_mode & 0o777));
        }
    }

    /// What this folder is itself.
    pub(in super::super) fn own_meta(&self) -> io::Result<Meta> {
        let stat = rustix::fs::fstat(&self.0)?;
        Ok(Meta {
            kind: Kind::Folder,
            len: 0,
            modified: i128::from(stat.st_mtime) * 1_000_000_000 + i128::from(stat.st_mtime_nsec),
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
        let file = File::from(rustix::fs::openat(&self.0, name, flags, Mode::empty())?);
        let meta = Self::file_meta(&file)?;
        Ok((meta.kind == Kind::File).then_some((file, meta)))
    }

    /// What an open file is now.
    pub(in super::super) fn file_meta(file: &File) -> io::Result<Meta> {
        let meta = file.metadata()?;
        Ok(Meta {
            kind: if meta.is_file() { Kind::File } else { Kind::Other },
            len: meta.len(),
            modified: i128::from(meta.mtime()) * 1_000_000_000 + i128::from(meta.mtime_nsec()),
        })
    }

    /// A new file, which nothing of that name may be there for.
    pub(in super::super) fn create(&self, name: &str) -> io::Result<File> {
        let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        // the operator's umask decides who else may read it, as for any file the server writes
        let mode = Mode::from_raw_mode(0o666);
        Ok(File::from(rustix::fs::openat(&self.0, name, flags, mode)?))
    }

    /// The regular file of that name, open to write in what it has; `None` for anything else.
    pub(in super::super) fn file_to_write(&self, name: &str) -> io::Result<Option<File>> {
        if self.meta(name)?.is_none_or(|meta| meta.kind != Kind::File) {
            return Ok(None);
        }
        let flags = OFlags::WRONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
        let file = File::from(rustix::fs::openat(&self.0, name, flags, Mode::empty())?);
        Ok((Self::file_meta(&file)?.kind == Kind::File).then_some(file))
    }

    pub(in super::super) fn make_folder(&self, name: &str) -> io::Result<()> {
        Ok(rustix::fs::mkdirat(&self.0, name, Mode::from_raw_mode(0o777))?)
    }

    /// Take away a file, or a link itself.
    pub(in super::super) fn remove_file(&self, name: &str) -> io::Result<()> {
        Ok(rustix::fs::unlinkat(&self.0, name, AtFlags::empty())?)
    }

    /// Take away an empty folder.
    pub(in super::super) fn remove_folder(&self, name: &str) -> io::Result<()> {
        Ok(rustix::fs::unlinkat(&self.0, name, AtFlags::REMOVEDIR)?)
    }

    /// Give what has `name` here the name `new_name` in `to`.
    pub(in super::super) fn rename(&self, name: &str, to: &Self, new_name: &str, existing: Existing) -> io::Result<()> {
        if existing == Existing::Refuse {
            #[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
            match rustix::fs::renameat_with(&self.0, name, &to.0, new_name, rustix::fs::RenameFlags::NOREPLACE) {
                Ok(()) => return Ok(()),
                // a file system without it (many network ones): asked first below
                Err(Errno::INVAL | Errno::NOSYS | Errno::NOTSUP) => {}
                Err(err) => return Err(err.into()),
            }
            if to.meta(new_name)?.is_some() {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
        }
        Ok(rustix::fs::renameat(&self.0, name, &to.0, new_name)?)
    }

    /// Give the file that has `name` here the name `new_name` in `to` as well, which nothing may have. An error where the
    /// file system has no such second names, or `to` is on another.
    pub(in super::super) fn link(&self, name: &str, to: &Self, new_name: &str) -> io::Result<()> {
        // with no flag a symbolic link is not followed, it is linked itself
        Ok(rustix::fs::linkat(&self.0, name, &to.0, new_name, AtFlags::empty())?)
    }

    /// Write the folder's names to the disk. Some file systems cannot, which changes nothing.
    pub(in super::super) fn sync(&self) {
        let _ = rustix::fs::fsync(&self.0);
    }

    /// Give each name of the folder to `take`, in the order the file system has them, until it answers false.
    pub(in super::super) fn names(&self, mut take: impl FnMut(Name) -> bool) -> io::Result<()> {
        for entry in Dir::read_from(&self.0)? {
            let entry = entry?;
            let raw = entry.file_name();
            if matches!(raw.to_bytes(), b"." | b"..") {
                continue;
            }
            // some file systems do not say what a name is
            let kind = match entry.file_type() {
                FileType::Unknown => match rustix::fs::statat(&self.0, raw, AtFlags::SYMLINK_NOFOLLOW) {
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
        for entry in Dir::read_from(&self.0)? {
            let entry = entry?;
            if !matches!(entry.file_name().to_bytes(), b"." | b"..") {
                names.push(entry.file_name().to_owned());
            }
        }
        for name in names {
            match rustix::fs::openat(&self.0, name.as_c_str(), FOLDER | OFlags::NOFOLLOW, Mode::empty()) {
                Ok(below) => {
                    Self(below).clear(depth - 1)?;
                    match rustix::fs::unlinkat(&self.0, name.as_c_str(), AtFlags::REMOVEDIR) {
                        Ok(()) | Err(Errno::NOENT) => {}
                        Err(err) => return Err(err.into()),
                    }
                }
                Err(Errno::NOENT) => {}
                Err(err) if err == Errno::NOTDIR || is_link_error(&err.into()) => {
                    match rustix::fs::unlinkat(&self.0, name.as_c_str(), AtFlags::empty()) {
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
