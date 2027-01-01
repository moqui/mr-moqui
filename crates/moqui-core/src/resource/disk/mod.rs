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

//! `disk://<root>/<path>`: files in a folder of the server that the conf names (`resource-facade/disk-root`: `name`,
//! `path`, `read-only`), or that an administrator made a drive on ([`DISK_ROOT`]). No Java counterpart. Guide: `docs/data/Revision-Management.md`, "Folders of the server".
//!
//! - **The name only.** A location, the database and every message have the root's name, never its path, so each server
//!   of an installation may have the folder elsewhere, or not at all.
//! - **Beneath the root.** Every step of a path is taken in the folder opened by the step before it, and never through a
//!   symbolic link ([`beneath`]). A link, a device, a socket or a pipe is nothing here: not listed, not opened, and not
//!   written over. A name that starts with a dot is hidden: neither listed nor opened, but for a drive's own `.trash`,
//!   which is opened by its path and not listed.
//! - **Not here.** A root that neither the conf of this server nor a row names, or whose folder is not there, answers an error of
//!   [`ErrorKind::Unavailable`] to everything, where a file that is not there is `None` or
//!   [`ErrorKind::NotFound`]; [`crate::context::ResourceFacade::storage_status`] asks it alone.
//! - **No versions.** A file's tag is its size, its modification time and, where the file system keeps one, the time its
//!   status changed (on Windows its number on the volume), as fine as they are kept, so a response can be pinned to it and
//!   two files of one size and time that swap their names are seen. New rights or a link give another tag to the same
//!   content too: who keeps tags compares the content then. Not seen is a swap on a file system that says no more (FAT,
//!   and FUSE and SMB on Linux, whose status time is not to be relied on), and one in the same tick of the file system's
//!   clock as the look before it. An open file is compared with its size and time at each window that is read.
//! - **Writes** go to a new hidden file in the same folder, which then takes the name, so a write that fails leaves the
//!   file as it was. They are no part of a transaction: a rollback does not take them back. What a server that ended in
//!   the middle of a write left is taken away a day later, by the next write in that folder.

