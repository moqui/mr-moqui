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

//! [`Folder`] on Windows, by paths whose folders cannot change meanwhile. Each folder from the root down is opened as
//! itself (`FILE_FLAG_OPEN_REPARSE_POINT`, so a link or a junction is seen and refused) and held open without
//! `FILE_SHARE_DELETE`, which keeps everyone from renaming or deleting it, and so from putting a link in its place, until
//! the [`Folder`] is dropped. Only the last name of a path can then change, and that one is opened as itself too.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::fs::{FileExt as _, MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use super::{Existing, Kind, Meta, Name};

const FILE_SHARE_READ: u32 = 1;
const FILE_SHARE_WRITE: u32 = 2;
const FILE_SHARE_DELETE: u32 = 4;
/// What opens a folder at all.
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;

pub(in super::super) struct Folder {
    path: PathBuf,
    /// This folder and those above it to the root, held.
    held: Arc<Held>,
}

struct Held {
    folder: File,
    _above: Option<Arc<Held>>,
}

/// No error of Windows says it: a link is seen when it is looked at.
pub(super) fn is_link_error(_err: &io::Error) -> bool {
    false
}

fn nanos(time: io::Result<SystemTime>) -> i128 {
    let Ok(time) = time else { return 0 };
    match time.duration_since(UNIX_EPOCH) {
        Ok(after) => i128::try_from(after.as_nanos()).unwrap_or(0),
        Err(before) => -i128::try_from(before.duration().as_nanos()).unwrap_or(0),
    }
}

/// The number of an open file on its volume, which goes with it to another name. The standard library does not give it, nor
/// the time the file's status changed.
fn number_of(file: &File) -> io::Result<i128> {
    Ok(winapi_util::file::information(file)?.file_index().into())
}

fn meta_of(meta: &std::fs::Metadata) -> Meta {
    let kind = if meta.is_symlink() {
        Kind::Other
    } else if meta.is_file() {
        Kind::File
    } else if meta.is_dir() {
        Kind::Folder
    } else {
        Kind::Other
    };
    Meta {
        kind,
        len: meta.len(),
        modified: nanos(meta.modified()),
        mark: 0,
    }
}

/// A name that Windows would take for something else: a path, a stream of a file, a device, or one whose last dots and
/// spaces it drops.
fn plain(name: &str) -> io::Result<&str> {
    let base = name.split('.').next().unwrap_or(name).trim_end().to_ascii_uppercase();
    let numbered = |prefix: &str| {
        base.strip_prefix(prefix)
            .is_some_and(|rest| rest.chars().count() == 1 && !rest.starts_with(|ch: char| ch.is_ascii_alphabetic()))
    };
    let device = matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || numbered("COM")
        || numbered("LPT");
    if device
        || name.is_empty()
        || name.ends_with(['.', ' '])
        || name
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidFilename,
            "not a file name on Windows",
        ));
    }
    Ok(name)
}

pub(in super::super) fn read_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<usize> {
    file.seek_read(buf, offset)
}

fn hold(path: &Path, flags: u32) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | flags)
        .open(path)
}

impl Folder {
    /// The folder at a path of the server's own configuration, whose links are followed as its writer meant them.
    pub(in super::super) fn root(path: &Path) -> io::Result<Self> {
        // without its links from here on
        let path = std::fs::canonicalize(path)?;
        Self::held(path, None)
    }

