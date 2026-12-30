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

//! Deploy a component from a git URL and branch (plans/archive/Component-Deploy.md, Phase 3). Three storages, chosen per
//! component:
//! - database: a `db` GitRepository imports the branch; its files are written to `runtime/components/addon/<name>`;
//! - bare: a `remote` GitRepository mirror under `runtime/git`; its files are written there too;
//! - clone: a working clone, by the `git` command, in a component directory, which a developer can edit and commit in.
//!
//! A preview fetches the branch, writes its files to a directory of its own beside where they go (`.staging-<name>-<random>`,
//! which the component's row names: `stagedDirectory`), and shows what loading
//! them would do ([`super::load::preview_staged`]); deploy moves them into place and loads the component
//! ([`super::load::load`]). An update fetches again, writes the new commit beside the deployed one, and reloads the
//! paths that changed. Deploying runs the component's code and loads its data, so it needs the sealed
//! `COMPONENT_DEPLOY` permission, and on a production instance also `moqui_conf__component_deploy__enabled=true`.
//!
//! An attested deploy ([`deploy_attested`]) is a source server's deployment: an attestation, signed with the secret
//! this server issued, addressed to this server and of a component, repository and branch its `component-deploy`
//! `allow` entries name, that a commit passed its environment's pipeline stands for the permission and pins that
//! component and commit. With `component-deploy` `require-passed-run`, nothing else is put in place, by a deploy, an
//! update, a start or another cluster member (the gate, docs/tools/Component-Deploy.md; its conf is read once at
//! start, [`super::gate`]).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use moqui_core::context::conf_reload;
use moqui_core::context::framework_thread;
use moqui_core::context::{ComponentInfo, ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;
use moqui_db::sql::Condition;
use moqui_git::checkout::FetchCredentials;
use moqui_git::GitProvider;
use moqui_lib::object::Value;
use moqui_lib::remote_url::{RemoteScheme, RemoteUrl};
use serde::Serialize;

use super::load::{self, LoadPreview, LoadReport, Mode, Shared};
use super::{caught, refused, Error, ErrorKind};
use crate::reload;

const DEPLOYED: &str = "moqui.server.DeployedComponent";
/// The last attestation each component took, kept when its `DeployedComponent` row goes.
const ATTESTATIONS: &str = "moqui.server.DeployedComponentAttestation";
/// How long an attested deploy waits for another of the same component, on any cluster member, to end.
const ATTESTED_LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(300);

/// How long a preview, a deploy, an update, a removal or a discard by hand waits for another of the component to end.
const LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(10);
/// What an unauthenticated caller is told of an attestation whose signature this server does not take, whether it has
/// a secret or not.
const NOT_ACCEPTED: &str = "the attestation is not accepted";
const GIT_REPOSITORY: &str = "moqui.resource.GitRepository";
/// The component directory the database and bare storages write to, under the runtime: the add-on set, where a clone
/// goes too, so every add-on is in one place whatever its storage.
const DEPLOYED_DIR: &str = "components/addon";

/// Where a deployed component's repository and files are kept.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Storage {
    #[default]
    Database,
    Bare,
    Clone,
}

impl Storage {
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "" | "database" | "db" => Some(Self::Database),
            "bare" => Some(Self::Bare),
            "clone" => Some(Self::Clone),
            _ => None,
        }
    }

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Database => "database",
            Self::Bare => "bare",
            Self::Clone => "clone",
        }
    }
}

/// What to deploy.
#[derive(Clone, Debug, Default)]
pub struct DeployRequest {
    pub url: String,
    pub branch: String,
    pub storage: Storage,
    /// For a clone: the component directory it goes in, relative to the runtime; `component` when empty.
    pub directory: String,
    pub username: Option<String>,
    pub token: Option<String>,
    /// The credentials are for this fetch alone (an attested deploy's fetch token, DG13): the kept repository's row
    /// stores none of them.
    pub one_time_credentials: bool,
}

/// What deploying would do: the commit fetched and staged, and what loading it would do.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeployPreview {
    pub component: String,
    pub commit: String,
    pub storage: String,
    /// Where its files are staged, and where they go.
    pub staged: String,
    pub location: String,
    pub load: LoadPreview,
    /// Files not written: symbolic links and submodules.
    pub skipped: Vec<String>,
    /// Git LFS pointer files, written as the pointers they are.
    pub lfs_pointers: Vec<String>,
}

/// What an update would do: the commits, the paths that changed, and its conf changes.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdatePreview {
    pub component: String,
    pub from: String,
    pub to: String,
    pub changed: Vec<String>,
    pub conf: Option<conf_reload::ConfReport>,
    pub refusals: Vec<String>,
    /// The files of the new commit, which go with the last of the preview unless an update put them in place.
    #[serde(skip)]
    staged: Option<Arc<Scratch>>,
}

/// The commit an attested deploy on this thread may put in place ([`deploy_attested`]): the attestation, verified with
/// the secret this server issued, stands for the `COMPONENT_DEPLOY` permission, and pins the component and commit. A
/// managed deploy ([`deploy_managed`]) is its manager's, over the pinned manager link: the link stands for both the
/// permission and `component-deploy` `enabled` (plans/archive/Vault-Instances.md §4.6).
#[derive(Clone, Debug)]
struct Attested {
    component: String,
    commit: String,
    managed: bool,
}

thread_local! {
    static ATTESTED: std::cell::RefCell<Option<Attested>> = const { std::cell::RefCell::new(None) };
}

/// The attested deploy of this thread, cleared when it drops.
struct AttestedScope;

impl AttestedScope {
    fn enter(attested: Attested) -> Self {
        ATTESTED.with(|slot| *slot.borrow_mut() = Some(attested));
        Self
    }
}

impl Drop for AttestedScope {
    fn drop(&mut self) {
        ATTESTED.with(|slot| *slot.borrow_mut() = None);
    }
}

fn attested() -> Option<Attested> {
    ATTESTED.with(|slot| slot.borrow().clone())
}

/// Whether the current user may deploy here: the `COMPONENT_DEPLOY` permission (or an attested deploy, which the
/// secret this server issued stands for), refused without it as an authorization refusal (`Unauthorized`, a 403), and
/// on a production instance `component-deploy` `enabled="true"` too, refused there with no more said.
fn gate() -> Result<(), Error> {
    if attested().is_some_and(|attested| attested.managed) {
        return Ok(());
    }
    if moqui_core::web::is_production() && moqui_core::context::conf_env::setting("component-deploy@enabled") != "true"
    {
        return Err(refused(
            ErrorKind::Conflict,
            "Deploying a component is not available on this server",
        ));
    }
    if attested().is_some() {
        return Ok(());
    }
    if !moqui_core::user::has_permission("COMPONENT_DEPLOY").unwrap_or(false) {
        return Err(refused(
            ErrorKind::Unauthorized,
            "Deploying a component needs the COMPONENT_DEPLOY permission",
        ));
    }
    Ok(())
}

/// The gate's check of the commit about to be put in place (docs/tools/Component-Deploy.md "The gate"): an attested
/// deploy only its own component at its own commit; with `component-deploy` `require-passed-run`, nothing else.
fn gate_commit(factory: &ExecutionContextFactory, name: &str, commit: &str) -> Result<(), Error> {
    match attested() {
        Some(attested) if attested.component == name && attested.commit == commit => Ok(()),
        Some(attested) => Err(refused(
            ErrorKind::Conflict,
            format!(
                "the attestation is for {} at {}, not {name} at {}",
                attested.component,
                short(&attested.commit),
                short(commit)
            ),
        )),
        None if super::require_passed_run(factory) => Err(refused(ErrorKind::Conflict, super::GATE_REFUSAL)),
        None => Ok(()),
    }
}

/// The gate's check before a deploy or update of `name` begins: an attested deploy of its own component only; with
/// `require-passed-run`, no unattested one ([`gate_commit`] checks the commit once it is known).
fn gate_component(factory: &ExecutionContextFactory, name: &str) -> Result<(), Error> {
    match attested() {
        Some(attested) if attested.component == name => Ok(()),
        Some(attested) => Err(refused(
            ErrorKind::Conflict,
            format!("the attestation is for {}, not {name}", attested.component),
        )),
        None if super::require_passed_run(factory) => Err(refused(ErrorKind::Conflict, super::GATE_REFUSAL)),
        None => Ok(()),
    }
}

/// A deploy fetches over `https` or `ssh` (also `user@host:path`), never a local path or `file://`. On a production
/// instance the host must resolve, and to no loopback, private or link-local address (SEC-TLS-08). Answers the address
/// as it was read, which is what a fetch is given: another parser may read another host in the text that came in.
fn check_url(url: &str) -> Result<RemoteUrl, Error> {
    let bad = |text: &str| Err(refused(ErrorKind::BadRequest, text));
    if !url.contains("://") && !url.contains('@') {
        return bad("the URL must be https:// or ssh://");
    }
    let remote = remote_of(url)?;
    if !matches!(remote.scheme(), RemoteScheme::Https | RemoteScheme::Ssh) {
        return bad("an http or git URL is not deployed from; use https:// or ssh://");
    }
    if moqui_core::web::is_production() {
        public_addresses(&remote)?;
    }
    Ok(remote)
}

fn remote_of(url: &str) -> Result<RemoteUrl, Error> {
    RemoteUrl::parse(url).map_err(|why| refused(ErrorKind::BadRequest, why))
}

/// The addresses of a deploy URL's host as a production instance may fetch from it: the host is on the deployer's list
/// (`resource-facade@outbound-hosts`; an https URL also by a URL entry), it resolves, and none is a loopback, private
/// or link-local address. A refusal by the list names the setting.
fn public_addresses(remote: &RemoteUrl) -> Result<Vec<std::net::SocketAddr>, Error> {
    let bad = |text: String| refused(ErrorKind::BadRequest, text);
    if let Some(refusal) = remote.list_refusal() {
        return Err(bad(format!("the URL's host {refusal}")));
    }
    match moqui_lib::net::public_addresses(remote.host(), remote.port()) {
        Ok(addresses) if !addresses.is_empty() => Ok(addresses),
        Err(err) if err.to_string().contains("internal address") => Err(bad(
            "the URL's host is a loopback, private or link-local address".to_string(),
        )),
        _ if remote.scheme() == RemoteScheme::Ssh => Err(bad(moqui_git::unknown_ssh_host(remote.host()))),
        _ => Err(bad(format!("the URL's host {} was not found", remote.host()))),
    }
}

pub(crate) use super::load::{check_name, component_location};

fn provider(factory: &ExecutionContextFactory) -> Result<GitProvider, Error> {
    moqui_git::provider(factory).ok_or_else(|| Error::new("the git resources are not installed"))
}

fn repository_id(name: &str) -> String {
    format!("component-{name}")
}

