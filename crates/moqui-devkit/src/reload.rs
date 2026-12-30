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

//! Reload what changed files define (plans/archive/design-dev-aide.md 6.1 and 6.2, F3, F4, F6).
//!
//! [`reload_paths`] classifies each path by its component, its directory and its name, groups the paths by kind and
//! reloads the kinds in dependency order (entities, services, ECA rules, REST, screens and the files they read,
//! skills), each kind once and each on its own: a failure is a problem of its file and the rest go on. A service, ECA
//! or REST file that does not parse keeps the definitions loaded before, with the parse error as its problem. Entity
//! files relink the model (F5), a conf file goes to the conf reload (the parts it cannot apply live wait for a
//! restart), and a `component.xml` or Rust change takes a restart or a rebuild, which the report says. The
//! dev-aide's save and the file watcher call it; the last reports are kept for the reload log and agents.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use moqui_lib::node::MNode;
use moqui_lib::sync::lock;
use serde::Serialize;

use crate::Problem;
use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::service::EcaRuleCounts;

/// How many reports a factory keeps (the Workspace's reload log, the agents' `check` with no file).
const KEPT_REPORTS: usize = 200;

/// The kind of artifact a changed file holds, by its place in its component and its name.
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "kebab-case")]
pub enum ArtifactKind {
    Entity,
    Service,
    Seca,
    Eeca,
    Rest,
    Screen,
    ScreenExtend,
    /// A file a screen reads: a `.qvue`, `.qjs` or `.tui.json`, a `render-mode text` file, a widget template.
    ScreenText,
    Script,
    Skill,
    Data,
    /// `component.xml`, `MoquiConf.xml` or the runtime conf: the conf reloads what can be live, the rest and a
    /// `component.xml` take a restart.
    Conf,
    /// Rust source or a `Cargo.toml`: a rebuild.
    Rust,
    /// webroot JavaScript and CSS: the open pages reload.
    Client,
    /// An XML file of a component's HEMP set (`hemp/story/FulfilOrder.xml`, plans/archive/Dev-HEMP.md §3): nothing
    /// reloads, the artifact index reads it again.
    Hemp,
    /// A board of a component's HEMP set: Excalidraw JSON in `hemp/board/`, or a layout sketch in `hemp/outline/`.
    Board,
    /// A page of a component's documentation (`docs/**/*.md`, but plans): nothing reloads, the artifact index reads its
    /// HEMP tags again.
    Doc,
    Other,
}

impl ArtifactKind {
    /// The order kinds reload in, so a screen never loads before the field or service it uses.
    fn order(self) -> u8 {
        match self {
            Self::Conf | Self::Rust => 0,
            Self::Entity => 1,
            Self::Service => 2,
            Self::Seca | Self::Eeca => 3,
            Self::Rest => 4,
            Self::Screen | Self::ScreenExtend | Self::ScreenText | Self::Script => 5,
            Self::Skill => 6,
            Self::Data | Self::Client | Self::Hemp | Self::Board | Self::Doc | Self::Other => 7,
        }
    }
}

/// What a reload did for one file.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileReload {
    pub path: String,
    /// The component the file is in, when it is in one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub component: Option<String>,
    pub kind: ArtifactKind,
    /// One line: what was reloaded, or what is needed.
    pub summary: String,
    /// Definitions the file added (services).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub added: Vec<String>,
    /// Definitions the file no longer has.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<Problem>,
    /// The DDL a change ran (an entity file's table check).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ddl: Vec<String>,
    /// The change takes a restart to apply.
    pub restart: bool,
    /// The change takes a rebuild (`./moq build`) and a restart.
    pub rebuild: bool,
}

/// What one call of [`reload_paths`] did.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReloadReport {
    /// When it ran, in epoch milliseconds.
    pub at: i64,
    pub millis: u64,
    pub files: Vec<FileReload>,
    /// Some file needs a restart.
    pub restart: bool,
    /// Some file needs a rebuild.
    pub rebuild: bool,
    /// webroot JavaScript or CSS changed: the open pages should reload.
    pub client_reload: bool,
    /// Every changed path given, as `files` names them, those of no known kind and those outside every component among
    /// them (a plan, a Rust source): the open editor tabs of them take the new text (the dev-aide's `DevReload`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub changed: Vec<String>,
}

