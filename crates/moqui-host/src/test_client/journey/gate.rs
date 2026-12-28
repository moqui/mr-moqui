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

//! Journey catalogs (`test/journeys/catalog.txt`), run reports (`report.json`), and `moqui journey gate`:
//! verifying that every required artifact exists and passed, and that every catalog entry has a journey file.

use std::path::{Path, PathBuf};

use moqui_lib::error::Error;
use serde_json::{json, Value};

/// One entry in `test/journeys/catalog.txt`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CatalogEntry {
    /// Journey id relative to `test/journeys/`, without `.journey.js` (e.g. `Sales/LeadToWon`).
    pub id: String,
    /// Present when quarantined with an explicit reason (`<id> quarantine: <reason>`).
    pub quarantine: Option<String>,
}

/// Parse `test/journeys/catalog.txt`: blank lines and `#` comments are skipped; an optional
/// `quarantine: <reason>` (or `quarantined: <reason>`) suffix marks a quarantined journey.
pub(crate) fn parse_catalog(text: &str) -> Vec<CatalogEntry> {
    let mut entries = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (id, quarantine) = if let Some((left, reason)) = split_quarantine(line) {
            let left = left.trim_end_matches('#').trim();
            (left.to_string(), Some(reason.to_string()))
        } else {
            let head = line.split_once('#').map_or(line, |(left, _)| left.trim());
            (head.to_string(), None)
        };
        let id = id.trim_end_matches(".journey.js").trim().to_string();
        if !id.is_empty() {
            entries.push(CatalogEntry { id, quarantine });
        }
    }
    entries
}

fn split_quarantine(text: &str) -> Option<(&str, &str)> {
    for marker in ["quarantine:", "quarantined:"] {
        if let Some((left, right)) = text.split_once(marker) {
            let reason = right.trim();
            return Some((left.trim(), if reason.is_empty() { "quarantined" } else { reason }));
        }
    }
    None
}

/// Check that every catalog entry in `catalog_path` has its `<id>.journey.js` file beside it.
/// Returns a list of missing journey messages.
pub(crate) fn missing_catalog_files(catalog_path: &Path) -> Result<Vec<String>, Error> {
    let text = std::fs::read_to_string(catalog_path)
        .map_err(|err| Error::new(format!("could not read catalog {}: {err}", catalog_path.display())))?;
    let base = catalog_path.parent().unwrap_or_else(|| Path::new("."));
    let mut missing = Vec::new();
    for entry in parse_catalog(&text) {
        let file = base.join(format!("{}.journey.js", entry.id));
        if !file.is_file() {
            missing.push(format!(
                "catalog journey {} has no file at {}",
                entry.id,
                file.display()
            ));
        }
    }
    Ok(missing)
}

/// Outcome of one journey at one viewport, serialized into `report.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct JourneyOutcome {
    pub component: String,
    pub name: String,
    pub viewport: String,
    pub ok: bool,
    pub quarantined: Option<String>,
    pub transcript_diffs: Vec<String>,
    pub layout_always_failures: Vec<String>,
    pub layout_significant: Vec<String>,
    pub layout_minor: Vec<String>,
    pub loading_failures: Vec<String>,
    pub errors: Vec<String>,
    pub screenshots: Vec<String>,
}

impl JourneyOutcome {
    fn to_json(&self) -> Value {
        let mut obj = serde_json::Map::new();
        obj.insert("component".into(), json!(self.component));
        obj.insert("name".into(), json!(self.name));
        obj.insert("viewport".into(), json!(self.viewport));
        obj.insert("ok".into(), json!(self.ok));
        if let Some(q) = &self.quarantined {
            obj.insert("quarantined".into(), json!(q));
        }
        obj.insert("transcriptDiffs".into(), json!(self.transcript_diffs));
        obj.insert("layoutAlwaysFailures".into(), json!(self.layout_always_failures));
        obj.insert("layoutSignificant".into(), json!(self.layout_significant));
        obj.insert("layoutMinor".into(), json!(self.layout_minor));
        obj.insert("loadingFailures".into(), json!(self.loading_failures));
        obj.insert("errors".into(), json!(self.errors));
        obj.insert("screenshots".into(), json!(self.screenshots));
        Value::Object(obj)
    }

    fn from_json(value: &Value) -> Result<Self, String> {
        let obj = value.as_object().ok_or("journey entry must be a JSON object")?;
        let ok = obj
            .get("ok")
            .and_then(Value::as_bool)
            .ok_or("journey entry missing boolean 'ok'")?;
        Ok(Self {
            component: str_field(obj, "component"),
            name: str_field(obj, "name"),
            viewport: str_field(obj, "viewport"),
            ok,
            quarantined: obj.get("quarantined").and_then(Value::as_str).map(str::to_string),
            transcript_diffs: str_list(obj, "transcriptDiffs"),
            layout_always_failures: str_list(obj, "layoutAlwaysFailures"),
            layout_significant: str_list(obj, "layoutSignificant"),
            layout_minor: str_list(obj, "layoutMinor"),
            loading_failures: str_list(obj, "loadingFailures"),
            errors: str_list(obj, "errors"),
            screenshots: str_list(obj, "screenshots"),
        })
    }

