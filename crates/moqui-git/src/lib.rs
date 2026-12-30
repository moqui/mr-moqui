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

//! `git://<repositoryId>/<path>` locations: files on the configured branch of a git repository, with versions that are
//! the commits that changed each file. No Java counterpart. A `moqui.resource.GitRepository` row defines each
//! repository and its kind:
//!
//! - `remote`: a bare mirror of `remoteUrl` under `localPath`, read only, changed only by `fetch#GitRepository`.
//! - `local`: a bare repository under `localPath` (created on first use); a write is a commit on the branch.
//! - `db`: the objects and refs are `GitObject` and `GitRef` rows, so the database backup holds the repository.
//!
//! A write commits at once, by the current user, with a `Moqui-User-Id` trailer the history reads back. Guide:
//! `docs/data/Revision-Management.md`.
//!
//! This crate is on moqui-core (plans/archive/Crate-Split.md), which reaches it through the [`moqui_core::extension`]
//! entry below: the `org.moqui.git.GitServices` Rust services ([`service`]) and the `git` resource scheme, which the
//! conf's `resource-reference scheme="git"` installs on each factory. The git server ([`server`]) is called by the
//! host's HTTP and SSH listeners.

pub(crate) mod archive;
pub mod attributes;
pub(crate) mod blame;
pub(crate) mod browse;
pub mod checkout;
pub mod ci;
mod conditional;
pub(crate) mod db;
pub(crate) mod delta;
pub(crate) mod diff;
pub(crate) mod durable;
pub(crate) mod events;
pub(crate) mod fetch_due;
mod fetch_refs;
pub(crate) mod file_commit;
pub(crate) mod fork;
pub(crate) mod fs;
pub use fs::{deny_internal, header_setting, operator_ssh, pinned_ssh_command, unknown_ssh_host, DenyInternal};
pub mod gc;
pub(crate) mod hosting;
pub(crate) mod index;
pub(crate) mod lease;
pub(crate) mod leftovers;
pub mod lfs_care;
pub(crate) mod lfs_files;
mod lfs_store;
pub(crate) mod merge;
pub(crate) mod mirror;
pub(crate) mod ops;
pub(crate) mod reach;
pub(crate) mod revwalk;
pub(crate) mod rules;
pub mod server;
pub mod service;
pub(crate) mod shared;
pub(crate) mod storage;
pub(crate) mod store;
#[cfg(test)]
mod tests;
mod there;
pub(crate) mod values;
mod walk;
pub(crate) mod watched;

moqui_core::extension::submit! {
    moqui_core::extension::Extension {
        features: &["git"],
        register_services,
        register_native,
        ..moqui_core::extension::Extension::EMPTY
    }
}

/// The Rust services of the git services ([`service`]) and of the CI engine ([`ci`]).
fn register_services(
    map: &mut std::collections::BTreeMap<&'static str, moqui_core::extension::RustServiceFn>,
) -> Result<(), String> {
    service::register(map)?;
    ci::register(map)
}

/// The `git` scheme's provider, made when the conf names it ([`install`] in a test).
fn register_native(registry: &mut moqui_core::native::NativeRegistry) -> Result<(), Error> {
    registry.resource(GIT_CLASS, construct)
}

/// The factory's provider, set once the `git` scheme is installed on it.
#[derive(Default)]
struct Slot(std::sync::OnceLock<GitProvider>);

/// A provider for `factory`, kept so the services and the git server reach it ([`provider`]).
fn construct(factory: &Arc<ExecutionContextFactory>) -> Result<Arc<dyn moqui_core::native::ResourceProvider>, Error> {
    let resources = factory.resource();
    let provider = GitProvider::new(resources.entity_slot(), resources.runtime_dir().to_path_buf());
    provider.set_factory(factory);
    // archives nobody used for a while, and what a writer that died left (get#GitArchive)
    archive::sweep_at_start(resources.runtime_dir());
    leftovers::sweep_at_start(resources.runtime_dir());
    // on a cluster member: the rows other members write, and the on-disk repositories it cannot share (shared.rs)
    provider.listen_for_row_changes(factory);
    // and what other members change of what a repository's refs reach (reach.rs, git-reach)
    provider.listen_for_reach_changes(factory);
    provider.warn_unshared_after_start(factory);
    factory
        .extension(|_| Slot::default())
        .0
        .set(provider.clone())
        .map_err(|_| Error::new("the git resource scheme is installed twice"))?;
    // the database's copy of a large file that is on the disk now goes once the file was read (lfs_care.rs)
    let reader = provider.clone();
    moqui_core::service::content::set_blobs_on_disk(factory, Box::new(move |blob| reader.lfs_files_are_whole(blob)));
    // a CI run's artifacts and reports as locations, so every transport that sends a file sends one (ci/location.rs)
    resources.install_provider(ci::location::SCHEME, Arc::new(ci::location::ArtifactLocations))?;
    Ok(Arc::new(provider))
}

/// Install the `git` scheme on `factory`, as the conf's `resource-reference scheme="git"` does at start.
///
/// # Errors
///
/// When the scheme is already installed.
pub fn install(factory: &Arc<ExecutionContextFactory>) -> Result<(), Error> {
    factory.resource().install_provider("git", construct(factory)?)
}

/// The `git` scheme's provider of `factory`, once it is installed.
pub fn provider(factory: &ExecutionContextFactory) -> Option<GitProvider> {
    factory.extension(|_| Slot::default()).0.get().cloned()
}

/// A cluster-wide lock in the `GitLease` scope of `moqui.server.NamedLock` ([`lease`]). The holder renews it until
/// drop, and it lapses if that member stops. moqui-devkit uses it for the attested deployment of a component,
/// from the replay check through the deployment record (docs/tools/Component-Deploy.md "The gate").
pub struct NamedLock(#[allow(dead_code)] lease::Lease);

/// Take the cluster-wide lock `name` ([`NamedLock`]), waiting up to `wait` for another holder to let it go.
///
/// # Errors
///
/// `GitLeaseBusy` when another holds it past `wait`, and a lease row that cannot be read or written.
pub fn lock_named(entity: &EntityFacade, name: &str, wait: std::time::Duration) -> Result<NamedLock, Error> {
    lease::take(entity, name, lease::TTL, wait).map(NamedLock)
}

/// One conditional `UPDATE entity_name SET fields WHERE condition`, a statement of its own committed at once, so of
/// two members only one changes the row: how many rows changed. For another crate's claim of a row (moqui-devkit's
/// attestation records).
///
/// # Errors
///
/// When the statement fails.
pub fn claim_where(
    entity: &EntityFacade,
    entity_name: &str,
    fields: &[(&str, Value)],
    condition: &moqui_core::entity::Condition,
) -> Result<u64, Error> {
    conditional::update_where(entity, entity_name, fields, condition, conditional::Commit::Own)
}

/// An attribute of the conf's `git-server` element in the current context's factory, `${}` expanded and trimmed; empty
/// when there is no current context or the conf leaves it out.
pub(crate) fn setting(name: &str) -> String {
    moqui_core::context::ExecutionContext::with_current(|ec| ec.factory().conf_setting("git-server", name))
        .unwrap_or_default()
}

/// How long one pass of the webhook retries or of the mirror queue sends, when `git-server` `queue-pass-seconds` does
/// not say.
pub(crate) const DEFAULT_QUEUE_PASS_SECONDS: u64 = 300;

/// The seconds one pass of a queue that sends out of the server (the webhook retries, the push mirrors) goes on
/// starting sends: `git-server` `queue-pass-seconds` (300); None when it is 0, no bound. What is left waits for the
/// next run of its job, so one repository's slow endpoints hold the others' back for no longer (SEC-GIT-18).
pub(crate) fn queue_pass_seconds() -> Option<u64> {
    match setting("queue-pass-seconds").parse::<u64>() {
        Ok(0) => None,
        Ok(seconds) => Some(seconds),
        Err(_) => Some(DEFAULT_QUEUE_PASS_SECONDS),
    }
}

/// How long after a pass of a queue starts the next may, when `git-server` `queue-pass-gap-seconds` does not say.
pub(crate) const DEFAULT_QUEUE_PASS_GAP_SECONDS: u64 = 300;

/// When each queue's last pass started on this node (milliseconds), by queue name; one per factory, so a conf reload
/// starts over.
struct QueuePassStarts(std::sync::Mutex<std::collections::HashMap<&'static str, i64>>);

/// Whether a pass of `queue` (the webhook retries, the push mirrors) may start now: at least `git-server`
/// `queue-pass-gap-seconds` (300; 0 no gap) after the last pass of it on this node started (SEC-GIT-18). A pass that
/// may start is recorded as started. Outside a context (no factory) it may.
pub(crate) fn queue_pass_may_start(queue: &'static str) -> bool {
    let gap = match setting("queue-pass-gap-seconds").parse::<u64>() {
        Ok(seconds) => seconds,
        Err(_) => DEFAULT_QUEUE_PASS_GAP_SECONDS,
    };
    if gap == 0 {
        return true;
    }
    let now = jiff::Timestamp::now().as_millisecond();
    let gap_millis = i64::try_from(gap.saturating_mul(1000)).unwrap_or(i64::MAX);
    moqui_core::context::ExecutionContext::with_current(|ec| {
        let starts = ec
            .factory()
            .conf_derived(|_| QueuePassStarts(std::sync::Mutex::new(std::collections::HashMap::new())));
        let mut map = starts.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        match map.get(queue) {
            Some(last) if now.saturating_sub(*last) < gap_millis => false,
            _ => {
                map.insert(queue, now);
                true
            }
        }
    })
    .unwrap_or(true)
}

/// What a repository sends out of the server: its webhooks' deliveries, its push mirror's pushes, a fetch with a
/// credential, and a deployment's call to its target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outbound {
    Webhook,
    PushMirror,
    Fetch,
    Deploy,
}

impl Outbound {
    fn name(self) -> &'static str {
        match self {
            Self::Webhook => "webhook",
            Self::PushMirror => "push-mirror",
            Self::Fetch => "fetch",
            Self::Deploy => "deploy",
        }
    }
}

/// Ask the conf's `git-server` `outbound-check-service` whether repository `repository_id` may send `kind` out now
/// (docs/interfaces/Git-Hosting.md, "Outbound check"): before a webhook delivery is queued, before a push mirror
/// pushes, before `fetch#GitRefs` reaches another server with a credential and before a deployment calls its target,
/// so an application that hides or suspends a repository stops what it would tell or copy elsewhere. In
/// `repositoryId`, `kind` (`webhook`, `push-mirror`, `fetch` or `deploy`) and `event` (the webhook event, the
/// deployment's environment, empty for a push); out `allowed`
/// (false or N refuses) and `message`. With no service, allowed; a service that fails refuses (its errors are its
/// answer). Called with authorization disabled. Why not, when refused.
pub(crate) fn outbound_allowed(repository_id: &str, kind: Outbound, event: &str) -> Result<(), String> {
    let name = setting("outbound-check-service");
    if name.is_empty() {
        return Ok(());
    }
    let parameters: std::collections::BTreeMap<String, Value> = [
        ("repositoryId", Value::string(repository_id)),
        ("kind", Value::string(kind.name())),
        ("event", Value::string(event)),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_string(), value))
    .collect();
    let options = moqui_core::service::call::CallOptions {
        disable_authz: true,
        ..moqui_core::service::call::CallOptions::default()
    };
    let out = ci::with_errors_taken(|| moqui_core::service::call::sync_checked(&name, &parameters, &options))
        .map_err(|err| format!("the outbound check failed: {}", err.message()))?;
    let refused = out
        .get("allowed")
        .filter(|value| !moqui_lib::object::is_empty(value))
        .map(moqui_lib::object::to_plain_string)
        .is_some_and(|allowed| matches!(allowed.as_str(), "false" | "N"));
    if refused {
        let message = out
            .get("message")
            .map(moqui_lib::object::to_plain_string)
            .filter(|message| !message.is_empty())
            .unwrap_or_else(|| "the application holds what this repository sends out".to_string());
        return Err(message);
    }
    Ok(())
}

/// [`setting`] as a number, or `default` when it is empty or not one.
pub(crate) fn number_setting<T: std::str::FromStr>(name: &str, default: T) -> T {
    setting(name).parse().unwrap_or(default)
}

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use gix::objs::tree::EntryKind;
use gix::objs::Kind;
use gix::ObjectId;
use moqui_lib::object::{basic_convert, Value};
use moqui_lib::resource::SizeWalk;

use self::index::{BranchIndex, SharedIndex};
use self::ops::{Author, Edit};
use self::store::GitStore;
use moqui_core::context::{
    ChangeLogEntry, ChangeSetOutcome, EntitySlot, Error, ErrorKind, ExecutionContextFactory, ResourceChange,
    ResourceChangeInfo, ResourceEntry, ResourceStat, ResourceVersion,
};
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_core::resource::walk::{WalkPage, WalkRequest};
use moqui_core::script::bounded::BoundedMap;

