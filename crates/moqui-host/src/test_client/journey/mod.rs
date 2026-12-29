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

//! `moqui journey run | record | gate | upgrade`: core user journeys (docs/dev/JS-Test-Client.md, "Journeys").
//!
//! Each journey (`test/journeys/<App>/<name>.journey.js`) runs named user steps in headless Chromium at desktop
//! (1280x1000) and phone (390x844) viewports. After each step the runner settles the page (no pending requests,
//! no running finite animations, no visible spinner, 2 quiet frames) and captures its normalized accessibility
//! transcript, region-relative layout, network/timing loading counts, and step screenshots.

pub(crate) mod changed;
pub(crate) mod gate;
pub(crate) mod layout;
pub(crate) mod loading;
#[cfg(test)]
mod tests;
pub(crate) mod transcript;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use moqui_devkit::surface::grade::Grade;
use moqui_devkit::testkit::{run_spec, CaseExtras, RunOptions, SpecFile, SpecHost, SuiteServer};
use moqui_lib::error::Error;
use moqui_lib::sync::lock;
use serde_json::{json, Value};

use super::browser::regex_of;
use super::cdp::Traffic;
use super::http::Server;
use super::outline::{self, Normalizer, Outline, Volatile};
use super::serve::{self, ServeChild};
use super::{
    check_server, default_out_dir, field, http_client, new_host, seconds_option, stop_on_signals, text_field,
    ClientArgs, ClientHost, Profile, DEFAULT_SERVER,
};
use crate::test_cmd::{component_dir_named, component_name, TestComponent};
use gate::{parse_catalog, run_gate, write_report, GateArgs, JourneyOutcome, RunReport};

const JOURNEY_PRELUDE: &str = concat!(include_str!("../prelude.js"), "\n", include_str!("../journey.js"));
const JOURNEYS_TREE: &str = "test/journeys";

/// What `browser.rs` captures for a settled journey step.
pub(crate) struct PageCapture {
    pub path: String,
    pub title: String,
    pub outline: Outline,
    pub measured: Value,
    pub traffic: Traffic,
    pub problems: Vec<String>,
}

/// The DOM backend node ids of the outline's regions followed by its interactive items (controls and fields),
/// in the exact order `journey_page.js` measures them.
pub(crate) fn layout_targets(outline: &Outline) -> Vec<Option<i64>> {
    outline
        .regions
        .iter()
        .map(|region| region.backend)
        .chain(
            outline
                .items
                .iter()
                .filter(|item| item.interactive())
                .map(|item| item.backend),
        )
        .collect()
}

/// A journey viewport.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Viewport {
    Desktop,
    Phone,
}

impl Viewport {
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Desktop => "desktop",
            Self::Phone => "phone",
        }
    }

    #[must_use]
    pub fn size(self) -> (u32, u32) {
        match self {
            Self::Desktop => (1280, 1000),
            Self::Phone => (390, 844),
        }
    }

    #[must_use]
    pub fn is_phone(self) -> bool {
        matches!(self, Self::Phone)
    }
}

fn parse_viewports(text: &str) -> Result<Vec<Viewport>, Error> {
    let mut out = Vec::new();
    for part in text.split(',').map(str::trim).filter(|part| !part.is_empty()) {
        match part {
            "desktop" => {
                if !out.contains(&Viewport::Desktop) {
                    out.push(Viewport::Desktop);
                }
            }
            "phone" => {
                if !out.contains(&Viewport::Phone) {
                    out.push(Viewport::Phone);
                }
            }
            "all" => {
                for vp in [Viewport::Desktop, Viewport::Phone] {
                    if !out.contains(&vp) {
                        out.push(vp);
                    }
                }
            }
            other => {
                return Err(Error::new(format!(
                    "--viewport is desktop, phone or all, not '{other}'"
                )));
            }
        }
    }
    if out.is_empty() {
        return Err(Error::new("--viewport needs desktop, phone or all"));
    }
    Ok(out)
}

/// Shared execution options for `run`, `record` and `upgrade`.
#[derive(Clone, Debug, PartialEq)]
pub struct ExecArgs {
    pub targets: Vec<String>,
    pub viewports: Vec<Viewport>,
    pub out: Option<PathBuf>,
    pub server: Option<String>,
    pub serve: bool,
    pub changed: bool,
    pub changed_files: Option<PathBuf>,
    pub dependents_of: Option<String>,
    pub journeys: Vec<String>,
    pub runs: usize,
    pub baseline: Option<PathBuf>,
    pub write_baseline: bool,
    pub color_scheme: String,
    pub reduced_motion: bool,
    pub wait: Option<f64>,
    pub timeout: f64,
    pub insecure: bool,
    pub allow_http: bool,
    pub chromium: Option<String>,
    pub headed: bool,
    pub log_level: Option<String>,
    pub with_parent: bool,
    pub prove: bool,
    pub from_release: Option<String>,
    pub snapshot: Option<PathBuf>,
}

impl Default for ExecArgs {
    fn default() -> Self {
        Self {
            targets: Vec::new(),
            viewports: vec![Viewport::Desktop, Viewport::Phone],
            out: None,
            server: None,
            serve: false,
            changed: false,
            changed_files: None,
            dependents_of: None,
            journeys: Vec::new(),
            runs: 1,
            baseline: None,
            write_baseline: false,
            color_scheme: "light".to_string(),
            reduced_motion: false,
            wait: None,
            timeout: 15.0,
            insecure: false,
            allow_http: false,
            chromium: None,
            headed: false,
            log_level: None,
            with_parent: false,
            prove: true,
            from_release: None,
            snapshot: None,
        }
    }
}

impl ExecArgs {
    fn to_client_args(&self) -> ClientArgs {
        ClientArgs {
            server: self.server.clone(),
            serve: self.serve,
            profile: Some(Profile::Fixtures),
            out: self.out.clone(),
            wait: self.wait,
            timeout: self.timeout,
            insecure: self.insecure,
            allow_http: self.allow_http,
            chromium: self.chromium.clone(),
            headed: self.headed,
            log_level: self.log_level.clone(),
            with_parent: self.with_parent,
            ..ClientArgs::default()
        }
    }

    fn viewport_label(&self) -> String {
        if self.viewports.len() == 2 {
            "all".to_string()
        } else {
            self.viewports
                .first()
                .map_or_else(|| "desktop".to_string(), |vp| vp.name().to_string())
        }
    }
}

/// Parsed `moqui journey <subcommand>` arguments.
#[derive(Clone, Debug, PartialEq)]
pub enum JourneyCommand {
    Run(ExecArgs),
    Record(ExecArgs),
    Gate(GateArgs),
    Upgrade(ExecArgs),
}

/// Parse `moqui journey <run|record|gate|upgrade> ...`.
///
/// # Errors
///
/// Returns an error for an unknown subcommand or bad option.
pub fn parse_journey_args(args: &[String]) -> Result<JourneyCommand, Error> {
    let Some((sub, rest)) = args.split_first() else {
        return Err(crate::usage::command_usage("journey"));
    };
    match sub.as_str() {
        "run" => Ok(JourneyCommand::Run(parse_exec_args("run", rest)?)),
        "record" => {
            let parsed = parse_exec_args("record", rest)?;
            if parsed.targets.is_empty() && parsed.journeys.is_empty() {
                return Err(Error::new(
                    "moqui journey record needs a component or journey path\nRun 'moqui help journey' for details.",
                ));
            }
            Ok(JourneyCommand::Record(parsed))
        }
        "gate" => Ok(JourneyCommand::Gate(parse_gate_args(rest)?)),
        "upgrade" => Ok(JourneyCommand::Upgrade(parse_exec_args("upgrade", rest)?)),
        other => Err(Error::new(format!(
            "moqui journey: unknown subcommand '{other}' (expected run, record, gate or upgrade)\nRun 'moqui help journey' for details."
        ))),
    }
}

fn parse_gate_args(args: &[String]) -> Result<GateArgs, Error> {
    let mut parsed = GateArgs::default();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let mut value = |name: &str| {
            iter.next()
                .cloned()
                .ok_or_else(|| Error::new(format!("{name} needs a value\nRun 'moqui help journey' for details.")))
        };
        match arg.as_str() {
            "--require" => parsed.require.extend(
                value("--require")?
                    .split(',')
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .map(str::to_string),
            ),
            "--artifacts" => parsed.artifacts = Some(PathBuf::from(value("--artifacts")?)),
            "--catalog" => parsed.catalogs.push(PathBuf::from(value("--catalog")?)),
            other if other.starts_with("--") => {
                return Err(Error::new(format!(
                    "moqui journey gate: unknown option {other}\nRun 'moqui help journey' for details."
                )));
            }
            other => parsed.require.push(other.to_string()),
        }
    }
    Ok(parsed)
}

