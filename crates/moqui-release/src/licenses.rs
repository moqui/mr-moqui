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

//! The license audit. Two rules apply. The Governance proposal's Contribution Policy permits third-party works only
//! under a permissive or weak copyleft license (CC0, Apache, MIT, BSD, EPL, MPL, LGPL), never a strong copyleft one
//! (GPL, AGPL). deny.toml is the repository's own stricter list for its Rust crates (plans/archive/License-Review.md),
//! which cargo deny checks with the advisories, bans and sources. Every crate in a lock and every library in a
//! component's MANIFEST.json is classed by the first rule; cargo deny gives the second.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::cmd;

/// A license's class under the Contribution Policy, best to worst.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Class {
    Permissive,
    WeakCopyleft,
    /// Not known here: a person reads it.
    Unknown,
    StrongCopyleft,
}

impl Class {
    pub fn label(self) -> &'static str {
        match self {
            Class::Permissive => "permissive",
            Class::WeakCopyleft => "weak copyleft",
            Class::Unknown => "needs review",
            Class::StrongCopyleft => "strong copyleft",
        }
    }
}

const PERMISSIVE: &[&str] = &[
    "MIT",
    "MIT-0",
    "MIT-Modern-Variant",
    "Apache-2.0",
    "BSD-1-Clause",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "BSD-3-Clause-Clear",
    "ISC",
    "0BSD",
    "Unlicense",
    "Zlib",
    "zlib-acknowledgement",
    "BSL-1.0",
    "PostgreSQL",
    "Unicode-3.0",
    "Unicode-DFS-2016",
    "CDLA-Permissive-2.0",
    "CC0-1.0",
    "CC-BY-3.0",
    "CC-BY-4.0",
    "BlueOak-1.0.0",
    "NCSA",
    "X11",
    "Python-2.0",
    "OpenSSL",
    "bzip2-1.0.6",
    "curl",
    "WTFPL",
    "Artistic-2.0",
];

const WEAK: &[&str] = &[
    "MPL-1.1", "MPL-2.0", "EPL-1.0", "EPL-2.0", "CDDL-1.0", "CDDL-1.1", "OFL-1.1", "CPL-1.0",
];

/// Exceptions that make a license's terms no stronger than permissive or weak copyleft.
const LIBRARY_EXCEPTIONS: &[&str] = &["LLVM-exception", "Classpath-exception-2.0", "GCC-exception-3.1"];

/// One license identifier's class.
pub fn class_of(id: &str) -> Class {
    let id = id.trim().trim_end_matches('+');
    if PERMISSIVE.contains(&id) {
        return Class::Permissive;
    }
    if WEAK.contains(&id) || id.starts_with("LGPL-") {
        return Class::WeakCopyleft;
    }
    if id.starts_with("GPL-")
        || id.starts_with("AGPL-")
        || id == "SSPL-1.0"
        || id.starts_with("EUPL-")
        || id == "OSL-3.0"
    {
        return Class::StrongCopyleft;
    }
    Class::Unknown
}

/// The class of an SPDX expression: an OR takes its best choice, an AND its worst term; the older `/` is an OR.
pub fn classify(expression: &str) -> Class {
    let spaced = expression.replace('(', " ( ").replace(')', " ) ").replace('/', " OR ");
    let tokens: Vec<&str> = spaced.split_whitespace().collect();
    if tokens.is_empty() {
        return Class::Unknown;
    }
    let mut parser = Parser { tokens, at: 0 };
    match parser.or() {
        Some(class) if parser.at == parser.tokens.len() => class,
        _ => Class::Unknown,
    }
}

struct Parser<'a> {
    tokens: Vec<&'a str>,
    at: usize,
}

