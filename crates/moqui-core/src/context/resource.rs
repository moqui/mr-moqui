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

//! `file`, `runtime`, `component`, `dbresource`, and `http` resources. Other schemes are named errors.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};

use moqui_lib::resource::{FileResource, Resource};

use super::Error;
use crate::entity::{DbResourceInfo, EntityFacade};
use crate::resource::textdiff::{self, TextDiff};

mod changes;
pub use crate::resource::version::version_author;
pub use crate::resource::version::{with_version_author, ResourceChangeInfo, ResourceVersion, VersionAuthor};
use changes::db_file_size;
pub use changes::millis_of;
pub(crate) use changes::{
    apply_changes_each, delete_provider_tree, last_change_by_stat, not_walked, tree_total_by_walk,
};

/// The largest file whose versions are compared ([`ResourceFacade::version_diff`]), as `get#TextDiff` has it.
const MAX_DIFF_BYTES: u64 = 2 * 1024 * 1024;
/// The refusal of a larger one; the drive and wiki services know it by its first words.
const TOO_LARGE_TO_COMPARE: &str = "Too large to compare: versions of a file are compared up to 2 MB";
pub use changes::{ChangeLogEntry, ChangeSetOutcome, ChangeSource, ResourceChange};

/// A resolved resource with its logical location.
///
/// A database resource is a snapshot. Directory children are names only; their bytes are not loaded.
#[derive(Clone, Debug)]
pub struct ResourceRef {
    location: String,
    stored: Stored,
}

#[derive(Clone, Debug)]
enum Stored {
    File(FileResource),
    Db(DbSnap),
    /// Fetched on first use, so `get` itself opens no connection.
    Http(HttpRef),
    Native(Arc<dyn crate::native::ResourceProvider>),
}

/// An `http` or `https` location. The first read or existence check does the GET, and its outcome is kept.
#[derive(Clone, Debug)]
struct HttpRef {
    url: String,
    /// Why the call is not made: sim mode, or a factory that only reads files.
    denied: Option<&'static str>,
    fetched: Arc<OnceLock<Result<String, String>>>,
}

impl HttpRef {
    fn fetch(&self) -> &Result<String, String> {
        self.fetched.get_or_init(|| http_get(&self.url, self.denied))
    }
}

/// GET through [`crate::outbound`]. Nothing is sent when it is `denied`, which says why.
fn http_get(url: &str, denied: Option<&str>) -> Result<String, String> {
    if let Some(why) = denied {
        return Err(format!(
            "HTTP GET {} denied because {why}",
            crate::outbound::redacted(url)
        ));
    }
    let request = crate::outbound::Request {
        method: crate::outbound::Method::Get,
        url: url.to_string(),
        headers: Vec::new(),
        body: None,
        timeout: None,
        // a location may be a record's text (a content location); on a production instance it reaches public addresses
        // only
        deny_internal: crate::web::is_production(),
    };
    match crate::outbound::send(request) {
        Ok(response) if (200..300).contains(&response.status) => Ok(response.body),
        Ok(response) => Err(format!("HTTP GET returned {}", response.status)),
        Err(err) => Err(err.message().to_string()),
    }
}

/// A `dbresource` node as found. A file's bytes and a directory's children are read when they are first asked for: a
/// reference made to ask whether a page is there reads neither.
#[derive(Clone)]
struct DbSnap {
    exists: bool,
    is_file: bool,
    bytes: Arc<OnceLock<Result<Vec<u8>, String>>>,
    facade: Option<EntityFacade>,
    children: Arc<OnceLock<Vec<DbSnapChild>>>,
}

impl std::fmt::Debug for DbSnap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DbSnap")
            .field("exists", &self.exists)
            .field("is_file", &self.is_file)
            .field("children", &self.children)
            .finish()
    }
}

impl DbSnap {
    /// A file under a directory read before, whose bytes are read when wanted.
    fn file(facade: Option<EntityFacade>, exists: bool) -> Self {
        Self {
            exists,
            is_file: exists,
            bytes: Arc::new(OnceLock::new()),
            facade,
            children: Arc::new(OnceLock::from(Vec::new())),
        }
    }

    /// The children of a directory, listed the first time they are asked for; a listing that fails is logged and empty,
    /// as a directory deleted since.
    fn children(&self, location: &str) -> &[DbSnapChild] {
        self.children.get_or_init(|| {
            let Some(facade) = self.facade.as_ref().filter(|_| self.exists && !self.is_file) else {
                return Vec::new();
            };
            match facade.db_resource_children(location) {
                Ok(children) => children
                    .into_iter()
                    .map(|child| DbSnapChild {
                        location: join_location(location, &child.name),
                        name: child.name,
                        is_file: child.is_file,
                    })
                    .collect(),
                Err(err) => {
                    tracing::warn!(error = %err, "Could not list {location}");
                    Vec::new()
                }
            }
        })
    }

    fn bytes(&self, location: &str) -> Result<Vec<u8>, Error> {
        self.bytes
            .get_or_init(|| {
                let Some(facade) = &self.facade else {
                    return Ok(Vec::new());
                };
                // a file of a listing deleted since is no file now
                facade
                    .read_db_resource_bytes(location)
                    .map_err(|err| err.message().to_string())?
                    .ok_or_else(|| format!("not a file: {location}"))
            })
            .clone()
            .map_err(Error::new)
    }
}

#[derive(Clone, Debug)]
struct DbSnapChild {
    location: String,
    name: String,
    is_file: bool,
}

impl ResourceRef {
    pub fn location(&self) -> &str {
        &self.location
    }

    /// True when the storage keeps versions of this file (`ResourceReference.supportsVersion`).
    pub fn supports_version(&self) -> bool {
        match &self.stored {
            Stored::Db(_) => true,
            Stored::Native(provider) => provider.supports_version(&self.location),
            Stored::File(_) | Stored::Http(_) => false,
        }
    }

    /// True for an `http` or `https` location: [`ResourceRef::exists`] and [`ResourceRef::is_file`] do a GET.
    pub fn is_remote(&self) -> bool {
        matches!(self.stored, Stored::Http(_))
    }

    pub fn exists(&self) -> bool {
        match &self.stored {
            Stored::Native(provider) => provider.stat(&self.location).ok().flatten().is_some(),
            Stored::File(file) => file.exists(),
            Stored::Db(snap) => snap.exists,
            Stored::Http(http) => http.fetch().is_ok(),
        }
    }

    /// [`Self::exists`], or the error when it cannot be told: a file that cannot be looked at, a store that did not
    /// answer, a request that failed, which [`Self::exists`] takes for not there.
    ///
    /// # Errors
    ///
    /// When the store cannot say whether the resource is there.
    pub fn try_exists(&self) -> Result<bool, Error> {
        match &self.stored {
            Stored::Native(provider) => provider.stat(&self.location).map(|stat| stat.is_some()),
            Stored::File(file) => {
                moqui_lib::resource::Resource::try_exists(file).map_err(|err| Error::new(err.to_string()))
            }
            Stored::Db(snap) => Ok(snap.exists),
            Stored::Http(http) => http
                .fetch()
                .as_ref()
                .map(|_| true)
                .map_err(|err| Error::new(err.clone())),
        }
    }