fn parse_exec_args(sub: &str, args: &[String]) -> Result<ExecArgs, Error> {
    let mut parsed = ExecArgs::default();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let mut value = |name: &str| {
            iter.next()
                .cloned()
                .ok_or_else(|| Error::new(format!("{name} needs a value\nRun 'moqui help journey' for details.")))
        };
        match arg.as_str() {
            "--viewport" => parsed.viewports = parse_viewports(&value("--viewport")?)?,
            "--out" => parsed.out = Some(PathBuf::from(value("--out")?)),
            "--server" => parsed.server = Some(value("--server")?),
            "--serve" => parsed.serve = true,
            "--changed" => parsed.changed = true,
            "--changed-files" => {
                parsed.changed = true;
                parsed.changed_files = Some(PathBuf::from(value("--changed-files")?));
            }
            "--dependents-of" => parsed.dependents_of = Some(value("--dependents-of")?),
            "--journey" => parsed.journeys.extend(
                value("--journey")?
                    .split(',')
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .map(str::to_string),
            ),
            "--runs" => {
                let raw = value("--runs")?;
                parsed.runs = raw
                    .parse::<usize>()
                    .ok()
                    .filter(|count| *count >= 1)
                    .ok_or_else(|| Error::new(format!("--runs is a whole number of at least 1, not '{raw}'")))?;
            }
            "--baseline" => parsed.baseline = Some(PathBuf::from(value("--baseline")?)),
            "--write-baseline" => parsed.write_baseline = true,
            "--color-scheme" => {
                let scheme = value("--color-scheme")?;
                if !matches!(scheme.as_str(), "light" | "dark") {
                    return Err(Error::new(format!("--color-scheme is light or dark, not '{scheme}'")));
                }
                parsed.color_scheme = scheme;
            }
            "--reduced-motion" => parsed.reduced_motion = true,
            "--wait" => parsed.wait = Some(seconds_option("--wait", &value("--wait")?)?),
            "--timeout" => {
                parsed.timeout = seconds_option("--timeout", &value("--timeout")?)?;
                if parsed.timeout <= 0.0 {
                    return Err(Error::new("--timeout is more than 0 seconds"));
                }
            }
            "--insecure" => parsed.insecure = true,
            "--allow-http" => parsed.allow_http = true,
            "--chromium" => parsed.chromium = Some(value("--chromium")?),
            "--headed" => parsed.headed = true,
            "--log-level" => parsed.log_level = Some(value("--log-level")?),
            "--with-parent" => parsed.with_parent = true,
            "--no-prove" => parsed.prove = false,
            "--from-release" => parsed.from_release = Some(value("--from-release")?),
            "--snapshot" => parsed.snapshot = Some(PathBuf::from(value("--snapshot")?)),
            other if other.starts_with("--") => {
                return Err(Error::new(format!(
                    "moqui journey {sub}: unknown option {other}\nRun 'moqui help journey' for details."
                )));
            }
            target => parsed.targets.push(target.to_string()),
        }
    }
    if parsed.serve && (parsed.server.is_some() || parsed.wait.is_some()) {
        return Err(Error::new(
            "--serve starts the component's server: leave out --server and --wait",
        ));
    }
    Ok(parsed)
}

/// Refuse `moqui journey record` when `MOQUI_CI` is set (B5.2).
pub(crate) fn refuse_record_in_ci(ci_env: Option<&str>) -> Result<(), Error> {
    if ci_env.is_some_and(|value| !value.trim().is_empty()) {
        return Err(Error::new(
            "moqui journey record is refused in CI (MOQUI_CI is set): record locally with the user's approval",
        ));
    }
    Ok(())
}

/// Check that a journey source file contains no sleeps or timed waits (B13).
pub(crate) fn check_no_timed_waits(source: &str) -> Result<(), String> {
    let cleaned = strip_comments_and_strings(source);
    for forbidden in ["setTimeout(", "waitForTimeout(", "sleep("] {
        if cleaned.contains(forbidden) {
            return Err(format!(
                "journeys may not use {} — the runner settles after each step",
                forbidden.trim_end_matches('(')
            ));
        }
    }
    if let Some(rest) = cleaned.split("waitFor(").nth(1) {
        let first = rest.trim_start();
        if first.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            return Err("journeys may not call waitFor() with a time — the runner settles after each step".to_string());
        }
    }
    Ok(())
}

/// Replace JS comments and string literals with spaces so static checks do not match text inside them.
fn strip_comments_and_strings(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut out = String::with_capacity(source.len());
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            out.push(' ');
        } else if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            out.push(' ');
        } else if matches!(b, b'\'' | b'"' | b'`') {
            let quote = b;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i = (i + 2).min(bytes.len());
                    continue;
                }
                if bytes[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            out.push(' ');
        } else {
            out.push(b as char);
            i += 1;
        }
    }
    out
}

/// One discovered journey file and its sidecar paths.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct JourneyFile {
    pub component: String,
    pub component_dir: PathBuf,
    /// Relative id under `test/journeys/`, without `.journey.js` (e.g. `Sales/LeadToWon`).
    pub id: String,
    pub path: PathBuf,
    pub quarantined: Option<String>,
}

impl JourneyFile {
    fn stem_path(&self) -> PathBuf {
        let raw = self.path.to_string_lossy();
        PathBuf::from(raw.strip_suffix(".journey.js").unwrap_or(&raw))
    }

    pub(crate) fn transcript_path(&self, viewport: Viewport) -> PathBuf {
        PathBuf::from(format!(
            "{}.{}.transcript.txt",
            self.stem_path().display(),
            viewport.name()
        ))
    }

    pub(crate) fn layout_path(&self) -> PathBuf {
        PathBuf::from(format!("{}.layout.txt", self.stem_path().display()))
    }

    pub(crate) fn loading_path(&self) -> PathBuf {
        PathBuf::from(format!("{}.loading.txt", self.stem_path().display()))
    }
}

/// Discover all `.journey.js` files in `component_dir/test/journeys/`, plus any missing catalog entries.
pub(crate) fn discover_journeys_in(
    component_name: &str,
    component_dir: &Path,
) -> Result<(Vec<JourneyFile>, Vec<String>), Error> {
    let root = component_dir.join(JOURNEYS_TREE);
    if !root.is_dir() {
        return Ok((Vec::new(), Vec::new()));
    }
    let catalog_path = root.join("catalog.txt");
    let mut quarantine_map: HashMap<String, String> = HashMap::new();
    let mut missing = Vec::new();
    if catalog_path.is_file() {
        let text = std::fs::read_to_string(&catalog_path)
            .map_err(|err| Error::new(format!("could not read {}: {err}", catalog_path.display())))?;
        for entry in parse_catalog(&text) {
            if let Some(reason) = entry.quarantine {
                quarantine_map.insert(entry.id.clone(), reason);
            }
            let file = root.join(format!("{}.journey.js", entry.id));
            if !file.is_file() {
                missing.push(format!(
                    "{component_name}: catalog journey {} has no file at {}",
                    entry.id,
                    file.display()
                ));
            }
        }
    }

    let mut files = Vec::new();
    collect_journey_files(&root, &root, &mut files)?;
    files.sort_by(|a, b| a.0.cmp(&b.0));

    let journeys = files
        .into_iter()
        .map(|(id, path)| JourneyFile {
            component: component_name.to_string(),
            component_dir: component_dir.to_path_buf(),
            quarantined: quarantine_map.get(&id).cloned(),
            id,
            path,
        })
        .collect();
    Ok((journeys, missing))
}

fn collect_journey_files(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) -> Result<(), Error> {
    let entries =
        std::fs::read_dir(dir).map_err(|err| Error::new(format!("could not read {}: {err}", dir.display())))?;
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() {
            collect_journey_files(root, &path, out)?;
        } else if kind.is_file() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.ends_with(".journey.js") {
                if let Ok(rel) = path.strip_prefix(root) {
                    let rel_str = rel.to_string_lossy().replace('\\', "/");
                    if let Some(id) = rel_str.strip_suffix(".journey.js") {
                        out.push((id.to_string(), path));
                    }
                }
            }
        }
    }
    Ok(())
}

