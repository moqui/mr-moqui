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

//! `./moq mirror-sets`: the generated lists of a component's `git-mirrors.xml` (`mr-git-mirrors.xsd`,
//! docs/interfaces/Git-Hosting.md), kept as its locks are. A set with a `generated` element holds one `repository` for
//! each git repository its locked packages come from; the other sets are written by hand and only checked here.
//!
//! What a package names as its repository comes from cargo (`cargo metadata --locked --offline`, else the crate's own
//! Cargo.toml in cargo's registry directory) or from the npm registry, as an npm lock does not have it. Each new
//! address is asked for its refs, for the address it is served at: a mirror's fetch follows no redirect. An entry whose
//! package is still locked is left as it is, so a correction by hand stays. One address or package that fails is named
//! and the others go on; a lock that does not read drops nothing.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use quick_xml::events::Event;
use regex::{NoExpand, Regex};
use serde_json::Value;

use crate::cmd;
use crate::report::{Report, Status};
use crate::sbom;
use crate::versions::{self, attr};

/// The set file, at the root of a component.
pub const FILE: &str = "git-mirrors.xml";

/// What a git client asks a repository's address first.
const REFS: &str = "/info/refs?service=git-upload-pack";

/// Requests at once, over all hosts, so at most this many to one of them.
const AT_ONCE: usize = 4;

/// The hosts whose addresses are `host/owner/name` with pages below it, and where a package's homepage is taken for its
/// repository when it names none.
const FORGES: [&str; 4] = ["github.com", "gitlab.com", "codeberg.org", "bitbucket.org"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// The generated lists written from the locks.
    Write,
    /// The generated lists compared with the locks, offline.
    Check,
    /// Every address of every set tried.
    CheckUrls,
}

pub struct Options {
    pub root: PathBuf,
    /// The components to do, by name; every one with a set file when empty.
    pub components: Vec<String>,
    pub mode: Mode,
}

/// A component's set file.
#[derive(Debug)]
struct SetFile {
    component: String,
    path: PathBuf,
    /// The top of the git repository the component is in, which the paths of a `generated` element are from.
    top: PathBuf,
    text: String,
    sets: Vec<MirrorSet>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct MirrorSet {
    name: String,
    generated: Option<Generated>,
    repositories: Vec<Repository>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Generated {
    source: Source,
    /// The packages with no repository.
    none: Vec<String>,
    at: Place,
}

/// The files a generated set comes from, from the top of the repository.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Source {
    /// The Cargo.toml files, each with a Cargo.lock beside it.
    Cargo(Vec<String>),
    /// The package-lock.json files.
    Npm(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Repository {
    url: String,
    /// The packages of its `for`; empty for one written by hand without it.
    packages: Vec<String>,
    at: Place,
}

/// Where an element is in the file's text.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Place {
    element: Range<usize>,
    /// Its whole line or lines, with the line end.
    lines: Range<usize>,
    /// Its line number, from 1.
    line: usize,
}

/// A third-party package of a lock.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Package {
    name: String,
    version: String,
    /// The repository the lock takes it from, when that is not a registry.
    git: Option<String>,
}

/// The packages of a generated set's locks.
#[derive(Debug, Default)]
struct Locked {
    packages: BTreeSet<Package>,
    /// The locks that did not read, each with its reason: what they hold is not known.
    unread: Vec<String>,
}

impl Locked {
    fn names(&self) -> BTreeSet<&str> {
        self.packages.iter().map(|p| p.name.as_str()).collect()
    }
}

/// What an address leads to.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Reached {
    /// The repository, served at this address.
    At(String),
    /// An answer that there is none.
    Gone(String),
    /// No answer, or one that says nothing about it.
    Failed(String),
}

/// Where packages say their source is, and what an address leads to: the registries and the git servers, or a test's.
trait Lookup: Sync {
    /// The addresses a registry's package names, the likeliest first, cleaned ([`clean_url`]).
    fn addresses(&self, package: &Package) -> Result<Vec<String>, String>;
    fn reach(&self, url: &str) -> Reached;
}

/// A generated set as its locks have it now.
#[derive(Debug, Default)]
struct Update {
    entries: Vec<Entry>,
    /// The packages with no repository, for the `none` attribute.
    none: Vec<String>,
    /// The packages of `none` whose address is not there, with what it answered.
    gone: Vec<String>,
    /// The packages and addresses that could not be looked up; they are tried again the next time.
    problems: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    /// The entry of the file it is, by index; None for a new one.
    existing: Option<usize>,
    url: String,
    packages: BTreeSet<String>,
}

/// How a generated set differs from its locks.
#[derive(Debug, Default, PartialEq, Eq)]
struct Stale {
    /// The locked packages in no entry and not in `none`.
    uncovered: Vec<String>,
    /// The entries whose packages are no longer locked, by address.
    unneeded: Vec<String>,
}

