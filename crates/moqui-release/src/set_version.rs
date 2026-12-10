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

//! `./moq release-version <version> [component...]`: the version written to each place versions.rs reads (the
//! Governance proposal's Addendum 2, step 2). Each edit replaces the one value in place and fails when the text it
//! expects is not there, so nothing is reformatted and no edit is a silent no-op. Nothing is committed.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use crate::cmd;
use crate::versions::{self, Component};

static COMPONENT_TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<component(\s[^>]*)?>").expect("component tag"));
static DEPENDS_TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<depends-on\s[^>]*>").expect("depends-on tag"));
static VERSION_ATTR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(\sversion\s*=\s*")([^"]*)(")"#).expect("version attribute"));

/// One file's change: its text before and after, and what changed in it.
#[derive(Debug)]
pub struct FileChange {
    pub path: PathBuf,
    pub rel: String,
    pub before: String,
    pub after: String,
    pub notes: Vec<String>,
}

/// Sets `version = "..."` in a Cargo.toml section.
pub fn set_cargo(text: &str, section: &str, version: &str) -> Result<(String, String), String> {
    let header = format!("[{section}]");
    let mut inside = false;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            inside = trimmed == header;
        } else if inside {
            if let Some(rest) = trimmed.strip_prefix("version") {
                if rest.trim_start().starts_with('=') {
                    let open = line
                        .find('"')
                        .ok_or_else(|| format!("{header} version is not a string"))?;
                    let close = line[open + 1..]
                        .find('"')
                        .ok_or_else(|| format!("{header} version is not closed"))?
                        + open
                        + 1;
                    let old = line[open + 1..close].to_string();
                    let mut out = String::with_capacity(text.len());
                    out.push_str(&text[..offset + open + 1]);
                    out.push_str(version);
                    out.push_str(&text[offset + close..]);
                    return Ok((out, old));
                }
            }
        }
        offset += line.len();
    }
    Err(format!("no version = \"...\" in {header}"))
}