mod beneath;
pub mod objects;

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{self, Read, Seek as _, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use moqui_lib::node::MNode;
use moqui_lib::object::{to_plain_string, Value};
use moqui_lib::resource::SizeWalk;

use self::beneath::{is_missing, read_at, Existing, Folder, Kind, Meta, Name};
use super::source::{ByteSource, Draft, SourceReader};
use super::walk::{self, FolderRead, WalkPage, WalkProblem, WalkRequest, WalkSource, WalkedFile};
use crate::context::{
    ContentAddress, ContentKind, Error, ErrorKind, ExecutionContext, ExecutionContextFactory, ResourceChangeInfo,
    ResourceEntry, ResourceStat, StorageStatus,
};
use crate::entity::EntityFacade;
use crate::native::{OpenedFile, ResourceProvider};

/// The scheme of these locations.
pub const SCHEME: &str = "disk";

/// The class `MoquiDefaultConf.xml` names for `disk://` locations.
pub const DISK_RESOURCE_CLASS: &str = "org.moqui.impl.context.reference.DiskResourceReference";

/// The one hidden name that is opened: the trash of a drive (`org.moqui.resource.FileServices.trash#Resource`).
const TRASH: &str = ".trash";

/// What the file of a write is called until it is whole: hidden, and never opened by a location.
const WRITING: &str = ".moqui-write-";

/// What the draft of a file that arrives in parts is called ([`ResourceProvider::begin_draft`]), before its key.
const ARRIVING: &str = ".moqui-part-";

/// How long a draft of a write is left alone after its last byte, and a folder before it is looked through again for one.
const DRAFT_AGE: Duration = Duration::from_secs(24 * 3600);

/// The most folders kept as looked through for old drafts.
const MAX_SWEPT: usize = 1_000;

/// How deep the folders are that one delete takes away.
const CLEAR_DEPTH: usize = 128;

/// The roots that are no element of the conf: a directory that an administrator gave by its path for a drive
/// (`org.moqui.resource.FileServices.create#Drive`, `directory`). One with the name of a conf's is not looked at.
const DISK_ROOT: &str = "moqui.resource.ResourceDiskRoot";

/// A `disk-root` of the conf, or a row of [`DISK_ROOT`].
#[derive(Clone, Debug, PartialEq, Eq)]
struct DiskRoot {
    name: String,
    path: PathBuf,
    read_only: bool,
}

/// The roots of the running conf, read again after a conf reload.
#[derive(Debug, Default)]
struct DiskRoots(BTreeMap<String, Arc<DiskRoot>>);

/// Whether `name` can be a root's: letters, digits, `-` and `_`, as it stands in a location.
fn is_root_name(name: &str) -> bool {
    (1..=63).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

impl DiskRoots {
    fn of(factory: &ExecutionContextFactory) -> Arc<Self> {
        factory.conf_derived(|factory| Self::from_conf(&factory.conf_text()))
    }

    /// The roots of a merged conf's text. One with no path yet is not here; one that cannot be used is logged and left
    /// out.
    fn from_conf(text: &str) -> Self {
        let Ok(conf) = MNode::parse_shared("disk-root-conf", text) else {
            return Self::default();
        };
        let mut roots = BTreeMap::new();
        let nodes = conf
            .first_named("resource-facade")
            .map(|facade| facade.children_named("disk-root"))
            .unwrap_or_default();
        for node in nodes {
            let name = node.attribute("name").unwrap_or_default().trim().to_string();
            let path = PathBuf::from(node.attribute("path").unwrap_or_default().trim());
            if path.as_os_str().is_empty() {
                continue;
            }
            if !is_root_name(&name) {
                tracing::error!(
                    "resource-facade disk-root {name:?} is left out: a name is up to 63 letters, digits, - and _"
                );
                continue;
            }
            if !path.is_absolute() {
                tracing::error!("resource-facade disk-root {name} is left out: its path is not absolute");
                continue;
            }
            // read only unless the conf says plainly that it may be written
            let read_only = !node.attribute("read-only").is_some_and(|value| value.trim() == "false");
            let root = DiskRoot {
                name: name.clone(),
                path,
                read_only,
            };
            roots.insert(name, Arc::new(root));
        }
        Self(roots)
    }
}

/// The root of a name: the conf's, else the row's. A row that cannot be read or used is logged, and its root is not here.
fn root_named(factory: &ExecutionContextFactory, name: &str) -> Option<Arc<DiskRoot>> {
    if let Some(root) = DiskRoots::of(factory).0.get(name) {
        return Some(Arc::clone(root));
    }
    match root_of_row(&factory.entity()?, name) {
        Ok(root) => root.map(Arc::new),
        Err(err) => {
            tracing::error!("the folder of the server {name} cannot be looked up: {err}");
            None
        }
    }
}

fn root_of_row(entity: &EntityFacade, name: &str) -> Result<Option<DiskRoot>, Error> {
    // who may use the location is asked by the drive's services, as for a root of the conf
    let _rows = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let Some(row) = entity
        .find(DISK_ROOT)?
        .eq("diskRootName", Value::string(name))
        .use_cache(true)
        .one()?
    else {
        return Ok(None);
    };
    let text = |field: &str| row.get(field).map(to_plain_string).unwrap_or_default();
    let path = PathBuf::from(text("path"));
    if !path.is_absolute() {
        return Err(Error::new("its path is not absolute"));
    }
    Ok(Some(DiskRoot {
        name: name.to_string(),
        path,
        read_only: text("readOnly") != "N",
    }))
}

/// The error of a root that is not on this server.
fn not_here(name: &str) -> Error {
    Error::of_kind(
        ErrorKind::Unavailable,
        format!("This storage is not available here: {name}"),
    )
}

/// An error of the file system about `location`. It never has a path of the disk in it. One that says the disk itself
/// does not answer is [`ErrorKind::Unavailable`], as a root that is not here.
fn failed(location: &str, err: &io::Error) -> Error {
    let (kind, why) = said(err);
    Error::of_kind(kind, format!("{location}: {why}"))
}

/// What an error of the file system says to people, and its kind.
fn said(err: &io::Error) -> (ErrorKind, String) {
    match err.kind() {
        io::ErrorKind::PermissionDenied => (ErrorKind::General, "the server may not do that there".to_string()),
        io::ErrorKind::ReadOnlyFilesystem => (ErrorKind::General, "that disk is read only".to_string()),
        io::ErrorKind::StorageFull => (ErrorKind::General, "that disk is full".to_string()),
        io::ErrorKind::QuotaExceeded => (ErrorKind::General, "that disk's quota is used up".to_string()),
        io::ErrorKind::InvalidFilename => (ErrorKind::BadRequest, "that disk takes no such name".to_string()),
        io::ErrorKind::AlreadyExists => (ErrorKind::Conflict, "something is there already".to_string()),
        io::ErrorKind::DirectoryNotEmpty => (ErrorKind::Conflict, "the folder is not empty".to_string()),
        io::ErrorKind::CrossesDevices => (ErrorKind::General, "the two places are on different disks".to_string()),
        io::ErrorKind::StaleNetworkFileHandle
        | io::ErrorKind::NotConnected
        | io::ErrorKind::HostUnreachable
        | io::ErrorKind::NetworkUnreachable
        | io::ErrorKind::TimedOut => (ErrorKind::Unavailable, "that disk does not answer".to_string()),
        _ => (ErrorKind::General, err.to_string()),
    }
}

/// The error of a walk whose folder is another than the one it began in.
fn another(name: &str) -> Error {
    Error::of_kind(
        ErrorKind::Unavailable,
        format!("This storage is not available here as it was when the walk began, begin again: {name}"),
    )
}

fn missing(location: &str) -> Error {
    Error::of_kind(ErrorKind::NotFound, format!("resource not found: {location}"))
}

/// Whether a location opens the name: not one that starts with a dot, but for the trash of a drive.
fn is_open_name(name: &str) -> bool {
    !name.starts_with('.') || name == TRASH
}

/// Whether the name is a draft's, which is no file of anybody's yet.
fn is_draft(name: &str) -> bool {
    name.starts_with(WRITING) || name.starts_with(ARRIVING)
}

/// The error of a draft that is not there as its parts left it: another disk is mounted there, or somebody took it away.
fn draft_gone(location: &str) -> Error {
    Error::of_kind(
        ErrorKind::Conflict,
        format!("{location}: what arrived of the file is not there any more"),
    )
}

/// A location in its parts. `hidden` when a name in it is one that is never opened.
struct Located {
    root: Arc<DiskRoot>,
    parts: Vec<String>,
    hidden: bool,
}

impl Located {
    /// The parts above the last, and the last; `None` for the root itself.
    fn split(&self) -> Option<(&[String], &str)> {
        self.parts.split_last().map(|(last, above)| (above, last.as_str()))
    }
}

/// The root's name and the path's names in `location`, which is read to its first `#` (a version, which this storage has
/// none of). A `..` is refused rather than resolved.
fn parse(location: &str) -> Result<(&str, Vec<&str>), Error> {
    let bad = |why: &str| Error::of_kind(ErrorKind::BadRequest, format!("{location}: {why}"));
    let path = location.split_once('#').map_or(location, |(path, _)| path);
    let rest = path
        .strip_prefix("disk://")
        .ok_or_else(|| bad("a location of this storage is disk://<root>/<path>"))?;
    let (root, below) = rest.split_once('/').unwrap_or((rest, ""));
    if !is_root_name(root) {
        return Err(bad("no such name of a storage"));
    }
    let parts: Vec<&str> = below.split('/').filter(|part| !part.is_empty()).collect();
    if parts.iter().any(|part| matches!(*part, "." | "..")) {
        return Err(bad("a path has no . or .. in it"));
    }
    if parts.iter().any(|part| part.contains('\0')) {
        return Err(bad("a path has no such character"));
    }
    Ok((root, parts))
}

fn millis(modified: i128) -> Option<i64> {
    i64::try_from(modified.div_euclid(1_000_000)).ok()
}

/// How the tag of a file of this storage begins.
const TAG: &str = "disk-";

/// What names the content of a file here: its size, its time and its mark ([`Meta::mark`]).
fn id_of(meta: &Meta) -> String {
    let mut id = format!("{}-{}", meta.len, meta.modified);
    if meta.mark != 0 {
        id.push_str(&format!("-{}", meta.mark));
    }
    id
}

/// Whether the tag of a file of this storage has a mark, by which two files of one size and time are told apart.
pub fn is_marked(tag: &str) -> bool {
    // a time before 1970 begins with a -
    tag.strip_prefix(TAG)
        .and_then(|id| id.split_once('-'))
        .is_some_and(|(_, rest)| rest.trim_start_matches('-').contains('-'))
}

/// The strong tag of a file. It is for the server's own records; a response and an address have [`public_tag`] of it.
fn tag_of(meta: &Meta) -> String {
    format!("{TAG}{}", id_of(meta))
}

/// What a browser is told in place of a content's tag, in an `ETag` or an address: for a file of this storage, or what was
/// made of one, a name by the server's key, since its size and the time it was changed say when a photo was taken; for
/// other storage the tag.
///
/// # Errors
///
/// The server has no key ([`crate::user::keyed_name`]).
pub fn public_tag(tag: &str) -> Result<String, moqui_lib::error::Error> {
    if !tag.starts_with(TAG) {
        return Ok(tag.to_string());
    }
    Ok(format!(
        "file-{}",
        crate::user::keyed_name("moqui.resource.disk.tag", tag)?
    ))
}

fn stat_of(meta: &Meta) -> Option<ResourceStat> {
    let is_file = match meta.kind {
        Kind::File => true,
        Kind::Folder => false,
        Kind::Other => return None,
    };
    Some(ResourceStat {
        is_file,
        size: if is_file { meta.len } else { 0 },
        last_modified: millis(meta.modified),
    })
}

fn change_of(meta: &Meta) -> Option<ResourceChangeInfo> {
    stat_of(meta).map(|stat| ResourceChangeInfo {
        is_file: stat.is_file,
        size: stat.is_file.then_some(stat.size),
        date: stat.last_modified,
        ..ResourceChangeInfo::default()
    })
}

fn join(location: &str, name: &str) -> String {
    format!("{}/{name}", location.trim_end_matches('/'))
}

/// An open file of this storage: as it was when it was opened, or an error. The handle stays with the file it opened, also
/// when another takes its name; a file written in place has another size or time after that, which each window looks at
/// once it is read.
struct DiskSource {
    file: File,
    meta: Meta,
    location: String,
    /// It is not a file yet.
    draft: Option<Draft>,
}

impl ByteSource for DiskSource {
    fn len(&self) -> u64 {
        self.meta.len
    }

    fn tag(&self) -> Option<String> {
        Some(tag_of(&self.meta))
    }

    fn read_at(&self, offset: u64, max: usize) -> Result<Vec<u8>, moqui_lib::error::Error> {
        let io = |err: io::Error| moqui_lib::error::Error::new(failed(&self.location, &err).message().to_string());
        let changed = || moqui_lib::error::Error::new(format!("{} changed while it was read", self.location));
        if offset >= self.meta.len {
            return Ok(Vec::new());
        }
        let want = usize::try_from((self.meta.len - offset).min(max as u64)).unwrap_or(max);
        let mut buf = vec![0u8; want];
        let mut filled = 0;
        while filled < want {
            match read_at(&self.file, &mut buf[filled..], offset + filled as u64) {
                Ok(0) => return Err(changed()),
                Ok(count) => filled += count,
                Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                Err(err) => return Err(io(err)),
            }
        }
        if !Folder::file_meta(&self.file).map_err(io)?.is_as_written(&self.meta) {
            return Err(changed());
        }
        Ok(buf)
    }

    fn draft(&self) -> Option<Draft> {
        self.draft.clone()
    }
}

/// The provider of the scheme, one for a factory.
#[derive(Debug)]
struct DiskProvider {
    factory: Weak<ExecutionContextFactory>,
    /// The folders looked through for old drafts, and when ([`DiskProvider::sweep_drafts`]).
    swept: Mutex<HashMap<String, std::time::Instant>>,
}

/// The provider for `factory`, made when the conf names the scheme.
pub(crate) fn construct(factory: &Arc<ExecutionContextFactory>) -> Result<Arc<dyn ResourceProvider>, Error> {
    Ok(Arc::new(DiskProvider {
        factory: Arc::downgrade(factory),
        swept: Mutex::default(),
    }))
}

/// Install the scheme on `factory`, as the conf's `resource-reference scheme="disk"` does at start.
///
/// # Errors
///
/// When the scheme is already installed.
pub fn install(factory: &Arc<ExecutionContextFactory>) -> Result<(), Error> {
    factory.resource().install_provider(SCHEME, construct(factory)?)
}

/// A root of the running conf, as `ec.resource.getDiskRoots()` answers it: never with its path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiskRootInfo {
    pub name: String,
    pub location: String,
    pub read_only: bool,
    /// Its folder is on this server.
    pub available: bool,
    /// The space of the disk it is on and what is left of it; `None` where the folder is away or the platform does not say.
    pub space: Option<DiskSpace>,
}

/// The bytes of a filesystem.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiskSpace {
    pub total: u64,
    pub available: u64,
}