impl Parser<'_> {
    fn next(&mut self) -> Option<&str> {
        let t = self.tokens.get(self.at).copied();
        self.at += 1;
        t
    }

    fn peek(&self) -> Option<&str> {
        self.tokens.get(self.at).copied()
    }

    fn or(&mut self) -> Option<Class> {
        let mut best = self.and()?;
        while self.peek().is_some_and(|t| t.eq_ignore_ascii_case("OR")) {
            self.at += 1;
            best = best.min(self.and()?);
        }
        Some(best)
    }

    fn and(&mut self) -> Option<Class> {
        let mut worst = self.term()?;
        while self.peek().is_some_and(|t| t.eq_ignore_ascii_case("AND")) {
            self.at += 1;
            worst = worst.max(self.term()?);
        }
        Some(worst)
    }

    fn term(&mut self) -> Option<Class> {
        let token = self.next()?;
        if token == "(" {
            let inner = self.or()?;
            return (self.next()? == ")").then_some(inner);
        }
        if [")", "AND", "OR", "WITH"].iter().any(|k| token.eq_ignore_ascii_case(k)) {
            return None;
        }
        let mut class = class_of(token);
        if self.peek().is_some_and(|t| t.eq_ignore_ascii_case("WITH")) {
            self.at += 1;
            let exception = self.next()?;
            if LIBRARY_EXCEPTIONS.contains(&exception) && class == Class::StrongCopyleft {
                class = Class::WeakCopyleft;
            }
        }
        Some(class)
    }
}

/// A package of a Cargo lock, from cargo metadata.
#[derive(Debug, Clone)]
pub struct Package {
    pub name: String,
    pub version: String,
    pub license: Option<String>,
    pub license_file: Option<String>,
    /// None for a path package.
    pub source: Option<String>,
    pub manifest: PathBuf,
    /// Its `authors`, for a notice whose crate carries no licence file.
    pub authors: Vec<String>,
}

impl Package {
    pub fn class(&self) -> Class {
        self.license.as_deref().map(classify).unwrap_or(Class::Unknown)
    }

    pub fn license_text(&self) -> String {
        match (&self.license, &self.license_file) {
            (Some(l), _) => l.clone(),
            (None, Some(f)) => format!("file {f}"),
            (None, None) => "none given".to_string(),
        }
    }
}

/// The packages of the lock at a manifest, as it is (`--locked --offline`).
pub fn cargo_packages(root: &Path, manifest: &Path) -> Result<Vec<Package>, String> {
    cargo_packages_with(root, manifest, &[])
}

/// As [`cargo_packages`], with more of cargo metadata's arguments (`--all-features`).
pub fn cargo_packages_with(root: &Path, manifest: &Path, more: &[&str]) -> Result<Vec<Package>, String> {
    let manifest_text = manifest.to_string_lossy();
    let mut args = vec![
        "metadata",
        "--format-version",
        "1",
        "--locked",
        "--offline",
        "--manifest-path",
        &manifest_text,
    ];
    args.extend_from_slice(more);
    let out = cmd::run(root, "cargo", &args)?;
    if !out.ok {
        return Err(format!(
            "cargo metadata for {}: {}",
            manifest.display(),
            out.error_text()
        ));
    }
    packages_of(&out.stdout)
}

/// [`cargo_packages`] from cargo metadata's JSON.
pub fn packages_of(json: &str) -> Result<Vec<Package>, String> {
    let value: Value = serde_json::from_str(json).map_err(|e| format!("cargo metadata's output: {e}"))?;
    let Some(packages) = value.get("packages").and_then(Value::as_array) else {
        return Err("cargo metadata's output has no packages".to_string());
    };
    let text = |p: &Value, k: &str| p.get(k).and_then(Value::as_str).map(str::to_string);
    Ok(packages
        .iter()
        .map(|p| Package {
            name: text(p, "name").unwrap_or_default(),
            version: text(p, "version").unwrap_or_default(),
            license: text(p, "license"),
            license_file: text(p, "license_file"),
            source: text(p, "source"),
            manifest: PathBuf::from(text(p, "manifest_path").unwrap_or_default()),
            authors: p
                .get("authors")
                .and_then(Value::as_array)
                .map(|all| all.iter().filter_map(Value::as_str).map(str::to_string).collect())
                .unwrap_or_default(),
        })
        .collect())
}

/// A diagnostic of cargo deny.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub severity: String,
    pub code: String,
    pub message: String,
    /// The crate or line it is about.
    pub subject: String,
    pub advisory: Option<String>,
    /// The day the advisory was published (`2026-12-23`).
    pub date: Option<String>,
    /// Its CVSS vector, which about half of the advisories have.
    pub cvss: Option<String>,
    /// The advisory's text.
    pub description: String,
}

