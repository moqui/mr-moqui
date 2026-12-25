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

//! The indexes of other projects a running dev server answers about, kept in memory (plans/archive/design-dev-aide.md 13.6).
//!
//! [`open`] gives a project's [`ProjectIndex`]: booted ([`super::boot`]) and read into a [`MemoryIndex`] on first use,
//! then kept for the next requests. At most [`capacity`] projects are kept (`dev-reload@projects`, 3), the least
//! recently used dropped first. The first build of one project holds only that project's slot, so requests about the
//! server's own runtime or another project go on meanwhile.
//!
//! Freshness without a restart: at each use, when more than [`RECHECK`] passed since the last look, the project's
//! component files are listed and their modification times and sizes compared with the ones read. Changed, added and
//! removed files are read again into the index (the names resolved again); a changed `component.xml`, `MoquiConf.xml`,
//! runtime conf or set of components boots the project again. A changed entity or service file also marks the booted
//! model old, so the checks and the service parameters, which read the model and not the index, boot it again first.
//! A file that does not parse is logged and left out; a project that does not boot is an error of that request only.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime};

use moqui_core::context::ExecutionContextFactory;
use moqui_lib::error::Error;
use moqui_lib::sync::{lock, read, write};
use serde::Serialize;

use super::{ModelDirs, Project};
use crate::index::{self, ArtifactRow, BindingEntry, Direction, Extension, IndexStamp, Located, MemoryIndex, RefEntry};
use crate::{ArtifactKind, Problem};

/// How long a look at a project's files holds before the next request looks again.
pub const RECHECK: Duration = Duration::from_millis(500);

/// A file's modification time and size, as last read.
type Stamp = (Option<SystemTime>, u64);

fn stamp(path: &Path) -> Option<Stamp> {
    std::fs::metadata(path)
        .ok()
        .map(|meta| (meta.modified().ok(), meta.len()))
}

/// Directories, each with what is written in its place: a component's `component://` location, `runtime`, and nothing for
/// a project's own, whose files are shown by their path in it. A longer one is before the one that holds it.
#[derive(Clone, Debug)]
pub struct Places(Vec<(String, String)>);

impl Places {
    fn of(directories: impl Iterator<Item = (PathBuf, String)>) -> Self {
        let mut places = Vec::new();
        for (directory, shown) in directories {
            let resolved = std::fs::canonicalize(&directory).unwrap_or_else(|_| directory.clone());
            for directory in [&directory, &resolved] {
                // the top of the file system is no project's
                if directory.parent().is_some_and(|parent| !parent.as_os_str().is_empty()) {
                    let written = directory.display().to_string();
                    let written = written.trim_end_matches(std::path::is_separator);
                    places.push((written.to_string(), shown.clone()));
                }
            }
        }
        places.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.cmp(b)));
        places.dedup();
        Self(places)
    }

    /// `text` with none of the directories in it; `None` when it has none. A directory counts where a path begins (at the
    /// start, after white space, a quote, a bracket, `=`, a comma, a semicolon, a `:` that is not of `://`, or `file://`) and where its name
    /// ends, so a URL or a longer name that holds the same letters stays as it is.
    #[must_use]
    pub fn shown_in(&self, text: &str) -> Option<String> {
        let mut out = String::new();
        let mut taken = 0;
        let mut at = 0;
        while let Some(ch) = text[at..].chars().next() {
            let (before, rest) = text.split_at(at);
            let found = Self::begins(before, rest)
                .then(|| {
                    self.0
                        .iter()
                        .find_map(|(directory, shown)| Self::ends(rest, directory, shown))
                })
                .flatten();
            if let Some((length, shown)) = found {
                out.push_str(&text[taken..at]);
                out.push_str(&shown);
                at += length;
                taken = at;
            } else {
                at += ch.len_utf8();
            }
        }
        if taken == 0 {
            return None;
        }
        out.push_str(&text[taken..]);
        Some(out)
    }

    fn begins(before: &str, rest: &str) -> bool {
        match before.chars().next_back() {
            None => true,
            Some(':') => !rest.starts_with("//"),
            Some('/') => before.ends_with("file://"),
            Some(ch) => ch.is_whitespace() || "\"'`([{<>=,;".contains(ch),
        }
    }

    /// How much of `rest` the directory at its start is, with the separator after it, and what is written for that.
    fn ends(rest: &str, directory: &str, shown: &str) -> Option<(usize, String)> {
        let after = rest.strip_prefix(directory)?;
        let mut next = after.chars();
        match next.next() {
            Some(ch) if std::path::is_separator(ch) => {
                let slash = if shown.is_empty() { "" } else { "/" };
                Some((directory.len() + ch.len_utf8(), format!("{shown}{slash}")))
            }
            // a full stop ends a sentence, or is of a longer name
            Some('.') if next.next().is_some_and(|ch| !ch.is_whitespace()) => None,
            Some(ch) if ch.is_alphanumeric() || matches!(ch, '-' | '_') => None,
            _ => {
                let shown = if shown.is_empty() { "." } else { shown };
                Some((directory.len(), shown.to_string()))
            }
        }
    }
}