impl ReloadReport {
    /// Every problem of every file.
    pub fn problems(&self) -> impl Iterator<Item = &Problem> {
        self.files.iter().flat_map(|file| file.problems.iter())
    }

    /// One line for the log: the files and their summaries.
    #[must_use]
    pub fn summary(&self) -> String {
        let files: Vec<String> = self
            .files
            .iter()
            .map(|file| format!("{} ({})", short_name(&file.path), file.summary))
            .collect();
        format!("{} in {} ms", files.join("; "), self.millis)
    }
}

type Listener = Arc<dyn Fn(&Arc<ExecutionContextFactory>, &ReloadReport) + Send + Sync>;

#[derive(Default)]
struct Reloads {
    reports: Mutex<VecDeque<Arc<ReloadReport>>>,
    listeners: Mutex<Vec<Listener>>,
    /// One reload at a time: a save and the watcher seeing that save do not rebuild the registry at once.
    running: Mutex<()>,
    /// Each path reloaded with its modified time then, so the watcher does not reload again what a save reloaded.
    handled: Mutex<std::collections::HashMap<PathBuf, Option<std::time::SystemTime>>>,
}

/// Whether `path` was reloaded as it is on disk now (by a save), so the watcher's event for that write is not reloaded
/// again.
#[must_use]
pub fn already_reloaded(factory: &ExecutionContextFactory, path: &Path) -> bool {
    let path = canonical(path);
    lock(&reloads_of(factory).handled)
        .get(&path)
        .is_some_and(|handled| *handled == modified(&path))
}

fn modified(path: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).and_then(|meta| meta.modified()).ok()
}

fn reloads_of(factory: &ExecutionContextFactory) -> Arc<Reloads> {
    factory.extension::<Reloads>(|_| Reloads::default())
}

/// Call `listener` with each report from now on (the dev-aide's notifications, later the artifact index).
pub fn on_reload(
    factory: &ExecutionContextFactory,
    listener: impl Fn(&Arc<ExecutionContextFactory>, &ReloadReport) + Send + Sync + 'static,
) {
    lock(&reloads_of(factory).listeners).push(Arc::new(listener));
}

/// The last reports, newest first.
#[must_use]
pub fn recent_reports(factory: &ExecutionContextFactory) -> Vec<Arc<ReloadReport>> {
    lock(&reloads_of(factory).reports).iter().rev().cloned().collect()
}

/// Reload what `paths` define on `factory`, in the entered context or a new one, and answer what was done. Paths in
/// no component (other than the runtime conf) and paths of no known kind are left out of its `files`; its `changed`
/// names every path. A report with no `files` goes to the listeners but is not kept for the reload log.
pub fn reload_paths(factory: &Arc<ExecutionContextFactory>, paths: &[PathBuf]) -> ReloadReport {
    with_reload_lock(factory, || reload_paths_held(factory, paths))
}

/// Run `body` holding the lock a reload holds, so no reload (a save, the file watcher) runs beside it: the load of a
/// component (crate::deploy), which reloads with [`reload_paths_held`].
pub(crate) fn with_reload_lock<R>(factory: &ExecutionContextFactory, body: impl FnOnce() -> R) -> R {
    let reloads = reloads_of(factory);
    let _running = lock(&reloads.running);
    body()
}

/// [`reload_paths`] with the reload lock already held ([`with_reload_lock`]).
pub(crate) fn reload_paths_held(factory: &Arc<ExecutionContextFactory>, paths: &[PathBuf]) -> ReloadReport {
    let reloads = reloads_of(factory);
    let report = {
        {
            let mut handled = lock(&reloads.handled);
            if handled.len() > 10_000 {
                handled.clear();
            }
            for path in paths {
                let path = canonical(path);
                let stamp = modified(&path);
                handled.insert(path, stamp);
            }
        }
        let entered_here = ExecutionContext::with_current(|_| ())
            .is_none()
            .then(|| factory.new_context());
        let _entered = entered_here.as_ref().map(ExecutionContext::enter);
        let _authz = entered_here.as_ref().map(ExecutionContext::disable_authz);
        run(factory, paths)
    };
    if !report.files.is_empty() {
        let mut reports = lock(&reloads.reports);
        if reports.len() == KEPT_REPORTS {
            reports.pop_front();
        }
        reports.push_back(Arc::new(report.clone()));
    }
    // called on a copy, so a listener may add one
    let listeners: Vec<Listener> = lock(&reloads.listeners).clone();
    for listener in &listeners {
        listener(factory, &report);
    }
    report
}