/// Fetch the branch, stage its files and answer what deploying would do.
///
/// # Errors
///
/// When the gate refuses, the URL is not deployed from, the fetch fails, or what was fetched is not a component.
pub fn preview(factory: &Arc<ExecutionContextFactory>, request: &DeployRequest) -> Result<DeployPreview, Error> {
    gate()?;
    let request = &DeployRequest {
        url: check_url(&request.url)?.as_str().to_string(),
        ..request.clone()
    };
    let branch = if request.branch.trim().is_empty() {
        "main".to_string()
    } else {
        request.branch.trim().to_string()
    };
    let runtime = factory.runtime_dir().to_path_buf();
    let stamp = moqui_core::service::util::now_millis();
    // held from when the component is known, over what is kept of the fetch, to the end
    let _lock;
    let (name, commit, files, written) = match request.storage {
        Storage::Database | Storage::Bare => {
            let git = provider(factory)?;
            let fetched_to = Scratch(runtime.join("tmp").join(format!("component-deploy-{stamp}")));
            let scratch = &fetched_to.0;
            let credentials = FetchCredentials {
                username: request.username.clone(),
                token: request.token.clone(),
            };
            // the fetch connects only to the address checked (SEC-TLS-08)
            let fetched = {
                let _deny = moqui_core::web::is_production().then(moqui_git::deny_internal);
                git.fetch_branch(scratch, &request.url, &branch, &credentials)
            };
            let result = fetched.map_err(caught).and_then(|head| {
                let manifest = GitProvider::read_head_file(scratch, &branch, "component.xml")
                    .map_err(caught)?
                    .ok_or_else(|| {
                        refused(
                            ErrorKind::Unprocessable,
                            format!("the branch {branch} has no component.xml at its top"),
                        )
                    })?;
                let name = component_name(&manifest)?;
                check_name(&name)?;
                Ok((head, name))
            });
            let (head, name) = result?;
            _lock = component_lock(factory, &name)?;
            refuse_loaded(factory, &name)?;
            let id = repository_id(&name);
            let staged = staging(&runtime.join(DEPLOYED_DIR), &name)?;
            refuse_there(&final_location(&staged.0, &name))?;
            keep_repository(factory, &git, &id, request, &branch, scratch)?;
            if let Some(parent) = staged.0.parent() {
                std::fs::create_dir_all(parent).map_err(caught)?;
            }
            let written = git.write_tree(&id, Some(&head), &staged.0).map_err(caught)?;
            (name, written.commit.clone(), staged, Some(written))
        }
        Storage::Clone => {
            let directory = clone_directory(&runtime, &request.directory, &component_dirs(factory))?;
            std::fs::create_dir_all(&directory).map_err(caught)?;
            let fetched_to = Scratch(directory.join(format!(".staging-clone-{stamp}")));
            let scratch = &fetched_to.0;
            let (source, config) = network_allowed(factory, request, None)?;
            git_command_with(
                None,
                &source,
                &["clone", "--branch", &branch, "--single-branch", "--", source.url.trim()],
                Some(scratch),
                &config,
            )?;
            let read = std::fs::read(scratch.join("component.xml"))
                .map_err(|_| {
                    refused(
                        ErrorKind::Unprocessable,
                        format!("the branch {branch} has no component.xml at its top"),
                    )
                })
                .and_then(|manifest| component_name(&manifest));
            let name = read?;
            check_name(&name)?;
            _lock = component_lock(factory, &name)?;
            refuse_loaded(factory, &name)?;
            let staged = staging(&directory, &name)?;
            refuse_there(&final_location(&staged.0, &name))?;
            std::fs::rename(scratch, &staged.0).map_err(caught)?;
            let commit = git_command(Some(&staged.0), request, &["rev-parse", "HEAD"], None)?;
            (name, commit.trim().to_string(), staged, None)
        }
    };
    let staged = files.0.clone();
    let location = final_location(&staged, &name);
    let component = moqui_core::context::read_component(&staged).map_err(caught)?;
    let mut component = ComponentInfo {
        location: staged.clone(),
        ..component
    };
    component.name.clone_from(&name);
    let load = load::preview_staged_shared(factory, component, request.storage == Storage::Database)?;
    let preview = DeployPreview {
        component: name,
        commit,
        storage: request.storage.name().to_string(),
        staged: staged.display().to_string(),
        location: location.display().to_string(),
        load,
        skipped: written
            .as_ref()
            .map(|written| written.skipped.clone())
            .unwrap_or_default(),
        lfs_pointers: written.map(|written| written.lfs_pointers).unwrap_or_default(),
    };
    let before = record_staged(factory, request, &branch, &preview)?;
    // the row names them now, and no more those of the preview before it
    files.keep();
    if let Some(before) = before.filter(|before| *before != staged) {
        let _ = std::fs::remove_dir_all(before);
    }
    Ok(preview)
}

/// Refused when the component's directory is there: it is deployed, or placed by hand.
fn refuse_there(location: &Path) -> Result<(), Error> {
    if !location.exists() {
        return Ok(());
    }
    Err(refused(
        ErrorKind::Conflict,
        format!(
            "{} exists already; remove it, or update the deployed component",
            location.display()
        ),
    ))
}

/// The cluster-wide lock of what is staged and put in place of the component `name`, for a preview, a deploy, an
/// update, a removal or a discard.
/// An attested deploy holds it from its claim to its record, and its own thread takes it again in between.
pub(super) fn component_lock(
    factory: &Arc<ExecutionContextFactory>,
    name: &str,
) -> Result<moqui_git::NamedLock, Error> {
    lock_component(factory, name, LOCK_WAIT)
}

fn lock_component(
    factory: &Arc<ExecutionContextFactory>,
    name: &str,
    wait: std::time::Duration,
) -> Result<moqui_git::NamedLock, Error> {
    let facade = factory.entity().ok_or_else(|| Error::new("no entity facade"))?;
    in_context(factory, || {
        moqui_git::lock_named(&facade, &format!("component-deploy:{name}"), wait)
    })
    .map_err(|err| {
        if err.to_string().contains("GitLeaseBusy") {
            return refused(
                ErrorKind::Conflict,
                format!("another deploy of {name} is under way: try again when it has ended"),
            );
        }
        Error::of_kind(
            ErrorKind::of(&err),
            format!("the lock of {name}'s deploys was not taken: {err}"),
        )
    })
}

/// Delete the staging directories of the component directories that no row names and that are older than a day: what a
/// fetch, or a server that ended while one ran, left. Answers how many. Nothing goes when the rows are not read.
fn sweep_staging(factory: &Arc<ExecutionContextFactory>, runtime: &Path, facade: &EntityFacade) -> usize {
    const OLD: std::time::Duration = std::time::Duration::from_secs(24 * 3600);
    let rows = in_context(factory, || {
        let find = facade.find(DEPLOYED)?.select_field("stagedDirectory").disable_authz();
        find.list().map(|list| list.into_values())
    });
    let named: std::collections::BTreeSet<String> = match rows {
        Ok(rows) => rows.iter().map(|row| text(row, "stagedDirectory")).collect(),
        Err(err) => {
            tracing::error!("The staged components' directories were not read, so none is cleaned up: {err}");
            return 0;
        }
    };
    let mut parents: Vec<PathBuf> = component_dirs(factory).iter().map(|dir| runtime.join(dir)).collect();
    parents.push(runtime.join(DEPLOYED_DIR));
    parents.sort();
    parents.dedup();
    let mut gone = 0;
    for parent in parents {
        let Ok(entries) = std::fs::read_dir(&parent) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            // a link is no directory of a fetch's
            let old = entry.metadata().is_ok_and(|meta| {
                let age = meta.modified().ok().and_then(|at| at.elapsed().ok());
                meta.is_dir() && age.is_some_and(|age| age > OLD)
            });
            if !old || !name.starts_with(".staging-") || named.contains(&name) {
                continue;
            }
            match std::fs::remove_dir_all(entry.path()) {
                Ok(()) => gone += 1,
                Err(err) => tracing::error!("{} was not deleted: {err}", entry.path().display()),
            }
        }
    }
    gone
}

/// A directory of its own for the files a fetch of `name` stages in `parent`, not made yet: no other fetch writes there.
fn staging(parent: &Path, name: &str) -> Result<Scratch, Error> {
    let random = moqui_lib::private_fs::random_suffix().map_err(caught)?;
    Ok(Scratch(parent.join(format!("{}{random}", staging_prefix(name)))))
}

fn staging_prefix(name: &str) -> String {
    format!(".staging-{name}-")
}

/// Where the files that the row of `name` names as staged are, beside its `location`; none when it names none.
pub(super) fn staged_of(row: &moqui_core::entity::EntityValue, name: &str, location: &Path) -> Option<PathBuf> {
    let named = text(row, "stagedDirectory");
    let one = named
        .strip_prefix(&staging_prefix(name))
        .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|ch| ch.is_ascii_alphanumeric()));
    one.then(|| location.with_file_name(named))
}

/// Delete the files that the row of `name` names as staged; those that stay are logged, and go at a later start.
pub(super) fn drop_staged(row: &moqui_core::entity::EntityValue, name: &str, location: &Path) {
    let Some(staged) = staged_of(row, name, location) else {
        return;
    };
    match std::fs::remove_dir_all(&staged) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
            tracing::error!(
                "The staged files of {name} at {} were not deleted: {err}",
                staged.display()
            );
        }
        _ => {}
    }
}

/// Move the staged files of `name` into place and load it ([`load::load`]). A load that fails puts them back.
pub fn deploy(factory: &Arc<ExecutionContextFactory>, name: &str, mode: Mode, data_types: &[String]) -> LoadReport {
    let failed = |err: Error| LoadReport {
        component: name.to_string(),
        status: "failed".to_string(),
        problems: vec![err.to_string()],
        failure: err.kind(),
        ..LoadReport::default()
    };
    if let Err(err) = gate_component(factory, name).and_then(|()| gate()) {
        return failed(err);
    }
    // the row, its files and what is in place are one deploy's until it is recorded
    let _lock = match component_lock(factory, name) {
        Ok(lock) => lock,
        Err(err) => return failed(err),
    };
    let row = match deployed_row(factory, name) {
        Ok(Some(row)) if text(&row, "statusId") == "DcpStaged" => row,
        Ok(_) => {
            return failed(refused(
                ErrorKind::NotFound,
                format!("{name} is not staged; preview the deploy first"),
            ))
        }
        Err(err) => return failed(err),
    };
    if let Err(err) = gate_commit(factory, name, &text(&row, "commitId")) {
        return failed(err);
    }
    let location = match component_location(name, &text(&row, "location"), None) {
        Ok(location) => location,
        Err(err) => return failed(err),
    };
    let Some(staged) = staged_of(&row, name, &location).filter(|staged| staged.is_dir()) else {
        return failed(refused(
            ErrorKind::Conflict,
            format!("the staged files of {name} are gone; preview the deploy again"),
        ));
    };
    if location.exists() {
        return failed(refused(
            ErrorKind::Conflict,
            format!("{} exists already", location.display()),
        ));
    }
    if let Err(err) = std::fs::rename(&staged, &location) {
        return failed(Error::new(format!(
            "could not move {} into place: {err}",
            staged.display()
        )));
    }
    // a database repository's files reach the other cluster members, which load it from there
    let database = Storage::parse(&text(&row, "storage")) == Some(Storage::Database);
    let shared = Shared {
        git: true,
        data: true,
        cluster_ok: database,
    };
    let report = load::load_shared(factory, name, mode, data_types, shared);
    if report.status != "failed" {
        // an alert to a channel outside the server (plans/archive/Sealed-Secrets.md §3.12)
        moqui_core::security_events::note(
            moqui_core::security_events::DEPLOY,
            &format!("component {name} deployed at {}", text(&row, "commitId")),
        );
    }
    if report.status == "failed" {
        if let Err(err) = std::fs::rename(&location, &staged) {
            tracing::error!("Could not put the staged files of {name} back after a failed deploy: {err}");
        }
    } else if database && mode == Mode::Now {
        publish(factory, name, "deploy", "", &text(&row, "commitId"));
    }
    report
}

