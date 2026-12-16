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

//! The dev file watcher (plans/archive/design-dev-aide.md 6.3, F6): on a dev instance of a package with `devtools`, with
//! `dev-reload` on (it is unless `enabled="false"`), every component directory is watched, and a change reloads what
//! the file defines through [`crate::reload_paths`], so an editor or an agent in a terminal gets live reload without
//! the dev-aide. Events are gathered until `debounce-ms` (300) pass without one, so an editor's write and rename is one
//! change. A write the dev-aide's save already reloaded is not reloaded again.
//!
//! On Linux and Windows each directory is watched on its own, not recursively, so `.git`, `target`, `node_modules` and
//! the like are never watched; a directory created later is watched when it appears. On macOS each tree is one recursive
//! watch, whose events under those directories are dropped as they come ([`RECURSIVE`]). A directory that cannot be
//! watched is logged and the others go on.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use notify::{EventKind, PathOp, RecursiveMode, Watcher as _};

use moqui_core::context::framework_thread;
use moqui_core::context::ExecutionContextFactory;
use moqui_lib::sync::lock;

/// Directory names never watched, anywhere in a component.
const SKIPPED: &[&str] = &[
    ".git",
    "target",
    "node_modules",
    "build",
    ".gradle",
    ".idea",
    ".venv",
    "__pycache__",
];

/// Whether a tree is one recursive watch, its skipped directories' events dropped (macOS), or a watch a directory (the
/// others, which never hear of a skipped directory). FSEvents holds a descriptor on each ancestor of every watched root
/// (notify's `kFSEventStreamCreateFlagWatchRoot`): a root a directory, the 988 of a dev runtime held 14,673, and past
/// macOS's `OPEN_MAX` (10,240) the server could start no helper (`posix_spawn`'s dup2 of its pipes: EBADF). A tree a
/// root holds a dozen of them.
const RECURSIVE: bool = cfg!(target_os = "macos");

/// The running watcher; the factory keeps it, and it stops when the factory is gone.
pub struct DevWatcher {
    watcher: Mutex<notify::RecommendedWatcher>,
    watched: Mutex<BTreeSet<PathBuf>>,
    /// The trees watched recursively ([`RECURSIVE`]).
    roots: Mutex<Vec<PathBuf>>,
    /// The directories watched only for the files open in the Workspace's editors (no component holds them), and those
    /// files: of such a directory only the open files' events are taken ([`watch_open_files`]).
    open_dirs: Mutex<BTreeSet<PathBuf>>,
    open_files: Mutex<BTreeSet<PathBuf>>,
}

/// The startup report's name for the watcher.
const NAME: &str = "Dev reload";

/// Start watching `factory`'s components when the instance is dev and `dev-reload` is on. Answers whether it started.
pub fn start(factory: &Arc<ExecutionContextFactory>) -> bool {
    use moqui_core::startup::{integration, State};
    if !moqui_core::devtools::is_dev_instance() {
        integration(factory, NAME, State::off("instance@purpose is not dev"));
        return false;
    }
    if !factory.conf_flag("dev-reload", "enabled", true) {
        integration(
            factory,
            NAME,
            State::off("dev-reload enabled=false; changed files take effect as they do in production"),
        );
        return false;
    }
    let debounce = Duration::from_millis(factory.conf_number("dev-reload", "debounce-ms", 300_u64));
    watch(factory, debounce)
}

/// Watch the directory of a component loaded on a running server (plans/archive/Component-Deploy.md), when the watcher runs.
pub fn watch_component(factory: &ExecutionContextFactory, dir: &Path) {
    let Some(dev) = factory.extension_if_present::<Arc<DevWatcher>>() else {
        return;
    };
    dev.watch_tree(dir);
}

/// Watch the directories of `files` (the open editors' files) that no component tree covers, and no longer those of
/// files closed since, when the watcher runs ([`crate::watch_open_files`]).
pub fn watch_open_files(factory: &ExecutionContextFactory, files: &[PathBuf]) {
    let Some(dev) = factory.extension_if_present::<Arc<DevWatcher>>() else {
        return;
    };
    dev.watch_open(files);
}