/// Runs the mode for the components' set files, printing what it did.
///
/// # Errors
///
/// A named component has no set file, a file does not read or write, a lookup failed, or a check found something; what
/// else could be done is done first.
pub fn run(opts: &Options) -> Result<(), String> {
    let (files, mut errors) = set_files(&opts.root, &opts.components);
    if files.is_empty() && errors.is_empty() {
        return Err(format!("no component has a {FILE}"));
    }
    match opts.mode {
        Mode::Write => {
            for file in &files {
                errors.extend(write_lists(&opts.root, file));
            }
        }
        Mode::Check => {
            for file in &files {
                for (set, locked, stale) in checks(file) {
                    let lines = stale_lines(&locked, &stale);
                    if lines.is_empty() {
                        println!("{} {}: as its locks have it", file.component, set.name);
                    } else {
                        errors.push(format!("{} {}:\n{lines}", file.component, set.name));
                    }
                }
            }
        }
        Mode::CheckUrls => errors.extend(check_urls(&files)),
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n").trim_end().to_string())
    }
}

/// The release audit's part: each generated set against its locks, a warning when they differ.
pub fn audit(root: &Path, report: &mut Report) -> String {
    const AREA: &str = "Mirror sets";
    let (files, errors) = set_files(root, &[]);
    let mut out = String::from(
        "The generated lists of each component's git-mirrors.xml against its locks, by package name \
         (./moq mirror-sets --check). `./moq mirror-sets` brings them up to date.\n",
    );
    for error in errors {
        report.check(AREA, FILE, Status::Warn, error);
    }
    for file in &files {
        for (set, locked, stale) in checks(file) {
            let name = format!("{} {}", file.component, set.name);
            let lines = stale_lines(&locked, &stale);
            if lines.is_empty() {
                let detail = format!("{} repositories", set.repositories.len());
                report.check(AREA, name, Status::Pass, detail);
                continue;
            }
            let detail = format!(
                "{} locked packages in no entry, {} entries no locked package needs, {} locks not read",
                stale.uncovered.len(),
                stale.unneeded.len(),
                locked.unread.len()
            );
            report.check(AREA, name.as_str(), Status::Warn, detail);
            let _ = write!(out, "\n### {name}\n\n{lines}");
        }
    }
    out
}

/// The set files of the named components, or of all, and what is wrong with those that do not read.
fn set_files(root: &Path, names: &[String]) -> (Vec<SetFile>, Vec<String>) {
    let (components, mut errors) = versions::components(root);
    for name in names {
        match components.iter().find(|c| &c.name == name) {
            None => errors.push(format!("no component {name} under runtime/components")),
            Some(c) if !c.dir.join(FILE).is_file() => errors.push(format!("{name} has no {FILE}")),
            Some(_) => {}
        }
    }
    let mut files = Vec::new();
    for component in components {
        let path = component.dir.join(FILE);
        if !path.is_file() || !(names.is_empty() || names.contains(&component.name)) {
            continue;
        }
        let read = std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|text| parse(&text).map(|sets| (text, sets)));
        match read {
            Ok((text, sets)) => files.push(SetFile {
                component: component.name,
                top: repository_top(&component.dir).unwrap_or(root).to_path_buf(),
                path,
                text,
                sets,
            }),
            Err(e) => errors.push(format!("{}: {e}", path.display())),
        }
    }
    (files, errors)
}

/// The top of the git repository a directory is in; None in a source release, which has no `.git`.
fn repository_top(dir: &Path) -> Option<&Path> {
    dir.ancestors().find(|d| d.join(".git").exists())
}

