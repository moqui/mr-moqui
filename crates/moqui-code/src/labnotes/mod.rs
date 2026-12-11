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

//! Lab-notes search (plan 16 §5). The index worker reads approved roots and answers `lab_notes.search` with a JSON
//! array of root-relative file names. No body, title, snippet, score or ID leaves it.
//!
//! - [`Index::register`] opens a root under a trusted handle. It refuses a root inside a forbidden prefix (workspaces,
//!   seeds, profiles, home mounts).
//! - [`Index::refresh`] walks the root. It refuses links and other file systems, skips invalid names and names that
//!   trigger D77, and refreshes by content hash.
//! - [`Index::search`] takes a [`Grant`] that the gateway derives from the live grant. It filters by the current ACL
//!   before ranking, expands terms with a versioned [`Dictionary`] (no model), breaks ties by root and path, and
//!   checks the ACL generation again before reply.
//! - [`result_json`] is the one result serializer. [`SearchLog`] keeps run, user, root and count, never the query.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::egress::intake::Matcher;

/// The longest name a result holds (bytes).
pub const MAX_NAME: usize = 1024;
/// The largest reply (bytes of JSON).
pub const MAX_REPLY: usize = 24 * 1024;
/// The longest query (characters).
pub const MAX_QUERY: usize = 500;
/// The most results.
pub const MAX_LIMIT: usize = 20;

/// The index bounds (`labnotes.index` in plan 34 §1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    pub max_files: usize,
    pub max_note_bytes: u64,
    pub max_depth: usize,
}

impl Default for Bounds {
    fn default() -> Self {
        Self {
            max_files: 10_000,
            max_note_bytes: 1 << 20,
            max_depth: 16,
        }
    }
}

/// A versioned synonym and phrase dictionary: each term maps to one concept.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Dictionary {
    pub version: String,
    concepts: BTreeMap<String, String>,
}

impl Dictionary {
    /// `groups` lists the terms of each concept; the first term names it. A phrase is written with spaces.
    #[must_use]
    pub fn new(version: &str, groups: &[&[&str]]) -> Self {
        let mut concepts = BTreeMap::new();
        for group in groups {
            let Some(head) = group.first() else { continue };
            for term in *group {
                concepts.insert(term.to_lowercase(), head.to_lowercase());
            }
        }
        Self {
            version: version.to_owned(),
            concepts,
        }
    }

    /// The concepts of a text: words, two-word phrases from the dictionary, and plain words for the rest.
    fn concepts(&self, text: &str) -> Vec<String> {
        let words: Vec<String> = text
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(str::to_lowercase)
            .collect();
        let mut out = Vec::with_capacity(words.len());
        let mut i = 0;
        while i < words.len() {
            if let Some(next) = words.get(i + 1) {
                if let Some(c) = self.concepts.get(&format!("{} {next}", words[i])) {
                    out.push(c.clone());
                    i += 2;
                    continue;
                }
            }
            out.push(self.concepts.get(&words[i]).cloned().unwrap_or_else(|| stem(&words[i])));
            i += 1;
        }
        out
    }
}

/// A light plural stem, so "outages" finds "outage".
fn stem(word: &str) -> String {
    if word.len() > 4 && word.ends_with('s') && !word.ends_with("ss") {
        word[..word.len() - 1].to_owned()
    } else {
        word.to_owned()
    }
}

/// The live grant, derived by the gateway. The caller cannot set it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    pub run_id: String,
    pub user_id: String,
    /// The roots the grant permits, with the ACL generation the gateway read.
    pub roots: BTreeMap<String, u64>,
}

/// A search refusal. Each has a fixed text with no file data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchError {
    /// A query or limit out of range, or a root outside the grant.
    Invalid,
    /// The ACL changed between the grant and the reply.
    Revoked,
}

impl SearchError {
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Invalid => "LabSearchInvalid",
            Self::Revoked => "LabSearchRevoked",
        }
    }
}

