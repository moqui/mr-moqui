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

//! Where a release's version numbers live, read for the audit's checks and written by `release-version`
//! (set_version.rs), one list for both: the workspace's `[workspace.package]`, the crates outside it that pin their
//! own (the Tauri apps and their plugins), a `tauri.conf.json`, a helper's `Cargo.toml`, each component's
//! `component.xml` and its `depends-on`, and `addons.xml` (the Governance proposal's Addendum 2, step 2).

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use quick_xml::events::Event;
use regex::Regex;

use crate::report::{table, Report, Status};
use crate::repos;

/// The placeholder base and dev components carry for the framework's version.
pub const FRAMEWORK_PLACEHOLDER: &str = "${moqui_version}";

static ATTR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"([A-Za-z_][\w:.-]*)\s*=\s*"([^"]*)""#).expect("attribute pattern"));
static ADDON_COMPONENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<component\s[^>]*>").expect("addons pattern"));

/// The value of an attribute in a start tag's text.
pub fn attr(tag: &str, name: &str) -> Option<String> {
    ATTR.captures_iter(tag)
        .find(|c| &c[1] == name)
        .map(|c| c[2].to_string())
}

/// The `version = "..."` of a Cargo.toml section (`package` or `workspace.package`); None when the section has none or
/// inherits it (`version.workspace = true`).
pub fn cargo_version(text: &str, section: &str) -> Option<String> {
    let header = format!("[{section}]");
    let mut inside = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            inside = trimmed == header;
            continue;
        }
        if !inside {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("version") {
            let rest = rest.trim_start();
            if let Some(value) = rest.strip_prefix('=') {
                let value = value.trim();
                if let Some(quoted) = value.strip_prefix('"') {
                    return quoted.split('"').next().map(str::to_string);
                }
            }
        }
    }
    None
}

/// A component's `component.xml`.
#[derive(Debug, Clone, Default)]
pub struct Component {
    /// Its name: the `name` attribute, else its directory's.
    pub name: String,
    pub dir: PathBuf,
    /// Its component.xml from the root.
    pub file: String,
    /// Its set: base, addon, dev or test.
    pub set: String,
    pub version: Option<String>,
    /// Each `depends-on`: the component named and the version asked for.
    pub depends: Vec<(String, Option<String>)>,
    /// Whether it is a repository of its own (released with its own version), not a part of the root's.
    pub own_repo: bool,
    pub disabled: Option<String>,
}

/// Reads a component.xml: the root's name, version and disabled, and each depends-on.
pub fn read_component(text: &str) -> Result<Component, String> {
    let mut reader = quick_xml::Reader::from_str(text);
    let mut component = Component::default();
    let mut seen_root = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                let tag = e.to_string();
                let local = e.local_name();
                let name = local.as_ref().to_string();
                if !seen_root {
                    if name != "component" {
                        return Err(format!("the root element is {name}, not component"));
                    }
                    seen_root = true;
                    component.name = attr(&tag, "name").unwrap_or_default();
                    component.version = attr(&tag, "version");
                    component.disabled = attr(&tag, "disabled");
                } else if name == "depends-on" {
                    if let Some(on) = attr(&tag, "name") {
                        component.depends.push((on, attr(&tag, "version")));
                    }
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => return Err(format!("not readable XML: {e}")),
        }
    }
    if !seen_root {
        return Err("no component element".to_string());
    }
    Ok(component)
}

/// Every `runtime/components/<set>/<dir>/component.xml`, by set and name; one that cannot be read is an error in the
/// second list, naming it.
pub fn components(root: &Path) -> (Vec<Component>, Vec<String>) {
    let mut found = Vec::new();
    let mut errors = Vec::new();
    let base = root.join("runtime/components");
    for set in ["base", "addon", "dev", "test"] {
        let Ok(entries) = std::fs::read_dir(base.join(set)) else {
            continue;
        };
        let mut dirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        dirs.sort();
        for dir in dirs {
            let file = dir.join("component.xml");
            let Ok(text) = std::fs::read_to_string(&file) else {
                continue;
            };
            let rel = rel_path(root, &file);
            match read_component(&text) {
                Ok(mut c) => {
                    if c.name.is_empty() {
                        c.name = dir
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                    }
                    c.own_repo = dir.join(".git").exists();
                    c.set = set.to_string();
                    c.dir = dir;
                    c.file = rel;
                    found.push(c);
                }
                Err(e) => errors.push(format!("{rel}: {e}")),
            }
        }
    }
    (found, errors)
}