/// The sets of a set file's text.
///
/// # Errors
///
/// It is not XML, its root is another, a needed attribute is missing, or an element of a generated set is not on a line
/// of its own, which the lists are written by.
fn parse(text: &str) -> Result<Vec<MirrorSet>, String> {
    let mut reader = quick_xml::Reader::from_str(text);
    let mut sets: Vec<MirrorSet> = Vec::new();
    let mut depth = 0;
    loop {
        let start = usize::try_from(reader.buffer_position()).unwrap_or(usize::MAX);
        let event = reader.read_event().map_err(|e| format!("not readable XML: {e}"))?;
        let end = usize::try_from(reader.buffer_position()).unwrap_or(usize::MAX);
        let (tag, name, closed) = match &event {
            Event::Start(e) => (e.to_string(), e.local_name().as_ref().to_string(), false),
            Event::Empty(e) => (e.to_string(), e.local_name().as_ref().to_string(), true),
            Event::End(_) => {
                depth -= 1;
                continue;
            }
            Event::Eof => break,
            _ => continue,
        };
        let at = place(text, start..end);
        let line = at.line;
        let needed = |key: &str| {
            attr(&tag, key)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| format!("line {line}: {name} has no {key}"))
        };
        match name.as_str() {
            "git-mirrors" if depth == 0 => {}
            _ if depth == 0 => return Err(format!("the root element is {name}, not git-mirrors")),
            "mirror-set" => sets.push(MirrorSet {
                name: needed("name")?,
                ..MirrorSet::default()
            }),
            "generated" => {
                let source = match needed("from")?.as_str() {
                    "cargo" => Source::Cargo(list(&needed("manifests")?)),
                    "npm" => Source::Npm(list(&needed("locks")?)),
                    other => return Err(format!("line {line}: from=\"{other}\" is neither cargo nor npm")),
                };
                let set = sets.last_mut().ok_or("a generated element outside a mirror-set")?;
                set.generated = Some(Generated {
                    source,
                    none: list(&attr(&tag, "none").unwrap_or_default()),
                    at,
                });
            }
            "repository" => {
                let set = sets.last_mut().ok_or("a repository outside a mirror-set")?;
                let before = set.repositories.last().map(|r| r.at.lines.end);
                let before = before.or(set.generated.as_ref().map(|g| g.at.lines.end)).unwrap_or(0);
                let alone = closed && at.lines.start >= before && at.is_alone(text);
                if set.generated.is_some() && !alone {
                    return Err(format!(
                        "line {line}: a repository of a generated set is one closed element on a line of its own"
                    ));
                }
                set.repositories.push(Repository {
                    url: needed("url")?,
                    packages: list(&attr(&tag, "for").unwrap_or_default()),
                    at,
                });
            }
            _ => return Err(format!("line {line}: no element {name} in {FILE}")),
        }
        if !closed {
            depth += 1;
        }
    }
    Ok(sets)
}

impl Place {
    /// Whether nothing but a comment after it shares the element's lines.
    fn is_alone(&self, text: &str) -> bool {
        let before = text[self.lines.start..self.element.start].trim();
        let after = text[self.element.end..self.lines.end].trim();
        before.is_empty()
            && (after.is_empty() || (after.starts_with("<!--") && after.find("-->") == Some(after.len() - 3)))
    }
}

fn place(text: &str, element: Range<usize>) -> Place {
    let start = text[..element.start].rfind('\n').map_or(0, |i| i + 1);
    let end = text[element.end..]
        .find('\n')
        .map_or(text.len(), |i| element.end + i + 1);
    Place {
        line: text[..element.start].matches('\n').count() + 1,
        element,
        lines: start..end,
    }
}

/// The values of a comma-separated attribute.
fn list(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
        .collect()
}

/// The https address of the repository a package names, without the pages below it (`/tree/main/crates/x`), a `.git`, a
/// query or a fragment; npm's `github:owner/name` and `owner/name`, and ssh and git addresses, as https. None for what
/// names no repository.
fn clean_url(raw: &str) -> Option<String> {
    let raw = raw.trim().trim_start_matches("git+");
    let rest = match raw.split_once("://") {
        Some(("https" | "http" | "git" | "ssh", rest)) => rest.to_string(),
        Some(_) => return None,
        None => match raw.split_once(':') {
            Some(("github", path)) => format!("github.com/{path}"),
            Some(("gitlab", path)) => format!("gitlab.com/{path}"),
            Some(("bitbucket", path)) => format!("bitbucket.org/{path}"),
            // git@host:owner/name
            Some((host, path)) if host.contains('@') => format!("{host}/{path}"),
            Some(_) => return None,
            None if raw.matches('/').count() == 1 => format!("github.com/{raw}"),
            None => return None,
        },
    };
    let rest = rest.split(['?', '#']).next().unwrap_or_default();
    let (host, path) = rest.split_once('/')?;
    let host = host.rsplit('@').next().unwrap_or(host).to_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    let mut parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    if host != "gitlab.com" && FORGES.contains(&host) {
        // owner/name, whatever follows
        parts.truncate(2);
    }
    let below = parts.iter().enumerate().position(|(i, part)| match *part {
        "-" | "+" => i >= 1,
        "tree" | "blob" => i >= 2,
        // Gitea and Forgejo: src/branch/main
        "src" => i >= 2 && matches!(parts.get(i + 1), Some(&("branch" | "tag" | "commit"))),
        _ => false,
    });
    parts.truncate(below.unwrap_or(parts.len()));
    let path = parts.join("/");
    let path = path.strip_suffix(".git").unwrap_or(&path);
    let plain = |c: char| c.is_ascii_alphanumeric() || "-._~/+:".contains(c);
    let owned = !FORGES.contains(&host) || path.contains('/');
    (!path.is_empty() && owned && host.contains('.') && format!("{host}{path}").chars().all(plain))
        .then(|| format!("https://{host}/{path}"))
}