/// Why a root or file is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RootError {
    /// The root is inside a workspace, seed, profile or home mount.
    Forbidden,
    /// The root is not a directory, or cannot be opened.
    Unreadable,
    /// No such root.
    Unknown,
}

/// What a refresh did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Refresh {
    pub indexed: usize,
    pub unchanged: usize,
    pub removed: usize,
    /// Links, other file systems, bad names, D77 names, oversize files, files over the count bound.
    pub skipped: usize,
}

#[derive(Debug, Clone)]
struct Root {
    path: PathBuf,
    dev: u64,
    readers: BTreeSet<String>,
    acl_generation: u64,
}

#[derive(Debug, Clone)]
struct Doc {
    blob_hash: String,
    mtime: i64,
    generation: u64,
    terms: BTreeMap<String, u32>,
    length: u32,
}

/// One search log row. It holds no query and no names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchLog {
    pub run_id: String,
    pub user_id: String,
    pub root_id: Option<String>,
    pub count: usize,
}

/// The index worker state.
#[derive(Debug)]
pub struct Index {
    dictionary: Dictionary,
    matcher: Matcher,
    bounds: Bounds,
    forbidden: Vec<PathBuf>,
    roots: BTreeMap<String, Root>,
    docs: BTreeMap<(String, String), Doc>,
    generation: u64,
    log: Vec<SearchLog>,
}

impl Index {
    /// `forbidden` lists the workspace, seed, profile and home mount prefixes. `matcher` holds the D77 values.
    #[must_use]
    pub fn new(dictionary: Dictionary, matcher: Matcher, bounds: Bounds, forbidden: Vec<PathBuf>) -> Self {
        Self {
            dictionary,
            matcher,
            bounds,
            forbidden,
            roots: BTreeMap::new(),
            docs: BTreeMap::new(),
            generation: 0,
            log: Vec::new(),
        }
    }

    /// Register an approved root with its readers.
    ///
    /// # Errors
    ///
    /// The root is forbidden or unreadable.
    pub fn register(&mut self, root_id: &str, path: &Path, readers: &[&str]) -> Result<(), RootError> {
        let path = path.canonicalize().map_err(|_| RootError::Unreadable)?;
        if self.forbidden.iter().any(|f| {
            let f = f.canonicalize().unwrap_or_else(|_| f.clone());
            path.starts_with(&f) || f.starts_with(&path)
        }) {
            return Err(RootError::Forbidden);
        }
        let meta = fs::metadata(&path).map_err(|_| RootError::Unreadable)?;
        if !meta.is_dir() {
            return Err(RootError::Unreadable);
        }
        self.roots.insert(
            root_id.to_owned(),
            Root {
                path,
                dev: file_dev(&meta),
                readers: readers.iter().map(|r| (*r).to_owned()).collect(),
                acl_generation: 1,
            },
        );
        Ok(())
    }

    /// Change the readers of a root. The ACL generation moves on, so a grant read before it is stale.
    ///
    /// # Errors
    ///
    /// An unknown root.
    pub fn set_readers(&mut self, root_id: &str, readers: &[&str]) -> Result<u64, RootError> {
        let root = self.roots.get_mut(root_id).ok_or(RootError::Unknown)?;
        root.readers = readers.iter().map(|r| (*r).to_owned()).collect();
        root.acl_generation += 1;
        Ok(root.acl_generation)
    }

    /// The current ACL generation of a root, for the gateway to put in a grant.
    #[must_use]
    pub fn acl_generation(&self, root_id: &str) -> Option<u64> {
        self.roots.get(root_id).map(|r| r.acl_generation)
    }

    /// Revoke a root: drop it and its documents.
    pub fn revoke(&mut self, root_id: &str) -> usize {
        self.roots.remove(root_id);
        let before = self.docs.len();
        self.docs.retain(|(root, _), _| root != root_id);
        before - self.docs.len()
    }