/// A `<component>` of addons.xml.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddonEntry {
    pub name: String,
    /// The component.xml name of a fork whose repository has another name.
    pub component_name: Option<String>,
    pub version: Option<String>,
    pub line: usize,
}

impl AddonEntry {
    pub fn component(&self) -> &str {
        self.component_name.as_deref().unwrap_or(&self.name)
    }
}

/// The components of an addons.xml, one element a line as ./moq reads it.
pub fn addons(text: &str) -> Vec<AddonEntry> {
    let mut found = Vec::new();
    let mut in_comment = false;
    for (index, line) in text.lines().enumerate() {
        let mut rest = line;
        // the header comment's text names elements too; skip comments
        loop {
            if in_comment {
                match rest.find("-->") {
                    Some(end) => {
                        rest = &rest[end + 3..];
                        in_comment = false;
                    }
                    None => break,
                }
            } else {
                match rest.find("<!--") {
                    Some(start) => {
                        scan_addon(&rest[..start], index + 1, &mut found);
                        rest = &rest[start + 4..];
                        in_comment = true;
                    }
                    None => {
                        scan_addon(rest, index + 1, &mut found);
                        break;
                    }
                }
            }
        }
    }
    found
}

fn scan_addon(text: &str, line: usize, found: &mut Vec<AddonEntry>) {
    for m in ADDON_COMPONENT.find_iter(text) {
        let tag = m.as_str();
        if let Some(name) = attr(tag, "name") {
            found.push(AddonEntry {
                name,
                component_name: attr(tag, "component-name"),
                version: attr(tag, "version"),
                line,
            });
        }
    }
}

/// A crate outside the workspace's version, pinned in its own Cargo.toml.
#[derive(Debug, Clone)]
pub struct Pinned {
    pub file: String,
    pub version: String,
}

/// The crates under crates/ that pin their own `[package] version` instead of inheriting the workspace's.
pub fn pinned_crates(root: &Path) -> Vec<Pinned> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(root.join("crates")) else {
        return found;
    };
    let mut dirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    dirs.sort();
    for dir in dirs {
        let file = dir.join("Cargo.toml");
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        if let Some(version) = cargo_version(&text, "package") {
            found.push(Pinned {
                file: rel_path(root, &file),
                version,
            });
        }
    }
    found
}

/// The `tauri.conf.json` files under crates/ with their top-level version.
pub fn tauri_confs(root: &Path) -> Vec<Pinned> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(root.join("crates")) else {
        return found;
    };
    let mut dirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    dirs.sort();
    for dir in dirs {
        let file = dir.join("tauri.conf.json");
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        let version = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|v| v.get("version").and_then(|v| v.as_str()).map(str::to_string));
        if let Some(version) = version {
            found.push(Pinned {
                file: rel_path(root, &file),
                version,
            });
        }
    }
    found
}

/// The helper repositories under helpers/ with their own version.
pub fn helper_crates(root: &Path) -> Vec<Pinned> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(root.join("helpers")) else {
        return found;
    };
    let mut dirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    dirs.sort();
    for dir in dirs {
        let file = dir.join("Cargo.toml");
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        if let Some(version) = cargo_version(&text, "package").or_else(|| cargo_version(&text, "workspace.package")) {
            found.push(Pinned {
                file: rel_path(root, &file),
                version,
            });
        }
    }
    found
}

pub fn workspace_version(root: &Path) -> Result<String, String> {
    let file = root.join("Cargo.toml");
    let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    cargo_version(&text, "workspace.package").ok_or_else(|| "Cargo.toml has no [workspace.package] version".to_string())
}

