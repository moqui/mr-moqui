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

//! Load a component on a running server from the directory it was placed in (plans/archive/Component-Deploy.md, Phase 2):
//! found as boot finds components, checked, then loaded in an order that keeps the server consistent: its entities'
//! tables made against the new model before the model is swapped in, the component registered, the conf merged
//! again and applied, its files reloaded through the reload pipeline, the crates' caches read again, and its data
//! loaded. The components it depends on that are found and not loaded are loaded first. What it needs that cannot be live
//! (a restart-class conf change, Rust code) is named in the preview; the load can then put it in place for the next
//! start instead.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use moqui_core::context::conf_reload::{self, ConfReport};
use moqui_core::context::{ComponentInfo, ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::load_feed::{
    component_data_locations, data_types_of, demo_data_to_confirm, load_entity_data, ConfirmedLoads, LoadOptions,
};
use moqui_core::entity::{RelinkPreview, RelinkReport};
use moqui_db::model::entity_definition_paths;
use moqui_db::sql::Condition;
use moqui_lib::node::MNode;
use moqui_lib::object::Value;
use serde::Serialize;

use super::{caught, refused, Error, ErrorKind};
use crate::reload::{self, ReloadReport};

/// The data types loaded when none are asked for.
pub const DEFAULT_DATA_TYPES: [&str; 3] = ["seed", "seed-initial", "install"];
/// The key of the data files that declare no type, in a preview's counts: they load whatever types are asked for.
pub const UNTYPED: &str = "(any)";
const DEPLOYED: &str = "moqui.server.DeployedComponent";
const HISTORY: &str = "moqui.server.DeployedComponentHistory";

/// A component found in a component directory that is not loaded.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    pub name: String,
    pub version: String,
    pub location: String,
    pub depends_on: Vec<String>,
}

/// What loading a component would do, changing nothing.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadPreview {
    pub component: String,
    pub version: String,
    pub location: String,
    pub depends_on: Vec<String>,
    /// The components it depends on that are found and not loaded, in load order: a load loads them first.
    pub loads_first: Vec<String>,
    /// Why it cannot be loaded at all, now or at the next start.
    pub refusals: Vec<String>,
    /// Why it cannot be loaded now, though the next start loads it: Rust code, a cluster, components that moved.
    pub restart_reasons: Vec<String>,
    /// The conf changes its `MoquiConf.xml` makes, each with its class.
    pub conf: ConfReport,
    /// Whether a conf change waits for a restart, so loading it now leaves that part for the restart.
    pub restart_needed: bool,
    pub entities: RelinkPreview,
    /// The data files by the type they declare ([`UNTYPED`] for none).
    pub data_types: BTreeMap<String, usize>,
}

impl LoadPreview {
    /// Why a load in `mode` is refused: none when it can be loaded so.
    #[must_use]
    pub fn blocked(&self, mode: Mode) -> Vec<String> {
        let restart = match mode {
            Mode::Now => self.restart_reasons.as_slice(),
            Mode::AtRestart => &[],
        };
        self.refusals.iter().chain(restart).cloned().collect()
    }
}

/// What a load does besides what every load does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Shared {
    /// The files are a git deploy's, kept by this server: what it depends on is not loaded with it, and a cluster
    /// refuses it at the next start too, as the other members would not have the files.
    pub git: bool,
    /// Load the component's data; a cluster member applying another member's deploy does not, as the data is in the
    /// shared database already.
    pub data: bool,
    /// The component's files reach the cluster's other members (a database repository, plans/archive/Component-Deploy.md
    /// Phase 4), so a cluster does not refuse it.
    pub cluster_ok: bool,
}

impl Shared {
    /// A load on this server alone, with its data.
    pub(crate) const ALONE: Self = Self {
        git: false,
        data: true,
        cluster_ok: false,
    };
}

/// When a load applies the component.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Now: what can be live, the rest at the next start.
    Now,
    /// At the next start: recorded only; the boot loads it and its data.
    AtRestart,
}

/// One data file a load loaded.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DataFile {
    pub location: String,
    pub records: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// What a load did.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadReport {
    pub component: String,
    /// `deployed`, `pending-restart` or `failed`.
    pub status: String,
    pub preview: LoadPreview,
    /// The components it depends on that were loaded (or left for the next start) with it, in that order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub loaded_first: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entities: Option<RelinkReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conf: Option<ConfReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reload: Option<ReloadReport>,
    pub data: Vec<DataFile>,
    pub records: u64,
    pub problems: Vec<String>,
    pub millis: u64,
    /// The kind of what failed it (`status` `failed`): a refusal's (it is loaded already, a refusal of its preview,
    /// the gate), or `General` for a fault (its entities, the conf, a file that could not be moved), so the service
    /// that records its problems tells the two apart (MD5-5). Not in its JSON.
    #[serde(skip)]
    pub failure: ErrorKind,
}

impl LoadReport {
    /// A problem that fails it, with its kind ([`Self::failure`]).
    pub(crate) fn fail(&mut self, kind: ErrorKind, problem: impl Into<String>) {
        self.failure = kind;
        self.problems.push(problem.into());
    }
}

/// What a load needs besides its preview: the components with it, and the conf they make (`None` when it does not
/// merge).
struct Plan {
    preview: LoadPreview,
    component: ComponentInfo,
    components: Vec<ComponentInfo>,
    conf: Option<MNode>,
}

/// The components found in the component directories, as boot finds them, that are not loaded.
///
/// # Errors
///
/// When the conf does not merge.
pub fn scan(factory: &ExecutionContextFactory) -> Result<Vec<Found>, Error> {
    scan_all(factory).map(|(found, _)| found)
}

