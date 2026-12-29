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

//! Version notes, change sets, and the last change of a path, over every storage of the facade. Guide:
//! `docs/data/Revision-Management.md` ("Version notes", "Change sets", "Last changes and the git path index").
//!
//! - A **version note** is written with a version: `write_bytes_noted`. On `git://` it is the commit message, on
//!   `dbresource://` the file's `versionNote`; other storage keeps none.
//! - A **change set** is several writes, deletes, moves and new directories under one root with one message,
//!   [`ResourceFacade::apply_change_set`]: one commit on a `git://` root, the plain changes in order elsewhere (on
//!   `dbresource://` in the caller's transaction). A delete of a directory takes everything under it. A change that
//!   fails is reported and the rest still apply.
//! - The **last change** of a path is the version that last changed it (on `git://` from the path index, so a file's
//!   date and user are its own commit's, not the branch head's), with its size.
//! - A **version author** names who wrote a version and when, for a version copied from elsewhere (a wiki page moved
//!   into other storage with its history replayed): [`with_version_author`] around the writes. On `git://` it is the
//!   commit's author (name, email and date; the committer stays the current user, now) and its `Moqui-User-Id`; on
//!   `dbresource://` the history row's `userId` and `versionDate`.

use std::sync::Arc;

use moqui_lib::object::Value;
use moqui_lib::resource::SizeWalk;

use super::{join_location, scheme_of, strip_hash, DbSnap, Error, ResourceChangeInfo, ResourceFacade, ResourceVersion};
use crate::context::{ErrorKind, ResourceEntry, ResourceStat};
use crate::entity::EntityFacade;
use crate::native::ResourceProvider;
use crate::resource::source::ByteSource;
use crate::resource::walk::{self, FolderRead, WalkPage, WalkProblem, WalkRequest, WalkSource, WalkedFile};

/// Content of a change that is read as it is written.
#[derive(Clone)]
pub struct ChangeSource(pub Arc<dyn ByteSource>);

impl std::fmt::Debug for ChangeSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} bytes", self.0.len())
    }
}

impl PartialEq for ChangeSource {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for ChangeSource {}

/// One change of a change set. Paths are relative to the change set's root, `/`-separated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResourceChange {
    /// Create or replace a file; missing directories are made.
    Write { path: String, bytes: Vec<u8> },
    /// [`Self::Write`] of content that is never all in memory. `is_new`: nothing was there
    /// ([`ResourceProvider::write_source`]).
    WriteFrom {
        path: String,
        content: ChangeSource,
        is_new: bool,
    },
    /// Delete a file, or a directory with everything under it. Nothing there is not an error.
    Delete { path: String },
    /// Move a file or directory; the target must not exist.
    Move { from: String, to: String },
    /// Make a directory and its missing parents.
    MakeDirectory { path: String },
}

impl ResourceChange {
    /// The path the change is reported under: the target of a move.
    pub fn path(&self) -> &str {
        match self {
            Self::Write { path, .. }
            | Self::WriteFrom { path, .. }
            | Self::Delete { path }
            | Self::MakeDirectory { path } => path,
            Self::Move { to, .. } => to,
        }
    }

    /// The change with its paths trimmed of `/`, or why a path is not one: empty, or with a `.` or `..` segment.
    pub(crate) fn normalized(&self) -> Result<Self, String> {
        let clean = |path: &str| -> Result<String, String> {
            let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
            if parts.is_empty() {
                return Err("the path is empty".to_string());
            }
            if parts
                .iter()
                .any(|part| *part == "." || *part == ".." || part.contains('\\'))
            {
                return Err(format!("bad path {path}"));
            }
            Ok(parts.join("/"))
        };
        Ok(match self {
            Self::Write { path, bytes } => Self::Write {
                path: clean(path)?,
                bytes: bytes.clone(),
            },
            Self::WriteFrom { path, content, is_new } => Self::WriteFrom {
                path: clean(path)?,
                content: content.clone(),
                is_new: *is_new,
            },
            Self::Delete { path } => Self::Delete { path: clean(path)? },
            Self::MakeDirectory { path } => Self::MakeDirectory { path: clean(path)? },
            Self::Move { from, to } => {
                let (from, to) = (clean(from)?, clean(to)?);
                if to == from || to.starts_with(&format!("{from}/")) {
                    return Err(format!("cannot move {from} into itself"));
                }
                Self::Move { from, to }
            }
        })
    }
}