/// The roots that the running conf names, by name: those to choose from, without the directories of single drives.
pub fn disk_roots(factory: &ExecutionContextFactory) -> Vec<DiskRootInfo> {
    DiskRoots::of(factory)
        .0
        .values()
        .map(|root| {
            let available = Folder::root(&root.path).is_ok();
            DiskRootInfo {
                name: root.name.clone(),
                location: format!("{SCHEME}://{}", root.name),
                read_only: root.read_only,
                available,
                space: available
                    .then(|| crate::context::resources::space_of(&root.path))
                    .flatten()
                    .map(|(total, available)| DiskSpace { total, available }),
            }
        })
        .collect()
}

/// Whether a location of `disk://` is the folder at another, or in it: by where the two are on the disk, as two roots
/// may be one folder, or a link to it. A root that is not named here holds nothing.
///
/// # Errors
///
/// When one is no location of this storage.
pub fn is_within(factory: &ExecutionContextFactory, location: &str, folder: &str) -> Result<bool, Error> {
    let place = |location: &str| -> Result<Option<PathBuf>, Error> {
        let (name, parts) = parse(location)?;
        Ok(root_named(factory, name).map(|root| {
            let below = |top: PathBuf| parts.iter().fold(top, |path, part| path.join(part));
            // a folder that is not there is still in that of its root
            below(root.path.clone())
                .canonicalize()
                .unwrap_or_else(|_| below(root.path.canonicalize().unwrap_or_else(|_| root.path.clone())))
        }))
    };
    let (location, folder) = (place(location)?, place(folder)?);
    Ok(location
        .zip(folder)
        .is_some_and(|(location, folder)| location.starts_with(folder)))
}