struct ComponentGraph {
    dirs: Vec<(String, PathBuf)>,
    depends: BTreeMap<String, Vec<String>>,
}

/// Build the component directory list and `depends-on` graph for change detection and `--dependents-of`.
fn component_graph(runtime: &Path) -> ComponentGraph {
    let mut dirs: Vec<(String, PathBuf)> = Vec::new();
    let mut depends: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (_, dir) in moqui_core::context::layout::component_dirs(runtime, &moqui_core::context::layout::Set::ALL) {
        let name = component_name(&dir);
        if name.contains('@') {
            continue;
        }
        let deps = read_depends_on(&dir);
        depends.insert(name.clone(), deps);
        dirs.push((name, dir));
    }
    if let Ok(cwd) = std::env::current_dir() {
        if cwd.join("component.xml").is_file() {
            let name = component_name(&cwd);
            if !dirs.iter().any(|(existing, _)| existing == &name) {
                let deps = read_depends_on(&cwd);
                depends.insert(name.clone(), deps);
                dirs.push((name, cwd));
            }
        }
    }
    ComponentGraph { dirs, depends }
}

fn read_depends_on(component_dir: &Path) -> Vec<String> {
    moqui_lib::node::MNode::parse_file(component_dir.join("component.xml"))
        .map(|node| {
            node.children_named("depends-on")
                .iter()
                .filter_map(|child| child.attribute("name"))
                .collect()
        })
        .unwrap_or_default()
}

/// Resolve the journeys to execute for `run`, `record` or `upgrade`.
fn select_journeys(runtime: &Path, args: &ExecArgs) -> Result<(Vec<JourneyFile>, Vec<String>), Error> {
    let ComponentGraph {
        dirs: all_components,
        depends,
    } = component_graph(runtime);
    let mut chosen_components: Vec<(String, PathBuf)> = Vec::new();
    let mut direct_files: Vec<JourneyFile> = Vec::new();
    let mut journey_filters: Vec<String> = args.journeys.clone();

    if let Some(base_comp) = &args.dependents_of {
        let dependents = changed::dependents_of(&depends, base_comp);
        for (name, dir) in &all_components {
            if dependents.contains(name) {
                chosen_components.push((name.clone(), dir.clone()));
            }
        }
    } else if args.changed {
        let changed_list = read_changed_files(args.changed_files.as_deref())?;
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let rel_dirs: Vec<(String, String)> = all_components
            .iter()
            .filter_map(|(name, dir)| Some((name.clone(), changed::relative_dir(&cwd, dir)?)))
            .collect();
        let repo_comp = std::env::var("MOQUI_CI_REPOSITORY_COMPONENT")
            .ok()
            .filter(|v| !v.trim().is_empty());
        match changed::select(changed_list.as_deref(), &rel_dirs, repo_comp.as_deref(), &depends) {
            changed::Selection::All(_) => chosen_components = all_components,
            changed::Selection::Components(set) => {
                for (name, dir) in all_components {
                    if set.contains(&name) {
                        chosen_components.push((name, dir));
                    }
                }
            }
        }
    } else if args.targets.is_empty() {
        chosen_components = all_components;
    } else {
        for target in &args.targets {
            let as_path = Path::new(target);
            if as_path.is_file() && target.ends_with(".journey.js") {
                direct_files.push(journey_from_file(as_path)?);
            } else if as_path.is_dir() {
                if as_path.join(JOURNEYS_TREE).is_dir() {
                    let canon = std::fs::canonicalize(as_path).unwrap_or_else(|_| as_path.to_path_buf());
                    let name = component_name(&canon);
                    chosen_components.push((name, canon));
                } else if as_path.ends_with(JOURNEYS_TREE) {
                    let canon = std::fs::canonicalize(as_path).unwrap_or_else(|_| as_path.to_path_buf());
                    if let Some(comp_dir) = canon.ancestors().nth(2) {
                        let name = component_name(comp_dir);
                        chosen_components.push((name, comp_dir.to_path_buf()));
                    }
                } else {
                    return Err(Error::new(format!(
                        "{target} is not a component directory, test/journeys directory or .journey.js file"
                    )));
                }
            } else if let Some(dir) = component_dir_named(runtime, target).or_else(|| {
                all_components
                    .iter()
                    .find(|(name, _)| name == target)
                    .map(|(_, dir)| dir.clone())
            }) {
                chosen_components.push((target.clone(), dir));
            } else if target.contains('/') && !chosen_components.is_empty() {
                // `moqui journey record <component> <App>/<name>`
                journey_filters.push(target.trim_end_matches(".journey.js").to_string());
            } else {
                return Err(Error::new(format!("unknown component or journey target '{target}'")));
            }
        }
    }

    let mut journeys = direct_files;
    let mut missing = Vec::new();
    let mut seen_components = BTreeSet::new();
    for (name, dir) in chosen_components {
        if !seen_components.insert(name.clone()) {
            continue;
        }
        let (found, miss) = discover_journeys_in(&name, &dir)?;
        journeys.extend(found);
        missing.extend(miss);
    }

    if !journey_filters.is_empty() {
        let filter_set: BTreeSet<String> = journey_filters
            .iter()
            .map(|item| item.trim_end_matches(".journey.js").to_string())
            .collect();
        journeys.retain(|journey| filter_set.contains(&journey.id));
        for wanted in &filter_set {
            if !journeys.iter().any(|journey| &journey.id == wanted) {
                return Err(Error::new(format!("no journey named '{wanted}' was found")));
            }
        }
    }
    Ok((journeys, missing))
}

fn journey_from_file(path: &Path) -> Result<JourneyFile, Error> {
    let canon = std::fs::canonicalize(path)
        .map_err(|err| Error::new(format!("could not resolve {}: {err}", path.display())))?;
    let journeys_dir = canon
        .ancestors()
        .skip(1)
        .find(|dir| dir.ends_with(JOURNEYS_TREE))
        .ok_or_else(|| Error::new(format!("{} is not under a test/journeys directory", path.display())))?;
    let comp_dir = journeys_dir
        .ancestors()
        .nth(2)
        .ok_or_else(|| Error::new(format!("could not find component root for {}", path.display())))?
        .to_path_buf();
    let comp_name = component_name(&comp_dir);
    let rel = canon
        .strip_prefix(journeys_dir)
        .map_err(|err| Error::new(format!("journey path {}: {err}", canon.display())))?;
    let id = rel
        .to_string_lossy()
        .replace('\\', "/")
        .strip_suffix(".journey.js")
        .unwrap_or("")
        .to_string();
    Ok(JourneyFile {
        component: comp_name,
        component_dir: comp_dir,
        id,
        path: canon,
        quarantined: None,
    })
}

fn read_changed_files(explicit: Option<&Path>) -> Result<Option<Vec<String>>, Error> {
    let path = explicit.map(Path::to_path_buf).or_else(|| {
        std::env::var("MOQUI_CI_CHANGED_FILES")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .map(PathBuf::from)
    });
    let Some(path) = path else {
        return Ok(None);
    };
    let text = std::fs::read_to_string(&path)
        .map_err(|err| Error::new(format!("could not read changed files {}: {err}", path.display())))?;
    Ok(Some(text.lines().map(str::to_string).collect()))
}

/// Build one normalized transcript block from a settled step capture.
pub(crate) fn build_transcript_block(
    number: usize,
    name: &str,
    capture: &PageCapture,
    step_problems: &[String],
    normalizer: &mut Normalizer,
) -> transcript::Block {
    let mut lines = Vec::new();
    lines.push(format!("path {}", normalizer.line(&capture.path)));
    lines.push(format!("title {}", normalizer.line(&capture.title)));
    for line in outline::transcript_lines(&capture.outline) {
        lines.push(normalizer.line(&line));
    }
    if step_problems.is_empty() {
        lines.push("console none".to_string());
    } else {
        for problem in step_problems {
            lines.push(format!("console {}", normalizer.line(&outline::clean(problem))));
        }
    }
    transcript::Block {
        number,
        name: normalizer.line(name),
        lines,
    }
}