    /// Collect all failure lines for this journey outcome.
    pub(crate) fn failure_lines(&self) -> Vec<String> {
        let mut out = Vec::new();
        let prefix = format!("{}/{} [{}]", self.component, self.name, self.viewport);
        for line in &self.errors {
            out.push(format!("{prefix}: error: {line}"));
        }
        for line in &self.transcript_diffs {
            out.push(format!("{prefix}: transcript: {line}"));
        }
        for line in &self.layout_always_failures {
            out.push(format!("{prefix}: layout: {line}"));
        }
        for line in &self.layout_significant {
            out.push(format!("{prefix}: layout significant: {line}"));
        }
        for line in &self.loading_failures {
            out.push(format!("{prefix}: loading: {line}"));
        }
        out
    }
}

/// Top-level `report.json` written by `moqui journey run` and `moqui journey upgrade` and read by `moqui journey gate`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct RunReport {
    pub kind: String,
    pub ok: bool,
    pub viewport: String,
    pub journeys: Vec<JourneyOutcome>,
    pub missing_catalog: Vec<String>,
    pub time_failures: Vec<String>,
    pub time_moved: Vec<String>,
    pub failures: Vec<String>,
}

impl RunReport {
    fn to_json(&self) -> Value {
        json!({
            "kind": self.kind,
            "ok": self.ok,
            "viewport": self.viewport,
            "journeys": self.journeys.iter().map(JourneyOutcome::to_json).collect::<Vec<_>>(),
            "missingCatalog": self.missing_catalog,
            "timeFailures": self.time_failures,
            "timeMoved": self.time_moved,
            "failures": self.failures,
        })
    }

    fn from_json(value: &Value) -> Result<Self, String> {
        let obj = value.as_object().ok_or("report must be a JSON object")?;
        let ok = obj
            .get("ok")
            .and_then(Value::as_bool)
            .ok_or("report missing boolean 'ok'")?;
        let mut journeys = Vec::new();
        if let Some(items) = obj.get("journeys").and_then(Value::as_array) {
            for item in items {
                journeys.push(JourneyOutcome::from_json(item)?);
            }
        }
        Ok(Self {
            kind: str_field(obj, "kind"),
            ok,
            viewport: str_field(obj, "viewport"),
            journeys,
            missing_catalog: str_list(obj, "missingCatalog"),
            time_failures: str_list(obj, "timeFailures"),
            time_moved: str_list(obj, "timeMoved"),
            failures: str_list(obj, "failures"),
        })
    }

    /// Compute `self.ok` from all recorded failures.
    pub(crate) fn compute_ok(&mut self) {
        self.ok = self.failures.is_empty()
            && self.missing_catalog.is_empty()
            && self.time_failures.is_empty()
            && self
                .journeys
                .iter()
                .all(|journey| journey.ok || journey.quarantined.is_some());
    }

    /// Collect all failure descriptions from this report.
    pub(crate) fn all_failures(&self) -> Vec<String> {
        let mut out = Vec::new();
        out.extend(self.failures.iter().cloned());
        out.extend(self.missing_catalog.iter().cloned());
        out.extend(self.time_failures.iter().cloned());
        for journey in &self.journeys {
            if !journey.ok && journey.quarantined.is_none() {
                let lines = journey.failure_lines();
                if lines.is_empty() {
                    out.push(format!(
                        "{}/{} [{}]: failed",
                        journey.component, journey.name, journey.viewport
                    ));
                } else {
                    out.extend(lines);
                }
            }
        }
        out
    }
}

fn str_field(obj: &serde_json::Map<String, Value>, key: &str) -> String {
    obj.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}

fn str_list(obj: &serde_json::Map<String, Value>, key: &str) -> Vec<String> {
    obj.get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect()
}

/// Write `report.json` into `out_dir`.
pub(crate) fn write_report(out_dir: &Path, report: &RunReport) -> Result<PathBuf, Error> {
    std::fs::create_dir_all(out_dir)
        .map_err(|err| Error::new(format!("could not create {}: {err}", out_dir.display())))?;
    let path = out_dir.join("report.json");
    let text = serde_json::to_string_pretty(&report.to_json())
        .map_err(|err| Error::new(format!("could not format journey report: {err}")))?;
    std::fs::write(&path, text).map_err(|err| Error::new(format!("could not write {}: {err}", path.display())))?;
    Ok(path)
}

/// Options for `moqui journey gate`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GateArgs {
    /// Artifact names (or paths below the root) that must exist and pass.
    pub require: Vec<String>,
    /// Root directory containing artifacts (defaults to `MOQUI_CI_NEEDS` if set, else `.`).
    pub artifacts: Option<PathBuf>,
    /// Catalog files to verify for missing journey files.
    pub catalogs: Vec<PathBuf>,
}

/// The directories below an artifact's own that its `report.json` is looked for in: an artifact keeps its paths as
/// they were uploaded (`<job>/<artifact>/journey-results/report.json`).
const REPORT_DEPTH: usize = 6;