/// What a cargo deny check found.
#[derive(Debug, Default)]
pub struct DenyResult {
    pub ok: bool,
    pub diagnostics: Vec<Diagnostic>,
}

impl DenyResult {
    pub fn errors(&self) -> impl Iterator<Item = &Diagnostic> {
        self.diagnostics.iter().filter(|d| d.severity == "error")
    }

    pub fn warnings(&self) -> impl Iterator<Item = &Diagnostic> {
        self.diagnostics.iter().filter(|d| d.severity == "warning")
    }
}

/// The features a released package has beyond the workspace's defaults: the ML helper's Vulkan (`./moq archive`).
const RELEASED_FEATURES: &str = "moqui-ml-helper/vulkan";

/// Runs one cargo deny check (advisories, bans, licenses or sources), for a manifest and target when given, else for
/// the workspace as it is released: deny.toml's targets and [`RELEASED_FEATURES`].
pub fn cargo_deny(
    root: &Path,
    manifest: Option<&Path>,
    target: Option<&str>,
    checks: &[&str],
) -> Result<DenyResult, String> {
    let manifest_text = manifest.map(|m| m.to_string_lossy().into_owned());
    if let Some(m) = manifest.filter(|m| !m.is_file()) {
        return Err(format!("no {}, so its crates are not checked", m.display()));
    }
    let mut args = vec!["deny", "--format", "json"];
    if let Some(m) = &manifest_text {
        args.extend(["--manifest-path", m]);
    } else {
        args.extend(["--features", RELEASED_FEATURES]);
    }
    if let Some(t) = target {
        args.extend(["--target", t]);
    }
    args.push("check");
    args.extend_from_slice(checks);
    let out = cmd::run(root, "cargo", &args)?;
    let diagnostics = diagnostics_of(&out.stderr);
    if !out.ok && diagnostics.is_empty() {
        return Err(format!("cargo deny {}: {}", checks.join(" "), out.error_text()));
    }
    Ok(DenyResult {
        ok: out.ok,
        diagnostics,
    })
}

