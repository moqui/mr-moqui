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
//! The last result of each spec file (docs/Build-Test.md, "The last results"): `moqui test` and `moqui test-client` keep one
//! small file for each spec under `runtime/tmp/spec-results/`, at the spec's own path, as the spec ends ([`Keeper`]), and Dev
//! AIDE shows them on the steps of a test scenario ([`read`]).
//!
//! A feature's result says when it ran, the hash of the very spec file, and which `moqui` ran it, since a run of some features
//! replaces only theirs. A file is written whole beside its place and moved there, so a reader never sees half of one, and two
//! runs of one spec at once take turns. Nothing here fails a run: what cannot be written is one warning.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use moqui_core::context::layout;

use super::features::EVERY_FEATURE;
use super::{CaseResult, Failure, Outcome, SpecFile, SpecResult};

/// Where the results are, in the runtime directory.
pub const RESULTS_DIR: &str = "tmp/spec-results";
/// The file that two writers take turns by, and how long one waits for its turn before it writes all the same.
const LOCK: &str = ".lock";
const LOCK_WAIT: Duration = Duration::from_millis(200);
/// The ends of a result file's name, and of one that is being written; one left by a run that died goes after an hour.
const RESULT: &str = ".json";
const PART: &str = ".part";
const PART_KEPT: Duration = Duration::from_secs(3600);
/// The most bytes of a result file that is read, and characters of a failure's line.
const MOST_BYTES: u64 = 4 * 1024 * 1024;
const LINE_CHARS: usize = 300;

/// A run of a spec file: when, of which text, and by which `moqui`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Ran {
    /// When the spec ended, in UTC (`2026-12-26T14:03:22.120Z`).
    pub date: String,
    /// The SHA-256 of the spec file's text.
    pub hash: String,
    /// The version, package and source revision of the `moqui` that ran it.
    pub moqui: String,
}

impl Ran {
    /// Now, of the spec whose text is `source`, by this `moqui`.
    fn now(source: &str) -> Self {
        let now = jiff::Timestamp::now();
        let now = jiff::Timestamp::from_millisecond(now.as_millisecond()).unwrap_or(now);
        Self {
            date: now.to_string(),
            hash: spec_hash(source.as_bytes()),
            moqui: this_moqui(),
        }
    }

    /// When, in milliseconds of the epoch; `None` for a date that does not read.
    #[must_use]
    pub fn millis(&self) -> Option<i64> {
        let date: jiff::Timestamp = self.date.parse().ok()?;
        Some(date.as_millisecond())
    }
}

/// What tells the text of a spec file from another.
#[must_use]
pub fn spec_hash(text: &[u8]) -> String {
    Sha256::digest(text).iter().map(|byte| format!("{byte:02x}")).collect()
}

/// This `moqui`, in words: `0.1.0 dev 5f96b2622a11`.
#[must_use]
pub fn this_moqui() -> String {
    use moqui_core::build_info::{git_revision, package};
    let revision: String = git_revision().chars().take(12).collect();
    [env!("CARGO_PKG_VERSION"), package(), &revision]
        .into_iter()
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// What came of a feature.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Came {
    Passed,
    Failed,
    /// `ignore` on the feature.
    Ignored,
    /// Not run: what the feature needs is not there, or the spec's setup or an earlier feature of a stepwise spec failed.
    Skipped,
}

/// A feature's outcome in a run, or a `where` row's.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeatureCame {
    pub name: String,
    pub outcome: Came,
    /// The first line of a failure, or the reason of one that is ignored or was skipped.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub line: String,
}

impl FeatureCame {
    fn of(case: &CaseResult) -> Self {
        let (outcome, line) = match &case.outcome {
            Outcome::Passed => (Came::Passed, String::new()),
            Outcome::Failed(failure) => (Came::Failed, first_line(&failure.message)),
            Outcome::Ignored(reason) => (Came::Ignored, first_line(reason)),
            Outcome::Skipped(reason) => (Came::Skipped, first_line(reason)),
        };
        Self {
            name: case.name.clone(),
            outcome,
            line,
        }
    }
}

/// The first line of `message` that says something, cut to a line's length: a heading that ends with a colon (`Condition not
/// satisfied:`) has the line below it with it.
#[must_use]
pub fn first_line(message: &str) -> String {
    let mut lines = message.lines().map(str::trim).filter(|line| !line.is_empty());
    let mut line = lines.next().unwrap_or_default().to_string();
    if line.ends_with(':') {
        if let Some(next) = lines.next() {
            line.push(' ');
            line.push_str(next);
        }
    }
    if line.chars().count() > LINE_CHARS {
        line = line.chars().take(LINE_CHARS - 3).collect::<String>() + "...";
    }
    line
}