impl DiskProvider {
    fn root(&self, name: &str) -> Option<Arc<DiskRoot>> {
        let factory = self.factory.upgrade()?;
        root_named(&factory, name)
    }

    fn located(&self, location: &str) -> Result<Located, Error> {
        let (name, parts) = parse(location)?;
        Ok(Located {
            root: self.root(name).ok_or_else(|| not_here(name))?,
            hidden: !parts.iter().all(|part| is_open_name(part)),
            parts: parts.into_iter().map(str::to_string).collect(),
        })
    }

    /// The location for a change, which a read only root and a hidden name refuse.
    fn changeable(&self, location: &str) -> Result<Located, Error> {
        let at = self.located(location)?;
        if at.root.read_only {
            return Err(Error::new(format!("This storage is read only: {}", at.root.name)));
        }
        if at.hidden {
            return Err(Error::of_kind(
                ErrorKind::BadRequest,
                format!("{location}: a name that starts with a dot is not kept in this storage"),
            ));
        }
        Ok(at)
    }

    fn open_root(at: &Located) -> Result<Folder, Error> {
        Folder::root(&at.root.path).map_err(|err| {
            tracing::warn!(
                "the folder of the server {} (a resource-facade disk-root, or a drive's directory) cannot be opened: {err}",
                at.root.name
            );
            not_here(&at.root.name)
        })
    }

    /// The folder at `parts` below the root; `None` when there is none.
    fn folder(at: &Located, parts: &[String], location: &str) -> Result<Option<Folder>, Error> {
        Self::folder_below(Self::open_root(at)?, parts, location)
    }

    fn folder_below(mut folder: Folder, parts: &[String], location: &str) -> Result<Option<Folder>, Error> {
        for part in parts {
            folder = match folder.folder(part) {
                Ok(below) => below,
                Err(err) if is_missing(&err) => return Ok(None),
                Err(err) => return Err(failed(location, &err)),
            };
        }
        Ok(Some(folder))
    }

    /// The folder at `parts`, made with those above it where it is not there.
    fn folder_made(at: &Located, parts: &[String], location: &str) -> Result<Folder, Error> {
        let mut folder = Self::open_root(at)?;
        for part in parts {
            let below = match folder.folder(part) {
                Err(err) if err.kind() == io::ErrorKind::NotFound => {
                    match folder.make_folder(part) {
                        Ok(()) => folder.sync(),
                        // another made it just now
                        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
                        Err(err) => return Err(failed(location, &err)),
                    }
                    folder.folder(part)
                }
                found => found,
            };
            folder = below.map_err(|err| {
                if is_missing(&err) {
                    Error::of_kind(
                        ErrorKind::Conflict,
                        format!("{location}: {part} is there and is no folder"),
                    )
                } else {
                    failed(location, &err)
                }
            })?;
        }
        Ok(folder)
    }

    /// What is at a location, when it is a file or a folder this storage shows.
    fn meta(at: &Located, location: &str) -> Result<Option<Meta>, Error> {
        if at.hidden {
            return Self::open_root(at).map(|_| None);
        }
        let found = match at.split() {
            None => Some(Self::open_root(at)?.own_meta().map_err(|err| failed(location, &err))?),
            // the root is asked for first, so that a storage that is not here is never a file that is not there
            Some((above, name)) => match Self::folder(at, above, location)? {
                Some(folder) => folder.meta(name).map_err(|err| failed(location, &err))?,
                None => None,
            },
        };
        Ok(found.filter(|meta| meta.kind != Kind::Other))
    }

    fn open_file(at: &Located, location: &str) -> Result<Option<(File, Meta)>, Error> {
        if at.hidden {
            return Self::open_root(at).map(|_| None);
        }
        let Some((above, name)) = at.split() else {
            return Self::open_root(at).map(|_| None);
        };
        let Some(folder) = Self::folder(at, above, location)? else {
            return Ok(None);
        };
        match folder.file(name) {
            Ok(found) => Ok(found),
            Err(err) if is_missing(&err) => Ok(None),
            Err(err) => Err(failed(location, &err)),
        }
    }