/// One project's booted model and index.
pub struct ProjectIndex {
    pub project: Project,
    pub dirs: ModelDirs,
    pub factory: Arc<ExecutionContextFactory>,
    index: RwLock<MemoryIndex>,
    seen: Mutex<Seen>,
    /// An entity or service file changed since the boot: the model is behind the index.
    model_old: AtomicBool,
    /// When a boot again last failed: this index answers until [`RECHECK`] after it, then the boot is tried again.
    failed: Mutex<Option<Instant>>,
    /// How long the boot and the first read took.
    pub build_millis: u64,
}

struct Seen {
    files: BTreeMap<PathBuf, Stamp>,
    /// What a change of boots the project again: the components found and their conf files, the runtime conf.
    structure: BTreeMap<PathBuf, Option<Stamp>>,
    looked: Instant,
}

/// What a look at the files did.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Refresh {
    /// Files read again (changed or added) and left out (removed).
    pub read: usize,
    pub removed: usize,
    /// Booted again: the components or the conf changed.
    pub rebooted: bool,
    pub millis: u64,
}

/// The state of a project's index, as the services answer it.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub project: String,
    pub layout: &'static str,
    pub runtime: String,
    pub components: Vec<String>,
    pub files: usize,
    pub artifacts: usize,
    pub refs: usize,
    /// Files that did not read or parse, with why.
    pub problems: Vec<(String, String)>,
    /// What the entity model left out (a view or relationship that does not resolve).
    pub model_problems: Vec<String>,
    pub build_millis: u64,
}

impl ProjectIndex {
    /// Boot `project` on `dirs` and read its files.
    ///
    /// # Errors
    ///
    /// Returns why when the project does not boot.
    pub fn build(project: Project, dirs: ModelDirs) -> Result<Self, Error> {
        let started = Instant::now();
        let factory = super::boot(&dirs)?;
        let context = factory.new_context();
        let _entered = context.enter();
        let files = index::component_files(&factory);
        // stamped before they are read: a file saved while the index is read is read again at the next look
        let stamps: BTreeMap<PathBuf, Stamp> = files
            .iter()
            .filter_map(|file| stamp(&file.path).map(|found| (file.path.clone(), found)))
            .collect();
        let structure = structure(&project, &factory);
        let memory = MemoryIndex::of_files(&factory, &files);
        let build_millis = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        tracing::info!(
            "Project {} ({}): {} components, {} files, {} artifacts read in {build_millis}ms",
            project.root.display(),
            project.layout.as_str(),
            factory.components().len(),
            files.len(),
            memory.artifacts.len()
        );
        let seen = Seen {
            files: stamps,
            structure,
            looked: Instant::now(),
        };
        Ok(Self {
            project,
            dirs,
            factory,
            index: RwLock::new(memory),
            seen: Mutex::new(seen),
            model_old: AtomicBool::new(false),
            failed: Mutex::new(None),
            build_millis,
        })
    }