    /// Walk a root and refresh its documents by content hash.
    ///
    /// # Errors
    ///
    /// An unknown root.
    pub fn refresh(&mut self, root_id: &str) -> Result<Refresh, RootError> {
        let root = self.roots.get(root_id).ok_or(RootError::Unknown)?.clone();
        let mut report = Refresh::default();
        let mut found = Vec::new();
        self.walk(&root, &root.path, 0, &mut found, &mut report);
        self.generation += 1;
        let mut seen = BTreeSet::new();
        for (name, path) in found {
            if seen.len() >= self.bounds.max_files {
                report.skipped += 1;
                continue;
            }
            let Some((body, mtime)) = read_note(&path, root.dev, self.bounds.max_note_bytes) else {
                report.skipped += 1;
                continue;
            };
            seen.insert(name.clone());
            let blob_hash = moqui_lib::codec::hex_encode(&Sha256::digest(&body));
            let key = (root_id.to_owned(), name);
            if self.docs.get(&key).is_some_and(|d| d.blob_hash == blob_hash) {
                report.unchanged += 1;
                continue;
            }
            let text = String::from_utf8_lossy(&body);
            let concepts = self.dictionary.concepts(&text);
            let mut terms = BTreeMap::new();
            for c in &concepts {
                *terms.entry(c.clone()).or_insert(0_u32) += 1;
            }
            self.docs.insert(
                key,
                Doc {
                    blob_hash,
                    mtime,
                    generation: self.generation,
                    terms,
                    length: u32::try_from(concepts.len()).unwrap_or(u32::MAX),
                },
            );
            report.indexed += 1;
        }
        let before = self.docs.len();
        self.docs
            .retain(|(root, name), _| root != root_id || seen.contains(name));
        report.removed = before - self.docs.len();
        Ok(report)
    }

    fn walk(&self, root: &Root, dir: &Path, depth: usize, out: &mut Vec<(String, PathBuf)>, report: &mut Refresh) {
        if depth > self.bounds.max_depth {
            report.skipped += 1;
            return;
        }
        let Ok(entries) = fs::read_dir(dir) else { return };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(fs::DirEntry::file_name);
        for entry in entries {
            let path = entry.path();
            // symlink_metadata does not follow a link
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() || file_dev(&meta) != root.dev {
                report.skipped += 1;
                continue;
            }
            if entry.file_name().to_str().is_some_and(|n| n.starts_with('.')) {
                continue;
            }
            if meta.is_dir() {
                self.walk(root, &path, depth + 1, out, report);
                continue;
            }
            if !meta.is_file() || path.extension().and_then(|e| e.to_str()) != Some("md") {
                continue;
            }
            match self.name_of(&root.path, &path) {
                Some(name) => out.push((name, path)),
                None => report.skipped += 1,
            }
        }
    }

    /// The root-relative name, normalized, or `None` when it is invalid or triggers D77.
    fn name_of(&self, root: &Path, path: &Path) -> Option<String> {
        let rel = path.strip_prefix(root).ok()?;
        let mut parts = Vec::new();
        for c in rel.components() {
            let Component::Normal(part) = c else { return None };
            let part = part.to_str()?;
            if part.chars().any(char::is_control) {
                return None;
            }
            parts.push(part);
        }
        let name = parts.join("/");
        if name.is_empty() || name.len() > MAX_NAME || !self.matcher.hits(name.as_bytes()).is_empty() {
            return None;
        }
        Some(name)
    }

