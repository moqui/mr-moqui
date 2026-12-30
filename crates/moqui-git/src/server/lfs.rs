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

//! Git LFS at `/git/<repositoryId>.git/info/lfs/`: the batch API (`objects/batch`, the basic transfer), the objects
//! themselves (`PUT` and `GET objects/<oid>`, streamed, with a byte range), `verify`, and the locks API (`locks`,
//! `locks/verify`, `locks/<id>/unlock`). Where an object's content is, a content blob of the database or a file of a
//! repository on disk, is `lfs_store.rs`'s; a repository has an object (`moqui.resource.GitLfsObject`) only once the
//! content was uploaded to it, so knowing an oid does not reach another repository's file. Over SSH,
//! `git-lfs-authenticate` gives git-lfs the HTTPS endpoint and a token for it.
//!
//! The actions a batch answers carry a `MoquiLfs` token in their `Authorization` header: the user, repository,
//! operation and expiry, signed with `git-server@lfs-token-key` (or `git-server@lfs-token-key-previous`, while a key is rotated).
//! The token only says who the user is: each request is authorized again, as any other is. Guide:
//! `docs/interfaces/Git-Hosting.md`, Large files.

use std::collections::{BTreeSet, HashMap};
use std::io::Read;
use std::sync::Arc;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use hmac::{Hmac, KeyInit, Mac};
use moqui_lib::object::{basic_convert, Value};
use serde_json::{json, Value as Json};
use sha2::Sha256;

use super::{
    anonymous_slot, authenticate_with, configured_base_url, current_user, may_push, open_path, path, provider,
    public_base_url, AnonymousSlot, GitService, HttpResponder, Refusal,
};
use crate::lfs_store::{Incoming, NotStored, Recorded};
use crate::{Definition, GitProvider, Repo, RepositoryKind};
use moqui_core::context::{Error, ExecutionContext};
use moqui_core::entity::EntityValue;
use moqui_core::resource::blob::{is_blob_id, BlobStore};
use moqui_core::resource::malware;
use moqui_core::resource::source::{SourceReader, READ_WINDOW};

pub const GIT_LFS_OBJECT: &str = "moqui.resource.GitLfsObject";
pub const GIT_LFS_LOCK: &str = "moqui.resource.GitLfsLock";

const LFS_TYPE: &str = "application/vnd.git-lfs+json";
/// A batch or locks request body.
const MAX_JSON: u64 = 1024 * 1024;
const MAX_BATCH: usize = 1000;
const BATCH_TOKEN_SECONDS: i64 = 15 * 60;
const SSH_TOKEN_SECONDS: i64 = 60 * 60;
const DEFAULT_MAX_OBJECT: u64 = 5 * 1024 * 1024 * 1024;

/// One request to the LFS endpoint of a repository.
#[derive(Clone, Debug, Default)]
pub struct LfsHttpRequest {
    /// The repository's path, as [`super::repository_of`] gives it.
    pub repository: String,
    pub method: String,
    /// The path after `info/lfs/`.
    pub path: String,
    pub query: String,
    pub authorization: Option<String>,
    pub api_key: Option<String>,
    pub range: Option<String>,
    pub content_length: Option<u64>,
    /// Credentials may be taken: as for [`super::GitHttpRequest::secure`].
    pub secure: bool,
    pub client_ip: String,
    /// The address the client asked at, `https://host:port`, by its `Host` or what a believed proxy says of it: the
    /// links of the answer begin with it where the conf names no `public-url`. The answer goes to nobody else (it is
    /// not stored), so a client that names another host misleads itself alone.
    pub origin: Option<String>,
}

/// The conf's `git-server` `lfs-upload-check-service`: the service asked before an upload is accepted, none when
/// empty.
fn upload_check_service() -> String {
    crate::setting("lfs-upload-check-service")
}

/// When the upload check is asked of objects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Asked {
    /// Before they are taken: `uploadBytes` is what they would add.
    Before,
    /// Again once they are the repository's (`stored` true, `uploadBytes` 0: a count of the repository's objects
    /// holds them already). Uploads that were each within a limit when they asked can be past it together; the one
    /// that finds it so is refused and its object taken back, so what a repository keeps never passes what the
    /// service allows, however many uploads run at once.
    After,
}

/// Ask the service the conf names (`git-server` `lfs-upload-check-service`) whether these objects, new to the
/// repository, may be its Git LFS objects: an application's quota (plans/Dogfood.md, N-LFS-HOOK), which a push's
/// pre-receive rules never see. Asked by the batch API, by an upload, and by a write of an LFS-tracked file through
/// Moqui (`link_lfs`). `Err` is the refusal for whoever asked: the service's errors, which are taken out of the
/// message facade again (the errors that were there stay). A service that cannot be called refuses too: the check
/// guards storage.
pub(crate) fn check_upload(repository_id: &str, objects: &[(String, u64)], when: Asked) -> Result<(), String> {
    let service = upload_check_service();
    if service.is_empty() || objects.is_empty() {
        return Ok(());
    }
    let total: u64 = match when {
        Asked::Before => objects.iter().map(|(_, size)| *size).sum(),
        Asked::After => 0,
    };
    let long = |value: u64| Value::I64(i64::try_from(value).unwrap_or(i64::MAX));
    let mut parameters = std::collections::BTreeMap::new();
    parameters.insert("repositoryId".to_string(), Value::string(repository_id));
    parameters.insert("userId".to_string(), current_user().map_or(Value::Null, Value::string));
    parameters.insert("uploadBytes".to_string(), long(total));
    parameters.insert("objectCount".to_string(), long(objects.len() as u64));
    parameters.insert("stored".to_string(), Value::Bool(when == Asked::After));
    let object_list = objects
        .iter()
        .map(|(oid, size)| crate::values::map([("oid", Value::string(oid)), ("size", long(*size))]))
        .collect();
    parameters.insert("objectList".to_string(), Value::List(object_list));
    // the application's own code, as a gitECA rule is: authorization off
    let _authz = crate::rows_guard();
    // errors a caller left before (a service that writes a file after an error of its own) are set aside while the
    // check runs: with them there it would be passed over, which would let the upload in. They come back after it,
    // and the check's own errors are taken out: they are the refusal, told once.
    ExecutionContext::with_current(|ctx| ctx.message().push_errors());
    let called = moqui_core::service::sync(&service, &parameters);
    let mut errors = ExecutionContext::with_current(|ctx| {
        let mut message = ctx.message();
        // every error there now is the check's: the mark of an empty list
        let errors = message.take_errors_since(Default::default());
        message.pop_errors();
        errors
    })
    .unwrap_or_default();
    if let Err(err) = called {
        tracing::error!(repository = %repository_id, service = %service, "the LFS upload check failed: {}", err.message());
        if errors.is_empty() {
            errors.push("the upload could not be checked".to_string());
        }
    }
    if errors.is_empty() {
        return Ok(());
    }
    Err(format!("upload declined: {}", errors.join("; ")))
}