/// Note a change that takes a restart and that no reload sees, such as a component made in a directory the server did
/// not load: a report of it, with `summary`, so Dev AIDE's Home offers the restart and its reload log says why.
pub fn note_restart(factory: &Arc<ExecutionContextFactory>, path: &Path, component: Option<&str>, summary: &str) {
    note(factory, path, component, summary, true, false);
}

/// [`note_restart`] for a change that takes a rebuild (`./moq build`) before the restart, such as a new component crate.
pub fn note_rebuild(factory: &Arc<ExecutionContextFactory>, path: &Path, component: Option<&str>, summary: &str) {
    note(factory, path, component, summary, true, true);
}

/// Take back the restart a [`note_restart`] or [`note_rebuild`] of the component `name` asked for, now that it is loaded:
/// Dev AIDE no longer offers a restart for it. What another file asked for stays.
pub(crate) fn clear_restart_note(factory: &ExecutionContextFactory, name: &str) {
    let reloads = reloads_of(factory);
    for report in lock(&reloads.reports).iter_mut() {
        let noted = |file: &FileReload| {
            file.restart && file.kind == ArtifactKind::Conf && file.component.as_deref() == Some(name)
        };
        if !report.files.iter().any(noted) {
            continue;
        }
        let report = Arc::make_mut(report);
        for file in report.files.iter_mut().filter(|file| noted(file)) {
            file.restart = false;
            file.rebuild = false;
            file.summary = "component loaded".into();
        }
        report.restart = report.files.iter().any(|file| file.restart);
        report.rebuild = report.files.iter().any(|file| file.rebuild);
    }
}

/// Say in the reload log that the component `name`, with its `component.xml` at `path`, was put in a component directory
/// and is not loaded: a load takes it, so no restart is asked for. Nothing when a [`note_restart`] said so already.
#[cfg(feature = "watch")]
pub(crate) fn note_found(factory: &Arc<ExecutionContextFactory>, path: &Path, name: &str, summary: &str) {
    let noted = recent_reports(factory).iter().any(|report| {
        let of_it = |file: &FileReload| file.restart && file.component.as_deref() == Some(name);
        report.files.iter().any(of_it)
    });
    if !noted {
        note(factory, path, Some(name), summary, false, false);
    }
}

fn note(
    factory: &Arc<ExecutionContextFactory>,
    path: &Path,
    component: Option<&str>,
    summary: &str,
    restart: bool,
    rebuild: bool,
) {
    let report = ReloadReport {
        at: now_millis(),
        files: vec![FileReload {
            path: path.display().to_string(),
            component: component.map(str::to_string),
            kind: ArtifactKind::Conf,
            summary: summary.to_string(),
            added: Vec::new(),
            removed: Vec::new(),
            problems: Vec::new(),
            ddl: Vec::new(),
            restart,
            rebuild,
        }],
        restart,
        rebuild,
        ..ReloadReport::default()
    };
    let reloads = reloads_of(factory);
    {
        let mut reports = lock(&reloads.reports);
        if reports.len() == KEPT_REPORTS {
            reports.pop_front();
        }
        reports.push_back(Arc::new(report.clone()));
    }
    let listeners: Vec<Listener> = lock(&reloads.listeners).clone();
    for listener in &listeners {
        listener(factory, &report);
    }
}