/// A feature's last result, with the run it is of.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeatureLast {
    #[serde(flatten)]
    pub came: FeatureCame,
    #[serde(flatten)]
    pub ran: Ran,
}

/// The last results of a spec file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecLast {
    /// The spec, as reports show it: `mr-mantle/test/order/OrderToCashBasicFlow.spec.js`.
    pub spec: String,
    /// The last run of it, of all its features or some.
    #[serde(flatten)]
    pub ran: Ran,
    /// What went wrong in that run beside its features: the file did not load, or its setup or cleanup failed.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub problem: String,
    /// Whether every `where` row of it is here: a run of all its features was kept, and what ran since are some of them. Without
    /// it a feature may have rows that never ran in this runtime.
    #[serde(default)]
    pub whole: bool,
    pub features: Vec<FeatureLast>,
}

impl SpecLast {
    fn of(spec: &SpecFile, result: &SpecResult) -> Self {
        let ran = Ran::now(&spec.source);
        let failed = |failure: &Option<Failure>| {
            failure
                .as_ref()
                .map(|failure| format!("{}: {}", failure.block, first_line(&failure.message)))
        };
        // a spec that needs what this moqui is built without has this one case
        let not_run = || {
            let case = result.cases.iter().find(|case| case.name == EVERY_FEATURE)?;
            Some(FeatureCame::of(case).line)
        };
        Self {
            spec: spec.display.clone(),
            problem: failed(&result.setup_failure)
                .or_else(|| failed(&result.cleanup_failure))
                .or_else(not_run)
                .unwrap_or_default(),
            whole: false,
            features: result
                .cases
                .iter()
                .filter(|case| case.name != EVERY_FEATURE)
                .map(|case| FeatureLast {
                    came: FeatureCame::of(case),
                    ran: ran.clone(),
                })
                .collect(),
            ran,
        }
    }

    /// This run of the spec's features whose name contains `asked`, with what `earlier` says of the others. One that was asked
    /// for and did not run is gone from the spec, as a `where` row that was taken out.
    fn with_others_of(mut self, earlier: SpecLast, asked: &str) -> Self {
        let mut all = earlier.features;
        all.retain(|had| {
            let name = &had.came.name;
            !name.contains(asked) && !self.features.iter().any(|now| now.came.name == *name)
        });
        all.append(&mut self.features);
        Self {
            features: all,
            whole: earlier.whole,
            ..self
        }
    }
}

/// The result file of the spec `spec` (`<component>/test/...`) in the results directory `dir`; `None` for a name that is no
/// path below it.
fn file_of(dir: &Path, spec: &str) -> Option<PathBuf> {
    let plain = |part: &str| !part.is_empty() && !part.starts_with('.') && !part.contains(['\\', ':']);
    (spec.contains('/') && spec.split('/').all(plain)).then(|| dir.join(format!("{spec}{RESULT}")))
}

/// The last results of the spec `spec` (`<component>/test/...`) in the runtime directory `runtime`; `None` when there are none
/// that read.
#[must_use]
pub fn read(runtime: &Path, spec: &str) -> Option<SpecLast> {
    let last = read_file(&file_of(&runtime.join(RESULTS_DIR), spec)?)?;
    (last.spec == spec).then_some(last)
}

fn read_file(path: &Path) -> Option<SpecLast> {
    if std::fs::metadata(path).ok()?.len() > MOST_BYTES {
        return None;
    }
    let text = std::fs::read(path).ok()?;
    serde_json::from_slice(&text)
        .map_err(|err| tracing::debug!("{} does not read: {err}", path.display()))
        .ok()
}

/// Keeps the results of a run's specs.
#[derive(Debug)]
pub struct Keeper {
    dir: PathBuf,
    /// The components of the runtime: a spec of any other directory (a path given to `moqui test-client`) is not of these files.
    components: Vec<PathBuf>,
    /// One could not be written, which was said: another that fails like it is not.
    failed: AtomicBool,
}