/// What two addresses of one repository have in common: neither case, scheme nor `.git` tells them apart.
fn key(url: &str) -> String {
    let url = url.split_once("://").map_or(url, |(_, rest)| rest);
    let url = url.trim_end_matches('/');
    url.strip_suffix(".git").unwrap_or(url).to_lowercase()
}

/// The addresses a package names: its repository, then its homepage where that is one on a forge.
fn named(repository: Option<&str>, homepage: Option<&str>) -> Vec<String> {
    let mut found: Vec<String> = repository.and_then(clean_url).into_iter().collect();
    let homepage = homepage.and_then(clean_url).filter(|url| {
        let host = key(url);
        FORGES.contains(&host.split('/').next().unwrap_or_default())
    });
    found.extend(homepage.filter(|url| !found.iter().any(|f| key(f) == key(url))));
    found
}

/// The packages of a generated set's locks.
fn locked(source: &Source, top: &Path) -> Locked {
    let mut found = Locked::default();
    let mut own = BTreeSet::new();
    let files = match source {
        Source::Cargo(files) | Source::Npm(files) => files,
    };
    for file in files {
        let read = match source {
            Source::Cargo(_) => cargo_locked(&top.join(file), &mut own),
            Source::Npm(_) => read(&top.join(file)).and_then(|text| npm_locked(&text)),
        };
        match read {
            Ok(packages) => found.packages.extend(packages),
            Err(e) => found.unread.push(format!("{file}: {e}")),
        }
    }
    // a crate of this repository that another manifest takes from its git (the GPL helper's protocol crates)
    found.packages.retain(|p| !own.contains(&p.name));
    found
}

fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// The third-party crates of the Cargo.lock beside a manifest: those with a source, and those the manifest patches with
/// a changed copy in its `patches/<name>`. The repository's own are added to `own`.
fn cargo_locked(manifest: &Path, own: &mut BTreeSet<String>) -> Result<Vec<Package>, String> {
    let manifest_text = read(manifest)?;
    let lock = sbom::locked(&read(&manifest.with_file_name("Cargo.lock"))?);
    // the desktop app's lock, which is not committed, starts as a copy of the workspace's
    if let Some(name) = package_field(&manifest_text, "name") {
        if !lock.iter().any(|l| l.name == name) {
            return Err(format!("its Cargo.lock is another's: it has no {name}"));
        }
    }
    let mut packages = Vec::new();
    for entry in lock {
        let git = entry.source.as_deref().and_then(|s| s.strip_prefix("git+"));
        if entry.source.is_none() && !patch(manifest, &entry.name).is_file() {
            own.insert(entry.name);
            continue;
        }
        packages.push(Package {
            git: git.map(str::to_string),
            name: entry.name,
            version: entry.version,
        });
    }
    Ok(packages)
}

/// The manifest of the changed copy of a crate that a manifest patches it with.
fn patch(manifest: &Path, name: &str) -> PathBuf {
    manifest.with_file_name("patches").join(name).join("Cargo.toml")
}

/// The packages of a package-lock.json's text, without the projects of its workspace.
fn npm_locked(text: &str) -> Result<Vec<Package>, String> {
    let lock: Value = serde_json::from_str(text).map_err(|e| format!("not JSON: {e}"))?;
    let packages = lock.get("packages").and_then(Value::as_object).ok_or("no packages")?;
    let mut found = Vec::new();
    for (path, package) in packages {
        let text = |key: &str| package.get(key).and_then(Value::as_str);
        let Some((_, installed_as)) = path.rsplit_once("node_modules/") else {
            continue;
        };
        if package.get("link").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        found.push(Package {
            name: text("name").unwrap_or(installed_as).to_string(),
            version: text("version").unwrap_or_default().to_string(),
            git: text("resolved").filter(|r| r.starts_with("git")).map(str::to_string),
        });
    }
    Ok(found)
}

/// A string of a Cargo.toml's `[package]`.
fn package_field(text: &str, field: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .skip_while(|line| *line != "[package]")
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .find_map(|line| {
            let value = line.strip_prefix(field)?.trim_start().strip_prefix('=')?;
            Some(value.trim().strip_prefix('"')?.split('"').next()?.to_string())
        })
}