fn run(factory: &Arc<ExecutionContextFactory>, paths: &[PathBuf]) -> ReloadReport {
    let started = std::time::Instant::now();
    let mut files: Vec<FileReload> = Vec::new();
    let mut changed: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for path in paths {
        let path = canonical(path);
        if !seen.insert(path.clone()) {
            continue;
        }
        changed.push(path.display().to_string());
        if let Some(file) = classify(factory, &path) {
            files.push(file);
        }
    }
    files.sort_by_key(|file| file.kind.order());
    reload_conf(factory, &mut files);
    let relinked = reload_entities(factory, &mut files);
    let services_changed = reload_services(factory, &mut files);
    // a SECA rule naming a service not defined when the rules were read was left out: check them again when services
    // came or went, an entity's own (entity-auto) among them
    reload_secas(factory, &mut files, relinked || services_changed);
    reload_eecas(factory, &mut files);
    reload_rest(&mut files);
    reload_screens(factory, &mut files);
    reload_skills(factory, &mut files);
    let mut report = ReloadReport {
        at: now_millis(),
        millis: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        restart: files.iter().any(|file| file.restart),
        rebuild: files.iter().any(|file| file.rebuild),
        client_reload: files.iter().any(|file| file.kind == ArtifactKind::Client),
        files,
        changed,
    };
    report.files.retain(|file| file.kind != ArtifactKind::Other);
    report
}

/// The file's kind and component, with what a kind that needs no reload says; `None` for a path outside every
/// component and the runtime conf.
fn classify(factory: &ExecutionContextFactory, path: &Path) -> Option<FileReload> {
    let display = path.display().to_string();
    let conf_dir = canonical(&factory.runtime_dir().join("conf"));
    let runtime_conf = moqui_core::context::runtime_conf_file(factory.runtime_dir()).map(|file| canonical(&file));
    let found = factory.components().iter().find_map(|component| {
        let root = canonical(&component.location);
        path.strip_prefix(&root)
            .ok()
            .map(|relative| (component.name.clone(), relative.to_path_buf()))
    });
    let (component, kind) = match found {
        Some((name, relative)) => {
            let kind = kind_of(&name, &relative);
            (Some(name), kind)
        }
        None if path.starts_with(&conf_dir) && has_extension(path, "xml") => (None, ArtifactKind::Conf),
        None if runtime_conf.as_deref() == Some(path) => (None, ArtifactKind::Conf),
        None => return None,
    };
    let mut file = FileReload {
        path: display,
        component,
        kind,
        summary: String::new(),
        added: Vec::new(),
        removed: Vec::new(),
        problems: Vec::new(),
        ddl: Vec::new(),
        restart: false,
        rebuild: false,
    };
    match kind {
        // a `MoquiConf.xml` or the runtime conf reloads live ([`reload_conf`]); the set of components does not
        ArtifactKind::Conf if path.file_name().is_some_and(|name| name == "component.xml") => {
            file.summary = "restart to apply".into();
            file.restart = true;
        }
        ArtifactKind::Rust => {
            file.summary = "rebuild to apply (./moq build), then restart".into();
            file.rebuild = true;
            file.restart = true;
        }
        ArtifactKind::Data => file.summary = "data file: load it to apply".into(),
        ArtifactKind::Client => file.summary = "open pages reload".into(),
        ArtifactKind::Hemp | ArtifactKind::Board | ArtifactKind::Doc => {
            file.summary = "nothing to reload: the artifact index reads it again".into();
        }
        _ => {}
    }
    Some(file)
}