/// [`scan`], and the components whose `component.xml` could not be read, each named with why.
///
/// # Errors
///
/// As [`scan`].
pub fn scan_all(factory: &ExecutionContextFactory) -> Result<(Vec<Found>, Vec<String>), Error> {
    let loaded = factory.components();
    let (found, unread) = moqui_core::context::discover_readable(factory).map_err(caught)?;
    let found = found
        .into_iter()
        .filter(|info| !loaded.iter().any(|have| have.name == info.name))
        .map(|info| Found {
            name: info.name,
            version: info.version,
            location: info.location.display().to_string(),
            depends_on: info.depends_on,
        })
        .collect();
    Ok((found, unread))
}

/// What loading the component `name` would do, changing nothing.
///
/// # Errors
///
/// When it is not found, or the conf does not merge.
pub fn preview(factory: &ExecutionContextFactory, name: &str) -> Result<LoadPreview, Error> {
    plan(factory, name, None, Shared::ALONE).map(|plan| plan.preview)
}

/// [`preview`] of `staged`, a component fetched for a deploy into a directory that is not a component directory
/// (`.staging-<name>-<random>`): it goes after the loaded components, where its directory will be.
///
/// # Errors
///
/// As [`preview`].
pub fn preview_staged(factory: &ExecutionContextFactory, staged: ComponentInfo) -> Result<LoadPreview, Error> {
    preview_staged_shared(factory, staged, false)
}

/// [`preview_staged`], not refused in a cluster when `cluster_ok` (a database repository's files reach every member).
pub(crate) fn preview_staged_shared(
    factory: &ExecutionContextFactory,
    staged: ComponentInfo,
    cluster_ok: bool,
) -> Result<LoadPreview, Error> {
    let name = staged.name.clone();
    let shared = Shared {
        git: true,
        cluster_ok,
        ..Shared::ALONE
    };
    plan(factory, &name, Some(staged), shared).map(|plan| plan.preview)
}

/// The components of `found` (in load order) that `component` depends on, by themselves or through another, and that
/// are not among `loaded`.
fn unloaded_dependencies(
    found: &[ComponentInfo],
    loaded: &[ComponentInfo],
    component: &ComponentInfo,
) -> Vec<ComponentInfo> {
    let mut wanted: Vec<&str> = component.depends_on.iter().map(String::as_str).collect();
    let mut first = Vec::new();
    // each component comes after those it depends on, so one pass from the end reaches every one
    for info in found.iter().rev() {
        if wanted.contains(&info.name.as_str()) && !loaded.iter().any(|have| have.name == info.name) {
            wanted.extend(info.depends_on.iter().map(String::as_str));
            first.push(info.clone());
        }
    }
    first.reverse();
    first
}

fn plan(
    factory: &ExecutionContextFactory,
    name: &str,
    staged: Option<ComponentInfo>,
    shared: Shared,
) -> Result<Plan, Error> {
    let loaded = factory.components();
    if loaded.iter().any(|info| info.name == name) {
        return Err(refused(ErrorKind::Conflict, format!("{name} is loaded already")));
    }
    let mut first = Vec::new();
    let (component, components) = match staged {
        Some(component) => {
            let mut components = loaded.to_vec();
            components.push(component.clone());
            (component, components)
        }
        None => {
            let found = moqui_core::context::discover_again(factory).map_err(caught)?;
            let Some(component) = found.iter().find(|info| info.name == name).cloned() else {
                return Err(refused(
                    ErrorKind::NotFound,
                    format!(
                        "{name} is not found: it is not in a component directory, it is disabled or not for this \
                         instance's purpose, or a component it depends on is missing"
                    ),
                ));
            };
            if !shared.git {
                first = unloaded_dependencies(&found, &loaded, &component);
            }
            let components: Vec<ComponentInfo> = found
                .into_iter()
                .filter(|info| {
                    let here = |have: &ComponentInfo| have.name == info.name;
                    info.name == name || loaded.iter().any(here) || first.iter().any(here)
                })
                .collect();
            (component, components)
        }
    };
    let mut preview = LoadPreview {
        component: component.name.clone(),
        version: component.version.clone(),
        location: component.location.display().to_string(),
        depends_on: component.depends_on.clone(),
        loads_first: first.iter().map(|info| info.name.clone()).collect(),
        ..LoadPreview::default()
    };
    let refusals = &mut preview.refusals;
    let restart_reasons = &mut preview.restart_reasons;
    // the loaded components keep their order, so the conf merges and the artifacts override as at the next start
    let others: Vec<&str> = components
        .iter()
        .filter(|info| info.name != name && !first.iter().any(|have| have.name == info.name))
        .map(|info| info.name.as_str())
        .collect();
    let names: Vec<&str> = loaded.iter().map(|info| info.name.as_str()).collect();
    if others != names {
        restart_reasons.push(
            "the loaded components are not what the component directories hold now (one moved, was removed or is \
             ordered differently); restart to load it"
                .to_string(),
        );
    }
    for dependency in &component.depends_on {
        if !names.contains(&dependency.as_str()) && !first.iter().any(|info| &info.name == dependency) {
            refusals.push(format!(
                "it depends on {dependency}, which is not loaded; load that first"
            ));
        }
    }
    for info in first.iter().chain([&component]) {
        if has_rust(&info.location) {
            let it = if info.name == name { "it" } else { info.name.as_str() };
            restart_reasons.push(if moqui_core::native::component_linked(&info.name) {
                format!("{it} has Rust code, which the binary links and a restart loads")
            } else {
                format!("{it} has Rust code: build it into the binary (./moq build) and restart")
            });
        }
        refusals.extend(xml_problems(&info.location));
    }
    if let Some(facade) = factory.entity() {
        if !shared.cluster_ok && moqui_core::cluster::live_member_count(factory, &facade).unwrap_or(1) > 1 {
            // a directory may be in place on each member, which a restart of each then loads; a git deploy's is not
            let reasons = if shared.git { refusals } else { restart_reasons };
            reasons.push(
                "this server is in a cluster, whose other members would not have the component; restart each member \
                 instead"
                    .to_string(),
            );
        }
        let dirs = moqui_core::context::component_entity_dirs_of(factory.framework_component_dir(), &components);
        match facade.preview_relink(&dirs) {
            Ok(entities) => {
                for incompatible in &entities.incompatible {
                    preview
                        .refusals
                        .push(format!("an entity change the table check cannot make: {incompatible}"));
                }
                preview.entities = entities;
            }
            Err(err) => preview.refusals.push(err.to_string()),
        }
    }
    let conf = match conf_reload::merged_from_files(factory, &components) {
        Ok(conf) => {
            match conf_reload::preview_conf(factory, &conf) {
                Ok(report) => {
                    preview.restart_needed = report.pending_restart > 0;
                    preview.conf = report;
                }
                Err(err) => preview.refusals.push(format!("the conf: {err}")),
            }
            Some(conf)
        }
        Err(err) => {
            preview.refusals.push(format!("the conf does not merge with it: {err}"));
            None
        }
    };
    for location in component_data_locations(name, &component.location, true) {
        let path = file_of(&component, &location);
        let types = data_types_of(&path);
        if types.is_empty() {
            *preview.data_types.entry(UNTYPED.to_string()).or_default() += 1;
        }
        for kind in types {
            *preview.data_types.entry(kind).or_default() += 1;
        }
    }
    Ok(Plan {
        preview,
        component,
        components,
        conf,
    })
}