/// The set as its locks have it: its entries whose packages are still locked, with an address looked up for each
/// package that none of them covers.
fn update(set: &MirrorSet, generated: &Generated, locked: &Locked, look: &dyn Lookup) -> Update {
    let names = locked.names();
    let known = locked.unread.is_empty();
    let mut entries: Vec<Entry> = Vec::new();
    for (i, repository) in set.repositories.iter().enumerate() {
        let still = |p: &&String| !known || names.contains(p.as_str());
        entries.push(Entry {
            existing: Some(i),
            url: repository.url.clone(),
            packages: repository.packages.iter().filter(still).cloned().collect(),
        });
    }

    // A package from a git repository is covered by that repository's entry only: the lock says where it is from, so
    // one moved to a fork since does not stay with the original.
    let covered = |package: &Package| {
        let mut of_package = entries.iter().filter(|e| e.packages.contains(&package.name));
        match package.git.as_deref().and_then(clean_url) {
            Some(git) => of_package.any(|e| key(&e.url) == key(&git)),
            None => of_package.next().is_some(),
        }
    };
    let wanted: Vec<&Package> = locked.packages.iter().filter(|p| !covered(p)).collect();
    let addresses = in_parallel(&wanted, |package| match &package.git {
        Some(git) => Ok(clean_url(git).into_iter().collect()),
        None => look.addresses(package),
    });

    // each new address once
    let mut reached: BTreeMap<String, Reached> = entries
        .iter()
        .map(|e| (key(&e.url), Reached::At(e.url.clone())))
        .collect();
    let mut new: BTreeMap<String, String> = BTreeMap::new();
    for url in addresses.iter().flatten().flatten() {
        if !reached.contains_key(&key(url)) {
            new.entry(key(url)).or_insert_with(|| url.clone());
        }
    }
    let new: Vec<(String, String)> = new.into_iter().collect();
    let answers = in_parallel(&new, |(_, url)| look.reach(url));
    reached.extend(new.iter().map(|(key, _)| key.clone()).zip(answers));

    let mut update = Update::default();
    let mut placed: BTreeSet<&str> = BTreeSet::new();
    let mut failed: BTreeMap<&str, String> = BTreeMap::new();
    let mut nowhere: BTreeMap<&str, Option<String>> = BTreeMap::new();
    for (package, addresses) in wanted.iter().zip(&addresses) {
        let name = package.name.as_str();
        let addresses = match addresses {
            Ok(addresses) => addresses,
            Err(e) => {
                failed.insert(name, format!("{name} {}: {e}", package.version));
                continue;
            }
        };
        let mut gone = None;
        let mut at = None;
        for url in addresses {
            match reached.get(&key(url)) {
                Some(Reached::At(served)) => {
                    at = Some(served);
                    break;
                }
                Some(Reached::Gone(why)) => gone = gone.or(Some(format!("{name}: {url} {why}"))),
                Some(Reached::Failed(why)) => {
                    failed.insert(name, format!("{name}: {url} {why}"));
                }
                None => {}
            }
        }
        let Some(served) = at else {
            nowhere.entry(name).or_insert(gone);
            continue;
        };
        placed.insert(name);
        if package.git.is_some() {
            for entry in entries.iter_mut().filter(|e| key(&e.url) != key(served)) {
                entry.packages.remove(name);
            }
        }
        match entries.iter_mut().find(|e| key(&e.url) == key(served)) {
            Some(entry) => {
                entry.packages.insert(name.to_string());
            }
            None => entries.push(Entry {
                existing: None,
                url: served.clone(),
                packages: BTreeSet::from([name.to_string()]),
            }),
        }
    }

    // a hand-written entry without for stays; the others need a package
    let by_hand = |e: &Entry| e.existing.is_some_and(|i| set.repositories[i].packages.is_empty());
    entries.retain(|e| !e.packages.is_empty() || by_hand(e));
    entries.sort_by_key(|e| key(&e.url));
    let kept_none = |name: &str| generated.none.iter().any(|n| n == name);
    let mut none: BTreeSet<String> = BTreeSet::new();
    for (name, gone) in nowhere {
        if placed.contains(name) || (failed.contains_key(name) && !kept_none(name)) {
            continue;
        }
        none.insert(name.to_string());
        update.gone.extend(gone);
    }
    for (name, problem) in failed {
        if !placed.contains(name) {
            if kept_none(name) {
                none.insert(name.to_string());
            }
            update.problems.push(problem);
        }
    }
    if !known {
        none.extend(generated.none.iter().filter(|n| !placed.contains(n.as_str())).cloned());
    }
    update.none = none.into_iter().collect();
    update.entries = entries;
    update
}