/// The kind of the file at `relative` in component `component`.
#[must_use]
pub fn kind_of(component: &str, relative: &Path) -> ArtifactKind {
    let text = relative.to_string_lossy().replace('\\', "/");
    let name = text.rsplit('/').next().unwrap_or(&text);
    let top = text.split('/').next().unwrap_or("");
    // a HEMP set before every other rule (a `.js` anywhere else is a script): its supporting documents, images and
    // anything else no HEMP file kind holds are read by nothing
    if let Some(rest) = text
        .strip_prefix(crate::hemp::HEMP_DIR)
        .and_then(|rest| rest.strip_prefix('/'))
    {
        return match crate::hemp::registry::file_of_path(rest) {
            Some(file) if file.extension == "xml" => ArtifactKind::Hemp,
            Some(_) => ArtifactKind::Board,
            None => ArtifactKind::Other,
        };
    }
    if text == "component.xml" || text == "MoquiConf.xml" {
        return ArtifactKind::Conf;
    }
    if name == "Cargo.toml" || name.ends_with(".rs") {
        return ArtifactKind::Rust;
    }
    if component == "webroot" && (name.ends_with(".js") || name.ends_with(".css")) {
        return ArtifactKind::Client;
    }
    match top {
        "entity" if name.ends_with(".eecas.xml") => ArtifactKind::Eeca,
        "entity" if name.ends_with(".xml") => ArtifactKind::Entity,
        "service"
            if name.ends_with(".secas.xml") || name.ends_with(".emecas.xml") || name.ends_with(".gitecas.xml") =>
        {
            ArtifactKind::Seca
        }
        "service" if name.ends_with(".rest.xml") => ArtifactKind::Rest,
        "service" if name.ends_with(".xml") => ArtifactKind::Service,
        "screen-extend" if name.ends_with(".xml") => ArtifactKind::ScreenExtend,
        "screen" if name.ends_with(".xml") => ArtifactKind::Screen,
        "screen" | "template" => ArtifactKind::ScreenText,
        "skill" if name.ends_with(".md") || name == "aliases.json" => ArtifactKind::Skill,
        "data" => ArtifactKind::Data,
        "docs" if crate::index::hemp::is_doc_page(&text) => ArtifactKind::Doc,
        _ if name.ends_with(".js") || name.ends_with(".groovy") => ArtifactKind::Script,
        _ => ArtifactKind::Other,
    }
}

/// The entity files: the model relinked once for all of them and swapped in, and their entities' tables checked
/// (F5). A file that does not parse, or a model that does not link, keeps the old model, with the problem and "restart
/// to apply" as the fallback.
/// Answers whether the model was relinked.
fn reload_entities(factory: &ExecutionContextFactory, files: &mut [FileReload]) -> bool {
    let changed = indexes(files, &[ArtifactKind::Entity]);
    if changed.is_empty() {
        return false;
    }
    let mut failed = false;
    for &at in &changed {
        if let Err(problem) = parses(&files[at].path, "reload.entity") {
            files[at].problems.push(problem);
            failed = true;
        }
    }
    let relinked = match factory.entity() {
        Some(_) if failed => Err("an entity file does not parse, so the model was not relinked".to_string()),
        Some(facade) => {
            // a site's first entity file makes its entity directory, which the model is read from from now on
            let dirs = moqui_core::context::component_entity_dirs(factory);
            let paths: Vec<PathBuf> = changed.iter().map(|&at| PathBuf::from(&files[at].path)).collect();
            facade
                .relink_components(Some(dirs), &paths)
                .map_err(|err| err.to_string())
        }
        None => Err("no entity facade".to_string()),
    };
    match relinked {
        Ok(report) => {
            // forms built over the entities (auto-fields-entity) read the new fields on next use
            moqui_core::screen::ScreenFacade::of(factory).clear();
            for &at in &changed {
                let file = &mut files[at];
                let named = entities_of(&file.path, &report.changed);
                file.summary = format!(
                    "entity model relinked in {} ms{}{}",
                    report.millis,
                    if named.is_empty() {
                        String::new()
                    } else {
                        format!(": {}", named.join(", "))
                    },
                    if report.ddl.is_empty() {
                        String::new()
                    } else {
                        format!("; {} DDL statement{} ran", report.ddl.len(), plural(report.ddl.len()))
                    }
                );
                file.added = report.added.clone();
                file.removed = report.removed.clone();
                file.ddl = report.ddl.clone();
                for problem in &report.problems {
                    file.problems
                        .push(Problem::file_error(&file.path, "reload.entity", problem.clone()));
                }
            }
            true
        }
        Err(err) => {
            for &at in &changed {
                let file = &mut files[at];
                file.summary = "restart to apply the entity change".into();
                file.restart = true;
                if !failed {
                    file.problems
                        .push(Problem::file_error(&file.path, "reload.entity", err.clone()));
                }
            }
            false
        }
    }
}