/// Extract the layout step (region-relative boxes), page metrics and measured items from a `PageCapture`.
pub(crate) fn extract_layout(
    capture: &PageCapture,
    step_number: usize,
    viewport: &str,
    normalizer: &mut Normalizer,
) -> (layout::Step, layout::Page, Vec<layout::Measured>) {
    let measured = &capture.measured;
    let page = layout::Page {
        inner_width: measured["innerWidth"].as_f64().unwrap_or(0.0),
        inner_height: measured["innerHeight"].as_f64().unwrap_or(0.0),
        scroll_width: measured["scrollWidth"].as_f64().unwrap_or(0.0),
        scroll_height: measured["scrollHeight"].as_f64().unwrap_or(0.0),
        cls: measured["cls"].as_f64().unwrap_or(0.0),
    };
    let raw_items = measured["items"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let mut step = layout::Step {
        number: step_number,
        viewport: viewport.to_string(),
        regions: Vec::new(),
        elements: Vec::new(),
    };
    let mut measured_items: Vec<layout::Measured> = Vec::with_capacity(raw_items.len());
    let mut region_boxes: HashMap<String, layout::Rect> = HashMap::new();

    for (idx, region) in capture.outline.regions.iter().enumerate() {
        let norm_name = normalizer.line(&region.name);
        let raw = raw_items.get(idx).unwrap_or(&Value::Null);
        let m = parse_measured(raw, format!("region {norm_name}"), "region", true, false);
        if m.visible {
            step.regions.push((norm_name.clone(), m.rect));
            region_boxes.insert(region.name.clone(), m.rect);
            region_boxes.insert(norm_name, m.rect);
        }
        measured_items.push(m);
    }

    let offset = capture.outline.regions.len();
    let mut key_counts: HashMap<String, usize> = HashMap::new();
    for (idx, item) in capture
        .outline
        .items
        .iter()
        .filter(|item| item.interactive())
        .enumerate()
    {
        let base_key = normalizer.line(&item.key());
        let count = key_counts.entry(base_key.clone()).or_insert(0);
        *count += 1;
        let key = if *count == 1 {
            base_key
        } else {
            format!("{base_key} #{count}")
        };
        let norm_region = normalizer.line(&item.region);
        let raw = raw_items.get(offset + idx).unwrap_or(&Value::Null);
        let is_control = matches!(item.kind, outline::Kind::Control);
        let m = parse_measured(raw, key.clone(), &item.role, false, is_control);
        if m.visible {
            let rel_rect = match region_boxes
                .get(&item.region)
                .or_else(|| region_boxes.get(&norm_region))
            {
                Some(rr) => layout::Rect {
                    x: m.rect.x - rr.x,
                    y: m.rect.y - rr.y,
                    w: m.rect.w,
                    h: m.rect.h,
                },
                None => m.rect,
            };
            step.elements.push(layout::Element {
                key,
                region: norm_region,
                rect: rel_rect,
            });
        }
        measured_items.push(m);
    }

    (step, page, measured_items)
}

fn parse_measured(raw: &Value, key: String, role: &str, region: bool, control: bool) -> layout::Measured {
    if raw.is_null() {
        return layout::Measured {
            key,
            role: role.to_string(),
            region,
            control,
            visible: false,
            ..layout::Measured::default()
        };
    }
    let rect = layout::Rect {
        x: raw["x"].as_f64().unwrap_or(0.0),
        y: raw["y"].as_f64().unwrap_or(0.0),
        w: raw["w"].as_f64().unwrap_or(0.0),
        h: raw["h"].as_f64().unwrap_or(0.0),
    };
    let ancestors = raw["ancestors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|value| value.as_u64().and_then(|n| usize::try_from(n).ok()))
        .collect();
    layout::Measured {
        key,
        role: role.to_string(),
        region,
        control,
        rect,
        visible: raw["visible"] == true,
        overflow_hidden: raw["overflowHidden"] == true,
        scroll_w: raw["scrollW"].as_f64().unwrap_or(0.0),
        client_w: raw["clientW"].as_f64().unwrap_or(0.0),
        ellipsis: raw["ellipsis"] == true,
        has_text: raw["hasText"] == true,
        inline: raw["inline"] == true,
        in_scroller: raw["inScroller"] == true,
        ancestors,
    }
}

/// Extract `(table_label, row_count)` entries from transcript blocks (lines of the form `table ... rows N`).
pub(crate) fn extract_table_counts(blocks: &[transcript::Block]) -> Vec<(String, usize)> {
    let mut out = Vec::new();
    for block in blocks {
        for line in &block.lines {
            if let Some(rest) = line.strip_prefix("table") {
                if let Some((label, count_str)) = rest.rsplit_once(" rows ") {
                    if let Ok(count) = count_str.trim().parse::<usize>() {
                        let name = label.trim();
                        let key = if name.is_empty() {
                            format!("step {} table", block.number)
                        } else {
                            format!("step {} table {name}", block.number)
                        };
                        out.push((key, count));
                    }
                }
            }
        }
    }
    out
}

/// Check B8 upgrade invariant: any list/table that had rows (> 0) in step 1 of the recorded transcript must not be
/// empty (0 rows or missing) after upgrading from the release snapshot.
pub(crate) fn check_upgrade_tables(recorded: &[transcript::Block], observed: &[transcript::Block]) -> Vec<String> {
    let rec_first: Vec<transcript::Block> = recorded.iter().take(1).cloned().collect();
    let obs_first: Vec<transcript::Block> = observed.iter().take(1).cloned().collect();
    let rec_tables = extract_table_counts(&rec_first);
    let obs_tables = extract_table_counts(&obs_first);
    let mut failures = Vec::new();
    for (index, (label, was_rows)) in rec_tables.iter().enumerate() {
        if *was_rows == 0 {
            continue;
        }
        let now_rows = obs_tables
            .iter()
            .find(|(obs_label, _)| obs_label == label)
            .or_else(|| obs_tables.get(index))
            .map(|(_, count)| *count)
            .unwrap_or(0);
        if now_rows == 0 {
            failures.push(format!(
                "upgrade: {label} had {was_rows} row(s) in the recorded journey but is now empty"
            ));
        }
    }
    failures
}

/// Captured data from one journey execution.
#[derive(Clone, Debug, Default)]
pub(crate) struct CapturedRun {
    pub transcript: Vec<transcript::Block>,
    pub layout: Vec<layout::Step>,
    pub layout_always_failures: Vec<String>,
    pub loading: Vec<loading::Step>,
    pub times: Vec<(usize, loading::Times)>,
    pub errors: Vec<String>,
    pub screenshots: Vec<String>,
}

/// Compare a captured run against recorded golden files for one journey and viewport.
pub(crate) fn evaluate_against_recorded(
    journey: &JourneyFile,
    viewport: Viewport,
    captured: &CapturedRun,
) -> JourneyOutcome {
    let mut outcome = JourneyOutcome {
        component: journey.component.clone(),
        name: journey.id.clone(),
        viewport: viewport.name().to_string(),
        ok: true,
        quarantined: journey.quarantined.clone(),
        layout_always_failures: captured.layout_always_failures.clone(),
        errors: captured.errors.clone(),
        screenshots: captured.screenshots.clone(),
        ..JourneyOutcome::default()
    };

    let transcript_path = journey.transcript_path(viewport);
    match std::fs::read_to_string(&transcript_path) {
        Ok(recorded_text) => {
            let recorded = transcript::parse(&recorded_text);
            outcome.transcript_diffs = transcript::compare(&recorded, &captured.transcript);
        }
        Err(_) => {
            outcome.errors.push(format!(
                "missing recorded transcript {} (record locally with: moqui journey record {} {})",
                transcript_path.display(),
                journey.component,
                journey.id
            ));
        }
    }

    // a step with nothing recorded to compare with fails, as a transcript's does: it would pass whatever it shows
    let layout_path = journey.layout_path();
    let recorded: Vec<layout::Step> = read_recorded(&layout_path, &mut outcome.errors)
        .map(|text| layout::parse(&text))
        .unwrap_or_default();
    for obs in &captured.layout {
        let Some(rec) = recorded
            .iter()
            .find(|step| step.viewport == viewport.name() && step.number == obs.number)
        else {
            outcome.errors.push(not_recorded(obs.number, viewport, &layout_path));
            continue;
        };
        for (grade, message) in layout::grade(rec, obs) {
            let tagged = format!("step {}: {message}", obs.number);
            match grade {
                Grade::Significant => outcome.layout_significant.push(tagged),
                Grade::Minor => outcome.layout_minor.push(tagged),
                Grade::Same => {}
            }
        }
    }

    let loading_path = journey.loading_path();
    let recorded: Vec<loading::Step> = read_recorded(&loading_path, &mut outcome.errors)
        .map(|text| loading::parse(&text))
        .unwrap_or_default();
    for obs in &captured.loading {
        match recorded
            .iter()
            .find(|step| step.viewport == viewport.name() && step.number == obs.number)
        {
            Some(limit) => outcome.loading_failures.extend(loading::check(limit, obs)),
            None => outcome.errors.push(not_recorded(obs.number, viewport, &loading_path)),
        }
    }

    outcome.ok = outcome.errors.is_empty()
        && outcome.transcript_diffs.is_empty()
        && outcome.layout_always_failures.is_empty()
        && outcome.layout_significant.is_empty()
        && outcome.loading_failures.is_empty();
    outcome
}

/// The text of a recorded file, or `None` with why it was not read in `errors`.
fn read_recorded(path: &Path, errors: &mut Vec<String>) -> Option<String> {
    std::fs::read_to_string(path)
        .map_err(|err| errors.push(format!("recorded file {} not read: {err}", path.display())))
        .ok()
}

fn not_recorded(step: usize, viewport: Viewport, path: &Path) -> String {
    format!(
        "step {step} ({}) is not recorded in {}",
        viewport.name(),
        path.display()
    )
}

/// Write recorded transcript, layout and loading files for one journey and viewport.
pub(crate) fn write_recorded_files(
    journey: &JourneyFile,
    viewport: Viewport,
    captured: &CapturedRun,
) -> Result<(), Error> {
    let transcript_path = journey.transcript_path(viewport);
    std::fs::write(&transcript_path, transcript::format(&captured.transcript))
        .map_err(|err| Error::new(format!("could not write {}: {err}", transcript_path.display())))?;

    let layout_path = journey.layout_path();
    let existing_layout = std::fs::read_to_string(&layout_path)
        .map(|text| layout::parse(&text))
        .unwrap_or_default();
    let merged_layout = layout::merge(existing_layout, viewport.name(), &captured.layout);
    std::fs::write(&layout_path, layout::format(&merged_layout))
        .map_err(|err| Error::new(format!("could not write {}: {err}", layout_path.display())))?;

    let loading_path = journey.loading_path();
    let existing_loading = std::fs::read_to_string(&loading_path)
        .map(|text| loading::parse(&text))
        .unwrap_or_default();
    let merged_loading = loading::merge(existing_loading, viewport.name(), &captured.loading);
    std::fs::write(&loading_path, loading::format(&merged_loading))
        .map_err(|err| Error::new(format!("could not write {}: {err}", loading_path.display())))?;
    Ok(())
}

/// Find `runtime/save/release-<version>/moqui.dump` (or the one of the highest version when `from_release == "latest"`: 0.10.0
/// is after 0.9.0, and a release after its pre-releases).
pub(crate) fn find_release_snapshot(runtime: &Path, from_release: &str) -> Result<PathBuf, Error> {
    let save_dir = runtime.join("save");
    if from_release != "latest" {
        let dir_name = if from_release.starts_with("release-") {
            from_release.to_string()
        } else {
            format!("release-{from_release}")
        };
        let dump = save_dir.join(&dir_name).join("moqui.dump");
        if dump.is_file() {
            return Ok(dump);
        }
        return Err(Error::new(format!("release snapshot not found at {}", dump.display())));
    }
    let entries = std::fs::read_dir(&save_dir)
        .map_err(|err| Error::new(format!("no release snapshots under {}: {err}", save_dir.display())))?;
    let latest = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let version = name.strip_prefix("release-")?;
            let dump = entry.path().join("moqui.dump");
            // a directory that names no version comes before every one that does
            let version = semver::Version::parse(version.trim_start_matches('v')).ok();
            dump.is_file().then_some((version, name, dump))
        })
        .max_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    latest.map(|(_, _, dump)| dump).ok_or_else(|| {
        Error::new(format!(
            "no release-*/moqui.dump snapshot found under {}",
            save_dir.display()
        ))
    })
}