/// Drop what a preview staged for `name`: its files, its row and the access token kept for its fetches. The repository it
/// fetched into stays, as after a remove, and the next preview uses it.
///
/// # Errors
///
/// When the gate refuses or `name` is not staged.
pub fn discard(factory: &Arc<ExecutionContextFactory>, name: &str) -> Result<(), Error> {
    gate()?;
    let _lock = component_lock(factory, name)?;
    let row = deployed_row(factory, name)?.filter(|row| text(row, "statusId") == "DcpStaged");
    let Some(row) = row else {
        return Err(refused(ErrorKind::NotFound, format!("{name} is not staged")));
    };
    let location = component_location(name, &text(&row, "location"), None)?;
    drop_staged(&row, name, &location);
    let facade = factory.entity().ok_or_else(|| Error::new("no entity facade"))?;
    load::forget_token(factory, &facade, name, &text(&row, "gitRepositoryId"));
    in_context(factory, || row.delete(&facade)).map_err(caught)
}

/// Fetch the branch of a deployed component again and answer what updating it would do; the new commit is staged.
///
/// # Errors
///
/// When the gate refuses, `name` was not deployed from git, or the fetch fails.
pub fn preview_update(factory: &Arc<ExecutionContextFactory>, name: &str) -> Result<UpdatePreview, Error> {
    preview_update_at(factory, name, None)
}

/// [`preview_update`] to the commit `at` of the component's repository instead of its branch's head: a managed
/// deploy's rollback to the commit an instance action recorded (plans/archive/Vault-Instances.md §4.6, step 8). Only a
/// component kept in the database or a bare repository moves to another commit; a clone moves by a fast-forward to its
/// branch's head.
///
/// # Errors
///
/// As [`preview_update`], and when `at` is not a commit of the repository.
pub fn preview_update_at(
    factory: &Arc<ExecutionContextFactory>,
    name: &str,
    at: Option<&str>,
) -> Result<UpdatePreview, Error> {
    preview_update_from(factory, name, at, None)
}

/// [`preview_update_at`], importing a component kept in the database from `source` (a bare repository fetched for
/// this update: an attested deploy's fetch with its token, DG13) instead of its stored remote.
fn preview_update_from(
    factory: &Arc<ExecutionContextFactory>,
    name: &str,
    at: Option<&str>,
    source: Option<&Path>,
) -> Result<UpdatePreview, Error> {
    gate()?;
    let row = deployed_row(factory, name)?
        .filter(|row| text(row, "source") == "git" && text(row, "statusId") == "DcpDeployed")
        .ok_or_else(|| refused(ErrorKind::NotFound, format!("{name} was not deployed from git")))?;
    let storage = Storage::parse(&text(&row, "storage")).unwrap_or_default();
    // only the component's own directory (SEC-TLS-104)
    let location = super::load::deployed_location(factory, name, &text(&row, "location"))?;
    let from = text(&row, "commitId");
    let mut preview = UpdatePreview {
        component: name.to_string(),
        from: from.clone(),
        ..UpdatePreview::default()
    };
    if storage != Storage::Database && clustered(factory) {
        preview.refusals.push(
            "this server is in a cluster, whose other members would not have the new files; only a component kept in \
             the database updates on every member"
                .to_string(),
        );
    }
    match storage {
        Storage::Database | Storage::Bare => {
            let git = provider(factory)?;
            let id = text(&row, "gitRepositoryId");
            {
                // the stored URL's host is checked as it is fetched (SEC-TLS-08)
                let _deny = moqui_core::web::is_production().then(moqui_git::deny_internal);
                let source = source.map(|path| path.display().to_string());
                match storage {
                    Storage::Database => git.import(&id, source.as_deref()).map(|_| ()),
                    _ => git.fetch(&id).map(|_| ()),
                }
                .map_err(caught)?;
            }
            let head = git
                .branch_head(&id)
                .map_err(caught)?
                .ok_or_else(|| refused(ErrorKind::Unprocessable, "the branch has no commits"))?;
            let to = at.map_or(head, str::to_string);
            preview.to.clone_from(&to);
            if to == from {
                return Ok(preview);
            }
            preview.changed = git.changed_paths(&id, &from, &to).map_err(caught)?;
            let staged = staging(&beside(&location), name)?;
            git.write_tree(&id, Some(&to), &staged.0).map_err(caught)?;
            preview.conf = conf_with(factory, name, &staged.0);
            preview.staged = Some(Arc::new(staged));
        }
        Storage::Clone => {
            let request = request_of(&row);
            let branch = text(&row, "branch");
            // the address checked is the one fetched from, not whatever the clone's own config calls origin
            let (source, config) = network_allowed(factory, &request, Some(&location))?;
            git_command_with(
                Some(&location),
                &source,
                &[
                    "fetch",
                    "--no-recurse-submodules",
                    "--",
                    source.url.trim(),
                    &format!("+refs/heads/{branch}:refs/remotes/origin/{branch}"),
                ],
                None,
                &config,
            )?;
            let to = git_command(
                Some(&location),
                &request,
                &["rev-parse", &format!("origin/{branch}")],
                None,
            )?;
            preview.to = to.trim().to_string();
            if at.is_some_and(|at| at != preview.to) {
                return Err(refused(ErrorKind::Conflict, format!(
                    "{name} is kept as a clone, which moves only by a fast-forward to its branch's head, not to another \
                     commit"
                )));
            }
            if preview.to == from {
                return Ok(preview);
            }
            let dirty = git_command(Some(&location), &request, &["status", "--porcelain"], None)?;
            if !dirty.trim().is_empty() {
                preview
                    .refusals
                    .push("the clone has changes of its own; commit or discard them first".to_string());
            }
            let ahead = git_command(
                Some(&location),
                &request,
                &["merge-base", "--is-ancestor", "HEAD", &preview.to],
                None,
            );
            if ahead.is_err() {
                preview
                    .refusals
                    .push("the clone and the branch have diverged; it is updated only by a fast-forward".to_string());
            }
            let changed = git_command(
                Some(&location),
                &request,
                &["diff", "--name-only", &from, &preview.to],
                None,
            )?;
            preview.changed = changed.lines().map(str::to_string).collect();
        }
    }
    Ok(preview)
}

fn beside(location: &Path) -> PathBuf {
    location.parent().map_or_else(PathBuf::new, Path::to_path_buf)
}

/// Update a deployed component to the commit [`preview_update`] shows, fetched again: the files swapped (or the clone
/// fast-forwarded), its entities relinked, the conf applied, the changed files reloaded, and the changed data files of
/// `data_types` loaded (`seed` when empty).
pub fn update(factory: &Arc<ExecutionContextFactory>, name: &str, data_types: &[String]) -> LoadReport {
    update_at(factory, name, data_types, None)
}

/// [`update`] to the commit `at` ([`preview_update_at`]) instead of the branch's head.
pub fn update_at(
    factory: &Arc<ExecutionContextFactory>,
    name: &str,
    data_types: &[String],
    at: Option<&str>,
) -> LoadReport {
    update_from(factory, name, data_types, at, None)
}

/// [`update_at`], importing from `source` ([`preview_update_from`]).
fn update_from(
    factory: &Arc<ExecutionContextFactory>,
    name: &str,
    data_types: &[String],
    at: Option<&str>,
    source: Option<&Path>,
) -> LoadReport {
    let started = std::time::Instant::now();
    let mut report = LoadReport {
        component: name.to_string(),
        status: "failed".to_string(),
        ..LoadReport::default()
    };
    if let Err(err) = gate_component(factory, name).and_then(|()| gate()) {
        report.fail(err.kind(), err.to_string());
        return report;
    }
    let preview = match preview_update_from(factory, name, at, source) {
        Ok(preview) if preview.from == preview.to => {
            report.status = "deployed".to_string();
            report.problems.push("up to date".to_string());
            return report;
        }
        Ok(preview) if !preview.refusals.is_empty() => {
            report.failure = ErrorKind::Conflict;
            report.problems.extend(preview.refusals);
            return report;
        }
        Ok(preview) => preview,
        Err(err) => {
            report.fail(err.kind(), err.to_string());
            return report;
        }
    };
    if let Err(err) = gate_commit(factory, name, &preview.to) {
        report.fail(err.kind(), err.to_string());
        return report;
    }
    let data_types: Vec<String> = if data_types.is_empty() {
        vec!["seed".to_string()]
    } else {
        data_types.to_vec()
    };
    // the fetch is done: from here to its record the component is this update's, if it is still where the fetch found it
    let row = component_lock(factory, name).and_then(|lock| Ok((lock, deployed(name, deployed_row(factory, name))?)));
    let (_lock, row) = match row {
        Ok(found) => found,
        Err(err) => {
            report.fail(err.kind(), err.to_string());
            return report;
        }
    };
    if text(&row, "statusId") != "DcpDeployed" {
        report.fail(
            ErrorKind::Conflict,
            format!("{name} is not deployed any more: it was removed or staged again meanwhile"),
        );
        return report;
    }
    let now_at = text(&row, "commitId");
    if now_at != preview.from {
        report.fail(
            ErrorKind::Conflict,
            format!(
                "{name} was updated meanwhile, from {} to {now_at}: check for an update again",
                preview.from
            ),
        );
        return report;
    }
    let storage = Storage::parse(&text(&row, "storage")).unwrap_or_default();
    // only the component's own directory (SEC-TLS-104)
    let location = match super::load::deployed_location(factory, name, &text(&row, "location")) {
        Ok(location) => location,
        Err(err) => {
            report.fail(err.kind(), err.to_string());
            return report;
        }
    };
    let applied = reload::with_reload_lock(factory, || {
        update_held(
            factory,
            name,
            storage,
            &row,
            &location,
            &preview,
            Some(&data_types),
            &mut report,
        )
    });
    if let Err(err) = applied {
        report.fail(err.kind(), err.to_string());
    } else {
        report.status = "deployed".to_string();
        moqui_core::security_events::note(
            moqui_core::security_events::DEPLOY,
            &format!("component {name} updated from {} to {}", preview.from, preview.to),
        );
    }
    report.millis = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    record_update(factory, name, &preview.to, &report);
    // after the shared row names the new commit: a member applies only the commit the row names (SEC-CLU-07)
    if report.status == "deployed" && storage == Storage::Database {
        publish(factory, name, "update", &preview.from, &preview.to);
    }
    report
}

/// What an attested deploy did.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AttestedDeploy {
    pub component: String,
    pub commit: String,
    /// deployed, or up-to-date (the commit was deployed already).
    pub status: String,
    /// The source server's deployment.
    pub deployment_id: String,
    pub report: Option<LoadReport>,
}