    /// The files and folders of a folder that this storage shows, each to `take`.
    fn entries(&self, location: &str, mut take: impl FnMut(&Folder, Name)) -> Result<(), Error> {
        let at = self.located(location)?;
        let none = || Error::of_kind(ErrorKind::NotFound, format!("not a directory: {location}"));
        if at.hidden {
            return Self::open_root(&at).and_then(|_| Err(none()));
        }
        let folder = Self::folder(&at, &at.parts, location)?.ok_or_else(none)?;
        let mut unnamed = 0usize;
        let mut found = Vec::new();
        folder
            .names(|name| {
                if name.kind != Kind::Other && !name.text.starts_with('.') {
                    if name.whole {
                        found.push(name);
                    } else {
                        unnamed += 1;
                    }
                }
                true
            })
            .map_err(|err| failed(location, &err))?;
        if unnamed > 0 {
            tracing::warn!("{location}: {unnamed} names that no location can have are left out");
        }
        for name in found {
            take(&folder, name);
        }
        Ok(())
    }

    /// Write `input` to a new file beside the one at `location`, then give it the name.
    fn write(&self, location: &str, input: &mut dyn Read, size: Option<u64>, existing: Existing) -> Result<(), Error> {
        let at = self.changeable(location)?;
        let (above, name) = at
            .split()
            .ok_or_else(|| Error::of_kind(ErrorKind::BadRequest, format!("{location}: a storage is not a file")))?;
        let io = |err: io::Error| failed(location, &err);
        let folder = Self::folder_made(&at, above, location)?;
        let taken = |folder: &Folder| -> Result<bool, Error> {
            Ok(folder
                .meta(name)
                .map_err(io)?
                .is_some_and(|meta| meta.kind != Kind::File))
        };
        // a folder, or something this storage does not show: never written over
        let refused = || Error::of_kind(ErrorKind::Conflict, format!("{location}: what is there is no file"));
        if taken(&folder)? {
            return Err(refused());
        }
        let draft = format!("{WRITING}{}", moqui_lib::private_fs::random_suffix().map_err(io)?);
        self.sweep_drafts(&at.root.name, above, &folder);
        let mut file = folder.create(&draft).map_err(io)?;
        // before anything is in it: who may not read the file may not read the new one
        folder.take_mode(name, &file);
        let written = (|| {
            let count = io::copy(input, &mut file).map_err(io)?;
            if size.is_some_and(|size| size != count) {
                return Err(Error::new(format!(
                    "{location}: the content ended after {count} bytes, and was to have {}",
                    size.unwrap_or_default()
                )));
            }
            file.flush().map_err(io)?;
            file.sync_all().map_err(io)?;
            if taken(&folder)? {
                return Err(refused());
            }
            folder.rename(&draft, &folder, name, existing).map_err(io)
        })();
        drop(file);
        if written.is_err() {
            if let Err(err) = folder.remove_file(&draft) {
                tracing::warn!("{location}: the draft {draft} of a write that failed is left in its folder: {err}");
            }
        } else {
            folder.sync();
        }
        written
    }

    /// The folder a file arrives in in parts, with its draft's name there.
    fn drafts(&self, draft: &Draft) -> Result<(Located, String), Error> {
        let at = self.changeable(&draft.folder)?;
        if !is_root_name(&draft.key) {
            return Err(Error::of_kind(ErrorKind::BadRequest, "no such name of a draft"));
        }
        Ok((at, format!("{ARRIVING}{}", draft.key)))
    }

    /// Give the draft of `size` bytes the name at `location`; false when it is on another disk than that.
    fn place(&self, location: &str, draft: &Draft, size: u64, existing: Existing) -> Result<bool, Error> {
        let to = self.changeable(location)?;
        let (from, draft_name) = self.drafts(draft)?;
        if from.root.name != to.root.name {
            return Ok(false);
        }
        let io = |err: io::Error| failed(location, &err);
        let (above, name) = to
            .split()
            .ok_or_else(|| Error::of_kind(ErrorKind::BadRequest, format!("{location}: a storage is not a file")))?;
        let folder = Self::folder(&from, &from.parts, &draft.folder)?.ok_or_else(|| missing(&draft.folder))?;
        let file = folder
            .file_to_write(&draft_name)
            .map_err(io)?
            .ok_or_else(|| draft_gone(location))?;
        if Folder::file_meta(&file).map_err(io)?.len != size {
            return Err(draft_gone(location));
        }
        let new_folder = Self::folder_made(&to, above, location)?;
        if new_folder
            .meta(name)
            .map_err(io)?
            .is_some_and(|meta| meta.kind != Kind::File)
        {
            return Err(Error::of_kind(
                ErrorKind::Conflict,
                format!("{location}: what is there is no file"),
            ));
        }
        new_folder.take_mode(name, &file);
        file.sync_all().map_err(io)?;
        drop(file);
        match folder.rename(&draft_name, &new_folder, name, existing) {
            Ok(()) => {
                folder.sync();
                new_folder.sync();
                Ok(true)
            }
            // another disk is mounted in this one
            Err(err) if err.kind() == io::ErrorKind::CrossesDevices => Ok(false),
            Err(err) => Err(io(err)),
        }
    }