/// Per-journey host state while executing a `.journey.js` file.
struct JourneyState {
    name: String,
    viewport: Viewport,
    color_scheme: String,
    reduced_motion: bool,
    timeout: Duration,
    shots_dir: PathBuf,
    first_step_only: bool,
    prove_can_fail: bool,
    step_number: usize,
    step_name: String,
    step_started: Option<Instant>,
    problems_seen: usize,
    generated_counter: usize,
    normalizer: Normalizer,
    captured: CapturedRun,
}

/// `SpecHost` wrapper around `ClientHost` that handles `journey.*` host calls.
struct JourneyHost {
    client: Arc<ClientHost>,
    state: Mutex<JourneyState>,
}

impl JourneyHost {
    fn handle_journey_call(&self, name: &str, args: &Value) -> Result<Value, String> {
        match name {
            "journey.config" => {
                let state = lock(&self.state);
                let (width, height) = state.viewport.size();
                Ok(json!({
                    "name": state.name,
                    "viewport": { "width": width, "height": height },
                    "colorScheme": state.color_scheme,
                    "reducedMotion": state.reduced_motion,
                }))
            }
            "journey.begin" => {
                let mut held = lock(&self.client.browser);
                let spec_browser = held
                    .as_mut()
                    .ok_or_else(|| "journey.begin: browser is not open".to_string())?;
                spec_browser.journey_begin(args)?;
                Ok(Value::Null)
            }
            "journey.allow" => {
                let allow = if let Some(re) = field(args, "re").as_str() {
                    regex_of(re, &text_field(args, "flags"))?
                } else {
                    let literal = text_field(args, "s");
                    regex::Regex::new(&regex::escape(&literal)).map_err(|err| err.to_string())?
                };
                let mut held = lock(&self.client.browser);
                let spec_browser = held
                    .as_mut()
                    .ok_or_else(|| "journey.allow: browser is not open".to_string())?;
                spec_browser.allow_problem(args, allow)?;
                Ok(Value::Null)
            }
            "journey.stepBegin" => {
                let mut state = lock(&self.state);
                if state.first_step_only && state.step_number >= 1 {
                    return Ok(json!({ "stop": true }));
                }
                state.step_number += 1;
                state.step_name = text_field(args, "name");
                state.step_started = Some(Instant::now());
                drop(state);
                let mut held = lock(&self.client.browser);
                let spec_browser = held
                    .as_mut()
                    .ok_or_else(|| "journey.stepBegin: browser is not open".to_string())?;
                spec_browser.journey_step_begin(args)?;
                Ok(json!({ "stop": false }))
            }
            "journey.stepEnd" => {
                let (step_number, step_name, viewport, timeout, shot_path, prove) = {
                    let state = lock(&self.state);
                    let shot = state.shots_dir.join(format!(
                        "{}-step-{}-{}.png",
                        sanitize_filename(&state.name),
                        state.step_number,
                        state.viewport.name()
                    ));
                    (
                        state.step_number,
                        state.step_name.clone(),
                        state.viewport,
                        state.timeout,
                        shot,
                        state.prove_can_fail,
                    )
                };
                let settle_res = {
                    let mut held = lock(&self.client.browser);
                    let spec_browser = held
                        .as_mut()
                        .ok_or_else(|| "journey.stepEnd: browser is not open".to_string())?;
                    spec_browser.journey_settle(args, timeout)
                };
                if let Err(err) = settle_res {
                    let mut state = lock(&self.state);
                    state
                        .captured
                        .errors
                        .push(format!("step {step_number} ({step_name}): {err}"));
                    return Err(err);
                }
                let settle_ms = {
                    let state = lock(&self.state);
                    state
                        .step_started
                        .map_or(0.0, |started| started.elapsed().as_secs_f64() * 1000.0)
                };
                if let Some(parent) = shot_path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let capture = {
                    let mut held = lock(&self.client.browser);
                    let spec_browser = held
                        .as_mut()
                        .ok_or_else(|| "journey.stepEnd: browser is not open".to_string())?;
                    spec_browser.journey_capture(args, Some(&shot_path))?
                };
                let first_target_backend = capture
                    .outline
                    .items
                    .iter()
                    .find(|item| item.interactive())
                    .and_then(|item| item.backend);

                let (block, layout_step, always_fails, loading_step, times, step_problems) = {
                    let mut state = lock(&self.state);
                    let prev_seen = state.problems_seen;
                    let step_problems: Vec<String> = capture.problems.iter().skip(prev_seen).cloned().collect();
                    state.problems_seen = capture.problems.len();

                    let block = build_transcript_block(
                        step_number,
                        &step_name,
                        &capture,
                        &step_problems,
                        &mut state.normalizer,
                    );
                    let (layout_step, page_metrics, measured_items) =
                        extract_layout(&capture, step_number, viewport.name(), &mut state.normalizer);
                    let always_fails: Vec<String> =
                        layout::always_failures(&page_metrics, &measured_items, viewport.is_phone())
                            .into_iter()
                            .map(|msg| format!("step {step_number}: {msg}"))
                            .collect();
                    let loading_step = loading::Step {
                        number: step_number,
                        viewport: viewport.name().to_string(),
                        kinds: capture.traffic.kinds.clone(),
                        bytes: capture.traffic.bytes,
                    };
                    let times = loading::Times {
                        settle_ms,
                        long_tasks: capture.measured["longTasks"].as_f64().unwrap_or(0.0),
                        server_ms: capture.traffic.server_ms,
                    };
                    (block, layout_step, always_fails, loading_step, times, step_problems)
                };

                // B13: when recording with --prove, plant a temporary break (hide the first interactive target)
                // and verify that transcript::compare detects the difference.
                if prove {
                    if let Some(backend_id) = first_target_backend {
                        let broken_outline = {
                            let mut held = lock(&self.client.browser);
                            let spec_browser = held
                                .as_mut()
                                .ok_or_else(|| "journey.stepEnd: browser is not open".to_string())?;
                            spec_browser.journey_prove_break(args, backend_id)?
                        };
                        let mut probe_norm = lock(&self.state).normalizer.clone();
                        let broken_capture = PageCapture {
                            path: capture.path.clone(),
                            title: capture.title.clone(),
                            outline: broken_outline,
                            measured: Value::Null,
                            traffic: Traffic::default(),
                            problems: Vec::new(),
                        };
                        let broken_block = build_transcript_block(
                            step_number,
                            &step_name,
                            &broken_capture,
                            &step_problems,
                            &mut probe_norm,
                        );
                        if transcript::compare(std::slice::from_ref(&block), &[broken_block]).is_empty() {
                            return Err(format!(
                                "step {step_number} ({step_name}): prove-can-fail check did not detect hiding the first target"
                            ));
                        }
                    }
                }

                let mut state = lock(&self.state);
                for prob in &step_problems {
                    state
                        .captured
                        .errors
                        .push(format!("step {step_number} ({step_name}): {prob}"));
                }
                state.captured.transcript.push(block);
                state.captured.layout.push(layout_step);
                state.captured.layout_always_failures.extend(always_fails);
                state.captured.loading.push(loading_step);
                state.captured.times.push((step_number, times));
                if shot_path.is_file() {
                    state.captured.screenshots.push(shot_path.display().to_string());
                }
                Ok(Value::Null)
            }
            "journey.end" => Ok(Value::Null),
            "journey.volatile" => {
                let mut state = lock(&self.state);
                if let Some(re) = field(args, "re").as_str() {
                    let compiled = regex_of(re, &text_field(args, "flags"))?;
                    state.normalizer.volatile(Volatile::Pattern(compiled));
                } else {
                    state.normalizer.volatile(Volatile::Text(text_field(args, "s")));
                }
                Ok(Value::Null)
            }
            "journey.name" => {
                let mut state = lock(&self.state);
                state.generated_counter += 1;
                let prefix = text_field(args, "prefix");
                let nonce = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_millis() % 1_000_000);
                let generated = if prefix.is_empty() {
                    format!("journey-{nonce}-{}", state.generated_counter)
                } else {
                    format!("{prefix} {nonce}-{}", state.generated_counter)
                };
                state.normalizer.name(&generated);
                Ok(Value::String(generated))
            }
            other => Err(format!("{other} is not a call of the journey host")),
        }
    }
}