/// The conf's `git-server` `lfs-max-object-size`: the largest object, 5 GiB.
pub fn max_object_size() -> u64 {
    crate::setting("lfs-max-object-size")
        .parse::<u64>()
        .ok()
        .filter(|size| *size > 0)
        .unwrap_or(DEFAULT_MAX_OBJECT)
}

/// The most LFS locks a repository has: `git-server` `lfs-max-locks` (1000); no cap when it is 0.
fn max_locks() -> usize {
    match crate::setting("lfs-max-locks").parse::<usize>() {
        Ok(0) => usize::MAX,
        Ok(most) => most,
        Err(_) => 1000,
    }
}

/// The most LFS locks one `locks` or `locks/verify` request answers: `git-server` `lfs-locks-max-page` (100).
fn locks_max_page() -> usize {
    crate::setting("lfs-locks-max-page")
        .parse::<usize>()
        .ok()
        .filter(|most| *most > 0)
        .unwrap_or(100)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Operation {
    Download,
    Upload,
}

impl Operation {
    fn code(self) -> &'static str {
        match self {
            Operation::Download => "d",
            Operation::Upload => "u",
        }
    }
}

/// What a token says.
struct Token {
    username: String,
    repository: String,
    operation: Operation,
    /// The scope of the narrow credential (an app password, an access token) whose request the token was made in.
    scope: Option<String>,
}

fn now_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_secs()).ok())
        .unwrap_or(0)
}

/// A token key, the `git-server` attribute `name` (`lfs-token-key`): set, and not the placeholder the conf ships; None
/// when empty or not yet generated. Read with no context too (an SSH session's git-lfs-authenticate).
fn key(name: &str) -> Option<String> {
    Some(moqui_core::context::conf_env::setting(&format!("git-server@{name}")))
        .filter(|key| !key.is_empty() && !key.ends_with("CHANGEME"))
}

fn tag(key: &[u8], payload: &str) -> Result<Vec<u8>, Error> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).map_err(|err| Error::new(format!("the LFS token key: {err}")))?;
    mac.update(payload.as_bytes());
    Ok(mac.finalize().into_bytes().to_vec())
}

/// The keys tokens are signed and checked with: the keyring's `lfs-token` purpose, its versions each a key of its own
/// (plans/archive/Sealed-Secrets.md §3.11), so `moqui operator rotate lfs-token` changes the key while tokens of the version
/// before still read for their life; with no keyring (no seal) `git-server@lfs-token-key`, as before. The conf's key,
/// and `lfs-token-key-previous`, still read while the keyring lets the key from the conf verify.
fn token_keys() -> Result<moqui_core::seal::keyring::SigningKeys, Error> {
    moqui_core::seal::keyring::signing_keys(moqui_core::seal::keyring::LFS_TOKEN, "git-lfs-token", || {
        key("lfs-token-key")
            .map(|key| zeroize::Zeroizing::new(key.into_bytes()))
            .ok_or_else(|| Error::new("git-server@lfs-token-key is not set"))
    })
}

/// The `Authorization` header value of a token for `username` to `operation` on `repository`, for `seconds`.
fn issue(username: &str, repository: &str, operation: Operation, seconds: i64) -> Result<String, Error> {
    let keys = token_keys()?;
    let scope = moqui_core::user::withhold::floor_scope();
    let scope = scope.as_deref();
    issue_with(keys.signing_key(), username, repository, operation, seconds, scope)
}

fn issue_with(
    key: impl AsRef<[u8]>,
    username: &str,
    repository: &str,
    operation: Operation,
    seconds: i64,
    scope: Option<&str>,
) -> Result<String, Error> {
    let mut nonce = [0u8; 9];
    getrandom::fill(&mut nonce).map_err(|err| Error::new(format!("could not read random bytes: {err}")))?;
    let payload = json!({
        "u": username,
        "r": repository,
        "o": operation.code(),
        "e": now_seconds() + seconds,
        "n": URL_SAFE_NO_PAD.encode(nonce),
        "s": scope,
    })
    .to_string();
    let encoded = URL_SAFE_NO_PAD.encode(payload.as_bytes());
    let signature = URL_SAFE_NO_PAD.encode(tag(key.as_ref(), &encoded)?);
    Ok(format!("MoquiLfs v1.{encoded}.{signature}"))
}

/// The token of a `MoquiLfs` header: `None` for another kind of header, an error for a token that is not good (a
/// wrong signature, expired).
fn read_token(header: &str) -> Option<Result<Token, Refusal>> {
    let keys: Vec<zeroize::Zeroizing<Vec<u8>>> = match token_keys() {
        Ok(keys) => {
            // the conf's previous key reads while the conf's key does (with no keyring, or while the keyring lets it)
            let conf_reads = keys.generation().is_none() || keys.verifying_key(None).is_some();
            let mut held: Vec<zeroize::Zeroizing<Vec<u8>>> = keys
                .verifying()
                .map(|(_, key)| zeroize::Zeroizing::new(key.to_vec()))
                .collect();
            if conf_reads {
                held.extend(key("lfs-token-key-previous").map(|key| zeroize::Zeroizing::new(key.into_bytes())));
            }
            held
        }
        Err(err) => {
            tracing::warn!(error = %err, "the LFS token keys could not be read; the token is refused");
            Vec::new()
        }
    };
    read_token_with(&keys, header)
}