    /// Take away the drafts a write left in this folder when its server ended in the middle of it, at the first write there
    /// of this process and then once a day: a folder is read for it. Those of files that arrive in parts are their rows' to
    /// take away, and go here when no part came for longer than such a row is kept.
    fn sweep_drafts(&self, root: &str, parts: &[String], folder: &Folder) {
        let now = std::time::Instant::now();
        {
            let mut swept = moqui_lib::sync::lock(&self.swept);
            swept.retain(|_, at| now.duration_since(*at) < DRAFT_AGE);
            if swept.len() >= MAX_SWEPT {
                swept.clear();
            }
            if swept.insert(format!("{root}/{}", parts.join("/")), now).is_some() {
                return;
            }
        }
        let mut drafts = Vec::new();
        let listed = folder.names(|name| {
            if name.kind == Kind::File && name.whole && is_draft(&name.text) {
                drafts.push(name.text);
            }
            true
        });
        if let Err(err) = listed {
            tracing::warn!("a folder of storage {root} is not looked through for old drafts: {err}");
        }
        let nanos = |age: Duration| i128::try_from(age.as_nanos()).unwrap_or(i128::MAX);
        let arriving_age = nanos(super::upload::kept_for() + DRAFT_AGE);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |now| i128::try_from(now.as_nanos()).unwrap_or(0));
        for draft in drafts {
            let age = if draft.starts_with(ARRIVING) {
                arriving_age
            } else {
                nanos(DRAFT_AGE)
            };
            // one that is being written has a time of now
            if !matches!(folder.meta(&draft), Ok(Some(meta)) if now.saturating_sub(meta.modified) > age) {
                continue;
            }
            match folder.remove_file(&draft) {
                Ok(()) => tracing::info!("the draft {draft} of a write that never ended is taken away, storage {root}"),
                Err(err) => tracing::warn!("the draft {draft} of storage {root} is not taken away: {err}"),
            }
        }
    }

    /// The sum of what `of` takes from each file under a location, as far as `walk` lets. The trash at its top is
    /// counted: what is in it still takes room on a drive.
    fn total(&self, location: &str, walk: &mut SizeWalk, of: impl Fn(&Meta) -> u64) -> Result<u64, Error> {
        let at = self.located(location)?;
        walk.count()?;
        let Some(meta) = Self::meta(&at, location)? else {
            return Ok(0);
        };
        if meta.kind == Kind::File {
            return Ok(of(&meta));
        }
        let mut total = 0u64;
        let mut pending = vec![at.parts.clone()];
        while let Some(parts) = pending.pop() {
            // one taken away since it was listed holds nothing
            let Some(folder) = Self::folder(&at, &parts, location)? else {
                continue;
            };
            let top = parts.len() == at.parts.len();
            let mut stopped = Ok(());
            folder
                .names(|name| {
                    if name.kind == Kind::Other || (name.text.starts_with('.') && !(top && name.text == TRASH)) {
                        return true;
                    }
                    stopped = walk.count();
                    if stopped.is_err() {
                        return false;
                    }
                    if name.kind == Kind::Folder {
                        if name.whole {
                            let mut below = parts.clone();
                            below.push(name.text);
                            pending.push(below);
                        }
                    } else if let Ok(Some(meta)) = folder.meta(&name.text) {
                        total = total.saturating_add(of(&meta));
                    }
                    true
                })
                .map_err(|err| failed(location, &err))?;
            stopped?;
        }
        Ok(total)
    }
}

/// A folder of this storage to walk.
struct DiskTree<'a> {
    at: Located,
    location: &'a str,
    /// The folder the walk began in ([`DiskTree::mark`]); every read is of the same one.
    mark: String,
}

impl DiskTree<'_> {
    /// What tells the folder that is walked, and the storage it is in, from others: another when a disk is mounted there or
    /// taken away.
    fn mark(root: (u64, u64), top: (u64, u64)) -> String {
        format!("{:x}.{:x}.{:x}.{:x}", root.0, root.1, top.0, top.1)
    }

    /// The folder that is walked, with its mark; `None` when it is not there.
    fn top(at: &Located, location: &str) -> Result<Option<(Folder, String)>, Error> {
        let identity = |folder: &Folder| folder.identity().map_err(|err| failed(location, &err));
        let root = DiskProvider::open_root(at)?;
        let root_identity = identity(&root)?;
        let Some(top) = DiskProvider::folder_below(root, &at.parts, location)? else {
            return Ok(None);
        };
        let mark = Self::mark(root_identity, identity(&top)?);
        Ok(Some((top, mark)))
    }

    /// The folder `path` below the one that is walked, with its location.
    fn folder(&self, path: &str) -> Result<(Option<Folder>, String), Error> {
        let parts: Vec<String> = path
            .split('/')
            .filter(|part| !part.is_empty())
            .map(str::to_string)
            .collect();
        let location = if path.is_empty() {
            self.location.to_string()
        } else {
            join(self.location, path)
        };
        let top = match Self::top(&self.at, self.location)? {
            Some((top, mark)) if mark == self.mark => top,
            _ => return Err(another(&self.at.root.name)),
        };
        // a cursor somebody made up names what is hidden
        if !parts.iter().all(|part| is_open_name(part)) {
            return Ok((None, location));
        }
        Ok((DiskProvider::folder_below(top, &parts, &location)?, location))
    }
}

impl WalkSource for DiskTree<'_> {
    fn read_folder(&mut self, read: &mut FolderRead<'_>) -> Result<bool, Error> {
        let (Some(folder), location) = self.folder(read.path())? else {
            return Ok(false);
        };
        folder
            .names(|name| {
                let is_file = name.kind == Kind::File;
                if name.kind != Kind::Other && name.whole {
                    read.name(&name.text, is_file);
                } else if name.kind != Kind::Other {
                    read.unsayable(&name.text, is_file, "a name that is not UTF-8 is not read");
                }
                true
            })
            .map_err(|err| failed(&location, &err))?;
        Ok(true)
    }

    fn describe(
        &mut self,
        path: &str,
        names: &[String],
        problems: &mut Vec<WalkProblem>,
    ) -> Result<Vec<WalkedFile>, Error> {
        let (Some(folder), location) = self.folder(path)? else {
            problems.push(walk::gone(path));
            return Ok(Vec::new());
        };
        let mut found = Vec::with_capacity(names.len());
        for name in names {
            match folder.meta(name) {
                Ok(Some(meta)) if meta.kind == Kind::File => found.push(WalkedFile {
                    path: walk::below(path, name),
                    size: Some(meta.len),
                    date: millis(meta.modified),
                    version_name: None,
                    tag: Some(tag_of(&meta)),
                    is_deleted: false,
                }),
                Ok(_) => {}
                Err(err) => {
                    let err = failed(&join(&location, name), &err);
                    if err.kind() == ErrorKind::Unavailable {
                        return Err(err);
                    }
                    problems.push(WalkProblem {
                        path: walk::below(path, name),
                        is_folder: false,
                        reason: err.message().to_string(),
                    });
                }
            }
        }
        Ok(found)
    }
}