    pub fn is_file(&self) -> bool {
        match &self.stored {
            Stored::Native(provider) => provider
                .stat(&self.location)
                .ok()
                .flatten()
                .is_some_and(|stat| stat.is_file),
            Stored::File(file) => file.is_file(),
            Stored::Db(snap) => snap.exists && snap.is_file,
            Stored::Http(http) => http.fetch().is_ok(),
        }
    }

    pub fn is_directory(&self) -> bool {
        match &self.stored {
            Stored::Native(provider) => provider
                .stat(&self.location)
                .ok()
                .flatten()
                .is_some_and(|stat| !stat.is_file),
            Stored::File(file) => file.is_directory(),
            Stored::Db(snap) => snap.exists && !snap.is_file,
            Stored::Http(_) => false,
        }
    }

    /// Milliseconds since the epoch for a file resource. Other kinds have none, so a cache over them
    /// does not invalidate on change.
    pub fn last_modified(&self) -> Option<i64> {
        match &self.stored {
            Stored::Native(provider) => provider
                .stat(&self.location)
                .ok()
                .flatten()
                .and_then(|stat| stat.last_modified),
            Stored::File(file) => file.last_modified().ok(),
            Stored::Db(_) | Stored::Http(_) => None,
        }
    }

    pub fn read_text(&self) -> Result<String, Error> {
        match &self.stored {
            Stored::Native(provider) => String::from_utf8(provider.read_bytes(&self.location)?)
                .map_err(|_| Error::new(format!("resource is not utf-8: {}", self.location))),
            Stored::File(file) => file.read_text().map_err(Error::from),
            Stored::Http(http) => http
                .fetch()
                .clone()
                .map_err(|message| Error::new(format!("{message}: {}", self.location))),
            Stored::Db(snap) => {
                if !snap.exists || !snap.is_file {
                    return Err(Error::new(format!("not a file: {}", self.location)));
                }
                String::from_utf8(snap.bytes(&self.location)?)
                    .map_err(|_| Error::new(format!("dbresource is not utf-8: {}", self.location)))
            }
        }
    }

    /// The bytes of the file, whatever they hold.
    pub fn read_bytes(&self) -> Result<Vec<u8>, Error> {
        match &self.stored {
            Stored::Native(provider) => provider.read_bytes(&self.location),
            Stored::File(file) => file.read_bytes().map_err(Error::from),
            Stored::Http(http) => http
                .fetch()
                .clone()
                .map(String::into_bytes)
                .map_err(|message| Error::new(format!("{message}: {}", self.location))),
            Stored::Db(snap) => {
                if !snap.exists || !snap.is_file {
                    return Err(Error::new(format!("not a file: {}", self.location)));
                }
                snap.bytes(&self.location)
            }
        }
    }

    /// The size in bytes of a file resource: a file, a provider's file, or a `dbresource://` file (its
    /// `DbResourceFile.fileSize`, else the length of its data). A directory, a missing file and an `http` resource have
    /// none.
    pub fn size(&self) -> Option<u64> {
        match &self.stored {
            Stored::Native(provider) => provider.stat(&self.location).ok().flatten().map(|stat| stat.size),
            Stored::File(file) => file.size().ok(),
            Stored::Db(snap) => db_file_size(&self.location, snap),
            Stored::Http(_) => None,
        }
    }

    /// The path of a file resource, for a check that it stays inside its directory.
    pub fn file_path(&self) -> Option<&std::path::Path> {
        match &self.stored {
            Stored::File(file) => Some(file.path()),
            Stored::Db(_) | Stored::Http(_) | Stored::Native(_) => None,
        }
    }

    pub fn children(&self) -> Result<Vec<Self>, Error> {
        match &self.stored {
            Stored::Native(provider) => Ok(provider
                .list(&self.location)?
                .into_iter()
                .filter(|entry| entry.is_file)
                .map(|entry| Self {
                    location: entry.location,
                    stored: Stored::Native(Arc::clone(provider)),
                })
                .collect()),
            Stored::File(file) => {
                let files = file.children().map_err(Error::from)?;
                Ok(files
                    .into_iter()
                    .map(|file| {
                        let name = file.file_name().to_string();
                        let location = join_location(&self.location, &name);
                        Self {
                            location,
                            stored: Stored::File(file),
                        }
                    })
                    .collect())
            }
            Stored::Http(_) => Ok(Vec::new()),
            Stored::Db(snap) => Ok(snap
                .children(&self.location)
                .iter()
                .filter(|child| child.is_file)
                .map(|child| Self {
                    location: child.location.clone(),
                    stored: Stored::Db(DbSnap::file(snap.facade.clone(), true)),
                })
                .collect()),
        }
    }

    pub fn find_child_file(&self, relative: &str) -> Self {
        match &self.stored {
            Stored::Native(provider) => Self {
                location: if relative.is_empty() {
                    self.location.clone()
                } else {
                    join_location(&self.location, relative)
                },
                stored: Stored::Native(Arc::clone(provider)),
            },
            Stored::File(file) => {
                let file = file.find_child_file(relative);
                let location = if relative.is_empty() {
                    self.location.clone()
                } else {
                    join_location(&self.location, relative)
                };
                Self {
                    location,
                    stored: Stored::File(file),
                }
            }
            Stored::Http(_) => self.clone(),
            Stored::Db(snap) => {
                if relative.is_empty() {
                    return self.clone();
                }
                if let Some(child) = snap
                    .children(&self.location)
                    .iter()
                    .find(|child| child.is_file && child.name == relative)
                {
                    return Self {
                        location: child.location.clone(),
                        stored: Stored::Db(DbSnap::file(snap.facade.clone(), true)),
                    };
                }
                Self {
                    location: join_location(&self.location, relative),
                    stored: Stored::Db(DbSnap::file(snap.facade.clone(), false)),
                }
            }
        }
    }
}

/// What [`ResourceFacade::stat`] reports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceStat {
    pub is_file: bool,
    pub size: u64,
    /// Milliseconds since the epoch, when the storage keeps one.
    pub last_modified: Option<i64>,
}

/// What the storage names a file's content by ([`ResourceFacade::content_address`]): what a reader records to stay on
/// that content (`plans/archive/Maps.md` §5), with `tag`, the strong validator the content has when it is opened, to pin it by
/// ([`crate::web::send_pinned_response`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContentAddress {
    pub kind: ContentKind,
    /// The SHA-256 of the bytes (hex) for an LFS object, a content blob or a digest; the git blob id for a git object;
    /// `<bytes>-<nanoseconds>`, and where the file system keeps one `-<mark>`, of a file of the server's disk.
    pub id: String,
    /// The size in bytes of the content (an LFS object's, not its pointer's).
    pub size: u64,
    /// The content's [`crate::resource::source::ByteSource::tag`] as [`ResourceFacade::open`] opens it (`sha256-<hex>`,
    /// `git-<blob id>`, `disk-<bytes>-<nanoseconds>-<mark>`): the checksum a pinned response compares with the content it sends.
    pub tag: String,
}