fn read_token_with<K: AsRef<[u8]>>(keys: &[K], header: &str) -> Option<Result<Token, Refusal>> {
    let token = header.trim().strip_prefix("MoquiLfs ")?.trim();
    let refused = |why: &str| {
        Some(Err(Refusal::Unauthenticated(format!(
            "the LFS token is not valid: {why}"
        ))))
    };
    let Some(rest) = token.strip_prefix("v1.") else {
        return refused("not a version 1 token");
    };
    let Some((encoded, signature)) = rest.split_once('.') else {
        return refused("no signature");
    };
    let Ok(signature) = URL_SAFE_NO_PAD.decode(signature) else {
        return refused("the signature is not base64");
    };
    let signed = keys.iter().any(|key| {
        Hmac::<Sha256>::new_from_slice(key.as_ref()).is_ok_and(|mut mac| {
            mac.update(encoded.as_bytes());
            mac.verify_slice(&signature).is_ok()
        })
    });
    if !signed {
        return refused("the signature does not match");
    }
    let Some(payload) = URL_SAFE_NO_PAD
        .decode(encoded)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Json>(&bytes).ok())
    else {
        return refused("the payload is not JSON");
    };
    if payload["e"].as_i64().is_none_or(|expires| expires < now_seconds()) {
        return refused("it has expired");
    }
    let operation = match payload["o"].as_str() {
        Some("d") => Operation::Download,
        Some("u") => Operation::Upload,
        _ => return refused("no operation"),
    };
    Some(Ok(Token {
        username: payload["u"].as_str().unwrap_or_default().to_string(),
        repository: payload["r"].as_str().unwrap_or_default().to_string(),
        operation,
        scope: payload["s"].as_str().map(str::to_string),
    }))
}

fn text(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::Null => None,
        value => Some(moqui_lib::object::to_plain_string(value)).filter(|text| !text.is_empty()),
    }
}

/// A JSON response.
fn send(out: &mut dyn HttpResponder, status: u16, body: &Json) {
    let text = body.to_string();
    let mut headers = vec![
        ("Content-Type", LFS_TYPE.to_string()),
        ("Cache-Control", "no-store".to_string()),
        ("Content-Length", text.len().to_string()),
    ];
    if status == 401 {
        headers.extend(login_headers());
    }
    if out.head(status, &headers).is_ok() {
        let writer = out.body();
        let _ = writer.write_all(text.as_bytes());
        let _ = writer.flush();
    }
}