    fn held(path: PathBuf, above: Option<Arc<Held>>) -> io::Result<Self> {
        let folder = hold(&path, FILE_FLAG_OPEN_REPARSE_POINT)?;
        if meta_of(&folder.metadata()?).kind != Kind::Folder {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        let held = Arc::new(Held { folder, _above: above });
        Ok(Self { path, held })
    }

    fn at(&self, name: &str) -> io::Result<PathBuf> {
        Ok(self.path.join(plain(name)?))
    }

    pub(in super::super) fn folder(&self, name: &str) -> io::Result<Self> {
        let folder = Self::held(self.at(name)?, Some(Arc::clone(&self.held)))?;
        // held by now, so its name stays the one that is looked at
        if !self.is_long_name(name)? {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        Ok(folder)
    }

    /// Whether `name` is the long name of what a path with it opens, and not the short one (`TRASH~1`) Windows may give a
    /// file beside it: that would be another name for what is hidden. In any case of its letters, as Windows takes it.
    fn is_long_name(&self, name: &str) -> io::Result<bool> {
        let real = std::fs::canonicalize(self.at(name)?)?;
        let real = real.file_name().map(|real| real.to_string_lossy().to_lowercase());
        Ok(real == Some(name.to_lowercase()))
    }

    /// What tells this folder from another: when it was made, as the standard library does not give its number.
    pub(in super::super) fn identity(&self) -> io::Result<(u64, u64)> {
        Ok((0, self.held.folder.metadata()?.creation_time()))
    }

    /// A new file has the rights of its folder here, as the one before it.
    pub(in super::super) fn take_mode(&self, _name: &str, _file: &File) {}

    /// What has the name; `None` for nothing. What has it as its short name only is there and is nothing a caller opens, nor
    /// writes over.
    pub(in super::super) fn meta(&self, name: &str) -> io::Result<Option<Meta>> {
        let Ok(path) = self.at(name) else { return Ok(None) };
        // to look at alone, which another program that has it open does not keep from it
        let looked = OpenOptions::new()
            .access_mode(0)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path);
        match looked {
            Ok(file) => {
                let mut meta = meta_of(&file.metadata()?);
                if meta.kind != Kind::Other && !self.is_long_name(name)? {
                    meta.kind = Kind::Other;
                }
                if meta.kind == Kind::File {
                    meta.mark = number_of(&file)?;
                }
                Ok(Some(meta))
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err),
        }
    }

    /// What this folder is itself.
    pub(in super::super) fn own_meta(&self) -> io::Result<Meta> {
        Ok(meta_of(&self.held.folder.metadata()?))
    }

    /// The regular file of that name, open to read, with what it is; `None` for anything else.
    pub(in super::super) fn file(&self, name: &str) -> io::Result<Option<(File, Meta)>> {
        if self.meta(name)?.is_none_or(|meta| meta.kind != Kind::File) {
            return Ok(None);
        }
        let file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(self.at(name)?)?;
        let meta = Self::file_meta(&file)?;
        Ok((meta.kind == Kind::File && self.is_long_name(name)?).then_some((file, meta)))
    }

    /// What an open file is now.
    pub(in super::super) fn file_meta(file: &File) -> io::Result<Meta> {
        Ok(Meta {
            mark: number_of(file)?,
            ..meta_of(&file.metadata()?)
        })
    }

    /// A new file, which nothing of that name may be there for.
    pub(in super::super) fn create(&self, name: &str) -> io::Result<File> {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(self.at(name)?)
    }

    /// The regular file of that name, open to write in what it has; `None` for anything else.
    pub(in super::super) fn file_to_write(&self, name: &str) -> io::Result<Option<File>> {
        if self.meta(name)?.is_none_or(|meta| meta.kind != Kind::File) {
            return Ok(None);
        }
        let file = OpenOptions::new()
            .write(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(self.at(name)?)?;
        Ok((Self::file_meta(&file)?.kind == Kind::File).then_some(file))
    }

    pub(in super::super) fn make_folder(&self, name: &str) -> io::Result<()> {
        std::fs::create_dir(self.at(name)?)
    }

    /// Take away a file, or a link itself.
    pub(in super::super) fn remove_file(&self, name: &str) -> io::Result<()> {
        std::fs::remove_file(self.at(name)?)
    }

    /// Take away an empty folder.
    pub(in super::super) fn remove_folder(&self, name: &str) -> io::Result<()> {
        std::fs::remove_dir(self.at(name)?)
    }

    /// Give what has `name` here the name `new_name` in `to`.
    pub(in super::super) fn rename(&self, name: &str, to: &Self, new_name: &str, existing: Existing) -> io::Result<()> {
        if existing == Existing::Refuse && to.meta(new_name)?.is_some() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        std::fs::rename(self.at(name)?, to.at(new_name)?)
    }

    /// Give the file that has `name` here the name `new_name` in `to` as well, which nothing may have. An error where the
    /// file system has no such second names, or `to` is on another.
    pub(in super::super) fn link(&self, name: &str, to: &Self, new_name: &str) -> io::Result<()> {
        std::fs::hard_link(self.at(name)?, to.at(new_name)?)
    }

    /// A folder cannot be written to the disk by itself here.
    pub(in super::super) fn sync(&self) {}

    /// Give each name of the folder to `take`, in the order the file system has them, until it answers false.
    pub(in super::super) fn names(&self, mut take: impl FnMut(Name) -> bool) -> io::Result<()> {
        for entry in std::fs::read_dir(&self.path)? {
            let entry = entry?;
            let raw = entry.file_name();
            let text = raw.to_string_lossy();
            let kind = entry.file_type()?;
            let name = Name {
                whole: matches!(text, std::borrow::Cow::Borrowed(_)) && plain(&text).is_ok(),
                text: text.into_owned(),
                kind: if kind.is_file() {
                    Kind::File
                } else if kind.is_dir() {
                    Kind::Folder
                } else {
                    Kind::Other
                },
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
        for entry in std::fs::read_dir(&self.path)? {
            let entry = entry?;
            // as listed: a name `plain` refuses is taken away too
            let path = entry.path();
            let meta = std::fs::symlink_metadata(&path)?;
            if meta.is_dir() && !meta.is_symlink() {
                Self::held(path.clone(), Some(Arc::clone(&self.held)))?.clear(depth - 1)?;
                std::fs::remove_dir(&path)?;
            } else if meta.is_dir() {
                // a junction, or a link to a folder: the link itself
                std::fs::remove_dir(&path)?;
            } else {
                std::fs::remove_file(&path)?;
            }
        }
        Ok(())
    }
}