    /// Look at the files when [`RECHECK`] passed: read the changed ones again. Answers `None` when the project must
    /// boot again (its components or conf changed).
    fn refresh(&self) -> Option<Refresh> {
        let mut seen = lock(&self.seen);
        if seen.looked.elapsed() < RECHECK {
            return Some(Refresh::default());
        }
        let started = Instant::now();
        if structure(&self.project, &self.factory) != seen.structure {
            return None;
        }
        let files = index::component_files(&self.factory);
        let mut now: BTreeMap<PathBuf, Stamp> = BTreeMap::new();
        let mut changed: Vec<Located> = Vec::new();
        for file in files {
            let Some(found) = stamp(&file.path) else {
                continue;
            };
            if seen.files.get(&file.path) != Some(&found) {
                changed.push(file.clone());
            }
            now.insert(file.path, found);
        }
        let removed: Vec<PathBuf> = seen
            .files
            .keys()
            .filter(|path| !now.contains_key(*path))
            .cloned()
            .collect();
        let mut report = Refresh {
            read: changed.len(),
            removed: removed.len(),
            ..Refresh::default()
        };
        if !changed.is_empty() || !removed.is_empty() {
            let model = |kind: ArtifactKind| matches!(kind, ArtifactKind::Entity | ArtifactKind::Service);
            let removed_model = removed.iter().any(|path| {
                index::locate(&self.factory, path).is_some_and(|located| model(located.kind))
                    || path
                        .components()
                        .any(|part| part.as_os_str() == "entity" || part.as_os_str() == "service")
            });
            if removed_model || changed.iter().any(|file| model(file.kind)) {
                self.model_old.store(true, Ordering::Release);
            }
            let paths: Vec<String> = changed
                .iter()
                .map(|file| file.path.clone())
                .chain(removed)
                .map(|path| path.display().to_string())
                .collect();
            let context = self.factory.new_context();
            let _entered = context.enter();
            write(&self.index).replace_files(&self.factory, &paths, &changed);
            tracing::info!(
                "Project {}: {} files read again, {} removed",
                self.project.root.display(),
                report.read,
                report.removed
            );
        }
        seen.files = now;
        seen.looked = Instant::now();
        report.millis = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        Some(report)
    }

    /// Run `body` in a context of the project's factory (its services and entities, not the server's), authorization
    /// off: it only reads definitions.
    pub fn entered<T>(&self, body: impl FnOnce(&Arc<ExecutionContextFactory>) -> T) -> T {
        let context = self.factory.new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        body(&self.factory)
    }

    /// Read the index.
    pub fn with_index<T>(&self, body: impl FnOnce(&MemoryIndex) -> T) -> T {
        body(&read(&self.index))
    }

    #[must_use]
    pub fn find(&self, text: &str, kinds: &[String], components: &[String], limit: usize) -> Vec<ArtifactRow> {
        self.with_index(|index| index.find_in(text, kinds, components, limit))
    }

    #[must_use]
    pub fn describe(&self, id: &str) -> Option<ArtifactRow> {
        self.with_index(|index| index.describe(id))
    }

    /// An artifact by its id, by a `component://` screen location, or the best match of its name.
    #[must_use]
    pub fn named(&self, name: &str) -> Option<ArtifactRow> {
        self.with_index(|index| {
            name.strip_prefix("component://")
                .and_then(|_| index.describe(&format!("screen:{name}")))
                .or_else(|| index.named(name))
        })
    }

    /// The artifact `name` spells exactly ([`index::exact_ids`]), or the candidates to offer.
    #[must_use]
    pub fn lookup(&self, name: &str) -> index::Lookup {
        self.with_index(|index| index.lookup(name))
    }

    #[must_use]
    pub fn children(&self, id: &str) -> Vec<ArtifactRow> {
        self.with_index(|index| index.children(id))
    }

    /// What uses `id` or what it uses, the other side of `kinds` and the reference of the types `ref_type`
    /// ([`index::type_matches`]) when not empty.
    #[must_use]
    pub fn refs(&self, id: &str, direction: Direction, kinds: &[String], ref_type: &str) -> Vec<RefEntry> {
        self.with_index(|index| index.refs_filtered(id, direction, kinds, ref_type))
    }

    /// The bindings `from` makes and those into `to` (either left empty to match any).
    #[must_use]
    pub fn bindings(&self, from: &str, to: &str) -> Vec<BindingEntry> {
        self.with_index(|index| index.bindings_of(from, to))
    }

    #[must_use]
    pub fn at(&self, path: &str, line: u32, word: &str) -> Option<index::At> {
        self.with_index(|index| index.at(path, line, word))
    }

    #[must_use]
    pub fn extensions(&self, components: &[String]) -> Vec<Extension> {
        self.with_index(|index| index.extensions(components))
    }

    /// The artifacts the file `path` (in a component of the project) defines at its top.
    #[must_use]
    pub fn in_file(&self, path: &Path) -> Vec<ArtifactRow> {
        self.with_index(|index| index.in_file(&path.display().to_string()))
    }