pub(crate) const GIT_REPOSITORY: &str = "moqui.resource.GitRepository";
/// What pushes, fetches and collections leave of a repository, apart from its row (plans/archive/Data-Model-Review.md D4).
pub(crate) const GIT_REPOSITORY_STATE: &str = "moqui.resource.GitRepositoryState";

/// The mirror sets in use, and which repositories are in each (docs/interfaces/Git-Hosting.md, Mirror sets).
pub(crate) const GIT_MIRROR_SET: &str = "moqui.resource.GitMirrorSet";
pub(crate) const GIT_MIRROR_SET_REPOSITORY: &str = "moqui.resource.GitMirrorSetRepository";

/// The state rows (`GitRepositoryState`) of `ids`, by repository id: none for a repository nothing changed yet.
pub(crate) fn repository_states(
    entity: &EntityFacade,
    ids: &[String],
) -> Result<std::collections::HashMap<String, EntityValue>, Error> {
    let mut states = std::collections::HashMap::new();
    for chunk in ids.chunks(500) {
        let _rows = rows_guard();
        for row in entity
            .find(GIT_REPOSITORY_STATE)?
            .condition(moqui_core::entity::Condition::is_in(
                "repositoryId",
                chunk.iter().map(Value::string).collect(),
            ))
            .use_cache(false)
            .list()?
            .iter()
        {
            if let Some(id) = text(row.get("repositoryId")) {
                states.insert(id, row.clone());
            }
        }
    }
    Ok(states)
}

/// The artifact type of repository access over git and the `get#Git*` services: `view` to clone, fetch and read;
/// `create` and `update` to push new refs and fast-forwards; `delete` to force a push or delete a ref. The `git://`
/// resource scheme is not checked against it.
pub const GIT_ARTIFACT_TYPE: &str = "AT_GIT_REPOSITORY";

/// The `resource-reference` class that names this provider in `MoquiDefaultConf.xml`.
pub const GIT_CLASS: &str = moqui_core::native::GIT_RESOURCE_CLASS;

const DEFAULT_BRANCH: &str = "main";

/// Path indexes kept in memory: at most this many branches and commits, and about this many bytes, with room for one
/// index at its limit ([`index::MAX_INDEX_BYTES`] and a quarter).
const INDEX_BRANCHES: usize = 256;
const INDEX_BYTES: usize = 256 * 1024 * 1024;
/// Path indexes built at once.
const INDEX_BUILDS: usize = 2;
/// How long a caller waits for a path index that is not ready: a page's file list; a date or a last change asked for by
/// location; a file's history or a log.
const INDEX_WAIT_LIST: Duration = Duration::from_secs(5);
const INDEX_WAIT_CHANGE: Duration = Duration::from_secs(20);
const INDEX_WAIT_HISTORY: Duration = Duration::from_secs(120);
/// The time of an import's transaction, which writes a whole history: `delete#GitRepository`'s.
const IMPORT_TIME: Duration = Duration::from_secs(1800);

/// How a repository is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepositoryKind {
    Remote,
    Local,
    Db,
}

impl RepositoryKind {
    fn parse(repository_id: &str, text: &str) -> Result<Self, Error> {
        match text {
            "remote" => Ok(Self::Remote),
            "local" | "" => Ok(Self::Local),
            "db" => Ok(Self::Db),
            other => Err(Error::new(format!(
                "git repository {repository_id} has kind {other}; it must be remote, local or db"
            ))),
        }
    }
}

/// A `GitRepository` row.
#[derive(Clone, Debug)]
pub(crate) struct Definition {
    pub id: String,
    pub kind: RepositoryKind,
    pub remote_url: Option<String>,
    pub branch: String,
    /// The row names its branch (else it is `main` until a first push names one).
    pub branch_explicit: bool,
    pub path: PathBuf,
    pub credentials: fs::Credentials,
    /// The row has an `archivedDate`: pushes, ref writes, merges and writes are refused.
    pub archived: bool,
    /// The root of the fork network this repository is in (`forkNetworkId`): its own id on the root.
    pub network: Option<String>,
    /// For a `remote` repository, what its fetches bring.
    pub fetching: Fetching,
}

/// A mirror's fetch settings on its row, and what its state says of the fetches so far.
#[derive(Clone, Debug, Default)]
pub(crate) struct Fetching {
    pattern: String,
    depth: Option<i64>,
    /// `fetchedDepth`: the depth of the last fetch that worked.
    fetched_depth: Option<u32>,
    /// `remoteBranch`: the remote's default branch, when a fetch gave the row its branch.
    remote_branch: Option<String>,
    fail_count: i64,
    /// The mirror set that made the repository.
    mirror_set: Option<String>,
}

impl Fetching {
    fn of(row: &EntityValue, state: Option<&EntityValue>) -> Self {
        let of_state = |name: &str| state.and_then(|state| long(state.get(name)));
        Self {
            pattern: text(row.get("fetchRefPattern")).unwrap_or_default(),
            depth: long(row.get("fetchDepth")),
            fetched_depth: of_state("fetchedDepth").and_then(|depth| u32::try_from(depth).ok()),
            remote_branch: state.and_then(|state| text(state.get("remoteBranch"))),
            fail_count: of_state("fetchFailCount").unwrap_or(0),
            mirror_set: text(row.get("mirrorSetId")),
        }
    }
}

impl Definition {
    /// What a fetch of this mirror brings. The branch follows the remote's default one while the row names none, or
    /// still names the one a fetch gave it.
    fn mirror_options(&self) -> Result<fs::MirrorOptions, Error> {
        let options = fs::MirrorOptions::parse(&self.fetching.pattern, self.fetching.depth)
            .map_err(|why| Error::new(format!("git repository {}: {why}", self.id)))?;
        Ok(fs::MirrorOptions {
            follow_head: !self.branch_explicit || self.fetching.remote_branch.as_ref() == Some(&self.branch),
            fetched_depth: self.fetching.fetched_depth,
            ..options
        })
    }

    /// The id the objects of a `db` repository are stored under: the root of its fork network, else its own.
    pub(crate) fn objects_id(&self) -> &str {
        self.network.as_deref().unwrap_or(&self.id)
    }

    /// Whether the repository is a fork: in a network whose root is another repository.
    pub(crate) fn is_fork(&self) -> bool {
        self.network.as_deref().is_some_and(|network| network != self.id)
    }
}

/// The repository rows changing in transactions not yet ended (an open repository of one is not kept, as each thread
/// reads the row its own transaction sees), and how many times an open repository was forgotten: an open that read
/// its row before a forget is not kept, as the row it read can be the one from before a change just committed.
#[derive(Debug, Default)]
struct Changing {
    rows: HashMap<String, usize>,
    forgets: u64,
}

/// An open repository.
#[derive(Debug)]
struct Repo {
    definition: Definition,
    store: Box<dyn GitStore>,
}

/// The `git` scheme of the resource facade, and the operations of `org.moqui.git.GitServices`.
#[derive(Clone)]
pub struct GitProvider {
    inner: Arc<Inner>,
}

struct Inner {
    /// The factory's entity facade slot: it is installed after boot, so repositories are read on first use.
    entity: EntitySlot,
    runtime_dir: PathBuf,
    repos: RwLock<HashMap<String, Arc<Repo>>>,
    /// The repository rows changing in transactions not yet ended, and a count of forgets (see [`Changing`]).
    changing: Mutex<Changing>,
    /// Writers of a repository in this process take turns; across processes the ref compare-and-set keeps refs
    /// consistent. Kept apart from `repos`, so a refresh that reopens a repository does not give it a second lock.
    locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    /// The mirrors this process fetches now ([`GitProvider::fetch_turn`]).
    fetching: Mutex<HashSet<String>>,
    /// When the job's last fetch of a mirror set's repository ended ([`fetch_due`]).
    last_set_fetch: Mutex<Option<std::time::Instant>>,
    /// The runs of each repository's gitECA post events take turns, so they run one change at a time, in order.
    event_locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    /// When each repository's refs last changed (milliseconds): a push of commits dated in the past still changes the
    /// last-modified time of its files, which caches over `git://` locations go by.
    updated: Mutex<HashMap<String, i64>>,
    /// Decoded objects of the `db` repositories, made on first use by the conf of the context then current.
    objects: std::sync::OnceLock<Arc<db::ObjectCache>>,
    /// The archives being measured and written now (`get#GitArchive`), against `git-server` `archive-max-concurrent`.
    archives_building: std::sync::atomic::AtomicUsize,
    /// Parsed `.gitattributes` files, by blob.
    attributes: attributes::RulesCache,
    /// The commits each repository's refs reach, for reads by id (`reach`).
    reach: reach::ReachCache,
    /// The path index of each branch ("repositoryId\nbranch"), brought to the branch's head when it is used.
    indexes: Mutex<BoundedMap<String, Arc<SharedIndex>>>,
    index_builds: index::Builds,
    /// Whether this node is a cluster member, and when that was read ([`GitProvider::clustered`]).
    clustered: Mutex<Option<(std::time::Instant, bool)>>,
    /// Set once this node was seen to be a cluster member: it stays one for refusing new on-disk repositories, even
    /// while every peer's heartbeat is down (shared.rs).
    was_clustered: std::sync::atomic::AtomicBool,
    /// The database takes the row of an LFS object with no content blob, and when it was last asked (`lfs_store.rs`).
    lfs_rows_free: std::sync::atomic::AtomicBool,
    lfs_rows_asked: Mutex<Option<std::time::Instant>>,
    /// The factory this provider is its `git` scheme's, for what it reads with no context entered (a background
    /// thread): the conf's settings and the cluster's members. Weak, as the factory holds the provider.
    factory: std::sync::OnceLock<std::sync::Weak<ExecutionContextFactory>>,
}

/// A mirror's one fetch in this process, until it is dropped.
struct FetchTurn(Arc<Inner>, String);

impl Drop for FetchTurn {
    fn drop(&mut self) {
        lock_set(&self.0.fetching).remove(&self.1);
    }
}

impl std::fmt::Debug for GitProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GitProvider")
            .field("runtime_dir", &self.inner.runtime_dir)
            .finish()
    }
}

/// `git://repo/a/b` as the repository id and the path segments. `.` and `..` segments are refused.
fn parse_location(location: &str) -> Result<(String, Vec<String>), Error> {
    let rest = location
        .strip_prefix("git://")
        .or_else(|| location.strip_prefix("git:"))
        .ok_or_else(|| Error::of_kind(ErrorKind::BadRequest, format!("not a git location: {location}")))?;
    let mut segments = rest.split('/').filter(|segment| !segment.is_empty());
    let repository = segments
        .next()
        .ok_or_else(|| {
            Error::of_kind(
                ErrorKind::BadRequest,
                format!("no repository in git location {location}"),
            )
        })?
        .to_string();
    let path: Vec<String> = segments.map(str::to_string).collect();
    if path
        .iter()
        .any(|segment| segment == "." || segment == ".." || segment == ".git")
    {
        return Err(Error::of_kind(
            ErrorKind::BadRequest,
            format!("bad path in git location {location}"),
        ));
    }
    Ok((repository, path))
}

/// Authorization off while the provider reads and writes its own rows (`GitRepository`, `GitObject`, `GitRef`, and
/// the author's `UserAccount`): access to a repository is checked where it is reached, `AT_GIT_REPOSITORY` for the
/// git server and the `get#Git*` services, and the screen or service that uses a `git://` location.
pub(crate) fn rows_guard() -> Option<moqui_core::context::AuthzGuard> {
    moqui_core::context::ExecutionContext::with_current(moqui_core::context::ExecutionContext::disable_authz)
}

fn text(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::Null => None,
        value => Some(moqui_lib::object::to_plain_string(value)).filter(|text| !text.trim().is_empty()),
    }
}

fn long(value: Option<&Value>) -> Option<i64> {
    match basic_convert(value?, "Long").value {
        Value::I64(number) => Some(number),
        _ => None,
    }
}

fn millis(value: Option<&Value>) -> Option<i64> {
    match basic_convert(value?, "Timestamp").value {
        Value::Timestamp(stamp) => Some(stamp.as_millisecond()),
        _ => None,
    }
}

impl GitProvider {
    pub(crate) fn new(entity: EntitySlot, runtime_dir: PathBuf) -> Self {
        Self {
            inner: Arc::new(Inner {
                entity,
                runtime_dir,
                repos: RwLock::new(HashMap::new()),
                changing: Mutex::new(Changing::default()),
                locks: Mutex::new(HashMap::new()),
                fetching: Mutex::new(HashSet::new()),
                last_set_fetch: Mutex::new(None),
                event_locks: Mutex::new(HashMap::new()),
                updated: Mutex::new(HashMap::new()),
                objects: std::sync::OnceLock::new(),
                archives_building: std::sync::atomic::AtomicUsize::new(0),
                attributes: attributes::rules_cache(),
                reach: Mutex::new(reach::ReachSets::default()),
                indexes: Mutex::new(BoundedMap::with_bytes(INDEX_BRANCHES, INDEX_BYTES)),
                index_builds: index::Builds::new(INDEX_BUILDS),
                clustered: Mutex::new(None),
                was_clustered: std::sync::atomic::AtomicBool::new(false),
                lfs_rows_free: std::sync::atomic::AtomicBool::new(false),
                lfs_rows_asked: Mutex::new(None),
                factory: std::sync::OnceLock::new(),
            }),
        }
    }