/// What a 401 carries, so git-lfs asks git's credential helper for a login.
fn login_headers() -> [(&'static str, String); 2] {
    [
        ("LFS-Authenticate", "Basic realm=\"Moqui Git\"".to_string()),
        ("WWW-Authenticate", "Basic realm=\"Moqui Git\"".to_string()),
    ]
}

fn message(status: u16, text: &str) -> (u16, Json) {
    (status, json!({ "message": text }))
}

pub(super) fn refuse(out: &mut dyn HttpResponder, refusal: &Refusal) {
    let status = match refusal {
        Refusal::Unauthenticated(_) => 401,
        Refusal::Forbidden(_) => 403,
        Refusal::NotFound(_) => 404,
        Refusal::Gone(_) => 410,
        Refusal::Unavailable(_) | Refusal::Busy(_) => 503,
    };
    let text = json!({ "message": refusal.message() }).to_string();
    let mut headers = vec![
        ("Content-Type", LFS_TYPE.to_string()),
        ("Cache-Control", "no-store".to_string()),
        ("Content-Length", text.len().to_string()),
    ];
    if status == 401 {
        headers.extend(login_headers());
    }
    if matches!(refusal, Refusal::Busy(_)) {
        headers.push(("Retry-After", super::BUSY_RETRY_SECONDS.to_string()));
    }
    if out.head(status, &headers).is_ok() {
        let writer = out.body();
        let _ = writer.write_all(text.as_bytes());
        let _ = writer.flush();
    }
}

/// The body of a JSON request, at most [`MAX_JSON`] bytes.
fn read_json(body: &mut dyn Read) -> Result<Json, (u16, Json)> {
    let mut bytes = Vec::new();
    <&mut dyn Read as Read>::take(body, MAX_JSON + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| message(400, &format!("the request body could not be read: {err}")))?;
    if bytes.len() as u64 > MAX_JSON {
        return Err(message(413, "the request body is too large"));
    }
    if bytes.is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_slice(&bytes).map_err(|err| message(422, &format!("the request body is not JSON: {err}")))
}

/// A request that may go on: the operation of its token, its repository, and its slot when it has no user.
struct Started {
    provider: GitProvider,
    token: Option<Operation>,
    repo: Arc<Repo>,
    _anonymous: Option<AnonymousSlot>,
}

/// Serve one request to a repository's LFS endpoint, in an entered context (a job of the git [`super::pool`]).
pub fn serve_lfs(request: &LfsHttpRequest, body: &mut dyn Read, out: &mut dyn HttpResponder) {
    let started = (|| -> Result<Started, Refusal> {
        let provider = provider()?;
        let has_credentials = request.authorization.is_some() || request.api_key.is_some();
        if has_credentials && !request.secure {
            return Err(Refusal::Forbidden(super::INSECURE_CREDENTIALS.into()));
        }
        let (token, logged_in) = match request.authorization.as_deref().and_then(read_token) {
            Some(token) => {
                // a token that is not good is credentials that are not valid, as a wrong password is
                let token = token.inspect_err(|_| moqui_core::web::note_auth_failure())?;
                // a token names its repository by id, a request by a path
                if path::resolve(&request.repository).as_deref() != Some(token.repository.as_str()) {
                    return Err(Refusal::Unauthenticated(
                        "the LFS token is for another repository".into(),
                    ));
                }
                moqui_core::user::internal_login_scoped(&token.username, token.scope.as_deref())
                    .map_err(|err| Refusal::Unauthenticated(err.message().to_string()))?;
                (Some(token.operation), true)
            }
            None => (
                None,
                moqui_core::user::with_client_ip(&request.client_ip, || {
                    authenticate_with(request.authorization.as_deref(), request.api_key.as_deref())
                })?,
            ),
        };
        let repo = open_path(&provider, &request.repository, GitService::UploadPack, logged_in)?;
        let slot = if logged_in { None } else { Some(anonymous_slot()?) };
        Ok(Started {
            provider,
            token,
            repo,
            _anonymous: slot,
        })
    })();
    // the slot is held while the request is served
    let Started {
        provider,
        token,
        repo,
        _anonymous,
    } = match started {
        Ok(started) => started,
        Err(refusal) => {
            refuse(out, &refusal.over(request.secure));
            return;
        }
    };
    let lfs = Lfs {
        repository: repo.definition.id.clone(),
        definition: repo.definition.clone(),
        mirror: repo.definition.kind == RepositoryKind::Remote,
        archived: repo.definition.archived,
        token,
        provider,
        base: configured_base_url()
            .or_else(|| request.origin.clone())
            .unwrap_or_else(public_base_url),
    };
    let path = request.path.trim_matches('/');
    let outcome = match (request.method.as_str(), path) {
        ("POST", "objects/batch") => lfs.batch(body).map(|reply| send(out, reply.0, &reply.1)),
        ("GET", path) if let Some(oid) = path.strip_prefix("objects/") => {
            return lfs.download(oid, request, out);
        }
        ("PUT", path) if let Some(oid) = path.strip_prefix("objects/") => {
            lfs.upload(oid, request, body).map(|reply| send(out, reply.0, &reply.1))
        }
        ("POST", "verify") => lfs.verify(body).map(|reply| send(out, reply.0, &reply.1)),
        ("GET", "locks") => lfs.list_locks(&request.query).map(|reply| send(out, reply.0, &reply.1)),
        ("POST", "locks") => lfs.create_lock(body).map(|reply| send(out, reply.0, &reply.1)),
        ("POST", "locks/verify") => lfs.verify_locks(body).map(|reply| send(out, reply.0, &reply.1)),
        ("POST", path)
            if let Some(id) = path
                .strip_prefix("locks/")
                .and_then(|rest| rest.strip_suffix("/unlock")) =>
        {
            lfs.unlock(id, body).map(|reply| send(out, reply.0, &reply.1))
        }
        _ => Err(message(404, "no such LFS endpoint")),
    };
    if let Err((status, body)) = outcome {
        // no login is asked for over a transport that takes no credentials (SEC-GIT-09)
        let (status, body) = if status == 401 && !request.secure {
            message(403, super::INSECURE_SIGN_IN)
        } else {
            (status, body)
        };
        send(out, status, &body);
    }
}

/// A request's repository and how its user came.
struct Lfs {
    /// The repository's id.
    repository: String,
    definition: Definition,
    mirror: bool,
    /// Archived (read only), or being deleted, when the request came in.
    archived: bool,
    /// The operation of the token the user came with; `None` for credentials.
    token: Option<Operation>,
    provider: GitProvider,
    /// The address the links of the answer begin with.
    base: String,
}

type Reply = Result<(u16, Json), (u16, Json)>;

impl From<NotStored> for (u16, Json) {
    fn from(not_stored: NotStored) -> Self {
        message(not_stored.status, not_stored.error.message())
    }
}

impl Lfs {
    /// A user is logged in: what names users (locks) and every write is for one, whatever anyone may view.
    fn logged_in(&self) -> Result<(), (u16, Json)> {
        match current_user() {
            Some(_) => Ok(()),
            None => Err(message(401, super::LOG_IN)),
        }
    }

    /// The user may change the repository's LFS objects and locks.
    fn may_write(&self) -> Result<(), (u16, Json)> {
        // a request with no credentials that reads a public repository: a write asks for a login, before anything
        // is said of the repository
        self.logged_in()?;
        if self.token == Some(Operation::Download) {
            return Err(message(403, "this token is for downloads"));
        }
        if self.mirror {
            return Err(message(403, "the repository is a read-only mirror"));
        }
        // as a push is refused (server::open): an archived repository is read only
        if self.archived {
            return Err(message(
                403,
                &format!("repository {} is archived and read only", self.repository),
            ));
        }
        if !may_push(&self.repository) {
            return Err(message(
                403,
                &format!("you may not push to repository {}", self.repository),
            ));
        }
        Ok(())
    }

    /// Make a row of the repository (an object, a lock) under its lock, after reading its row again, as a push stores
    /// its objects: a repository archived or deleted since the request came in takes nothing, and
    /// `delete#GitRepository`, which marks the repository going under the same lock, finds no row made after it.
    fn writing<T>(&self, write: impl FnOnce() -> Result<T, (u16, Json)>) -> Result<T, (u16, Json)> {
        self.provider.lfs_turn(&self.definition, write)
    }

    fn base(&self) -> String {
        format!("{}/git/{}.git/info/lfs", self.base, path::path_of(&self.repository))
    }

    fn entity(&self) -> Result<moqui_core::entity::EntityFacade, (u16, Json)> {
        moqui_core::context::ExecutionContext::with_current(|ec| ec.factory().entity())
            .flatten()
            .ok_or_else(|| message(503, "the database is not available"))
    }

    /// What the repository has of the object `oid`, by its record.
    fn stored(&self, oid: &str) -> Result<Option<Recorded>, (u16, Json)> {
        self.provider
            .lfs_recorded(&self.repository, oid)
            .map_err(|err| message(500, err.message()))
    }

    /// [`check_upload`] for this request's repository: a refusal is 403 with the service's words.
    fn check_upload(&self, objects: &[(String, u64)], when: Asked) -> Result<(), (u16, Json)> {
        check_upload(&self.repository, objects, when).map_err(|refusal| message(403, &refusal))
    }

    fn batch(&self, body: &mut dyn Read) -> Reply {
        let request = read_json(body)?;
        let operation = match request["operation"].as_str() {
            Some("download") => Operation::Download,
            Some("upload") => Operation::Upload,
            _ => return Err(message(422, "operation must be download or upload")),
        };
        if request["hash_algo"].as_str().is_some_and(|algo| algo != "sha256") {
            return Err(message(409, "only sha256 objects are kept"));
        }
        if operation == Operation::Upload {
            self.may_write()?;
        }
        let objects = request["objects"].as_array().cloned().unwrap_or_default();
        if objects.len() > MAX_BATCH {
            return Err(message(413, &format!("at most {MAX_BATCH} objects in a batch")));
        }
        // a request with no credentials (a download from a repository anyone may view) gets actions with no token:
        // its downloads come with no credentials too, and are checked and counted as this one was
        let header = match moqui_core::user::current_username().ok().flatten() {
            Some(username) if !username.is_empty() => Some(
                issue(&username, &self.repository, operation, BATCH_TOKEN_SECONDS)
                    .map_err(|err| message(500, err.message()))?,
            ),
            _ => None,
        };
        let base = self.base();
        let max = max_object_size();
        // each object with what the repository has of it, read once
        let mut known = Vec::with_capacity(objects.len());
        for object in &objects {
            let oid = object["oid"].as_str().unwrap_or_default().to_string();
            let size = object["size"].as_u64().filter(|_| is_blob_id(&oid));
            let stored = match size {
                Some(_) => self.stored(&oid)?,
                None => None,
            };
            let there = operation == Operation::Download
                && stored.is_some_and(|stored| self.provider.lfs_is_readable(&self.definition, &oid, stored));
            known.push((oid, size, stored, there));
        }
        if operation == Operation::Upload && known.iter().any(|(_, _, stored, _)| stored.is_some()) {
            // a file that is gone from the disk, or damaged in its size, is sent again by who has it. One that is said to be
            // there is kept for the push to come, so this and a collection take turns
            self.writing(|| {
                for (oid, _, stored, there) in known.iter_mut().filter(|(_, _, stored, _)| stored.is_some()) {
                    (*stored, *there) = self.provider.lfs_asked_for(&self.definition, oid)?;
                }
                Ok(())
            })?;
        }
        if operation == Operation::Upload {
            // what the batch would add: the objects the repository lacks, each once
            let mut seen = std::collections::HashSet::new();
            let adding: Vec<(String, u64)> = known
                .iter()
                .filter_map(|(oid, size, stored, _)| match (size, stored) {
                    (Some(size), None) if *size <= max && seen.insert(oid.as_str()) => Some((oid.clone(), *size)),
                    _ => None,
                })
                .collect();
            self.check_upload(&adding, Asked::Before)?;
        }
        let mut answered = Vec::with_capacity(objects.len());
        for (object, (oid, size, stored, there)) in objects.iter().zip(known) {
            let Some(size) = size else {
                answered.push(json!({ "oid": oid, "size": object["size"],
                    "error": { "code": 422, "message": "an object needs a SHA-256 oid and a size" } }));
                continue;
            };
            let action = |href: String| match &header {
                Some(header) => {
                    json!({ "href": href, "header": { "Authorization": header }, "expires_in": BATCH_TOKEN_SECONDS })
                }
                None => json!({ "href": href }),
            };
            answered.push(match (operation, stored) {
                (Operation::Download, Some(_)) if !there => json!({ "oid": oid, "size": size,
                    "error": { "code": 404, "message": "the object's content is missing on the server" } }),
                (Operation::Download, Some(_)) => json!({ "oid": oid, "size": size, "authenticated": true,
                    "actions": { "download": action(format!("{base}/objects/{oid}")) } }),
                (Operation::Download, None) => json!({ "oid": oid, "size": size,
                    "error": { "code": 404, "message": "the object is not in this repository" } }),
                (Operation::Upload, _) if size > max => json!({ "oid": oid, "size": size,
                    "error": { "code": 422, "message": format!("the object is over {max} bytes") } }),
                // there already: nothing to send
                (Operation::Upload, Some(_)) if there => json!({ "oid": oid, "size": size }),
                (Operation::Upload, _) => json!({ "oid": oid, "size": size, "authenticated": true,
                    "actions": { "upload": action(format!("{base}/objects/{oid}")),
                        "verify": action(format!("{base}/verify")) } }),
            });
        }
        Ok((
            200,
            json!({ "transfer": "basic", "objects": answered, "hash_algo": "sha256" }),
        ))
    }

    /// `GET objects/<oid>`: the content, or one byte range of it, streamed.
    fn download(&self, oid: &str, request: &LfsHttpRequest, out: &mut dyn HttpResponder) {
        let found = (|| {
            if !is_blob_id(oid) {
                return Err(message(404, "not an LFS object id"));
            }
            if self.stored(oid)?.is_none() {
                return Err(message(404, "the object is not in this repository"));
            }
            let object = self
                .provider
                .lfs_object(&self.definition, oid)
                .map_err(|err| message(500, err.message()))?
                .ok_or_else(|| message(404, "the object's content is missing"))?;
            self.provider
                .lfs_source(&object)
                .map_err(|err| message(500, err.message()))
        })();
        let source = match found {
            Ok(source) => source,
            Err((status, body)) => return send(out, status, &body),
        };
        let total = source.len();
        let mut headers = vec![
            ("Content-Type", "application/octet-stream".to_string()),
            ("Accept-Ranges", "bytes".to_string()),
            ("ETag", format!("\"lfs-{oid}\"")),
            ("Cache-Control", "private, max-age=86400".to_string()),
        ];
        let (status, start, length) = match request
            .range
            .as_deref()
            .map(|range| moqui_core::screen::static_files::byte_range(range, total))
        {
            None | Some(moqui_core::screen::static_files::ByteRange::Whole) => (200, 0, total),
            Some(moqui_core::screen::static_files::ByteRange::Unsatisfiable) => {
                headers.push(("Content-Range", format!("bytes */{total}")));
                let _ = out.head(416, &headers);
                return;
            }
            Some(moqui_core::screen::static_files::ByteRange::Span(start, end)) => {
                headers.push(("Content-Range", format!("bytes {start}-{end}/{total}")));
                (206, start, end - start + 1)
            }
        };
        headers.push(("Content-Length", length.to_string()));
        if out.head(status, &headers).is_err() {
            return;
        }
        let writer = out.body();
        let mut sent = 0;
        while sent < length {
            let want = usize::try_from(length - sent).unwrap_or(usize::MAX).min(READ_WINDOW);
            let window = {
                let _rows = crate::rows_guard();
                source.read_at(start + sent, want)
            };
            match window {
                Ok(window) if !window.is_empty() => {
                    if writer.write_all(&window).is_err() {
                        return;
                    }
                    sent += window.len() as u64;
                }
                Ok(_) => break,
                Err(err) => {
                    tracing::error!(repository = %self.repository, "LFS object {oid} could not be read: {}", err.message());
                    return;
                }
            }
        }
        let _ = writer.flush();
    }

    /// `PUT objects/<oid>`: the content, streamed into its blob and checked against its oid, then the object is the
    /// repository's.
    fn upload(&self, oid: &str, request: &LfsHttpRequest, body: &mut dyn Read) -> Reply {
        self.may_write()?;
        if !is_blob_id(oid) {
            return Err(message(422, "not an LFS object id"));
        }
        let max = max_object_size();
        if request.content_length.is_some_and(|length| length > max) {
            return Err(message(413, &format!("the object is over {max} bytes")));
        }
        // a client may send an object without asking the batch first: the application's check is asked here too, for
        // an object the repository lacks, and needs the size before the content is taken
        if !upload_check_service().is_empty() && self.stored(oid)?.is_none() {
            let Some(length) = request.content_length else {
                return Err(message(411, "an LFS upload needs a Content-Length"));
            };
            self.check_upload(&[(oid.to_string(), length)], Asked::Before)?;
        }
        let mut writer = self
            .provider
            .receive_lfs(&self.definition, request.content_length, max)?;
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            let count = body
                .read(&mut buf)
                .map_err(|err| message(400, &format!("the upload was cut short: {err}")))?;
            if count == 0 {
                break;
            }
            writer.write(&buf[..count])?;
        }
        let incoming = writer.finish(oid, request.content_length)?;
        // the content is in its blob, or in a file with no name yet, which nobody can read until a repository's row
        // names it: one the malware scan refuses gets none; gc#ContentBlobs lets the blob go, and the file goes now
        if malware::is_on() {
            let place = format!("git LFS {}", self.repository);
            let file = malware::Incoming {
                name: oid,
                place: &place,
                giver: malware::Giver::Caller,
            };
            let source = match &incoming {
                Incoming::Database(info) => BlobStore::new(self.entity()?).source(info),
                Incoming::Disk(arrived) => arrived
                    .source()
                    .map_err(|err| message(500, &format!("the upload could not be scanned: {err}")))?,
                Incoming::Of(..) => return Err(message(500, "the upload could not be scanned")),
            };
            malware::take(&file, incoming.size(), &mut SourceReader::new(source))
                .map_err(|err| message(if err.retry_after().is_some() { 503 } else { 422 }, err.message()))?;
        }
        self.writing(|| {
            self.provider.keep_lfs(&self.definition, incoming)?;
            Ok((200, json!({})))
        })
    }

    fn verify(&self, body: &mut dyn Read) -> Reply {
        self.may_write()?;
        let request = read_json(body)?;
        let oid = request["oid"].as_str().unwrap_or_default();
        match (self.stored(oid)?, request["size"].as_u64()) {
            (Some(stored), Some(size)) if stored.size == size => {
                if self.provider.lfs_is_there(&self.definition, oid, stored) {
                    Ok((200, json!({ "message": "ok" })))
                } else {
                    Err(message(404, "the object's content is missing on the server"))
                }
            }
            (Some(_), _) => Err(message(422, "the object has another size")),
            (None, _) => Err(message(404, "the object is not in this repository")),
        }
    }

    // ---- locks ----

    fn lock_json(&self, row: &EntityValue) -> Json {
        self.lock_json_of(row, &self.owner_names(&[row]))
    }

    /// The usernames of the owners of `rows`, read at once for a page of locks (SEC-GIT-85): an owner who cannot be
    /// read is named by their id.
    fn owner_names(&self, rows: &[&EntityValue]) -> HashMap<String, String> {
        let owners: BTreeSet<String> = rows.iter().filter_map(|row| text(row.get("ownerUserId"))).collect();
        if owners.is_empty() {
            return HashMap::new();
        }
        let Ok(entity) = self.entity() else {
            return HashMap::new();
        };
        entity
            .find("moqui.security.UserAccount")
            .and_then(|find| {
                find.condition(moqui_core::entity::Condition::is_in(
                    "userId",
                    owners.into_iter().map(Value::string).collect(),
                ))
                .select_field("userId")
                .select_field("username")
                .list()
            })
            .map(|accounts| {
                accounts
                    .values()
                    .iter()
                    .filter_map(|account| Some((text(account.get("userId"))?, text(account.get("username"))?)))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn lock_json_of(&self, row: &EntityValue, names: &HashMap<String, String>) -> Json {
        let owner = text(row.get("ownerUserId")).unwrap_or_default();
        let name = names.get(&owner).cloned().unwrap_or(owner);
        let locked_at = match basic_convert(row.get("lockedDate").unwrap_or(&Value::Null), "Timestamp").value {
            Value::Timestamp(stamp) => stamp.to_string(),
            _ => String::new(),
        };
        json!({
            "id": text(row.get("gitLfsLockId")).unwrap_or_default(),
            "path": text(row.get("lockPath")).unwrap_or_default(),
            "locked_at": locked_at,
            "owner": { "name": name },
        })
    }

    fn locks(&self) -> Result<Vec<EntityValue>, (u16, Json)> {
        let entity = self.entity()?;
        let _rows = crate::rows_guard();
        Ok(entity
            .find(GIT_LFS_LOCK)
            .and_then(|find| {
                find.eq("repositoryId", Value::string(&self.repository))
                    .order_by("lockPath", false)
                    .list()
            })
            .map_err(|err| message(500, err.message()))?
            .into_values())
    }

    /// A page of `locks` from `cursor` (an offset), and the next cursor: at most `git-server` `lfs-locks-max-page`,
    /// whatever `limit` asks.
    fn page<'a>(
        locks: &'a [EntityValue],
        cursor: Option<&str>,
        limit: Option<u64>,
    ) -> (Vec<&'a EntityValue>, Option<String>) {
        let start = cursor.and_then(|cursor| cursor.parse::<usize>().ok()).unwrap_or(0);
        let most = locks_max_page();
        let limit = limit
            .and_then(|limit| usize::try_from(limit).ok())
            .filter(|limit| *limit > 0)
            .map_or(most, |limit| limit.min(most));
        let page: Vec<&EntityValue> = locks.iter().skip(start).take(limit).collect();
        let next = (start + page.len() < locks.len()).then(|| (start + page.len()).to_string());
        (page, next)
    }

    fn list_locks(&self, query: &str) -> Reply {
        // locks name their owners
        self.logged_in()?;
        let pairs = moqui_core::web::form_pairs(query);
        let param = |name: &str| {
            pairs
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.as_str())
        };
        let mut locks = self.locks()?;
        if let Some(path) = param("path") {
            locks.retain(|row| text(row.get("lockPath")).as_deref() == Some(path));
        }
        if let Some(id) = param("id") {
            locks.retain(|row| text(row.get("gitLfsLockId")).as_deref() == Some(id));
        }
        let (page, next) = Self::page(
            &locks,
            param("cursor"),
            param("limit").and_then(|limit| limit.parse().ok()),
        );
        let names = self.owner_names(&page);
        let mut reply = json!({ "locks": page.iter().map(|row| self.lock_json_of(row, &names)).collect::<Vec<_>>() });
        if let Some(next) = next {
            reply["next_cursor"] = json!(next);
        }
        Ok((200, reply))
    }

    fn create_lock(&self, body: &mut dyn Read) -> Reply {
        self.may_write()?;
        let request = read_json(body)?;
        let path = request["path"].as_str().unwrap_or_default().trim().to_string();
        if path.is_empty() {
            return Err(message(422, "a lock needs a path"));
        }
        let existing = |locks: &[EntityValue]| {
            locks
                .iter()
                .find(|row| text(row.get("lockPath")).as_deref() == Some(path.as_str()))
                .map(|row| self.lock_json(row))
        };
        if let Some(lock) = existing(&self.locks()?) {
            return Err((409, json!({ "lock": lock, "message": "the path is locked already" })));
        }
        let entity = self.entity()?;
        let _rows = crate::rows_guard();
        let mut row = EntityValue::make(&entity, GIT_LFS_LOCK).map_err(|err| message(500, err.message()))?;
        row.set_sequenced_id_primary(&entity)
            .map_err(|err| message(500, err.message()))?;
        row.set("repositoryId", Value::string(&self.repository));
        row.set("lockPath", Value::string(&path));
        if let Some(name) = request["ref"]["name"].as_str() {
            row.set("refName", Value::string(name));
        }
        if let Some(user) = moqui_core::user::current_user_id().ok().flatten() {
            row.set("ownerUserId", Value::string(user));
        }
        row.set("lockedDate", moqui_core::user::now_effective_value());
        let created = self.writing(|| {
            // counted under the repository's lock, so locks made at once on this node do not pass it together
            let most = max_locks();
            let had = self.locks()?.len();
            if had >= most {
                return Err(message(
                    409,
                    &format!(
                        "repository {} has {had} LFS locks, the most it may have (git-server lfs-max-locks); unlock one first",
                        self.repository
                    ),
                ));
            }
            Ok(row.create(&entity))
        })?;
        if let Err(err) = created {
            // another lock of the path was made at the same time (its unique index)
            return match existing(&self.locks()?) {
                Some(lock) => Err((409, json!({ "lock": lock, "message": "the path is locked already" }))),
                None => Err(message(500, err.message())),
            };
        }
        Ok((201, json!({ "lock": self.lock_json(&row) })))
    }

    fn verify_locks(&self, body: &mut dyn Read) -> Reply {
        self.may_write()?;
        let request = read_json(body)?;
        let me = moqui_core::user::current_user_id().ok().flatten().unwrap_or_default();
        let locks = self.locks()?;
        let (page, next) = Self::page(&locks, request["cursor"].as_str(), request["limit"].as_u64());
        let (ours, theirs): (Vec<&&EntityValue>, Vec<&&EntityValue>) = page
            .iter()
            .partition(|row| text(row.get("ownerUserId")).as_deref() == Some(me.as_str()));
        let names = self.owner_names(&page);
        let mut reply = json!({
            "ours": ours.iter().map(|row| self.lock_json_of(row, &names)).collect::<Vec<_>>(),
            "theirs": theirs.iter().map(|row| self.lock_json_of(row, &names)).collect::<Vec<_>>(),
        });
        if let Some(next) = next {
            reply["next_cursor"] = json!(next);
        }
        Ok((200, reply))
    }

    fn unlock(&self, id: &str, body: &mut dyn Read) -> Reply {
        self.may_write()?;
        let request = read_json(body)?;
        let locks = self.locks()?;
        let row = locks
            .iter()
            .find(|row| text(row.get("gitLfsLockId")).as_deref() == Some(id))
            .ok_or_else(|| message(404, "no such lock"))?;
        let me = moqui_core::user::current_user_id().ok().flatten().unwrap_or_default();
        if text(row.get("ownerUserId")).as_deref() != Some(me.as_str()) {
            if !request["force"].as_bool().unwrap_or(false) {
                return Err(message(
                    403,
                    "the lock is another user's; force unlocking it needs the delete permission",
                ));
            }
            if !super::permitted(&self.repository, "delete") {
                return Err(message(
                    403,
                    "force unlocking another user's lock needs the delete permission",
                ));
            }
        }
        let lock = self.lock_json(row);
        let entity = self.entity()?;
        let _rows = crate::rows_guard();
        row.delete(&entity).map_err(|err| message(500, err.message()))?;
        Ok((200, json!({ "lock": lock })))
    }
}

/// The largest LFS pointer file: git-lfs writes them well under this.
pub(crate) const MAX_POINTER: u64 = 1024;

/// The oid and size an LFS pointer file names (`version https://git-lfs.github.com/spec/v1`, `oid sha256:<hex>`,
/// `size <bytes>`), when `data` is one.
pub(crate) fn pointer(data: &[u8]) -> Option<(String, u64)> {
    if data.len() as u64 > MAX_POINTER {
        return None;
    }
    let text = std::str::from_utf8(data).ok()?;
    let mut lines = text.lines();
    if !lines.next()?.starts_with("version https://git-lfs.github.com/spec/") {
        return None;
    }
    let (mut oid, mut size) = (None, None);
    for line in lines {
        if let Some(hex) = line.strip_prefix("oid sha256:") {
            oid = Some(hex.trim().to_string()).filter(|hex| is_blob_id(hex));
        } else if let Some(bytes) = line.strip_prefix("size ") {
            size = bytes.trim().parse::<u64>().ok();
        }
    }
    Some((oid?, size?))
}

/// The text of the LFS pointer file of content `oid` of `size` bytes.
pub(crate) fn pointer_text(oid: &str, size: u64) -> String {
    format!("version https://git-lfs.github.com/spec/v1\noid sha256:{oid}\nsize {size}\n")
}

/// `git-lfs-authenticate <repository> <download|upload>` (and `git-lfs-transfer`, which is refused, so git-lfs uses
/// HTTPS): the repository and operation.
pub fn parse_ssh_command(command: &str) -> Option<(String, String)> {
    let mut words = command.split_whitespace();
    let program = words.next()?;
    if program != "git-lfs-authenticate" && program != "git-lfs-transfer" {
        return None;
    }
    let repository = super::repository_of(words.next()?.trim_matches(['\'', '"']))?;
    let operation = words.next().unwrap_or("download").to_string();
    Some((repository, operation))
}

/// The JSON `git-lfs-authenticate` prints for `username`: the repository's HTTPS LFS endpoint and a token for it,
/// for an hour.
pub(crate) fn ssh_authenticate(username: &str, command: &str) -> Result<String, Error> {
    let (repository, operation) =
        parse_ssh_command(command).ok_or_else(|| Error::new(format!("not an LFS command: {command}")))?;
    if command.trim_start().starts_with("git-lfs-transfer") {
        return Err(Error::new(
            "git-lfs-transfer is not served; git-lfs uses the HTTPS endpoint that git-lfs-authenticate gives",
        ));
    }
    let operation = match operation.as_str() {
        "download" => Operation::Download,
        "upload" => Operation::Upload,
        other => return Err(Error::new(format!("unknown LFS operation {other}"))),
    };
    let provider = provider().map_err(|refusal| Error::new(refusal.message().to_string()))?;
    moqui_core::user::internal_login_user(username)?;
    let service = match operation {
        Operation::Download => GitService::UploadPack,
        Operation::Upload => GitService::ReceivePack,
    };
    let repo = open_path(&provider, &repository, service, /* logged_in */ true)
        .map_err(|refusal| Error::new(refusal.message().to_string()))?;
    let id = &repo.definition.id;
    // a push for review brings no LFS objects: an upload needs a push right, which opening for a push no longer says
    if matches!(operation, Operation::Upload) && !may_push(id) {
        return Err(Error::new(format!("you may not push to repository {id}")));
    }
    // an SSH session says nothing of the address the web server is reached at, and a guess would send the token there
    let Some(base) = configured_base_url() else {
        return Err(Error::new(
            "Git LFS over SSH needs the address of this server's web pages, which it is not told: its administrator sets \
             git-server public-url in the conf (moqui_conf__git_server__public_url), such as https://git.example.org. Until \
             then use the repository's https address",
        ));
    };
    let header = issue(username, id, operation, SSH_TOKEN_SECONDS)?;
    Ok(json!({
        "href": format!("{}/git/{}.git/info/lfs", base, path::path_of(id)),
        "header": { "Authorization": header },
        "expires_in": SSH_TOKEN_SECONDS,
    })
    .to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_signed_and_expire() {
        let key = "a key for the test of LFS tokens".to_string();
        let header = issue_with(&key, "john.doe", "repo", Operation::Upload, 60, Some("git")).unwrap();
        let keys = [key.clone()];
        let token = read_token_with(&keys, &header).unwrap().ok().unwrap();
        assert_eq!(
            (token.username.as_str(), token.repository.as_str(), token.operation),
            ("john.doe", "repo", Operation::Upload)
        );
        assert_eq!(
            token.scope.as_deref(),
            Some("git"),
            "of the credential it was made with"
        );
        let whole = issue_with(&key, "john.doe", "repo", Operation::Upload, 60, None).unwrap();
        assert_eq!(read_token_with(&keys, &whole).unwrap().ok().unwrap().scope, None);
        assert!(read_token_with(&keys, "Basic abc").is_none(), "another kind of header");
        // a changed signature, and an expired token, are refused
        let (payload, signature) = header.rsplit_once('.').unwrap();
        let mut forged = signature.to_string().into_bytes();
        forged[0] = if forged[0] == b'A' { b'B' } else { b'A' };
        let forged = format!("{payload}.{}", String::from_utf8(forged).unwrap());
        assert!(read_token_with(&keys, &forged).unwrap().is_err());
        let expired = issue_with(&key, "john.doe", "repo", Operation::Download, -1, None).unwrap();
        assert!(read_token_with(&keys, &expired).unwrap().is_err());
        // a key rotated out still reads while it is the previous one
        let rotated = ["the new key".to_string(), key];
        assert!(read_token_with(&rotated, &header).unwrap().is_ok());
        assert!(read_token_with(&rotated[..1], &header).unwrap().is_err());
    }

    /// Under a keyring (plans/archive/Sealed-Secrets.md §3.11) a token is signed by the `lfs-token` purpose: one issued before
    /// a rotation still reads for its life, and after an emergency rotation it does not.
    #[test]
    fn a_token_outlives_a_rotation_and_not_an_emergency() {
        use moqui_core::seal::keyring::{rotate, with_test_ring, LFS_TOKEN};
        let dir = std::env::temp_dir().join(format!("moqui-lfs-ring-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let keeper = moqui_core::seal::Keeper::open(
            &moqui_core::seal::file::path_in(&dir),
            moqui_core::seal::SealConf::with_purpose("dev"),
        )
        .unwrap();
        keeper.start(moqui_core::seal::Mode::Unattended).unwrap();
        let keeper = std::sync::Arc::new(keeper);
        let facade = moqui_core::testing::open();
        with_test_ring(Arc::clone(&keeper), facade.clone(), || {
            let header = issue("john.doe", "repo", Operation::Download, 60).unwrap();
            assert!(read_token(&header).unwrap().is_ok());
            rotate(&keeper, &facade, LFS_TOKEN, false).unwrap();
            assert!(read_token(&header).unwrap().is_ok(), "the version before still reads");
            rotate(&keeper, &facade, LFS_TOKEN, true).unwrap();
            assert!(read_token(&header).unwrap().is_err(), "not after an emergency");
        });
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pointers_name_an_oid_and_a_size() {
        let oid = moqui_core::resource::blob::blob_id(b"content");
        let text = pointer_text(&oid, 7);
        assert_eq!(pointer(text.as_bytes()), Some((oid.clone(), 7)));
        assert_eq!(pointer(b"not a pointer"), None);
        let no_size = format!("version https://git-lfs.github.com/spec/v1\noid sha256:{oid}\n");
        assert_eq!(pointer(no_size.as_bytes()), None);
    }

    #[test]
    fn ssh_commands_name_a_repository_and_an_operation() {
        assert_eq!(
            parse_ssh_command("git-lfs-authenticate 'media.git' upload"),
            Some(("media".to_string(), "upload".to_string()))
        );
        assert_eq!(
            parse_ssh_command("git-lfs-transfer /media.git download"),
            Some(("media".to_string(), "download".to_string()))
        );
        assert_eq!(parse_ssh_command("git-upload-pack 'media.git'"), None);
    }
}
