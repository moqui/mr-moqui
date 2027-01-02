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
//! - `unmarked-refusal` ([`refusals`], Big-Reviews1 2.5): an error in every component; none are left.
//! - `find-map-unknown-field`, `bulk-map-unknown-field` and `find-map-pk-drops` ([`find_maps`], Big-Reviews1 2.8):
//!   errors everywhere. A baseline (`--baseline FILE`) holds the ones there are, by rule, file, entity and keys (no line,
//!   so an edit above one does not make it new); a new one fails, and one fixed is counted as retired, for its entry to be
//!   removed.
//! - `script-lib-copy` ([`library_copies`], Big-Reviews1 5.2): a local copy of a function of the framework's script
//!   library (`ScriptLib.js`) in a server script, an error everywhere; the copies there were are a baseline built in
//!   (`crates/moqui-devkit/script-lint-baseline/library-copies.txt`) that only shrinks, and an entry whose copy is gone
//!   is named, for it to be removed.
//! - `new-date-of-stored-time` ([`stored_times`]): `new Date(row.fromDate)` of a date-time field of a row a find answers,
//!   which is an invalid date: a warning, as the rows are known by their names alone.

mod find_maps;
mod lex;
mod library_copies;
mod refusals;
mod stored_times;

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
    /// Library copies the built-in baseline holds, left out of `findings`.
    pub library_known: usize,
    /// Entries of the built-in library baseline whose copy is gone from a file the run read (or the file itself), to be
    /// removed from it.
    pub library_retired: Vec<String>,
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
        for entry in &self.library_retired {
            let _ = writeln!(
                out,
                "retired {} {entry}: the copy is gone, remove the line from {}",
                library_copies::RULE,
                library_copies::BASELINE_FILE
            );
        }
        let _ = writeln!(
            out,
            "Script lint: {} files, {} errors, {} warnings, {} known, {} retired, {} finds of an entity no definition has, \
             {} library copies known, {} retired",
            self.files,
            self.errors(),
            self.findings.len() - self.errors(),
            self.known,
            self.retired,
            self.unresolved,
            self.library_known,
            self.library_retired.len()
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

/// The findings of one file's text, `path` its name in them; helpers and constants it takes from other files are read
/// by their names.
pub fn lint_text(path: &str, text: &str, source: Source, entities: &dyn Entities) -> (Vec<Finding>, usize) {
    lint_with(path, text, source, entities, &|_| None)
}

fn lint_with<'e>(
    path: &str,
    text: &str,
    source: Source,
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
                level: Level::Error,
                rule: "unmarked-refusal",
                path: path.to_string(),
                line: line(at),
                detail: format!(
                    "{snippet}: a refusal thrown without ec.message.errorMark(\"unauthorized\") is a 500 fault"
                ),
                key: format!("unmarked-refusal {path} {snippet}"),
            });
        }
        if library_copies::applies(path, source == Source::Xml) {
            for copy in library_copies::sites(code, &masked) {
                let import = if copy.name == copy.library {
                    copy.name.clone()
                } else {
                    format!("{}: {}", copy.library, copy.name)
                };
                let authz = if library_copies::AUTHZ_OFF.contains(&copy.library) {
                    " (the library's runs with artifact authorization off: a read that must keep it is a \
                     function of another name)"
                } else {
                    ""
                };
                findings.push(Finding {
                    level: Level::Error,
                    rule: library_copies::RULE,
                    path: path.to_string(),
                    line: line(copy.at),
                    detail: format!(
                        "{} copies ScriptLib's {}: take it from the library, \
                         const {{{import}}} = ec.resource.script(\"component://framework/service/org/moqui/ScriptLib.js\"){authz}",
                        copy.name, copy.library
                    ),
                    key: format!("{} {}", library_copies::RULE, library_copies::entry(path, &copy.name)),
                });
            }
        }
        let (sites, rows, missing) = find_maps::sites(code, &masked, entities, imported);
        unresolved += missing;
        for site in stored_times::sites(&masked, &rows) {
            findings.push(Finding {
                level: Level::Warning,
                rule: stored_times::RULE,
                path: path.to_string(),
                line: line(site.at),
                detail: format!(
                    "{}.{} is the text of its milliseconds here, which new Date does not read: \
                     ec.user.timestampMillis(value) gives them as a number",
                    site.entity, site.field
                ),
                key: format!("{} {path} {} {}", stored_times::RULE, site.entity, site.field),
            });
        }
        for site in sites {
            let keys = site.keys.join(",");
            let detail = if site.rule == find_maps::UNKNOWN_FIELD {
                format!(
                    "{} has no field {keys} a condition compares: condition(map) leaves the key out, or refuses a json \
                     field given whole",
                    site.entity
                )
            } else if site.rule == find_maps::BULK_UNKNOWN_FIELD {
                format!(
                    "{} has no field {keys}: the bulk delete or update by this map is refused",
                    site.entity
                )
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
/// Returns an error when one of the roots cannot be read. A file that cannot is logged and passed over.
pub fn lint_tree(components: &Path, roots: &[PathBuf], entities: &dyn Entities) -> Result<Report, Error> {
    let (mut report, read) = lint_files(components, roots, entities)?;
    // an entry is checked when its file was read, or is gone from under a root the run read
    let covered = |entry: &str| {
        let file = entry.rsplit_once(' ').map_or(entry, |(file, _)| file);
        let path = components.join(file);
        read.contains(file) || (roots.iter().any(|root| path.starts_with(root)) && !path.exists())
    };
    apply_library_baseline(&mut report, &library_copies::baseline(), covered);
    Ok(report)
}

/// The findings of every file under `roots`, no baseline applied, and the names of the files read.
fn lint_files(
    components: &Path,
    roots: &[PathBuf],
    entities: &dyn Entities,
) -> Result<(Report, BTreeSet<String>), Error> {
    let enters = |name: &str| !name.starts_with('.') && !SKIPPED.contains(&name);
    let mut files = crate::walk::project_files(roots, &enters, &linted)?;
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
        let (findings, unresolved) = lint_with(name, text, *source, entities, &imported);
        report.files += 1;
        report.unresolved += unresolved;
        report.findings.extend(findings);
    }
    let read = texts.into_iter().map(|(name, _, _)| name).collect();
    Ok((report, read))
}

/// Whether the lint reads the file `path`: a script or an XML file, not a hidden, minified, generated or very large one.
fn linted(path: &Path) -> bool {
    let name = path.file_name().map(|name| name.to_string_lossy()).unwrap_or_default();
    !name.starts_with('.')
        && (name.ends_with(".js") || name.ends_with(".xml"))
        && !name.ends_with(".min.js")
        && !name.ends_with(".generated.js")
        && std::fs::metadata(path).is_ok_and(|meta| meta.len() <= MAX_BYTES)
}

/// Leaves out the library copies `known` holds, and names its entries that a file the run read (or should have, by its
/// path under a root) no longer has.
fn apply_library_baseline(report: &mut Report, known: &BTreeSet<String>, covered: impl Fn(&str) -> bool) {
    let prefix = format!("{} ", library_copies::RULE);
    let found: BTreeSet<String> = report
        .findings
        .iter()
        .filter_map(|finding| finding.key.strip_prefix(&prefix).map(str::to_string))
        .collect();
    report.library_retired = known
        .iter()
        .filter(|entry| !found.contains(*entry) && covered(entry))
        .cloned()
        .collect();
    let before = report.findings.len();
    report.findings.retain(|finding| {
        finding
            .key
            .strip_prefix(&prefix)
            .is_none_or(|entry| !known.contains(entry))
    });
    report.library_known = before - report.findings.len();
}

#[cfg(test)]
mod tests;