/// Whether a repository's ReleaseNotes.md has a heading for the version (`## Release 1.2.0`, any level, `v` allowed).
pub fn release_notes_have(dir: &Path, version: &str) -> Option<bool> {
    let text = std::fs::read_to_string(dir.join("ReleaseNotes.md")).ok()?;
    Some(release_notes_section(&text, version).is_some())
}

/// The text under a release's heading in ReleaseNotes.md, up to the next heading of that level or higher.
pub fn release_notes_section(text: &str, version: &str) -> Option<String> {
    let pattern = format!(r"(?i)^(#+)\s*release\s+v?{}(\s|$)", regex::escape(version));
    let heading = Regex::new(&pattern).ok()?;
    let mut level = None;
    let mut body = Vec::new();
    for line in text.lines() {
        match level {
            None => {
                if let Some(c) = heading.captures(line) {
                    level = Some(c[1].len());
                }
            }
            Some(depth) => {
                let hashes = line.chars().take_while(|c| *c == '#').count();
                if hashes > 0 && hashes <= depth && line[hashes..].starts_with(' ') {
                    break;
                }
                body.push(line);
            }
        }
    }
    level.map(|_| body.join("\n").trim().to_string())
}

fn rel_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root).unwrap_or(path).to_string_lossy().into_owned()
}

/// A version's text as semver, or the reason it is not.
pub fn parse(version: &str) -> Result<semver::Version, String> {
    semver::Version::parse(version).map_err(|e| format!("{version:?} is not a semantic version: {e}"))
}

/// The version a component releases at: its own, or the framework's for the placeholder.
pub fn effective<'a>(version: Option<&'a str>, framework: &'a str) -> Option<&'a str> {
    match version {
        Some(FRAMEWORK_PLACEHOLDER) => Some(framework),
        other => other,
    }
}