/// What a change set did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChangeSetOutcome {
    /// The version made for the whole set: the commit id on `git://`; `None` elsewhere or when nothing changed.
    pub version_name: Option<String>,
    /// The paths of the changes that applied, in order.
    pub applied: Vec<String>,
    /// `(path, error)` for each change that did not apply.
    pub failures: Vec<(String, String)>,
}

/// One entry of a change log: a version, and the paths it changed under the location asked about (relative to it;
/// empty for a file's own version).
#[derive(Clone, Debug, PartialEq)]
pub struct ChangeLogEntry {
    pub version: ResourceVersion,
    pub paths: Vec<String>,
}

/// The operations a change set applied one at a time needs.
pub(crate) trait ChangeTarget {
    fn stat(&self, location: &str) -> Result<Option<ResourceStat>, Error>;
    fn list(&self, location: &str) -> Result<Vec<ResourceEntry>, Error>;
    fn write_noted(&self, location: &str, bytes: &[u8], note: Option<&str>) -> Result<(), Error>;
    fn write_source(
        &self,
        location: &str,
        source: Arc<dyn ByteSource>,
        note: Option<&str>,
        is_new: bool,
    ) -> Result<(), Error>;
    fn delete(&self, location: &str) -> Result<bool, Error>;
    /// Delete a file, or a directory after everything under it.
    fn delete_tree(&self, location: &str) -> Result<bool, Error> {
        delete_recursive(self, location, 0)
    }
    fn make_directory(&self, location: &str) -> Result<(), Error>;
    fn rename(&self, location: &str, new_location: &str) -> Result<(), Error>;
}

struct ProviderTarget<'a, P: ?Sized>(&'a P);

impl<P: ResourceProvider + ?Sized> ChangeTarget for ProviderTarget<'_, P> {
    fn stat(&self, location: &str) -> Result<Option<ResourceStat>, Error> {
        self.0.stat(location)
    }
    fn list(&self, location: &str) -> Result<Vec<ResourceEntry>, Error> {
        self.0.list(location)
    }
    fn write_noted(&self, location: &str, bytes: &[u8], note: Option<&str>) -> Result<(), Error> {
        self.0.write_bytes_noted(location, bytes, note)
    }
    fn write_source(
        &self,
        location: &str,
        source: Arc<dyn ByteSource>,
        note: Option<&str>,
        is_new: bool,
    ) -> Result<(), Error> {
        self.0.write_source(location, source, note, is_new)
    }
    fn delete(&self, location: &str) -> Result<bool, Error> {
        self.0.delete(location)
    }
    fn delete_tree(&self, location: &str) -> Result<bool, Error> {
        self.0.delete_tree(location)
    }
    fn make_directory(&self, location: &str) -> Result<(), Error> {
        self.0.make_directory(location)
    }
    fn rename(&self, location: &str, new_location: &str) -> Result<(), Error> {
        self.0.rename(location, new_location)
    }
}

struct FacadeTarget<'a>(&'a ResourceFacade);

impl ChangeTarget for FacadeTarget<'_> {
    fn stat(&self, location: &str) -> Result<Option<ResourceStat>, Error> {
        self.0.stat(location)
    }
    fn list(&self, location: &str) -> Result<Vec<ResourceEntry>, Error> {
        self.0.list(location)
    }
    fn write_noted(&self, location: &str, bytes: &[u8], note: Option<&str>) -> Result<(), Error> {
        self.0.write_bytes_noted(location, bytes, note)
    }
    fn write_source(
        &self,
        location: &str,
        source: Arc<dyn ByteSource>,
        note: Option<&str>,
        is_new: bool,
    ) -> Result<(), Error> {
        self.0.write_source(location, source, note, is_new)
    }
    fn delete(&self, location: &str) -> Result<bool, Error> {
        if scheme_of(location) == "dbresource" {
            return Ok(self
                .0
                .db_facade()?
                .delete_db_resource_tree(location)
                .map_err(Error::from)?
                > 0);
        }
        self.0.delete(location)
    }
    fn make_directory(&self, location: &str) -> Result<(), Error> {
        self.0.make_directory(location)
    }
    fn rename(&self, location: &str, new_location: &str) -> Result<(), Error> {
        self.0.rename(location, new_location)
    }
}

