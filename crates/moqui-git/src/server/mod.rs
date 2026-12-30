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

//! The git server: clone, fetch and push of `GitRepository` repositories over smart HTTP and SSH, with gitoxide's
//! object and pack code under a protocol layer of our own (gix has no server side). The host (moqui-host) owns the
//! sockets and calls [`serve_http`] or [`serve_ssh`] on a job of [`pool`], in a fresh execution context, with
//! blocking streams. Each request logs its user in (HTTP Basic with the password or an access token, `Bearer`, or an
//! API key; the SSH server already checked the key or password), and every repository is checked against
//! `AT_GIT_REPOSITORY`: `view` to fetch, `create`/`update` to push new refs and fast-forwards, `delete` to force a
//! push or delete a ref. An HTTP request with no credentials is checked as no user: it is served what the
//! authorization records of `ALL_USERS` let anyone view, and answered 401 for the rest, so git asks for a login. A
//! request names its repository by a path ([`path`]). With that type's authorization off in the conf the server
//! refuses everything. Guide: `docs/interfaces/Git-Hosting.md`.

#[cfg(test)]
mod access_tests;
#[cfg(test)]
mod ci_tests;
#[cfg(test)]
mod disk_tests;
#[cfg(test)]
pub(crate) mod hosting_tests;
mod job_fetch;
pub mod lfs;
pub(crate) mod limited;
pub(crate) mod pack_in;
pub(crate) mod pack_out;
pub mod path;
pub(crate) mod pktline;
pub(crate) mod plan;
pub(crate) mod push;
#[cfg(test)]
mod push_tests;
pub(crate) mod receive;
#[cfg(test)]
mod repository_tests;
pub(crate) mod review;
pub(crate) mod scan;
#[cfg(test)]
mod scan_tests;
#[cfg(test)]
mod shallow_tests;
pub(crate) mod smart_http;
#[cfg(test)]
pub(crate) mod tests;
pub(crate) mod upload;

use std::collections::HashSet;
use std::io::{BufReader, Read, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use gix::bstr::ByteSlice;
use gix::objs::Kind;
use gix::ObjectId;

use super::store::{GitStore, RefEdit, RefOutcome};
use super::{GitProvider, Repo, RepositoryKind, GIT_ARTIFACT_TYPE};
use crate::{events, revwalk};
use moqui_core::context::{AgentOrigin, Error, ExecutionContext, ExecutionContextFactory};
use moqui_core::service::RequestPool;
use moqui_lib::object::Value;

/// Git's own error for the protocol layer.
pub(crate) fn io_error(err: std::io::Error) -> Error {
    Error::new(format!("git connection: {err}"))
}

/// The `agent` capability and the `User-Agent` of a push: the program's name alone, which is all a client logs of it. No
/// version, since anyone who can reach a repository reads it (OWASP ASVS 13.4.6).
pub(crate) fn agent() -> String {
    "moqui".to_string()
}

/// A ref name without `refs/heads/` or `refs/tags/`.
pub(crate) fn short_ref(name: &str) -> &str {
    super::browse::short_name(name)
}

/// Whether a merge request opened by a push for review or a proposal starts hidden (`git-server`
/// `review-start-hidden`), for an application that holds what a new account sends until it has looked at it.
pub(crate) fn review_starts_hidden() -> bool {
    crate::setting("review-start-hidden") == "true"
}

/// One ref of an advertisement.
#[derive(Clone, Debug)]
pub(crate) struct AdvertisedRef {
    pub name: String,
    pub id: ObjectId,
    /// What an annotated tag peels to.
    pub peeled: Option<ObjectId>,
}

/// Whether pushes to `refs/for/<branch>` are taken, from a user who may view and not push too: `git-server`
/// `review-push`, on unless it is `false`.
pub(crate) fn review_push_enabled() -> bool {
    crate::setting("review-push") != "false"
}

/// The refs a conversation starts from, read once: what is fetched is what was advertised.
#[derive(Clone, Debug)]
pub(crate) struct Advertised {
    /// The head of the default branch, when it has commits.
    pub head: Option<ObjectId>,
    /// The default branch's full ref name, what `HEAD` points to.
    pub branch_ref: String,
    /// The branches and tags.
    pub refs: Vec<AdvertisedRef>,
    /// The heads of the merge requests that are not hidden (`refs/merge-requests/<n>/head`): never advertised,
    /// listed by protocol v2 for a prefix that names them, and fetched by id.
    pub review: Vec<AdvertisedRef>,
    /// Where the repository's own history was cut ([`GitStore::shallow_commits`]): a mirror with a depth.
    pub shallow: Vec<ObjectId>,
}

fn peel_tag(store: &dyn GitStore, id: &ObjectId) -> Result<Option<ObjectId>, Error> {
    let mut current = *id;
    let mut peeled = None;
    for _ in 0..16 {
        match store.find(&current)? {
            Some((Kind::Tag, data)) => {
                current = gix::objs::TagRef::from_bytes(&data, super::ops::HASH)
                    .map_err(|err| Error::new(format!("git tag {current}: {err}")))?
                    .target();
                peeled = Some(current);
            }
            _ => break,
        }
    }
    Ok(peeled)
}

/// The advertisement of `readable`, the refs a reader reads ([`GitProvider::readable_refs`]).
pub(crate) fn advertised(
    store: &dyn GitStore,
    branch: &str,
    readable: Vec<(String, ObjectId)>,
) -> Result<Advertised, Error> {
    let branch_ref = super::ops::branch_ref(branch);
    let mut refs = Vec::new();
    let mut review = Vec::new();
    for (name, id) in readable {
        if name.starts_with(crate::reach::MERGE_REQUEST_REFS) {
            review.push(AdvertisedRef { name, id, peeled: None });
            continue;
        }
        refs.push(AdvertisedRef {
            peeled: peel_tag(store, &id)?,
            name,
            id,
        });
    }
    Ok(Advertised {
        review,
        head: refs
            .iter()
            .find(|reference| reference.name == branch_ref)
            .map(|reference| reference.id),
        branch_ref,
        refs,
        shallow: store.shallow_commits()?,
    })
}

/// The two git services.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GitService {
    UploadPack,
    ReceivePack,
}

impl GitService {
    /// `git-upload-pack` or `git-receive-pack`.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "git-upload-pack" => Some(Self::UploadPack),
            "git-receive-pack" => Some(Self::ReceivePack),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::UploadPack => "git-upload-pack",
            Self::ReceivePack => "git-receive-pack",
        }
    }
}

/// Whether a `Git-Protocol` header or `GIT_PROTOCOL` variable asks for protocol v2.
fn wants_v2(git_protocol: Option<&str>) -> bool {
    git_protocol.is_some_and(|text| text.split(':').any(|part| part.trim() == "version=2"))
}

pub use path::repository_of;

/// An SSH `exec` command for git: `git-upload-pack '<path>'` (or `git upload-pack`), the same for `git-receive-pack`,
/// with git's single quoting (`'\''` for a quote). The service and the repository's path.
pub fn parse_ssh_command(command: &str) -> Option<(GitService, String)> {
    let command = command.trim();
    let (service, rest) = [
        ("git-upload-pack", GitService::UploadPack),
        ("git-receive-pack", GitService::ReceivePack),
        ("git upload-pack", GitService::UploadPack),
        ("git receive-pack", GitService::ReceivePack),
    ]
    .into_iter()
    .find_map(|(name, service)| command.strip_prefix(name).map(|rest| (service, rest)))?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let rest = rest.trim();
    let path = match rest.strip_prefix('\'') {
        Some(quoted) => {
            let quoted = quoted.strip_suffix('\'')?;
            quoted.replace("'\\''", "'")
        }
        None => rest.to_string(),
    };
    repository_of(&path).map(|path| (service, path))
}