/// The conf files (a component's `MoquiConf.xml`, the runtime conf): the conf merged again and what can be live
/// applied once for all of them, the rest named as waiting for a restart (plans/archive/Component-Deploy.md, Phase 1).
fn reload_conf(factory: &ExecutionContextFactory, files: &mut [FileReload]) {
    let changed: Vec<usize> = indexes(files, &[ArtifactKind::Conf])
        .into_iter()
        .filter(|&at| !files[at].restart)
        .collect();
    if changed.is_empty() {
        return;
    }
    match moqui_core::context::conf_reload::apply(factory) {
        Ok(report) => {
            for &at in &changed {
                let file = &mut files[at];
                file.summary = if report.changes.is_empty() {
                    "conf reloaded: no change".to_string()
                } else {
                    format!(
                        "conf reloaded: {} change{} live, {} waiting for a restart",
                        report.applied,
                        plural(report.applied),
                        report.pending_restart
                    )
                };
                file.restart = report.pending_restart > 0;
                for problem in &report.problems {
                    file.problems
                        .push(Problem::file_error(&file.path, "reload.conf", problem.clone()));
                }
            }
        }
        Err(err) => {
            for &at in &changed {
                let file = &mut files[at];
                file.summary = "the conf does not merge, so the running conf stays".into();
                file.problems
                    .push(Problem::file_error(&file.path, "reload.conf", err.to_string()));
            }
        }
    }
}

/// The short names of `changed` (full names) that a file defines or extends, as its text names them.
fn entities_of(path: &str, changed: &[String]) -> Vec<String> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    changed
        .iter()
        .filter_map(|full| {
            let short = full.rsplit('.').next().unwrap_or(full);
            let quoted = format!("\"{short}\"");
            text.contains(&quoted).then(|| short.to_string())
        })
        .collect()
}

/// Answers whether services were added or removed.
fn reload_services(factory: &ExecutionContextFactory, files: &mut [FileReload]) -> bool {
    let changed: Vec<usize> = indexes(files, &[ArtifactKind::Service]);
    if changed.is_empty() {
        return false;
    }
    let started = std::time::Instant::now();
    // Each changed file is parsed once: the check keeps its root, which the reload reads instead of the file.
    let Some(parsed) = parse_kept(files, &changed, "reload.service") else {
        return false;
    };
    let checked = started.elapsed();
    let paths: Vec<PathBuf> = changed.iter().map(|&at| PathBuf::from(&files[at].path)).collect();
    match moqui_core::service::reload_parsed_definitions(&paths, parsed) {
        Ok(reload) => {
            // the screens whose forms or code looked up a service resolved again (auto-fields-service, validation
            // hints, an implicit entity-auto name) are made again on next use; the others stay
            // (plans/archive/High-Level-Review.md HL-015)
            let forgot = std::time::Instant::now();
            let screens = moqui_core::screen::ScreenFacade::of(factory).forget_services(&reload.resolved);
            let phases = &reload.phases;
            tracing::debug!(
                check_ms = checked.as_secs_f64() * 1000.0,
                collect_ms = phases.collect.as_secs_f64() * 1000.0,
                load_ms = phases.load.as_secs_f64() * 1000.0,
                resolve_ms = phases.resolve.as_secs_f64() * 1000.0,
                screen_forget_ms = forgot.elapsed().as_secs_f64() * 1000.0,
                files = phases.files,
                resolved = phases.resolved,
                screens = screens.len(),
                "service reload phases"
            );
            for &at in &changed {
                let file = &mut files[at];
                let prefix = service_prefix(&file.path);
                let mine = |name: &&String| name.rsplit_once('.').is_some_and(|(of, _)| of == prefix);
                file.added = reload.added.iter().filter(mine).cloned().collect();
                file.removed = reload.removed.iter().filter(mine).cloned().collect();
                let defined = reload.defined;
                file.summary = format!(
                    "service file reloaded: {defined} service{}{}{}",
                    plural(defined),
                    counted(", added", file.added.len()),
                    counted(", removed", file.removed.len()),
                );
                for failure in &reload.failures {
                    if failure.contains(&file.path) || failure.contains(&format!("service {prefix}.")) {
                        file.problems
                            .push(Problem::file_error(&file.path, "reload.service", failure.clone()));
                    }
                }
            }
            !reload.added.is_empty() || !reload.removed.is_empty()
        }
        Err(err) => {
            fail_all(files, &changed, "reload.service", &err.to_string());
            false
        }
    }
}