/// How a [`ContentAddress`] is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContentKind {
    /// A Git LFS object whose content the repository has, read by range from where the repository keeps it.
    GitLfs,
    /// A git object that is not in LFS (or an LFS pointer whose content the repository lacks, which reads as the
    /// pointer); a `db` repository's large object is read by range from its content blob, any other whole.
    GitObject,
    /// A content blob of a `dbresource://` file over the blob threshold, read by range.
    ContentBlob,
    /// Bytes kept in a row (a small `dbresource://` file or version), named by their SHA-256, read whole to work it
    /// out.
    Digest,
    /// A file in a folder of the server (`disk://`), named by its size, its modification time and the time its status
    /// changed, read by range.
    FileTime,
}

impl ContentKind {
    /// The name a script or a record keeps: `git-lfs`, `git-object`, `content-blob`, `digest`, `file-time`.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::GitLfs => "git-lfs",
            Self::GitObject => "git-object",
            Self::ContentBlob => "content-blob",
            Self::Digest => "digest",
            Self::FileTime => "file-time",
        }
    }
}

/// What [`ResourceFacade::storage_status`] says of the storage behind a location.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StorageStatus {
    /// It takes no change, by the conf of this server.
    pub read_only: bool,
    /// Why nothing of it can be reached from this server now, in words for a user; `None` when it can.
    pub unavailable: Option<String>,
}

/// A file opened by [`ResourceFacade::open`].
#[derive(Clone)]
pub struct Opened {
    pub stat: ResourceStat,
    pub source: Arc<dyn crate::resource::source::ByteSource>,
}

/// One entry of [`ResourceFacade::list`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceEntry {
    pub name: String,
    pub location: String,
    pub is_file: bool,
}

fn io_error(location: &str, err: &std::io::Error) -> Error {
    Error::new(format!("{location}: {err}"))
}

/// A file that [`ResourceFacade::write_whole`] writes before it is whole, removed when it is dropped (one that was renamed
/// is no longer there).
struct PartFile(PathBuf);

impl PartFile {
    /// A new file in `dir` with a name no other has: as the system makes a file when it `is_kept`, else of this user alone.
    fn create(dir: &Path, is_kept: bool) -> std::io::Result<(Self, std::fs::File)> {
        let path = dir.join(format!(".part-{}", moqui_lib::private_fs::random_suffix()?));
        let mut options = if is_kept {
            std::fs::OpenOptions::new()
        } else {
            moqui_lib::private_fs::file_options()
        };
        let file = options.write(true).create_new(true).open(&path)?;
        Ok((Self(path), file))
    }
}

impl Drop for PartFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The factory's entity facade as it is when it is asked for: the host installs it after boot.
#[derive(Clone)]
pub struct EntitySlot(Arc<RwLock<Option<EntityFacade>>>);

impl EntitySlot {
    #[must_use]
    pub fn get(&self) -> Option<EntityFacade> {
        moqui_lib::sync::read(&self.0).clone()
    }
}

pub struct ResourceFacade {
    runtime_dir: PathBuf,
    /// `component://` roots by component name; a component loaded on a running server is added
    /// (plans/archive/Component-Deploy.md).
    components: RwLock<HashMap<String, PathBuf>>,
    /// Shared with the factory. `None` until the host installs an entity facade.
    entity: Arc<RwLock<Option<EntityFacade>>>,
    providers: RwLock<HashMap<String, Arc<dyn crate::native::ResourceProvider>>>,
    /// A factory booted for its artifacts only ([`super::BootOptions::artifacts_only`]): the files it reads name the
    /// addresses, so an `http(s)` location is not fetched.
    artifacts_only: bool,
}

impl ResourceFacade {
    pub(super) fn new(
        runtime_dir: PathBuf,
        components: HashMap<String, PathBuf>,
        entity: Arc<RwLock<Option<EntityFacade>>>,
    ) -> Self {
        Self {
            runtime_dir,
            components: RwLock::new(components),
            entity,
            providers: RwLock::new(HashMap::new()),
            artifacts_only: false,
        }
    }

    pub(super) fn with_artifacts_only(mut self, artifacts_only: bool) -> Self {
        self.artifacts_only = artifacts_only;
        self
    }

    /// Whether the factory was booted for its artifacts only.
    pub(crate) fn artifacts_only(&self) -> bool {
        self.artifacts_only
    }

    /// Add or replace `component://` roots: a component loaded on a running server (plans/archive/Component-Deploy.md).
    pub(crate) fn register_components(&self, roots: impl IntoIterator<Item = (String, PathBuf)>) {
        moqui_lib::sync::write(&self.components).extend(roots);
    }

    /// The directories of the `component://` roots.
    pub(crate) fn component_dirs(&self) -> Vec<PathBuf> {
        moqui_lib::sync::read(&self.components).values().cloned().collect()
    }

    /// Drop the `component://` roots of `names`: a component whose load on a running server was rolled back.
    pub(crate) fn unregister_components(&self, names: &[String]) {
        if names.is_empty() {
            return;
        }
        let mut roots = moqui_lib::sync::write(&self.components);
        for name in names {
            roots.remove(name);
        }
    }

    /// The entity facade slot shared with the factory, for a provider that reads and writes through it (the `git`
    /// scheme of moqui-git).
    pub fn entity_slot(&self) -> EntitySlot {
        EntitySlot(Arc::clone(&self.entity))
    }

    /// The runtime directory, which `runtime://` locations resolve against.
    pub fn runtime_dir(&self) -> &Path {
        &self.runtime_dir
    }

    /// Serve the `scheme://` locations with `provider`. The built-in schemes cannot be replaced.
    pub fn install_provider(
        &self,
        scheme: &str,
        provider: Arc<dyn crate::native::ResourceProvider>,
    ) -> Result<(), Error> {
        if matches!(
            scheme,
            "file" | "runtime" | "component" | "classpath" | "dbresource" | "http" | "https"
        ) {
            return Err(Error::new(format!("cannot replace built-in resource scheme {scheme}")));
        }
        let mut providers = moqui_lib::sync::write(&self.providers);
        if providers.contains_key(scheme) {
            return Err(Error::new(format!("duplicate resource scheme {scheme}")));
        }
        providers.insert(scheme.to_string(), provider);
        Ok(())
    }

    /// True when a provider (a component's scheme, or `git`) serves `location`.
    pub fn has_provider(&self, location: &str) -> bool {
        moqui_lib::sync::read(&self.providers).contains_key(scheme_of(location))
    }

    /// Whether the storage behind `location` can be reached from this server, and whether it takes changes. What tells
    /// a `disk://` root that this server does not have, or whose folder is not mounted, from a file that is not there:
    /// everything else asked of such a location is an error of [`super::ErrorKind::Unavailable`]. It says nothing of the
    /// location's own file or folder. Other storage is always there and takes changes.
    ///
    /// # Errors
    ///
    /// When the storage is not open to the caller.
    pub fn storage_status(&self, location: &str) -> Result<StorageStatus, Error> {
        Ok(self
            .provider(location)?
            .map(|provider| provider.storage_status(location))
            .unwrap_or_default())
    }