    /// The cache of decoded objects, made on first use.
    pub(crate) fn objects(&self) -> Arc<db::ObjectCache> {
        Arc::clone(self.inner.objects.get_or_init(db::object_cache))
    }

    fn entity(&self) -> Result<EntityFacade, Error> {
        self.inner
            .entity
            .get()
            .ok_or_else(|| Error::new("git resources need the entity facade, which is not installed"))
    }

    /// Where a repository's directory is (plans/archive/Sealed-Secrets.md §3.7): `runtime/git/<repositoryId>` with no
    /// `localPath`; a relative `localPath` is a name under `runtime/git` (given as `git/<name>` or `<name>`); an absolute
    /// one only under `runtime/git` or a root `git-server@repository-roots` lists, which comes from the conf. A row
    /// names no other place the server writes: a path that leaves its root, or an absolute one under no listed root,
    /// is refused.
    ///
    /// # Errors
    ///
    /// The `localPath`, or with none the id, is not a name under `runtime/git` or a path under a listed root.
    pub(crate) fn path_of(&self, repository_id: &str, local_path: Option<String>) -> Result<PathBuf, Error> {
        let git = self.inner.runtime_dir.join("git");
        let Some(path) = local_path
            .map(|path| path.trim().to_string())
            .filter(|path| !path.is_empty())
        else {
            // the id as it is: name_under trims a name, and a location takes the id as one part of its path
            if repository_id.trim() != repository_id || repository_id.contains('/') {
                return Err(Error::new(format!(
                    "the id of git repository {repository_id} is no name of a directory: it has a / in it, or a space at \
                     an end"
                )));
            }
            return moqui_lib::write_root::name_under(&git, repository_id)
                .map_err(|reason| Error::new(format!("the id of git repository {repository_id}: {reason}")));
        };
        let given = Path::new(&path);
        if given.is_absolute() {
            let plain = given
                .components()
                .all(|part| !matches!(part, std::path::Component::ParentDir | std::path::Component::CurDir));
            if plain && repository_roots(&git).iter().any(|root| given.starts_with(root)) {
                return Ok(given.to_path_buf());
            }
            return Err(Error::new(format!(
                "the localPath {path} of git repository {repository_id} is under no root git-server@repository-roots \
                 lists: give a name under runtime/git, or list its root in the conf"
            )));
        }
        let name = path.strip_prefix("git/").unwrap_or(&path);
        moqui_lib::write_root::name_under(&git, name)
            .map_err(|reason| Error::new(format!("the localPath of git repository {repository_id}: {reason}")))
    }

    /// Where a repository whose `localPath` is a relative name not given as `git/<name>` was before that name meant a
    /// place under `runtime/git` (plans/archive/Sealed-Secrets.md S8a): `runtime/<localPath>`, when a directory is there and
    /// nothing is at its place now. Opening it there would start an empty repository beside the one kept, so it is
    /// refused until an administrator moves the directory or changes the row; nothing is moved on its own, since the
    /// old place may be any directory under the runtime.
    fn moved_from(&self, local_path: Option<&str>, path: &Path) -> Option<PathBuf> {
        let name = local_path.map(str::trim).filter(|name| !name.is_empty())?;
        if Path::new(name).is_absolute() || name.starts_with("git/") || path.exists() {
            return None;
        }
        let old = moqui_lib::write_root::name_under(&self.inner.runtime_dir, name).ok()?;
        old.is_dir().then_some(old)
    }

    /// The `GitRepository` row of `repository_id`.
    pub(crate) fn definition(&self, repository_id: &str) -> Result<Definition, Error> {
        let _rows = rows_guard();
        let entity = self.entity()?;
        let row = entity
            .find(GIT_REPOSITORY)?
            .eq("repositoryId", Value::string(repository_id))
            .one()?
            .ok_or_else(|| {
                Error::of_kind(
                    ErrorKind::NotFound,
                    format!("git repository {repository_id} is not defined (no moqui.resource.GitRepository row)"),
                )
            })?;
        let kind = RepositoryKind::parse(repository_id, &text(row.get("repositoryKind")).unwrap_or_default())?;
        let state = entity
            .find(GIT_REPOSITORY_STATE)?
            .eq("repositoryId", Value::string(repository_id))
            .one()?;
        if let Some(updated) = state.as_ref().and_then(|state| millis(state.get("lastUpdateDate"))) {
            self.note_update(repository_id, updated);
        }
        let local_path = text(row.get("localPath"));
        // a db repository is in the database: a localPath only says where an export goes, so a refused one is no
        // place of it, and the repository stays readable, its export under runtime/git/<id>
        let path = match self.path_of(repository_id, local_path.clone()) {
            Err(err) if kind == RepositoryKind::Db => {
                let fallback = self.path_of(repository_id, None)?;
                log_once(repository_id, || {
                    tracing::error!(
                        "{err}; db git repository {repository_id} exports to {} instead",
                        fallback.display()
                    );
                });
                fallback
            }
            path => path?,
        };
        if kind != RepositoryKind::Db {
            if let Some(old) = self.moved_from(local_path.as_deref(), &path) {
                let message = format!(
                    "git repository {repository_id}'s localPath {} was under the runtime directory ({}) and is now a \
                     name under runtime/git ({}), where nothing is yet: move the directory there, or change the row's \
                     localPath to git/<name> of where it is, before the repository is opened",
                    local_path.as_deref().unwrap_or_default(),
                    old.display(),
                    path.display()
                );
                log_once(repository_id, || tracing::error!("{message}"));
                return Err(Error::new(message));
            }
        }
        Ok(Definition {
            id: repository_id.to_string(),
            kind,
            remote_url: text(row.get("remoteUrl")),
            branch: text(row.get("branch")).unwrap_or_else(|| DEFAULT_BRANCH.to_string()),
            branch_explicit: text(row.get("branch")).is_some(),
            path,
            credentials: fs::Credentials {
                username: text(row.get("username")),
                token: text(row.get("accessToken")),
            },
            archived: text(row.get("archivedDate")).is_some(),
            network: text(row.get("forkNetworkId")),
            fetching: Fetching::of(&row, state.as_ref()),
        })
    }

    fn open(&self, definition: Definition) -> Result<Repo, Error> {
        let store: Box<dyn GitStore> = match definition.kind {
            RepositoryKind::Remote => {
                if !definition.path.join("HEAD").is_file() {
                    return Err(Error::of_kind(
                        ErrorKind::Conflict,
                        format!(
                        "git repository {} has not been fetched yet (org.moqui.git.GitServices.fetch#GitRepository)",
                        definition.id
                    ),
                    ));
                }
                Box::new(fs::FsStore::open(&definition.path)?)
            }
            RepositoryKind::Local => {
                // made with the first use of it, never in the place of one that had content
                self.directory_is_there(&definition)?;
                let store = fs::FsStore::init(&definition.path, &definition.branch)?;
                if definition.is_fork() && store.lacks_borrowed() {
                    return Err(there::parent_not_there(&definition.id));
                }
                Box::new(store)
            }
            RepositoryKind::Db => Box::new(db::DbStore::of(self.entity()?, &definition, self.objects())),
        };
        Ok(Repo { definition, store })
    }

    /// The lock writers of `repository_id` take turns on.
    fn lock_of(&self, repository_id: &str) -> Arc<Mutex<()>> {
        Arc::clone(
            moqui_lib::sync::lock(&self.inner.locks)
                .entry(repository_id.to_string())
                .or_default(),
        )
    }

    /// The open repository. One on disk is looked at each time it is asked for: where its directory is no longer the one
    /// that was opened it is opened anew, by the rules of [`there`].
    fn repo(&self, repository_id: &str) -> Result<Arc<Repo>, Error> {
        let kept = moqui_lib::sync::read(&self.inner.repos).get(repository_id).cloned();
        if let Some(kept) = kept {
            if kept.store.still_there().is_ok() {
                return Ok(kept);
            }
            let mut repos = moqui_lib::sync::write(&self.inner.repos);
            if repos.get(repository_id).is_some_and(|repo| Arc::ptr_eq(repo, &kept)) {
                repos.remove(repository_id);
                there::tell_again(repository_id);
            }
        }
        let forgets = moqui_lib::sync::lock(&self.inner.changing).forgets;
        let repo = Arc::new(self.open(self.definition(repository_id)?)?);
        // a transaction cache frame answers a find by key with the row it read before (most service transactions are
        // one, `service-facade@tx-cache`), which another thread can have changed and committed since: that row is this
        // transaction's alone
        let own_row = self.entity()?.transactions_for(GIT_REPOSITORY)?.cache_frame().is_some();
        // kept only when no row changed since the row was read and none is changing now; the changing lock is held
        // while it is kept, so a forget cannot come between the check and the insert
        let changing = moqui_lib::sync::lock(&self.inner.changing);
        if !own_row && changing.forgets == forgets && !changing.rows.contains_key(repository_id) {
            moqui_lib::sync::write(&self.inner.repos).insert(repository_id.to_string(), Arc::clone(&repo));
        }
        Ok(repo)
    }

    /// Forget an open repository, so its row is read again: after the row changed, or a service replaced its storage.
    /// In a transaction the row's change is seen by other threads only once it commits, and one of them can read
    /// the row before that and keep it open as it was (a default branch switched for a commit, then the commit made
    /// on the old one): until the transaction ends the repository is not kept open, and it is forgotten again then.
    pub fn refresh(&self, repository_id: &str) {
        let transactions = self
            .entity()
            .ok()
            .and_then(|entity| entity.transactions_for(GIT_REPOSITORY).ok())
            .filter(|transactions| transactions.in_transaction());
        {
            let mut changing = moqui_lib::sync::lock(&self.inner.changing);
            changing.forgets += 1;
            if transactions.is_some() {
                *changing.rows.entry(repository_id.to_string()).or_insert(0) += 1;
            }
            moqui_lib::sync::write(&self.inner.repos).remove(repository_id);
        }
        let Some(transactions) = transactions else {
            return;
        };
        let (committed, rolled_back) = (self.clone(), self.clone());
        let (commit_id, rollback_id) = (repository_id.to_string(), repository_id.to_string());
        // only one of the two runs; a hook that cannot be added leaves the repository uncached (slower, not wrong)
        let added = transactions.on_commit(move || committed.ended(&commit_id)).is_ok()
            && transactions
                .on_rollback(move || rolled_back.ended(&rollback_id))
                .is_ok();
        if !added {
            tracing::warn!(
                repository = repository_id,
                "git repository row change: no transaction end hook"
            );
        }
    }

    /// A transaction that changed the row of `repository_id` ended: forget the repository once more.
    fn ended(&self, repository_id: &str) {
        let mut changing = moqui_lib::sync::lock(&self.inner.changing);
        if let Some(count) = changing.rows.get_mut(repository_id) {
            *count -= 1;
            if *count == 0 {
                changing.rows.remove(repository_id);
            }
        }
        changing.forgets += 1;
        moqui_lib::sync::write(&self.inner.repos).remove(repository_id);
    }

    fn located(&self, location: &str) -> Result<(Arc<Repo>, Vec<String>), Error> {
        let (repository_id, path) = parse_location(location)?;
        Ok((self.repo(&repository_id)?, path))
    }

    /// The current user as a commit author: the `UserAccount` name and email, else the username, else `moqui`.
    fn author(&self) -> Author {
        self.author_of(moqui_core::user::current_user_id().ok().flatten(), true)
    }

    /// A user as a commit author, by their `UserAccount` (the author of a squash commit, say).
    pub(crate) fn author_for_user(&self, user_id: &str) -> Author {
        self.author_of(Some(user_id.to_string()), false)
    }

    /// A user as a commit author, by their `UserAccount`; `current` falls back to the current username.
    fn author_of(&self, user_id: Option<String>, current: bool) -> Author {
        let _rows = rows_guard();
        let account = user_id.as_ref().and_then(|user_id| {
            let entity = self.entity().ok()?;
            entity
                .find("moqui.security.UserAccount")
                .ok()?
                .eq("userId", Value::string(user_id))
                .one()
                .ok()
                .flatten()
        });
        let field = |name: &str| account.as_ref().and_then(|row| text(row.get(name)));
        let username = field("username").or_else(|| {
            if current {
                moqui_core::user::current_username().ok().flatten()
            } else {
                user_id.clone()
            }
        });
        Author {
            name: field("userFullName")
                .or_else(|| username.clone())
                .unwrap_or_else(|| "moqui".to_string()),
            email: field("emailAddress")
                .unwrap_or_else(|| format!("{}@localhost", username.as_deref().unwrap_or("moqui"))),
            user_id,
            seconds: None,
        }
    }