impl SpecHost for JourneyHost {
    fn prelude(&self) -> &str {
        JOURNEY_PRELUDE
    }

    fn call(&self, name: &str, args: &str) -> Result<String, String> {
        if name == "sleep" {
            return Err("journeys may not call sleep(): the runner settles after each step".to_string());
        }
        if name.starts_with("journey.") {
            let parsed: Value =
                serde_json::from_str(args).map_err(|err| format!("{name}: the arguments did not read: {err}"))?;
            return self.handle_journey_call(name, &parsed).map(|value| value.to_string());
        }
        self.client.call(name, args)
    }

    fn after_case(&self, case: &str, failed: bool, allow_problems: bool) -> CaseExtras {
        self.client.after_case(case, failed, allow_problems)
    }

    fn after_spec(&self) {
        self.client.after_spec();
    }
}

fn sanitize_filename(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect()
}

/// Dispatch `moqui journey <run|record|gate|upgrade> ...`.
///
/// # Errors
///
/// Returns an error when parsing fails, `record` is attempted in CI, a server cannot start, or a journey/gate fails.
pub fn dispatch_journey(args: &[String]) -> Result<(), Error> {
    let command = parse_journey_args(args)?;
    let log_level = match &command {
        JourneyCommand::Run(a) | JourneyCommand::Record(a) | JourneyCommand::Upgrade(a) => a.log_level.as_deref(),
        JourneyCommand::Gate(_) => None,
    };
    let console = match log_level.map(str::to_ascii_lowercase).as_deref() {
        Some("trace") => tracing::Level::TRACE,
        Some("debug") => tracing::Level::DEBUG,
        Some("info") => tracing::Level::INFO,
        Some("error") => tracing::Level::ERROR,
        _ => tracing::Level::WARN,
    };
    crate::logging::install_with_console(Some(console));
    let mut print = |line: &str| println!("{line}");
    match command {
        JourneyCommand::Gate(gate_args) => run_gate(&gate_args, &mut print),
        JourneyCommand::Record(exec_args) => {
            refuse_record_in_ci(std::env::var("MOQUI_CI").ok().as_deref())?;
            stop_on_signals(exec_args.with_parent, exec_args.out.clone());
            execute_journeys(&exec_args, Mode::Record, &mut print)
        }
        JourneyCommand::Run(exec_args) => {
            stop_on_signals(exec_args.with_parent, exec_args.out.clone());
            execute_journeys(&exec_args, Mode::Run, &mut print)
        }
        JourneyCommand::Upgrade(exec_args) => {
            stop_on_signals(exec_args.with_parent, exec_args.out.clone());
            execute_upgrade(&exec_args, &mut print)
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Run,
    Record,
}

fn execute_journeys(args: &ExecArgs, mode: Mode, print: &mut dyn FnMut(&str)) -> Result<(), Error> {
    let (runtime, _) = crate::runtime_framework_dirs();
    let out_dir = args.out.clone().unwrap_or_else(|| default_out_dir(&runtime));
    let (journeys, missing_catalog) = select_journeys(&runtime, args)?;

    if journeys.is_empty() && missing_catalog.is_empty() {
        let report = RunReport {
            kind: "run".to_string(),
            ok: true,
            viewport: args.viewport_label(),
            ..RunReport::default()
        };
        if mode == Mode::Run {
            let path = write_report(&out_dir, &report)?;
            print(&format!("No journeys selected; report: {}", path.display()));
        } else {
            print("No journeys matched.");
        }
        return Ok(());
    }

    let (server, child) = acquire_server(args, &journeys, &out_dir, print)?;
    let run_result = run_against_server(args, mode, &server, &journeys, missing_catalog, &out_dir, print);
    if let Some(child) = child {
        child.stop();
    }
    run_result
}

fn acquire_server(
    args: &ExecArgs,
    journeys: &[JourneyFile],
    out_dir: &Path,
    print: &mut dyn FnMut(&str),
) -> Result<(Server, Option<ServeChild>), Error> {
    let explicit_server = args.server.clone().or_else(|| {
        std::env::var("MOQUI_TEST_SERVER")
            .ok()
            .filter(|text| !text.trim().is_empty())
    });
    if let Some(url) = explicit_server {
        let server = Server::parse(&url, args.allow_http)?;
        let client = http_client(args.insecure)?;
        check_server(&client, &server, args.wait)?;
        return Ok((server, None));
    }

    // Start declared server if --serve is set or if any component declares one in test/journeys/suite.js or test/client/suite.js.
    let declared = find_declared_server(journeys)?;
    if args.serve || declared.is_some() {
        let suite_server = match declared {
            Some(server) => server,
            None => {
                return Err(Error::new(
                    "--serve: no component declares a server in test/journeys/suite.js or test/client/suite.js (pass --server URL instead)",
                ));
            }
        };
        let client_args = args.to_client_args();
        let log = out_dir.join("journey-server.log");
        print(&format!(
            "Starting journey server for {} (log {})",
            suite_server.components.join(", "),
            log.display()
        ));
        let mut child = serve::start(&suite_server, &log, 0, &client_args)?;
        let ready = child.ready()?;
        print(&format!("Journey server: {} (pid {})", ready.url, child.process.id()));
        let server = Server::parse(&ready.url, true)?;
        let client = http_client(args.insecure)?;
        check_server(&client, &server, Some(30.0))?;
        return Ok((server, Some(child)));
    }

    let server = Server::parse(DEFAULT_SERVER, args.allow_http)?;
    let client = http_client(args.insecure)?;
    check_server(&client, &server, args.wait)?;
    Ok((server, None))
}

/// The server the components of `journeys` declare, one for all of them as `test-client --serve` shares one: a component
/// with no `suite.js` that declares a server has none, one that cannot be read or wants another conf is an error.
fn find_declared_server(journeys: &[JourneyFile]) -> Result<Option<SuiteServer>, Error> {
    let mut seen = BTreeSet::new();
    let mut shared: Option<SuiteServer> = None;
    for journey in journeys {
        if !seen.insert(journey.component.clone()) {
            continue;
        }
        let tc = TestComponent {
            name: journey.component.clone(),
            dir: journey.component_dir.clone(),
            specs: Vec::new(),
        };
        for tree in [JOURNEYS_TREE, "test/client"] {
            let Some(server) = serve::server_in(&tc, tree)? else {
                continue;
            };
            match &mut shared {
                None => shared = Some(server),
                Some(have) if serve::shares_server(have, &server) => serve::merge_server(have, server),
                Some(have) => {
                    return Err(Error::new(format!(
                        "{} and {} want servers that are not one: run their journeys apart",
                        have.components.join(", "),
                        journey.component
                    )))
                }
            }
            break;
        }
    }
    Ok(shared)
}

fn run_against_server(
    args: &ExecArgs,
    mode: Mode,
    server: &Server,
    journeys: &[JourneyFile],
    missing_catalog: Vec<String>,
    out_dir: &Path,
    print: &mut dyn FnMut(&str),
) -> Result<(), Error> {
    let client_args = args.to_client_args();
    let http = http_client(args.insecure)?;
    let client_host = new_host(&client_args, server.clone(), http, out_dir);
    let shots_dir = out_dir.join("screenshots");

    let mut report = RunReport {
        kind: if mode == Mode::Record {
            "record".to_string()
        } else {
            "run".to_string()
        },
        ok: true,
        viewport: args.viewport_label(),
        missing_catalog,
        ..RunReport::default()
    };
    let mut all_times: BTreeMap<String, Vec<loading::Times>> = BTreeMap::new();

    for journey in journeys {
        let source = std::fs::read_to_string(&journey.path)
            .map_err(|err| Error::new(format!("could not read {}: {err}", journey.path.display())))?;
        if let Err(reason) = check_no_timed_waits(&source) {
            let mut outcome = JourneyOutcome {
                component: journey.component.clone(),
                name: journey.id.clone(),
                viewport: args.viewport_label(),
                ok: false,
                quarantined: journey.quarantined.clone(),
                errors: vec![reason.clone()],
                ..JourneyOutcome::default()
            };
            print(&format!("FAIL {}/{}: {reason}", journey.component, journey.id));
            outcome.ok = false;
            report.journeys.push(outcome);
            continue;
        }
        for &viewport in &args.viewports {
            let mut last_captured = CapturedRun::default();
            let mut outcome_opt: Option<JourneyOutcome> = None;
            let runs = if mode == Mode::Record { 1 } else { args.runs };
            for _run_idx in 0..runs {
                let captured = run_one_journey(
                    &client_host,
                    journey,
                    &source,
                    viewport,
                    args,
                    &shots_dir,
                    false,
                    mode == Mode::Record && args.prove,
                );
                for (step_num, times) in &captured.times {
                    let key = format!("{}/{} {} {}", journey.component, journey.id, viewport.name(), step_num);
                    all_times.entry(key).or_default().push(*times);
                }
                if mode == Mode::Run {
                    let outcome = evaluate_against_recorded(journey, viewport, &captured);
                    let failed = !outcome.ok;
                    outcome_opt = Some(outcome);
                    if failed {
                        // B13: no retries — a failure on any run fails the journey immediately.
                        break;
                    }
                }
                last_captured = captured;
            }
            if mode == Mode::Record {
                if !last_captured.errors.is_empty() || !last_captured.layout_always_failures.is_empty() {
                    let mut outcome = JourneyOutcome {
                        component: journey.component.clone(),
                        name: journey.id.clone(),
                        viewport: viewport.name().to_string(),
                        ok: false,
                        quarantined: journey.quarantined.clone(),
                        layout_always_failures: last_captured.layout_always_failures.clone(),
                        errors: last_captured.errors.clone(),
                        screenshots: last_captured.screenshots.clone(),
                        ..JourneyOutcome::default()
                    };
                    outcome.ok = false;
                    for line in outcome.failure_lines() {
                        print(&format!("FAIL {line}"));
                    }
                    report.journeys.push(outcome);
                } else {
                    write_recorded_files(journey, viewport, &last_captured)?;
                    print(&format!(
                        "RECORDED {}/{} [{}]: {} step(s)",
                        journey.component,
                        journey.id,
                        viewport.name(),
                        last_captured.transcript.len()
                    ));
                    report.journeys.push(JourneyOutcome {
                        component: journey.component.clone(),
                        name: journey.id.clone(),
                        viewport: viewport.name().to_string(),
                        ok: true,
                        quarantined: journey.quarantined.clone(),
                        screenshots: last_captured.screenshots,
                        ..JourneyOutcome::default()
                    });
                }
            } else if let Some(outcome) = outcome_opt {
                if outcome.ok {
                    print(&format!(
                        "PASS {}/{} [{}]",
                        outcome.component, outcome.name, outcome.viewport
                    ));
                    for minor in &outcome.layout_minor {
                        print(&format!("  minor layout: {minor}"));
                    }
                } else {
                    print(&format!(
                        "FAIL {}/{} [{}]",
                        outcome.component, outcome.name, outcome.viewport
                    ));
                    for line in outcome.failure_lines() {
                        print(&format!("  {line}"));
                    }
                }
                report.journeys.push(outcome);
            }
        }
    }

    if let Some(base_path) = &args.baseline {
        let base_text = std::fs::read_to_string(base_path)
            .map_err(|err| Error::new(format!("could not read baseline {}: {err}", base_path.display())))?;
        let base_json: Value = serde_json::from_str(&base_text)
            .map_err(|err| Error::new(format!("invalid baseline {}: {err}", base_path.display())))?;
        let (time_failures, time_moved) = loading::compare_times(&base_json, &all_times);
        for line in &time_failures {
            print(&format!("FAIL time: {line}"));
        }
        for line in &time_moved {
            print(&format!("  time moved: {line}"));
        }
        report.time_failures = time_failures;
        report.time_moved = time_moved;
    }

    if args.write_baseline || args.runs >= 5 {
        std::fs::create_dir_all(out_dir)
            .map_err(|err| Error::new(format!("could not create {}: {err}", out_dir.display())))?;
        let base_out = out_dir.join("loading-baseline.json");
        let baseline_json = loading::baseline(&all_times);
        let text =
            serde_json::to_string_pretty(&baseline_json).map_err(|err| Error::new(format!("baseline JSON: {err}")))?;
        std::fs::write(&base_out, text)
            .map_err(|err| Error::new(format!("could not write {}: {err}", base_out.display())))?;
        print(&format!("Baseline: {}", base_out.display()));
    }

    report.compute_ok();
    let report_path = write_report(out_dir, &report)?;
    print(&format!("Report: {}", report_path.display()));
    if report.ok {
        Ok(())
    } else {
        let total = report.all_failures().len().max(1);
        Err(Error::new(format!("journey run failed with {total} failure(s)")))
    }
}

#[allow(clippy::too_many_arguments)]
fn run_one_journey(
    client_host: &Arc<ClientHost>,
    journey: &JourneyFile,
    source: &str,
    viewport: Viewport,
    args: &ExecArgs,
    shots_dir: &Path,
    first_step_only: bool,
    prove_can_fail: bool,
) -> CapturedRun {
    *lock(&client_host.component_dir) = journey.component_dir.clone();
    *lock(&client_host.current) = (journey.component.clone(), journey.id.clone());
    *lock(&client_host.offline) = false;

    let jhost = Arc::new(JourneyHost {
        client: Arc::clone(client_host),
        state: Mutex::new(JourneyState {
            name: format!("{}/{}", journey.component, journey.id),
            viewport,
            color_scheme: args.color_scheme.clone(),
            reduced_motion: args.reduced_motion,
            timeout: Duration::from_secs_f64(args.timeout),
            shots_dir: shots_dir.to_path_buf(),
            first_step_only,
            prove_can_fail,
            step_number: 0,
            step_name: String::new(),
            step_started: None,
            problems_seen: 0,
            generated_counter: 0,
            normalizer: Normalizer::default(),
            captured: CapturedRun::default(),
        }),
    });

    let spec = SpecFile {
        name: journey.id.clone(),
        display: format!("{}/{}/{}.journey.js", journey.component, JOURNEYS_TREE, journey.id),
        source: source.to_string(),
    };
    let options = RunOptions {
        feature_filter: None,
        host: Some(jhost.clone()),
    };
    let result = run_spec(&spec, &options, &mut |_| {});

    let mut captured = std::mem::take(&mut lock(&jhost.state).captured);
    if let Some(failure) = result.setup_failure {
        captured.errors.push(format!("setup: {}", failure.message));
    }
    for case in result.cases {
        if let moqui_devkit::testkit::Outcome::Failed(failure) = case.outcome {
            if !captured
                .errors
                .iter()
                .any(|existing| existing.contains(&failure.message))
            {
                captured.errors.push(failure.message);
            }
        } else if let moqui_devkit::testkit::Outcome::Skipped(reason) = case.outcome {
            captured.errors.push(format!("skipped: {reason}"));
        }
    }
    captured
}

/// Execute `moqui journey upgrade`: restore the release snapshot into a scratch runtime (or use `--server`),
/// boot the server on it, and run the first step of every journey read-only (B8).
fn execute_upgrade(args: &ExecArgs, print: &mut dyn FnMut(&str)) -> Result<(), Error> {
    let (runtime, _) = crate::runtime_framework_dirs();
    let out_dir = args.out.clone().unwrap_or_else(|| default_out_dir(&runtime));
    let (journeys, missing_catalog) = select_journeys(&runtime, args)?;

    let (server, child, scratch_to_clean) = if let Some(url) = args
        .server
        .clone()
        .or_else(|| std::env::var("MOQUI_TEST_SERVER").ok().filter(|v| !v.trim().is_empty()))
    {
        let server = Server::parse(&url, args.allow_http)?;
        let client = http_client(args.insecure)?;
        check_server(&client, &server, args.wait)?;
        (server, None, None)
    } else {
        let dump = if let Some(snapshot) = &args.snapshot {
            if !snapshot.is_file() {
                return Err(Error::new(format!("snapshot not found: {}", snapshot.display())));
            }
            snapshot.clone()
        } else {
            let release = args.from_release.as_deref().unwrap_or("latest");
            find_release_snapshot(&runtime, release)?
        };
        let scratch = out_dir.join("upgrade-runtime");
        prepare_upgrade_runtime(&runtime, &scratch)?;
        let cluster_dir = scratch.join("db/embedded");
        print(&format!(
            "Restoring snapshot {} into {}",
            dump.display(),
            cluster_dir.display()
        ));
        let exe = std::env::current_exe()
            .map_err(|err| Error::new("could not find this binary to restore snapshot").with_source(err))?;
        let status = Command::new(&exe)
            .env("MOQUI_SHARED_RUNTIME", "off")
            .env("MOQUI_RUNTIME", &scratch)
            .args(["load-save"])
            .arg(&cluster_dir)
            .arg(&dump)
            .status()
            .map_err(|err| Error::new("could not run moqui load-save").with_source(err))?;
        if !status.success() {
            return Err(Error::new(format!(
                "moqui load-save failed restoring {} ({status})",
                dump.display()
            )));
        }
        let log = out_dir.join("upgrade-server.log");
        let client_args = args.to_client_args();
        let serve_component = journeys.first().map_or("webroot", |_| "webroot");
        print(&format!(
            "Starting upgraded server on restored snapshot (log {})",
            log.display()
        ));
        let mut child = serve::start_existing_db(&scratch, serve_component, &log, &client_args)?;
        let ready = child.ready()?;
        print(&format!("Upgraded server ready: {}", ready.url));
        let server = Server::parse(&ready.url, true)?;
        (server, Some(child), Some(scratch))
    };

    let client_args = args.to_client_args();
    let http = http_client(args.insecure)?;
    let client_host = new_host(&client_args, server, http, &out_dir);
    let shots_dir = out_dir.join("screenshots");

    let mut report = RunReport {
        kind: "upgrade".to_string(),
        ok: true,
        viewport: args.viewport_label(),
        missing_catalog,
        ..RunReport::default()
    };

    for journey in &journeys {
        let source = std::fs::read_to_string(&journey.path)
            .map_err(|err| Error::new(format!("could not read {}: {err}", journey.path.display())))?;
        let viewport = args.viewports.first().copied().unwrap_or(Viewport::Desktop);
        let captured = run_one_journey(&client_host, journey, &source, viewport, args, &shots_dir, true, false);
        let mut errors = captured.errors.clone();
        if let Ok(recorded_text) = std::fs::read_to_string(journey.transcript_path(viewport)) {
            let recorded = transcript::parse(&recorded_text);
            errors.extend(check_upgrade_tables(&recorded, &captured.transcript));
        }
        let ok = errors.is_empty();
        if ok {
            print(&format!("PASS upgrade {}/{} (step 1)", journey.component, journey.id));
        } else {
            print(&format!("FAIL upgrade {}/{} (step 1)", journey.component, journey.id));
            for err in &errors {
                print(&format!("  {err}"));
            }
        }
        report.journeys.push(JourneyOutcome {
            component: journey.component.clone(),
            name: journey.id.clone(),
            viewport: viewport.name().to_string(),
            ok,
            quarantined: journey.quarantined.clone(),
            errors,
            screenshots: captured.screenshots,
            ..JourneyOutcome::default()
        });
    }

    if let Some(child) = child {
        child.stop();
    }
    if let Some(scratch) = scratch_to_clean {
        let _ = std::fs::remove_dir_all(scratch);
    }

    report.compute_ok();
    let report_path = write_report(&out_dir, &report)?;
    print(&format!("Upgrade report: {}", report_path.display()));
    if report.ok {
        Ok(())
    } else {
        Err(Error::new(format!(
            "journey upgrade failed with {} failure(s)",
            report.all_failures().len().max(1)
        )))
    }
}

/// Create a minimal scratch runtime sharing `runtime/components` and `runtime/conf` for snapshot restoration.
fn prepare_upgrade_runtime(runtime: &Path, scratch: &Path) -> Result<(), Error> {
    if scratch.exists() {
        let _ = std::fs::remove_dir_all(scratch);
    }
    std::fs::create_dir_all(scratch.join("db"))
        .map_err(|err| Error::new(format!("could not create {}: {err}", scratch.display())))?;
    for sub in ["components", "conf"] {
        let src = runtime.join(sub);
        let dst = scratch.join(sub);
        if src.exists() {
            link_dir(&src, &dst)?;
        }
    }
    Ok(())
}

#[cfg(unix)]
fn link_dir(src: &Path, dst: &Path) -> Result<(), Error> {
    std::os::unix::fs::symlink(src, dst)
        .map_err(|err| Error::new(format!("could not link {} -> {}: {err}", dst.display(), src.display())))
}

#[cfg(not(unix))]
fn link_dir(src: &Path, dst: &Path) -> Result<(), Error> {
    std::os::windows::fs::symlink_dir(src, dst)
        .map_err(|err| Error::new(format!("could not link {} -> {}: {err}", dst.display(), src.display())))
}