/// One HTTP request of the smart protocol.
#[derive(Clone, Debug)]
pub struct GitHttpRequest {
    /// The repository's path, as [`repository_of`] gives it.
    pub repository: String,
    pub service: GitService,
    /// `GET .../info/refs?service=...`: the advertisement; otherwise the `POST` of a service.
    pub advertise: bool,
    /// The `Git-Protocol` header.
    pub git_protocol: Option<String>,
    /// The body is `Content-Encoding: gzip`, as git sends an upload-pack request over 1 KB.
    pub gzip: bool,
    pub authorization: Option<String>,
    /// The `api_key` or `login_key` header.
    pub api_key: Option<String>,
    /// Credentials may be taken: the request came over HTTPS (or a trusted proxy's), from loopback, or
    /// `git-server` `allow-http` is set.
    pub secure: bool,
    pub client_ip: String,
}

/// Where an HTTP response goes: [`HttpResponder::head`] once, then the body.
pub trait HttpResponder {
    fn head(&mut self, status: u16, headers: &[(&str, String)]) -> std::io::Result<()>;
    fn body(&mut self) -> &mut dyn Write;
}

fn property(name: &str) -> String {
    moqui_core::context::conf_env::setting_or_property(name)
        .trim()
        .to_string()
}

/// An attribute of the conf's `git-server` as a positive number; None when it is empty, 0 or not a number.
fn positive_setting(name: &str) -> Option<usize> {
    crate::setting(name).parse().ok().filter(|value| *value > 0)
}

/// The git pool's workers: clones and pushes run long, so they get their own threads, apart from the request pool
/// the screens use (`git-server` `max-concurrent`, 4, and `max-queued`, 16).
pub struct GitPool {
    pool: RequestPool,
}

impl GitPool {
    /// Queue `job` in a fresh execution context. A full pool is an `Unavailable` error.
    ///
    /// # Errors
    ///
    /// Returns an error when the pool is full or stopped.
    pub fn try_submit<T: Send + 'static>(
        &self,
        factory: Arc<ExecutionContextFactory>,
        job: impl FnOnce() -> Result<T, Error> + Send + 'static,
    ) -> Result<std::sync::mpsc::Receiver<Result<T, Error>>, Error> {
        self.pool.try_submit(factory, job)
    }
}

/// The factory's git pool, started on first use.
pub fn pool(factory: &ExecutionContextFactory) -> Arc<GitPool> {
    factory.extension(|factory| {
        let pool = RequestPool::idle();
        let workers = Some(factory.conf_number("git-server", "max-concurrent", 4))
            .filter(|n| *n > 0)
            .unwrap_or(4);
        let queue = Some(factory.conf_number("git-server", "max-queued", 16))
            .filter(|n| *n > 0)
            .unwrap_or(16);
        if let Err(err) = pool.start(workers, queue) {
            tracing::error!("the git pool did not start: {err}");
        }
        GitPool { pool }
    })
}

/// The threads that compress and index one pack (`git-server` `pack-threads`, 2): each push and clone has its own, so
/// the default is small.
pub(crate) fn pack_threads() -> Option<usize> {
    Some(positive_setting("pack-threads").unwrap_or(2))
}

pub(crate) fn max_object_size() -> Option<usize> {
    Some(positive_setting("max-object-size").unwrap_or(512 * 1024 * 1024))
}

/// Copy the objects `head` reaches and the commits `haves` do not from `from` into `to`, as a push does: a pack of
/// them (deltas from `from`'s packs or rows kept) written to `scratch` (a directory, removed after), indexed into a
/// quarantine, checked to be whole, and accepted. How many objects.
pub(crate) fn copy_objects(
    from: &dyn GitStore,
    to: &dyn GitStore,
    head: ObjectId,
    haves: &[ObjectId],
    scratch: &std::path::Path,
) -> Result<usize, Error> {
    let planned = plan::plan(from, &[head], haves, &[], &HashSet::new(), &[])?;
    if planned.objects.is_empty() {
        return Ok(0);
    }
    std::fs::create_dir_all(scratch)
        .map_err(|err| Error::new(format!("cannot create {}: {err}", scratch.display())))?;
    let result = (|| {
        let pack_path = scratch.join("copy.pack");
        let mut file = std::io::BufWriter::new(
            std::fs::File::create(&pack_path)
                .map_err(|err| Error::new(format!("cannot create {}: {err}", pack_path.display())))?,
        );
        let deltas = pack_out::Deltas { ofs: true, thin: None };
        pack_out::write_pack(from, &planned.objects, deltas, pack_threads(), &mut file)?;
        file.flush()
            .map_err(|err| Error::new(format!("writing {}: {err}", pack_path.display())))?;
        drop(file);
        let mut input = std::io::BufReader::new(
            std::fs::File::open(&pack_path)
                .map_err(|err| Error::new(format!("cannot open {}: {err}", pack_path.display())))?,
        );
        let quarantine = match to.disk_path() {
            // on the repository's own filesystem, so accepting is a rename
            Some(path) => path.join("objects").join(format!(
                "incoming-{}-{}",
                std::process::id(),
                QUARANTINES.fetch_add(1, Ordering::Relaxed)
            )),
            None => scratch.join("quarantine"),
        };
        let mut received = pack_in::receive(
            to,
            &mut input,
            &quarantine,
            pack_in::PackLimits::of(false),
            pack_threads(),
        )?;
        received.check_closure(&HashSet::new())?;
        received.accept()
    })();
    if let Err(err) = std::fs::remove_dir_all(scratch) {
        tracing::warn!("cannot remove {}: {err}", scratch.display());
    }
    result.map(|_| planned.objects.len())
}

/// The base URL git clients reach the web server at as the conf names it (`git-server@public-url`), when it does.
pub(crate) fn configured_base_url() -> Option<String> {
    let mut configured = crate::setting("public-url");
    if configured.trim().is_empty() {
        configured = property("git-server@public-url");
    }
    Some(configured.trim().trim_end_matches('/').to_string()).filter(|url| !url.is_empty())
}

/// The base URL git clients reach the web server at: the conf's `git-server` `public-url` (`git-server@public-url`), else
/// from the webapp host and port properties.
pub(crate) fn public_base_url() -> String {
    if let Some(configured) = configured_base_url() {
        return configured;
    }
    if let Some(url) = moqui_core::web::request_url() {
        if let Some((scheme, rest)) = url.split_once("://") {
            let authority = rest.split('/').next().unwrap_or_default();
            if !authority.is_empty() {
                return format!("{scheme}://{authority}");
            }
        }
    }
    let host = Some(property("webapp-list/webapp[webroot]@http-host"))
        .filter(|host| !host.is_empty())
        .unwrap_or_else(|| "localhost".to_string());
    let (scheme, port, default) = if property("webapp-list/webapp[webroot]@https-enabled") == "true" {
        ("https", property("webapp-list/webapp[webroot]@https-port"), "443")
    } else {
        (
            "http",
            moqui_core::web::http_url_port(&property("webapp-list/webapp[webroot]@http-port")),
            "80",
        )
    };
    if port.is_empty() || port == default {
        format!("{scheme}://{host}")
    } else {
        format!("{scheme}://{host}:{port}")
    }
}

/// Why a request is refused, before any protocol is spoken.
#[derive(Debug)]
enum Refusal {
    /// No credentials, or wrong ones: ask for them.
    Unauthenticated(String),
    /// Logged in, not allowed: 403.
    Forbidden(String),
    /// No such repository, or not one the user may see: 404.
    NotFound(String),
    /// The server cannot serve git now: 503.
    Unavailable(String),
    /// Too many requests with no credentials are served now: 503 with `Retry-After`.
    Busy(String),
    /// A credential that was good and is no longer (the job token of a job that ended): 410, no failed sign-in.
    Gone(String),
}

/// What a request with no credentials is told, whatever the reason: nothing of the answer tells a repository that is
/// not there from one the request may not view, or from a push.
const LOG_IN: &str = "log in to reach this repository";

/// The push option of a push that an agent made in its user's name: what its rules do is then an agent's work.
pub const AGENT_OPTION: &str = "moqui-agent";