/// The version checks, as the audit and `release-tag` make them; their table goes in a section of the report.
pub fn audit(root: &Path, report: &mut Report) -> String {
    const AREA: &str = "Versions";
    let mut out = String::new();
    let framework = match workspace_version(root) {
        Ok(v) => v,
        Err(e) => {
            report.check(AREA, "workspace version", Status::Fail, e);
            return out;
        }
    };
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row = |file: &str, what: &str, value: &str, status: Status, note: String| {
        rows.push(vec![
            file.to_string(),
            what.to_string(),
            value.to_string(),
            status.label().to_string(),
            note,
        ]);
    };

    // The framework's version, and that it moves past the root's last tag.
    match parse(&framework) {
        Ok(v) => {
            let (status, note) = against_last_tag(root, &v);
            row(
                "Cargo.toml",
                "[workspace.package] version",
                &framework,
                status,
                note.clone(),
            );
            report.check(AREA, "framework version", status, format!("{framework}: {note}"));
        }
        Err(e) => {
            row(
                "Cargo.toml",
                "[workspace.package] version",
                &framework,
                Status::Fail,
                e.clone(),
            );
            report.check(AREA, "framework version", Status::Fail, e);
        }
    }

    // The crates outside the workspace follow it.
    let mut mismatched = Vec::new();
    for pinned in pinned_crates(root).into_iter().chain(tauri_confs(root)) {
        let mut status = if pinned.version == framework {
            Status::Pass
        } else {
            Status::Fail
        };
        let mut note = if status == Status::Pass {
            String::new()
        } else {
            format!("not {framework}")
        };
        if pinned.file.starts_with("crates/moqui-mobile/")
            && parse(&pinned.version).map(|v| !v.pre.is_empty()).unwrap_or(false)
        {
            status = Status::Fail;
            note = "a prerelease: the Android versionCode has no place for it".to_string();
        }
        if status == Status::Fail {
            mismatched.push(format!("{} ({})", pinned.file, pinned.version));
        }
        row(&pinned.file, "version", &pinned.version, status, note);
    }
    report.check(
        AREA,
        "app crates and tauri.conf.json follow the framework",
        if mismatched.is_empty() {
            Status::Pass
        } else {
            Status::Fail
        },
        mismatched.join(", "),
    );
    for helper in helper_crates(root) {
        let status = if helper.version == framework {
            Status::Pass
        } else {
            Status::Warn
        };
        row(
            &helper.file,
            "version",
            &helper.version,
            status,
            "a helper program of its own".to_string(),
        );
        if status == Status::Warn {
            report.check(
                AREA,
                format!("{} version", helper.file),
                status,
                format!("{} is not {framework}", helper.version),
            );
        }
    }

    // Components: their version, their depends-on, and addons.xml.
    let (components, errors) = components(root);
    for e in errors {
        report.check(AREA, "component.xml", Status::Fail, e);
    }
    let addons_text = std::fs::read_to_string(root.join("addons.xml")).ok();
    let addon_entries = addons_text.as_deref().map(addons).unwrap_or_default();
    for c in &components {
        let value = c.version.clone().unwrap_or_default();
        if c.name.contains('@') {
            continue; // the component template's own file
        }
        if !c.own_repo {
            let status = match c.version.as_deref() {
                Some(FRAMEWORK_PLACEHOLDER) => Status::Pass,
                None => Status::Info,
                Some(_) => Status::Info,
            };
            row(
                &c.file,
                "version (part of the root repository)",
                &value,
                status,
                String::new(),
            );
            continue;
        }
        let (status, note) = match c.version.as_deref().map(parse) {
            None => (Status::Fail, "no version".to_string()),
            Some(Err(e)) => (Status::Fail, e),
            Some(Ok(v)) => against_last_tag(&c.dir, &v),
        };
        row(&c.file, "version", &value, status, note.clone());
        report.check(
            AREA,
            format!("{} version", c.name),
            status,
            format!("{value} {note}").trim().to_string(),
        );
        match addon_entries.iter().find(|a| a.component() == c.name) {
            None if addons_text.is_some() => {
                row(
                    "addons.xml",
                    &format!("{} version", c.name),
                    "",
                    Status::Info,
                    "not listed".to_string(),
                );
            }
            None => {}
            Some(entry) => {
                let listed = entry.version.clone().unwrap_or_default();
                let (status, note) = if listed.is_empty() {
                    (Status::Fail, "empty: ./moq release-version sets it".to_string())
                } else if c.version.as_deref() == Some(listed.as_str()) {
                    (Status::Pass, String::new())
                } else {
                    (Status::Fail, format!("component.xml has {value}"))
                };
                row(
                    &format!("addons.xml:{}", entry.line),
                    &format!("{} version", c.name),
                    &listed,
                    status,
                    note.clone(),
                );
                report.check(AREA, format!("addons.xml {}", c.name), status, note);
            }
        }
    }
    for c in &components {
        for (on, wanted) in &c.depends {
            let Some(wanted) = wanted else { continue };
            let target = components.iter().find(|t| &t.name == on);
            let actual = target.and_then(|t| effective(t.version.as_deref(), &framework));
            let (status, note) = match actual {
                None => (Status::Warn, format!("{on} is not here")),
                Some(actual) if actual == wanted => (Status::Pass, String::new()),
                Some(actual) => (Status::Fail, format!("{on} is {actual}")),
            };
            row(&c.file, &format!("depends-on {on}"), wanted, status, note.clone());
            if status != Status::Pass {
                report.check(
                    AREA,
                    format!("{} depends-on {on}", c.name),
                    status,
                    format!("asks {wanted}: {note}"),
                );
            }
        }
    }

    out.push_str(&table(&["File", "What", "Value", "Result", "Note"], &rows));
    out
}

/// A version against the greatest `v<semver>` tag of its repository: past it passes; the same is a warning (tagged
/// already); before it fails.
fn against_last_tag(repo: &Path, version: &semver::Version) -> (Status, String) {
    match repos::version_tags(repo).pop() {
        None => (Status::Pass, "no earlier v tag".to_string()),
        Some((last, tag)) if *version > last => (Status::Pass, format!("after {tag}")),
        Some((last, tag)) if *version == last => (Status::Warn, format!("{tag} exists already")),
        Some((_, tag)) => (Status::Fail, format!("before the last tag, {tag}")),
    }
}

#[cfg(test)]
#[path = "versions_tests.rs"]
pub(crate) mod tests;