/// The text with the lines of one generated set as `update` has them. An entry of the file keeps its line, but for its
/// `for`; a new one goes before the first that sorts after it.
fn rewrite(text: &str, set: &MirrorSet, generated: &Generated, update: &Update) -> String {
    let start = generated.at.lines.start;
    let indent: String = text[start..].chars().take_while(|c| *c == ' ' || *c == '\t').collect();
    let mut new = update.entries.iter().filter(|e| e.existing.is_none()).peekable();
    let mut out = text[..start].to_string();
    let with = |place: &Place, attribute: &str, value: &str| {
        format!(
            "{}{}{}",
            &text[place.lines.start..place.element.start],
            set_attribute(&text[place.element.clone()], attribute, value),
            &text[place.element.end..place.lines.end]
        )
    };
    let line = |e: &Entry| {
        let packages: Vec<&str> = e.packages.iter().map(String::as_str).collect();
        format!(
            "{indent}<repository url=\"{}\" for=\"{}\"/>\n",
            e.url,
            packages.join(",")
        )
    };
    out.push_str(&with(&generated.at, "none", &update.none.join(",")));
    let mut from = generated.at.lines.end;
    for (i, repository) in set.repositories.iter().enumerate() {
        while let Some(entry) = new.next_if(|e| key(&e.url) < key(&repository.url)) {
            out.push_str(&line(entry));
        }
        out.push_str(&text[from..repository.at.lines.start]);
        from = repository.at.lines.end;
        let Some(entry) = update.entries.iter().find(|e| e.existing == Some(i)) else {
            continue;
        };
        if entry.packages == repository.packages.iter().cloned().collect() {
            out.push_str(&text[repository.at.lines.clone()]);
        } else {
            let packages: Vec<&str> = entry.packages.iter().map(String::as_str).collect();
            out.push_str(&with(&repository.at, "for", &packages.join(",")));
        }
    }
    for entry in new {
        out.push_str(&line(entry));
    }
    out.push_str(&text[from..]);
    out
}

/// A closed element's text with an attribute set, or taken out for an empty value.
fn set_attribute(element: &str, name: &str, value: &str) -> String {
    let there = Regex::new(&format!(r#"\s+{name}\s*=\s*"[^"]*""#)).expect("attribute pattern");
    let new = if value.is_empty() {
        String::new()
    } else {
        format!(" {name}=\"{value}\"")
    };
    if there.is_match(element) {
        return there.replace(element, NoExpand(&new)).into_owned();
    }
    let end = element.rfind("/>").unwrap_or(element.len());
    format!("{}{new}{}", element[..end].trim_end(), &element[end..])
}

/// Writes the generated lists of a file and prints what changed; the failures.
fn write_lists(root: &Path, file: &SetFile) -> Vec<String> {
    let mut errors = Vec::new();
    let mut updates = Vec::new();
    for set in &file.sets {
        let Some(generated) = &set.generated else { continue };
        let locked = locked(&generated.source, &file.top);
        let look = Online::new(root, &file.top, &generated.source);
        let update = update(set, generated, &locked, &look);
        let added = update.entries.iter().filter(|e| e.existing.is_none()).count();
        let kept = update.entries.len() - added;
        println!(
            "{} {}: {} repositories for {} locked packages ({added} added, {} dropped)",
            file.component,
            set.name,
            update.entries.len(),
            locked.names().len(),
            set.repositories.len() - kept,
        );
        if !update.none.is_empty() {
            println!("  no repository: {}", update.none.join(", "));
        }
        for gone in &update.gone {
            println!("  {gone}");
        }
        let place = format!("{} {}", file.component, set.name);
        errors.extend(
            locked
                .unread
                .iter()
                .map(|e| format!("{place}: not read, so nothing is dropped: {e}")),
        );
        errors.extend(update.problems.iter().map(|e| format!("{place}: {e}")));
        updates.push((set, generated, update));
    }
    let mut text = file.text.clone();
    // from the last set, so the places of the ones before it stay
    for (set, generated, update) in updates.iter().rev() {
        text = rewrite(&text, set, generated, update);
    }
    if text == file.text {
        println!("{} is as the locks have it.", file.path.display());
    } else if let Err(e) = std::fs::write(&file.path, text) {
        errors.push(format!("{}: {e}", file.path.display()));
    } else {
        println!("Wrote {}", file.path.display());
    }
    errors
}

/// Each generated set of a file with its locks and how it differs from them.
fn checks(file: &SetFile) -> Vec<(&MirrorSet, Locked, Stale)> {
    let mut found = Vec::new();
    for set in &file.sets {
        let Some(generated) = &set.generated else { continue };
        let locked = locked(&generated.source, &file.top);
        let stale = stale(set, generated, &locked);
        found.push((set, locked, stale));
    }
    found
}

/// How a set differs from its locks, by package name. No entry is called unneeded while a lock is unread.
fn stale(set: &MirrorSet, generated: &Generated, locked: &Locked) -> Stale {
    let names = locked.names();
    let listed: BTreeSet<&String> = set
        .repositories
        .iter()
        .flat_map(|r| &r.packages)
        .chain(&generated.none)
        .collect();
    let unneeded = |r: &&Repository| !r.packages.is_empty() && !r.packages.iter().any(|p| names.contains(p.as_str()));
    let mut stale = Stale {
        uncovered: names
            .iter()
            .map(|n| n.to_string())
            .filter(|n| !listed.contains(n))
            .collect(),
        unneeded: Vec::new(),
    };
    if locked.unread.is_empty() {
        stale.unneeded = set
            .repositories
            .iter()
            .filter(unneeded)
            .map(|r| r.url.clone())
            .collect();
    }
    stale
}

/// What a check found, as lines of a list; empty when the set is as its locks have it.
fn stale_lines(locked: &Locked, stale: &Stale) -> String {
    let mut out = String::new();
    for unread in &locked.unread {
        let _ = writeln!(out, "- not checked: {unread}");
    }
    if !stale.uncovered.is_empty() {
        let _ = writeln!(out, "- locked packages in no entry: {}", stale.uncovered.join(", "));
    }
    if !stale.unneeded.is_empty() {
        let _ = writeln!(out, "- entries no locked package needs: {}", stale.unneeded.join(", "));
    }
    out
}

/// Tries every address of the files' sets, each once; those that fail or redirect.
fn check_urls(files: &[SetFile]) -> Vec<String> {
    let mut urls: BTreeMap<&str, String> = BTreeMap::new();
    for file in files {
        for set in &file.sets {
            for repository in &set.repositories {
                let place = format!("{} {} line {}", file.component, set.name, repository.at.line);
                urls.entry(&repository.url).or_insert(place);
            }
        }
    }
    let urls: Vec<(&str, String)> = urls.into_iter().collect();
    println!("Trying {} addresses, {AT_ONCE} at a time", urls.len());
    let answers = in_parallel(&urls, |(url, _)| reach(url));
    let mut problems = Vec::new();
    for ((url, place), answer) in urls.iter().zip(answers) {
        match answer {
            Reached::At(served) if served == *url => {}
            Reached::At(served) => problems.push(format!("{place}: {url} redirects to {served}")),
            Reached::Gone(why) | Reached::Failed(why) => problems.push(format!("{place}: {url} {why}")),
        }
    }
    println!("{} of {} are there", urls.len() - problems.len(), urls.len());
    problems
}

/// `f` of each item, [`AT_ONCE`] at a time, in the items' order.
fn in_parallel<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let work = || {
        let mut done = Vec::new();
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(i) else { return done };
            done.push((i, f(item)));
        }
    };
    let mut done: Vec<(usize, R)> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..AT_ONCE.min(items.len())).map(|_| scope.spawn(work)).collect();
        workers
            .into_iter()
            .flat_map(|w| w.join().expect("a lookup panicked"))
            .collect()
    });
    done.sort_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, result)| result).collect()
}