/// Verify an attestation (`text`, `signature`) with the `component-deploy` conf as it was at start ([`super::gate`]),
/// as of `now` (milliseconds): signed with its `attestation-secret`, no older than its `max-age-seconds`, addressed to
/// one of this server's public URLs, and of a component, repository URL and branch an `allow` entry names.
///
/// # Errors
///
/// Why it is refused. A signature that does not verify, and any attestation on a server with no secret, is one
/// refusal ([`NOT_ACCEPTED`], so an unauthenticated caller does not learn whether a secret is set) and counts as a
/// failed sign-in for web protection; the log says which.
pub fn verify_attestation(
    factory: &ExecutionContextFactory,
    text: &str,
    signature: &str,
    now: i64,
) -> Result<moqui_git::ci::attest::Attestation, Error> {
    use moqui_git::ci::attest::{self, Refusal};
    let conf = super::gate::conf(factory);
    // the secret, else the one before it while the source changes to the new one (§3.11)
    let verified = match attest::verify(conf.secret.as_str(), text, signature, now, conf.max_age_millis) {
        Err(Refusal::Signature | Refusal::NoSecret) if !conf.previous_secret.is_empty() => {
            attest::verify(conf.previous_secret.as_str(), text, signature, now, conf.max_age_millis)
        }
        verified => verified,
    };
    let attestation = match verified {
        Ok(attestation) => attestation,
        Err(refusal @ (Refusal::NoSecret | Refusal::Signature)) => {
            moqui_core::web::note_auth_failure();
            tracing::warn!("An attested component deploy was refused: {refusal}");
            return Err(refused(ErrorKind::BadRequest, NOT_ACCEPTED));
        }
        Err(refusal) => return Err(refused(ErrorKind::BadRequest, refusal.to_string())),
    };
    attest::check_audience(&attestation, &conf.public_urls)
        .map_err(|refusal| refused(ErrorKind::BadRequest, refusal.to_string()))?;
    if conf
        .allowed(
            &attestation.component,
            &attestation.repository_url,
            attestation.branch(),
        )
        .is_none()
    {
        return Err(refused(
            ErrorKind::Conflict,
            format!(
                "this server takes no attested deploy of {} from {} branch {} (component-deploy allow)",
                attestation.component,
                moqui_core::outbound::redacted(&attestation.repository_url),
                attestation.branch()
            ),
        ));
    }
    Ok(attestation)
}

/// Claim `attestation` for its component, before its deploy: one conditional update, committed at once, that holds
/// only when the component took no attestation issued at or after it, so of two deploys of the same or a replayed
/// attestation, on any member, one goes on; and none rolls the component back to an older attested commit. The record
/// is kept apart from the `DeployedComponent` row, so a discard or a remove keeps it.
///
/// # Errors
///
/// When the component took one as new or newer, or the record is not written.
pub(crate) fn claim_attestation(
    factory: &Arc<ExecutionContextFactory>,
    attestation: &moqui_git::ci::attest::Attestation,
) -> Result<(), Error> {
    let name = attestation.component.as_str();
    let facade = factory.entity().ok_or_else(|| Error::new("no entity facade"))?;
    let claimed = in_context(factory, || -> Result<u64, Error> {
        let there = facade
            .find(ATTESTATIONS)
            .and_then(|find| {
                find.condition(Condition::equals("componentName", Value::string(name)))
                    .disable_authz()
                    .use_cache(false)
                    .count()
            })
            .map_err(caught)?
            > 0;
        if !there {
            let mut row = facade.make_value(ATTESTATIONS).map_err(caught)?;
            row.set("componentName", Value::string(name));
            // another deploy may make it first: then the update below decides
            if let Err(err) = row.create(&facade) {
                tracing::debug!("The attestation record of {name} was made by another deploy: {err}");
            }
        }
        let issued = moqui_core::user::stamp_value(attestation.issued_at);
        let newer_only = Condition::and(vec![
            Condition::equals("componentName", Value::string(name)),
            Condition::or(vec![
                Condition::is_null("issuedDate"),
                Condition::less("issuedDate", issued.clone()),
            ]),
        ]);
        moqui_git::claim_where(
            &facade,
            ATTESTATIONS,
            &[
                ("issuedDate", issued),
                ("deploymentId", Value::string(&attestation.deployment_id)),
                ("commitId", Value::string(&attestation.commit_id)),
                ("repositoryUrl", Value::string(&attestation.repository_url)),
                ("branch", Value::string(attestation.branch())),
                ("environment", Value::string(&attestation.environment)),
                ("source", Value::string(&attestation.source)),
                ("takenDate", moqui_core::service::util::now_stamp()),
            ],
            &newer_only,
        )
        .map_err(caught)
    })
    .map_err(|err| Error::of_kind(err.kind(), format!("the attestation of {name} was not recorded: {err}")))?;
    if claimed == 0 {
        return Err(refused(
            ErrorKind::Conflict,
            format!("an attestation no newer than the last one {name} took is not taken again"),
        ));
    }
    Ok(())
}

/// Keep the commit an attested deploy put in place, on the record its claim made (unless a newer claim replaced it):
/// the commit a start writes from the database under the gate.
fn record_deployed(factory: &Arc<ExecutionContextFactory>, attestation: &moqui_git::ci::attest::Attestation) {
    let Some(facade) = factory.entity() else {
        return;
    };
    let name = attestation.component.as_str();
    let written = in_context(factory, || {
        moqui_git::claim_where(
            &facade,
            ATTESTATIONS,
            &[("deployedCommitId", Value::string(&attestation.commit_id))],
            &Condition::and(vec![
                Condition::equals("componentName", Value::string(name)),
                Condition::equals("deploymentId", Value::string(&attestation.deployment_id)),
            ]),
        )
    });
    if let Err(err) = written {
        tracing::error!("Could not record the attested commit component {name} took: {err}");
    }
}

/// The commits the attestation record of `name` names: the one it attests (`commitId`) and the one an attested deploy
/// put in place (`deployedCommitId`), each empty when there is none.
fn attested_commits(factory: &Arc<ExecutionContextFactory>, name: &str) -> (String, String) {
    let Some(facade) = factory.entity() else {
        return (String::new(), String::new());
    };
    let row = in_context(factory, || {
        facade.find(ATTESTATIONS).and_then(|find| {
            find.condition(Condition::equals("componentName", Value::string(name)))
                .disable_authz()
                .use_cache(false)
                .one()
        })
    });
    match row {
        Ok(Some(row)) => (text(&row, "commitId"), text(&row, "deployedCommitId")),
        Ok(None) => (String::new(), String::new()),
        Err(err) => {
            tracing::error!("Could not read the attestation record of {name}: {err}");
            (String::new(), String::new())
        }
    }
}

/// Under the gate, whether this member applies another member's deploy or update of `name` to `to`: only the commit
/// its attestation names (a message is not a deploy service, and a row is not an attestation).
pub(crate) fn gate_remote(factory: &Arc<ExecutionContextFactory>, name: &str, to: &str) -> Result<(), Error> {
    if !super::require_passed_run(factory) {
        return Ok(());
    }
    let (attested, _) = attested_commits(factory, name);
    if to.is_empty() || attested != to {
        return Err(refused(
            ErrorKind::Conflict,
            format!(
                "{name} at {} is not the commit its last attestation names ({}): not applied under require-passed-run",
                short(to),
                short(&attested)
            ),
        ));
    }
    Ok(())
}

/// Under the gate, whether a start writes `name` at `commit` from the database: only the commit an attested deploy put
/// in place; not an empty one (the repository's head), not one a row was set to by other means.
pub(crate) fn gate_restore(factory: &Arc<ExecutionContextFactory>, name: &str, commit: &str) -> Result<(), Error> {
    if !super::require_passed_run(factory) {
        return Ok(());
    }
    let (_, deployed) = attested_commits(factory, name);
    if commit.is_empty() || deployed != commit {
        return Err(refused(
            ErrorKind::Conflict,
            format!(
                "{name} at {} is not the commit an attested deploy put in place ({}): not written under \
             require-passed-run; deploy it again from its repository's environment",
                if commit.is_empty() { "its head" } else { short(commit) },
                short(&deployed)
            ),
        ));
    }
    Ok(())
}

/// What a fetch for an attested deploy staged must be: the attested component at the attested commit (the branch
/// moved, or holds another component, else).
fn check_staged(staged: &DeployPreview, attestation: &moqui_git::ci::attest::Attestation) -> Result<(), Error> {
    if staged.component != attestation.component || staged.commit != attestation.commit_id {
        return Err(refused(
            ErrorKind::Conflict,
            format!(
                "the branch {} holds {} at {}, the attestation is for {} at {}",
                attestation.branch(),
                staged.component,
                short(&staged.commit),
                attestation.component,
                short(&attestation.commit_id)
            ),
        ));
    }
    Ok(())
}

/// Deploy the commit an attestation names (`deploy#AttestedComponent`, the source server's deploy step): verified
/// ([`verify_attestation`]); then, holding the component's cluster-wide lock, claimed ([`claim_attestation`]: newer
/// than the last attestation the component took, so none is replayed); then, for a component deployed from a
/// repository, its update to the commit (from the same repository URL and branch only), else a fetch and a deploy kept
/// in the database, with the data types the attestation names. The branch must still be at the attested commit when it
/// is fetched, and the gate lets in that component at that commit only.
///
/// # Errors
///
/// Why it was refused or did not deploy.
pub fn deploy_attested(
    factory: &Arc<ExecutionContextFactory>,
    attestation_text: &str,
    signature: &str,
) -> Result<AttestedDeploy, Error> {
    deploy_attested_with(factory, attestation_text, signature, None)
}

/// [`deploy_attested`] with the source's fetch token for this deploy (DG13): the repository is fetched with it (the
/// source gives the attested branch at the attested commit, a private repository's too), and it is kept nowhere.
///
/// # Errors
///
/// As [`deploy_attested`].
pub fn deploy_attested_with(
    factory: &Arc<ExecutionContextFactory>,
    attestation_text: &str,
    signature: &str,
    fetch_token: Option<&str>,
) -> Result<AttestedDeploy, Error> {
    let attestation = verify_attestation(
        factory,
        attestation_text,
        signature,
        moqui_core::service::util::now_millis(),
    )?;
    let fetch_token = fetch_token.map(str::trim).filter(|token| !token.is_empty());
    deploy_checked(factory, attestation, Taken::Attested, fetch_token)
}

/// A scratch directory, removed when dropped.
#[derive(Debug)]
struct Scratch(PathBuf);