    /// [`StorageStatus::read_only`] alone, from the conf: it does not wait on a disk that does not answer.
    ///
    /// # Errors
    ///
    /// When the storage is not open to the caller.
    pub fn storage_read_only(&self, location: &str) -> Result<bool, Error> {
        Ok(self
            .provider(location)?
            .is_some_and(|provider| provider.storage_read_only(location)))
    }

    /// The provider that serves `location`, for whatever is read or written there: each function of the facade asks here,
    /// so proposed code, which reads the files of components alone, gets nothing of what another storage keeps.
    fn provider(&self, location: &str) -> Result<Option<Arc<dyn crate::native::ResourceProvider>>, Error> {
        let provider = moqui_lib::sync::read(&self.providers).get(scheme_of(location)).cloned();
        if provider.is_some() && moqui_lib::proposal::current().is_some() {
            return Err(Error::new(format!("{location} is not open to proposed code")));
        }
        Ok(provider)
    }

    pub fn get(&self, location: &str) -> Result<ResourceRef, Error> {
        if location.is_empty() {
            return Err(Error::new("resource location is empty"));
        }
        let found = self.find(location)?;
        // proposed code reads the files of components alone
        if let Stored::File(file) = &found.stored {
            moqui_lib::proposal::check(file.path()).map_err(|err| Error::new(err.to_string()))?;
        }
        Ok(found)
    }

    fn find(&self, location: &str) -> Result<ResourceRef, Error> {
        if let Some(provider) = self.provider(location)? {
            // A `#version` suffix names a version (`getLocationText`), not part of the path.
            return Ok(ResourceRef {
                location: strip_hash(location).to_string(),
                stored: Stored::Native(provider),
            });
        }
        let scheme = scheme_of(location);
        match scheme {
            "content" => Err(Error::new(format!("content resource is not available: {location}"))),
            "http" | "https" => Ok(ResourceRef {
                location: location.to_string(),
                stored: Stored::Http(HttpRef {
                    url: strip_hash(location).to_string(),
                    denied: if self.artifacts_only {
                        Some("this factory only reads the files of a project")
                    } else {
                        self.installed()
                            .is_some_and(|facade| facade.sim_active())
                            .then_some("sim mode is active")
                    },
                    fetched: Arc::new(OnceLock::new()),
                }),
            }),
            "dbresource" => self.db_ref(strip_hash(location)),
            "file" => self.file_ref(location),
            "runtime" => self.runtime_ref(location),
            "component" => self.component_ref(location),
            // Compatibility alias for a path in the framework component (`service/`, `entity/`,
            // `data/`, `screen/`, `template/`). Seed email templates now use
            // `component://framework/screen/...`. Rows already loaded still say `classpath://screen/...`.
            "classpath" => Ok(ResourceRef {
                location: location.to_string(),
                stored: Stored::File(FileResource::new(
                    crate::context::locate(strip_hash(location))?.to_string_lossy(),
                )),
            }),
            other => Err(Error::new(format!(
                "scheme {other} is not supported for location {location}"
            ))),
        }
    }