/// Delete a file, or a directory after everything under it.
fn delete_recursive<T: ChangeTarget + ?Sized>(target: &T, location: &str, depth: usize) -> Result<bool, Error> {
    let Some(stat) = target.stat(location)? else {
        return Ok(false);
    };
    if !stat.is_file {
        if depth > 64 {
            return Err(Error::new(format!("directory tree too deep: {location}")));
        }
        for entry in target.list(location)? {
            delete_recursive(target, &entry.location, depth + 1)?;
        }
    }
    target.delete(location)
}

/// [`ResourceProvider::delete_tree`] of a storage that deletes a file or an empty directory at a time.
pub(crate) fn delete_provider_tree<P: ResourceProvider + ?Sized>(provider: &P, location: &str) -> Result<bool, Error> {
    delete_recursive(&ProviderTarget(provider), location, 0)
}

/// Apply `changes` under `root` one at a time, in order: what a storage without change sets of its own does. A change
/// that fails is logged and reported, and the others still apply.
pub(crate) fn apply_changes_each<P: ResourceProvider + ?Sized>(
    provider: &P,
    root: &str,
    changes: &[ResourceChange],
    message: Option<&str>,
) -> ChangeSetOutcome {
    apply_each(&ProviderTarget(provider), root, changes, message)
}

fn apply_each(
    target: &dyn ChangeTarget,
    root: &str,
    changes: &[ResourceChange],
    message: Option<&str>,
) -> ChangeSetOutcome {
    let mut outcome = ChangeSetOutcome::default();
    for change in changes {
        let applied = match change {
            ResourceChange::Write { path, bytes } => target.write_noted(&join_location(root, path), bytes, message),
            ResourceChange::WriteFrom { path, content, is_new } => {
                target.write_source(&join_location(root, path), Arc::clone(&content.0), message, *is_new)
            }
            ResourceChange::Delete { path } => target.delete_tree(&join_location(root, path)).map(|_| ()),
            ResourceChange::MakeDirectory { path } => target.make_directory(&join_location(root, path)),
            ResourceChange::Move { from, to } => {
                let (from_location, to_location) = (join_location(root, from), join_location(root, to));
                match (target.stat(&from_location), target.stat(&to_location)) {
                    (Ok(None), _) => Err(Error::new(format!("resource not found: {from_location}"))),
                    (_, Ok(Some(_))) => Err(Error::new(format!("already exists: {to_location}"))),
                    (Err(err), _) | (_, Err(err)) => Err(err),
                    (Ok(Some(_)), Ok(None)) => target.rename(&from_location, &to_location),
                }
            }
        };
        match applied {
            Ok(()) => outcome.applied.push(change.path().to_string()),
            Err(err) => {
                tracing::error!(root, path = change.path(), "change set change failed: {err}");
                outcome
                    .failures
                    .push((change.path().to_string(), err.message().to_string()));
            }
        }
    }
    outcome
}

/// Whether a path `change` writes or takes away holds a `#` ([`super::refuse_cut_write`]).
fn has_hash(change: &ResourceChange) -> bool {
    match change {
        ResourceChange::Move { from, to } => from.contains('#') || to.contains('#'),
        other => other.path().contains('#'),
    }
}

/// Why `change` under `root` is refused to a command over a mesh: a location it writes, makes, deletes or moves (either
/// end) that the mark refuses ([`super::refuse_cut_write`]: by name, and on the server's disk by path).
fn mesh_refused(root: &str, change: &ResourceChange) -> Option<String> {
    crate::service::mesh_admin::mesh_origin()?;
    let paths: Vec<&str> = match change {
        ResourceChange::Move { from, to } => vec![from, to],
        ResourceChange::Write { path, .. }
        | ResourceChange::WriteFrom { path, .. }
        | ResourceChange::Delete { path }
        | ResourceChange::MakeDirectory { path } => {
            vec![path]
        }
    };
    paths
        .into_iter()
        .find_map(|path| super::refuse_cut_write(&join_location(root, path)).err())
        .map(|error| error.to_string())
}

/// Why `change` under `root` is refused: a WebDAV lock another user holds on what it writes, or for a delete or a
/// move on anything under what it takes away.
fn locked(facade: &ResourceFacade, root: &str, change: &ResourceChange) -> Option<String> {
    let check = |path: &str, tree: bool| {
        facade
            .check_lock(&join_location(root, path), tree)
            .map_err(|err| err.message().to_string())
    };
    match change {
        ResourceChange::Write { path, .. }
        | ResourceChange::WriteFrom { path, .. }
        | ResourceChange::MakeDirectory { path } => check(path, false),
        ResourceChange::Delete { path } => check(path, true),
        ResourceChange::Move { from, to } => check(from, true).and_then(|()| check(to, false)),
    }
    .err()
}