impl Scratch {
    /// Leave it where it is.
    fn keep(mut self) {
        self.0 = PathBuf::new();
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

/// The attested branch fetched with the source's fetch token into a scratch bare repository, for an update to import
/// (the token is the fetch's alone, never stored). Connects only to a public address in production, as every
/// component fetch.
fn fetch_with_token(
    factory: &Arc<ExecutionContextFactory>,
    attestation: &moqui_git::ci::attest::Attestation,
    token: &str,
) -> Result<Scratch, Error> {
    let remote = check_url(&attestation.repository_url)?;
    let git = provider(factory)?;
    let stamp = moqui_core::service::util::now_millis();
    let scratch = Scratch(
        factory
            .runtime_dir()
            .join("tmp")
            .join(format!("component-deploy-{stamp}")),
    );
    let credentials = FetchCredentials {
        username: Some("deploy".to_string()),
        token: Some(token.to_string()),
    };
    let _deny = moqui_core::web::is_production().then(moqui_git::deny_internal);
    git.fetch_branch(&scratch.0, remote.as_str(), attestation.branch(), &credentials)
        .map_err(caught)?;
    Ok(scratch)
}

/// How an attestation was taken: verified with the secret, or its manager's over the link, a rollback naming its
/// commit explicitly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Taken {
    Attested,
    Managed,
    /// A rollback (the deploy's `rollback`: true): the commit may be older than the branch's head.
    ManagedRollback,
}

/// A managed deploy (plans/archive/Vault-Instances.md §4.6): the commit its manager names over the manager link, with no
/// signature, since the link's pinned keys name the caller and the manager checked the passed run itself; so the
/// instance needs no `attestation-secret` and no `allow` entry. Not a service: only the link's command handler calls
/// it, as the link's one identity. Only a rollback (`"rollback": true` in the deploy, to the commits an instance action
/// recorded) may name a commit older than the branch's head; otherwise as [`deploy_attested`]: the branch's head only,
/// claimed newer than the last the component took, and put in place under the gate.
///
/// # Errors
///
/// Why it was refused or did not deploy.
pub fn deploy_managed(factory: &Arc<ExecutionContextFactory>, attestation_text: &str) -> Result<AttestedDeploy, Error> {
    use moqui_git::ci::attest;
    if attestation_text.len() > attest::MAX_TEXT {
        return Err(refused(
            ErrorKind::BadRequest,
            "the deploy is longer than an attestation may be",
        ));
    }
    let rollback = serde_json::from_str::<serde_json::Value>(attestation_text)
        .is_ok_and(|given| given["rollback"] == serde_json::Value::Bool(true));
    let attestation: attest::Attestation = serde_json::from_str(attestation_text).map_err(|err| {
        refused(
            ErrorKind::BadRequest,
            format!("the deploy is not an attestation: {err}"),
        )
    })?;
    if attestation.kind != attest::KIND || attestation.v != attest::VERSION || attestation.run_status != "success" {
        return Err(refused(
            ErrorKind::BadRequest,
            "the deploy is not an attestation of a passed run",
        ));
    }
    if attestation.commit_id.is_empty() || attestation.repository_url.is_empty() {
        return Err(refused(
            ErrorKind::BadRequest,
            "the deploy names no commit or repository",
        ));
    }
    let taken = if rollback {
        Taken::ManagedRollback
    } else {
        Taken::Managed
    };
    deploy_checked(factory, attestation, taken, None)
}

/// The deploy of an attestation once it is taken: verified ([`deploy_attested`]), or its manager's over the link
/// ([`deploy_managed`], which may name an older commit than the branch's head).
fn deploy_checked(
    factory: &Arc<ExecutionContextFactory>,
    attestation: moqui_git::ci::attest::Attestation,
    taken: Taken,
    fetch_token: Option<&str>,
) -> Result<AttestedDeploy, Error> {
    let managed = taken != Taken::Attested;
    let name = attestation.component.clone();
    check_name(&name)?;
    // one attested deploy of a component at a time across the cluster, from its claim to its record
    let _lock = lock_component(factory, &name, ATTESTED_LOCK_WAIT)?;
    claim_attestation(factory, &attestation)?;
    let row = deployed_row(factory, &name)?;
    let data_types = attestation.data_types.clone();
    let _scope = AttestedScope::enter(Attested {
        component: name.clone(),
        commit: attestation.commit_id.clone(),
        managed,
    });
    let mut done = AttestedDeploy {
        component: name.clone(),
        commit: attestation.commit_id.clone(),
        deployment_id: attestation.deployment_id.clone(),
        ..AttestedDeploy::default()
    };
    let wanted_url = super::gate::same_url(&attestation.repository_url);
    match row.filter(|row| text(row, "source") == "git" && text(row, "statusId") == "DcpDeployed") {
        Some(row) => {
            if super::gate::same_url(&text(&row, "remoteUrl")) != wanted_url {
                return Err(refused(
                    ErrorKind::Conflict,
                    format!("{name} is deployed from another repository URL than the attestation's"),
                ));
            }
            if text(&row, "branch") != attestation.branch() {
                return Err(refused(
                    ErrorKind::Conflict,
                    format!(
                        "{name} is deployed from the branch {}, the attestation is for {}",
                        text(&row, "branch"),
                        attestation.branch()
                    ),
                ));
            }
            // a rollback goes to its commit, below the branch's head; any other deploy only to the head
            let at = (taken == Taken::ManagedRollback).then_some(attestation.commit_id.as_str());
            // with the source's fetch token: the branch fetched with it, into a scratch repository the update imports
            let fetched = fetch_token
                .map(|token| fetch_with_token(factory, &attestation, token))
                .transpose()?;
            let source = fetched.as_ref().map(|scratch| scratch.0.as_path());
            let preview = preview_update_from(factory, &name, at, source)?;
            if preview.to != attestation.commit_id {
                return Err(refused(
                    ErrorKind::Conflict,
                    format!(
                        "the branch {} is at {}, the attestation is for {}: deploy its new head",
                        attestation.branch(),
                        short(&preview.to),
                        short(&attestation.commit_id)
                    ),
                ));
            }
            if preview.from == preview.to {
                done.status = "up-to-date".to_string();
            } else {
                let report = update_from(factory, &name, &data_types, at, source);
                if report.status == "failed" {
                    return Err(Error::of_kind(
                        report.failure,
                        format!("{name} was not updated: {}", report.problems.join("; ")),
                    ));
                }
                done.status = "deployed".to_string();
                done.report = Some(report);
            }
        }
        None => {
            let request = DeployRequest {
                url: attestation.repository_url.clone(),
                branch: attestation.branch().to_string(),
                storage: Storage::Database,
                username: fetch_token.map(|_| "deploy".to_string()),
                token: fetch_token.map(str::to_string),
                one_time_credentials: fetch_token.is_some(),
                ..DeployRequest::default()
            };
            let staged = preview(factory, &request)?;
            if let Err(err) = check_staged(&staged, &attestation) {
                let _ = discard(factory, &staged.component);
                return Err(err);
            }
            let report = deploy(factory, &name, Mode::Now, &data_types);
            if report.status == "failed" {
                return Err(Error::of_kind(
                    report.failure,
                    format!("{name} was not deployed: {}", report.problems.join("; ")),
                ));
            }
            done.status = "deployed".to_string();
            done.report = Some(report);
        }
    }
    record_deployed(factory, &attestation);
    tracing::warn!(
        target: moqui_core::live_settings::AUDIT,
        "Component {name} at {} {} by the {} deployment {} of {} (environment {}, pipeline {} run {})",
        short(&attestation.commit_id),
        done.status,
        if managed { "managed" } else { "attested" },
        attestation.deployment_id,
        attestation.source,
        attestation.environment,
        attestation.pipeline,
        attestation.run_num
    );
    Ok(done)
}

/// Whether this server has live cluster members besides itself.
fn clustered(factory: &ExecutionContextFactory) -> bool {
    factory
        .entity()
        .is_some_and(|facade| moqui_core::cluster::live_member_count(factory, &facade).unwrap_or(1) > 1)
}

/// Tell the other cluster members that a component kept in the database was deployed or updated, so each writes its
/// files from the shared repository and loads them (plans/archive/Component-Deploy.md, Phase 4).
fn publish(factory: &ExecutionContextFactory, name: &str, action: &str, from: &str, to: &str) {
    let Some(facade) = factory.entity() else {
        return;
    };
    let body = serde_json::json!({"componentName": name, "action": action, "from": from, "to": to});
    let sent = moqui_core::cluster::prepare_message(body)
        .and_then(|message| moqui_core::cluster::publish(&facade, moqui_core::notify::COMPONENT_DEPLOY, &message));
    if let Err(err) = sent {
        tracing::error!("Component {name}: the other cluster members were not told of the {action}: {err}");
    }
}

/// The subscription to other cluster members' component deploys, kept for the life of the factory.
struct Subscribed(#[allow(dead_code)] moqui_core::notify::Subscription);

/// Apply on this server the deploys and updates other cluster members publish: the files written from the shared
/// repository and the component loaded or reloaded, without its data, which is in the shared database. Called once
/// at start.
pub fn install(factory: &Arc<ExecutionContextFactory>) {
    // the gate's conf is read here, at start, and kept: a conf reload does not change it
    let gate = super::gate::conf(factory);
    if gate.require_passed_run {
        tracing::info!("Component deploys are kept to attested commits (component-deploy require-passed-run)");
    }
    let weak = Arc::downgrade(factory);
    let listener: moqui_core::notify::Listener = Arc::new(move |message| {
        if message.origin_id == moqui_core::notify::origin_id() {
            return;
        }
        let Some(factory) = weak.upgrade() else {
            return;
        };
        let body = message.body.clone();
        // the work reads a repository and reloads artifacts: not on the thread that received the message
        let spawned = std::thread::Builder::new()
            .name("component-deploy".into())
            .spawn(framework_thread(move || {
                let applied = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| apply_remote(&factory, &body)));
                if applied.is_err() {
                    tracing::error!("Applying another cluster member's component deploy failed: {body}");
                }
            }));
        if let Err(err) = spawned {
            tracing::error!("Could not start applying another cluster member's component deploy: {err}");
        }
    });
    match moqui_core::notify::subscribe(moqui_core::notify::COMPONENT_DEPLOY, listener) {
        Ok(subscription) => {
            factory.extension(move |_| Subscribed(subscription));
        }
        Err(err) => tracing::error!("Component deploys of other cluster members will not apply here: {err}"),
    }
}

/// Why a member does not apply another member's deploy or update to `to`, when the shared `DeployedComponent` row
/// names `shared`: a message makes no member load a commit no deploy of the cluster put in place, only the one the row
/// names (SEC-CLU-07).
pub(crate) fn remote_commit_refusal(shared: &str, to: &str) -> Option<String> {
    (to.is_empty() || shared != to).then(|| format!("it names commit {}, the shared row {}", short(to), short(shared)))
}