/// A required artifact's report: `<root>/<name>` or `<root>/<job>/<name>` (CI's `$MOQUI_CI_NEEDS/<job>/<artifact>/`), a
/// file, or a directory with one `report.json` at or below it. Nowhere but below `root`, so a file of the checkout does not
/// stand for an artifact. Why not: none is there, or several are and which one counts is not known.
pub(crate) fn resolve_artifact_report(root: &Path, name: &str) -> Result<PathBuf, String> {
    if !Path::new(name)
        .components()
        .all(|part| matches!(part, std::path::Component::Normal(_) | std::path::Component::CurDir))
    {
        return Err(format!("not a name below {}", root.display()));
    }
    let mut places = vec![root.join(name)];
    let mut jobs = child_dirs(root);
    jobs.sort();
    places.extend(jobs.iter().map(|job| job.join(name)));
    let mut found = Vec::new();
    for place in places {
        if place.is_file() {
            found.push(place);
        } else {
            reports_below(&place, REPORT_DEPTH, &mut found);
        }
    }
    match found.len() {
        0 => Err(format!("MISSING (no report.json under {})", root.display())),
        1 => Ok(found.remove(0)),
        _ => Err(format!(
            "several reports: {}",
            found
                .iter()
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

/// The directories in `dir`, no link followed.
fn child_dirs(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect()
}

fn reports_below(dir: &Path, depth: usize, found: &mut Vec<PathBuf>) {
    let report = dir.join("report.json");
    if report.is_file() {
        found.push(report);
    }
    if depth > 0 {
        for child in child_dirs(dir) {
            reports_below(&child, depth - 1, found);
        }
    }
}

/// Evaluate `moqui journey gate`: every required artifact must exist, parse as a `RunReport`, and pass (`ok == true`),
/// and every named catalog must have all its journey files present.
pub(crate) fn run_gate(args: &GateArgs, print: &mut dyn FnMut(&str)) -> Result<(), Error> {
    if args.require.is_empty() && args.catalogs.is_empty() {
        return Err(Error::new(
            "moqui journey gate needs --require <artifact,...> or --catalog <file>\nRun 'moqui help journey' for details.",
        ));
    }
    let root = args
        .artifacts
        .clone()
        .or_else(|| {
            std::env::var("MOQUI_CI_NEEDS")
                .ok()
                .filter(|value| !value.trim().is_empty())
                .map(PathBuf::from)
        })
        .unwrap_or_else(|| PathBuf::from("."));

    let mut problems = Vec::new();
    for name in &args.require {
        let path = match resolve_artifact_report(&root, name) {
            Ok(path) => path,
            Err(reason) => {
                let msg = format!("{name}: {reason}");
                print(&format!("FAIL {msg}"));
                problems.push(msg);
                continue;
            }
        };
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(err) => {
                let msg = format!("{name}: unreadable report {}: {err}", path.display());
                print(&format!("FAIL {msg}"));
                problems.push(msg);
                continue;
            }
        };
        let parsed_val: Value = match serde_json::from_str(&text) {
            Ok(value) => value,
            Err(err) => {
                let msg = format!("{name}: invalid report {}: {err}", path.display());
                print(&format!("FAIL {msg}"));
                problems.push(msg);
                continue;
            }
        };
        let report = match RunReport::from_json(&parsed_val) {
            Ok(report) => report,
            Err(err) => {
                let msg = format!("{name}: invalid report {}: {err}", path.display());
                print(&format!("FAIL {msg}"));
                problems.push(msg);
                continue;
            }
        };
        let failures = report.all_failures();
        if report.ok && failures.is_empty() {
            print(&format!(
                "PASS {name}: {} journey(s) ({})",
                report.journeys.len(),
                path.display()
            ));
            for moved in &report.time_moved {
                print(&format!("  time moved: {moved}"));
            }
        } else {
            print(&format!(
                "FAIL {name}: {} failure(s) ({})",
                failures.len().max(1),
                path.display()
            ));
            if failures.is_empty() {
                let msg = format!("{name}: report marked ok=false");
                print(&format!("  {msg}"));
                problems.push(msg);
            } else {
                for failure in failures {
                    print(&format!("  {failure}"));
                    problems.push(format!("{name}: {failure}"));
                }
            }
        }
    }

    for catalog in &args.catalogs {
        match missing_catalog_files(catalog) {
            Ok(missing) if missing.is_empty() => {
                print(&format!("PASS catalog {}", catalog.display()));
            }
            Ok(missing) => {
                print(&format!(
                    "FAIL catalog {}: {} missing journey(s)",
                    catalog.display(),
                    missing.len()
                ));
                for msg in missing {
                    print(&format!("  {msg}"));
                    problems.push(msg);
                }
            }
            Err(err) => {
                let msg = err.to_string();
                print(&format!("FAIL {msg}"));
                problems.push(msg);
            }
        }
    }

    if problems.is_empty() {
        print("Gate PASSED");
        Ok(())
    } else {
        Err(Error::new(format!(
            "journey gate failed with {} problem(s)",
            problems.len()
        )))
    }
}