/// The `Retry-After` seconds of a [`Refusal::Busy`].
const BUSY_RETRY_SECONDS: u64 = 5;

/// The git jobs running for requests with no credentials (clones and LFS downloads of repositories anyone may view),
/// at most `git-server` `anonymous-max-concurrent` at once: half of `max-concurrent` when it is not set, at least one,
/// so signed-in users always have workers of the pool left.
struct AnonymousJobs {
    running: std::sync::atomic::AtomicUsize,
    max: usize,
}

/// One running job of [`AnonymousJobs`], until it is dropped.
struct AnonymousSlot(Arc<AnonymousJobs>);

impl Drop for AnonymousSlot {
    fn drop(&mut self) {
        self.0.running.fetch_sub(1, Ordering::AcqRel);
    }
}

/// `git-server` `anonymous-max-concurrent`: half of `max-concurrent` when it is not set, at least one.
pub(crate) fn anonymous_share(factory: &ExecutionContextFactory) -> usize {
    let workers = Some(factory.conf_number("git-server", "max-concurrent", 4))
        .filter(|n| *n > 0)
        .unwrap_or(4);
    Some(factory.conf_number("git-server", "anonymous-max-concurrent", 0))
        .filter(|n| *n > 0)
        .unwrap_or((workers / 2).max(1))
}

/// A slot for a request with no credentials that is about to be served, or [`Refusal::Busy`] when they are all taken.
/// Asked only once the request may view its repository: a request that is answered 401 (every signed-in client's first
/// one) takes none.
fn anonymous_slot() -> Result<AnonymousSlot, Refusal> {
    let jobs = factory()?.extension(|factory| AnonymousJobs {
        running: std::sync::atomic::AtomicUsize::new(0),
        max: anonymous_share(factory),
    });
    if jobs.running.fetch_add(1, Ordering::AcqRel) >= jobs.max {
        jobs.running.fetch_sub(1, Ordering::AcqRel);
        return Err(Refusal::Busy(
            "the git server is busy with requests that are not signed in; try again, or sign in".into(),
        ));
    }
    Ok(AnonymousSlot(jobs))
}

impl Refusal {
    fn message(&self) -> &str {
        match self {
            Self::Unauthenticated(text)
            | Self::Forbidden(text)
            | Self::NotFound(text)
            | Self::Unavailable(text)
            | Self::Busy(text)
            | Self::Gone(text) => text,
        }
    }

    /// The refusal as a request that is not `secure` gets it: no credentials would be taken over its transport, so
    /// nothing asks for them (a 401 challenge would have git send them in clear); one that would ask is a 403 that
    /// says to use HTTPS (SEC-GIT-09).
    fn over(self, secure: bool) -> Self {
        match self {
            Self::Unauthenticated(_) if !secure => Self::Forbidden(INSECURE_SIGN_IN.into()),
            other => other,
        }
    }
}

/// What a request that is not secure is told where a sign-in would be asked for.
const INSECURE_SIGN_IN: &str = "this needs a sign-in, which is taken only over HTTPS; use HTTPS";

/// What a request with credentials over plain HTTP is told.
const INSECURE_CREDENTIALS: &str = "credentials over plain HTTP are refused; use HTTPS";

/// A refusal of a git or LFS request that needs no database and no repository, so the host answers it before the
/// request takes a worker of the git pool (plans/archive/Security-Review-Low.md SEC-GIT-18): credentials over plain HTTP, an
/// `Authorization` header this server takes in no form, an empty `api_key`. It is the answer [`serve_http`] and
/// [`lfs::serve_lfs`] give the same request.
#[derive(Debug)]
pub struct EarlyRefusal {
    refusal: Refusal,
    lfs: bool,
    auth_failure: bool,
}

impl EarlyRefusal {
    /// Whether the request counts as a failed sign-in, as a wrong password does.
    pub fn auth_failure(&self) -> bool {
        self.auth_failure
    }

    /// Write the answer, as a git or an LFS client gets it.
    pub fn answer(&self, out: &mut dyn HttpResponder) {
        if self.lfs {
            lfs::refuse(out, &self.refusal);
        } else {
            refuse_http(out, &self.refusal);
        }
    }
}

/// [`EarlyRefusal`] for a request's credentials (`authorization`, the `api_key` or `login_key` header), whether they
/// may be taken over its transport (`secure`), and whether it is to the LFS endpoint (`lfs`, which also takes its own
/// `MoquiLfs` token); None when the request goes to the pool.
pub fn early_refusal(
    authorization: Option<&str>,
    api_key: Option<&str>,
    secure: bool,
    lfs: bool,
) -> Option<EarlyRefusal> {
    let refused = |refusal: Refusal, auth_failure: bool| {
        Some(EarlyRefusal {
            refusal,
            lfs,
            auth_failure,
        })
    };
    if (authorization.is_some() || api_key.is_some()) && !secure {
        return refused(Refusal::Forbidden(INSECURE_CREDENTIALS.into()), false);
    }
    if let Some(header) = authorization.map(str::trim) {
        let usable = header.starts_with("Bearer ")
            || header.starts_with("bearer ")
            || moqui_core::web::basic_credentials(header).is_some()
            || (lfs && header.starts_with("MoquiLfs "));
        if usable {
            return None;
        }
        return refused(
            Refusal::Unauthenticated("the Authorization header is not credentials this server takes".into()),
            true,
        );
    }
    if api_key.is_some_and(|key| key.trim().is_empty()) {
        return refused(
            Refusal::Unauthenticated("an empty api_key is not credentials this server takes".into()),
            true,
        );
    }
    None
}

fn factory() -> Result<Arc<ExecutionContextFactory>, Refusal> {
    ExecutionContext::with_current(|ec| Arc::clone(ec.factory()))
        .ok_or_else(|| Refusal::Unavailable("no execution context".into()))
}

/// The git provider, when the server may run: `AT_GIT_REPOSITORY` authorization must be on, or every check would
/// pass.
fn provider() -> Result<GitProvider, Refusal> {
    let factory = factory()?;
    if !factory.artifact_flag(GIT_ARTIFACT_TYPE, "authz-enabled") {
        tracing::error!(
            "the git server is off: <artifact-execution type=\"{GIT_ARTIFACT_TYPE}\" authz-enabled=\"true\"/> is not in the conf"
        );
        return Err(Refusal::Unavailable(
            "the git server is off: AT_GIT_REPOSITORY authorization is not enabled".into(),
        ));
    }
    crate::provider(&factory).ok_or_else(|| Refusal::Unavailable("git repositories are not installed".into()))
}

fn current_user() -> Option<String> {
    moqui_core::user::current_user_id()
        .ok()
        .flatten()
        .filter(|id| !id.is_empty())
}

/// Log the user of an HTTP request in. False when it carries no credentials.
fn authenticate(request: &GitHttpRequest) -> Result<bool, Refusal> {
    // the request's address is the one a login checks `ipAllowed` against (Sealed-Secrets §3.6)
    moqui_core::user::with_client_ip(&request.client_ip, || {
        authenticate_with(request.authorization.as_deref(), request.api_key.as_deref())
    })
}