/// The last change of a location from its stat, and its current version when the storage keeps versions.
pub(crate) fn last_change_by_stat<P: ResourceProvider + ?Sized>(
    provider: &P,
    location: &str,
) -> Result<Option<ResourceChangeInfo>, Error> {
    let Some(stat) = provider.stat(location)? else {
        return Ok(None);
    };
    let version = if stat.is_file && provider.supports_version(location) {
        provider.current_version(location)?
    } else {
        None
    };
    Ok(Some(info_of(&stat, version.as_ref())))
}

fn info_of(stat: &ResourceStat, version: Option<&ResourceVersion>) -> ResourceChangeInfo {
    ResourceChangeInfo {
        is_file: stat.is_file,
        size: stat.is_file.then_some(stat.size),
        version_name: version.map(|version| version.version_name.clone()),
        date: version
            .and_then(|version| millis_of(&version.version_date))
            .or(stat.last_modified),
        user_id: version.and_then(|version| version.user_id.clone()),
        note: version.and_then(|version| version.note.clone()),
    }
}

/// A version date as milliseconds since the epoch.
pub fn millis_of(value: &Value) -> Option<i64> {
    match moqui_lib::object::basic_convert(value, "Timestamp").value {
        Value::Timestamp(stamp) => Some(stamp.as_millisecond()),
        _ => None,
    }
}

/// The sum of what `of` takes from each file under a location, by walking it as far as `walk` lets.
pub(crate) fn tree_total_by_walk<P: ResourceProvider + ?Sized>(
    provider: &P,
    location: &str,
    walk: &mut SizeWalk,
    of: impl Fn(&ResourceStat) -> u64,
) -> Result<u64, Error> {
    let mut total = 0u64;
    let mut pending = vec![(location.to_string(), 0usize)];
    while let Some((location, depth)) = pending.pop() {
        walk.count()?;
        let Some(stat) = provider.stat(&location)? else {
            continue;
        };
        if stat.is_file {
            total = total.saturating_add(of(&stat));
        } else if depth <= 64 {
            pending.extend(
                provider
                    .list(&location)?
                    .into_iter()
                    .map(|entry| (entry.location, depth + 1)),
            );
        }
    }
    Ok(total)
}

/// The size of a `dbresource://` reference: of its bytes when they were read, else its `fileSize` (else its data
/// length) read now.
pub(super) fn db_file_size(location: &str, snap: &DbSnap) -> Option<u64> {
    if !snap.exists || !snap.is_file {
        return None;
    }
    if let Some(Ok(bytes)) = snap.bytes.get() {
        return u64::try_from(bytes.len()).ok();
    }
    snap.facade
        .as_ref()?
        .stat_db_resource(location)
        .ok()
        .flatten()
        .map(|stat| stat.size)
}

impl ResourceFacade {
    /// Write bytes with a note for the version they make (the commit message on `git://`, `versionNote` on
    /// `dbresource://`). Storage that keeps no versions writes the bytes and drops the note.
    pub fn write_bytes_noted(&self, location: &str, bytes: &[u8], note: Option<&str>) -> Result<(), Error> {
        let note = note.map(str::trim).filter(|note| !note.is_empty());
        super::refuse_cut_write(location)?;
        let _resource_rows =
            crate::service::mesh_admin::FrameworkWrites::enter(crate::service::mesh_admin::RESOURCE_ENTITIES);
        self.check_lock(location, false)?;
        if let Some(provider) = self.provider(location)? {
            return provider.write_bytes_noted(location, bytes, note);
        }
        if scheme_of(location) == "dbresource" {
            return self
                .db_facade()?
                .write_db_resource_noted(location, bytes, note)
                .map_err(Error::from);
        }
        self.write_bytes(location, bytes)
    }