    /// The author of the commits a write makes now: the version author set around the write
    /// ([`moqui_core::context::with_version_author`]), with its date, else the committer (the current user).
    fn version_author(&self, committer: &Author) -> Author {
        match moqui_core::context::version_author() {
            Some(set) => {
                let mut author = match set.user_id {
                    Some(user_id) => self.author_of(Some(user_id), false),
                    None => committer.clone(),
                };
                author.seconds = set.date.map(|millis| millis.div_euclid(1000));
                author
            }
            None => committer.clone(),
        }
    }

    fn writable(repo: &Repo, location: &str) -> Result<(), Error> {
        // the facade cuts a location at its first '#' (a version), so a write there would change another file
        // (SEC-PFS-82); the facade refuses it too, and this covers a call that reaches the provider directly
        if location.contains('#') {
            return Err(Error::of_kind(
                ErrorKind::BadRequest,
                format!("a git file is not written at a location with '#' in it: {location}"),
            ));
        }
        if repo.definition.kind == RepositoryKind::Remote {
            return Err(Error::of_kind(
                ErrorKind::Conflict,
                format!(
                    "git repository {} is a read-only mirror: {location}",
                    repo.definition.id
                ),
            ));
        }
        if repo.definition.archived {
            return Err(Error::of_kind(
                ErrorKind::Conflict,
                format!(
                    "git repository {} is archived and read only: {location}",
                    repo.definition.id
                ),
            ));
        }
        Ok(())
    }

    /// Commit on the repository's branch, under its lock, and remember the new head on its row.
    fn commit(
        &self,
        repo: &Repo,
        edits: impl FnMut(Option<&ops::CommitInfo>) -> Result<Option<(Vec<Edit>, String)>, Error>,
    ) -> Result<Option<ObjectId>, Error> {
        // the lease before this process's lock, so no writer holds the lock while it waits on another member
        let shared = self.shared_turn(&repo.definition.id, repo.definition.kind)?;
        let lock = self.lock_of(&repo.definition.id);
        let _turn = moqui_lib::sync::lock(&lock);
        // the row as it is now: archived or deleted since the repository was opened, nothing is written
        self.still_writable(&repo.definition.id)?;
        // the refs before, only when a gitECA rule listens for writes
        let pre = events::pre_listening("write");
        let prior = if pre || moqui_core::service::git_eca::listening_after("write") {
            repo.store.list_refs("refs/").ok()
        } else {
            None
        };
        let origin = events::UpdateOrigin {
            source: "write",
            transport: "internal",
            user_id: moqui_core::user::current_user_id().ok().flatten(),
            ..Default::default()
        };
        let name = ops::branch_ref(&repo.definition.branch);
        let committer = self.author();
        let author = self.version_author(&committer);
        let store = repo.store.as_ref();
        // still this member's to write, now (fencing: lease.rs)
        lease::check(shared.as_ref())?;
        let made = ops::commit_as(
            store,
            &repo.definition.branch,
            &author,
            &committer,
            edits,
            // the pre events of the branch's move: a rule's refusal is the write's error, and the branch stays
            |old, new| {
                if !pre {
                    return Ok(());
                }
                let reference = events::RefUpdate {
                    name: name.clone(),
                    old,
                    new: Some(new),
                    change_type: if old.is_some() { "update" } else { "create" }.to_string(),
                };
                events::pre_check(
                    store,
                    &repo.definition.id,
                    &repo.definition.branch,
                    &origin,
                    prior.as_deref().unwrap_or_default(),
                    &reference,
                )
            },
        )?;
        if let Some(id) = made {
            self.log_protected_write(repo, id);
            self.remember_head(&repo.definition.id, Some(id));
            if let Some(prior) = prior {
                let old = prior
                    .iter()
                    .find(|(candidate, _)| *candidate == name)
                    .map(|(_, id)| *id);
                let change = store::RefChange {
                    name,
                    old,
                    new: Some(id),
                };
                self.record_update(&repo.definition.id, &origin, repo.store.as_ref(), &prior, &[change]);
            }
        }
        Ok(made)
    }

    fn note_update(&self, repository_id: &str, millis: i64) {
        let mut updated = moqui_lib::sync::lock(&self.inner.updated);
        let entry = updated.entry(repository_id.to_string()).or_insert(millis);
        *entry = (*entry).max(millis);
    }

    /// When a repository's refs last changed here, or as its row last said.
    fn last_update(&self, repository_id: &str) -> Option<i64> {
        moqui_lib::sync::lock(&self.inner.updated).get(repository_id).copied()
    }

    /// Set `headCommitId` and `lastUpdateDate` on a repository's state (`GitRepositoryState`). A failure is logged: the
    /// commit, push or fetch it describes already happened.
    fn remember_head(&self, repository_id: &str, head: Option<ObjectId>) {
        self.remember_head_and(repository_id, head, |_| {});
    }

    /// [`Self::remember_head`] with the other fields `more` sets.
    fn remember_head_and(&self, repository_id: &str, head: Option<ObjectId>, more: impl FnOnce(&mut EntityValue)) {
        self.write_row(repository_id, |row| {
            row.set(
                "headCommitId",
                head.map_or(Value::Null, |id| Value::string(id.to_string())),
            );
            more(row);
        });
    }

    /// Record a fetch of the mirror `definition` on its state: when it was, and how it ended. One that failed counts
    /// toward the wait before the next.
    fn remember_fetch(&self, definition: &Definition, head: Option<ObjectId>, outcome: &Result<Option<String>, &str>) {
        self.remember_head_and(&definition.id, head, |row| {
            row.set("lastFetchDate", moqui_core::user::now_effective_value());
            // what a rule declined is the fetch's error, though the rest was fetched
            let error = match outcome {
                Ok(declined) => declined.as_deref(),
                Err(error) => Some(*error),
            };
            row.set("lastFetchError", error.map_or(Value::Null, Value::string));
            if outcome.is_ok() {
                row.set("fetchFailCount", Value::I64(0));
                row.set("fetchedDepth", Value::I64(definition.fetching.depth.unwrap_or(0)));
            } else {
                row.set(
                    "fetchFailCount",
                    Value::I64(definition.fetching.fail_count.saturating_add(1)),
                );
            }
        });
    }

    /// The remote's default branch becomes that of a mirror that follows it.
    fn follow_remote_branch(&self, definition: &Definition, branch: &str) {
        if definition.branch != branch || !definition.branch_explicit {
            self.set_default_branch(&definition.id, branch);
        }
        if definition.fetching.remote_branch.as_deref() != Some(branch) {
            self.write_row(&definition.id, |row| row.set("remoteBranch", Value::string(branch)));
        }
    }

    /// Set only `lastUpdateDate`: refs changed, the default branch did not.
    fn remember_update(&self, repository_id: &str) {
        self.write_row(repository_id, |_| {});
    }

    /// Name the default branch of a repository whose row named none, after the first push to it or the first fetch of a
    /// mirror: the branch on the repository's row (its configuration), the change on its state.
    fn set_default_branch(&self, repository_id: &str, branch: &str) {
        let named = (|| -> Result<(), Error> {
            let _rows = rows_guard();
            let entity = self.entity()?;
            let mut row = EntityValue::make(&entity, GIT_REPOSITORY)?;
            row.set("repositoryId", Value::string(repository_id));
            row.set("branch", Value::string(branch));
            row.update(&entity)?;
            Ok(())
        })();
        if let Err(err) = named {
            tracing::error!(
                repository = repository_id,
                "cannot name the default branch {branch}: {err}"
            );
        }
        self.write_row(repository_id, |_| {});
        if let Ok(definition) = self.definition(repository_id) {
            if definition.kind != RepositoryKind::Db {
                if let Err(err) = fs::set_head(&definition.path, branch) {
                    tracing::error!(repository = repository_id, "cannot point HEAD at {branch}: {err}");
                }
            }
        }
        self.refresh(repository_id);
    }

    /// Run `body`, which records the outcome of a fetch or push on a repository's row, in a transaction of its own: the
    /// service that ran it adds the error, and its own transaction is rolled back. A failure is logged.
    fn kept(&self, repository_id: &str, body: impl FnOnce()) {
        let transactions = match self
            .entity()
            .and_then(|entity| Ok(entity.transactions_for(GIT_REPOSITORY)?))
        {
            Ok(transactions) => transactions,
            Err(err) => {
                tracing::error!(
                    repository = repository_id,
                    "cannot record the git repository outcome: {err}"
                );
                return;
            }
        };
        let ran = transactions.run(moqui_core::transaction::TransactionAttribute::ForceNew, None, || {
            body();
            Ok(())
        });
        if let Err(err) = ran {
            tracing::error!(
                repository = repository_id,
                "cannot record the git repository outcome: {err}"
            );
        }
    }

    /// Write `fields` and `lastUpdateDate` on a repository's state (`GitRepositoryState`, made when missing), never
    /// its row: a push, fetch or collection does not change the configuration a person keeps (D4).
    fn write_row(&self, repository_id: &str, fields: impl FnOnce(&mut EntityValue)) {
        let now = jiff::Timestamp::now().as_millisecond();
        self.note_update(repository_id, now);
        let _rows = rows_guard();
        let outcome = (|| -> Result<(), Error> {
            let entity = self.entity()?;
            let mut row = EntityValue::make(&entity, GIT_REPOSITORY_STATE)?;
            row.set("repositoryId", Value::string(repository_id));
            row.set("lastUpdateDate", moqui_core::user::now_value());
            fields(&mut row);
            row.create_or_update(&entity)?;
            Ok(())
        })();
        if let Err(err) = outcome {
            tracing::error!(
                repository = repository_id,
                "cannot record the git repository head: {err}"
            );
        }
    }

    fn head(repo: &Repo) -> Result<Option<ops::CommitInfo>, Error> {
        ops::head(repo.store.as_ref(), &repo.definition.branch)
    }