impl ResourceProvider for DiskProvider {
    fn read_bytes(&self, location: &str) -> Result<Vec<u8>, Error> {
        let at = self.located(location)?;
        let (file, meta) = Self::open_file(&at, location)?.ok_or_else(|| missing(location))?;
        let source = DiskSource {
            file,
            meta,
            location: location.to_string(),
            draft: None,
        };
        Ok(super::source::read_all(&source)?)
    }

    fn stat(&self, location: &str) -> Result<Option<ResourceStat>, Error> {
        let at = self.located(location)?;
        Ok(Self::meta(&at, location)?.as_ref().and_then(stat_of))
    }

    fn open(self: Arc<Self>, location: &str) -> Result<OpenedFile, Error> {
        let at = self.located(location)?;
        let Some((file, meta)) = Self::open_file(&at, location)? else {
            return Ok(None);
        };
        let Some(stat) = stat_of(&meta) else { return Ok(None) };
        let source: Arc<dyn ByteSource> = Arc::new(DiskSource {
            file,
            meta,
            location: location.to_string(),
            draft: None,
        });
        Ok(Some((stat, source)))
    }

    fn list(&self, location: &str) -> Result<Vec<ResourceEntry>, Error> {
        let mut found = Vec::new();
        self.entries(location, |_, name| {
            found.push(ResourceEntry {
                location: join(location, &name.text),
                is_file: name.kind == Kind::File,
                name: name.text,
            });
        })?;
        Ok(found)
    }

    fn write_bytes(&self, location: &str, mut bytes: &[u8]) -> Result<(), Error> {
        let size = bytes.len() as u64;
        self.write(location, &mut bytes, Some(size), Existing::Replace)
    }

    fn write_from(&self, location: &str, input: &mut dyn Read, size: Option<u64>) -> Result<(), Error> {
        self.write(location, input, size, Existing::Replace)
    }

    /// A draft beneath the same root is given the name, with no copy, unless another disk is mounted in between.
    fn write_source(
        &self,
        location: &str,
        source: Arc<dyn ByteSource>,
        _note: Option<&str>,
        is_new: bool,
    ) -> Result<(), Error> {
        let (existing, size) = (if is_new { Existing::Refuse } else { Existing::Replace }, source.len());
        if let Some(draft) = source.draft() {
            if self.place(location, &draft, size, existing)? {
                return Ok(());
            }
        }
        self.write(location, &mut SourceReader::new(source), Some(size), existing)
    }

    fn begin_draft(&self, draft: &Draft) -> Result<bool, Error> {
        let (at, name) = self.drafts(draft)?;
        let folder = Self::folder(&at, &at.parts, &draft.folder)?.ok_or_else(|| missing(&draft.folder))?;
        self.sweep_drafts(&at.root.name, &at.parts, &folder);
        folder.create(&name).map_err(|err| failed(&draft.folder, &err))?;
        Ok(true)
    }

    fn write_draft(
        &self,
        draft: &Draft,
        offset: u64,
        write: &mut dyn FnMut(&mut dyn io::Write) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let (at, name) = self.drafts(draft)?;
        let io = |err: io::Error| failed(&draft.folder, &err);
        let folder = Self::folder(&at, &at.parts, &draft.folder)?.ok_or_else(|| draft_gone(&draft.folder))?;
        let mut file = folder
            .file_to_write(&name)
            .map_err(io)?
            .ok_or_else(|| draft_gone(&draft.folder))?;
        if Folder::file_meta(&file).map_err(io)?.len < offset {
            return Err(draft_gone(&draft.folder));
        }
        file.seek(io::SeekFrom::Start(offset)).map_err(io)?;
        write(&mut file)?;
        // on the disk before the row says so
        file.sync_data().map_err(io)
    }

    fn open_draft(&self, draft: &Draft) -> Result<Option<Arc<dyn ByteSource>>, Error> {
        let (at, name) = self.drafts(draft)?;
        let Some(folder) = Self::folder(&at, &at.parts, &draft.folder)? else {
            return Ok(None);
        };
        let found = folder.file(&name).map_err(|err| failed(&draft.folder, &err))?;
        Ok(found.map(|(file, meta)| {
            let source: Arc<dyn ByteSource> = Arc::new(DiskSource {
                file,
                meta,
                location: draft.folder.clone(),
                draft: Some(draft.clone()),
            });
            source
        }))
    }

    fn drop_draft(&self, draft: &Draft) -> Result<(), Error> {
        let (at, name) = self.drafts(draft)?;
        let Some(folder) = Self::folder(&at, &at.parts, &draft.folder)? else {
            return Ok(());
        };
        match folder.remove_file(&name) {
            Err(err) if err.kind() != io::ErrorKind::NotFound => Err(failed(&draft.folder, &err)),
            _ => Ok(()),
        }
    }

    fn make_directory(&self, location: &str) -> Result<(), Error> {
        let at = self.changeable(location)?;
        Self::folder_made(&at, &at.parts, location).map(|_| ())
    }

