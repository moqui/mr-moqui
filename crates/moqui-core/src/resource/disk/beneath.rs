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

//! A folder as an open handle, and what is done with the names in it, one name at a time: how the `disk` scheme
//! (`super`) stays beneath its root. Nothing here takes a path, so nothing resolves one: a name is opened in the folder
//! that is open already, and never as a symbolic link, so a link put in the place of a folder between two steps is not
//! followed either.
//!
//! On Unix that is `openat` and its like with `O_NOFOLLOW`. On Windows, which has no such calls in the standard library,
//! each folder on the way is held open without leave to delete or rename it, and is opened as itself where it is a link.
//! Elsewhere (the browser) there are no folders.

use std::io;

/// What a name in a folder is. A link, a device, a socket and a pipe are `Other`, which the caller takes for nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    File,
    Folder,
    Other,
}

/// What the file system says of a name or of an open file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Meta {
    pub kind: Kind,
    pub len: u64,
    /// Nanoseconds since the epoch, as fine as the file system keeps them.
    pub modified: i128,
    /// What tells a file from another of its size and time that has its name since, where the file system keeps such a
    /// thing for good, else 0. On Unix when its status changed last (`ctime`, nanoseconds), which a rename sets; also new
    /// rights, another owner or a link do. On Windows the file's number on its volume.
    pub mark: i128,
}

impl Meta {
    /// Whether an open file has the content it had: its name and its rights may be others meanwhile.
    pub(super) fn is_as_written(&self, then: &Self) -> bool {
        (self.kind, self.len, self.modified) == (then.kind, then.len, then.modified)
    }
}

/// A name of a folder as a listing gives it. One that is not UTF-8 is `whole` false: no location can say it.
pub(super) struct Name {
    pub text: String,
    pub whole: bool,
    pub kind: Kind,
}

/// What a rename does where something has the new name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Existing {
    Replace,
    Refuse,
}

/// Whether the error says that no such file or folder is there: nothing has the name, or a link has it, or a file where
/// a folder is meant.
pub(super) fn is_missing(err: &io::Error) -> bool {
    matches!(err.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) || imp::is_link_error(err)
}

pub(super) use imp::{read_at, Folder};

#[cfg(unix)]
#[path = "beneath_unix.rs"]
mod imp;
#[cfg(windows)]
#[path = "beneath_windows.rs"]
mod imp;
#[cfg(not(any(unix, windows)))]
#[path = "beneath_off.rs"]
mod imp;