    /// The commit a version name names: a full id, or a prefix of at least 7 hex digits of one of the file's versions.
    fn commit_named(&self, repo: &Repo, path: &[String], name: &str) -> Result<Option<ObjectId>, Error> {
        let name = name.trim();
        if name.len() == 40 {
            // by its id only when a ref of this repository reaches it: the store may be a fork network's
            return match ObjectId::from_hex(name.as_bytes()) {
                Ok(id) if self.reachable(repo, &id)? => Ok(Some(id)),
                _ => Ok(None),
            };
        }
        if name.len() < 7 || !name.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Ok(None);
        }
        let versions = self.file_versions(repo, path)?;
        let mut found = versions
            .iter()
            .map(|(version, _)| version)
            .filter(|version| version.version_name.starts_with(name));
        match (found.next(), found.next()) {
            (Some(version), None) => Ok(ObjectId::from_hex(version.version_name.as_bytes()).ok()),
            _ => Ok(None),
        }
    }

    /// The blob the file at `path` had in the version `name`, at the path it had then (before a move, its old path).
    fn version_blob(&self, repo: &Repo, path: &[String], name: &str) -> Result<Option<ObjectId>, Error> {
        let Some(id) = self.commit_named(repo, path, name)? else {
            return Ok(None);
        };
        let id = id.to_string();
        Ok(self
            .file_versions(repo, path)?
            .into_iter()
            .find(|(version, _)| version.version_name == id)
            .map(|(_, version)| version.blob))
    }

    fn history(&self, location: &str) -> Result<Vec<ResourceVersion>, Error> {
        let (repo, path) = self.located(location)?;
        Ok(self
            .file_versions(&repo, &path)?
            .into_iter()
            .map(|(version, _)| version)
            .collect())
    }

    /// The versions of the file at `path` from the branch's path index, newest first, each with the path and blob the
    /// file had in it (an older version can be at the path the file was moved from).
    fn file_versions(&self, repo: &Repo, path: &[String]) -> Result<Vec<(ResourceVersion, index::FileVersion)>, Error> {
        let Some(head) = Self::head(repo)? else {
            return Ok(Vec::new());
        };
        let joined = path.join("/");
        self.indexed(repo, &head, |index, at| index.versions(at, &joined))
    }

    /// The path index kept under `name`: a branch, or `@<commitId>` for a commit on none. One for all who ask at once.
    fn index_of(&self, repo: &Repo, name: &str) -> (String, Arc<SharedIndex>) {
        let key = format!("{}\n{name}", repo.definition.id);
        let mut indexes = moqui_lib::sync::lock(&self.inner.indexes);
        let index = indexes.get(&key).unwrap_or_else(|| {
            let index = Arc::new(SharedIndex::default());
            indexes.insert(key.clone(), Arc::clone(&index));
            index
        });
        (key, index)
    }

    /// Bring an index to `head` within `wait`, and tell the cache its size; false when there was not time.
    fn bring_index(
        &self,
        repo: &Repo,
        (key, index): &(String, Arc<SharedIndex>),
        head: &ObjectId,
        base: Option<&SharedIndex>,
        until: Instant,
    ) -> Result<bool, Error> {
        let before = index.bytes();
        let ready = index.bring(repo.store.as_ref(), head, base, &self.inner.index_builds, until);
        let bytes = index.bytes();
        if bytes != before {
            // more than the whole cache may hold is one with an unfinished build beside it
            moqui_lib::sync::lock(&self.inner.indexes).insert_sized(
                key.clone(),
                Arc::clone(index),
                bytes.min(INDEX_BYTES),
            );
        }
        ready
    }

    /// Run `query` on the path index of the repository's branch and the position of `head` in it: the index is built on
    /// first use, extended when the branch moved forward, rebuilt when it was replaced. An error when it is not ready
    /// after [`INDEX_WAIT_HISTORY`]: a history is whole or not given.
    fn indexed<T>(
        &self,
        repo: &Repo,
        head: &ops::CommitInfo,
        query: impl FnOnce(&BranchIndex, usize) -> T,
    ) -> Result<T, Error> {
        let index = self.index_of(repo, &repo.definition.branch);
        self.bring_index(repo, &index, &head.id, None, Instant::now() + INDEX_WAIT_HISTORY)?;
        index.1.read(&head.id, query).ok_or_else(|| {
            Error::new(format!(
                "the history of git repository {} is long and is still being read; ask again in a while",
                repo.definition.id
            ))
        })
    }

    /// The last commit that changed each of `paths` on the first-parent line of `head`, which is on the branch `branch`
    /// (`None`: a commit named by its id), from the path index. All are `None` when the index is not ready within `wait`:
    /// what it is asked for (a date, the columns of a file list) is left out then, and the next call goes on with it.
    fn last_changes(
        &self,
        repo: &Repo,
        branch: Option<&str>,
        head: &ObjectId,
        paths: &[String],
        wait: Duration,
    ) -> Result<Vec<Option<Arc<index::IndexedCommit>>>, Error> {
        let until = Instant::now() + wait;
        let none = || vec![None; paths.len()];
        let main = self.index_of(repo, &repo.definition.branch);
        if branch == Some(repo.definition.branch.as_str()) {
            self.bring_index(repo, &main, head, None, until)?;
            return Ok(main
                .1
                .read(head, |index, at| index.last_changes(at, paths))
                .unwrap_or_else(none));
        }
        // a commit on the default branch's line is in its index, and another one joins that line somewhere
        if let Some(main_head) = Self::head(repo)? {
            if !self.bring_index(repo, &main, &main_head.id, None, until)? {
                return Ok(none());
            }
        }
        if let Some(found) = main.1.read(head, |index, at| index.last_changes(at, paths)) {
            return Ok(found);
        }
        let own = self.index_of(repo, &branch.map_or_else(|| format!("@{head}"), str::to_string));
        self.bring_index(repo, &own, head, Some(&main.1), until)?;
        let Some((mut found, joins)) = own
            .1
            .read(head, |index, at| (index.last_changes(at, paths), index.joins))
        else {
            return Ok(none());
        };
        let older: Vec<usize> = (0..paths.len()).filter(|slot| found[*slot].is_none()).collect();
        if let Some(joins) = joins.filter(|_| !older.is_empty()) {
            let asked: Vec<String> = older.iter().map(|slot| paths[*slot].clone()).collect();
            if let Some(lasts) = main.1.read(&joins, |index, at| index.last_changes(at, &asked)) {
                for (slot, last) in older.into_iter().zip(lasts) {
                    found[slot] = last;
                }
            }
        }
        Ok(found)
    }

    /// [`Self::last_changes`] of one path on the repository's branch.
    fn last_change_of(
        &self,
        repo: &Repo,
        head: &ops::CommitInfo,
        path: String,
    ) -> Result<Option<Arc<index::IndexedCommit>>, Error> {
        let branch = Some(repo.definition.branch.as_str());
        Ok(self
            .last_changes(repo, branch, &head.id, &[path], INDEX_WAIT_CHANGE)?
            .pop()
            .flatten())
    }

    /// Apply a change set as one commit on the branch: each change against the tree the changes before it made, a
    /// change that cannot apply (a move of nothing, a write onto a directory) reported and left out.
    fn apply_change_set(
        &self,
        root: &str,
        changes: &[ResourceChange],
        message: Option<&str>,
    ) -> Result<ChangeSetOutcome, Error> {
        let (repo, root_path) = self.located(root)?;
        Self::writable(&repo, root)?;
        let store = repo.store.as_ref();
        let full = |path: &str| -> Vec<String> {
            root_path
                .iter()
                .cloned()
                .chain(path.split('/').map(str::to_string))
                .collect()
        };
        let mut blobs = Vec::with_capacity(changes.len());
        for change in changes {
            blobs.push(match change {
                // a file the attributes keep in LFS is an LFS object behind a pointer, as for a single write
                ResourceChange::Write { path, bytes } => {
                    Some(self.store_file(&repo, &full(path), lfs_files::FileContent::Bytes(bytes))?)
                }
                ResourceChange::WriteFrom { path, content, .. } => {
                    let content = lfs_files::FileContent::Source(Arc::clone(&content.0));
                    Some(self.store_file(&repo, &full(path), content)?)
                }
                ResourceChange::MakeDirectory { .. } => Some(store.write(Kind::Blob, b"")?),
                _ => None,
            });
        }
        let message = message
            .map(str::trim)
            .filter(|message| !message.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| change_set_message(&root_path, changes));
        let mut outcome = ChangeSetOutcome::default();
        let made = self.commit(&repo, |head| {
            outcome = ChangeSetOutcome::default();
            let mut tree = head.map(|head| head.tree);
            let mut edits = Vec::new();
            let resolve = |tree: Option<ObjectId>, path: &[String]| -> Result<Option<_>, Error> {
                match tree {
                    Some(tree) => ops::resolve(store, &tree, path),
                    None => Ok(None),
                }
            };
            for (change, blob) in changes.iter().zip(&blobs) {
                let step = (|| -> Result<Vec<Edit>, Error> {
                    match change {
                        ResourceChange::Write { path, .. } | ResourceChange::WriteFrom { path, .. } => {
                            let at = full(path);
                            let blob = blob.ok_or_else(|| Error::new("no blob for a write"))?;
                            match resolve(tree, &at)? {
                                Some((mode, _)) if mode.is_tree() => {
                                    Err(Error::of_kind(ErrorKind::Conflict, format!("is a directory: {path}")))
                                }
                                Some((_, id)) if id == blob => Ok(Vec::new()),
                                Some((mode, _)) if mode.is_executable() => {
                                    Ok(vec![Edit::Put(at, EntryKind::BlobExecutable, blob)])
                                }
                                _ => Ok(vec![Edit::Put(at, EntryKind::Blob, blob)]),
                            }
                        }
                        ResourceChange::Delete { path } => {
                            let at = full(path);
                            Ok(match resolve(tree, &at)? {
                                Some(_) => vec![Edit::Remove(at)],
                                None => Vec::new(),
                            })
                        }
                        ResourceChange::Move { from, to } => {
                            let (from_at, to_at) = (full(from), full(to));
                            let Some((mode, id)) = resolve(tree, &from_at)? else {
                                return Err(Error::of_kind(
                                    ErrorKind::NotFound,
                                    format!("resource not found: {from}"),
                                ));
                            };
                            if resolve(tree, &to_at)?.is_some() {
                                return Err(Error::of_kind(ErrorKind::Conflict, format!("already exists: {to}")));
                            }
                            Ok(vec![Edit::Remove(from_at), Edit::Put(to_at, mode.kind(), id)])
                        }
                        ResourceChange::MakeDirectory { path } => {
                            let at = full(path);
                            match resolve(tree, &at)? {
                                Some((mode, _)) if mode.is_tree() => Ok(Vec::new()),
                                Some(_) => Err(Error::of_kind(
                                    ErrorKind::Conflict,
                                    format!("found file instead of directory: {path}"),
                                )),
                                None => {
                                    let blob = blob.ok_or_else(|| Error::new("no blob for a directory"))?;
                                    let mut keep = at;
                                    keep.push(".gitkeep".to_string());
                                    Ok(vec![Edit::Put(keep, EntryKind::Blob, blob)])
                                }
                            }
                        }
                    }
                })();
                match step {
                    Ok(step) => {
                        if !step.is_empty() {
                            tree = Some(ops::apply_edits(store, tree.as_ref(), &step)?);
                            edits.extend(step);
                        }
                        outcome.applied.push(change.path().to_string());
                    }
                    Err(err) => {
                        tracing::error!(root, path = change.path(), "change set change failed: {err}");
                        outcome
                            .failures
                            .push((change.path().to_string(), err.message().to_string()));
                    }
                }
            }
            if edits.is_empty() {
                return Ok(None);
            }
            Ok(Some((edits, message.clone())))
        })?;
        outcome.version_name = made.map(|id| id.to_string());
        Ok(outcome)
    }

    // ---- operations of org.moqui.git.GitServices ----

    /// The turn of a mirror's one fetch in this process: a second one is told so at once, as it would wait for the network
    /// and the malware scan of the first, on a worker, to fetch the same again.
    fn fetch_turn(&self, repository_id: &str) -> Result<FetchTurn, Error> {
        if !lock_set(&self.inner.fetching).insert(repository_id.to_string()) {
            return Err(Error::of_kind(
                ErrorKind::Conflict,
                format!("a fetch of git repository {repository_id} is running"),
            ));
        }
        Ok(FetchTurn(Arc::clone(&self.inner), repository_id.to_string()))
    }

    /// Fetch a `remote` repository's branches and tags into its mirror (created on the first fetch), and record the
    /// outcome on its state, in a transaction of its own: the refs have moved whatever becomes of the caller's, which may
    /// be past its time after a long fetch. The new head of its branch. Refused at once while another fetch of it runs.
    pub fn fetch(&self, repository_id: &str) -> Result<Option<String>, Error> {
        let definition = self.definition(repository_id)?;
        if definition.kind != RepositoryKind::Remote {
            return Err(Error::of_kind(ErrorKind::BadRequest, format!(
                "git repository {repository_id} is not a remote mirror; import#GitRepository copies from another repository"
            )));
        }
        // the mirror's first fetch makes its directory
        if !definition.path.join("HEAD").is_file() {
            self.may_make_on_disk(repository_id)?;
        }
        let url = definition
            .remote_url
            .clone()
            .ok_or_else(|| Error::new(format!("git repository {repository_id} has no remoteUrl")))?;
        if self.entity()?.sim_active() {
            return Err(Error::new(format!(
                "fetch of git repository {repository_id} denied because sim mode is active"
            )));
        }
        moqui_core::entity::fence::check_effect(
            moqui_core::entity::fence::Effect::RemoteCall,
            &format!("fetch of git repository {repository_id}"),
        )?;
        let origin = events::UpdateOrigin {
            source: "fetch",
            transport: "internal",
            user_id: moqui_core::user::current_user_id().ok().flatten(),
            no_events: definition.fetching.mirror_set.is_some(),
            ..Default::default()
        };
        let options = definition.mirror_options()?;
        // the pre events of source fetch, when a rule listens: on the fetched objects, before a branch or tag moves
        let mut gate = |store: &fs::FsStore, before: &[(String, ObjectId)], changes: &[store::RefChange]| {
            let refs: Vec<events::RefUpdate> = changes
                .iter()
                .map(|change| events::RefUpdate {
                    name: change.name.clone(),
                    old: change.old,
                    new: change.new,
                    change_type: events::change_type(store, change.old, change.new).to_string(),
                })
                .collect();
            let candidates: Vec<usize> = (0..refs.len()).collect();
            let decided = events::pre_receive(
                store,
                repository_id,
                &definition.branch,
                &origin,
                before,
                &refs,
                &candidates,
            );
            for message in &decided.messages {
                moqui_core::context::ExecutionContext::with_current(|ec| ec.message().add_message(message.clone()));
            }
            match decided.refused {
                Some(reason) => candidates.into_iter().map(|index| (index, reason.clone())).collect(),
                None => decided.refused_refs.into_iter().collect(),
            }
        };
        let _fetch = self.fetch_turn(repository_id)?;
        // a repository made in the caller's transaction is not there for another one yet; asked before the refresh below,
        // which counts as a change of it
        let made_now = moqui_lib::sync::lock(&self.inner.changing)
            .rows
            .contains_key(repository_id);
        let outcome = {
            // the lease before this process's lock, so no writer holds the lock while it waits on another member
            let shared = self.shared_turn(repository_id, definition.kind)?;
            let lock = self.lock_of(repository_id);
            let _turn = moqui_lib::sync::lock(&lock);
            lease::check(shared.as_ref())?;
            // a mirror's URL may be a drive manager's, who is not the instance's administrator: the fetch connects
            // only to a public address (an https host's, an ssh host's pinned), unless webhook-private-network allows
            // internal ones, as for a push mirror or an import (SEC-BOS-90)
            let _deny = (!mirror::private_network()).then(fs::deny_internal);
            fs::fetch(
                &definition.path,
                &url,
                &definition.branch,
                &definition.credentials,
                Some(&options),
                if !origin.no_events && events::pre_listening("fetch") {
                    Some(&mut gate)
                } else {
                    None
                },
                // and again right before the refs move, after the long network read
                &|| lease::check(shared.as_ref()),
            )
            // the mirror's remoteUrl and token are its configuration: what the remote refuses or lacks is a fault
            .map_err(|err| err.with_kind(ErrorKind::General))
        };
        self.refresh(repository_id);
        match outcome {
            Ok(fetched) => {
                if !fetched.changes.is_empty() {
                    tracing::info!(
                        repository = repository_id,
                        "fetch changed {} refs: {}",
                        fetched.changes.len(),
                        fetched
                            .changes
                            .iter()
                            .map(|change| change.name.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                }
                // what a rule refused stays as it was: the fetch's error, kept on the row, beside what did move
                let declined = (!fetched.refused.is_empty()).then(|| {
                    let refs: Vec<String> = fetched
                        .refused
                        .iter()
                        .map(|(name, reason)| format!("{name}: {reason}"))
                        .collect();
                    format!("declined: {}", refs.join("; "))
                });
                let record = || {
                    self.remember_fetch(&definition, fetched.head, &Ok(declined.clone()));
                    if let Some(branch) = &fetched.default_branch {
                        self.follow_remote_branch(&definition, branch);
                    }
                    if let Ok(repo) = self.repo(repository_id) {
                        self.record_update(
                            repository_id,
                            &origin,
                            repo.store.as_ref(),
                            &fetched.before,
                            &fetched.changes,
                        );
                    }
                };
                if made_now {
                    record();
                } else {
                    self.kept(repository_id, record);
                }
                if let Some(declined) = declined {
                    return Err(Error::new(declined));
                }
                Ok(fetched.head.map(|id| id.to_string()))
            }
            Err(err) => {
                // a head that cannot be read stays as it is recorded
                let current = fs::FsStore::open(&definition.path)
                    .and_then(|store| store.read_ref(&ops::branch_ref(&definition.branch)))
                    .or_else(|_| self.recorded_head(repository_id))
                    .unwrap_or_default();
                self.kept(repository_id, || {
                    self.remember_fetch(&definition, current, &Err(err.message()));
                });
                Err(err)
            }
        }
    }

    /// Make a repository ready: create the bare repository of a `local` kind, fetch a `remote` one. A `db` repository
    /// needs nothing. What was done, for the message.
    pub fn init(&self, repository_id: &str) -> Result<String, Error> {
        let definition = self.definition(repository_id)?;
        let done = match definition.kind {
            RepositoryKind::Local => {
                let existed = self.directory_is_there(&definition)?;
                fs::FsStore::init(&definition.path, &definition.branch)?;
                if existed {
                    format!(
                        "git repository {repository_id} is already at {}",
                        definition.path.display()
                    )
                } else {
                    format!(
                        "created bare git repository {repository_id} at {}",
                        definition.path.display()
                    )
                }
            }
            RepositoryKind::Remote => {
                let head = self.fetch(repository_id)?;
                format!(
                    "fetched git repository {repository_id} at {}",
                    head.unwrap_or_else(|| "an empty branch".into())
                )
            }
            RepositoryKind::Db => format!("git repository {repository_id} is kept in the database; nothing to create"),
        };
        self.refresh(repository_id);
        Ok(done)
    }

    /// Write a `db` repository as a bare repository on disk (at `target`, or its `localPath`), with its branch and
    /// `HEAD`, so it can be cloned and pushed with the git command line. (path, objects written).
    pub fn export(&self, repository_id: &str, target: Option<&str>) -> Result<(PathBuf, usize), Error> {
        let definition = self.definition(repository_id)?;
        if definition.kind != RepositoryKind::Db {
            return Err(Error::of_kind(
                ErrorKind::BadRequest,
                format!(
                    "git repository {repository_id} is already on disk at {}",
                    definition.path.display()
                ),
            ));
        }
        let path = match target.map(str::trim).filter(|target| !target.is_empty()) {
            Some(target) if Path::new(target).is_absolute() => PathBuf::from(target),
            Some(target) => self.inner.runtime_dir.join(target),
            None => definition.path.clone(),
        };
        let repo = self.repo(repository_id)?;
        let lock = self.lock_of(repository_id);
        let _turn = moqui_lib::sync::lock(&lock);
        let target = fs::FsStore::init(&path, &definition.branch)?;
        let Some(head) = Self::head(&repo)? else {
            return Ok((path, 0));
        };
        let haves: Vec<ObjectId> = target.list_refs("refs/")?.into_iter().map(|(_, id)| id).collect();
        let count = server::copy_objects(
            repo.store.as_ref(),
            &target,
            head.id,
            &haves,
            &self.scratch("export", repository_id),
        )?;
        let name = ops::branch_ref(&definition.branch);
        let current = target.read_ref(&name)?;
        if !target.compare_and_set_ref(&name, current, head.id)? {
            return Err(Error::of_kind(
                ErrorKind::Conflict,
                format!(
                    "branch {} of {} moved during the export",
                    definition.branch,
                    path.display()
                ),
            ));
        }
        fs::set_head(&path, &definition.branch)?;
        Ok((path, count))
    }

    /// Copy a repository's branch into a `db` repository: from `source` (a `git://` repository id, a bare or
    /// non-bare repository directory, or a URL fetched into a scratch directory under `runtime/tmp`), else from the
    /// repository's `remoteUrl`. The branch is replaced, in one transaction, begun after the network and the malware scan
    /// when the caller has none. (new head, objects copied).
    pub fn import(&self, repository_id: &str, source: Option<&str>) -> Result<(String, usize), Error> {
        let definition = self.definition(repository_id)?;
        if definition.kind != RepositoryKind::Db {
            return Err(Error::of_kind(
                ErrorKind::BadRequest,
                format!("import is for db repositories; {repository_id} is not one"),
            ));
        }
        // a caller's source, which import_source_allowed checked; the repository's own remoteUrl is its administrator's
        let from_caller = source.map(str::trim).is_some_and(|source| !source.is_empty());
        let source = source
            .map(str::trim)
            .filter(|source| !source.is_empty())
            .map(str::to_string)
            .or_else(|| definition.remote_url.clone())
            .ok_or_else(|| {
                Error::of_kind(
                    ErrorKind::BadRequest,
                    format!("no source to import git repository {repository_id} from"),
                )
            })?;
        // removed when this ends, however it does
        let mut scratch = None;
        let (from, branch): (Box<dyn GitStore>, String) = if let Some(other) = source.strip_prefix("git://") {
            let other = other.trim_matches('/');
            if other == repository_id {
                return Err(Error::of_kind(
                    ErrorKind::BadRequest,
                    "a repository cannot be imported into itself",
                ));
            }
            let other = self.definition(other)?;
            let store: Box<dyn GitStore> = match other.kind {
                RepositoryKind::Db => Box::new(db::DbStore::of(self.entity()?, &other, self.objects())),
                _ => Box::new(fs::FsStore::open(&other.path)?),
            };
            (store, other.branch)
        } else if Path::new(&source).is_dir() {
            let path = Path::new(&source);
            let path = if path.join(".git").is_dir() {
                path.join(".git")
            } else {
                path.to_path_buf()
            };
            (Box::new(fs::FsStore::open(&path)?), definition.branch.clone())
        } else {
            if self.entity()?.sim_active() {
                return Err(Error::new(format!(
                    "import of {} denied because sim mode is active",
                    moqui_core::outbound::redacted(&source)
                )));
            }
            moqui_core::entity::fence::check_effect(
                moqui_core::entity::fence::Effect::RemoteCall,
                &format!("import of {}", moqui_core::outbound::redacted(&source)),
            )?;
            let path = self.inner.runtime_dir.join("tmp").join(format!(
                "git-import-{repository_id}-{}-{}",
                std::process::id(),
                jiff::Timestamp::now().as_millisecond()
            ));
            scratch = Some(Scratch(path.clone()));
            // an http(s) source connects only to a public address, as a mirror's fetch does, unless
            // webhook-private-network allows internal ones: a caller's was checked for one (import_source_allowed), and
            // a name that resolves to an internal address by now is refused. Another scheme is a TERMINAL_HOST or
            // GIT_REPOSITORY_ADMIN holder's, who may name an internal host.
            let _deny = (http_url(&source) && !mirror::private_network()).then(fs::deny_internal);
            // the token stored for the repository's remoteUrl goes only to that address: a caller's other source is
            // fetched with none, or its host would be offered the token once it asks (SEC-GIT-86)
            let own_remote = definition.remote_url.as_deref().map(str::trim) == Some(source.as_str());
            let no_credentials = fs::Credentials::default();
            let credentials = if from_caller && !own_remote {
                &no_credentials
            } else {
                &definition.credentials
            };
            // a source the caller named that is not there, or refuses, is their refusal; the repository's own
            // remoteUrl is its configuration, a fault
            fs::fetch(&path, &source, &definition.branch, credentials, None, None, &|| Ok(())).map_err(|err| {
                if from_caller {
                    err
                } else {
                    err.with_kind(ErrorKind::General)
                }
            })?;
            (Box::new(fs::FsStore::open(&path)?), definition.branch.clone())
        };
        // a branch missing from a source the caller named is their refusal; from the repository's own remoteUrl, its
        // administrator's to fix
        let missing = if from_caller {
            ErrorKind::NotFound
        } else {
            ErrorKind::General
        };
        // what came from another server is scanned before the repository has it
        if scratch.is_some() {
            self.scan_import(repository_id, from.as_ref(), &branch, &source)?;
        }
        let mut copied = None;
        let ran = self.entity()?.transactions_for(GIT_REPOSITORY)?.run(
            moqui_core::transaction::TransactionAttribute::UseOrBegin,
            Some(IMPORT_TIME),
            || {
                // the refusal keeps its kind, which the transaction's error has no place for
                let done = self.copy_branch(repository_id, &definition.branch, from.as_ref(), &branch, missing);
                let ended = done
                    .as_ref()
                    .map(|_| ())
                    .map_err(|err| moqui_lib::error::Error::new(err.message()));
                copied = Some(done);
                ended
            },
        );
        match (copied, ran) {
            (Some(Err(err)), _) => Err(err),
            (_, Err(err)) => Err(err.into()),
            (Some(done), Ok(())) => done,
            (None, Ok(())) => Err(Error::new(format!("the import into {repository_id} did not run"))),
        }
    }

    /// The malware scan of what an import fetched, before the repository has it.
    fn scan_import(&self, repository_id: &str, from: &dyn GitStore, branch: &str, source: &str) -> Result<(), Error> {
        let Some(head) = from.read_ref(&ops::branch_ref(branch))? else {
            return Ok(());
        };
        let haves = self.repo(repository_id)?.store.list_refs("refs/")?;
        let haves: Vec<ObjectId> = haves.into_iter().map(|(_, id)| id).collect();
        let place = format!("git import from {}", moqui_core::outbound::redacted(source));
        server::scan::scan_new(from, &[head], &haves, &place)
    }

    fn copy_branch(
        &self,
        repository_id: &str,
        branch: &str,
        from: &dyn GitStore,
        from_branch: &str,
        missing: ErrorKind,
    ) -> Result<(String, usize), Error> {
        let head = from
            .read_ref(&ops::branch_ref(from_branch))?
            .ok_or_else(|| Error::of_kind(missing, format!("the source has no branch {from_branch}")))?;
        let repo = self.repo(repository_id)?;
        // the lease before this process's lock, so no writer holds the lock while it waits on another member
        let shared = self.shared_turn(repository_id, repo.definition.kind)?;
        let lock = self.lock_of(repository_id);
        let _turn = moqui_lib::sync::lock(&lock);
        self.still_writable(repository_id)?;
        let haves: Vec<ObjectId> = repo.store.list_refs("refs/")?.into_iter().map(|(_, id)| id).collect();
        let count = server::copy_objects(
            from,
            repo.store.as_ref(),
            head,
            &haves,
            &self.scratch("import", repository_id),
        )?;
        let name = ops::branch_ref(branch);
        let prior = repo.store.list_refs("refs/")?;
        let current = repo.store.read_ref(&name)?;
        let origin = events::UpdateOrigin {
            source: "import",
            transport: "internal",
            user_id: moqui_core::user::current_user_id().ok().flatten(),
            ..Default::default()
        };
        if current != Some(head) {
            // the pre events, on the objects just copied and before the branch moves: a refusal is the import's error
            let reference = events::RefUpdate {
                name: name.clone(),
                old: current,
                new: Some(head),
                change_type: events::change_type(repo.store.as_ref(), current, Some(head)).to_string(),
            };
            events::pre_check(
                repo.store.as_ref(),
                repository_id,
                &repo.definition.branch,
                &origin,
                &prior,
                &reference,
            )?;
        }
        lease::check(shared.as_ref())?;
        if !repo.store.compare_and_set_ref(&name, current, head)? {
            return Err(Error::new(format!(
                "branch {branch} of {repository_id} moved during the import"
            )));
        }
        drop(_turn);
        self.remember_head(repository_id, Some(head));
        if current != Some(head) {
            let change = store::RefChange {
                name,
                old: current,
                new: Some(head),
            };
            self.record_update(repository_id, &origin, repo.store.as_ref(), &prior, &[change]);
        }
        Ok((head.to_string(), count))
    }
}

impl GitProvider {
    /// Commit the stored `blob` as the file at `path`, with `note` as the message (else `Create <path>` or `Update
    /// <path>`); nothing when the file is that blob already.
    fn put_file(
        &self,
        repo: &Repo,
        location: &str,
        path: &[String],
        blob: ObjectId,
        note: Option<&str>,
    ) -> Result<(), Error> {
        let shown = path.join("/");
        self.commit(repo, |head| {
            let existing = match head {
                Some(head) => ops::resolve(repo.store.as_ref(), &head.tree, path)?,
                None => None,
            };
            let kind = match existing {
                Some((mode, _)) if mode.is_tree() => {
                    return Err(Error::of_kind(
                        ErrorKind::Conflict,
                        format!("is a directory: {location}"),
                    ));
                }
                Some((_, id)) if id == blob => return Ok(None),
                Some((mode, _)) if mode.is_executable() => EntryKind::BlobExecutable,
                _ => EntryKind::Blob,
            };
            let verb = if existing.is_some() { "Update" } else { "Create" };
            let message = note
                .map(str::trim)
                .filter(|note| !note.is_empty())
                .map_or_else(|| format!("{verb} {shown}"), str::to_string);
            Ok(Some((vec![Edit::Put(path.to_vec(), kind, blob)], message)))
        })?;
        Ok(())
    }

    /// A new scratch directory under `runtime/tmp` for a copy of objects.
    fn scratch(&self, what: &str, repository_id: &str) -> PathBuf {
        static SCRATCHES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        self.inner.runtime_dir.join("tmp").join(format!(
            "git-{what}-{repository_id}-{}-{}",
            std::process::id(),
            SCRATCHES.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ))
    }
}

fn join(location: &str, name: &str) -> String {
    format!("{}/{name}", location.trim_end_matches('/'))
}

impl moqui_core::native::ResourceProvider for GitProvider {
    fn read_bytes(&self, location: &str) -> Result<Vec<u8>, Error> {
        let (repo, path) = self.located(location)?;
        let not_found = || Error::of_kind(ErrorKind::NotFound, format!("resource not found: {location}"));
        let head = Self::head(&repo)?.ok_or_else(not_found)?;
        match ops::resolve(repo.store.as_ref(), &head.tree, &path)? {
            Some((mode, blob)) if !mode.is_tree() => self.file_content(&repo, &blob),
            _ => Err(not_found()),
        }
    }

    /// The file at the branch head ([`GitProvider::open_blob`]).
    fn open(self: Arc<Self>, location: &str) -> Result<moqui_core::native::OpenedFile, Error> {
        let Some(stat) = self.stat(location)?.filter(|stat| stat.is_file) else {
            return Ok(None);
        };
        let (repo, path) = self.located(location)?;
        let Some(head) = Self::head(&repo)? else {
            return Ok(None);
        };
        let Some((_, blob)) = ops::resolve(repo.store.as_ref(), &head.tree, &path)?.filter(|(mode, _)| !mode.is_tree())
        else {
            return Ok(None);
        };
        // the size stat gave is the object's when the file is not in LFS, the one case open_blob uses it
        self.open_blob(repo, blob, Some(stat.size), stat.last_modified)
            .map(Some)
    }

    fn stat(&self, location: &str) -> Result<Option<ResourceStat>, Error> {
        let (repo, path) = self.located(location)?;
        let Some(head) = Self::head(&repo)? else {
            // an empty branch still has its root directory
            return Ok(path.is_empty().then_some(ResourceStat {
                is_file: false,
                size: 0,
                last_modified: None,
            }));
        };
        // the file's last change; the newest is when the refs last moved here, as a push of commits dated in the past,
        // or two saves within a second, still change what caches over git:// locations go by
        let joined = path.join("/");
        let changed = self.last_change_of(&repo, &head, joined)?;
        let changed = changed.map(|commit| (commit.info.id, commit.info.seconds));
        let head_millis = head.seconds.saturating_mul(1000);
        let last_modified = Some(match changed {
            Some((id, seconds)) if id != head.id => seconds.saturating_mul(1000),
            _ => self
                .last_update(&repo.definition.id)
                .map_or(head_millis, |updated| updated.max(head_millis)),
        });
        Ok(match ops::resolve(repo.store.as_ref(), &head.tree, &path)? {
            Some((mode, _)) if mode.is_tree() => Some(ResourceStat {
                is_file: false,
                size: 0,
                last_modified,
            }),
            Some((_, blob)) => Some(ResourceStat {
                is_file: true,
                size: self.file_size(&repo, &blob)?,
                last_modified,
            }),
            None => None,
        })
    }

    fn list(&self, location: &str) -> Result<Vec<ResourceEntry>, Error> {
        let (repo, path) = self.located(location)?;
        let Some(head) = Self::head(&repo)? else {
            return if path.is_empty() {
                Ok(Vec::new())
            } else {
                Err(Error::of_kind(
                    ErrorKind::BadRequest,
                    format!("not a directory: {location}"),
                ))
            };
        };
        match ops::resolve(repo.store.as_ref(), &head.tree, &path)? {
            Some((mode, tree)) if mode.is_tree() => Ok(ops::list(repo.store.as_ref(), &tree)?
                .into_iter()
                .map(|entry| ResourceEntry {
                    location: join(location, &entry.name),
                    name: entry.name,
                    is_file: entry.is_file,
                })
                .collect()),
            _ => Err(Error::of_kind(
                ErrorKind::BadRequest,
                format!("not a directory: {location}"),
            )),
        }
    }

    fn write_bytes(&self, location: &str, bytes: &[u8]) -> Result<(), Error> {
        self.write_bytes_noted(location, bytes, None)
    }

    /// A write is a commit whose message is the note, else `Create <path>` or `Update <path>`.
    fn write_bytes_noted(&self, location: &str, bytes: &[u8], note: Option<&str>) -> Result<(), Error> {
        let (repo, path) = self.located(location)?;
        Self::writable(&repo, location)?;
        if path.is_empty() {
            return Err(Error::of_kind(
                ErrorKind::BadRequest,
                format!("cannot write the root of a repository: {location}"),
            ));
        }
        let blob = self.store_file(&repo, &path, lfs_files::FileContent::Bytes(bytes))?;
        self.put_file(&repo, location, &path, blob, note)
    }

    /// A large file is stored as it is read (a content blob of a `db` repository), never all in memory.
    fn write_from(&self, location: &str, input: &mut dyn std::io::Read, size: Option<u64>) -> Result<(), Error> {
        let Some(size) = size else {
            let mut bytes = Vec::new();
            input
                .read_to_end(&mut bytes)
                .map_err(|err| Error::new(format!("reading the content for {location}: {err}")))?;
            return self.write_bytes(location, &bytes);
        };
        let (repo, path) = self.located(location)?;
        Self::writable(&repo, location)?;
        if path.is_empty() {
            return Err(Error::of_kind(
                ErrorKind::BadRequest,
                format!("cannot write the root of a repository: {location}"),
            ));
        }
        let blob = self.store_file(&repo, &path, lfs_files::FileContent::Stream(input, size))?;
        self.put_file(&repo, location, &path, blob, None)
    }

    /// As [`Self::write_from`], with content the database has already taken as it is where the repository keeps it there.
    fn write_source(
        &self,
        location: &str,
        source: Arc<dyn moqui_core::resource::source::ByteSource>,
        note: Option<&str>,
        _is_new: bool,
    ) -> Result<(), Error> {
        let (repo, path) = self.located(location)?;
        Self::writable(&repo, location)?;
        if path.is_empty() {
            return Err(Error::of_kind(
                ErrorKind::BadRequest,
                format!("cannot write the root of a repository: {location}"),
            ));
        }
        let blob = self.store_file(&repo, &path, lfs_files::FileContent::Source(source))?;
        self.put_file(&repo, location, &path, blob, note)
    }

    /// Git keeps no empty directories, so a new directory gets an empty `.gitkeep` file, the usual convention. A
    /// directory already there is left alone; a file there is an error.
    fn make_directory(&self, location: &str) -> Result<(), Error> {
        let (repo, path) = self.located(location)?;
        Self::writable(&repo, location)?;
        if path.is_empty() {
            return Ok(());
        }
        let blob = repo.store.write(Kind::Blob, b"")?;
        let mut keep = path.clone();
        keep.push(".gitkeep".to_string());
        let shown = path.join("/");
        self.commit(&repo, |head| {
            let existing = match head {
                Some(head) => ops::resolve(repo.store.as_ref(), &head.tree, &path)?,
                None => None,
            };
            match existing {
                Some((mode, _)) if mode.is_tree() => Ok(None),
                Some(_) => Err(Error::of_kind(
                    ErrorKind::Conflict,
                    format!("found file instead of directory: {location}"),
                )),
                None => Ok(Some((
                    vec![Edit::Put(keep.clone(), EntryKind::Blob, blob)],
                    format!("Create directory {shown}"),
                ))),
            }
        })?;
        Ok(())
    }

    fn delete(&self, location: &str) -> Result<bool, Error> {
        let (repo, path) = self.located(location)?;
        Self::writable(&repo, location)?;
        if path.is_empty() {
            return Err(Error::of_kind(
                ErrorKind::BadRequest,
                format!("cannot delete the root of a repository: {location}"),
            ));
        }
        let shown = path.join("/");
        let made = self.commit(&repo, |head| {
            let Some(head) = head else { return Ok(None) };
            match ops::resolve(repo.store.as_ref(), &head.tree, &path)? {
                None => Ok(None),
                Some((mode, _)) if mode.is_tree() => Err(Error::of_kind(
                    ErrorKind::Conflict,
                    format!("directory is not empty: {location}"),
                )),
                Some(_) => Ok(Some((vec![Edit::Remove(path.clone())], format!("Delete {shown}")))),
            }
        })?;
        Ok(made.is_some())
    }

    fn rename(&self, location: &str, new_location: &str) -> Result<(), Error> {
        let (repo, path) = self.located(location)?;
        let (other, new_path) = parse_location(new_location)?;
        if other != repo.definition.id {
            return Err(Error::of_kind(
                ErrorKind::BadRequest,
                format!("cannot move between git repositories: {location} to {new_location}"),
            ));
        }
        Self::writable(&repo, location)?;
        Self::writable(&repo, new_location)?;
        if path.is_empty() || new_path.is_empty() {
            return Err(Error::of_kind(
                ErrorKind::BadRequest,
                "cannot move the root of a repository",
            ));
        }
        // a move onto itself is nothing to do, as for a dbresource (update#WikiPage asks for one on every save)
        if path == new_path {
            return Ok(());
        }
        let message = format!("Move {} to {}", path.join("/"), new_path.join("/"));
        let made = self.commit(&repo, |head| {
            let found = match head {
                Some(head) => ops::resolve(repo.store.as_ref(), &head.tree, &path)?,
                None => None,
            };
            let Some((mode, id)) = found else {
                return Err(Error::of_kind(
                    ErrorKind::NotFound,
                    format!("resource not found: {location}"),
                ));
            };
            if let Some(head) = head {
                if ops::resolve(repo.store.as_ref(), &head.tree, &new_path)?.is_some() {
                    return Err(Error::of_kind(
                        ErrorKind::Conflict,
                        format!("already exists: {new_location}"),
                    ));
                }
            }
            Ok(Some((
                vec![Edit::Remove(path.clone()), Edit::Put(new_path.clone(), mode.kind(), id)],
                message.clone(),
            )))
        })?;
        if made.is_none() {
            return Err(Error::new(format!("nothing moved: {location}")));
        }
        Ok(())
    }

    fn supports_version(&self, location: &str) -> bool {
        parse_location(location).is_ok()
    }

    fn version(&self, location: &str, version_name: &str) -> Result<Option<ResourceVersion>, Error> {
        let (repo, path) = self.located(location)?;
        let Some(id) = self.commit_named(&repo, &path, version_name)? else {
            return Ok(None);
        };
        let id = id.to_string();
        Ok(self
            .history(location)?
            .into_iter()
            .find(|version| version.version_name == id))
    }

    fn current_version(&self, location: &str) -> Result<Option<ResourceVersion>, Error> {
        Ok(self.history(location)?.into_iter().next())
    }

    fn root_version(&self, location: &str) -> Result<Option<ResourceVersion>, Error> {
        Ok(self.history(location)?.pop())
    }

    fn version_history(&self, location: &str) -> Result<Vec<ResourceVersion>, Error> {
        self.history(location)
    }

    fn next_versions(&self, location: &str, version_name: &str) -> Result<Vec<ResourceVersion>, Error> {
        let (repo, path) = self.located(location)?;
        let Some(id) = self.commit_named(&repo, &path, version_name)? else {
            return Ok(Vec::new());
        };
        let id = id.to_string();
        Ok(self
            .history(location)?
            .into_iter()
            .filter(|version| version.previous_version_name.as_deref() == Some(id.as_str()))
            .collect())
    }

    fn read_version(&self, location: &str, version_name: &str) -> Result<Option<Vec<u8>>, Error> {
        let (repo, path) = self.located(location)?;
        match self.version_blob(&repo, &path, version_name)? {
            Some(blob) => self.file_content(&repo, &blob).map(Some),
            None => Ok(None),
        }
    }

    /// The version's blob by range where it can be ([`GitProvider::open_blob`]), never the whole version in memory
    /// for an LFS object or a `db` repository's large object.
    fn open_version(&self, location: &str, version_name: &str) -> Result<moqui_core::native::OpenedFile, Error> {
        let (repo, path) = self.located(location)?;
        match self.version_blob(&repo, &path, version_name)? {
            Some(blob) => self.open_blob(repo, blob, None, None).map(Some),
            None => Ok(None),
        }
    }

    /// The LFS object's oid and size for an LFS file whose content the repository has, else the git object's id and
    /// size: at the branch head, or of `version_name`.
    fn content_address(
        &self,
        location: &str,
        version_name: Option<&str>,
    ) -> Result<Option<moqui_core::context::ContentAddress>, Error> {
        let (repo, path) = self.located(location)?;
        let blob = match version_name {
            Some(version_name) => self.version_blob(&repo, &path, version_name)?,
            None => match Self::head(&repo)? {
                Some(head) => ops::resolve(repo.store.as_ref(), &head.tree, &path)?
                    .filter(|(mode, _)| !mode.is_tree())
                    .map(|(_, blob)| blob),
                None => None,
            },
        };
        let Some(blob) = blob else {
            return Ok(None);
        };
        self.blob_address(&repo, &blob).map(Some)
    }

    fn apply_changes(
        &self,
        root: &str,
        changes: &[ResourceChange],
        message: Option<&str>,
    ) -> Result<ChangeSetOutcome, Error> {
        self.apply_change_set(root, changes, message)
    }

    fn last_change(&self, location: &str) -> Result<Option<ResourceChangeInfo>, Error> {
        let (repo, path) = self.located(location)?;
        let Some(head) = Self::head(&repo)? else {
            return Ok(path.is_empty().then(ResourceChangeInfo::default));
        };
        let Some((mode, id)) = ops::resolve(repo.store.as_ref(), &head.tree, &path)? else {
            return Ok(None);
        };
        let joined = path.join("/");
        let change = self
            .last_change_of(&repo, &head, joined)?
            .map(|commit| commit.version(None));
        let size = if mode.is_tree() {
            None
        } else {
            Some(self.file_size(&repo, &id)?)
        };
        Ok(Some(change_info(!mode.is_tree(), size, change)))
    }

    fn walk_changes(&self, location: &str, request: &WalkRequest) -> Result<WalkPage, Error> {
        self.walk_page(location, request)
    }

    fn child_changes(&self, location: &str) -> Result<Vec<(String, ResourceChangeInfo)>, Error> {
        let (repo, path) = self.located(location)?;
        let Some(head) = Self::head(&repo)? else {
            return Ok(Vec::new());
        };
        let tree = match ops::resolve(repo.store.as_ref(), &head.tree, &path)? {
            Some((mode, tree)) if mode.is_tree() => tree,
            _ => {
                return Err(Error::of_kind(
                    ErrorKind::BadRequest,
                    format!("not a directory: {location}"),
                ))
            }
        };
        let entries = ops::list(repo.store.as_ref(), &tree)?;
        let prefix = path.join("/");
        let children: Vec<String> = entries
            .iter()
            .map(|entry| {
                if prefix.is_empty() {
                    entry.name.clone()
                } else {
                    format!("{prefix}/{}", entry.name)
                }
            })
            .collect();
        let branch = Some(repo.definition.branch.as_str());
        let changes = self.last_changes(&repo, branch, &head.id, &children, INDEX_WAIT_CHANGE)?;
        let mut found = Vec::with_capacity(entries.len());
        for (entry, change) in entries.into_iter().zip(changes) {
            let size = if entry.is_file {
                Some(self.file_size(&repo, &entry.id)?)
            } else {
                None
            };
            let change = change.map(|commit| commit.version(None));
            found.push((entry.name, change_info(entry.is_file, size, change)));
        }
        Ok(found)
    }

    fn change_log(&self, location: &str, limit: usize) -> Result<Vec<ChangeLogEntry>, Error> {
        let (repo, path) = self.located(location)?;
        let Some(head) = Self::head(&repo)? else {
            return Ok(Vec::new());
        };
        let joined = path.join("/");
        Ok(self
            .indexed(&repo, &head, |index, at| index.log(at, &joined, limit))?
            .into_iter()
            .map(|(version, paths)| ChangeLogEntry { version, paths })
            .collect())
    }

    fn restore_version(&self, location: &str, version_name: &str, note: Option<&str>) -> Result<Option<String>, Error> {
        let (repo, path) = self.located(location)?;
        Self::writable(&repo, location)?;
        if path.is_empty() {
            return Err(Error::of_kind(
                ErrorKind::BadRequest,
                format!("cannot restore the root of a repository: {location}"),
            ));
        }
        let store = repo.store.as_ref();
        let name = version_name.trim();
        let commit_id = self.commit_named(&repo, &path, name)?;
        let not_found = || {
            Error::of_kind(
                ErrorKind::NotFound,
                format!("version {version_name} not found: {location}"),
            )
        };
        let commit_id = commit_id.ok_or_else(not_found)?;
        if store.find(&commit_id)?.is_none() {
            return Err(not_found());
        }
        let commit = ops::read_commit(store, &commit_id)?;
        // the entry at the path in that commit, else (a file moved since) the blob of that version of the file
        let entry = match ops::resolve(store, &commit.tree, &path)? {
            Some((mode, id)) => (mode.kind(), id),
            None => {
                let id = commit_id.to_string();
                let found = self
                    .file_versions(&repo, &path)?
                    .into_iter()
                    .find(|(version, _)| version.version_name == id)
                    .ok_or_else(not_found)?;
                (EntryKind::Blob, found.1.blob)
            }
        };
        let short: String = commit_id.to_string().chars().take(10).collect();
        let message = note
            .map(str::trim)
            .filter(|note| !note.is_empty())
            .map_or_else(|| format!("Restore {} from {short}", path.join("/")), str::to_string);
        let made = self.commit(&repo, |head| {
            if let Some(head) = head {
                if let Some((mode, id)) = ops::resolve(store, &head.tree, &path)? {
                    if mode.kind() == entry.0 && id == entry.1 {
                        return Ok(None);
                    }
                }
            }
            Ok(Some((vec![Edit::Put(path.clone(), entry.0, entry.1)], message.clone())))
        })?;
        Ok(match made {
            Some(id) => Some(id.to_string()),
            None => Self::head(&repo)?.map(|head| head.id.to_string()),
        })
    }

    fn tree_size(&self, location: &str, walk: &mut SizeWalk) -> Result<u64, Error> {
        let (repo, path) = self.located(location)?;
        let Some(head) = Self::head(&repo)? else {
            return Ok(0);
        };
        let Some((mode, id)) = ops::resolve(repo.store.as_ref(), &head.tree, &path)? else {
            return Ok(0);
        };
        if !mode.is_tree() {
            return self.file_size(&repo, &id);
        }
        self.directory_size(&repo, id, walk)
    }
}

/// The directory an import fetches into, removed with this.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        match std::fs::remove_dir_all(&self.0) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
                tracing::warn!("cannot remove {}: {err}", self.0.display());
            }
            _ => {}
        }
    }
}