    /// The file of a `component://<component>/<path>` location, or an absolute path, when it is in a component of the
    /// project (a path out of every component is not the project's to read).
    #[must_use]
    pub fn file(&self, named: &str) -> Option<PathBuf> {
        let named = named.trim();
        let path = if let Some(location) = named.strip_prefix("component://") {
            let (name, rest) = location.split_once('/')?;
            let components = self.factory.components();
            let component = components.iter().find(|component| component.name == name)?;
            component.location.join(rest)
        } else {
            PathBuf::from(named)
        };
        if !path.is_absolute() || path.components().any(|part| part == std::path::Component::ParentDir) {
            return None;
        }
        let path = std::fs::canonicalize(&path).unwrap_or(path);
        self.location_of(&path).map(|_| path)
    }

    /// `component://<component>/<path>` of a file in a component of the project.
    #[must_use]
    pub fn location_of(&self, path: &Path) -> Option<String> {
        self.factory.components().iter().find_map(|component| {
            let dir = std::fs::canonicalize(&component.location).unwrap_or_else(|_| component.location.clone());
            path.strip_prefix(&dir).ok().map(|relative| {
                format!(
                    "component://{}/{}",
                    component.name,
                    relative.to_string_lossy().replace('\\', "/")
                )
            })
        })
    }

    /// The project's directories on this machine, with what a reader who may not know them is shown for them.
    #[must_use]
    pub fn places(&self) -> Places {
        let components = self.factory.components();
        let named = components
            .iter()
            .map(|component| (component.location.clone(), format!("component://{}", component.name)));
        let own = [
            (self.project.runtime.clone(), "runtime".to_string()),
            (self.project.root.clone(), String::new()),
        ];
        Places::of(named.chain(own))
    }

    /// The checks of `text` as the file at `path`, on the project's model.
    #[must_use]
    pub fn check(&self, path: &Path, text: &str) -> Vec<Problem> {
        if path.extension().is_none_or(|ext| ext != "xml") {
            return Vec::new();
        }
        self.entered(|factory| crate::check::check_text(factory, path, text))
    }

    /// A service's in and out parameters (name, type, required), from the project's service definitions.
    #[must_use]
    pub fn service_parameters(&self, name: &str) -> Option<serde_json::Value> {
        self.entered(|_| moqui_core::service::define::find(name).map(|def| parameters_of(&def)))
    }

    /// The stamp of the index: its files' hashes and when they were last read.
    #[must_use]
    pub fn stamp(&self) -> IndexStamp {
        self.with_index(MemoryIndex::stamp)
    }

    #[must_use]
    pub fn summary(&self) -> Summary {
        let model_problems = self
            .factory
            .entity()
            .map(|facade| facade.with_model(|model| model.problems().to_vec()))
            .unwrap_or_default();
        // `seen` before the index, as `refresh` takes them: the other order waits on a refresh that waits on it
        let files = lock(&self.seen).files.len();
        self.with_index(|index| Summary {
            model_problems,
            project: self.project.root.display().to_string(),
            layout: self.project.layout.as_str(),
            runtime: self.project.runtime.display().to_string(),
            components: self
                .factory
                .components()
                .iter()
                .map(|component| component.name.clone())
                .collect(),
            files,
            artifacts: index.artifacts.len(),
            refs: index.refs.len(),
            problems: index.problems.clone(),
            build_millis: self.build_millis,
        })
    }
}

/// A service definition's parameters as the artifact tool answers them: `{in: [...], out: [...]}`, each
/// `{name, type, required}`, merged by name with the `auto-parameters` expanded as a call takes them
/// (`moqui_core::service::define::merged_in_params`).
#[must_use]
pub fn parameters_of(def: &moqui_core::service::define::ServiceDef) -> serde_json::Value {
    use moqui_core::service::define::{merged_in_params, merged_out_params};
    let list = |params: &[moqui_core::service::define::ParamDef]| -> Vec<serde_json::Value> {
        params
            .iter()
            .map(|param| {
                serde_json::json!({"name": param.name, "type": param.java_type,
                    "required": param.required == moqui_core::service::define::Required::True})
            })
            .collect()
    };
    serde_json::json!({"in": list(&merged_in_params(def)), "out": list(&merged_out_params(def))})
}