/// Watch `factory`'s components and reload what changes, `debounce` after the last change of a burst.
pub(crate) fn watch(factory: &Arc<ExecutionContextFactory>, debounce: Duration) -> bool {
    let (sender, events) = channel();
    let watcher = match notify::recommended_watcher(sender) {
        Ok(watcher) => watcher,
        Err(err) => {
            tracing::error!(error = %err, "Could not start the dev file watcher; changed files will not reload");
            moqui_core::startup::integration(factory, NAME, moqui_core::startup::State::failed(err.to_string()));
            return false;
        }
    };
    let dev = Arc::new(DevWatcher {
        watcher: Mutex::new(watcher),
        watched: Mutex::new(BTreeSet::new()),
        roots: Mutex::new(Vec::new()),
        open_dirs: Mutex::new(BTreeSet::new()),
        open_files: Mutex::new(BTreeSet::new()),
    });
    let started = std::time::Instant::now();
    let mut trees: Vec<PathBuf> = factory
        .components()
        .iter()
        .map(|component| component.location.clone())
        .collect();
    let conf = factory.runtime_dir().join("conf");
    if conf.is_dir() {
        trees.push(conf.clone());
    }
    // the runtime conf when it is not under runtime/conf: runtime/MoquiConf.xml, or a MOQUI_CONF elsewhere
    let singles: Vec<PathBuf> = moqui_core::context::runtime_conf_file(factory.runtime_dir())
        .as_deref()
        .and_then(Path::parent)
        .filter(|parent| !parent.starts_with(&conf))
        .map(Path::to_path_buf)
        .into_iter()
        .collect();
    dev.watch_all(&trees, &singles);
    moqui_core::startup::integration(
        factory,
        NAME,
        moqui_core::startup::State::on(format!(
            "watching {} directories of {} components ({} ms); a changed file reloads what it defines",
            lock(&dev.watched).len(),
            factory.components().len(),
            started.elapsed().as_millis()
        )),
    );
    factory.extension::<Arc<DevWatcher>>(|_| Arc::clone(&dev));
    let weak = Arc::downgrade(factory);
    let spawned = std::thread::Builder::new()
        .name("dev-reload".into())
        .spawn(framework_thread(move || run(&weak, &dev, &events, debounce)));
    if let Err(err) = spawned {
        tracing::error!(error = %err, "Could not start the dev reload thread");
        return false;
    }
    true
}

impl DevWatcher {
    /// Watch `dir` and each directory under it but the skipped ones.
    fn watch_tree(&self, dir: &Path) {
        self.watch_all(&[dir.to_path_buf()], &[]);
    }

    /// Watch each of `trees` with each directory under it but the skipped ones, and each of `singles` alone, in one
    /// batch: the FSEvents backend (macOS) rebuilds its stream on every watch call, so a call per directory costs the
    /// square of their number (a minute and more at the start of a dev runtime's server), and a batch rebuilds it once.
    /// A directory that cannot be watched is logged and the rest are watched.
    fn watch_all(&self, trees: &[PathBuf], singles: &[PathBuf]) {
        let mut ops = Vec::new();
        {
            let mut watched = lock(&self.watched);
            for dir in singles {
                if watched.insert(dir.clone()) {
                    ops.push(PathOp::watch_non_recursive(dir));
                }
            }
            let mut pending = trees.to_vec();
            if RECURSIVE {
                let mut roots = lock(&self.roots);
                for dir in std::mem::take(&mut pending) {
                    if roots.iter().any(|root| dir.starts_with(root)) || !dir.is_dir() {
                        continue;
                    }
                    watched.insert(dir.clone());
                    ops.push(PathOp::watch_recursive(&dir));
                    roots.push(dir);
                }
            }
            while let Some(dir) = pending.pop() {
                if !watched.insert(dir.clone()) {
                    continue;
                }
                let Ok(entries) = std::fs::read_dir(&dir) else {
                    tracing::warn!("Dev reload cannot read {}; its files will not reload", dir.display());
                    continue;
                };
                ops.push(PathOp::watch_non_recursive(&dir));
                for entry in entries.flatten() {
                    let path = entry.path();
                    let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
                    if is_dir && !skipped(&path) {
                        pending.push(path);
                    }
                }
            }
        }
        if ops.is_empty() {
            return;
        }
        let mut watcher = lock(&self.watcher);
        while !ops.is_empty() {
            let Err(err) = watcher.update_paths(std::mem::take(&mut ops)) else {
                break;
            };
            let Some(failed) = err.origin else {
                tracing::warn!(error = %err.source, "Dev reload cannot watch its directories; files will not reload");
                break;
            };
            tracing::warn!(
                error = %err.source,
                "Dev reload cannot watch {}; its files will not reload",
                failed.as_path().display()
            );
            ops = err.remaining;
        }
    }
}

