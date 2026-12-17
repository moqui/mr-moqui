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

//! `moqui lint --scripts`: rules over the JavaScript of the components (`.js` files, and the `<script>` bodies and
//! attribute expressions of XML files), which `moqui lint --screens` does not read (docs/dev/JS-Types-Tooling.md):
//!
//! - `unmarked-refusal` ([`refusals`], Big-Reviews1 2.5): an error in the framework's components, where there are none
//!   left; a warning in the add-on and test components, which fix theirs later.
//! - `find-map-unknown-field` and `find-map-pk-drops` ([`find_maps`], Big-Reviews1 2.8): errors everywhere. A baseline
//!   (`--baseline FILE`) holds the ones there are, by rule, file, entity and keys (no line, so an edit above one does not
//!   make it new); a new one fails, and one fixed is counted as retired, for its entry to be removed.

mod find_maps;
mod lex;
mod refusals;

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use moqui_lib::error::Error;
use serde::{Deserialize, Serialize};

pub use find_maps::{Entities, EntityShape};

/// How a finding counts: an error fails the command unless the baseline holds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Error,
    Warning,
}

impl Level {
    fn name(self) -> &'static str {
        match self {
            Level::Error => "error",
            Level::Warning => "warning",
        }
    }
}

/// One finding, at a file (relative to `runtime/components`) and line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub level: Level,
    pub rule: &'static str,
    pub path: String,
    pub line: usize,
    pub detail: String,
    /// Its baseline entry: the rule, the file and what it is about, without the line.
    pub key: String,
}

/// What a run found.
#[derive(Debug, Default)]
pub struct Report {
    pub findings: Vec<Finding>,
    pub files: usize,
    /// Finds whose entity is named by a string no definition has.
    pub unresolved: usize,
    /// Errors the baseline holds, left out of `findings`.
    pub known: usize,
    /// Baseline entries no longer found.
    pub retired: usize,
}

impl Report {
    pub fn errors(&self) -> usize {
        self.findings
            .iter()
            .filter(|finding| finding.level == Level::Error)
            .count()
    }

    /// Leaves out the errors `known` holds, and counts the entries not found.
    pub fn apply_baseline(&mut self, known: &BTreeSet<String>) {
        let found: BTreeSet<&str> = self
            .findings
            .iter()
            .filter(|finding| finding.level == Level::Error)
            .map(|finding| finding.key.as_str())
            .collect();
        self.retired = known.iter().filter(|key| !found.contains(key.as_str())).count();
        let before = self.findings.len();
        self.findings
            .retain(|finding| finding.level != Level::Error || !known.contains(&finding.key));
        self.known = before - self.findings.len();
    }

    /// The baseline entries of the errors found.
    pub fn error_keys(&self) -> BTreeSet<String> {
        self.findings
            .iter()
            .filter(|finding| finding.level == Level::Error)
            .map(|finding| finding.key.clone())
            .collect()
    }

    pub fn render(&self) -> String {
        let mut out = String::new();
        let mut sorted: Vec<&Finding> = self.findings.iter().collect();
        sorted.sort_by(|a, b| (a.level, &a.path, a.line).cmp(&(b.level, &b.path, b.line)));
        for finding in sorted {
            let _ = writeln!(
                out,
                "{} {} {}:{} {}",
                finding.level.name(),
                finding.rule,
                finding.path,
                finding.line,
                finding.detail
            );
        }
        let _ = writeln!(
            out,
            "Script lint: {} files, {} errors, {} warnings, {} known, {} retired, {} finds of an entity no definition has",
            self.files,
            self.errors(),
            self.findings.len() - self.errors(),
            self.known,
            self.retired,
            self.unresolved
        );
        out
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Baseline {
    violations: BTreeSet<String>,
}

/// The entries of a baseline file.
///
/// # Errors
///
/// When the file cannot be read or is not a baseline.
pub fn read_baseline(file: &Path) -> Result<BTreeSet<String>, Error> {
    let bytes = std::fs::read(file).map_err(|err| Error::new(format!("{}: {err}", file.display())))?;
    let baseline: Baseline =
        serde_json::from_slice(&bytes).map_err(|err| Error::new(format!("{}: {err}", file.display())))?;
    Ok(baseline.violations)
}

/// Writes the errors of `report` as a new baseline file; an existing file is never replaced.
///
/// # Errors
///
/// When the file exists or cannot be written.
pub fn write_baseline(file: &Path, report: &Report) -> Result<(), Error> {
    let baseline = Baseline {
        violations: report.error_keys(),
    };
    let mut bytes = serde_json::to_vec_pretty(&baseline).map_err(|err| Error::new(err.to_string()))?;
    bytes.push(b'\n');
    std::fs::File::create_new(file)
        .and_then(|mut out| out.write_all(&bytes))
        .map_err(|err| Error::new(format!("{}: {err}", file.display())))
}

/// What a file's text is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// JavaScript: the whole text.
    Js,
    /// XML: its `<script>` bodies and its attribute values.
    Xml,
}

/// Where a file is, for the level of a refusal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    /// The framework's components (`base`, `dev`): refusals are errors.
    Framework,
    /// An add-on or test component: refusals are warnings.
    Component,
}