    /// `lab_notes.search`: root-relative names in rank order.
    ///
    /// # Errors
    ///
    /// An invalid query or limit, a root outside the grant, or an ACL change before reply.
    pub fn search(
        &mut self,
        grant: &Grant,
        query: &str,
        limit: usize,
        root: Option<&str>,
    ) -> Result<Vec<String>, SearchError> {
        let chars = query.chars().count();
        if chars == 0 || chars > MAX_QUERY || limit == 0 || limit > MAX_LIMIT {
            return Err(SearchError::Invalid);
        }
        if root.is_some_and(|r| !grant.roots.contains_key(r)) {
            return Err(SearchError::Invalid);
        }
        let readable: BTreeSet<&str> = grant
            .roots
            .keys()
            .filter(|r| root.is_none_or(|only| only == r.as_str()))
            .filter(|r| {
                self.roots
                    .get(r.as_str())
                    .is_some_and(|live| live.readers.contains(&grant.user_id))
            })
            .map(String::as_str)
            .collect();
        let wanted: BTreeSet<String> = self.dictionary.concepts(query).into_iter().collect();
        let total = self.docs.len().max(1);
        // filter by ACL first, then rank
        let mut scored: Vec<(i64, &str, &str)> = self
            .docs
            .iter()
            .filter(|((r, _), _)| readable.contains(r.as_str()))
            .filter_map(|((r, name), doc)| {
                let score: f64 = wanted
                    .iter()
                    .filter_map(|c| doc.terms.get(c).map(|tf| (c, *tf)))
                    .map(|(c, tf)| {
                        let df = self.docs.values().filter(|d| d.terms.contains_key(c)).count();
                        let idf = (1.0 + total as f64 / df as f64).ln();
                        let tf = f64::from(tf);
                        idf * tf * 2.2 / (tf + 1.2 * (0.25 + 0.75 * f64::from(doc.length.max(1)) / 200.0))
                    })
                    .sum();
                #[allow(clippy::cast_possible_truncation)]
                (score > 0.0).then(|| (-(score * 1e6) as i64, r.as_str(), name.as_str()))
            })
            .collect();
        scored.sort_unstable();
        let mut names: Vec<String> = scored.into_iter().take(limit).map(|(_, _, n)| n.to_owned()).collect();
        // check the ACL generation again before reply
        for (r, generation) in &grant.roots {
            if self.roots.get(r).map(|live| live.acl_generation) != Some(*generation) {
                return Err(SearchError::Revoked);
            }
        }
        while result_json(&names).len() > MAX_REPLY {
            names.pop();
        }
        self.log.push(SearchLog {
            run_id: grant.run_id.clone(),
            user_id: grant.user_id.clone(),
            root_id: root.map(str::to_owned),
            count: names.len(),
        });
        Ok(names)
    }

    /// The search log rows.
    #[must_use]
    pub fn log(&self) -> &[SearchLog] {
        &self.log
    }

    /// The indexed identity of a file: hash, mtime and generation.
    #[must_use]
    pub fn identity(&self, root_id: &str, name: &str) -> Option<(String, i64, u64)> {
        self.docs
            .get(&(root_id.to_owned(), name.to_owned()))
            .map(|d| (d.blob_hash.clone(), d.mtime, d.generation))
    }
}

#[cfg(unix)]
fn file_dev(meta: &fs::Metadata) -> u64 {
    meta.dev()
}

#[cfg(not(unix))]
fn file_dev(_meta: &fs::Metadata) -> u64 {
    0
}

#[cfg(unix)]
fn file_mtime(meta: &fs::Metadata) -> i64 {
    meta.mtime()
}

#[cfg(not(unix))]
fn file_mtime(meta: &fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .and_then(|d| i64::try_from(d.as_secs()).ok())
        .unwrap_or(0)
}

/// Read one note: no links (`O_NOFOLLOW`), the root's file system only, at most `max` bytes.
fn read_note(path: &Path, dev: u64, max: u64) -> Option<(Vec<u8>, i64)> {
    // limit: labnotes.index
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    let file = opts.open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || file_dev(&meta) != dev || meta.len() > max {
        return None;
    }
    let mut body = Vec::new();
    file.take(max + 1).read_to_end(&mut body).ok()?;
    if body.len() as u64 > max {
        return None;
    }
    Some((body, file_mtime(&meta)))
}

/// The one result serializer: a JSON array of strings, nothing else.
#[must_use]
pub fn result_json(names: &[String]) -> String {
    serde_json::to_string(names).unwrap_or_else(|_| "[]".to_owned())
}

#[cfg(test)]
mod labnotes_tests;