    /// Write bytes to a file, creating its parent directories: a `dbresource://` row, or a file under the
    /// `file`, `runtime`, or `component` schemes.
    pub fn write_bytes(&self, location: &str, bytes: &[u8]) -> Result<(), Error> {
        crate::entity::fence::check_effect(crate::entity::fence::Effect::Resource, location)?;
        refuse_cut_write(location)?;
        let _resource_rows =
            crate::service::mesh_admin::FrameworkWrites::enter(crate::service::mesh_admin::RESOURCE_ENTITIES);
        self.check_lock(location, false)?;
        if let Some(provider) = self.provider(location)? {
            return provider.write_bytes(location, bytes);
        }
        if scheme_of(location) == "dbresource" {
            return self
                .db_facade()?
                .write_db_resource(location, bytes)
                .map_err(Error::from);
        }
        let path = self.writable_path(location)?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|err| io_error(location, &err))?;
        }
        std::fs::write(&path, bytes).map_err(|err| io_error(location, &err))
    }

    /// The file at a location to read a window at a time, for a response, with what it is: `None` when no file is
    /// there. A file on disk is read as it is sent; other storage on the first read, or a window at a time where it
    /// can (a content blob). A `#versionName` suffix opens that version on storage that keeps versions, as
    /// [`Self::location_bytes`] reads it ([`Self::open_version`]).
    pub fn open(&self, location: &str) -> Result<Option<Opened>, Error> {
        if let Some((path, version_name)) = split_version(location) {
            if self.supports_version(path) {
                return self.open_version(path, version_name);
            }
        }
        if let Some(provider) = self.provider(location)? {
            return Ok(provider.open(location)?.map(|(stat, source)| Opened { stat, source }));
        }
        if scheme_of(location) == "dbresource" {
            return Ok(self
                .db_facade()?
                .open_db_resource(location)
                .map_err(Error::from)?
                .map(|(stat, source)| Opened {
                    stat: ResourceStat {
                        is_file: true,
                        size: stat.size,
                        last_modified: stat.last_updated,
                    },
                    source,
                }));
        }
        let resource = self.get(location)?;
        if !resource.exists() || !resource.is_file() {
            return Ok(None);
        }
        // a file built into the binary (moqui_lib::vfs) is not on disk: it is read whole below
        if let Some(path) = resource
            .file_path()
            .filter(|path| !moqui_lib::vfs::is_from_overlay(path))
        {
            let source = crate::resource::source::FileSource::open(path)?;
            let stat = ResourceStat {
                is_file: true,
                size: crate::resource::source::ByteSource::len(&source),
                last_modified: resource.last_modified(),
            };
            return Ok(Some(Opened {
                stat,
                source: Arc::new(source),
            }));
        }
        let bytes = resource.read_bytes()?;
        let stat = ResourceStat {
            is_file: true,
            size: bytes.len() as u64,
            last_modified: resource.last_modified(),
        };
        Ok(Some(Opened {
            stat,
            source: Arc::new(crate::resource::source::MemorySource::new(bytes)),
        }))
    }

    /// Write several files together: a change set of each repository (one commit for the files of a `git://`
    /// repository), else each as [`ResourceFacade::write_bytes`] does. A file that is not written is an error.
    pub fn write_many(&self, files: &[(String, Vec<u8>)]) -> Result<(), Error> {
        crate::entity::fence::check_effect(
            crate::entity::fence::Effect::Resource,
            files.first().map_or("", |(location, _)| location.as_str()),
        )?;
        let mut by_root: indexmap::IndexMap<String, Vec<ResourceChange>> = indexmap::IndexMap::new();
        for (location, bytes) in files {
            refuse_cut_write(location)?;
            let _resource_rows =
                crate::service::mesh_admin::FrameworkWrites::enter(crate::service::mesh_admin::RESOURCE_ENTITIES);
            let under = location
                .split_once("://")
                .and_then(|(scheme, rest)| {
                    let (top, path) = rest.trim_start_matches('/').split_once('/')?;
                    Some((format!("{scheme}://{top}"), path.trim_matches('/').to_string()))
                })
                .filter(|(_, path)| !path.is_empty());
            match under.filter(|_| self.has_provider(location)) {
                Some((root, path)) => by_root.entry(root).or_default().push(ResourceChange::Write {
                    path,
                    bytes: bytes.clone(),
                }),
                None => self.write_bytes(location, bytes)?,
            }
        }
        for (root, changes) in by_root {
            let names: Vec<&str> = changes.iter().map(ResourceChange::path).collect();
            let message = match names.as_slice() {
                [one] => format!("Write {one}"),
                many => format!("Write {} files: {}", many.len(), many.join(", ")),
            };
            let outcome = self.apply_change_set(&root, &changes, Some(&message))?;
            if let Some((path, why)) = outcome.failures.first() {
                return Err(Error::new(format!("{root}/{path} was not written: {why}")));
            }
        }
        Ok(())
    }

    /// Write a file from `input` (of `size` bytes, when known), creating its parent directories: an upload streamed
    /// to storage, never all in memory where the storage can take it as it is read (a file, a `git://` content blob).
    pub fn write_from(&self, location: &str, input: &mut dyn std::io::Read, size: Option<u64>) -> Result<(), Error> {
        crate::entity::fence::check_effect(crate::entity::fence::Effect::Resource, location)?;
        refuse_cut_write(location)?;
        let _resource_rows =
            crate::service::mesh_admin::FrameworkWrites::enter(crate::service::mesh_admin::RESOURCE_ENTITIES);
        self.check_lock(location, false)?;
        if let Some(provider) = self.provider(location)? {
            return provider.write_from(location, input, size);
        }
        if scheme_of(location) == "dbresource" {
            return self
                .db_facade()?
                .write_db_resource_from(location, input, size)
                .map_err(Error::from);
        }
        let path = self.writable_path(location)?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|err| io_error(location, &err))?;
        }
        let mut file = std::fs::File::create(&path).map_err(|err| io_error(location, &err))?;
        std::io::copy(input, &mut file).map_err(|err| io_error(location, &err))?;
        Ok(())
    }

    /// Write a file from `input`, whole or not at all: when reading it fails, whatever was at the location is still there as
    /// it was. Gives the bytes written. A file on disk takes its name once it is complete. Other storage is given the
    /// complete content from a temporary file, so it makes one version of it and is told its size.
    pub fn write_whole(&self, location: &str, input: &mut dyn std::io::Read) -> Result<u64, Error> {
        crate::entity::fence::check_effect(crate::entity::fence::Effect::Resource, location)?;
        refuse_cut_write(location)?;
        self.check_lock(location, false)?;
        let is_file = self.provider(location)?.is_none() && scheme_of(location) != "dbresource";
        // through a link, the file it names is replaced and not the link
        let target = if is_file {
            let path = self.writable_path(location)?;
            Some(std::fs::canonicalize(&path).unwrap_or(path))
        } else {
            None
        };
        let dir = match target.as_deref() {
            // beside the file, as a rename does not leave a disk
            Some(path) => match path.parent() {
                Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
                _ => PathBuf::from("."),
            },
            None => self.runtime_dir.join("tmp").join("write-whole"),
        };
        let made = if is_file {
            std::fs::create_dir_all(&dir)
        } else {
            moqui_lib::private_fs::create_dir_all(&dir)
        };
        made.map_err(|err| io_error(location, &err))?;
        let (part, mut file) = PartFile::create(&dir, is_file).map_err(|err| io_error(location, &err))?;
        let size = std::io::copy(input, &mut file).map_err(|err| io_error(location, &err))?;
        let Some(target) = target else {
            drop(file);
            let mut content = std::fs::File::open(&part.0).map_err(|err| io_error(location, &err))?;
            self.write_from(location, &mut content, Some(size))?;
            return Ok(size);
        };
        if let Ok(meta) = std::fs::metadata(&target) {
            file.set_permissions(meta.permissions())
                .map_err(|err| io_error(location, &err))?;
        }
        file.sync_all().map_err(|err| io_error(location, &err))?;
        drop(file);
        std::fs::rename(&part.0, &target).map_err(|err| io_error(location, &err))?;
        Ok(size)
    }

    /// The kind, size, and last-modified milliseconds of a location, or `None` when nothing is there.
    pub fn stat(&self, location: &str) -> Result<Option<ResourceStat>, Error> {
        if let Some(provider) = self.provider(location)? {
            return provider.stat(location);
        }
        if scheme_of(location) == "dbresource" {
            return Ok(self
                .db_facade()?
                .stat_db_resource(location)
                .map_err(Error::from)?
                .map(|stat| ResourceStat {
                    is_file: stat.is_file,
                    size: stat.size,
                    last_modified: stat.last_updated,
                }));
        }
        let path = self.writable_path(location)?;
        let Ok(meta) = std::fs::metadata(&path) else {
            // a file or directory built into the binary that is not on disk (moqui_lib::vfs)
            if moqui_lib::vfs::is_file(&path) {
                let size = moqui_lib::vfs::read(&path).map_or(0, |bytes| bytes.len() as u64);
                return Ok(Some(ResourceStat {
                    is_file: true,
                    size,
                    last_modified: None,
                }));
            }
            return Ok(moqui_lib::vfs::is_dir(&path).then_some(ResourceStat {
                is_file: false,
                size: 0,
                last_modified: None,
            }));
        };
        let last_modified = meta
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok());
        Ok(Some(ResourceStat {
            is_file: meta.is_file(),
            size: if meta.is_file() { meta.len() } else { 0 },
            last_modified,
        }))
    }

    /// The files and directories directly under a directory location, sorted by name.
    pub fn list(&self, location: &str) -> Result<Vec<ResourceEntry>, Error> {
        let mut entries = if let Some(provider) = self.provider(location)? {
            provider.list(location)?
        } else if scheme_of(location) == "dbresource" {
            let info = self.db_facade()?.read_db_resource(location).map_err(Error::from)?;
            if !info.exists || info.is_file {
                return Err(Error::new(format!("not a directory: {location}")));
            }
            info.children
                .into_iter()
                .map(|child| ResourceEntry {
                    location: join_location(location, &child.name),
                    name: child.name,
                    is_file: child.is_file,
                })
                .collect::<Vec<_>>()
        } else {
            let path = self.writable_path(location)?;
            // with the files built into the binary that are not on disk (moqui_lib::vfs)
            let read = moqui_lib::vfs::read_dir(&path).map_err(|err| io_error(location, &err))?;
            let mut entries = Vec::new();
            for entry in read {
                let name = entry.file_name().to_string_lossy().into_owned();
                let is_file = entry.is_file();
                entries.push(ResourceEntry {
                    location: join_location(location, &name),
                    name,
                    is_file,
                });
            }
            entries
        };
        entries.sort_by(|left, right| left.name.cmp(&right.name));
        Ok(entries)
    }

    /// Create a directory and any missing parents.
    pub fn make_directory(&self, location: &str) -> Result<(), Error> {
        crate::entity::fence::check_effect(crate::entity::fence::Effect::Resource, location)?;
        refuse_cut_write(location)?;
        let _resource_rows =
            crate::service::mesh_admin::FrameworkWrites::enter(crate::service::mesh_admin::RESOURCE_ENTITIES);
        self.check_lock(location, false)?;
        if let Some(provider) = self.provider(location)? {
            return provider.make_directory(location);
        }
        if scheme_of(location) == "dbresource" {
            return self.db_facade()?.make_db_directory(location).map_err(Error::from);
        }
        let path = self.writable_path(location)?;
        std::fs::create_dir_all(&path).map_err(|err| io_error(location, &err))
    }

    /// Delete a file, or an empty directory. False when nothing is there.
    pub fn delete(&self, location: &str) -> Result<bool, Error> {
        crate::entity::fence::check_effect(crate::entity::fence::Effect::Resource, location)?;
        refuse_cut_write(location)?;
        let _resource_rows =
            crate::service::mesh_admin::FrameworkWrites::enter(crate::service::mesh_admin::RESOURCE_ENTITIES);
        self.check_lock(location, true)?;
        let deleted = self.delete_at(location)?;
        self.release_locks(location);
        Ok(deleted)
    }

    fn delete_at(&self, location: &str) -> Result<bool, Error> {
        if let Some(provider) = self.provider(location)? {
            return provider.delete(location);
        }
        if scheme_of(location) == "dbresource" {
            let facade = self.db_facade()?;
            let info = facade.read_db_resource(location).map_err(Error::from)?;
            if info.exists && !info.is_file && !info.children.is_empty() {
                return Err(Error::new(format!("directory is not empty: {location}")));
            }
            return facade.delete_db_resource(location).map_err(Error::from);
        }
        let path = self.writable_path(location)?;
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            return Ok(false);
        };
        let removed = if meta.is_dir() {
            std::fs::remove_dir(&path)
        } else {
            std::fs::remove_file(&path)
        };
        removed.map(|()| true).map_err(|err| io_error(location, &err))
    }

    /// Move a file or directory to a new location of the same kind of storage.
    pub fn rename(&self, location: &str, new_location: &str) -> Result<(), Error> {
        crate::entity::fence::check_effect(crate::entity::fence::Effect::Resource, location)?;
        refuse_cut_write(location)?;
        let _resource_rows =
            crate::service::mesh_admin::FrameworkWrites::enter(crate::service::mesh_admin::RESOURCE_ENTITIES);
        refuse_cut_write(new_location)?;
        self.check_lock(location, true)?;
        self.check_lock(new_location, false)?;
        self.rename_at(location, new_location)?;
        self.release_locks(location);
        Ok(())
    }

    fn rename_at(&self, location: &str, new_location: &str) -> Result<(), Error> {
        if let Some(provider) = self.provider(location)? {
            if scheme_of(location) != scheme_of(new_location) {
                return Err(Error::new("cannot rename between resource schemes"));
            }
            return provider.rename(location, new_location);
        }
        let (from_db, to_db) = (
            scheme_of(location) == "dbresource",
            scheme_of(new_location) == "dbresource",
        );
        if from_db != to_db {
            return Err(Error::new(format!(
                "cannot move between database and file resources: {location} to {new_location}"
            )));
        }
        if from_db {
            let facade = self.db_facade()?;
            if facade.stat_db_resource(location).map_err(Error::from)?.is_none() {
                return Err(Error::new(format!("resource not found: {location}")));
            }
            return facade.move_db_resource(location, new_location).map_err(Error::from);
        }
        let from = self.writable_path(location)?;
        let to = self.writable_path(new_location)?;
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|err| io_error(new_location, &err))?;
        }
        std::fs::rename(&from, &to).map_err(|err| io_error(location, &err))
    }

    /// The storage that keeps versions of `location`, if any.
    fn versioned(&self, location: &str) -> Result<Versioned, Error> {
        if let Some(provider) = self.provider(location)? {
            return Ok(if provider.supports_version(location) {
                Versioned::Provider(provider)
            } else {
                Versioned::None
            });
        }
        if scheme_of(location) == "dbresource" {
            return Ok(Versioned::Db(self.db_facade()?));
        }
        Ok(Versioned::None)
    }

    /// True when the storage keeps versions of `location` (`ResourceReference.supportsVersion`): `dbresource` files,
    /// and a provider scheme that says so (`git`).
    pub fn supports_version(&self, location: &str) -> bool {
        let location = strip_hash(location);
        match self.provider(location) {
            Ok(Some(provider)) => provider.supports_version(location),
            Ok(None) => scheme_of(location) == "dbresource",
            Err(_) => false,
        }
    }

    /// One version of a file by name (`getVersion`), or `None`.
    pub fn version(&self, location: &str, version_name: &str) -> Result<Option<ResourceVersion>, Error> {
        let location = strip_hash(location);
        match self.versioned(location)? {
            Versioned::Provider(provider) => provider.version(location, version_name),
            Versioned::Db(facade) => facade.db_resource_version(location, version_name).map_err(Error::from),
            Versioned::None => Ok(None),
        }
    }

    /// The version the file has now (`getCurrentVersion`).
    pub fn current_version(&self, location: &str) -> Result<Option<ResourceVersion>, Error> {
        let location = strip_hash(location);
        match self.versioned(location)? {
            Versioned::Provider(provider) => provider.current_version(location),
            Versioned::Db(facade) => facade.db_resource_current_version(location).map_err(Error::from),
            Versioned::None => Ok(None),
        }
    }

    /// The first version of the file (`getRootVersion`).
    pub fn root_version(&self, location: &str) -> Result<Option<ResourceVersion>, Error> {
        let location = strip_hash(location);
        match self.versioned(location)? {
            Versioned::Provider(provider) => provider.root_version(location),
            Versioned::Db(facade) => facade.db_resource_root_version(location).map_err(Error::from),
            Versioned::None => Ok(None),
        }
    }

    /// Every version of the file, newest first (`getVersionHistory`). Empty when the storage keeps none.
    pub fn version_history(&self, location: &str) -> Result<Vec<ResourceVersion>, Error> {
        let location = strip_hash(location);
        match self.versioned(location)? {
            Versioned::Provider(provider) => provider.version_history(location),
            Versioned::Db(facade) => facade.db_resource_version_history(location).map_err(Error::from),
            Versioned::None => Ok(Vec::new()),
        }
    }

    /// The versions made from `version_name` (`getNextVersions`).
    pub fn next_versions(&self, location: &str, version_name: &str) -> Result<Vec<ResourceVersion>, Error> {
        let location = strip_hash(location);
        match self.versioned(location)? {
            Versioned::Provider(provider) => provider.next_versions(location, version_name),
            Versioned::Db(facade) => facade
                .db_resource_next_versions(location, version_name)
                .map_err(Error::from),
            Versioned::None => Ok(Vec::new()),
        }
    }

    /// The bytes of one version (`openStream(versionName)`), or `None` when there is no such version or the storage
    /// keeps no versions.
    pub fn read_version(&self, location: &str, version_name: &str) -> Result<Option<Vec<u8>>, Error> {
        let location = strip_hash(location);
        match self.versioned(location)? {
            Versioned::Provider(provider) => provider.read_version(location, version_name),
            Versioned::Db(facade) => facade
                .read_db_resource_version(location, version_name)
                .map_err(Error::from),
            Versioned::None => Ok(None),
        }
    }

    /// One version of a file to read a window at a time, as [`Self::read_version`] reads it, or `None`. A version whose
    /// storage reads by range is opened that way with a strong tag, never read whole into memory: a Git LFS object or
    /// a `db` repository's large object (its content blob), a `dbresource://` version over the blob threshold (its
    /// content blob). A git object on the filesystem store is deflated, so it is read whole on the first read; a
    /// small row, or a `dbresource://` text version kept as a reverse delta, is in memory.
    pub fn open_version(&self, location: &str, version_name: &str) -> Result<Option<Opened>, Error> {
        let location = strip_hash(location);
        let opened = match self.versioned(location)? {
            Versioned::Provider(provider) => provider.open_version(location, version_name)?,
            Versioned::Db(facade) => facade
                .open_db_resource_version(location, version_name)
                .map_err(Error::from)?
                .map(|(stat, source)| {
                    let stat = ResourceStat {
                        is_file: true,
                        size: stat.size,
                        last_modified: stat.last_updated,
                    };
                    (stat, source)
                }),
            Versioned::None => None,
        };
        Ok(opened.map(|(stat, source)| Opened { stat, source }))
    }

    /// What the storage names the content of the file at `location` by (a `#versionName` suffix: that version's), for
    /// a reader to record and pin: a Git LFS object's oid, a git object's id, a `dbresource://` content blob's SHA-256
    /// or the digest of a small file kept in its row, the size and time of a file of a `disk://` root. `None` where the
    /// storage keeps no such address (a `file://` one) and when nothing is there.
    pub fn content_address(&self, location: &str) -> Result<Option<ContentAddress>, Error> {
        let (path, version_name) = match split_version(location) {
            Some((path, version_name)) => (path, Some(version_name)),
            None => (strip_hash(location), None),
        };
        if let Some(provider) = self.provider(path)? {
            return provider.content_address(path, version_name);
        }
        if scheme_of(path) != "dbresource" {
            return Ok(None);
        }
        let facade = self.db_facade()?;
        if let Some(info) = facade
            .db_resource_content_blob(path, version_name)
            .map_err(Error::from)?
        {
            return Ok(Some(ContentAddress {
                kind: ContentKind::ContentBlob,
                tag: format!("sha256-{}", info.id),
                id: info.id,
                size: info.size,
            }));
        }
        // kept in its row (or rebuilt from reverse deltas): its digest, which the source opened for it is tagged by
        let opened = match version_name {
            Some(version_name) => facade.open_db_resource_version(path, version_name),
            None => facade.open_db_resource(path),
        }
        .map_err(Error::from)?;
        Ok(opened.and_then(|(_, source)| {
            let tag = source.tag()?;
            Some(ContentAddress {
                kind: ContentKind::Digest,
                id: tag.strip_prefix("sha256-").unwrap_or(&tag).to_string(),
                size: source.len(),
                tag,
            })
        }))
    }

    /// The text of one version (`getText(versionName)`); bytes that are not UTF-8 are decoded lossily.
    pub fn version_text(&self, location: &str, version_name: &str) -> Result<Option<String>, Error> {
        Ok(self
            .read_version(location, version_name)?
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned()))
    }

    /// The text at a location, where a `#versionName` suffix reads that version, as Java's
    /// `ResourceFacade.getLocationText`. A suffix on storage that keeps no versions is ignored.
    pub fn location_text(&self, location: &str) -> Result<String, Error> {
        if let Some((path, version_name)) = split_version(location) {
            if self.supports_version(path) {
                return self
                    .version_text(path, version_name)?
                    .ok_or_else(|| Error::new(format!("version {version_name} not found: {path}")));
            }
        }
        self.get(location)?.read_text()
    }

    /// The bytes of the file at a location, where a `#versionName` suffix reads that version on storage that keeps
    /// versions (as [`Self::location_text`]; elsewhere the suffix is ignored). `None` when no file is there, or that
    /// version is not: `openStream()` of such a reference and `ec.web.sendResourceResponse` read this.
    pub fn location_bytes(&self, location: &str) -> Result<Option<Vec<u8>>, Error> {
        if let Some((path, version_name)) = split_version(location) {
            if self.supports_version(path) {
                return self.read_version(path, version_name);
            }
        }
        // a missing `dbresource://` file is no reference at all (`get` refuses it), so it is read here
        if scheme_of(location) == "dbresource" {
            return self
                .db_facade()?
                .read_db_resource_bytes(strip_hash(location))
                .map_err(Error::from);
        }
        let resource = self.get(location)?;
        if !resource.exists() || resource.is_directory() {
            return Ok(None);
        }
        resource.read_bytes().map(Some)
    }

    /// The line diff from version `lhs` to version `rhs` of a file; an empty name is the current text. A version that
    /// does not exist or is not UTF-8 is an error naming it, and one over [`MAX_DIFF_BYTES`] is refused before either is read.
    pub fn version_diff(&self, location: &str, lhs: &str, rhs: &str) -> Result<TextDiff, Error> {
        let location = strip_hash(location);
        for name in [lhs, rhs] {
            let stat = if name.is_empty() {
                self.stat(location)?
            } else {
                self.open_version(location, name)?.map(|opened| opened.stat)
            };
            if stat.is_some_and(|stat| stat.size > MAX_DIFF_BYTES) {
                return Err(Error::of_kind(super::ErrorKind::BadRequest, TOO_LARGE_TO_COMPARE));
            }
        }
        let text = |name: &str| -> Result<String, Error> {
            if name.is_empty() {
                return self.get(location)?.read_text();
            }
            let bytes = self
                .read_version(location, name)?
                .ok_or_else(|| Error::new(format!("version {name} not found: {location}")))?;
            String::from_utf8(bytes).map_err(|_| Error::new(format!("version {name} is not UTF-8: {location}")))
        };
        let (old, new) = (text(lhs)?, text(rhs)?);
        let name = |name: &str| {
            if name.is_empty() {
                "current".to_string()
            } else {
                name.to_string()
            }
        };
        Ok(textdiff::diff(&old, &new, &name(lhs), &name(rhs)))
    }

    fn db_facade(&self) -> Result<EntityFacade, Error> {
        self.installed()
            .ok_or_else(|| Error::new("database resource is not available"))
    }

    /// The path of a `file`, `runtime`, or `component` location. Other schemes are not writable.
    fn writable_path(&self, location: &str) -> Result<PathBuf, Error> {
        match scheme_of(location) {
            "file" | "runtime" | "component" => {
                let resource = self.get(location)?;
                resource
                    .file_path()
                    .map(std::path::Path::to_path_buf)
                    .ok_or_else(|| Error::new(format!("not a file location: {location}")))
            }
            other => Err(Error::new(format!("scheme {other} is not writable: {location}"))),
        }
    }

    fn installed(&self) -> Option<EntityFacade> {
        moqui_lib::sync::read(&self.entity).clone()
    }

    /// Refused when another user holds a WebDAV lock on the location ([`crate::resource::locks`], kept in the
    /// database so every member of a cluster sees it); with `tree` (a delete or move) on anything under it too. With no
    /// entity facade installed there are no locks.
    pub(crate) fn check_lock(&self, location: &str, tree: bool) -> Result<(), Error> {
        match self.installed() {
            Some(facade) => crate::resource::locks::check_current(&facade, location, tree).map_err(Error::new),
            None => Ok(()),
        }
    }

    /// Drop the locks of a location deleted or moved, and of what was under it.
    pub(crate) fn release_locks(&self, location: &str) {
        if let Some(facade) = self.installed() {
            crate::resource::locks::release(&facade, location);
        }
    }

    fn db_ref(&self, location: &str) -> Result<ResourceRef, Error> {
        let Some(facade) = self.installed() else {
            return Err(Error::new("database resource is not available"));
        };
        let info = facade.db_resource_entry(location).map_err(Error::from)?;
        if !info.exists {
            return Err(Error::new(format!("resource not found: {location}")));
        }
        Ok(ResourceRef {
            location: location.to_string(),
            stored: Stored::Db(db_snap(&info, facade.clone())),
        })
    }

    fn file_ref(&self, location: &str) -> Result<ResourceRef, Error> {
        let path = super::locate::file_path(strip_hash(location))?;
        Ok(ResourceRef {
            location: location.to_string(),
            stored: Stored::File(FileResource::new(path.to_string_lossy())),
        })
    }

    fn runtime_ref(&self, location: &str) -> Result<ResourceRef, Error> {
        let relative = strip_prefix(strip_hash(location), &["runtime://", "runtime:"]);
        let relative = relative.trim_start_matches('/');
        let path = super::locate::join(self.runtime_dir.clone(), relative, location, true)?;
        Ok(ResourceRef {
            location: location.to_string(),
            stored: Stored::File(FileResource::new(path.to_string_lossy())),
        })
    }

    fn component_ref(&self, location: &str) -> Result<ResourceRef, Error> {
        let stripped = strip_prefix(strip_hash(location), &["component://", "component:"]);
        let stripped = stripped.trim_start_matches('/');
        if stripped.is_empty() {
            return Err(Error::new(format!("component location has no name: {location}")));
        }
        let (name, relative) = match stripped.split_once('/') {
            Some((name, relative)) => (name, relative.trim_start_matches('/')),
            None => (stripped, ""),
        };
        let Some(root) = moqui_lib::sync::read(&self.components).get(name).cloned() else {
            return Err(Error::new(format!(
                "component {name} is not registered for location {location}"
            )));
        };
        let path = super::locate::join(root, relative, location, false)?;
        Ok(ResourceRef {
            location: location.to_string(),
            stored: Stored::File(FileResource::new(path.to_string_lossy())),
        })
    }
}