/// Load the component `name`: with [`Mode::Now`] what can be live is applied and its data loaded, with
/// [`Mode::AtRestart`] it is recorded and the next start loads it and its data. `data_types` empty is
/// [`DEFAULT_DATA_TYPES`]. What it depends on that is not loaded is loaded before it, with the default types whatever
/// `data_types` says, each with a row of its own; the first that fails ends the load. Runs holding the reload lock, so no
/// other reload runs beside it.
pub fn load(factory: &Arc<ExecutionContextFactory>, name: &str, mode: Mode, data_types: &[String]) -> LoadReport {
    load_shared(factory, name, mode, data_types, Shared::ALONE)
}

/// [`load`] with what `shared` says: a database repository's deploy, or a cluster member applying another's.
pub(crate) fn load_shared(
    factory: &Arc<ExecutionContextFactory>,
    name: &str,
    mode: Mode,
    data_types: &[String],
    shared: Shared,
) -> LoadReport {
    let started = std::time::Instant::now();
    let data_types: Vec<String> = if data_types.is_empty() {
        DEFAULT_DATA_TYPES.iter().map(|kind| (*kind).to_string()).collect()
    } else {
        data_types.to_vec()
    };
    reload::with_reload_lock(factory, || {
        let mut first = Vec::new();
        // the whole of it is checked before the first of what it depends on is loaded; a preview that fails, or that
        // refuses, is the load's own answer below
        if let Ok(preview) = plan(factory, name, None, shared).map(|plan| plan.preview) {
            if preview.blocked(mode).is_empty() {
                first = preview.loads_first;
            }
        }
        let mut loaded_first = Vec::new();
        let mut problems = Vec::new();
        for dependency in first {
            let done = load_recorded(
                factory,
                &dependency,
                mode,
                &DEFAULT_DATA_TYPES.map(String::from),
                shared,
            );
            problems.extend(done.problems.iter().map(|problem| format!("{dependency}: {problem}")));
            if done.status == "failed" {
                return LoadReport {
                    component: name.to_string(),
                    status: "failed".to_string(),
                    loaded_first,
                    problems,
                    failure: done.failure,
                    millis: millis_since(started),
                    ..LoadReport::default()
                };
            }
            loaded_first.push(dependency);
        }
        let mut report = load_recorded(factory, name, mode, &data_types, shared);
        report.loaded_first = loaded_first;
        report.problems.splice(0..0, problems);
        report.millis = millis_since(started);
        report
    })
}