    /// Write what `source` has at a location, with a note for the version it makes: read a window at a time, or taken as the
    /// storage has it already ([`ResourceProvider::write_source`]).
    pub fn write_source(
        &self,
        location: &str,
        source: Arc<dyn ByteSource>,
        note: Option<&str>,
        is_new: bool,
    ) -> Result<(), Error> {
        crate::entity::fence::check_effect(crate::entity::fence::Effect::Resource, location)?;
        let note = note.map(str::trim).filter(|note| !note.is_empty());
        super::refuse_cut_write(location)?;
        let _resource_rows =
            crate::service::mesh_admin::FrameworkWrites::enter(crate::service::mesh_admin::RESOURCE_ENTITIES);
        self.check_lock(location, false)?;
        if let Some(provider) = self.provider(location)? {
            return provider.write_source(location, source, note, is_new);
        }
        if scheme_of(location) == "dbresource" {
            return self
                .db_facade()?
                .write_db_resource_source(location, source, note)
                .map_err(Error::from);
        }
        let size = source.len();
        self.write_from(
            location,
            &mut crate::resource::source::SourceReader::new(source),
            Some(size),
        )
    }

    /// The storage that may keep the draft of a file that arrives in parts, for the folder at a location; none where the
    /// database keeps the parts.
    pub(crate) fn draft_provider(&self, folder: &str) -> Result<Option<Arc<dyn ResourceProvider>>, Error> {
        self.provider(folder)
    }

    /// Apply a change set under the directory `root`: one commit with `message` on a `git://` root, else each change in
    /// order (with `message` as each written file's version note on `dbresource://`). Paths are relative to the root;
    /// one that is empty or has a `.` or `..` segment is refused as a failure. A change that fails is reported in the
    /// outcome and the others still apply.
    pub fn apply_change_set(
        &self,
        root: &str,
        changes: &[ResourceChange],
        message: Option<&str>,
    ) -> Result<ChangeSetOutcome, Error> {
        super::refuse_cut_write(root)?;
        let _resource_rows =
            crate::service::mesh_admin::FrameworkWrites::enter(crate::service::mesh_admin::RESOURCE_ENTITIES);
        let root = root.trim_end_matches('/');
        let message = message.map(str::trim).filter(|message| !message.is_empty());
        let mut refused = Vec::new();
        let mut valid = Vec::with_capacity(changes.len());
        for change in changes {
            match change.normalized() {
                // a path with a '#' is refused: a read would stop at it (`refuse_cut_write`)
                Ok(change) if has_hash(&change) => refused.push((
                    change.path().to_string(),
                    format!("a resource is not written at a path with '#' in it: {}", change.path()),
                )),
                // under the mark of a command over a mesh each change's own locations are checked, both ends of a
                // move, not the root alone (plans/archive/Chat-Mesh.md §4.6); then a change of a location another user
                // holds a WebDAV lock on is refused, and only that change
                Ok(change) => match mesh_refused(root, &change).or_else(|| locked(self, root, &change)) {
                    Some(reason) => refused.push((change.path().to_string(), reason)),
                    None => valid.push(change),
                },
                Err(reason) => refused.push((change.path().to_string(), reason)),
            }
        }
        let mut outcome = if valid.is_empty() {
            ChangeSetOutcome::default()
        } else if let Some(provider) = self.provider(root)? {
            provider.apply_changes(root, &valid, message)?
        } else {
            apply_each(&FacadeTarget(self), root, &valid, message)
        };
        for change in &valid {
            let taken = match change {
                ResourceChange::Delete { path } | ResourceChange::Move { from: path, .. } => path,
                _ => continue,
            };
            if !outcome.failures.iter().any(|(path, _)| path == change.path()) {
                self.release_locks(&join_location(root, taken));
            }
        }
        outcome.failures.extend(refused);
        Ok(outcome)
    }

    /// The last change of a file or directory, or `None` when nothing is there: on `git://` the commit that last
    /// changed it (a directory: anything under it), on `dbresource://` a file's current version, elsewhere the stat.
    pub fn last_change(&self, location: &str) -> Result<Option<ResourceChangeInfo>, Error> {
        let location = strip_hash(location);
        if let Some(provider) = self.provider(location)? {
            return provider.last_change(location);
        }
        if scheme_of(location) == "dbresource" {
            return self.db_facade()?.db_resource_last_change(location).map_err(Error::from);
        }
        Ok(self.stat(location)?.map(|stat| info_of(&stat, None)))
    }