fn db_snap(info: &DbResourceInfo, facade: EntityFacade) -> DbSnap {
    DbSnap {
        exists: info.exists,
        is_file: info.is_file,
        bytes: Arc::new(OnceLock::new()),
        facade: Some(facade),
        children: Arc::new(OnceLock::new()),
    }
}

/// The scheme a location is served by: what is before its first `:` (two characters or more, with no `/`), else `file`.
pub(crate) fn scheme_of(location: &str) -> &str {
    match location.split_once(':') {
        Some((scheme, _)) if scheme.len() > 1 && !scheme.contains('/') => scheme,
        _ => "file",
    }
}

/// Where a location's versions are kept.
enum Versioned {
    Provider(Arc<dyn crate::native::ResourceProvider>),
    Db(EntityFacade),
    None,
}

/// `location#versionName` as the location and the version name; `None` without a non-empty suffix.
pub(crate) fn split_version(location: &str) -> Option<(&str, &str)> {
    location
        .split_once('#')
        .filter(|(path, version)| !path.is_empty() && !version.is_empty())
}

/// A write, delete, move or restore at a location that holds a `#` is refused, on every storage. A reference and a read
/// cut a location at its first `#` (a version suffix: [`strip_hash`], [`split_version`]), so on a file, runtime,
/// component or provider location the write would change the file named before the `#`, another file than the one
/// asked for (a content root of `component://<name>/screen/App.xml#` made an upload under it replace that screen), and
/// on `dbresource://`, which keeps the `#` in the name it writes, the file would be written and never found again
/// (SEC-PFS-82, SEC-BAP-82). Uploaded file names have the `#` made `_` (`web::multipart::safe_file_name`).
pub(crate) fn refuse_cut_write(location: &str) -> Result<(), Error> {
    if location.contains('#') {
        return Err(Error::new(format!(
            "a resource is not written at a location with '#' in it (a read would stop at the '#'): {location}"
        )));
    }
    // every write, delete, move and directory of the facade comes here: a command over a mesh changes no file that
    // decides what the server runs or allows, and nothing on the server's disk but the runtime's tmp
    // (plans/archive/Chat-Mesh.md §4.6)
    if crate::service::mesh_admin::mesh_origin().is_some() && guarded_over_mesh(location) {
        tracing::warn!("a write of {location} was refused: not offered over a mesh");
        return Err(Error::new(format!(
            "{location} is not changed by a command over a mesh"
        )));
    }
    Ok(())
}