fn millis_since(started: std::time::Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// [`load_held`], and what it did kept in the component's row and history.
fn load_recorded(
    factory: &Arc<ExecutionContextFactory>,
    name: &str,
    mode: Mode,
    data_types: &[String],
    shared: Shared,
) -> LoadReport {
    let started = std::time::Instant::now();
    let mut report = load_held(factory, name, mode, data_types, shared);
    report.millis = millis_since(started);
    // a cluster member applying another member's deploy leaves the shared row as that member wrote it
    if shared.data {
        record(factory, &report, "load", data_types);
    }
    report
}

fn load_held(
    factory: &Arc<ExecutionContextFactory>,
    name: &str,
    mode: Mode,
    data_types: &[String],
    shared: Shared,
) -> LoadReport {
    let mut report = LoadReport {
        component: name.to_string(),
        status: "failed".to_string(),
        ..LoadReport::default()
    };
    let plan = match plan(factory, name, None, shared) {
        Ok(plan) => plan,
        Err(err) => {
            report.fail(err.kind(), err.to_string());
            return report;
        }
    };
    report.preview = plan.preview.clone();
    let blocked = plan.preview.blocked(mode);
    if !blocked.is_empty() {
        report.failure = ErrorKind::Conflict;
        report.problems.extend(blocked);
        return report;
    }
    if mode == Mode::AtRestart {
        report.status = "pending-restart".to_string();
        return report;
    }
    if plan.conf.is_none() {
        report.fail(ErrorKind::Conflict, "the conf does not merge with it");
        return report;
    }
    let previous = factory.components();
    // 1. its entities: the tables made against the new model, then the model swapped in; a failure changes nothing
    if let Some(facade) = factory.entity() {
        let dirs = moqui_core::context::component_entity_dirs_of(factory.framework_component_dir(), &plan.components);
        let entity_files = entity_files(&plan.component.location);
        if !plan.preview.entities.added.is_empty() || !plan.preview.entities.changed.is_empty() {
            match facade.relink_components(Some(dirs), &entity_files) {
                Ok(relinked) => report.entities = Some(relinked),
                Err(err) => {
                    report.fail(ErrorKind::of(&err), format!("its entities: {err}"));
                    return report;
                }
            }
        }
    }
    // 2. the component registered, its `component://` root first
    factory.replace_components(plan.components.clone());
    // 3. the conf merged again with it, what can be live applied: merged now, with the component registered, under the
    // lock a setting set while running holds, so one set since the preview is not undone (plans/archive/Runtime-Config.md §8.2)
    match conf_reload::apply(factory) {
        Ok(applied) => {
            report.problems.extend(applied.problems.iter().cloned());
            report.conf = Some(applied);
        }
        Err(err) => {
            report.fail(ErrorKind::of(&err), format!("the conf: {err}"));
            roll_back(factory, &previous);
            return report;
        }
    }
    // 4. its files through the reload pipeline: services, ECA rules, REST, screens and what they read, skills
    let paths = reload_files(&plan.component.location);
    let reloaded = reload::reload_paths_held(factory, &paths);
    for file in &reloaded.files {
        for problem in &file.problems {
            report.problems.push(format!("{}: {}", problem.path, problem.message));
        }
    }
    report.reload = Some(reloaded);
    #[cfg(feature = "watch")]
    crate::watch::watch_component(factory, &plan.component.location);
    moqui_core::extension::artifacts_changed(factory);
    index_rest(factory, &plan.component.location, &paths);
    reload::clear_restart_note(factory, name);
    // 5. its data, each file on its own (a cluster member applying another member's deploy has it already)
    let (data, records) = if shared.data {
        load_data(factory, &plan.component, data_types)
    } else {
        (Vec::new(), 0)
    };
    report.problems.extend(
        data.iter()
            .filter_map(|file| file.error.as_ref().map(|error| format!("{}: {error}", file.location))),
    );
    report.data = data;
    report.records = records;
    report.status = "deployed".to_string();
    tracing::warn!(
        target: moqui_core::live_settings::AUDIT,
        "Component {name} loaded on the running server: {} records loaded, {} problems",
        report.records,
        report.problems.len()
    );
    report
}

/// Read into the artifact index what the reload of `reloaded` did not tell it of: the entity definitions, data files,
/// specs and conf of the component at `location`.
fn index_rest(factory: &Arc<ExecutionContextFactory>, location: &Path, reloaded: &[PathBuf]) {
    if !crate::index::is_built(factory) {
        return;
    }
    let mut rest = files_under(location);
    rest.retain(|file| !reloaded.contains(file));
    if let Err(err) = crate::index::update_files(factory, &rest) {
        tracing::error!("Artifact index: the files of the component loaded were not read: {err}");
    }
}

/// Whether the component at `location` has Rust code: a `Cargo.toml`, or `.rs` files in its `src/`.
fn has_rust(location: &Path) -> bool {
    location.join("Cargo.toml").is_file()
        || std::fs::read_dir(location.join("src")).is_ok_and(|entries| {
            entries
                .flatten()
                .any(|entry| entry.path().extension().is_some_and(|ext| ext == "rs"))
        })
}

/// Put back the components and the entity model there were before a load that failed after it registered the
/// component. Tables it made stay; they are additive.
fn roll_back(factory: &ExecutionContextFactory, previous: &[ComponentInfo]) {
    factory.replace_components(previous.to_vec());
    if let Some(facade) = factory.entity() {
        let dirs = moqui_core::context::component_entity_dirs_of(factory.framework_component_dir(), previous);
        if let Err(err) = facade.relink_components(Some(dirs), &[]) {
            tracing::error!("Could not put the entity model back after a failed component load: {err}");
        }
    }
}

/// Load the data files of `component` of `data_types`, each in its own transaction; a file that fails is reported and
/// the rest go on. Then the search indexes of new documents are built.
fn load_data(
    factory: &Arc<ExecutionContextFactory>,
    component: &ComponentInfo,
    data_types: &[String],
) -> (Vec<DataFile>, u64) {
    let mut out = Vec::new();
    let mut records = 0;
    let Some(facade) = factory.entity() else {
        return (out, records);
    };
    let options = LoadOptions {
        data_types: data_types.to_vec(),
        ..LoadOptions::default()
    };
    let seed = data_types.iter().any(|kind| kind == "seed");
    in_context(factory, || {
        for location in component_data_locations(&component.name, &component.location, seed) {
            match load_entity_data(&facade, &location, &options) {
                Ok(result) => {
                    records += result.records;
                    let error = (!result.failures.is_empty())
                        .then(|| format!("{} files failed to load", result.failures.len()));
                    out.push(DataFile {
                        location,
                        records: result.records,
                        error,
                    });
                }
                Err(err) => {
                    let text = moqui_core::entity::load_feed::error_chain(&err);
                    tracing::error!(
                        "Component data: skipping to the next file after an error loading {location}: {text}"
                    );
                    out.push(DataFile {
                        location,
                        records: 0,
                        error: Some(text),
                    });
                }
            }
        }
        moqui_core::search::index_feeds_on_start_empty();
    });
    (out, records)
}

/// Run `body` in the entered context, or a new one, with authorization off.
fn in_context<R>(factory: &Arc<ExecutionContextFactory>, body: impl FnOnce() -> R) -> R {
    let entered_here = ExecutionContext::with_current(|_| ())
        .is_none()
        .then(|| factory.new_context());
    let _entered = entered_here.as_ref().map(ExecutionContext::enter);
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    body()
}

/// At the start, load the data of the components a load left for the next start, now that the boot loaded them.
pub fn load_pending(factory: &Arc<ExecutionContextFactory>) {
    let Some(facade) = factory.entity() else {
        return;
    };
    let pending = in_context(factory, || {
        facade
            .find(DEPLOYED)
            .and_then(|find| {
                find.condition(Condition::equals("statusId", status_id("pending-restart")))
                    .disable_authz()
                    .list()
            })
            .map(|list| list.into_values())
    });
    let loaded = factory.components();
    let pending = match pending {
        Ok(mut pending) => {
            // in load order, so the data of a component is there before that of one that depends on it
            pending.sort_by_key(|row| {
                let name = text(row, "componentName");
                loaded.iter().position(|info| info.name == name)
            });
            pending
        }
        Err(err) => {
            tracing::warn!("Could not read the components waiting for this start: {err}");
            return;
        }
    };
    for row in pending {
        let name = text(&row, "componentName");
        let Some(component) = loaded.iter().find(|info| info.name == name) else {
            tracing::warn!("Component {name} was left for this start, but it is not loaded; see System › Components");
            continue;
        };
        let types: Vec<String> = text(&row, "dataTypes")
            .split(',')
            .map(str::trim)
            .filter(|kind| !kind.is_empty())
            .map(str::to_string)
            .collect();
        // a load that recorded demo data here had it confirmed (`demo_data_warning`)
        let _confirmed = ConfirmedLoads::enter();
        let (data, records) = load_data(factory, component, &types);
        let failed = data.iter().filter(|file| file.error.is_some()).count();
        tracing::info!("Component {name}: loaded its data at this start, {records} records, {failed} files failed");
        let report = LoadReport {
            component: name,
            status: "deployed".to_string(),
            data,
            records,
            ..LoadReport::default()
        };
        record(factory, &report, "data", &types);
    }
}

/// At a start, a component that loads only on some instance purposes (`component.xml` `purpose`: Dev AIDE, the example
/// and demo components on `dev`) whose seed data is not in this database: one a purpose switched on for a database made
/// without it (the desktop app's Developer tools on a node made in production). A boot loads data only into an empty
/// database, so on a dev instance its seed, seed-initial and install data load now, each file on its own; elsewhere it
/// is only named, for System › Components › Load Data, since data comes to a production database only by hand. Whether
/// the seed is there is the first record of its first seed file ([`seed_present`]), so a database that has it,
/// whatever loaded it, loads nothing again.
pub fn load_new_purpose_components(factory: &Arc<ExecutionContextFactory>) {
    let dev = moqui_core::context::conf_env::instance_purpose() == "dev";
    let components = factory.components();
    let restricted = components.iter().filter(|component| component.is_restricted());
    for component in restricted {
        if seed_present(factory, component) != Some(false) {
            continue;
        }
        if !dev {
            tracing::warn!(
                "Component {} is loaded but its seed data is not in this database; load it with System › Components › \
                 Load Data (or `moqui load components={}`)",
                component.name,
                component.name
            );
            continue;
        }
        let types: Vec<String> = DEFAULT_DATA_TYPES.iter().map(|kind| (*kind).to_string()).collect();
        let (data, records) = load_data(factory, component, &types);
        let failed = data.iter().filter(|file| file.error.is_some()).count();
        tracing::warn!(
            "Component {}: its seed data was not in this database, so its data of {} loaded at this start (a dev \
             instance), {records} records, {failed} files failed",
            component.name,
            types.join(",")
        );
    }
}

/// Whether the first record of `component`'s first seed data file (`data/`, XML) is in the database, by its primary
/// key. None when that cannot be told: no such file, a record without its whole key, or a find that fails (a key that
/// is not text); a caller then takes the data as there.
pub fn seed_present(factory: &Arc<ExecutionContextFactory>, component: &ComponentInfo) -> Option<bool> {
    let facade = factory.entity()?;
    let locations =
        moqui_core::entity::load_feed::data_directory_locations(&component.name, &component.location.join("data"));
    let first = locations
        .into_iter()
        .map(|location| file_of(component, &location))
        .filter(|path| path.extension().is_some_and(|ext| ext == "xml"))
        .find(|path| data_types_of(path).iter().any(|kind| kind == "seed"))?;
    let text = moqui_lib::vfs::read_to_string(&first).ok()?;
    let root = MNode::parse_text(&first.to_string_lossy(), &text).ok()?;
    let record = root.children().into_iter().next()?;
    let entity = record.name();
    in_context(factory, || {
        let keys = moqui_core::entity::cache::pk_field_names(&facade, &entity).ok()?;
        let mut find = facade.find(&entity).ok()?.disable_authz();
        for key in keys.iter() {
            find = find.condition(Condition::equals(key.as_str(), Value::string(record.attribute(key)?)));
        }
        find.count().ok().map(|count| count > 0)
    })
}

/// The warning that has to be confirmed before data of `data_types` of the component `name` loads into a production
/// instance: it has demo data, whose accounts are named. `None` when there is nothing to confirm. The files of a
/// component that a deploy only staged are not read: its demo data then fails to load, file by file, until a load of it
/// is confirmed.
pub fn demo_data_warning(factory: &Arc<ExecutionContextFactory>, name: &str, data_types: &[String]) -> Option<String> {
    if !data_types.iter().any(|kind| kind == "demo") {
        return None;
    }
    let facade = factory.entity()?;
    let loaded = factory.components();
    let component = loaded.iter().find(|info| info.name == name).cloned().or_else(|| {
        let found = moqui_core::context::discover_again(factory).ok()?;
        found.into_iter().find(|info| info.name == name)
    })?;
    let options = LoadOptions {
        data_types: data_types.to_vec(),
        ..LoadOptions::default()
    };
    let survey = demo_data_to_confirm(&options, || {
        for location in component_data_locations(name, &component.location, true) {
            // a file that does not read is reported by the load
            let _ = load_entity_data(&facade, &file_of(&component, &location).display().to_string(), &options);
        }
        Ok(())
    });
    survey.ok().flatten().map(|survey| survey.warning())
}

/// Load the data files of `data_types` (seed, seed-initial and install when empty) of the loaded component `name`
/// again, each file on its own; a rerun is safe. A component a deploy loaded gets a `data` history row.
///
/// # Errors
///
/// When `name` is not loaded.
pub fn load_component_data(
    factory: &Arc<ExecutionContextFactory>,
    name: &str,
    data_types: &[String],
) -> Result<LoadReport, Error> {
    let started = std::time::Instant::now();
    let loaded = factory.components();
    let component = loaded
        .iter()
        .find(|info| info.name == name)
        .ok_or_else(|| refused(ErrorKind::NotFound, format!("{name} is not loaded")))?;
    let types: Vec<String> = if data_types.is_empty() {
        DEFAULT_DATA_TYPES.iter().map(|kind| (*kind).to_string()).collect()
    } else {
        data_types.to_vec()
    };
    let (data, records) = load_data(factory, component, &types);
    let problems: Vec<String> = data
        .iter()
        .filter_map(|file| file.error.as_ref().map(|error| format!("{}: {error}", file.location)))
        .collect();
    let report = LoadReport {
        component: name.to_string(),
        status: "deployed".to_string(),
        data,
        records,
        problems,
        millis: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        ..LoadReport::default()
    };
    if deployed(factory, name) {
        record(factory, &report, "data", &types);
    }
    tracing::warn!(
        target: moqui_core::live_settings::AUDIT,
        "Component {name}: data of {} loaded again, {} records, {} problems",
        types.join(","),
        report.records,
        report.problems.len()
    );
    Ok(report)
}

/// Whether a load or deploy recorded the component `name` (a `DeployedComponent` row).
fn deployed(factory: &Arc<ExecutionContextFactory>, name: &str) -> bool {
    let Some(facade) = factory.entity() else {
        return false;
    };
    in_context(factory, || {
        facade.find(DEPLOYED).and_then(|find| {
            find.condition(Condition::equals("componentName", Value::string(name)))
                .disable_authz()
                .one()
        })
    })
    .is_ok_and(|row| row.is_some())
}

/// The `statusId` of a deployed component for the word a report says it by: `pending-restart` is `DcpPendingRestart`.
pub(crate) fn status_id(word: &str) -> Value {
    let name: String = word
        .split('-')
        .map(|part| {
            let mut letters = part.chars();
            let first: String = letters
                .next()
                .map(|letter| letter.to_ascii_uppercase())
                .into_iter()
                .collect();
            first + letters.as_str()
        })
        .collect();
    Value::string(format!("Dcp{name}"))
}

/// The changes of the working clone at `location` that a remove would set aside: `git status --porcelain` lines and
/// commits not on its upstream. Empty for a clean clone, or when `git` cannot tell.
fn clone_changes(location: &Path) -> Vec<String> {
    let git = |args: &[&str]| {
        let mut command = std::process::Command::new("git");
        // a read of the clone: nothing its config names runs (moqui_lib::git_read)
        moqui_lib::git_read::isolate(&mut command, location, args)
            .and_then(|()| command.env("GIT_TERMINAL_PROMPT", "0").output())
            .ok()
            .filter(|output| output.status.success())
            .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
            .unwrap_or_default()
    };
    let mut changes: Vec<String> = git(&["status", "--porcelain"])
        .lines()
        .map(|line| line.trim().to_string())
        .filter(|line| !line.is_empty())
        .collect();
    let ahead = git(&["rev-list", "--count", "@{upstream}..HEAD"]);
    if let Ok(count) = ahead.trim().parse::<u64>() {
        if count > 0 {
            changes.push(format!("{count} commits not pushed"));
        }
    }
    changes
}

/// A component name as a directory and a repository id may hold it.
///
/// # Errors
///
/// When it is empty, longer than 100, starts with `.` or has a character other than a letter, digit, `-`, `_` or `.`.
pub(crate) fn check_name(name: &str) -> Result<(), Error> {
    let good = !name.is_empty()
        && name.len() <= 100
        && !name.starts_with('.')
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'));
    if good {
        Ok(())
    } else {
        Err(refused(
            ErrorKind::BadRequest,
            format!("{name:?} is not a component name a deploy takes"),
        ))
    }
}

/// The directory of the deployed component `name` as its row's `location` names it, which a removal moves aside and a
/// deploy stages beside: only a directory under a `components` directory, named for the component or the one the
/// component was found at (`known`: a component's directory may have another name), for a name a deploy takes. A row
/// that names another directory (the runtime's `conf` or `db`, another component) is refused, so a row written some
/// other way moves nothing (SEC-TLS-104).
///
/// # Errors
///
/// When `name` is not a component name or `location` is not such a directory.
pub(crate) fn component_location(name: &str, location: &str, known: Option<&Path>) -> Result<PathBuf, Error> {
    check_name(name)?;
    let path = PathBuf::from(location);
    let named = path.file_name().is_some_and(|file| file == std::ffi::OsStr::new(name))
        || known.is_some_and(|known| known == path);
    let normal = path.components().all(|part| {
        matches!(
            part,
            std::path::Component::Normal(_) | std::path::Component::RootDir | std::path::Component::Prefix(_)
        )
    });
    let under_components = path.ancestors().skip(1).any(|ancestor| {
        ancestor
            .file_name()
            .is_some_and(|file| file == std::ffi::OsStr::new("components"))
    });
    if named && normal && under_components {
        Ok(path)
    } else {
        // the row is this server's own record, not what the caller sent: a fault
        Err(Error::new(format!(
            "the deployed component {name} names the directory {location:?}, which is not its own under a components \
             directory"
        )))
    }
}

/// [`component_location`] for a deployed component, which may be in a directory of another name: where it is loaded,
/// or found in a component directory, whatever that directory's name.
///
/// # Errors
///
/// As [`component_location`].
pub(crate) fn deployed_location(
    factory: &Arc<ExecutionContextFactory>,
    name: &str,
    location: &str,
) -> Result<PathBuf, Error> {
    let known = factory
        .components()
        .iter()
        .find(|component| component.name == name)
        .map(|component| component.location.clone())
        .or_else(|| {
            moqui_core::context::discover_again(factory)
                .ok()?
                .into_iter()
                .find(|component| component.name == name)
                .map(|component| component.location)
        });
    component_location(name, location, known.as_deref())
}

/// What [`remove`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Removed {
    /// Its directory was moved here (empty when it had none).
    MovedTo(String),
    /// Nothing: it is a working clone with these changes, and the remove was not confirmed.
    Dirty(Vec<String>),
}