fn reload_secas(factory: &Arc<ExecutionContextFactory>, files: &mut [FileReload], services_changed: bool) {
    let changed = indexes(files, &[ArtifactKind::Seca]);
    if changed.is_empty() {
        if services_changed {
            // the rules as read, checked again for the services defined now (HL-015)
            moqui_core::service::recheck_eca_rules(factory);
        }
        return;
    }
    if !parse_all(files, &changed, "reload.eca") {
        return;
    }
    let EcaRuleCounts { seca, email, git } = moqui_core::service::reload_eca_rules(factory);
    for at in changed {
        files[at].summary = format!("ECA rules reloaded: {seca} SECA, {email} EmECA, {git} gitECA");
    }
}

fn reload_eecas(factory: &ExecutionContextFactory, files: &mut [FileReload]) {
    let changed = indexes(files, &[ArtifactKind::Eeca]);
    if changed.is_empty() || !parse_all(files, &changed, "reload.eca") {
        return;
    }
    let Some(facade) = factory.entity() else {
        fail_all(
            files,
            &changed,
            "reload.eca",
            "no entity facade to reload the EECA rules on",
        );
        return;
    };
    // a site's first rules file makes its entity directory, which the model does not read from until a relink
    let dirs = moqui_core::context::component_entity_dirs(factory);
    let count = moqui_core::entity::load_feed::reload_eca_rules_with(&facade, &dirs);
    for at in changed {
        files[at].summary = format!("EECA rules reloaded: {count}");
    }
}

fn reload_rest(files: &mut [FileReload]) {
    let changed = indexes(files, &[ArtifactKind::Rest]);
    if changed.is_empty() || !parse_all(files, &changed, "reload.rest") {
        return;
    }
    match moqui_core::service::reload_rest_roots() {
        Ok(count) => {
            for at in changed {
                files[at].summary = format!("REST API files reloaded: {count} root resource{}", plural(count));
            }
        }
        Err(err) => fail_all(files, &changed, "reload.rest", &err.to_string()),
    }
}

fn reload_screens(factory: &ExecutionContextFactory, files: &mut [FileReload]) {
    let kinds = [
        ArtifactKind::Screen,
        ArtifactKind::ScreenExtend,
        ArtifactKind::ScreenText,
        ArtifactKind::Script,
    ];
    let changed = indexes(files, &kinds);
    if changed.is_empty() {
        return;
    }
    let paths: Vec<PathBuf> = changed.iter().map(|&at| PathBuf::from(&files[at].path)).collect();
    let screens = moqui_core::screen::ScreenFacade::of(factory).forget(factory, &paths);
    let scripts = moqui_core::script::forget_scripts(&paths);
    if changed.iter().any(|&at| files[at].kind == ArtifactKind::ScreenText) {
        moqui_core::script::template::TemplateRegistry::of(factory).forget_texts();
    }
    for at in changed {
        let file = &mut files[at];
        if file.path.ends_with(".xml") {
            if let Err(problem) = parses(&file.path, "reload.screen") {
                file.problems.push(problem);
            }
        }
        file.summary = match file.kind {
            ArtifactKind::Script if scripts.is_empty() => "script: read again on next use".into(),
            ArtifactKind::Script => "script reloaded".into(),
            _ if screens.is_empty() => "screen: read again on next use".into(),
            _ => format!(
                "screen reloaded: {} cached screen{} dropped",
                screens.len(),
                plural(screens.len())
            ),
        };
    }
}