/// Whether a command over a mesh may not write `location`: by its name on any storage, and a file location
/// (`file`, `runtime`, `component`, as `scheme:` or `scheme://`) by the path it resolves to, outside the runtime's
/// `tmp` (`mesh_admin::guarded_path`). A file location that does not resolve is refused.
fn guarded_over_mesh(location: &str) -> bool {
    if crate::service::mesh_admin::guarded_location(location) {
        return true;
    }
    if !matches!(scheme_of(location), "file" | "runtime" | "component") {
        return false;
    }
    let Some(factory) = super::ExecutionContext::with_current(|ec| std::sync::Arc::clone(ec.factory())) else {
        return true;
    };
    let path = factory
        .resource()
        .get(location)
        .ok()
        .and_then(|resource| resource.file_path().map(std::path::Path::to_path_buf));
    path.is_none_or(|path| crate::service::mesh_admin::guarded_path(&path, factory.runtime_dir()))
}

fn strip_hash(location: &str) -> &str {
    match location.split_once('#') {
        Some((path, _)) if !path.is_empty() => path,
        _ => location,
    }
}

fn strip_prefix<'a>(location: &'a str, prefixes: &[&str]) -> &'a str {
    for prefix in prefixes {
        if let Some(rest) = location.strip_prefix(prefix) {
            return rest;
        }
    }
    location
}

fn join_location(parent: &str, child: &str) -> String {
    let parent = parent.trim_end_matches('/');
    let child = child.trim_start_matches('/');
    if parent.is_empty() {
        child.to_string()
    } else if child.is_empty() {
        parent.to_string()
    } else {
        format!("{parent}/{child}")
    }
}

#[cfg(test)]
mod tests;