/// Log a user in by an `Authorization` header (Basic, with a password or an access token, or Bearer) or an `api_key`.
/// False when there are no credentials: neither header. A header that is there and cannot be used (another scheme,
/// Basic that does not decode to `user:password`, an empty key) is credentials that are not valid, an auth failure as
/// a wrong password is: web protection counts a request by its headers ([`permitted`]'s caps are for those with
/// none), so such a request must not be served as one with no credentials.
fn authenticate_with(authorization: Option<&str>, api_key: Option<&str>) -> Result<bool, Refusal> {
    let refused = |err: Error| Refusal::Unauthenticated(err.message().to_string());
    let unusable = |what: &str| {
        moqui_core::web::note_auth_failure();
        Refusal::Unauthenticated(format!("{what} is not credentials this server takes"))
    };
    if let Some(header) = authorization.map(str::trim) {
        if let Some(token) = header
            .strip_prefix("Bearer ")
            .or_else(|| header.strip_prefix("bearer "))
        {
            moqui_core::user::login_user_key_for(token.trim(), moqui_core::user::ACCESS_TOKEN_SCOPE)
                .map_err(refused)?;
            return Ok(true);
        }
        if let Some((username, password)) = moqui_core::web::basic_credentials(header) {
            // an app password, as the DAV servers take it
            if moqui_core::user::looks_like_app_password(&password) {
                if moqui_core::user::login_app_password(&username, &password, "git").is_ok() {
                    return Ok(true);
                }
                // not one, so an account password of that form: only the password login below counts as a failure
                moqui_core::web::take_auth_failure();
            }
            // an access token (a UserLoginKey) as the password, as git hosts take personal access tokens
            if password.len() == 40 {
                if moqui_core::user::login_user_key_for(&password, moqui_core::user::ACCESS_TOKEN_SCOPE).is_ok() {
                    let user = moqui_core::user::current_username().ok().flatten().unwrap_or_default();
                    if username.is_empty() || user.eq_ignore_ascii_case(&username) {
                        return Ok(true);
                    }
                    let _ = moqui_core::user::logout();
                    return Err(Refusal::Unauthenticated("the access token is not this user's".into()));
                }
                // not a token, so a password of 40 characters: only the password login below counts as a failure
                moqui_core::web::take_auth_failure();
            }
            moqui_core::user::login_user(&username, &password).map_err(refused)?;
            // the Git password's row of the factor table: a second factor that waits is refused, Git cannot ask
            let path = moqui_core::user::signin_core::path::GIT_PASSWORD;
            if moqui_core::user::signin_core::after_password(path, current_user().is_none())
                != moqui_core::user::signin_core::AfterPassword::SignedIn
            {
                return Err(Refusal::Unauthenticated(
                    "this account needs a second factor: use an access token as the password".into(),
                ));
            }
            return Ok(true);
        }
        return Err(unusable("the Authorization header"));
    }
    if let Some(key) = api_key {
        if key.trim().is_empty() {
            return Err(unusable("an empty api_key"));
        }
        moqui_core::user::login_user_key_for(key, moqui_core::user::ACCESS_TOKEN_SCOPE).map_err(refused)?;
        return Ok(true);
    }
    Ok(false)
}

/// Whether the user may make any change to the repository.
fn may_push(id: &str) -> bool {
    ["create", "update", "delete"]
        .iter()
        .any(|action| permitted(id, action))
}

/// Whether the logged-in user may do `action` (view, create, update, delete) on repository `id`: by `AT_GIT_REPOSITORY`
/// authorization, or as a member of the drive the repository holds (`ResourceDrive.repositoryId`), by the drive's own
/// rule (`FileServices.get#DriveAccess`): view to fetch, edit to push new refs and fast-forwards on a drive that is not
/// read only, manage to force a push or delete a ref. The drive's answer is kept in the context by user and
/// repository, so after a login of another user in the same context (`internalLoginUser`, a local login) a check is
/// that user's own. (`as_user` runs in a context of its own.)
///
/// With no user logged in the same records are asked, as no user: only those of `ALL_USERS` apply, and an
/// `authzServiceName` of one is called with an empty `userId`, so it can let anyone view a public repository. Such a
/// refusal records no `ArtifactAuthzFailure`: a git client's first request has no credentials.
pub(crate) fn permitted(id: &str, action: &str) -> bool {
    permitted_by(id, action, moqui_core::user::authorize_own)
}

/// [`permitted`], asked and not used: the same decision, and a refusal records no `ArtifactAuthzFailure`. For what is
/// told to a caller by their rights, a list of what they may do or see, or whether an approval of theirs counts.
pub(crate) fn permitted_unrecorded(id: &str, action: &str) -> bool {
    permitted_by(id, action, moqui_core::user::authorize_own_unrecorded)
}

fn permitted_by(id: &str, action: &str, authorize: fn(&str, &str, &str) -> Result<(), Error>) -> bool {
    let Some(user) = current_user() else {
        return moqui_core::user::authorize_own_unrecorded(GIT_ARTIFACT_TYPE, id, action).is_ok();
    };
    if authorize(GIT_ARTIFACT_TYPE, id, action).is_ok() {
        return true;
    }
    // a user id holds no space, so the key cannot be another user's and repository's
    let key = format!("git.driveAccess.{user} {id}");
    let cached = ExecutionContext::with_current(|ec| ec.shared_map().get(&key).cloned()).flatten();
    let (level, can_write) = match cached.and_then(|value| {
        moqui_lib::object::to_plain_string(&value)
            .split_once(':')
            .map(|(a, b)| (a.to_string(), b.to_string()))
    }) {
        Some((level, write)) => (level.parse::<i64>().unwrap_or(0), write == "true"),
        None => {
            let found = drive_access(id);
            ExecutionContext::with_current(|ec| {
                ec.shared_map()
                    .insert(key.clone(), Value::string(format!("{}:{}", found.0, found.1)))
            });
            found
        }
    };
    match action {
        "view" => level >= 1,
        "create" | "update" => level >= 2 && can_write,
        "delete" => level >= 3 && can_write,
        _ => false,
    }
}

/// The user's level on the drive repository `id` holds and whether the drive may be written; (0, false) for none.
fn drive_access(id: &str) -> (i64, bool) {
    let Some(user) = moqui_core::user::current_user_id()
        .ok()
        .flatten()
        .filter(|user| !user.is_empty())
    else {
        return (0, false);
    };
    let drive = ExecutionContext::with_current(|ec| {
        let _authz = ec.disable_authz();
        ec.factory()
            .entity()?
            .find("moqui.resource.ResourceDrive")
            .ok()?
            .eq("repositoryId", Value::string(id))
            .one()
            .ok()
            .flatten()
    })
    .flatten();
    let Some(drive_id) = drive.and_then(|row| row.get("driveId").map(moqui_lib::object::to_plain_string)) else {
        return (0, false);
    };
    let parameters: std::collections::BTreeMap<String, Value> = [("driveId".to_string(), Value::string(&drive_id))]
        .into_iter()
        .collect();
    // the service reads the drive's members for the current user; its own rows are moqui.* entities the user may not read
    let options = moqui_core::service::call::CallOptions {
        disable_authz: true,
        ..Default::default()
    };
    match moqui_core::service::call::sync_checked(
        "org.moqui.resource.FileServices.get#DriveAccess",
        &parameters,
        &options,
    ) {
        Ok(out) => {
            let level = out
                .get("level")
                .map(moqui_lib::object::to_plain_string)
                .and_then(|text| text.parse().ok())
                .unwrap_or(0);
            let can_write = out
                .get("canWrite")
                .is_some_and(|value| moqui_lib::object::to_plain_string(value) == "true");
            tracing::debug!(
                repository = id,
                drive = drive_id,
                user,
                level,
                "git access through the drive"
            );
            (level, can_write)
        }
        Err(err) => {
            ExecutionContext::with_current(|ec| ec.message().clear_errors());
            tracing::debug!(repository = id, drive = drive_id, "no drive access: {err}");
            (0, false)
        }
    }
}

/// The repository a logged-in user may see, and may push to when `service` is receive-pack.
fn open(provider: &GitProvider, id: &str, service: GitService) -> Result<Arc<Repo>, Refusal> {
    // nobody pushes without a login, whatever an authorization record lets everyone do
    if service == GitService::ReceivePack && current_user().is_none() {
        return Err(Refusal::Unauthenticated(LOG_IN.into()));
    }
    let not_found = || Refusal::NotFound(format!("repository {id} not found"));
    if !permitted(id, "view") {
        return Err(not_found());
    }
    // the user may see it: say why it cannot be opened, unless there is no such repository
    let repo = provider.repo(id).map_err(|err| {
        if err.message().contains("is not defined") {
            not_found()
        } else {
            tracing::error!(repository = id, "git repository not opened: {err}");
            Refusal::Unavailable(format!("repository {id} cannot be opened: {}", err.message()))
        }
    })?;
    if service == GitService::ReceivePack {
        if repo.definition.kind == RepositoryKind::Remote {
            return Err(Refusal::Forbidden(format!(
                "repository {id} is a read-only mirror of another repository"
            )));
        }
        if repo.definition.archived {
            return Err(Refusal::Forbidden(format!("repository {id} is archived and read only")));
        }
        // a user who may only view pushes for review (refs/for/<branch>), when the server takes that; by the
        // repository's own rights, not a drive's: a drive's viewer has nothing to offer for review
        let for_review =
            || review_push_enabled() && moqui_core::user::authorize_own(GIT_ARTIFACT_TYPE, id, "view").is_ok();
        if !may_push(id) && !for_review() {
            return Err(Refusal::Forbidden(format!("you may not push to repository {id}")));
        }
    }
    Ok(repo)
}