/// The findings of one file's text, `path` its name in them; helpers and constants it takes from other files are read
/// by their names.
pub fn lint_text(
    path: &str,
    text: &str,
    source: Source,
    owner: Owner,
    entities: &dyn Entities,
) -> (Vec<Finding>, usize) {
    lint_with(path, text, source, owner, entities, &|_| None)
}

fn lint_with<'e>(
    path: &str,
    text: &str,
    source: Source,
    owner: Owner,
    entities: &dyn Entities,
    imported: &dyn Fn(&str) -> Option<&'e find_maps::Exports>,
) -> (Vec<Finding>, usize) {
    let mut findings = Vec::new();
    let mut unresolved = 0;
    for (code, first_line) in code_parts(text, source) {
        let code = code.as_bytes();
        let masked = lex::mask(code);
        let lines = lex::Lines::new(code);
        let line = |at: usize| first_line + lines.line(at) - 1;
        for at in refusals::sites(code, &masked) {
            let snippet = snippet(code, at);
            findings.push(Finding {
                level: match owner {
                    Owner::Framework => Level::Error,
                    Owner::Component => Level::Warning,
                },
                rule: "unmarked-refusal",
                path: path.to_string(),
                line: line(at),
                detail: format!(
                    "{snippet}: a refusal thrown without ec.message.errorMark(\"unauthorized\") is a 500 fault"
                ),
                key: format!("unmarked-refusal {path} {snippet}"),
            });
        }
        let (sites, missing) = find_maps::sites(code, &masked, entities, imported);
        unresolved += missing;
        for site in sites {
            let keys = site.keys.join(",");
            let detail = if site.rule == find_maps::UNKNOWN_FIELD {
                format!("{} has no field {keys}: condition(map) leaves the key out", site.entity)
            } else {
                format!(
                    "{}: one() with the whole primary key leaves out {keys} of the map; use condition(field, value)",
                    site.entity
                )
            };
            findings.push(Finding {
                level: Level::Error,
                rule: site.rule,
                path: path.to_string(),
                line: line(site.at),
                detail,
                key: format!("{} {path} {} {keys}", site.rule, site.entity),
            });
        }
    }
    (findings, unresolved)
}

/// The text of the call at `at`, up to its line's end or 80 characters.
fn snippet(code: &[u8], at: usize) -> String {
    let rest = code.get(at..).unwrap_or_default();
    let end = rest
        .iter()
        .position(|byte| *byte == b'\n')
        .unwrap_or(rest.len())
        .min(80);
    String::from_utf8_lossy(rest.get(..end).unwrap_or_default())
        .trim()
        .to_string()
}

/// The JavaScript of a file, with the line each part starts on.
fn code_parts(text: &str, source: Source) -> Vec<(String, usize)> {
    match source {
        Source::Js => vec![(text.to_string(), 1)],
        Source::Xml => xml_parts(text),
    }
}

/// An XML file's `<script>` bodies (their `CDATA` markers left out) and the attribute values that hold a call, each
/// with its entity references read.
fn xml_parts(text: &str) -> Vec<(String, usize)> {
    let lines = lex::Lines::new(text.as_bytes());
    let mut parts = Vec::new();
    let mut at = 0;
    while let Some(open) = text.get(at..).and_then(|rest| rest.find('<')).map(|found| found + at) {
        let rest = text.get(open..).unwrap_or_default();
        if rest.starts_with("<!--") {
            at = rest.find("-->").map_or(text.len(), |end| open + end + 3);
            continue;
        }
        if let Some(cdata) = rest.strip_prefix("<![CDATA[") {
            at = cdata.find("]]>").map_or(text.len(), |end| open + 9 + end + 3);
            continue;
        }
        let Some(tag_end) = tag_end(rest) else {
            break;
        };
        let tag = rest.get(..tag_end).unwrap_or_default();
        let is_script = (tag.starts_with("<script ") || tag == "<script") && !tag.ends_with('/');
        for (value_at, value) in attribute_values(tag) {
            if ["(", "new Error"].iter().any(|code| value.contains(code)) {
                parts.push((unescape(value), lines.line(open + value_at)));
            }
        }
        at = open + tag_end + 1;
        if is_script {
            let end = text
                .get(at..)
                .and_then(|body| body.find("</script>"))
                .map_or(text.len(), |end| at + end);
            let body = text.get(at..end).unwrap_or_default();
            let body = body.replace("<![CDATA[", "         ").replace("]]>", "   ");
            parts.push((unescape(&body), lines.line(at)));
            at = end;
        }
    }
    parts
}

