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

//! What the store keeps something of a file under, found without the file being read ([`Name`]).
//!
//! Pictures are kept under the SHA-256 of the bytes they were made of, and what is read of a book under its name alone. A name is
//! what the storage answers that the file's present content is, by [`ContentKind`]. A true content address
//! holds wherever the file is. The size and times of a file on a disk, which two files may share, and whatever is not known to
//! be an address, hold only together with the location: else somebody could be shown the picture of another's file. Where
//! the disk keeps no mark of a file ([`disk::is_marked`]) one may have taken the other's place unseen, so its ends are read
//! too ([`quick_tag`]). A file that was moved on a disk is read once more, found by its hash, and not decoded. A caller's
//! tag names nothing, but for what is to be removed after its file went.

use super::store::Store;
use super::Why;
use crate::context::{ContentKind, Error, ErrorKind, Opened, ResourceFacade};
use crate::resource::disk;
use crate::resource::source::quick_tag;

fn not_found() -> Why {
    Why::new("notFound", "File not found")
}

/// A storage's answer that is no file: not there, or a storage that this server does not reach now.
pub(super) fn unread(err: &Error) -> Why {
    match err.kind() {
        ErrorKind::NotFound => not_found(),
        ErrorKind::Unavailable => {
            // its message names the place in the storage, which is not the caller's to know
            tracing::warn!("A file was not read: {}", err.message());
            Why::new("notAvailable", "The storage of this file is not available now")
        }
        _ => Why::failed(err.message()),
    }
}

/// What leads to a content without its file being read.
pub(in crate::service) struct Name {
    pub(in crate::service) key: String,
    /// The storage's tag of the present content, or its size and time; none where it says neither, and the file is read
    /// each time.
    tag: Option<String>,
}

impl Name {
    pub(in crate::service) fn of(location: &str, resources: &ResourceFacade, store: &Store) -> Result<Self, Why> {
        let address = resources.content_address(location).map_err(|err| unread(&err))?;
        let (key, tag) = match address {
            Some(address) => {
                let key = match address.kind {
                    ContentKind::ContentBlob | ContentKind::Digest | ContentKind::GitLfs => {
                        content_key(store, &address.id)
                    }
                    ContentKind::GitObject => store.key(&format!("git\n{}", address.id)),
                    ContentKind::FileTime if disk::is_marked(&address.tag) => file_key(store, location, &address.tag),
                    ContentKind::FileTime => {
                        let quick = quick_tag(&*open(resources, location)?.source).map_err(Why::failed)?;
                        file_key(store, location, &format!("{}\n{quick}", address.tag))
                    }
                };
                (key, Some(address.tag))
            }
            None => {
                let tag = tag_of(&open(resources, location)?);
                (file_key(store, location, tag.as_deref().unwrap_or_default()), tag)
            }
        };
        Ok(Self { key, tag })
    }

    /// Whether `opened` is the tag of what this names: the file may have changed since.
    pub(in crate::service) fn is_of(&self, opened: Option<&str>) -> bool {
        self.tag.is_some() && self.tag.as_deref() == opened
    }
}

/// The key of a file by a tag that is no address of its content.
fn file_key(store: &Store, location: &str, tag: &str) -> String {
    store.key(&format!("file\n{location}\n{tag}"))
}

pub(in crate::service) fn content_key(store: &Store, digest: &str) -> String {
    store.key(&format!("sha256\n{digest}"))
}

/// The tag of an opened file: its storage's, else its size and time.
pub(in crate::service) fn tag_of(opened: &Opened) -> Option<String> {
    let of_time = || Some(format!("{}-{}", opened.stat.size, opened.stat.last_modified?));
    opened.source.tag().or_else(of_time)
}

pub(in crate::service) fn open(resources: &ResourceFacade, location: &str) -> Result<Opened, Why> {
    resources
        .open(location)
        .map_err(|err| unread(&err))?
        .filter(|opened| opened.stat.is_file)
        .ok_or_else(not_found)
}