/// [`open`] for the repository a request's `path` names, for a request that logged a user in (`logged_in`) or came
/// with no credentials. A request with no credentials is refused only as unauthenticated, whatever the reason (no such
/// repository, one it may not view, a push): the answer asks for a login and says nothing of the repository.
fn open_path(provider: &GitProvider, path: &str, service: GitService, logged_in: bool) -> Result<Arc<Repo>, Refusal> {
    let opened = match path::resolve(path) {
        Some(id) => open(provider, &id, service),
        None => Err(Refusal::NotFound(format!("repository {path} not found"))),
    };
    match opened {
        Err(Refusal::NotFound(_) | Refusal::Forbidden(_) | Refusal::Unauthenticated(_)) if !logged_in => {
            Err(Refusal::Unauthenticated(LOG_IN.into()))
        }
        Err(Refusal::NotFound(_)) => Err(Refusal::NotFound(format!("repository {path} not found"))),
        opened => opened,
    }
}

fn content_type(service: GitService, advertise: bool) -> String {
    let kind = if advertise { "advertisement" } else { "result" };
    format!("application/x-{}-{kind}", service.name())
}

fn no_cache() -> [(&'static str, String); 3] {
    [
        ("Cache-Control", "no-cache, max-age=0, must-revalidate".to_string()),
        ("Pragma", "no-cache".to_string()),
        ("Expires", "Fri, 01 Jan 1980 00:00:00 GMT".to_string()),
    ]
}

fn refuse_http(out: &mut dyn HttpResponder, refusal: &Refusal) {
    let status = match refusal {
        Refusal::Unauthenticated(_) => 401,
        Refusal::Forbidden(_) => 403,
        Refusal::NotFound(_) => 404,
        Refusal::Gone(_) => 410,
        Refusal::Unavailable(_) | Refusal::Busy(_) => 503,
    };
    let mut headers = vec![("Content-Type", "text/plain; charset=utf-8".to_string())];
    if status == 401 {
        headers.push(("WWW-Authenticate", "Basic realm=\"Moqui Git\"".to_string()));
    }
    if matches!(refusal, Refusal::Busy(_)) {
        headers.push(("Retry-After", BUSY_RETRY_SECONDS.to_string()));
    }
    if out.head(status, &headers).is_ok() {
        let body = out.body();
        let _ = writeln!(body, "{}", refusal.message());
        let _ = body.flush();
    }
}

/// One smart-HTTP request, in an entered context (a [`pool`] job). Refusals are HTTP statuses; a failure once the
/// protocol started is an `ERR` line, as git reports it.
pub fn serve_http(request: &GitHttpRequest, body: &mut dyn Read, out: &mut dyn HttpResponder) {
    // the host counts the body as sent; the limit holds for what it inflates to as well
    let mut gunzip;
    let body: &mut dyn Read = if request.gzip {
        gunzip = limited::Capped::new(
            flate2::read::GzDecoder::new(body),
            limited::request_limit(request.service),
        );
        &mut gunzip
    } else {
        body
    };
    // a CI job's token is no user's: it reads its job's repository at its job's commit, and nothing else
    if let Some(job_token) = job_fetch::token_of(request) {
        job_fetch::serve(request, &job_token, body, out);
        return;
    }
    let started = (|| -> Result<(GitProvider, Arc<Repo>, Option<AnonymousSlot>), Refusal> {
        let provider = provider()?;
        let has_credentials = request.authorization.is_some() || request.api_key.is_some();
        if has_credentials && !request.secure {
            return Err(Refusal::Forbidden(INSECURE_CREDENTIALS.into()));
        }
        let logged_in = authenticate(request)?;
        let repo = open_path(&provider, &request.repository, request.service, logged_in)?;
        let slot = if logged_in { None } else { Some(anonymous_slot()?) };
        Ok((provider, repo, slot))
    })();
    // held while the request is served
    let (provider, repo, _anonymous) = match started {
        Ok(started) => started,
        Err(refusal) => {
            if !matches!(refusal, Refusal::Unauthenticated(_) | Refusal::NotFound(_)) {
                tracing::info!(repository = %request.repository, "git request refused: {}", refusal.message());
            }
            refuse_http(out, &refusal.over(request.secure));
            return;
        }
    };
    let mut headers = vec![("Content-Type", content_type(request.service, request.advertise))];
    headers.extend(no_cache());
    if out.head(200, &headers).is_err() {
        return;
    }
    let v2 = wants_v2(request.git_protocol.as_deref()) && request.service == GitService::UploadPack;
    let session = Session {
        provider: &provider,
        repo: &repo,
        transport: "http",
        client: request.client_ip.clone(),
    };
    let outcome = (|| -> Result<(), Error> {
        let out = out.body();
        if request.advertise {
            if v2 {
                return upload::advertise_v2(out);
            }
            pktline::text(out, &format!("# service={}", request.service.name())).map_err(io_error)?;
            pktline::flush(out).map_err(io_error)?;
            let advertised = session.advertised()?;
            return match request.service {
                GitService::UploadPack => upload::advertise_v0(out, &advertised),
                GitService::ReceivePack => receive::advertise(out, &advertised),
            };
        }
        match request.service {
            GitService::UploadPack if v2 => {
                let advertised = session.advertised()?;
                upload::serve_v2(
                    repo.store.as_ref(),
                    &advertised,
                    &session.wanted(),
                    body,
                    out,
                    true,
                    pack_threads(),
                )
            }
            GitService::UploadPack => {
                let advertised = session.advertised()?;
                upload::upload_v0(
                    repo.store.as_ref(),
                    &advertised,
                    &session.wanted(),
                    body,
                    out,
                    true,
                    pack_threads(),
                )
            }
            GitService::ReceivePack => session.push(body, out),
        }
    })();
    if let Err(err) = outcome {
        tracing::warn!(repository = %request.repository, "git {} failed: {err}", request.service.name());
        let out = out.body();
        let _ = pktline::text(out, &format!("ERR {}", err.message()));
        let _ = out.flush();
    }
}

/// One SSH `exec` of git, as `username` (whom the SSH server logged in), in an entered context (a [`pool`] job): the
/// conversation on `input` and `output`, messages on `stderr`. The exit status.
pub fn serve_ssh(
    username: &str,
    command: &str,
    git_protocol: Option<&str>,
    input: &mut dyn Read,
    output: &mut dyn Write,
    stderr: &mut dyn Write,
) -> u32 {
    let fail = |stderr: &mut dyn Write, text: &str| {
        let _ = writeln!(stderr, "fatal: {text}");
        let _ = stderr.flush();
        128
    };
    if lfs::parse_ssh_command(command).is_some() {
        return match lfs::ssh_authenticate(username, command) {
            Ok(answer) => {
                let _ = writeln!(output, "{answer}");
                let _ = output.flush();
                0
            }
            Err(err) => {
                let _ = writeln!(stderr, "{}", err.message());
                let _ = stderr.flush();
                1
            }
        };
    }
    let Some((service, path)) = parse_ssh_command(command) else {
        return fail(stderr, &format!("not a git command: {command}"));
    };
    let started = (|| -> Result<(GitProvider, Arc<Repo>), Refusal> {
        let provider = provider()?;
        moqui_core::user::internal_login_user(username)
            .map_err(|err| Refusal::Unauthenticated(err.message().to_string()))?;
        let repo = open_path(&provider, &path, service, /* logged_in */ true)?;
        Ok((provider, repo))
    })();
    let (provider, repo) = match started {
        Ok(started) => started,
        Err(refusal) => return fail(stderr, refusal.message()),
    };
    let session = Session {
        provider: &provider,
        repo: &repo,
        transport: "ssh",
        client: String::new(),
    };
    let v2 = wants_v2(git_protocol) && service == GitService::UploadPack;
    // a push's whole input is held to what one HTTP request of it may send, an upload-pack conversation to that round by
    // round (upload.rs), so a long negotiation is not refused for its total
    let limit = match service {
        GitService::ReceivePack => limited::request_limit(service),
        GitService::UploadPack => u64::MAX,
    };
    let mut input = BufReader::new(limited::Capped::new(input, limit));
    let outcome = (|| -> Result<(), Error> {
        match service {
            GitService::UploadPack if v2 => {
                upload::advertise_v2(output)?;
                output.flush().map_err(io_error)?;
                let advertised = session.advertised()?;
                upload::serve_v2(
                    repo.store.as_ref(),
                    &advertised,
                    &session.wanted(),
                    &mut input,
                    output,
                    false,
                    pack_threads(),
                )
            }
            GitService::UploadPack => {
                let advertised = session.advertised()?;
                upload::advertise_v0(output, &advertised)?;
                output.flush().map_err(io_error)?;
                upload::upload_v0(
                    repo.store.as_ref(),
                    &advertised,
                    &session.wanted(),
                    &mut input,
                    output,
                    false,
                    pack_threads(),
                )
            }
            GitService::ReceivePack => {
                receive::advertise(output, &session.advertised()?)?;
                output.flush().map_err(io_error)?;
                session.push(&mut input, output)
            }
        }
    })();
    match outcome {
        Ok(()) => 0,
        Err(err) => {
            tracing::warn!(repository = %path, "git {} over SSH failed: {err}", service.name());
            let _ = pktline::text(output, &format!("ERR {}", err.message()));
            let _ = output.flush();
            fail(stderr, err.message())
        }
    }
}

/// Unique names for quarantine directories.
static QUARANTINES: AtomicU64 = AtomicU64::new(0);

/// A new quarantine directory for objects coming into `store`: in its own objects directory when it is on disk (so
/// accepting is a rename), else under `scratch`.
pub(crate) fn quarantine_in(store: &dyn GitStore, scratch: &std::path::Path) -> std::path::PathBuf {
    let name = format!(
        "incoming-{}-{}",
        std::process::id(),
        QUARANTINES.fetch_add(1, Ordering::Relaxed)
    );
    match store.disk_path() {
        Some(path) => path.join("objects").join(name),
        None => scratch.join(name),
    }
}

/// One conversation with a client about one repository.
struct Session<'a> {
    provider: &'a GitProvider,
    repo: &'a Repo,
    transport: &'static str,
    client: String,
}