fn reload_skills(factory: &ExecutionContextFactory, files: &mut [FileReload]) {
    let changed = indexes(files, &[ArtifactKind::Skill]);
    if changed.is_empty() {
        return;
    }
    if let Some(hooks) = moqui_core::llm_hooks::get() {
        let Some(facade) = factory.entity() else {
            fail_all(
                files,
                &changed,
                "reload.skill",
                "no entity facade to sync the skills into",
            );
            return;
        };
        match (hooks.sync_skills)(factory, &facade) {
            Ok(sync) => {
                for &at in &changed {
                    let file = &mut files[at];
                    file.summary = format!(
                        "skills synced: {} added, {} changed, {} retired",
                        sync.added, sync.changed, sync.retired
                    );
                    for problem in sync.problems.iter().filter(|problem| problem.contains(&file.path)) {
                        file.problems
                            .push(Problem::file_error(&file.path, "reload.skill", problem.clone()));
                    }
                }
            }
            Err(err) => fail_all(files, &changed, "reload.skill", &err.to_string()),
        }
    } else {
        for at in changed {
            files[at].summary = "skills are not built into this host".into();
        }
    }
}

fn indexes(files: &[FileReload], kinds: &[ArtifactKind]) -> Vec<usize> {
    files
        .iter()
        .enumerate()
        .filter(|(_, file)| kinds.contains(&file.kind))
        .map(|(at, _)| at)
        .collect()
}

/// Parse each changed file first. When one does not parse, none of them is reloaded, so the definitions loaded before
/// stay; the file that does not parse has the parse error as its problem, the others say why they waited.
fn parse_all(files: &mut [FileReload], changed: &[usize], rule: &str) -> bool {
    parse_kept(files, changed, rule).is_some()
}

/// [`parse_all`], answering the root of each changed file that is there; `None` when one does not parse.
fn parse_kept(files: &mut [FileReload], changed: &[usize], rule: &str) -> Option<Vec<(PathBuf, MNode)>> {
    let mut broken = Vec::new();
    let mut kept = Vec::new();
    for &at in changed {
        match parses(&files[at].path, rule) {
            Ok(Some(root)) => kept.push((PathBuf::from(&files[at].path), root)),
            Ok(None) => {}
            Err(problem) => {
                broken.push(short_name(&files[at].path).to_string());
                files[at].summary = "not reloaded: the file does not parse; the definitions loaded before stay".into();
                files[at].problems.push(problem);
            }
        }
    }
    if broken.is_empty() {
        return Some(kept);
    }
    for &at in changed {
        if files[at].problems.is_empty() {
            files[at].summary = format!("not reloaded: {} does not parse", broken.join(", "));
        }
    }
    None
}

fn fail_all(files: &mut [FileReload], changed: &[usize], rule: &str, message: &str) {
    for &at in changed {
        let file = &mut files[at];
        file.summary = "not reloaded".into();
        file.problems.push(Problem::file_error(&file.path, rule, message));
    }
}

/// The file's XML parses; a deleted file is no problem (its definitions go with the reload).
/// The file's root; `None` for a file that is gone (its definitions are removed).
fn parses(path: &str, rule: &str) -> Result<Option<MNode>, Problem> {
    if !Path::new(path).exists() {
        return Ok(None);
    }
    MNode::parse_file(Path::new(path))
        .map(Some)
        .map_err(|err| Problem::file_error(path, rule, err.to_string()))
}

/// `org.moqui.impl.UserServices` for `.../service/org/moqui/impl/UserServices.xml`, as service names begin.
fn service_prefix(path: &str) -> String {
    moqui_core::service::define::service_prefix(Path::new(path))
}

fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension().is_some_and(|found| found == extension)
}

fn short_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn plural(count: usize) -> &'static str {
    if count == 1 {
        ""
    } else {
        "s"
    }
}

fn counted(label: &str, count: usize) -> String {
    if count == 0 {
        String::new()
    } else {
        format!("{label} {count}")
    }
}

fn canonical(path: &Path) -> PathBuf {
    if let Ok(found) = path.canonicalize() {
        return found;
    }
    // A deleted file: its directory, canonical, and its name.
    match (
        path.parent().and_then(|parent| parent.canonicalize().ok()),
        path.file_name(),
    ) {
        (Some(parent), Some(name)) => parent.join(name),
        _ => path.to_path_buf(),
    }
}

fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
        .unwrap_or(0)
}