/// Mark the component `name` loaded by a deploy as removed and move its directory aside (`.removed/` beside it), so
/// the next start leaves it out. What it loaded stays until then; its tables and data stay after. A working clone with
/// changes is left as it is unless `confirm_dirty`: [`Removed::Dirty`] names them. Files of it that are still staged are
/// deleted.
///
/// # Errors
///
/// When it was not loaded by a deploy, or its directory cannot be moved.
pub fn remove(factory: &Arc<ExecutionContextFactory>, name: &str, confirm_dirty: bool) -> Result<Removed, Error> {
    let Some(facade) = factory.entity() else {
        return Err(Error::new("no entity facade"));
    };
    // no deploy or update of it comes between
    #[cfg(feature = "git")]
    let _lock = super::git::component_lock(factory, name)?;
    let row = in_context(factory, || {
        facade.find(DEPLOYED).and_then(|find| {
            find.condition(Condition::equals("componentName", Value::string(name)))
                .disable_authz()
                .one()
        })
    })
    .map_err(caught)?
    .ok_or_else(|| {
        refused(
            ErrorKind::NotFound,
            format!("{name} was not loaded by a deploy; take it out of its component directory instead"),
        )
    })?;
    let status = text(&row, "statusId");
    if status == "DcpRemoved" {
        return Err(refused(
            ErrorKind::Conflict,
            format!("{name} is removed already: take what stands in its component directory out of there yourself"),
        ));
    }
    let location = deployed_location(factory, name, &text(&row, "location"))?;
    // one that was only staged, or whose files are back there after a deploy that failed, has nothing in place: what
    // stands there is not its own
    #[cfg(feature = "git")]
    let staged_files = super::git::staged_of(&row, name, &location).is_some_and(|staged| staged.is_dir());
    #[cfg(not(feature = "git"))]
    let staged_files = false;
    let staged = status == "DcpStaged" || (status == "DcpFailed" && staged_files);
    if text(&row, "storage") == "clone" && !staged && location.is_dir() && !confirm_dirty {
        let changes = clone_changes(&location);
        if !changes.is_empty() {
            return Ok(Removed::Dirty(changes));
        }
    }
    #[cfg(feature = "git")]
    super::git::drop_staged(&row, name, &location);
    let moved = if location.is_dir() && !staged {
        let parent = location.parent().map_or_else(|| PathBuf::from("."), Path::to_path_buf);
        let aside = parent
            .join(".removed")
            .join(format!("{name}-{}", moqui_core::service::util::now_millis()));
        std::fs::create_dir_all(aside.parent().unwrap_or(&parent)).map_err(caught)?;
        std::fs::rename(&location, &aside)
            .map_err(|err| Error::new(format!("could not move {}: {err}", location.display())))?;
        aside.display().to_string()
    } else {
        String::new()
    };
    let report = LoadReport {
        component: name.to_string(),
        status: "removed".to_string(),
        ..LoadReport::default()
    };
    record(factory, &report, "remove", &[]);
    forget_token(factory, &facade, name, &text(&row, "gitRepositoryId"));
    tracing::warn!(target: moqui_core::live_settings::AUDIT, "Component {name} removed; it is left out at the next start");
    Ok(Removed::MovedTo(moved))
}