impl Session<'_> {
    /// The branches and tags, and the heads of the merge requests a reader may fetch.
    fn advertised(&self) -> Result<Advertised, Error> {
        let readable = self.provider.readable_refs(self.repo)?.readable;
        advertised(self.repo.store.as_ref(), &self.repo.definition.branch, readable)
    }

    /// Which objects a fetch may want by id: the commits the readable refs reach.
    fn wanted(&self) -> impl Fn(&[ObjectId]) -> Result<HashSet<ObjectId>, Error> + '_ {
        |ids: &[ObjectId]| self.provider.reachable_of(self.repo, ids)
    }

    fn quarantine_dir(&self) -> std::path::PathBuf {
        let name = format!(
            "incoming-{}-{}",
            std::process::id(),
            QUARANTINES.fetch_add(1, Ordering::Relaxed)
        );
        match self.repo.store.disk_path() {
            // on the repository's own filesystem, so accepting is a rename
            Some(path) => path.join("objects").join(name),
            None => self
                .provider
                .inner
                .runtime_dir
                .join("tmp")
                .join(format!("git-{}-{name}", self.repo.definition.id)),
        }
    }

    /// Whether a command may be made, against the repository with the pushed objects over it: its name, its old
    /// value, what it points to, and the user's authorization for what it does. How it changes the ref: create, update
    /// (a fast-forward), force or delete.
    fn check_command(
        &self,
        view: &dyn GitStore,
        pack: Option<&pack_in::Quarantine<'_>>,
        command: &receive::Command,
    ) -> Result<&'static str, String> {
        let id = &self.repo.definition.id;
        let name = command.name.as_str();
        let valid = gix::validate::reference::name(name.as_bytes().as_bstr()).is_ok();
        // a new value the push did not send must be the pusher's to point a ref at (a commit the readable refs
        // reach, an object one names, a file of such a commit), not only an object of the store; asked first, so
        // an id that is another's and one that is not there are answered alike whatever the ref and the rights
        if let Some(new) = command.new.filter(|new| !pack.is_some_and(|pack| pack.holds(new))) {
            match self.own_value(&new) {
                Ok(true) => {}
                Ok(false) => return Err(format!("missing necessary objects: {new}")),
                Err(err) => return Err(err.message().to_string()),
            }
        }
        if let (true, Some(target)) = (valid, name.strip_prefix(crate::reach::REVIEW_REFS)) {
            return self.check_review(view, command, target).map(|()| "create");
        }
        if !valid || !(name.starts_with("refs/heads/") || name.starts_with("refs/tags/")) {
            return Err(
                "funny refname: only branches (refs/heads/), tags (refs/tags/) and reviews (refs/for/) can be pushed"
                    .into(),
            );
        }
        let current = view.read_ref(name).map_err(|err| err.message().to_string())?;
        if current != command.old {
            return Err("stale info: the ref moved since it was read; fetch first".into());
        }
        let action = match (command.old, command.new) {
            (_, None) => {
                if name == super::ops::branch_ref(&self.repo.definition.branch) {
                    return Err("deletion of the current branch prohibited".into());
                }
                "delete"
            }
            (old, Some(new)) => {
                let kind = view
                    .find(&new)
                    .map_err(|err| err.message().to_string())?
                    .map(|(kind, _)| kind);
                match kind {
                    None => return Err(format!("missing necessary objects: {new}")),
                    Some(kind) if name.starts_with("refs/heads/") && kind != Kind::Commit => {
                        return Err(format!("a branch must point to a commit, and {new} is a {kind}"));
                    }
                    Some(_) => {}
                }
                match old {
                    None => "create",
                    Some(old) if name.starts_with("refs/heads/") => match revwalk::is_ancestor(view, &old, &new) {
                        Ok(true) => "update",
                        Ok(false) => "delete",
                        Err(err) => return Err(err.message().to_string()),
                    },
                    // moving a tag is a forced change
                    Some(_) => "delete",
                }
            }
        };
        permitted(id, action).then_some(()).ok_or(()).map_err(|()| {
            if action == "delete" && command.new.is_some() {
                format!("non-fast-forward: forcing a ref needs the delete permission on {id}")
            } else if !may_push(id) && review_push_enabled() {
                format!(
                    "permission denied: {action} on repository {id}; push to refs/for/<branch> to open a merge request"
                )
            } else {
                format!("permission denied: {action} on repository {id}")
            }
        })?;
        let change = match (action, command.new) {
            ("delete", Some(_)) => "force",
            (action, _) => action,
        };
        // the branch rules, built in: no component's rule can let a push past them
        let found = self
            .provider
            .entity()
            .and_then(|entity| super::rules::rules_for(&entity, id, name))
            .map_err(|err| format!("branch rules not read: {err}"))?;
        super::rules::check_direct(
            &found,
            name,
            super::rules::RefChangeKind::parse(change),
            &super::rules::current_user_in,
        )
        .map_err(|reason| format!("GitProtectedBranch: {reason}"))?;
        Ok(change)
    }

    /// A push: the commands, the pack into quarantine, the checks, then under the repository's lock the objects into
    /// the repository and the ref updates, and the report.
    fn push(&self, input: &mut dyn Read, out: &mut dyn Write) -> Result<(), Error> {
        let mut input = BufReader::new(input);
        let store = self.repo.store.as_ref();
        let definition = &self.repo.definition;
        // a user with no push right pushes for review only: less is read from them, and their refused pushes count
        let viewer = !may_push(&definition.id);
        let request = match receive::read_request(&mut input, &receive::RequestLimits::of(viewer)) {
            Ok(Some(request)) => request,
            Ok(None) => return Ok(()),
            Err(err) => {
                if viewer {
                    self.provider.note_review_refusal();
                }
                return Err(err);
            }
        };
        // an agent's push says so (Dev AIDE's do): it can only take from what the user's own push may do
        if request.options.iter().any(|option| option == AGENT_OPTION) {
            ExecutionContext::with_current(|ec| {
                if ec.agent_origin().is_none() {
                    ec.set_agent_origin(Some(AgentOrigin {
                        agent_id: "_NA_".to_string(),
                        run_id: None,
                        withheld: None,
                        floor_scope: None,
                        mesh_session: None,
                    }));
                }
            });
        }
        if let Some(reason) = Some(viewer)
            .filter(|viewer| *viewer)
            .and_then(|_| self.provider.review_refusals_over())
        {
            // before the pack is read
            tracing::info!(repository = %definition.id, "a push for review was refused: {reason}");
            let results = vec![Err(reason.clone()); request.commands.len()];
            return receive::report(out, &request, Err(reason), &results);
        }
        let refs_before = store.list_refs("refs/")?;
        // each command's change type while it may still be made, else why not
        let mut results: Vec<Result<&'static str, String>> = vec![Ok("update"); request.commands.len()];
        let needs_pack = request.commands.iter().any(|command| command.new.is_some());
        let mut quarantine = None;
        if needs_pack {
            let dir = self.quarantine_dir();
            // a user with no push right brings at most what one push for review may: the rest is not read
            let cap: u64 = crate::number_setting("review-max-push-bytes", 50 * 1024 * 1024);
            // and a smaller object, in a shallower delta chain
            let limits = pack_in::PackLimits::of(viewer);
            let (received, cut) = if cap > 0 && viewer {
                let mut limited = BufReader::new((&mut input).take(cap.saturating_add(1)));
                let received = pack_in::receive(store, &mut limited, &dir, limits, pack_threads());
                (received, limited.get_ref().limit() == 0)
            } else {
                let received = pack_in::receive(store, &mut input, &dir, limits, pack_threads());
                (received, false)
            };
            match received {
                Ok(received) => quarantine = Some(received),
                // cut off at the cap: said as the cap, not as a broken pack
                Err(_) if cut => {
                    let reason = format!(
                        "GitReviewPushTooLarge: a push for review is at most {cap} bytes (push to a fork for more)"
                    );
                    tracing::info!(repository = %definition.id, "a push for review was cut off at {cap} bytes");
                    self.provider.note_review_refusal();
                    let results = vec![Err(reason.clone()); request.commands.len()];
                    return receive::report(out, &request, Err(reason), &results);
                }
                // a delta against an object the store does not have: answered as one against an object that is
                // another's is below (the same message, the same report, the same row of the push log), so a
                // push does not tell which ids the store holds
                Err(err) if err.message().starts_with(pack_in::MISSING_OBJECT) => {
                    tracing::warn!(repository = %definition.id, "a pushed pack is incomplete: {err}");
                    receive::message(out, &request, err.message())?;
                    for result in &mut results {
                        *result = Err("missing necessary objects".into());
                    }
                }
                Err(err) => {
                    if viewer {
                        self.provider.note_review_refusal();
                    }
                    tracing::warn!(repository = %definition.id, "a pushed pack was refused: {err}");
                    let results = vec![Err("unpacker error".to_string()); request.commands.len()];
                    return receive::report(out, &request, Err(err.message().to_string()), &results);
                }
            }
        }
        let shallow: HashSet<ObjectId> = request.shallow.iter().copied().collect();
        if let Some(received) = &quarantine {
            if let Err(err) = received.check_closure(&shallow) {
                tracing::warn!(repository = %definition.id, "a pushed pack is incomplete: {err}");
                receive::message(out, &request, err.message())?;
                for result in &mut results {
                    *result = Err("missing necessary objects".into());
                }
            } else {
                // the commits the pushed ones build on: the repository's own, not another's of its store
                let linked = received.linked();
                let review_targets: Vec<String> = request
                    .commands
                    .iter()
                    .filter_map(|command| command.name.strip_prefix(crate::reach::REVIEW_REFS))
                    .map(str::to_string)
                    .collect();
                let foreign = self.own_history(&linked).and_then(|foreign| match foreign {
                    Some(foreign) => Ok(Some(foreign)),
                    // then the trees, blobs and delta bases it names: files of commits the pusher reads
                    None => self.foreign_object(&received.named(), &review_targets, &linked),
                });
                match foreign {
                    Ok(None) => {}
                    Ok(Some(foreign)) => {
                        tracing::warn!(repository = %definition.id, "a push builds on {foreign}, which no ref here reaches");
                        receive::message(
                            out,
                            &request,
                            &format!("{}{foreign}, which a pushed object refers to", pack_in::MISSING_OBJECT),
                        )?;
                        for result in &mut results {
                            *result = Err("missing necessary objects".into());
                        }
                    }
                    Err(err) => {
                        for result in &mut results {
                            *result = Err(err.message().to_string());
                        }
                    }
                }
            }
        }
        // the files the push brings, scanned for malware before a lock is taken or anybody can read one
        if let Some(received) = quarantine.as_ref().filter(|_| results.iter().any(Result::is_ok)) {
            if let Err(err) = received.scan(&format!("git push to {}", definition.id)) {
                receive::message(out, &request, err.message())?;
                results.fill(Err("a file was refused by the check for malware".into()));
            }
        }
        let for_review = |index: usize| request.commands[index].name.starts_with(crate::reach::REVIEW_REFS);
        let pack_bytes = quarantine.as_ref().map_or(0, pack_in::Quarantine::pack_bytes);
        // a user with no push right sends objects only for review, within the server's caps, which count what the
        // objects inflate to (a db repository stores a large one inflated) as a proposal's content is counted
        let capped = (0..request.commands.len()).any(for_review) && viewer;
        let pack_bytes = if capped {
            pack_bytes.max(quarantine.as_ref().map_or(0, pack_in::Quarantine::inflated_bytes))
        } else {
            pack_bytes
        };
        let over_cap = if capped {
            self.provider.review_cap(pack_bytes)
        } else {
            None
        };
        let mut origin = events::UpdateOrigin {
            source: "push",
            transport: self.transport,
            user_id: current_user(),
            remote_address: Some(self.client.clone()).filter(|client| !client.is_empty()),
            push_options: request.options.clone(),
            pack_bytes,
            review_push: false,
            merge: None,
            no_events: false,
        };
        let refs: Vec<events::RefUpdate> = {
            let view: &dyn GitStore = match &quarantine {
                Some(received) => received,
                None => store,
            };
            for (index, (command, result)) in request.commands.iter().zip(results.iter_mut()).enumerate() {
                if result.is_ok() {
                    *result = self.check_command(view, quarantine.as_ref(), command);
                }
                if let (true, true, Some(reason)) = (result.is_ok(), for_review(index), &over_cap) {
                    *result = Err(reason.clone());
                }
            }
            origin.review_push = capped && (0..results.len()).any(|index| for_review(index) && results[index].is_ok());
            let refs: Vec<events::RefUpdate> = request
                .commands
                .iter()
                .zip(&results)
                .map(|(command, result)| events::RefUpdate {
                    name: command.name.clone(),
                    old: command.old,
                    new: command.new,
                    change_type: match (result, command.old, command.new) {
                        (Ok(change_type), _, _) => (*change_type).to_string(),
                        (_, None, _) => "create".into(),
                        (_, _, None) => "delete".into(),
                        _ => "update".into(),
                    },
                })
                .collect();
            // gitECA pre-receive and pre-ref-update rules, on the refs the push may still make
            let candidates: Vec<usize> = (0..results.len()).filter(|index| results[*index].is_ok()).collect();
            if !candidates.is_empty() {
                let decided = events::pre_receive(
                    view,
                    &definition.id,
                    &definition.branch,
                    &origin,
                    &refs_before,
                    &refs,
                    &candidates,
                );
                for message in &decided.messages {
                    receive::message(out, &request, message)?;
                }
                if let Some(reason) = &decided.refused {
                    receive::message(out, &request, &format!("push declined: {reason}"))?;
                    for index in &candidates {
                        results[*index] = Err(format!("pre-receive hook declined: {reason}"));
                    }
                }
                for (index, reason) in &decided.refused_refs {
                    receive::message(out, &request, &format!("{} declined: {reason}", refs[*index].name))?;
                    results[*index] = Err(format!("hook declined: {reason}"));
                }
            }
            refs
        };
        if request.has("atomic") && results.iter().any(Result::is_err) {
            for result in &mut results {
                if result.is_ok() {
                    *result = Err("atomic push failed".into());
                }
            }
        }
        let accepted: Vec<usize> = (0..results.len()).filter(|index| results[*index].is_ok()).collect();
        // what a rule refused is not counted toward the account's cap
        origin.review_push = capped && accepted.iter().any(|index| for_review(*index));
        let recorded: Vec<(events::RefUpdate, String)> = refs
            .iter()
            .zip(&results)
            .map(|(reference, result)| {
                (
                    reference.clone(),
                    match result {
                        Ok(_) => "pending".to_string(),
                        Err(reason) => reason.clone(),
                    },
                )
            })
            .collect();
        let update_id = self
            .provider
            .begin_update(&definition.id, &origin, &refs_before, &recorded);
        if !accepted.is_empty() {
            // with the other cluster members' writers of a repository on shared storage too (shared.rs): the lease
            // before this process's lock, so no push holds the lock while it waits on another member
            let shared = self.provider.shared_turn(&definition.id, definition.kind);
            let lock = self.provider.lock_of(&definition.id);
            let _turn = moqui_lib::sync::lock(&lock);
            // the row as it is now, under the lock: a repository archived or deleted while the pack came in takes
            // nothing (delete#GitRepository marks it first, so no object is stored under an id that is going); and
            // the lease still this member's (fencing: crate::lease)
            let stored = match &shared {
                Ok(lease) => self
                    .provider
                    .still_writable(&definition.id)
                    .and_then(|()| crate::lease::check(lease.as_ref())),
                Err(err) => Err(Error::new(err.message())),
            }
            .and_then(|()| match quarantine.as_mut() {
                Some(received) => received.accept().map(|_| ()),
                None => Ok(()),
            });
            match stored {
                Err(err) => {
                    tracing::error!(repository = %definition.id, "pushed objects not stored: {err}");
                    for index in &accepted {
                        results[*index] = Err(format!("cannot store the objects: {}", err.message()));
                    }
                }
                Ok(()) => {
                    // a ref for review is no ref of the repository: its merge request's head is set after
                    let accepted: Vec<usize> = accepted.iter().copied().filter(|index| !for_review(*index)).collect();
                    let edits: Vec<RefEdit> = accepted
                        .iter()
                        .map(|index| {
                            let command = &request.commands[*index];
                            RefEdit {
                                name: command.name.clone(),
                                expected: command.old,
                                new: command.new,
                            }
                        })
                        .collect();
                    let moved = if edits.is_empty() {
                        Ok(Vec::new())
                    } else {
                        match &shared {
                            Ok(lease) => crate::lease::check(lease.as_ref()),
                            Err(err) => Err(Error::new(err.message())),
                        }
                        .and_then(|()| store.update_refs(&edits, request.has("atomic")))
                    };
                    match moved {
                        Ok(outcomes) => {
                            for (index, outcome) in accepted.iter().zip(outcomes) {
                                match outcome {
                                    RefOutcome::Updated => {}
                                    RefOutcome::Stale => {
                                        results[*index] = Err("stale info: the ref moved; fetch first".into());
                                    }
                                    RefOutcome::Aborted => results[*index] = Err("atomic push failed".into()),
                                }
                            }
                        }
                        Err(err) => {
                            tracing::error!(repository = %definition.id, "refs not updated: {err}");
                            for index in &accepted {
                                results[*index] = Err(format!("failed to update ref: {}", err.message()));
                            }
                        }
                    }
                }
            }
        }
        drop(quarantine);
        // outside the lock: the merge request services take it to set the head's ref
        for index in (0..results.len()).filter(|index| for_review(*index)) {
            if results[index].is_err() {
                continue;
            }
            match self.propose(&request.commands[index], &request.options) {
                Ok(lines) => {
                    for line in lines {
                        receive::message(out, &request, &line)?;
                    }
                }
                Err(reason) => {
                    tracing::warn!(repository = %definition.id, "a push for review opened no merge request: {reason}");
                    results[index] = Err(reason);
                }
            }
        }
        let results: Vec<Result<(), String>> = results.into_iter().map(|result| result.map(|_| ())).collect();
        if results.iter().any(Result::is_ok) {
            self.updated(&request, &results, &refs_before);
        }
        if viewer && results.iter().any(Result::is_err) {
            self.provider.note_review_refusal();
        }
        receive::report(out, &request, Ok(()), &results)?;
        if let Some(update_id) = update_id {
            let outcomes: Vec<(String, String)> = request
                .commands
                .iter()
                .zip(&results)
                .map(|(command, result)| {
                    (
                        command.name.clone(),
                        match result {
                            Ok(()) => "ok".to_string(),
                            Err(reason) => reason.clone(),
                        },
                    )
                })
                .collect();
            self.provider.finish_update(&definition.id, &update_id, &outcomes);
        }
        Ok(())
    }

    /// After a push changed refs: the head on the repository's row, the default branch of an empty repository, and
    /// a fresh open of a repository on disk (gix sizes its pack slots when it opens).
    fn updated(
        &self,
        request: &receive::PushRequest,
        results: &[Result<(), String>],
        refs_before: &[(String, ObjectId)],
    ) {
        let definition = &self.repo.definition;
        let made: Vec<&receive::Command> = request
            .commands
            .iter()
            .zip(results)
            .filter(|(_, result)| result.is_ok())
            .map(|(command, _)| command)
            .collect();
        let branch_ref = super::ops::branch_ref(&definition.branch);
        let mut head = made
            .iter()
            .find(|command| command.name == branch_ref)
            .map(|command| command.new);
        if refs_before.is_empty() && !definition.branch_explicit && head.is_none() {
            // the first push to an empty repository whose row names no branch: its main branch is the default
            let created: Vec<&str> = made
                .iter()
                .filter(|command| command.new.is_some())
                .filter_map(|command| command.name.strip_prefix("refs/heads/"))
                .collect();
            let chosen = ["main", "master"]
                .into_iter()
                .find(|name| created.contains(name))
                .or_else(|| created.first().copied());
            if let Some(chosen) = chosen {
                self.provider.set_default_branch(&definition.id, chosen);
                head = made
                    .iter()
                    .find(|command| command.name == format!("refs/heads/{chosen}"))
                    .map(|command| command.new);
            }
        }
        match head {
            Some(head) => self.provider.remember_head(&definition.id, head),
            None => self.provider.remember_update(&definition.id),
        }
        if definition.kind != RepositoryKind::Db {
            self.provider.refresh(&definition.id);
        }
        tracing::info!(
            repository = %definition.id,
            transport = self.transport,
            "push updated {} of {} refs",
            made.len(),
            request.commands.len()
        );
    }
}