/// A directory whose size is being added up.
struct OpenTree {
    id: ObjectId,
    /// Of its files, and of the directories in it that are done.
    bytes: u64,
    /// The directories still to add.
    trees: Vec<ObjectId>,
}

impl GitProvider {
    /// The bytes of every file under tree `root`. One directory may be there under many paths: it is read once, and
    /// what it holds counts at each of them.
    fn directory_size(&self, repo: &Repo, root: ObjectId, walk: &mut SizeWalk) -> Result<u64, Error> {
        let mut read = |id: ObjectId| -> Result<OpenTree, Error> {
            let mut open = OpenTree {
                id,
                bytes: 0,
                trees: Vec::new(),
            };
            for entry in ops::read_tree(repo.store.as_ref(), &id)?.entries {
                walk.count()?;
                if entry.mode.is_tree() {
                    open.trees.push(entry.oid);
                } else if !entry.mode.is_commit() {
                    open.bytes = open.bytes.saturating_add(self.file_size(repo, &entry.oid)?);
                }
            }
            Ok(open)
        };
        let mut known: HashMap<ObjectId, u64> = HashMap::new();
        let mut open = vec![read(root)?];
        let mut total = 0;
        while let Some(top) = open.last_mut() {
            if let Some(next) = top.trees.last().copied() {
                if let Some(bytes) = known.get(&next) {
                    top.bytes = top.bytes.saturating_add(*bytes);
                    top.trees.pop();
                } else {
                    let below = read(next)?;
                    open.push(below);
                }
            } else {
                total = top.bytes;
                known.insert(top.id, total);
                open.pop();
            }
        }
        Ok(total)
    }
}