/// The lookups of a real run: cargo's metadata or the npm registry, and the git servers.
struct Online {
    /// What the crates of the manifests name, by name and version; None for an npm set.
    crates: Option<BTreeMap<(String, String), Vec<String>>>,
}

impl Online {
    fn new(root: &Path, top: &Path, source: &Source) -> Self {
        let Source::Cargo(manifests) = source else {
            return Self { crates: None };
        };
        let mut crates = BTreeMap::new();
        for manifest in manifests {
            let path = top.join(manifest);
            // One that does not resolve offline (the GPL helper's, which takes crates from mr-moqui's git) has its crates
            // read one by one from cargo's registry directory (addresses, below).
            crates.extend(metadata(root, &path).unwrap_or_default());
        }
        Self { crates: Some(crates) }
    }
}

impl Lookup for Online {
    fn addresses(&self, package: &Package) -> Result<Vec<String>, String> {
        let Some(crates) = &self.crates else {
            return npm_addresses(package);
        };
        match crates.get(&(package.name.clone(), package.version.clone())) {
            Some(addresses) => Ok(addresses.clone()),
            None => unpacked(package),
        }
    }

    fn reach(&self, url: &str) -> Reached {
        reach(url)
    }
}

/// What each crate of a manifest's lock names, by `cargo metadata`.
fn metadata(root: &Path, manifest: &Path) -> Result<BTreeMap<(String, String), Vec<String>>, String> {
    let manifest = manifest.to_string_lossy();
    let args = [
        "metadata",
        "--format-version",
        "1",
        "--locked",
        "--offline",
        "--all-features",
        "--manifest-path",
        &manifest,
    ];
    let out = cmd::run(root, "cargo", &args)?;
    if !out.ok {
        return Err(out.error_text());
    }
    let value: Value = serde_json::from_str(&out.stdout).map_err(|e| e.to_string())?;
    let packages = value.get("packages").and_then(Value::as_array).ok_or("no packages")?;
    let mut found = BTreeMap::new();
    for package in packages {
        let text = |key: &str| package.get(key).and_then(Value::as_str);
        let id = (
            text("name").unwrap_or_default().to_string(),
            text("version").unwrap_or_default().to_string(),
        );
        found.insert(id, named(text("repository"), text("homepage")));
    }
    Ok(found)
}