/// A deploy or update another cluster member published.
fn apply_remote(factory: &Arc<ExecutionContextFactory>, body: &serde_json::Value) {
    let field = |name: &str| {
        body.get(name)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let (name, action, from, to) = (field("componentName"), field("action"), field("from"), field("to"));
    if let Err(err) = gate_remote(factory, &name, &to) {
        tracing::error!("Component {name}: another member's {action} is not applied here: {err}");
        return;
    }
    let Ok(git) = provider(factory) else {
        return;
    };
    let row = match deployed_row(factory, &name) {
        Ok(Some(row)) if text(&row, "storage") == "database" => row,
        _ => {
            tracing::warn!("Component {name}: another member's {action} names no component kept in the database");
            return;
        }
    };
    if let Some(refused) = remote_commit_refusal(&text(&row, "commitId"), &to) {
        tracing::error!("Component {name}: another member's {action} is not applied here: {refused}");
        return;
    }
    let id = text(&row, "gitRepositoryId");
    let location = factory.runtime_dir().join(DEPLOYED_DIR).join(&name);
    let loaded = factory.components().iter().any(|info| info.name == name);
    let outcome = if action == "update" && loaded {
        let changed = match git.changed_paths(&id, &from, &to) {
            Ok(changed) => changed,
            Err(err) => {
                tracing::error!("Component {name}: another member's update could not be read: {err}");
                return;
            }
        };
        let written = staging(&beside(&location), &name).and_then(|staged| {
            git.write_tree(&id, Some(&to), &staged.0)
                .map(|_| staged)
                .map_err(caught)
        });
        let staged = match written {
            Ok(staged) => staged,
            Err(err) => {
                tracing::error!("Component {name}: another member's update could not be written here: {err}");
                return;
            }
        };
        let preview = UpdatePreview {
            component: name.clone(),
            from,
            to,
            changed,
            staged: Some(Arc::new(staged)),
            ..UpdatePreview::default()
        };
        let mut report = LoadReport::default();
        reload::with_reload_lock(factory, || {
            update_held(
                factory,
                &name,
                Storage::Database,
                &row,
                &location,
                &preview,
                None,
                &mut report,
            )
        })
        .map(|()| report.problems)
    } else if !loaded {
        if !location.exists() {
            if let Err(err) = git.write_tree(&id, Some(&to), &location) {
                tracing::error!("Component {name}: another member's deploy could not be written here: {err}");
                return;
            }
        }
        let shared = Shared {
            git: true,
            data: false,
            cluster_ok: true,
        };
        let report = load::load_shared(factory, &name, Mode::Now, &[], shared);
        if report.status == "failed" {
            Err(Error::of_kind(report.failure, report.problems.join("; ")))
        } else {
            Ok(report.problems)
        }
    } else {
        return;
    };
    match outcome {
        Ok(problems) => tracing::info!(
            "Component {name}: another cluster member's {action} applied here, {} problems",
            problems.len()
        ),
        Err(err) => tracing::error!("Component {name}: another cluster member's {action} failed here: {err}"),
    }
}

/// At start, write out the files of the components kept in the database whose directory is missing (a new container,
/// or a cluster member started after the deploy), from the shared repository, and move aside those of one removed on
/// another member. Answers how many changed; the host then starts the factory again so the components load (or not)
/// as at every start.
pub fn restore(factory: &Arc<ExecutionContextFactory>) -> usize {
    let Some(facade) = factory.entity() else { return 0 };
    let swept = sweep_staging(factory, factory.runtime_dir(), &facade);
    if swept > 0 {
        tracing::info!("{swept} directories that fetches of components left were deleted");
    }
    let Ok(git) = provider(factory) else { return 0 };
    let rows = in_context(factory, || {
        facade
            .find(DEPLOYED)
            .and_then(|find| {
                find.condition(Condition::equals("storage", Value::string("database")))
                    .disable_authz()
                    .list()
            })
            .map(|list| list.into_values())
    });
    let rows = match rows {
        Ok(rows) => rows,
        Err(err) => {
            tracing::warn!("Could not read the components kept in the database: {err}");
            return 0;
        }
    };
    let mut written = 0;
    for row in rows {
        let name = text(&row, "componentName");
        if check_name(&name).is_err() {
            continue;
        }
        let location = factory.runtime_dir().join(DEPLOYED_DIR).join(&name);
        let status = text(&row, "statusId");
        // removed on another member: its files here go aside too, and the factory starts again without it
        if status == "DcpRemoved" && location.is_dir() {
            let aside = location
                .with_file_name(".removed")
                .join(format!("{name}-{}", moqui_core::service::util::now_millis()));
            let moved = aside
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::rename(&location, &aside));
            match moved {
                Ok(()) => {
                    tracing::warn!("Component {name}: removed, its files moved to {}", aside.display());
                    written += 1;
                }
                Err(err) => tracing::error!("Component {name}: removed, but its files could not be moved aside: {err}"),
            }
            continue;
        }
        if !matches!(status.as_str(), "DcpDeployed" | "DcpPendingRestart") || location.exists() {
            continue;
        }
        let commit = text(&row, "commitId");
        if let Err(err) = gate_restore(factory, &name, &commit) {
            tracing::error!("Component {name}: its files are not written from the database: {err}");
            continue;
        }
        let revision = Some(commit.as_str()).filter(|commit| !commit.is_empty());
        match git.write_tree(&text(&row, "gitRepositoryId"), revision, &location) {
            Ok(tree) => {
                tracing::warn!(
                    "Component {name}: its files written from the database at {}",
                    tree.commit
                );
                written += 1;
            }
            Err(err) => tracing::error!("Component {name}: its files could not be written from the database: {err}"),
        }
    }
    written
}

/// Where the files of the new commit of an update are.
fn staged_files(preview: &UpdatePreview) -> Result<&Path, Error> {
    let staged = preview.staged.as_ref().map(|staged| staged.0.as_path());
    staged.ok_or_else(|| Error::new(format!("the new files of {} are not staged", preview.component)))
}

/// The update itself, holding the reload lock. `data_types` `None` loads no data: a cluster member applying another
/// member's update, whose data is in the shared database.
#[allow(clippy::too_many_arguments)]
fn update_held(
    factory: &Arc<ExecutionContextFactory>,
    name: &str,
    storage: Storage,
    row: &moqui_core::entity::EntityValue,
    location: &Path,
    preview: &UpdatePreview,
    data_types: Option<&[String]>,
    report: &mut LoadReport,
) -> Result<(), Error> {
    // 1. the files: the new commit's in place of the deployed one's (kept in .previous/), or the clone fast-forwarded
    let previous = location
        .with_file_name(".previous")
        .join(format!("{name}-{}", short(&preview.from)));
    match storage {
        Storage::Database | Storage::Bare => {
            let staged = staged_files(preview)?;
            if let Some(parent) = previous.parent() {
                std::fs::create_dir_all(parent).map_err(caught)?;
            }
            let _ = std::fs::remove_dir_all(&previous);
            std::fs::rename(location, &previous).map_err(caught)?;
            if let Err(err) = std::fs::rename(staged, location) {
                let _ = std::fs::rename(&previous, location);
                return Err(Error::new(format!("could not move the new files into place: {err}")));
            }
        }
        Storage::Clone => {
            git_command(
                Some(location),
                &request_of(row),
                &["merge", "--ff-only", &preview.to],
                None,
            )?;
        }
    }
    let changed: Vec<PathBuf> = preview.changed.iter().map(|path| location.join(path)).collect();
    // 2. its entities, when an entity file changed
    let entity_changed = preview
        .changed
        .iter()
        .any(|path| path.starts_with("entity/") && path.ends_with(".xml") && !path.ends_with(".eecas.xml"));
    if entity_changed {
        if let Some(facade) = factory.entity() {
            let dirs = moqui_core::context::component_entity_dirs(factory);
            let files: Vec<PathBuf> = changed.iter().filter(|path| path.is_file()).cloned().collect();
            match facade.relink_components(Some(dirs), &files) {
                Ok(relinked) => report.entities = Some(relinked),
                Err(err) => {
                    if matches!(storage, Storage::Database | Storage::Bare) {
                        let _ = staged_files(preview).map(|staged| std::fs::rename(location, staged));
                        let _ = std::fs::rename(&previous, location);
                    }
                    return Err(Error::of_kind(
                        ErrorKind::of(&err),
                        format!("its entities: {err}; the deployed files are back in place"),
                    ));
                }
            }
        }
    }
    // 3. the conf, when its MoquiConf.xml changed
    if preview.changed.iter().any(|path| path == "MoquiConf.xml") {
        match conf_reload::apply(factory) {
            Ok(applied) => {
                report.problems.extend(applied.problems.iter().cloned());
                report.conf = Some(applied);
            }
            Err(err) => report.problems.push(format!("the conf: {err}")),
        }
    }
    // 4. the changed files through the reload pipeline (entity definitions were relinked; data loads below)
    let paths: Vec<PathBuf> = changed
        .iter()
        .filter(|path| {
            let relative = path.strip_prefix(location).map(Path::to_path_buf).unwrap_or_default();
            let text = relative.to_string_lossy().replace('\\', "/");
            !(text == "MoquiConf.xml"
                || text == "component.xml"
                || text.starts_with("data/")
                || (text.starts_with("entity/") && !text.ends_with(".eecas.xml")))
        })
        .cloned()
        .collect();
    let reloaded = reload::reload_paths_held(factory, &paths);
    for file in &reloaded.files {
        for problem in &file.problems {
            report.problems.push(format!("{}: {}", problem.path, problem.message));
        }
    }
    report.reload = Some(reloaded);
    moqui_core::extension::artifacts_changed(factory);
    // 5. the changed data files of the types asked for
    let (Some(facade), Some(data_types)) = (factory.entity(), data_types) else {
        return Ok(());
    };
    let options = moqui_core::entity::load_feed::LoadOptions {
        data_types: data_types.to_vec(),
        ..moqui_core::entity::load_feed::LoadOptions::default()
    };
    let data: Vec<String> = preview
        .changed
        .iter()
        .filter(|path| path.starts_with("data/") && location.join(path).is_file())
        .map(|path| format!("component://{name}/{path}"))
        .collect();
    in_context(factory, || {
        for location in data {
            match moqui_core::entity::load_feed::load_entity_data(&facade, &location, &options) {
                Ok(result) => {
                    report.records += result.records;
                    report.data.push(load::DataFile {
                        location,
                        records: result.records,
                        error: None,
                    });
                }
                Err(err) => {
                    let text = moqui_core::entity::load_feed::error_chain(&err);
                    report.problems.push(format!("{location}: {text}"));
                    report.data.push(load::DataFile {
                        location,
                        records: 0,
                        error: Some(text),
                    });
                }
            }
        }
    });
    Ok(())
}

/// The conf the files make with the component `name` read from `dir` in place of its directory, compared with the
/// running conf.
fn conf_with(factory: &ExecutionContextFactory, name: &str, dir: &Path) -> Option<conf_reload::ConfReport> {
    let components: Vec<ComponentInfo> = factory
        .components()
        .iter()
        .map(|info| {
            if info.name == name {
                ComponentInfo {
                    location: dir.to_path_buf(),
                    ..info.clone()
                }
            } else {
                info.clone()
            }
        })
        .collect();
    let merged = conf_reload::merged_from_files(factory, &components).ok()?;
    conf_reload::preview_conf(factory, &merged).ok()
}

fn refuse_loaded(factory: &ExecutionContextFactory, name: &str) -> Result<(), Error> {
    if factory.components().iter().any(|info| info.name == name) {
        return Err(refused(
            ErrorKind::Conflict,
            format!("{name} is loaded already; to change it, update it (a deployed one) or edit its directory"),
        ));
    }
    Ok(())
}

/// Keep the fetched branch in the component's repository: imported into a `db` one, or the fetched bare repository
/// moved into place as a `remote` one.
fn keep_repository(
    factory: &Arc<ExecutionContextFactory>,
    git: &GitProvider,
    id: &str,
    request: &DeployRequest,
    branch: &str,
    scratch: &Path,
) -> Result<(), Error> {
    let facade = factory.entity().ok_or_else(|| Error::new("no entity facade"))?;
    let kind = match request.storage {
        Storage::Bare => "remote",
        _ => "db",
    };
    let local_path = format!("git/{id}");
    in_context(factory, || -> Result<(), moqui_lib::error::Error> {
        let existing = facade
            .find(GIT_REPOSITORY)?
            .condition(Condition::equals("repositoryId", Value::string(id)))
            .disable_authz()
            .one()?;
        let mut row = match existing {
            Some(row) => row,
            None => {
                let mut row = facade.make_value(GIT_REPOSITORY)?;
                row.set("repositoryId", Value::string(id));
                row
            }
        };
        row.set("repositoryKind", Value::string(kind));
        row.set("remoteUrl", Value::string(request.url.trim()));
        row.set("branch", Value::string(branch));
        row.set("localPath", Value::string(local_path.as_str()));
        // an attested deploy's fetch token is this fetch's alone (DG13): stored nowhere
        let kept = |value: &Option<String>| match value {
            Some(value) if !request.one_time_credentials => Value::string(value),
            _ => Value::Null,
        };
        row.set("username", kept(&request.username));
        row.set("accessToken", kept(&request.token));
        row.set(
            "description",
            Value::string(format!(
                "Deployed component from {}",
                moqui_core::outbound::redacted(request.url.trim())
            )),
        );
        row.create_or_update(&facade)
    })
    .map_err(caught)?;
    git.refresh(id);
    match request.storage {
        Storage::Bare => {
            let path = factory.runtime_dir().join(&local_path);
            let _ = std::fs::remove_dir_all(&path);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(caught)?;
            }
            std::fs::rename(scratch, &path).map_err(caught)?;
            git.refresh(id);
            Ok(())
        }
        _ => git
            .import(id, Some(&scratch.display().to_string()))
            .map(|_| ())
            .map_err(caught),
    }
}