/// The paths whose change boots the project again, with their stamps: each component directory found (with its
/// `component.xml` and `MoquiConf.xml`), the runtime's conf files and the framework component of a Java checkout.
fn structure(project: &Project, factory: &ExecutionContextFactory) -> BTreeMap<PathBuf, Option<Stamp>> {
    let mut found = BTreeMap::new();
    let mut dirs: Vec<PathBuf> = moqui_core::context::layout::component_dirs_any_layout(&project.runtime);
    dirs.extend(factory.components().iter().map(|component| component.location.clone()));
    let known: HashSet<PathBuf> = dirs.drain(..).collect();
    for dir in known {
        for file in ["component.xml", "MoquiConf.xml"] {
            let path = dir.join(file);
            found.insert(path.clone(), stamp(&path));
        }
    }
    // the conf files and the topology directories' (conf/edge/MoquiEdgeConf.xml), any of which MOQUI_CONF may name; a
    // symbolic link to a directory is not followed, so a loop cannot hold the walk up
    let mut conf_dirs = vec![project.runtime.join("conf")];
    while let Some(dir) = conf_dirs.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                conf_dirs.push(path);
            } else if path.extension().is_some_and(|ext| ext == "xml") {
                found.insert(path.clone(), stamp(&path));
            }
        }
    }
    found
}

/// A slot of the cache: the project's index once built. Its lock is held while the project builds or its files are
/// looked at, so requests about the same project wait for one build, and the others do not.
#[derive(Default)]
struct Slot {
    built: Mutex<Option<Arc<ProjectIndex>>>,
}

/// The projects kept, most recently used first.
static PROJECTS: Mutex<Vec<(PathBuf, Arc<Slot>)>> = Mutex::new(Vec::new());

/// How many projects are kept: `dev-reload@projects`, 3 when not set (at least 1).
#[must_use]
pub fn capacity() -> usize {
    moqui_core::context::conf_env::setting("dev-reload@projects")
        .trim()
        .parse::<usize>()
        .unwrap_or(3)
        .max(1)
}

/// The slot of `root`, made the most recently used; the least recently used beyond [`capacity`] are dropped (a
/// request still using one keeps it until it is done).
fn slot(root: &Path) -> Arc<Slot> {
    let mut kept = lock(&PROJECTS);
    let slot = match kept.iter().position(|(path, _)| path == root) {
        Some(at) => kept.remove(at).1,
        None => Arc::new(Slot::default()),
    };
    kept.insert(0, (root.to_path_buf(), Arc::clone(&slot)));
    let keep = capacity().min(kept.len());
    for (dropped, _) in kept.drain(keep..) {
        tracing::info!("Project {}: index dropped from memory", dropped.display());
    }
    slot
}

/// The index of `project` read with `dirs`: kept from an earlier request and brought up to date with its files, or
/// built now. With `model`, a model behind its files (an entity or service file changed) is booted again first.
///
/// When a boot again fails (a conf or entity file saved half-edited), the error is logged and the index read before
/// answers, as a reload keeps the model it had; the boot is tried again [`RECHECK`] later.
///
/// # Errors
///
/// Returns why the project does not boot when there is no index of it read before. A panic in the build is caught and
/// answered as an error.
pub fn open(project: Project, dirs: ModelDirs, model: bool) -> Result<Arc<ProjectIndex>, Error> {
    let slot = slot(&project.root);
    let mut built = lock(&slot.built);
    let before = built.as_ref().filter(|current| current.dirs == dirs).cloned();
    if let Some(current) = &before {
        if lock(&current.failed).as_ref().is_some_and(|at| at.elapsed() < RECHECK) {
            return Ok(Arc::clone(current));
        }
        let refreshed =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| current.refresh())).unwrap_or_else(|_| {
                tracing::error!("Project {}: the look at its files panicked", project.root.display());
                None
            });
        if refreshed.is_some() && !(model && current.model_old.load(Ordering::Acquire)) {
            return Ok(Arc::clone(current));
        }
        tracing::info!("Project {}: booting again", project.root.display());
    }
    let root = project.root.clone();
    let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| ProjectIndex::build(project, dirs)))
        .unwrap_or_else(|_| Err(Error::new(format!("the build of {} panicked", root.display()))));
    match made {
        Ok(index) => {
            let index = Arc::new(index);
            *built = Some(Arc::clone(&index));
            Ok(index)
        }
        Err(err) => match before {
            Some(current) => {
                tracing::error!(
                    "Project {}: did not boot again, so the index read before answers: {err}",
                    root.display()
                );
                *lock(&current.failed) = Some(Instant::now());
                Ok(current)
            }
            None => {
                tracing::error!("Project {}: not read: {err}", root.display());
                *built = None;
                Err(err)
            }
        },
    }
}

/// Drop the kept index of `root`, so the next request builds it again.
pub fn forget(root: &Path) {
    lock(&PROJECTS).retain(|(path, _)| path != root);
}