impl DevWatcher {
    /// Watch the directories of `files` that are not watched already (a component's, or in a recursive tree), each on
    /// its own, and stop watching those of the last call no open file is in now.
    fn watch_open(&self, files: &[PathBuf]) {
        let dirs: BTreeSet<PathBuf> = {
            let watched = lock(&self.watched);
            files
                .iter()
                .filter_map(|file| file.parent())
                .filter(|dir| dir.is_dir() && !watched.contains(*dir) && !self.covered(dir))
                .map(Path::to_path_buf)
                .collect()
        };
        *lock(&self.open_files) = files.iter().cloned().collect();
        let mut open_dirs = lock(&self.open_dirs);
        if *open_dirs == dirs {
            return;
        }
        let mut watcher = lock(&self.watcher);
        for dir in open_dirs.difference(&dirs) {
            if let Err(err) = watcher.unwatch(dir) {
                tracing::debug!(error = %err, "Dev reload: {} was not watched", dir.display());
            }
        }
        for dir in dirs.difference(&open_dirs) {
            if let Err(err) = watcher.watch(dir, RecursiveMode::NonRecursive) {
                tracing::warn!(error = %err, "Dev reload cannot watch {}; edits there will not reach its open tabs", dir.display());
            }
        }
        *open_dirs = dirs;
    }

    /// For a path in a directory watched only for its open files: whether it is one of them; `None` for any other path.
    fn open_only(&self, path: &Path) -> Option<bool> {
        let dir = path.parent()?;
        if !lock(&self.open_dirs).contains(dir) {
            return None;
        }
        Some(lock(&self.open_files).contains(path))
    }

    /// Whether `dir` is in a recursively watched tree: a new directory there needs no watch of its own.
    fn covered(&self, dir: &Path) -> bool {
        lock(&self.roots).iter().any(|root| dir.starts_with(root))
    }

    /// Whether `dir` is, or is in, a skipped directory of a recursively watched tree (whose events are dropped).
    fn in_skipped(&self, dir: &Path) -> bool {
        lock(&self.roots)
            .iter()
            .filter_map(|root| dir.strip_prefix(root).ok())
            .any(|rest| {
                rest.components()
                    .any(|part| part.as_os_str().to_str().is_some_and(|name| SKIPPED.contains(&name)))
            })
    }
}

fn run(
    factory: &Weak<ExecutionContextFactory>,
    dev: &DevWatcher,
    events: &Receiver<notify::Result<notify::Event>>,
    debounce: Duration,
) {
    let mut changed: BTreeSet<PathBuf> = BTreeSet::new();
    // when the changes are taken: `debounce` after the last change, however many other events (a file opened, as the
    // index build or an editor does) come meanwhile
    let mut due: Option<Instant> = None;
    loop {
        let wait = match due {
            Some(at) => at.saturating_duration_since(Instant::now()),
            None => Duration::from_secs(5),
        };
        let event = if wait.is_zero() {
            Err(RecvTimeoutError::Timeout)
        } else {
            events.recv_timeout(wait)
        };
        match event {
            Ok(Ok(event)) => {
                if matches!(event.kind, EventKind::Access(_)) {
                    continue;
                }
                let created = matches!(event.kind, EventKind::Create(_));
                for path in event.paths {
                    // in a directory watched for its open files only: those files, and nothing else of it
                    if let Some(open) = dev.open_only(&path) {
                        if open {
                            changed.insert(path);
                        }
                        continue;
                    }
                    if path.is_dir() {
                        if skipped(&path) || dev.in_skipped(&path) {
                            continue;
                        }
                        // A new directory: watch it and what is in it (in a recursive tree, already watched, when it
                        // is created), and take its files as changed.
                        if dev.covered(&path) {
                            if created {
                                collect_files(&path, &mut changed);
                            }
                        } else if !lock(&dev.watched).contains(&path) {
                            dev.watch_tree(&path);
                            collect_files(&path, &mut changed);
                        }
                        continue;
                    }
                    if !ignored_name(&path) && !path.parent().is_some_and(|dir| dev.in_skipped(dir)) {
                        changed.insert(path);
                    }
                }
                if !changed.is_empty() {
                    due = Some(Instant::now() + debounce);
                }
            }
            Ok(Err(err)) => tracing::warn!(error = %err, "Dev reload watch error"),
            Err(RecvTimeoutError::Timeout) => {
                due = None;
                let Some(factory) = factory.upgrade() else {
                    return;
                };
                if changed.is_empty() {
                    continue;
                }
                let paths: Vec<PathBuf> = std::mem::take(&mut changed)
                    .into_iter()
                    .filter(|path| !crate::reload::already_reloaded(&factory, path))
                    .collect();
                if paths.is_empty() {
                    continue;
                }
                let report = crate::reload_paths(&factory, &paths);
                if report.files.is_empty() {
                    continue;
                }
                let problems = report.problems().count();
                if problems > 0 {
                    tracing::warn!("Dev reload: {} ({problems} problems)", report.summary());
                    for problem in report.problems() {
                        tracing::warn!("  {}: {}", problem.path, problem.message);
                    }
                } else {
                    tracing::info!("Dev reload: {}", report.summary());
                }
            }
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn collect_files(dir: &Path, into: &mut BTreeSet<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if !skipped(&path) {
                collect_files(&path, into);
            }
        } else if !ignored_name(&path) {
            into.insert(path);
        }
    }
}

fn skipped(dir: &Path) -> bool {
    dir.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| SKIPPED.contains(&name))
}