    fn delete(&self, location: &str) -> Result<bool, Error> {
        let at = self.changeable(location)?;
        let (above, name) = at
            .split()
            .ok_or_else(|| Error::of_kind(ErrorKind::BadRequest, format!("{location}: a storage is not deleted")))?;
        let Some(folder) = Self::folder(&at, above, location)? else {
            return Ok(false);
        };
        let removed = match folder
            .meta(name)
            .map_err(|err| failed(location, &err))?
            .map(|meta| meta.kind)
        {
            None | Some(Kind::Other) => return Ok(false),
            Some(Kind::Folder) => folder.remove_folder(name),
            Some(Kind::File) => folder.remove_file(name),
        };
        match removed {
            Ok(()) => {
                folder.sync();
                Ok(true)
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(err) => Err(failed(location, &err)),
        }
    }

    /// With what this storage does not show in it: hidden files, and links themselves, never what they lead to.
    fn delete_tree(&self, location: &str) -> Result<bool, Error> {
        let at = self.changeable(location)?;
        if Self::meta(&at, location)?.is_some_and(|meta| meta.kind == Kind::Folder) && !at.parts.is_empty() {
            if let Some(folder) = Self::folder(&at, &at.parts, location)? {
                folder.clear(CLEAR_DEPTH).map_err(|err| failed(location, &err))?;
            }
        }
        self.delete(location)
    }

    fn rename(&self, location: &str, new_location: &str) -> Result<(), Error> {
        let from = self.changeable(location)?;
        let to = self.changeable(new_location)?;
        if from.root.name != to.root.name {
            return Err(Error::of_kind(
                ErrorKind::BadRequest,
                format!("a file is not moved from one storage to another: {location} to {new_location}"),
            ));
        }
        if from.parts == to.parts {
            return Ok(());
        }
        if to.parts.starts_with(&from.parts) {
            return Err(Error::of_kind(
                ErrorKind::BadRequest,
                format!("cannot move {location} into itself"),
            ));
        }
        let ((above, name), (new_above, new_name)) = match (from.split(), to.split()) {
            (Some(from), Some(to)) => (from, to),
            _ => {
                return Err(Error::of_kind(
                    ErrorKind::BadRequest,
                    format!("{location}: a storage is not moved"),
                ))
            }
        };
        let folder = Self::folder(&from, above, location)?.ok_or_else(|| missing(location))?;
        if folder
            .meta(name)
            .map_err(|err| failed(location, &err))?
            .is_none_or(|meta| meta.kind == Kind::Other)
        {
            return Err(missing(location));
        }
        let new_folder = Self::folder_made(&to, new_above, new_location)?;
        folder
            .rename(name, &new_folder, new_name, Existing::Refuse)
            .map_err(|err| failed(new_location, &err))?;
        folder.sync();
        new_folder.sync();
        Ok(())
    }

    fn content_address(&self, location: &str, version_name: Option<&str>) -> Result<Option<ContentAddress>, Error> {
        let at = self.located(location)?;
        // no version but the one that is there
        if version_name.is_some() {
            return Ok(None);
        }
        Ok(Self::meta(&at, location)?
            .filter(|meta| meta.kind == Kind::File)
            .map(|meta| ContentAddress {
                kind: ContentKind::FileTime,
                id: id_of(&meta),
                size: meta.len,
                tag: tag_of(&meta),
            }))
    }

    fn walk_changes(&self, location: &str, request: &WalkRequest) -> Result<WalkPage, Error> {
        let at = self.located(location)?;
        if at.hidden {
            return Self::open_root(&at).and_then(|_| Err(missing(location)));
        }
        let (_, mark) = DiskTree::top(&at, location)?.ok_or_else(|| missing(location))?;
        // a cursor has the mark of the folder it is of before its place
        let mut request = request.clone();
        if let Some(after) = &request.after {
            let (began, place) = after
                .split_once(':')
                .ok_or_else(|| Error::of_kind(ErrorKind::BadRequest, format!("no walk goes on after {after:?}")))?;
            if began != mark {
                return Err(another(&at.root.name));
            }
            request.after = Some(place.to_string());
        }
        let mut tree = DiskTree { at, location, mark };
        let mut page = walk::walk_tree(&mut tree, &request)?;
        page.after = page.after.map(|place| format!("{}:{place}", tree.mark));
        Ok(page)
    }

    fn unlisted(&self, location: &str, most: usize) -> Result<Vec<(String, &'static str)>, Error> {
        let at = self.located(location)?;
        if at.hidden {
            return Self::open_root(&at).map(|_| Vec::new());
        }
        let Some(folder) = Self::folder(&at, &at.parts, location)? else {
            return Err(missing(location));
        };
        let mut found = Vec::new();
        folder
            .names(|name| {
                let why = if name.kind == Kind::Other {
                    "a link or a special file"
                } else if is_draft(&name.text) {
                    return true;
                } else if name.text.starts_with('.') {
                    "a hidden name"
                } else if !name.whole {
                    "a name that is not UTF-8"
                } else {
                    return true;
                };
                found.push((name.text, why));
                found.len() < most
            })
            .map_err(|err| failed(location, &err))?;
        Ok(found)
    }

    fn child_changes(&self, location: &str) -> Result<Vec<(String, ResourceChangeInfo)>, Error> {
        let mut found = Vec::new();
        self.entries(location, |folder, name| match folder.meta(&name.text) {
            Ok(meta) => found.extend(meta.as_ref().and_then(change_of).map(|change| (name.text, change))),
            Err(err) => tracing::error!("{}: {err}", join(location, &name.text)),
        })?;
        Ok(found)
    }

    fn tree_size(&self, location: &str, walk: &mut SizeWalk) -> Result<u64, Error> {
        self.total(location, walk, |meta| meta.len)
    }

    fn tree_file_count(&self, location: &str, walk: &mut SizeWalk) -> Result<u64, Error> {
        self.total(location, walk, |_| 1)
    }

    fn storage_status(&self, location: &str) -> StorageStatus {
        let found = self.located(location);
        StorageStatus {
            read_only: found.as_ref().map_or(true, |at| at.root.read_only),
            unavailable: found
                .and_then(|at| Self::open_root(&at))
                .err()
                .map(|err| err.message().to_string()),
        }
    }

    fn storage_read_only(&self, location: &str) -> bool {
        self.located(location).map_or(true, |at| at.root.read_only)
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