/// Delete the access token kept for the fetches of the component `name`, on its row and on that of its repository: nothing
/// fetches it any more. One that is not deleted is logged by the row it is on.
pub(super) fn forget_token(
    factory: &Arc<ExecutionContextFactory>,
    facade: &moqui_core::entity::EntityFacade,
    name: &str,
    repository_id: &str,
) {
    let rows = [
        (DEPLOYED, "componentName", name),
        ("moqui.resource.GitRepository", "repositoryId", repository_id),
    ];
    for (entity, key, value) in rows.into_iter().filter(|(_, _, value)| !value.is_empty()) {
        let cleared = in_context(factory, || {
            facade
                .find(entity)?
                .condition(Condition::equals(key, Value::string(value)))
                .disable_authz()
                .update_all([("accessToken".to_string(), Value::Null)])
        });
        if let Err(err) = cleared {
            tracing::error!(
                "The access token of the removed component {name} was not deleted from {entity} {value}: {err}"
            );
        }
    }
}

/// Keep what a load did: the component's row and a history row. A failure is logged.
fn record(factory: &Arc<ExecutionContextFactory>, report: &LoadReport, action: &str, data_types: &[String]) {
    let Some(facade) = factory.entity() else {
        return;
    };
    let user = moqui_core::user::session::current_user_id()
        .ok()
        .flatten()
        .unwrap_or_default();
    let text = serde_json::to_string(report).unwrap_or_default();
    let now = moqui_core::service::util::now_stamp();
    let written = in_context(factory, || -> Result<(), moqui_lib::error::Error> {
        let existing = facade
            .find(DEPLOYED)?
            .condition(Condition::equals(
                "componentName",
                Value::string(report.component.as_str()),
            ))
            .disable_authz()
            .one()?;
        // a load refused before it changed anything leaves no row of its own
        if existing.is_none() && report.status == "failed" {
            return Ok(());
        }
        let mut row = match existing {
            Some(row) => row,
            None => {
                let mut row = facade.make_value(DEPLOYED)?;
                row.set("componentName", Value::string(report.component.as_str()));
                row.set("source", Value::string("directory"));
                row.set("location", Value::string(report.preview.location.as_str()));
                row
            }
        };
        if action != "data" && action != "remove" {
            row.set("dataTypes", Value::string(data_types.join(",")));
        }
        if action == "remove" {
            row.set("stagedDirectory", Value::Null);
        }
        row.set("statusId", status_id(&report.status));
        row.set("lastReport", Value::string(text.as_str()));
        row.set("changedDate", now.clone());
        row.set("changedByUserId", Value::string(user.as_str()));
        row.create_or_update(&facade)?;
        let mut history = facade.make_value(HISTORY)?;
        history.set("componentName", Value::string(report.component.as_str()));
        history.set("historyDate", now.clone());
        history.set("action", Value::string(action));
        history.set("statusId", status_id(&report.status));
        history.set("userId", Value::string(user.as_str()));
        history.set("report", Value::string(text.as_str()));
        history.create(&facade)?;
        Ok(())
    });
    if let Err(err) = written {
        tracing::error!("Could not record the {action} of component {}: {err}", report.component);
    }
}