/// The component directory a clone goes in: the add-on set, or the one named, which must be one of `dirs` (a
/// `component-dir` of the conf's `component-list`, or a set its sets' `components.xml` lists), so the boot finds the
/// clone there.
fn clone_directory(runtime: &Path, named: &str, dirs: &[String]) -> Result<PathBuf, Error> {
    let named = named.trim().trim_end_matches('/');
    let named = if named.is_empty() { DEPLOYED_DIR } else { named };
    if !dirs.iter().any(|dir| dir.trim_end_matches('/') == named) {
        return Err(refused(
            ErrorKind::BadRequest,
            format!(
                "{named} is not a component directory of the conf's component-list ({})",
                dirs.join(", ")
            ),
        ));
    }
    Ok(runtime.join(named))
}

/// The `component-dir` locations of the conf's `component-list`, each followed by the sets its `components.xml` lists
/// (`components/addon` and the rest), relative to the runtime.
fn component_dirs(factory: &ExecutionContextFactory) -> Vec<String> {
    let Ok(conf) = moqui_lib::node::MNode::parse_shared("moqui-conf", &factory.conf_text()) else {
        return Vec::new();
    };
    let locations: Vec<String> = conf
        .first_named("component-list")
        .map(|list| {
            list.children_named("component-dir")
                .iter()
                .filter_map(|dir| dir.attribute("location"))
                .collect()
        })
        .unwrap_or_default();
    with_listed_sets(factory.runtime_dir(), locations)
}

/// `locations`, each followed by the `component-dir` locations of its `components.xml` under `runtime`, if it has one.
fn with_listed_sets(runtime: &Path, locations: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for location in locations {
        let base = location.trim_end_matches('/').to_string();
        let manifest = runtime.join(&base).join("components.xml");
        let listed: Vec<String> = moqui_lib::node::MNode::parse_file(&manifest)
            .map(|list| {
                list.children_named("component-dir")
                    .iter()
                    .filter_map(|dir| dir.attribute("location"))
                    .map(|set| format!("{base}/{}", set.trim_end_matches('/')))
                    .collect()
            })
            .unwrap_or_default();
        out.push(base);
        out.extend(listed);
    }
    out
}

/// Where the files staged at `staged` go: beside it, as `<name>`.
fn final_location(staged: &Path, name: &str) -> PathBuf {
    staged.with_file_name(name)
}

/// The checks a fetch of `request` passes before the system `git` makes it for a working clone, as the in-process
/// fetch of the other storages does (`moqui_git::checkout`): refused in sim mode and by the RemoteCall fence. Answers
/// the request to fetch with, at the repository's address after its redirects ([`resolve_redirects`]), and the
/// configuration that holds `git` to it: it follows no redirect itself, and on a production instance it is pinned to a
/// public address of the host ([`address_pins`]; `clone` is the working clone a later fetch runs in).
fn network_allowed(
    factory: &ExecutionContextFactory,
    request: &DeployRequest,
    clone: Option<&Path>,
) -> Result<(DeployRequest, Vec<(String, String)>), Error> {
    let redacted = moqui_core::outbound::redacted(&request.url);
    if factory.entity().is_some_and(|facade| facade.sim_active()) {
        return Err(refused(
            ErrorKind::Conflict,
            format!("fetch of {redacted} denied because sim mode is active"),
        ));
    }
    moqui_core::entity::fence::check_effect(
        moqui_core::entity::fence::Effect::RemoteCall,
        &format!("fetch of {redacted}"),
    )
    .map_err(caught)?;
    let production = moqui_core::web::is_production();
    let source = resolve_redirects(request, production, &|url| {
        if production {
            public_addresses(&remote_of(url)?).map(|_| ())
        } else {
            Ok(())
        }
    })?;
    let mut config = vec![("http.followRedirects".to_string(), "false".to_string())];
    if production {
        config.extend(address_pins(&remote_of(&source.url)?, clone)?);
        // the longest `insteadOf` that matches wins, so the machine's rules for a host or a scheme do not send git away from
        // the address that was checked; one of theirs for this very address, as long, still does (ASVS 1.3.6)
        config.push((format!("url.{}.insteadOf", source.url), source.url.clone()));
    }
    if let Ok(remote) = remote_of(&source.url) {
        config = ends_when_silent(&remote, clone, config)?;
    }
    Ok((source, config))
}

/// What a smart HTTP fetch asks first, the one request whose redirect `git` follows by itself.
const INFO_REFS: &str = "/info/refs?service=git-upload-pack";

/// How many redirects of a repository's address are followed.
const MAX_REDIRECTS: usize = 5;

/// `request` at the address its repository's redirects end at: a renamed or moved repository's. `git` would follow the
/// first request's redirect to any host, connect there by its own lookup and send the token along; here each address
/// passes `check` before it is asked, by a client that follows nothing and with `guarded` refuses an internal address.
/// The username and token go only to the scheme, host and port they were given for. A redirect to http, or to
/// something other than a repository's address, is refused. A server that does not answer is left for `git` to report,
/// at the address reached.
fn resolve_redirects(
    request: &DeployRequest,
    guarded: bool,
    check: &dyn Fn(&str) -> Result<(), Error>,
) -> Result<DeployRequest, Error> {
    let bad = |text: &str| {
        refused(
            ErrorKind::BadRequest,
            format!("the repository's address redirects {text}"),
        )
    };
    let mut source = request.clone();
    source.url = remote_of(&request.url)?.as_str().to_string();
    let given = match url::Url::parse(&source.url) {
        Ok(url) if matches!(url.scheme(), "https" | "http") => url,
        // ssh has no redirects
        _ => return Ok(source),
    };
    let client = moqui_lib::http::RestClient::new()
        .redirects(0, false)
        .deny_internal_addresses(guarded);
    for _ in 0..=MAX_REDIRECTS {
        check(&source.url)?;
        let asked = format!("{}{INFO_REFS}", source.url.trim().trim_end_matches('/'));
        let answer = client.open(moqui_lib::http::OpenRequest {
            method: moqui_lib::http::Method::Get,
            url: asked.clone(),
            headers: basic_authorization(&source)
                .map(|value| ("Authorization".to_string(), value))
                .into_iter()
                .collect(),
            body: None,
            timeout: None,
        });
        let location = match answer {
            Ok(answer) if matches!(answer.status, 301 | 302 | 303 | 307 | 308) => answer
                .headers
                .into_iter()
                .find(|(name, _)| name.eq_ignore_ascii_case("location"))
                .map(|(_, value)| value),
            _ => None,
        };
        let Some(location) = location else {
            return Ok(source);
        };
        let mut next = url::Url::parse(&asked)
            .and_then(|asked| asked.join(&location))
            .map_err(|_| bad("to an address that is not a URL"))?;
        if next.scheme() != "https" && next.scheme() != given.scheme() {
            return Err(bad("from https to another scheme"));
        }
        let same = next.origin() == given.origin();
        let (user, password) = if same {
            (given.username(), given.password())
        } else {
            source.username = None;
            source.token = None;
            ("", None)
        };
        let _ = next.set_username(user);
        let _ = next.set_password(password);
        let next = next
            .as_str()
            .strip_suffix(INFO_REFS)
            .ok_or_else(|| bad("to something other than a repository"))?;
        source.url = remote_of(next)?.as_str().to_string();
    }
    Err(bad(&format!("more than {MAX_REDIRECTS} times")))
}

/// The `git` configuration that makes a fetch from `url` connect to a public address of its host, the one checked
/// here, so a name that resolves elsewhere by the time git connects is not followed (SEC-TLS-08): over https curl's
/// `http.curloptResolve`, over ssh a `core.sshCommand` pinned to the address that checks the host key known for the
/// name, and is the operator's own `ssh` command otherwise (of `clone`'s configuration, when there is one). A host
/// written as an address needs none; one [`public_addresses`] refuses is refused.
fn address_pins(remote: &RemoteUrl, clone: Option<&Path>) -> Result<Vec<(String, String)>, Error> {
    let addresses = public_addresses(remote)?;
    match addresses.first() {
        Some(address) if remote.host().parse::<std::net::IpAddr>().is_err() => pins_to(remote, address.ip(), clone),
        _ => Ok(Vec::new()),
    }
}

/// How long the other side of a fetch may say nothing, in seconds: a git server that plans a large pack may be silent until
/// it is done, as this server's own is.
const SILENT_SECONDS: u32 = 900;

/// `config` for a fetch that a server which stops answering does not hold for good; one that goes on slowly is not
/// ended. Over ssh the `ssh` command asks the other side every half a minute whether it is there, whatever git waits for:
/// the operator's own command (of `clone`'s configuration, when there is one) where `config` has none yet, and git's as it
/// is where that takes no such option.
fn ends_when_silent(
    remote: &RemoteUrl,
    clone: Option<&Path>,
    mut config: Vec<(String, String)>,
) -> Result<Vec<(String, String)>, Error> {
    if remote.is_web() {
        config.push(("http.lowSpeedLimit".to_string(), "1".to_string()));
        config.push(("http.lowSpeedTime".to_string(), SILENT_SECONDS.to_string()));
        return Ok(config);
    }
    if !config.iter().any(|(key, _)| key == "core.sshCommand") {
        match moqui_git::operator_ssh(clone) {
            Ok(command) => config.push(("core.sshCommand".to_string(), command)),
            Err(err) => tracing::warn!("A fetch over ssh has no time limit of its own: {err}"),
        }
    }
    let alive = " -o ConnectTimeout=30 -o ServerAliveInterval=30 -o ServerAliveCountMax=3";
    for (_, command) in config.iter_mut().filter(|(key, _)| key == "core.sshCommand") {
        command.push_str(alive);
    }
    Ok(config)
}

/// The pins of [`address_pins`] at `address`.
fn pins_to(
    remote: &RemoteUrl,
    address: std::net::IpAddr,
    clone: Option<&Path>,
) -> Result<Vec<(String, String)>, Error> {
    let host = remote.host();
    if remote.is_web() {
        let address = match address {
            std::net::IpAddr::V6(v6) => format!("[{v6}]"),
            std::net::IpAddr::V4(v4) => v4.to_string(),
        };
        Ok(vec![(
            "http.curloptResolve".to_string(),
            format!("{host}:{}:{address}", remote.port()),
        )])
    } else {
        let command = moqui_git::operator_ssh(clone)
            .and_then(|ssh| moqui_git::pinned_ssh_command(&ssh, host, remote.port(), address))
            .map_err(caught)?;
        Ok(vec![("core.sshCommand".to_string(), command)])
    }
}