/// The roots of the projects kept, most recently used first.
#[must_use]
pub fn kept() -> Vec<PathBuf> {
    lock(&PROJECTS).iter().map(|(path, _)| path.clone()).collect()
}

/// The one error a production instance answers for any other project: it does not say whether the path is there.
pub const NOT_AVAILABLE: &str = "project: not available on this instance";
/// The one error a user not in `ADMIN` gets for any other project, whatever the path holds (SEC-DEV-82).
pub const ADMIN_ONLY: &str =
    "project: another project on this host is read for an admin; name a projectId an admin allowed";

/// The project a request names in `project` (an absolute directory on this machine, [`super::requested_dir`]), read
/// against the server `own`: `None` when the text is empty or names the server's own runtime, which its database
/// index answers. With `java` it is read as a Java Moqui checkout whatever its sources ([`super::detect_java`]). A Java
/// Moqui checkout is read with the server's own framework conf. With `model`, see [`open`].
///
/// A production instance (`instance@purpose` production) reads no other project: any but its own runtime (or the
/// clone it is in) is [`NOT_AVAILABLE`], before anything of the path is looked at but its canonical form. Elsewhere
/// another project is read only for a user in `ADMIN`, as a dev-aide root outside the runtime is set only by one
/// (SEC-DEV-04): for anyone else it is [`ADMIN_ONLY`], answered the same way (SEC-DEV-82). An allowed
/// `DevArtifactProject` ([`allowed`]) is the way for the others.
///
/// # Errors
///
/// Returns why the directory is not taken (relative, `..`, not a Moqui project) or the project does not boot.
pub fn requested(
    project: &str,
    java: bool,
    own: &ExecutionContextFactory,
    model: bool,
) -> Result<Option<Arc<ProjectIndex>>, Error> {
    if project.trim().is_empty() {
        return Ok(None);
    }
    let own_runtime = std::fs::canonicalize(own.runtime_dir()).unwrap_or_else(|_| own.runtime_dir().to_path_buf());
    let production = moqui_core::web::is_production();
    if production || !moqui_core::user::is_in_group("ADMIN").unwrap_or(false) {
        return match super::requested_dir(project) {
            Ok(dir) if dir == own_runtime || dir.join("runtime") == own_runtime => Ok(None),
            _ => Err(Error::new(if production { NOT_AVAILABLE } else { ADMIN_ONLY })),
        };
    }
    let dir = super::requested_dir(project)?;
    let found = if java {
        super::detect_java(&dir)?
    } else {
        super::detect(&dir)?
    };
    if found.runtime == own_runtime {
        return Ok(None);
    }
    let dirs = found.model_dirs(|| Some(own.framework_dir().to_path_buf()))?;
    open(found, dirs, model).map(Some)
}

/// The project of an allowed directory (a `DevArtifactProject` row an admin allowed, plans/archive/design-dev-aide.md 7.4),
/// read against the server `own`. Unlike [`requested`] it is read on any instance, production too: the row is the
/// admin's decision to expose its index. It is always the project's own index, read into memory, also when the
/// directory is the server's own runtime, so a read that names a project never answers from the server's rows.
///
/// # Errors
///
/// Returns why the directory is not taken (relative, `..`, not a Moqui project) or the project does not boot.
pub fn allowed(
    directory: &str,
    java: bool,
    own: &ExecutionContextFactory,
    model: bool,
) -> Result<Arc<ProjectIndex>, Error> {
    let dir = super::requested_dir(directory)?;
    let found = if java {
        super::detect_java(&dir)?
    } else {
        super::detect(&dir)?
    };
    let dirs = found.model_dirs(|| Some(own.framework_dir().to_path_buf()))?;
    open(found, dirs, model)
}

/// Drop the kept index of the project a request names, as [`requested`] takes it, so its next request boots it again:
/// nothing in production, and nothing for a user [`requested`] refuses another project, not in `ADMIN` (SEC-DEV-82),
/// before anything of the path is looked at.
pub fn forget_requested(project: &str, java: bool) {
    if moqui_core::web::is_production() || !moqui_core::user::is_in_group("ADMIN").unwrap_or(false) {
        return;
    }
    let found = super::requested_dir(project).and_then(|dir| {
        if java {
            super::detect_java(&dir)
        } else {
            super::detect(&dir)
        }
    });
    if let Ok(found) = found {
        forget(&found.root);
    }
}

#[cfg(test)]
#[path = "cache_tests.rs"]
mod tests;