/// Sets the top-level `"version"` of a JSON file, its first `"version": "..."` checked to be the top-level one.
pub fn set_json_top(text: &str, version: &str) -> Result<(String, String), String> {
    let value: serde_json::Value = serde_json::from_str(text).map_err(|e| format!("not JSON: {e}"))?;
    let old = value
        .get("version")
        .and_then(|v| v.as_str())
        .ok_or("no top-level \"version\"")?
        .to_string();
    let pattern =
        Regex::new(&format!(r#""version"(\s*:\s*")({})(")"#, regex::escape(&old))).expect("json version pattern");
    let out = pattern
        .replacen(text, 1, format!("\"version\"${{1}}{version}${{3}}"))
        .into_owned();
    let check: serde_json::Value = serde_json::from_str(&out).map_err(|e| format!("not JSON after the edit: {e}"))?;
    if check.get("version").and_then(|v| v.as_str()) != Some(version) {
        return Err("the first \"version\" is not the top-level one".to_string());
    }
    Ok((out, old))
}

/// Sets the version attribute of a component.xml's root element.
pub fn set_component(text: &str, version: &str) -> Result<(String, String), String> {
    let tag = COMPONENT_TAG.find(text).ok_or("no <component> element")?;
    let caps = VERSION_ATTR
        .captures(tag.as_str())
        .ok_or("the <component> element has no version attribute")?;
    let old = caps[2].to_string();
    let new_tag = VERSION_ATTR.replace(tag.as_str(), format!("${{1}}{version}${{3}}"));
    Ok((
        format!("{}{}{}", &text[..tag.start()], new_tag, &text[tag.end()..]),
        old,
    ))
}

/// Sets the version of each `depends-on` naming the component that has one; how many changed.
pub fn set_depends_on(text: &str, on: &str, version: &str) -> (String, usize) {
    let mut changed = 0;
    let out = DEPENDS_TAG.replace_all(text, |caps: &regex::Captures| {
        let tag = &caps[0];
        if versions::attr(tag, "name").as_deref() == Some(on) && VERSION_ATTR.is_match(tag) {
            changed += 1;
            VERSION_ATTR.replace(tag, format!("${{1}}{version}${{3}}")).into_owned()
        } else {
            tag.to_string()
        }
    });
    (out.into_owned(), changed)
}

/// Sets the version of a component's line in addons.xml (by its name or component-name).
pub fn set_addons(text: &str, component: &str, version: &str) -> Result<(String, String), String> {
    let entry = versions::addons(text)
        .into_iter()
        .find(|a| a.component() == component)
        .ok_or_else(|| format!("addons.xml has no component {component}"))?;
    let mut out = String::with_capacity(text.len());
    let mut old = None;
    for (index, line) in text.split_inclusive('\n').enumerate() {
        if index + 1 == entry.line {
            let tag = COMPONENT_TAG
                .find_iter(line)
                .find(|m| {
                    versions::attr(m.as_str(), "component-name")
                        .or_else(|| versions::attr(m.as_str(), "name"))
                        .as_deref()
                        == Some(component)
                })
                .ok_or_else(|| format!("addons.xml line {}: no component {component}", entry.line))?;
            let caps = VERSION_ATTR
                .captures(tag.as_str())
                .ok_or_else(|| format!("addons.xml line {}: {component} has no version attribute", entry.line))?;
            old = Some(caps[2].to_string());
            let new_tag = VERSION_ATTR.replace(tag.as_str(), format!("${{1}}{version}${{3}}"));
            out.push_str(&line[..tag.start()]);
            out.push_str(&new_tag);
            out.push_str(&line[tag.end()..]);
        } else {
            out.push_str(line);
        }
    }
    Ok((out, old.unwrap_or_default()))
}

/// One edit of a file's text: the new text and what changed, or why it cannot be made.
type Edit<'a> = dyn FnMut(&str) -> Result<(String, Vec<String>), String> + 'a;

/// The changes that set the version: with no component names the framework and every component that is a repository
/// of its own, in step; with names only those components. Each component's depends-on and addons.xml line follow.
pub fn plan(root: &Path, version: &str, names: &[String]) -> Result<Vec<FileChange>, String> {
    let parsed = versions::parse(version)?;
    let (components, errors) = versions::components(root);
    if !errors.is_empty() {
        return Err(errors.join("; "));
    }
    for name in names {
        if !components.iter().any(|c| &c.name == name && c.own_repo) {
            return Err(format!(
                "no component {name} in a repository of its own under runtime/components"
            ));
        }
    }
    let lockstep = names.is_empty();
    let mut files: BTreeMap<PathBuf, FileChange> = BTreeMap::new();
    let mut edit = |path: PathBuf, f: &mut Edit| -> Result<(), String> {
        let rel = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().into_owned();
        let change = match files.remove(&path) {
            Some(c) => c,
            None => {
                let text = std::fs::read_to_string(&path).map_err(|e| format!("{rel}: {e}"))?;
                FileChange {
                    path: path.clone(),
                    rel: rel.clone(),
                    before: text.clone(),
                    after: text,
                    notes: Vec::new(),
                }
            }
        };
        let (after, notes) = f(&change.after).map_err(|e| format!("{rel}: {e}"))?;
        let mut change = FileChange { after, ..change };
        change.notes.extend(notes);
        files.insert(path, change);
        Ok(())
    };
    let note = |what: &str, old: &str| format!("{what}: {old} -> {version}");

    if lockstep {
        if !parsed.pre.is_empty() && root.join("crates/moqui-mobile/Cargo.toml").exists() {
            return Err(format!(
                "{version} is a prerelease: the Android app's versionCode has no place for one"
            ));
        }
        edit(root.join("Cargo.toml"), &mut |t| {
            set_cargo(t, "workspace.package", version)
                .map(|(o, old)| (o, vec![note("[workspace.package] version", &old)]))
        })?;
        for pinned in versions::pinned_crates(root) {
            edit(root.join(&pinned.file), &mut |t| {
                set_cargo(t, "package", version).map(|(o, old)| (o, vec![note("[package] version", &old)]))
            })?;
        }
        for conf in versions::tauri_confs(root) {
            edit(root.join(&conf.file), &mut |t| {
                set_json_top(t, version).map(|(o, old)| (o, vec![note("version", &old)]))
            })?;
        }
        for helper in versions::helper_crates(root) {
            edit(root.join(&helper.file), &mut |t| {
                set_cargo(t, "package", version)
                    .or_else(|_| set_cargo(t, "workspace.package", version))
                    .map(|(o, old)| (o, vec![note("version", &old)]))
            })?;
        }
    }

    let chosen: Vec<&Component> = components
        .iter()
        .filter(|c| c.own_repo && !c.name.contains('@') && (lockstep || names.contains(&c.name)))
        .collect();
    let addons_path = root.join("addons.xml");
    let addons_text = std::fs::read_to_string(&addons_path).unwrap_or_default();
    let listed = versions::addons(&addons_text);
    for c in &chosen {
        edit(root.join(&c.file), &mut |t| {
            set_component(t, version).map(|(o, old)| (o, vec![note("version", &old)]))
        })?;
        for other in &components {
            if other.depends.iter().any(|(on, v)| on == &c.name && v.is_some()) {
                edit(root.join(&other.file), &mut |t| {
                    let (out, n) = set_depends_on(t, &c.name, version);
                    Ok((
                        out,
                        if n > 0 {
                            vec![format!("depends-on {} -> {version}", c.name)]
                        } else {
                            Vec::new()
                        },
                    ))
                })?;
            }
        }
        if listed.iter().any(|a| a.component() == c.name) {
            edit(addons_path.clone(), &mut |t| {
                set_addons(t, &c.name, version).map(|(o, old)| (o, vec![note(&format!("{} version", c.name), &old)]))
            })?;
        }
    }
    Ok(files.into_values().filter(|c| c.before != c.after).collect())
}

/// Writes the changes, then lets cargo bring the locks' own path versions up to date (`cargo metadata`, offline):
/// the workspace's Cargo.lock and each app crate's own, those that exist. A lock that cargo cannot update is named, not
/// fatal.
pub fn apply(root: &Path, changes: &[FileChange]) -> Result<Vec<String>, String> {
    for change in changes {
        std::fs::write(&change.path, &change.after).map_err(|e| format!("{}: {e}", change.rel))?;
    }
    let mut notes = Vec::new();
    if !changes.iter().any(|c| c.rel.ends_with("Cargo.toml")) {
        return Ok(notes);
    }
    let mut dirs = vec![root.to_path_buf()];
    if let Ok(entries) = std::fs::read_dir(root.join("crates")) {
        let mut crates: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        crates.sort();
        dirs.extend(crates);
    }
    // only the locks that are there: a crate without its own lock takes the workspace's when it is built
    for dir in dirs.into_iter().filter(|d| d.join("Cargo.lock").exists()) {
        let manifest = dir.join("Cargo.toml");
        let text = manifest.to_string_lossy();
        let rel = manifest.strip_prefix(root).unwrap_or(&manifest).display().to_string();
        match cmd::run(
            root,
            "cargo",
            &[
                "metadata",
                "--format-version",
                "1",
                "--offline",
                "--manifest-path",
                &text,
            ],
        ) {
            Ok(out) if out.ok => notes.push(format!("lock updated for {rel}")),
            Ok(out) => notes.push(format!("the lock of {rel} was not updated: {}", out.error_text())),
            Err(e) => notes.push(format!("the lock of {rel} was not updated: {e}")),
        }
    }
    Ok(notes)
}

/// The changes by repository, for the console.
pub fn describe(root: &Path, changes: &[FileChange]) -> String {
    let repos = crate::repos::discover(root);
    let mut by_repo: BTreeMap<String, Vec<&FileChange>> = BTreeMap::new();
    for change in changes {
        let repo = repos
            .iter()
            .filter(|r| change.path.starts_with(&r.path))
            .max_by_key(|r| r.path.components().count())
            .map(|r| r.rel.clone())
            .unwrap_or_else(|| ".".to_string());
        by_repo.entry(repo).or_default().push(change);
    }
    let mut out = String::new();
    for (repo, changes) in by_repo {
        out.push_str(&format!("== {repo}\n"));
        for change in changes {
            out.push_str(&format!("  {}\n", change.rel));
            for note in &change.notes {
                out.push_str(&format!("    {note}\n"));
            }
        }
    }
    out
}

#[cfg(test)]
#[path = "set_version_tests.rs"]
mod tests;