impl Keeper {
    /// Of the runtime directory `runtime`; it keeps nothing where that is none.
    #[must_use]
    pub fn of(runtime: &Path) -> Self {
        let components = if layout::is_runtime(runtime) {
            layout::component_dirs(runtime, &layout::Set::ALL)
                .into_iter()
                .filter_map(|(_, dir)| std::fs::canonicalize(dir).ok())
                .collect()
        } else {
            Vec::new()
        };
        Self {
            dir: runtime.join(RESULTS_DIR),
            components,
            failed: AtomicBool::new(false),
        }
    }

    fn takes(&self, component: &Path) -> bool {
        std::fs::canonicalize(component).is_ok_and(|dir| self.components.contains(&dir))
    }

    /// Keep `result`, a run of `spec` of the component at `component`: of all its features, or of those whose name contains
    /// `asked` (the runner's own rule), which leaves the others' as they are. A failure is a warning, once in a run, and the next
    /// spec is kept all the same.
    pub fn keep(&self, component: &Path, spec: &SpecFile, result: &SpecResult, asked: Option<&str>) {
        // none of its features has the name asked for: nothing ran
        let nothing = asked.is_some() && result.cases.is_empty() && result.setup_failure.is_none();
        let Some(path) = file_of(&self.dir, &spec.display).filter(|_| !nothing && self.takes(component)) else {
            return;
        };
        // a file that did not load, or that this moqui does not run, says so of every feature
        let ran = result.cases.iter().any(|case| case.name != EVERY_FEATURE);
        let last = SpecLast {
            whole: ran && asked.is_none(),
            ..SpecLast::of(spec, result)
        };
        if let Err(err) = self.write(&path, last, asked.filter(|_| ran)) {
            if !self.failed.swap(true, Ordering::Relaxed) {
                tracing::warn!(
                    "The result of {} is not kept, nor of any other spec of this run that fails like it (said once): {}: {err}",
                    spec.display,
                    path.display()
                );
            }
        }
    }

    fn write(&self, path: &Path, last: SpecLast, asked: Option<&str>) -> std::io::Result<()> {
        static WRITES: AtomicU64 = AtomicU64::new(0);
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
            return Ok(());
        };
        std::fs::create_dir_all(folder)?;
        let _turn = turn(&self.dir);
        let last = match asked.and_then(|asked| Some((read_file(path)?, asked))) {
            Some((earlier, asked)) => last.with_others_of(earlier, asked),
            None => last,
        };
        let number = WRITES.fetch_add(1, Ordering::Relaxed);
        let part = folder.join(format!(
            ".{}.{}-{number}{PART}",
            name.to_string_lossy(),
            std::process::id()
        ));
        let written =
            std::fs::write(&part, serde_json::to_vec_pretty(&last)?).and_then(|()| std::fs::rename(&part, path));
        if written.is_err() {
            let _ = std::fs::remove_file(&part);
        }
        written
    }

    /// Take away the results of the specs that are gone from the component `name` at `component`.
    pub fn sweep(&self, name: &str, component: &Path) {
        let of_component = self.dir.join(name);
        if file_of(&self.dir, &format!("{name}/test")).is_none() || !self.takes(component) {
            return;
        }
        let mut folders = vec![of_component.clone()];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
                let path = entry.path();
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                if kind.is_dir() {
                    folders.push(path);
                    continue;
                }
                let name = entry.file_name().to_string_lossy().into_owned();
                let gone = if name.ends_with(PART) {
                    let age = entry.metadata().and_then(|meta| meta.modified()).ok();
                    age.and_then(|modified| SystemTime::now().duration_since(modified).ok())
                        .is_some_and(|age| age > PART_KEPT)
                } else {
                    let spec = path.with_extension("");
                    name.ends_with(RESULT)
                        && spec
                            .strip_prefix(&of_component)
                            .is_ok_and(|spec| !component.join(spec).is_file())
                };
                if gone {
                    if let Err(err) = std::fs::remove_file(&path) {
                        tracing::warn!("{} is of no spec and was not removed: {err}", path.display());
                    }
                }
            }
        }
    }
}

/// The turn of a writer in the results directory `dir`, held until it is dropped: two that read and write one file at once
/// would lose what one of them wrote. `None` when it did not come in time, as when a stopped process holds it.
fn turn(dir: &Path) -> Option<std::fs::File> {
    // Windows locks no file that is open only to append
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(LOCK))
        .ok()?;
    let asked = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Some(file),
            Err(std::fs::TryLockError::WouldBlock) if asked.elapsed() < LOCK_WAIT => {
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(_) => return None,
        }
    }
}

#[cfg(test)]
#[path = "results_tests.rs"]
mod tests;