/// An editor's backup, swap or temporary file.
fn ignored_name(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return true;
    };
    name.starts_with(".#")
        || name.ends_with('~')
        || name.ends_with(".swp")
        || name.ends_with(".swx")
        || name.ends_with(".tmp")
        || name == "4913"
        || (name.starts_with('.') && name.contains(".moqui-save"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skipped_directories_and_editor_files() {
        assert!(skipped(Path::new("/x/comp/.git")));
        assert!(skipped(Path::new("/x/comp/target")));
        assert!(!skipped(Path::new("/x/comp/service")));
        assert!(ignored_name(Path::new("/x/a.xml~")));
        assert!(ignored_name(Path::new("/x/.a.xml.swp")));
        assert!(ignored_name(Path::new("/x/.#a.xml")));
        assert!(ignored_name(Path::new("/x/4913")));
        assert!(!ignored_name(Path::new("/x/a.xml")));
    }

    /// The descriptors this process has open (macOS and Linux list them in /dev/fd), 0 where it cannot tell.
    fn open_descriptors() -> usize {
        std::fs::read_dir("/dev/fd").map_or(0, |entries| entries.count())
    }

    /// A component's directories are watched in one batch: on macOS a watch call per directory rebuilt the FSEvents
    /// stream each time, and the 266 directories of a dev runtime took 40 s before the server listened.
    #[test]
    fn a_tree_of_directories_is_watched_at_once() {
        let root = std::env::temp_dir().join(format!("moqui-watch-tree-{}", std::process::id()));
        for a in 0..20 {
            for b in 0..15 {
                std::fs::create_dir_all(root.join(format!("d{a}/e{b}"))).unwrap();
            }
        }
        std::fs::create_dir_all(root.join("d0/node_modules/x")).unwrap();
        let (sender, _events) = channel();
        let dev = DevWatcher {
            watcher: Mutex::new(notify::recommended_watcher(sender).unwrap()),
            watched: Mutex::new(BTreeSet::new()),
            roots: Mutex::new(Vec::new()),
            open_dirs: Mutex::new(BTreeSet::new()),
            open_files: Mutex::new(BTreeSet::new()),
        };
        let descriptors = open_descriptors();
        let started = Instant::now();
        dev.watch_tree(&root);
        let took = started.elapsed();
        let watched = lock(&dev.watched).len();
        let held = open_descriptors().saturating_sub(descriptors);
        let skipped_dir = dev.in_skipped(&root.join("d0/node_modules/x"));
        let covered = dev.covered(&root.join("d3/e4/new"));
        drop(dev);
        let _ = std::fs::remove_dir_all(&root);
        if RECURSIVE {
            assert_eq!(watched, 1, "the tree is one watch");
            assert!(
                skipped_dir && covered,
                "its node_modules' events are dropped, a new directory in it is covered"
            );
        } else {
            assert_eq!(
                watched,
                1 + 20 + 20 * 15,
                "the root, its directories and theirs, not node_modules"
            );
        }
        // FSEvents holds each watched root's ancestors: a root a directory held thousands, past what a spawn can use
        assert!(held < 100, "watching the tree holds {held} descriptors");
        assert!(
            took < Duration::from_secs(5),
            "watching {watched} directories took {took:?}"
        );
    }
}