/// A last change from the commit that made it.
fn change_info(is_file: bool, size: Option<u64>, version: Option<ResourceVersion>) -> ResourceChangeInfo {
    ResourceChangeInfo {
        is_file,
        size,
        date: version
            .as_ref()
            .and_then(|version| moqui_core::context::millis_of(&version.version_date)),
        version_name: version.as_ref().map(|version| version.version_name.clone()),
        user_id: version.as_ref().and_then(|version| version.user_id.clone()),
        note: version.and_then(|version| version.note),
    }
}

/// The message of a change set given none: the change itself for one, else how many under the root.
fn change_set_message(root: &[String], changes: &[ResourceChange]) -> String {
    match changes {
        [ResourceChange::Write { path, .. } | ResourceChange::WriteFrom { path, .. }] => format!("Update {path}"),
        [ResourceChange::Delete { path }] => format!("Delete {path}"),
        [ResourceChange::Move { from, to }] => format!("Move {from} to {to}"),
        [ResourceChange::MakeDirectory { path }] => format!("Create directory {path}"),
        _ if root.is_empty() => format!("{} changes", changes.len()),
        _ => format!("{} changes under {}", changes.len(), root.join("/")),
    }
}

/// Log a repository's place problem once in the process, as its definition is read on each use.
static LOGGED: std::sync::LazyLock<Mutex<std::collections::HashSet<String>>> =
    std::sync::LazyLock::new(Default::default);