/// Run the `git` command with `args` (in `dir` when given, with `target` last when given), the request's token sent as
/// an HTTP header, never kept in the clone's conf, and no prompt. Answers its output.
fn git_command(
    dir: Option<&Path>,
    request: &DeployRequest,
    args: &[&str],
    target: Option<&Path>,
) -> Result<String, Error> {
    git_command_with(dir, request, args, target, &[])
}

/// [`git_command`] with more `git` configuration, as `config` pairs (the address pins of a fetch).
fn git_command_with(
    dir: Option<&Path>,
    request: &DeployRequest,
    args: &[&str],
    target: Option<&Path>,
    config: &[(String, String)],
) -> Result<String, Error> {
    let output = git_process_with(dir, request, args, target, config)
        .and_then(|mut command| command.output())
        .map_err(|err| Error::new(format!("the clone storage needs the git command: {err}")))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(Error::new(format!(
            "git {}: {}",
            args.first().copied().unwrap_or_default(),
            String::from_utf8_lossy(&output.stderr).trim()
        )))
    }
}

/// The `Authorization` header of the request's token, if it has one: with its username, or `git`.
fn basic_authorization(request: &DeployRequest) -> Option<String> {
    use base64::Engine;
    let token = request.token.as_deref().filter(|token| !token.is_empty())?;
    let user = request
        .username
        .as_deref()
        .filter(|user| !user.is_empty())
        .unwrap_or("git");
    let basic = base64::engine::general_purpose::STANDARD.encode(format!("{user}:{token}"));
    Some(format!("Basic {basic}"))
}

/// The `git` process of [`git_command`]. The token goes in the child's environment as configuration
/// (`GIT_CONFIG_COUNT`, git 2.31), which only this user and root can read, never in its argument list, which every
/// local user can (SEC-OUT-05), and only for the scheme, host and port of the request's URL. Git LFS fetches nothing:
/// the repository's own `.lfsconfig` names where from, which no check has seen, so its files stay the pointers they
/// are, as in the other storages.
/// `config` adds more `git` configuration the same way (the address pins of a fetch).
fn git_process_with(
    dir: Option<&Path>,
    request: &DeployRequest,
    args: &[&str],
    target: Option<&Path>,
    config: &[(String, String)],
) -> std::io::Result<Command> {
    let mut command = Command::new("git");
    // a read of the clone runs nothing its config names (moqui_lib::git_read); a fetch or a merge reaches on purpose
    let reads = args.first().is_some_and(|sub| {
        matches!(
            *sub,
            "status" | "rev-parse" | "merge-base" | "diff" | "log" | "show" | "ls-files"
        )
    });
    if reads {
        moqui_lib::git_read::isolate(&mut command, dir.unwrap_or(Path::new(".")), args)?;
    } else if let Some(dir) = dir {
        command.current_dir(dir);
    }
    command.env("GIT_TERMINAL_PROMPT", "0").env("GIT_LFS_SKIP_SMUDGE", "1");
    let mut entries: Vec<(String, String)> = Vec::new();
    if let Some((key, basic)) = moqui_git::header_setting(&request.url).zip(basic_authorization(request)) {
        entries.push((key, format!("Authorization: {basic}")));
    }
    entries.extend(config.iter().cloned());
    if config.iter().any(|(key, _)| key == "core.sshCommand") {
        // git takes the environment's command before the configuration's: it is in the pinned one already
        command.env_remove("GIT_SSH_COMMAND");
    }
    if !entries.is_empty() {
        command.env("GIT_CONFIG_COUNT", entries.len().to_string());
        for (index, (key, value)) in entries.iter().enumerate() {
            command
                .env(format!("GIT_CONFIG_KEY_{index}"), key)
                .env(format!("GIT_CONFIG_VALUE_{index}"), value);
        }
    }
    if !reads {
        command.args(args);
    }
    if let Some(target) = target {
        command.arg(target);
    }
    Ok(command)
}

/// The deploy request a row was made with: its URL, branch and credentials.
fn request_of(row: &moqui_core::entity::EntityValue) -> DeployRequest {
    let optional = |field: &str| Some(text(row, field)).filter(|value| !value.is_empty());
    DeployRequest {
        url: text(row, "remoteUrl"),
        branch: text(row, "branch"),
        storage: Storage::parse(&text(row, "storage")).unwrap_or_default(),
        directory: String::new(),
        username: optional("username"),
        token: optional("accessToken"),
        // what the row kept is kept: never a one-time token, which no row stores
        one_time_credentials: false,
    }
}

/// Keep a preview's state: the component's row, `staged`, with where its files go, where they came from, and the
/// preview, which System › Components shows until the deploy. Answers where the files of a preview before it are.
fn record_staged(
    factory: &Arc<ExecutionContextFactory>,
    request: &DeployRequest,
    branch: &str,
    preview: &DeployPreview,
) -> Result<Option<PathBuf>, Error> {
    let (name, commit) = (preview.component.as_str(), preview.commit.as_str());
    let location = Path::new(&preview.location);
    let report = serde_json::to_string(preview).unwrap_or_default();
    let facade = factory.entity().ok_or_else(|| Error::new("no entity facade"))?;
    let user = moqui_core::user::session::current_user_id()
        .ok()
        .flatten()
        .unwrap_or_default();
    in_context(factory, || -> Result<Option<PathBuf>, moqui_lib::error::Error> {
        let existing = facade
            .find(DEPLOYED)?
            .condition(Condition::equals("componentName", Value::string(name)))
            .disable_authz()
            .one()?;
        let before = existing.as_ref().and_then(|row| {
            let location = component_location(name, &text(row, "location"), None).ok()?;
            staged_of(row, name, &location)
        });
        if existing
            .as_ref()
            .is_some_and(|row| !matches!(text(row, "statusId").as_str(), "DcpStaged" | "DcpRemoved" | "DcpFailed"))
        {
            return Err(refused(
                ErrorKind::Conflict,
                format!("{name} is deployed already; update it instead"),
            )
            .into());
        }
        let mut row = match existing {
            Some(row) => row,
            None => {
                let mut row = facade.make_value(DEPLOYED)?;
                row.set("componentName", Value::string(name));
                row
            }
        };
        row.set("source", Value::string("git"));
        row.set("storage", Value::string(request.storage.name()));
        row.set("location", Value::string(location.display().to_string()));
        row.set(
            "stagedDirectory",
            Path::new(&preview.staged)
                .file_name()
                .map_or(Value::Null, |staged| Value::string(staged.to_string_lossy())),
        );
        row.set(
            "gitRepositoryId",
            match request.storage {
                Storage::Clone => Value::Null,
                _ => Value::string(repository_id(name)),
            },
        );
        row.set("remoteUrl", Value::string(request.url.trim()));
        row.set("branch", Value::string(branch));
        row.set("commitId", Value::string(commit));
        // an attested deploy's fetch token is this fetch's alone (DG13): stored nowhere
        let kept = |value: &Option<String>| match value {
            Some(value) if !request.one_time_credentials => Value::string(value),
            _ => Value::Null,
        };
        row.set("username", kept(&request.username));
        row.set("accessToken", kept(&request.token));
        row.set("statusId", Value::string("DcpStaged"));
        row.set("lastReport", Value::string(report.as_str()));
        row.set("changedDate", moqui_core::service::util::now_stamp());
        row.set("changedByUserId", Value::string(user.as_str()));
        row.create_or_update(&facade)?;
        Ok(before)
    })
    .map_err(caught)
}

/// Keep what an update did: the new commit, and a history row.
fn record_update(factory: &Arc<ExecutionContextFactory>, name: &str, commit: &str, report: &LoadReport) {
    let Some(facade) = factory.entity() else {
        return;
    };
    let user = moqui_core::user::session::current_user_id()
        .ok()
        .flatten()
        .unwrap_or_default();
    let text_report = serde_json::to_string(report).unwrap_or_default();
    let now = moqui_core::service::util::now_stamp();
    let written = in_context(factory, || -> Result<(), moqui_lib::error::Error> {
        if let Some(mut row) = facade
            .find(DEPLOYED)?
            .condition(Condition::equals("componentName", Value::string(name)))
            .disable_authz()
            .one()?
        {
            if report.status == "deployed" {
                row.set("commitId", Value::string(commit));
            }
            row.set("lastReport", Value::string(text_report.as_str()));
            row.set("changedDate", now.clone());
            row.set("changedByUserId", Value::string(user.as_str()));
            row.update(&facade)?;
        }
        let mut history = facade.make_value("moqui.server.DeployedComponentHistory")?;
        history.set("componentName", Value::string(name));
        history.set("historyDate", now.clone());
        history.set("action", Value::string("update"));
        history.set("statusId", super::load::status_id(&report.status));
        history.set("commitId", Value::string(commit));
        history.set("userId", Value::string(user.as_str()));
        history.set("report", Value::string(text_report.as_str()));
        history.create(&facade)
    });
    if let Err(err) = written {
        tracing::error!("Could not record the update of component {name}: {err}");
    }
    tracing::warn!(
        target: moqui_core::live_settings::AUDIT,
        "Component {name} updated to {commit}: {} problems",
        report.problems.len()
    );
}

fn deployed_row(
    factory: &Arc<ExecutionContextFactory>,
    name: &str,
) -> Result<Option<moqui_core::entity::EntityValue>, Error> {
    let facade = factory.entity().ok_or_else(|| Error::new("no entity facade"))?;
    in_context(factory, || {
        facade.find(DEPLOYED).and_then(|find| {
            find.condition(Condition::equals("componentName", Value::string(name)))
                .disable_authz()
                .one()
        })
    })
    .map_err(caught)
}

/// The `DeployedComponent` row of `name` that [`deployed_row`] found: none is the refusal "not deployed" (`NotFound`),
/// and an error reading it (the database) stays what it was, a fault.
fn deployed(
    name: &str,
    found: Result<Option<moqui_core::entity::EntityValue>, Error>,
) -> Result<moqui_core::entity::EntityValue, Error> {
    found?.ok_or_else(|| refused(ErrorKind::NotFound, format!("{name} is not deployed")))
}

fn in_context<R>(factory: &Arc<ExecutionContextFactory>, body: impl FnOnce() -> R) -> R {
    let entered_here = ExecutionContext::with_current(|_| ())
        .is_none()
        .then(|| factory.new_context());
    let _entered = entered_here.as_ref().map(ExecutionContext::enter);
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    body()
}

fn text(row: &moqui_core::entity::EntityValue, field: &str) -> String {
    row.get(field)
        .map(moqui_lib::object::to_plain_string)
        .unwrap_or_default()
}

fn short(commit: &str) -> &str {
    commit.get(..12).unwrap_or(commit)
}

/// The `name` of a `component.xml`.
fn component_name(manifest: &[u8]) -> Result<String, Error> {
    let text = String::from_utf8_lossy(manifest);
    // what was fetched is not a component: the same branch is refused again
    let root = moqui_lib::node::MNode::parse_text("component.xml", &text)
        .map_err(|err| refused(ErrorKind::Unprocessable, err.to_string()))?;
    root.attribute("name")
        .filter(|name| !name.is_empty())
        .ok_or_else(|| refused(ErrorKind::Unprocessable, "its component.xml has no name"))
}

#[cfg(test)]
#[path = "git_tests.rs"]
mod tests;