/// cargo deny's JSON lines: each diagnostic, its summary left out.
pub fn diagnostics_of(stderr: &str) -> Vec<Diagnostic> {
    let mut found = Vec::new();
    for line in stderr.lines() {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if value.get("type").and_then(Value::as_str) != Some("diagnostic") {
            continue;
        }
        let Some(fields) = value.get("fields") else { continue };
        let text = |k: &str| fields.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        let subject = fields
            .get("labels")
            .and_then(Value::as_array)
            .and_then(|l| l.first())
            .and_then(|l| l.get("span"))
            .and_then(Value::as_str)
            .map(|s| s.split(" registry+").next().unwrap_or(s).to_string())
            .unwrap_or_default();
        let of_advisory = |k: &str| {
            fields
                .get("advisory")
                .and_then(|a| a.get(k))
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        found.push(Diagnostic {
            severity: text("severity"),
            code: text("code"),
            message: text("message"),
            subject,
            advisory: of_advisory("id"),
            date: of_advisory("date"),
            cvss: of_advisory("cvss"),
            description: of_advisory("description").unwrap_or_default(),
        });
    }
    found
}

/// The allow list of deny.toml's `[licenses]`, and its exceptions as (crate, licenses).
pub fn deny_policy(text: &str) -> (Vec<String>, Vec<(String, Vec<String>)>) {
    let mut allow = Vec::new();
    let mut exceptions = Vec::new();
    let mut section = String::new();
    let mut list: Option<&str> = None;
    let quoted = |s: &str| -> Vec<String> { s.split('"').skip(1).step_by(2).map(str::to_string).collect() };
    for line in text.lines() {
        let code = line.split('#').next().unwrap_or_default().trim();
        if code.starts_with('[') && !code.starts_with("[[") && code.ends_with(']') && list.is_none() {
            section = code.to_string();
            continue;
        }
        if section != "[licenses]" {
            continue;
        }
        match list {
            None => {
                if let Some(rest) = code.strip_prefix("allow") {
                    if rest.trim_start().starts_with('=') {
                        list = Some("allow");
                        allow.extend(quoted(rest));
                    }
                } else if code.starts_with("exceptions") {
                    list = Some("exceptions");
                }
                if code.ends_with(']') && list == Some("allow") {
                    list = None;
                }
            }
            Some(which) => {
                if which == "allow" {
                    allow.extend(quoted(code));
                } else if let Some(crate_at) = code.find("crate") {
                    let licenses = quoted(&code[..crate_at]);
                    if let Some(name) = quoted(&code[crate_at..]).into_iter().next() {
                        exceptions.push((name, licenses));
                    }
                }
                if code == "]" {
                    list = None;
                }
            }
        }
    }
    (allow, exceptions)
}

/// A library of a component's MANIFEST.json.
#[derive(Debug, Clone)]
pub struct Library {
    pub manifest: String,
    pub name: String,
    pub version: String,
    pub license: String,
    /// Where the build took it from.
    pub source: String,
    /// The npm integrity of its archive (`sha512-<base64>`), or empty.
    pub integrity: String,
}

/// What a MANIFEST.json says and whether its NOTICES file matches.
#[derive(Debug, Default)]
pub struct Manifest {
    pub file: String,
    pub libraries: Vec<Library>,
    /// The NOTICES file's problem, when it has one.
    pub notices_problem: Option<String>,
}

/// Every MANIFEST.json under runtime/components with a `libraries` list (node_modules left out).
pub fn npm_manifests(root: &Path) -> Vec<Manifest> {
    component_files(root, "MANIFEST.json")
        .iter()
        .filter_map(|f| read_manifest(root, f))
        .collect()
}

/// The files named `name` under runtime/components, sorted (node_modules left out).
pub fn component_files(root: &Path, name: &str) -> Vec<PathBuf> {
    let mut files = Vec::new();
    find_files(&root.join("runtime/components"), name, 0, &mut files);
    files.sort();
    files
}

fn find_files(dir: &Path, wanted: &str, depth: usize, files: &mut Vec<PathBuf>) {
    if depth > 9 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if path.is_dir() {
            if name != "node_modules" && name != ".git" && name != "target" {
                find_files(&path, wanted, depth + 1, files);
            }
        } else if name == wanted {
            files.push(path);
        }
    }
}

fn read_manifest(root: &Path, file: &Path) -> Option<Manifest> {
    let text = std::fs::read_to_string(file).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    let libraries = value.get("libraries")?.as_array()?;
    let rel = file.strip_prefix(root).unwrap_or(file).to_string_lossy().into_owned();
    let text_of = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    let libs = libraries
        .iter()
        .filter(|l| text_of(l, "id") != "license-texts")
        .map(|l| Library {
            manifest: rel.clone(),
            name: if text_of(l, "npm").is_empty() {
                text_of(l, "name")
            } else {
                text_of(l, "npm")
            },
            version: text_of(l, "version"),
            license: text_of(l, "license"),
            source: text_of(l, "source"),
            integrity: text_of(l, "tarballIntegrity"),
        })
        .collect();
    let notices_problem = value.get("notices").and_then(|n| {
        let path = n.get("path").and_then(Value::as_str)?;
        let want = n.get("sha256").and_then(Value::as_str).unwrap_or_default();
        let notices = file.parent()?.join(path);
        match std::fs::read(&notices) {
            Err(_) => Some(format!("{path} is missing")),
            Ok(bytes) => {
                let have: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
                (have != want).then(|| format!("{path} does not match its sha256 in the manifest: ./moq verify-js"))
            }
        }
    });
    Some(Manifest {
        file: rel,
        libraries: libs,
        notices_problem,
    })
}

/// Packages counted by license expression, most first.
pub fn by_license(packages: &[Package]) -> Vec<(String, usize, Class)> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for p in packages {
        *counts.entry(p.license_text()).or_default() += 1;
    }
    let mut list: Vec<(String, usize, Class)> = counts.into_iter().map(|(l, n)| (l.clone(), n, classify(&l))).collect();
    list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    list
}

#[cfg(test)]
#[path = "licenses_tests.rs"]
mod tests;