/// The index of the `>` that ends the tag `tag` starts with, a `>` in a quoted attribute value not counted.
fn tag_end(tag: &str) -> Option<usize> {
    let mut quote = None;
    for (at, char) in tag.char_indices() {
        match (quote, char) {
            (None, '"' | '\'') => quote = Some(char),
            (Some(open), _) if char == open => quote = None,
            (None, '>') => return Some(at),
            _ => {}
        }
    }
    None
}

/// The values of a tag's `name="value"` attributes, by their index in the tag.
fn attribute_values(tag: &str) -> Vec<(usize, &str)> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(start) = tag
        .get(at..)
        .and_then(|rest| rest.find("=\""))
        .map(|found| found + at + 2)
    {
        let Some(end) = tag
            .get(start..)
            .and_then(|rest| rest.find('"'))
            .map(|found| found + start)
        else {
            break;
        };
        found.push((start, tag.get(start..end).unwrap_or_default()));
        at = end + 1;
    }
    found
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Directories never read: dependencies and builds, and the browser libraries of the webroot.
const SKIPPED: &[&str] = &["node_modules", "target", "libs"];
/// A file larger than this is a bundle, not a component's script.
const MAX_BYTES: u64 = 1 << 20;

/// Lints every `.js` and `.xml` file under `roots`, each named by its path under `components` (the runtime's
/// `components` directory, whose `addon` and `test` sets are the components' and the rest the framework's).
///
/// # Errors
///
/// None today: a file that cannot be read is logged and passed over.
pub fn lint_tree(components: &Path, roots: &[PathBuf], entities: &dyn Entities) -> Result<Report, Error> {
    let mut files = Vec::new();
    let mut seen = BTreeSet::new();
    for root in roots {
        walk(root, &mut seen, &mut files);
    }
    files.sort();
    files.dedup();
    let named = |file: &Path| {
        file.strip_prefix(components).map_or_else(
            |_| file.display().to_string(),
            |relative| relative.display().to_string(),
        )
    };
    let mut texts = Vec::new();
    for file in files {
        let source = match file.extension().and_then(|ext| ext.to_str()) {
            Some("js") => Source::Js,
            Some("xml") => Source::Xml,
            _ => continue,
        };
        match std::fs::read_to_string(&file) {
            Ok(text) => texts.push((named(&file), source, text)),
            Err(err) => tracing::warn!(file = %file.display(), error = %err, "script lint: not read"),
        }
    }
    // what each script file gives the files that take it (`ec.resource.script("component://<component>/<path>")`), by
    // that location: a file's name under `components` is `<set>/<component>/<path>`
    let mut exported = std::collections::BTreeMap::new();
    for (name, source, text) in &texts {
        if *source != Source::Js {
            continue;
        }
        if let Some((_, location)) = name.split_once('/') {
            let bytes = text.as_bytes();
            exported.insert(
                format!("component://{location}"),
                find_maps::exports(bytes, &lex::mask(bytes)),
            );
        }
    }
    let imported = |location: &str| exported.get(location);
    let mut report = Report::default();
    for (name, source, text) in &texts {
        let owner = if name.starts_with("addon/") || name.starts_with("test/") {
            Owner::Component
        } else {
            Owner::Framework
        };
        let (findings, unresolved) = lint_with(name, text, *source, owner, entities, &imported);
        report.files += 1;
        report.unresolved += unresolved;
        report.findings.extend(findings);
    }
    Ok(report)
}

fn walk(dir: &Path, seen: &mut BTreeSet<PathBuf>, files: &mut Vec<PathBuf>) {
    // a linked component is read once, by the first path that reaches it
    let Ok(real) = dir.canonicalize() else {
        return;
    };
    if !seen.insert(real) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') {
            continue;
        }
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            if !SKIPPED.contains(&name.as_ref()) {
                walk(&path, seen, files);
            }
        } else if meta.len() <= MAX_BYTES
            && (name.ends_with(".js") || name.ends_with(".xml"))
            && !name.ends_with(".min.js")
            && !name.ends_with(".generated.js")
        {
            files.push(path);
        }
    }
}

#[cfg(test)]
mod tests;