    /// [`Self::last_change`] of each entry of a directory, by name, in name order.
    pub fn child_changes(&self, location: &str) -> Result<Vec<(String, ResourceChangeInfo)>, Error> {
        let location = strip_hash(location);
        let mut found = if let Some(provider) = self.provider(location)? {
            provider.child_changes(location)?
        } else if scheme_of(location) == "dbresource" {
            self.db_facade()?
                .db_resource_child_changes(location)
                .map_err(Error::from)?
        } else {
            let mut found = Vec::new();
            for entry in self.list(location)? {
                if let Some(stat) = self.stat(&entry.location)? {
                    found.push((entry.name, info_of(&stat, None)));
                }
            }
            found
        };
        found.sort_by(|left, right| left.0.cmp(&right.0));
        Ok(found)
    }

    /// A page of the files under a location, each with its size, date, version and tag, in the order and by the cursor of
    /// [`crate::resource::walk`]: of the whole tree, or on `git://` of what changed since a version. Files and folders whose
    /// names start with a dot, links and submodules are left out. Storage of `dbresource://`, `git://` and `disk://`.
    ///
    /// # Errors
    ///
    /// When no folder is at the location, when its storage is not available here ([`ErrorKind::Unavailable`]), and for
    /// other storage. What is refused in the middle of the walk is in [`WalkPage::problems`].
    pub fn walk_changes(&self, location: &str, request: &WalkRequest) -> Result<WalkPage, Error> {
        let location = strip_hash(location).trim_end_matches('/');
        if let Some(provider) = self.provider(location)? {
            return provider.walk_changes(location, request);
        }
        if scheme_of(location) != "dbresource" {
            return Err(not_walked(location));
        }
        // the slashes of the root are its own
        let location = if location == "dbresource:" {
            "dbresource://"
        } else {
            location
        };
        let mut rows = DbRows {
            entity: self.db_facade()?,
            location,
        };
        walk::walk_tree(&mut rows, request)
    }

    /// What [`Self::list`] leaves out of a directory, each with why, at most `most`: on `disk://` what is hidden, a link, a
    /// special file or has a name that is not UTF-8. None on other storage, which lists all it has.
    ///
    /// # Errors
    ///
    /// When the directory cannot be read.
    pub fn unlisted(&self, location: &str, most: usize) -> Result<Vec<(String, &'static str)>, Error> {
        let location = strip_hash(location);
        match self.provider(location)? {
            Some(provider) => provider.unlisted(location, most),
            None => Ok(Vec::new()),
        }
    }

    /// The versions under a location, newest first, at most `limit`: on `git://` every commit that changed the file
    /// or anything under the directory, with the paths it changed; on `dbresource://` a file's versions, or for a
    /// directory the versions of the files under it (the first 500 files) merged by date.
    pub fn change_log(&self, location: &str, limit: usize) -> Result<Vec<ChangeLogEntry>, Error> {
        let location = strip_hash(location).trim_end_matches('/');
        if let Some(provider) = self.provider(location)? {
            return provider.change_log(location, limit);
        }
        if scheme_of(location) != "dbresource" {
            return Ok(Vec::new());
        }
        let Some(stat) = self.stat(location)? else {
            return Ok(Vec::new());
        };
        if stat.is_file {
            return Ok(self
                .version_history(location)?
                .into_iter()
                .take(limit)
                .map(|version| ChangeLogEntry {
                    version,
                    paths: Vec::new(),
                })
                .collect());
        }
        let facade = self.db_facade()?;
        let mut entries = Vec::new();
        for path in facade.db_resource_files_under(location, 500).map_err(Error::from)? {
            let file = join_location(location, &path);
            for version in self.version_history(&file)?.into_iter().take(limit) {
                entries.push(ChangeLogEntry {
                    version,
                    paths: vec![path.clone()],
                });
            }
        }
        entries.sort_by_key(|entry| std::cmp::Reverse(millis_of(&entry.version.version_date).unwrap_or(0)));
        entries.truncate(limit);
        Ok(entries)
    }