fn log_once(repository_id: &str, log: impl FnOnce()) {
    if moqui_lib::sync::lock(&LOGGED).insert(repository_id.to_string()) {
        log();
    }
}

/// The roots an absolute `GitRepository.localPath` may be under (plans/archive/Sealed-Secrets.md §3.7): `runtime/git`, and each
/// absolute directory `git-server@repository-roots` lists, comma separated, from the conf.
fn repository_roots(git: &Path) -> Vec<PathBuf> {
    let mut roots = vec![git.to_path_buf()];
    roots.extend(
        moqui_core::context::conf_env::setting("git-server@repository-roots")
            .split(',')
            .map(str::trim)
            .filter(|root| !root.is_empty() && Path::new(root).is_absolute())
            .map(PathBuf::from),
    );
    roots
}

/// Whether `url` is an https or http URL: a fetch over the network, whose host the outbound rules hold. Any other
/// (file://, ssh, the scp form, a path) reaches the server's own files or runs the system ssh with its keys.
pub(crate) fn http_url(url: &str) -> bool {
    url.trim()
        .split_once("://")
        .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
}

/// The repositories and URLs `fetch_due` skipped and logged, so each is logged once in the process.
static SKIPPED_HOST_REMOTES: std::sync::Mutex<std::collections::BTreeSet<(String, String)>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());

fn lock_set<T>(set: &std::sync::Mutex<T>) -> moqui_lib::sync::MutexGuard<'_, T> {
    moqui_lib::sync::lock(set)
}

/// A repository row's `remoteUrl` when it is not [`http_url`] and its `trustedRemoteUrl` is not that URL: one stored
/// without the GitRepositoryRemoteUrl rule (Git.eecas.xml), which `fetch#AllGitRepositories` does not fetch unattended.
fn untrusted_host_remote(row: &EntityValue) -> Option<String> {
    let url = text(row.get("remoteUrl"))?.trim().to_string();
    if url.is_empty() || http_url(&url) {
        return None;
    }
    let trusted = text(row.get("trustedRemoteUrl"));
    (trusted.as_deref().map(str::trim) != Some(url.as_str())).then_some(url)
}