fn text(row: &moqui_core::entity::EntityValue, field: &str) -> String {
    row.get(field)
        .map(moqui_lib::object::to_plain_string)
        .unwrap_or_default()
}

/// The file a `component://name/...` location of `component` names, before the component is registered.
fn file_of(component: &ComponentInfo, location: &str) -> PathBuf {
    let prefix = format!("component://{}/", component.name);
    location
        .strip_prefix(&prefix)
        .map_or_else(|| PathBuf::from(location), |relative| component.location.join(relative))
}

/// The component's entity definition files, for the relink's table check.
fn entity_files(location: &Path) -> Vec<PathBuf> {
    let directory = location.join("entity");
    if !moqui_lib::vfs::is_dir(&directory) {
        return Vec::new();
    }
    entity_definition_paths(&directory).unwrap_or_else(|err| {
        tracing::error!(error = %err, "Could not list entity files for component deployment");
        Vec::new()
    })
}

/// The component's files the reload pipeline takes: all but its conf and `component.xml` (the load applies those),
/// its entity definitions (relinked first), its data (loaded last), its Rust code and its tests.
fn reload_files(location: &Path) -> Vec<PathBuf> {
    let mut files = files_under(location);
    files.retain(|file| {
        let Ok(relative) = file.strip_prefix(location) else {
            return false;
        };
        let text = relative.to_string_lossy().replace('\\', "/");
        let top = text.split('/').next().unwrap_or("");
        let entity_definition = top == "entity" && text.ends_with(".xml") && !text.ends_with(".eecas.xml");
        !(text == "component.xml"
            || text == "MoquiConf.xml"
            || text == "Cargo.toml"
            || text.ends_with(".rs")
            || entity_definition
            || matches!(top, "data" | "test" | "src" | "target"))
    });
    files
}

/// Every file under `dir`, but in hidden directories (`.git`) and `node_modules`.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                if !name.starts_with('.') && name != "node_modules" {
                    pending.push(path);
                }
            } else {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

/// The XML files of the component's artifacts that do not parse, each as a refusal.
fn xml_problems(location: &Path) -> Vec<String> {
    let mut problems = Vec::new();
    let mut files = files_under(location);
    files.retain(|file| {
        file.extension().is_some_and(|ext| ext == "xml")
            && file.strip_prefix(location).is_ok_and(|relative| {
                let top = relative
                    .iter()
                    .next()
                    .map(|part| part.to_string_lossy().to_string())
                    .unwrap_or_default();
                !matches!(top.as_str(), "data" | "test" | "target")
            })
    });
    for file in files {
        if let Err(err) = MNode::parse_file(&file) {
            problems.push(format!("{} does not parse: {err}", file.display()));
        }
    }
    problems
}

#[cfg(test)]
#[path = "load_tests.rs"]
mod tests;