    /// Write a file as it was in `version_name` back as its newest version, with a note (a restore never rewrites
    /// history). On `git://` the entry of that commit is put back in one commit, so a directory deleted in a later
    /// commit comes back with everything under it. The new version's name.
    pub fn restore_version(
        &self,
        location: &str,
        version_name: &str,
        note: Option<&str>,
    ) -> Result<Option<String>, Error> {
        super::refuse_cut_write(location)?;
        let _resource_rows =
            crate::service::mesh_admin::FrameworkWrites::enter(crate::service::mesh_admin::RESOURCE_ENTITIES);
        let location = strip_hash(location);
        let note = note.map(str::trim).filter(|note| !note.is_empty());
        self.check_lock(location, true)?;
        if let Some(provider) = self.provider(location)? {
            return provider.restore_version(location, version_name, note);
        }
        let bytes = self
            .read_version(location, version_name)?
            .ok_or_else(|| Error::new(format!("version {version_name} not found: {location}")))?;
        self.write_bytes_noted(location, &bytes, note)?;
        Ok(self.current_version(location)?.map(|version| version.version_name))
    }

    /// The bytes of every file under a location (a file: its size), for a quota: an error past
    /// [`SizeWalk::MAX_ENTRIES`] files and directories.
    pub fn tree_size(&self, location: &str) -> Result<u64, Error> {
        self.tree_size_within(location, &mut SizeWalk::default())
    }

    /// [`Self::tree_size`] as far as `walk` lets.
    pub fn tree_size_within(&self, location: &str, walk: &mut SizeWalk) -> Result<u64, Error> {
        let location = strip_hash(location);
        if let Some(provider) = self.provider(location)? {
            return provider.tree_size(location, walk);
        }
        if scheme_of(location) == "dbresource" {
            return self
                .db_facade()?
                .db_resource_tree_size(location, walk)
                .map_err(Error::from);
        }
        self.tree_total(location, walk, |stat| stat.size)
    }

    /// How many files are under a location (1 for a file), for a quota: an error past [`SizeWalk::MAX_ENTRIES`] files and
    /// directories. The placeholder that keeps an empty folder of a git drive counts as one.
    pub fn tree_file_count(&self, location: &str) -> Result<u64, Error> {
        let location = strip_hash(location);
        let walk = &mut SizeWalk::default();
        if let Some(provider) = self.provider(location)? {
            return provider.tree_file_count(location, walk);
        }
        if scheme_of(location) == "dbresource" {
            return self
                .db_facade()?
                .db_resource_file_count(location, walk)
                .map_err(Error::from);
        }
        self.tree_total(location, walk, |_| 1)
    }

    /// The sum of what `of` takes from each file under a location, by walking it as far as `walk` lets.
    fn tree_total(&self, location: &str, walk: &mut SizeWalk, of: impl Fn(&ResourceStat) -> u64) -> Result<u64, Error> {
        let mut total = 0u64;
        let mut pending = vec![(location.to_string(), 0usize)];
        while let Some((location, depth)) = pending.pop() {
            walk.count()?;
            let Some(stat) = self.stat(&location)? else {
                continue;
            };
            if stat.is_file {
                total = total.saturating_add(of(&stat));
            } else if depth <= 64 {
                pending.extend(
                    self.list(&location)?
                        .into_iter()
                        .map(|entry| (entry.location, depth + 1)),
                );
            }
        }
        Ok(total)
    }
}
/// The error of a location whose storage has no walk.
pub(crate) fn not_walked(location: &str) -> Error {
    Error::of_kind(
        ErrorKind::BadRequest,
        format!("the files of this storage are not walked: {location}"),
    )
}

/// A `dbresource://` directory to walk.
struct DbRows<'a> {
    entity: EntityFacade,
    location: &'a str,
}

impl DbRows<'_> {
    fn at(&self, folder: &str) -> String {
        format!("{}/{folder}", self.location.trim_end_matches('/'))
    }
}

impl WalkSource for DbRows<'_> {
    fn read_folder(&mut self, read: &mut FolderRead<'_>) -> Result<bool, Error> {
        let folder = self.at(read.path());
        Ok(self
            .entity
            .db_resource_names(&folder, &mut |name, is_file| read.name(name, is_file))?)
    }

    fn describe(
        &mut self,
        folder: &str,
        names: &[String],
        problems: &mut Vec<WalkProblem>,
    ) -> Result<Vec<WalkedFile>, Error> {
        let Some(files) = self.entity.db_resource_files_named(&self.at(folder), names)? else {
            problems.push(walk::gone(folder));
            return Ok(Vec::new());
        };
        Ok(files
            .into_iter()
            .map(|(name, change, tag)| WalkedFile {
                path: walk::below(folder, &name),
                size: change.size,
                date: change.date,
                version_name: change.version_name,
                tag: Some(tag),
                is_deleted: false,
            })
            .collect())
    }
}