/// What a crate names in its Cargo.toml, as cargo unpacked it.
fn unpacked(package: &Package) -> Result<Vec<String>, String> {
    let home = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(std::env::home_dir()?.join(".cargo")))
        .ok_or("no CARGO_HOME")?;
    let sources = std::fs::read_dir(home.join("registry/src")).map_err(|e| format!("cargo's registry: {e}"))?;
    let directory = format!("{}-{}", package.name, package.version);
    let text = sources
        .flatten()
        .find_map(|source| std::fs::read_to_string(source.path().join(&directory).join("Cargo.toml")).ok())
        .ok_or("not among the crates cargo has here (cargo fetch, or a build of what locks it)")?;
    let field = |name: &str| package_field(&text, name);
    Ok(named(field("repository").as_deref(), field("homepage").as_deref()))
}

/// What a package names in the npm registry.
fn npm_addresses(package: &Package) -> Result<Vec<String>, String> {
    let name = package.name.replace('/', "%2f");
    let reply = get(&format!("https://registry.npmjs.org/{name}/{}", package.version))?;
    if reply.status != 200 {
        return Err(format!("the npm registry answers {}", reply.status));
    }
    let value: Value = serde_json::from_str(&reply.body).map_err(|e| format!("the npm registry's answer: {e}"))?;
    Ok(npm_named(&value))
}

/// [`named`] from a version's manifest in the npm registry, whose repository is an address or an object with one.
fn npm_named(manifest: &Value) -> Vec<String> {
    let repository = manifest.get("repository");
    let repository = repository.and_then(|r| r.as_str().or_else(|| r.get("url")?.as_str()));
    named(repository, manifest.get("homepage").and_then(Value::as_str))
}

/// What an address of a repository leads to, by asking for its refs as a git client does.
fn reach(url: &str) -> Reached {
    if !url.starts_with("https://") {
        return Reached::Failed("is not an https address".to_string());
    }
    match get(&format!("{url}{REFS}")) {
        Ok(reply) => reached(&reply),
        Err(e) => Reached::Failed(format!("does not answer: {e}")),
    }
}

fn reached(reply: &Reply) -> Reached {
    match reply.status {
        200 if reply
            .content_type
            .starts_with("application/x-git-upload-pack-advertisement") =>
        {
            match reply.address.strip_suffix(REFS) {
                Some(served) => Reached::At(served.to_string()),
                None => Reached::Failed(format!("redirects to {}", reply.address)),
            }
        }
        200 => Reached::Gone("answers with a page, not a git repository".to_string()),
        // GitHub asks for a sign-in where there is no public repository
        401 | 404 | 410 | 451 => Reached::Gone(format!("is not there (it answers {})", reply.status)),
        other => Reached::Failed(format!("answers {other}")),
    }
}

/// The answer to a request, after its redirects.
#[derive(Debug, Clone, Default)]
struct Reply {
    status: u16,
    content_type: String,
    address: String,
    body: String,
}

/// GET by curl, as moq's own downloads are, tried again after a wait when the server is busy or the connection breaks.
fn get(url: &str) -> Result<Reply, String> {
    // The answer's last line. The agent begins as a git client's does: GNOME's GitLab turns others away.
    const WRITE_OUT: &str = "\n%{http_code} %{url_effective} %{content_type}";
    let args = [
        "-sSL",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--max-redirs",
        "5",
        "--max-time",
        "60",
        "--user-agent",
        "git/moqui-release",
        "--header",
        "Git-Protocol: version=2",
        "--write-out",
        WRITE_OUT,
        "--url",
        url,
    ];
    let mut waits = [5, 20].into_iter();
    loop {
        let out = cmd::run(Path::new("."), "curl", &args)?;
        let result = if out.ok {
            reply(&out.stdout)
        } else {
            Err(out.error_text())
        };
        let again = match &result {
            Ok(reply) => reply.status == 429 || reply.status >= 500,
            // 6: no such host; 60: its certificate
            Err(_) => !matches!(out.code, Some(6 | 60)),
        };
        match waits.next().filter(|_| again) {
            Some(seconds) => std::thread::sleep(Duration::from_secs(seconds)),
            None => return result,
        }
    }
}

/// curl's output: the body, then the line [`get`] asks for.
fn reply(output: &str) -> Result<Reply, String> {
    let (body, last) = output.rsplit_once('\n').ok_or("curl wrote nothing")?;
    let mut parts = last.splitn(3, ' ');
    let status = parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or("curl wrote no status")?;
    Ok(Reply {
        status,
        address: parts.next().unwrap_or_default().to_string(),
        content_type: parts.next().unwrap_or_default().to_string(),
        body: body.to_string(),
    })
}

#[cfg(test)]
#[path = "mirror_sets_tests.rs"]
mod tests;
