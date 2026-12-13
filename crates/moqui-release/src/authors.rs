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

//! The AUTHORS audit of the Contribution Policy (the Governance proposal's Addendum 1, checked at a release by its
//! Addendum 2; docs/dev/Contributions.md): every author in a repository's git history has signed both lists of its
//! AUTHORS.md, the Copyright Waiver and the Grant of Patent License.
//!
//! A commit names an author by name and address, a signature by legal name and username. The two are joined by the
//! mapping block at the bottom of AUTHORS.md (`## Git History Authors`, a fenced block of `<address or "Name">
//! <username | ai | bot <operator>>` lines), the repository's own first and then the root's; then by a GitHub noreply
//! address, which holds the username; then by the legal name of a signature, which a person confirms. No forge's API
//! is asked.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use crate::cmd::git;

pub const AUTHORS_FILE: &str = "AUTHORS.md";
pub const WAIVER_HEADING: &str = "Copyright Waiver";
pub const PATENT_HEADING: &str = "Grant of Patent License";
pub const MAP_HEADING: &str = "Git History Authors";

static SIGNATURE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*[-*]\s+([Ww])ritten in\s+(.*?)\s+by\s+(.+?)\s+-\s+(\S+)\s*$").expect("signature pattern")
});
static NOREPLY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:\d+\+)?([a-z0-9][a-z0-9-]*(?:\[bot\])?)@users\.noreply\.github\.com$")
        .expect("noreply pattern")
});

/// A signature line: `- Written in <years> by <legal name> - <username>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signature {
    pub years: String,
    pub name: String,
    pub username: String,
    /// The line's number in the file, from 1.
    pub line: usize,
    /// Set when the line is readable but not in the template's form.
    pub irregular: Option<String>,
}

/// What a mapping line says an address or a name is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Who {
    User(String),
    /// An AI tool: its commits are its operator's, who is the commit's author or committer.
    Ai,
    /// A bot run by the operator, whose signature covers its commits.
    Bot(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Key {
    /// Compared without case.
    Email(String),
    /// Compared normalized ([`normalize_name`]).
    Name(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mapping {
    pub key: Key,
    pub who: Who,
}

/// An AUTHORS.md, read.
#[derive(Debug, Default)]
pub struct AuthorsFile {
    pub waiver: Vec<Signature>,
    pub patent: Vec<Signature>,
    pub has_waiver: bool,
    pub has_patent: bool,
    pub has_map: bool,
    pub mappings: Vec<Mapping>,
    /// Lines that could not be read, with their numbers.
    pub problems: Vec<String>,
}

#[derive(PartialEq)]
enum Part {
    Other,
    Waiver,
    Patent,
    Map,
}

pub fn parse(text: &str) -> AuthorsFile {
    let mut file = AuthorsFile::default();
    let mut part = Part::Other;
    let mut in_fence = false;
    let mut map_done = false;
    for (index, line) in text.lines().enumerate() {
        let number = index + 1;
        let trimmed = line.trim();
        if !in_fence {
            if let Some(heading) = trimmed.strip_prefix("## ") {
                let heading = heading.trim();
                part = if heading.eq_ignore_ascii_case(WAIVER_HEADING) {
                    file.has_waiver = true;
                    Part::Waiver
                } else if heading.eq_ignore_ascii_case(PATENT_HEADING) {
                    file.has_patent = true;
                    Part::Patent
                } else if heading.eq_ignore_ascii_case(MAP_HEADING) {
                    file.has_map = true;
                    Part::Map
                } else {
                    Part::Other
                };
                continue;
            }
        }
        match part {
            Part::Waiver | Part::Patent => {
                if !(trimmed.starts_with("- ") || trimmed.starts_with("* ")) {
                    continue;
                }
                match signature(line, number) {
                    Some(sig) if part == Part::Waiver => file.waiver.push(sig),
                    Some(sig) => file.patent.push(sig),
                    None => file.problems.push(format!("line {number}: not a signature: {trimmed}")),
                }
            }
            Part::Map => {
                if trimmed.starts_with("```") {
                    if in_fence {
                        in_fence = false;
                        map_done = true;
                    } else if !map_done {
                        in_fence = true;
                    }
                    continue;
                }
                if !in_fence || trimmed.is_empty() || trimmed.starts_with('#') {
                    continue;
                }
                match mapping(trimmed) {
                    Ok(m) => file.mappings.push(m),
                    Err(e) => file.problems.push(format!("line {number}: {e}: {trimmed}")),
                }
            }
            Part::Other => {}
        }
    }
    file
}

fn signature(line: &str, number: usize) -> Option<Signature> {
    let caps = SIGNATURE.captures(line)?;
    let years = caps[2].trim().to_string();
    let mut irregular = Vec::new();
    if &caps[1] == "w" {
        irregular.push("lowercase \"written\"");
    }
    if years.ends_with('-') || years.contains("- ") {
        irregular.push("open year range");
    }
    Some(Signature {
        years,
        name: caps[3].trim().to_string(),
        username: caps[4].trim().to_string(),
        line: number,
        irregular: (!irregular.is_empty()).then(|| irregular.join(", ")),
    })
}

/// A line of the mapping block: `<address or "Name"> <username | ai | bot <operator>>`, `#` starting a comment.
pub fn mapping(line: &str) -> Result<Mapping, String> {
    let line = line.split(" #").next().unwrap_or(line).trim();
    let (key, rest) = if let Some(quoted) = line.strip_prefix('"') {
        let end = quoted.find('"').ok_or("a name without its closing quote")?;
        (Key::Name(normalize_name(&quoted[..end])), quoted[end + 1..].trim())
    } else {
        let mut parts = line.splitn(2, char::is_whitespace);
        let address = parts.next().unwrap_or_default();
        if !address.contains('@') {
            return Err("neither an address nor a quoted name".to_string());
        }
        (
            Key::Email(address.to_lowercase()),
            parts.next().unwrap_or_default().trim(),
        )
    };
    let words: Vec<&str> = rest.split_whitespace().collect();
    let who = match words.as_slice() {
        ["ai"] => Who::Ai,
        ["bot", operator] => Who::Bot(operator.to_string()),
        [user] => Who::User(user.to_string()),
        _ => return Err("not <username>, ai or bot <operator>".to_string()),
    };
    Ok(Mapping { key, who })
}

/// A name for comparing: lowercase, without dots or commas, single spaces.
pub fn normalize_name(name: &str) -> String {
    name.to_lowercase()
        .replace(['.', ','], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// An author of commits in a repository, by address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Contributor {
    pub name: String,
    /// The other names the address has used.
    pub other_names: Vec<String>,
    pub email: String,
    pub commits: usize,
    /// Commits where the author is a `Co-authored-by:` trailer.
    pub co_authored: usize,
    pub first: i32,
    pub last: i32,
}

/// The authors of the commits of a repository (merges left out), with `Co-authored-by:` trailers, by address.
pub fn contributors(repo: &Path) -> Result<Vec<Contributor>, String> {
    let out = git(
        repo,
        &[
            "log",
            "--no-merges",
            "--date=format:%Y",
            "--format=%an%x1f%ae%x1f%ad%x1f%(trailers:key=Co-authored-by,valueonly,separator=%x1d)%x1e",
        ],
    )?;
    Ok(contributors_of(&out))
}

/// [`contributors`] from git log's output.
pub fn contributors_of(log: &str) -> Vec<Contributor> {
    struct Acc {
        names: BTreeMap<String, usize>,
        email: String,
        commits: usize,
        co: usize,
        first: i32,
        last: i32,
    }
    let mut by_email: BTreeMap<String, Acc> = BTreeMap::new();
    let mut add = |name: &str, email: &str, year: i32, co: bool| {
        let key = email.trim().to_lowercase();
        let acc = by_email.entry(key).or_insert_with(|| Acc {
            names: BTreeMap::new(),
            email: email.trim().to_string(),
            commits: 0,
            co: 0,
            first: year,
            last: year,
        });
        *acc.names.entry(name.trim().to_string()).or_default() += 1;
        if co {
            acc.co += 1;
        } else {
            acc.commits += 1;
        }
        acc.first = acc.first.min(year);
        acc.last = acc.last.max(year);
    };
    for record in log.split('\x1e') {
        let record = record.trim_start_matches('\n');
        if record.trim().is_empty() {
            continue;
        }
        let fields: Vec<&str> = record.split('\x1f').collect();
        if fields.len() < 3 {
            continue;
        }
        let year = fields[2].trim().parse().unwrap_or(0);
        add(fields[0], fields[1], year, false);
        if let Some(trailers) = fields.get(3) {
            for value in trailers.split('\x1d') {
                let value = value.trim();
                if let (Some(open), Some(close)) = (value.rfind('<'), value.rfind('>')) {
                    if open < close {
                        add(&value[..open], &value[open + 1..close], year, true);
                    }
                }
            }
        }
    }
    by_email
        .into_values()
        .map(|acc| {
            let mut names: Vec<(String, usize)> = acc.names.into_iter().collect();
            names.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            let name = names.first().map(|n| n.0.clone()).unwrap_or_default();
            let other_names = names.into_iter().skip(1).map(|n| n.0).collect();
            Contributor {
                name,
                other_names,
                email: acc.email,
                commits: acc.commits,
                co_authored: acc.co,
                first: acc.first,
                last: acc.last,
            }
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    Map,
    Noreply,
    /// By a signature's legal name: a person confirms it, with a mapping line.
    Name,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolved {
    User(String, How),
    Ai,
    Bot(String),
    Unresolved,
}

/// The username of an author: the mapping blocks in order, then a noreply address, then a signature's legal name.
pub fn resolve(names: &[&str], email: &str, maps: &[&[Mapping]], signed: &HashMap<String, String>) -> Resolved {
    let email_key = email.trim().to_lowercase();
    let name_keys: Vec<String> = names.iter().map(|n| normalize_name(n)).collect();
    for map in maps {
        let found = map.iter().find(|m| match &m.key {
            Key::Email(e) => *e == email_key,
            Key::Name(n) => name_keys.contains(n),
        });
        if let Some(m) = found {
            return match &m.who {
                Who::User(u) => Resolved::User(u.clone(), How::Map),
                Who::Ai => Resolved::Ai,
                Who::Bot(op) => Resolved::Bot(op.clone()),
            };
        }
    }
    if let Some(caps) = NOREPLY.captures(&email_key) {
        return Resolved::User(caps[1].to_string(), How::Noreply);
    }
    for key in &name_keys {
        if let Some(user) = signed.get(key) {
            return Resolved::User(user.clone(), How::Name);
        }
    }
    Resolved::Unresolved
}

/// Who first added each signature line: username → (author name, address), from AUTHORS.md's history (past its
/// rename from AUTHORS).
pub fn signature_adders(repo: &Path) -> Result<HashMap<String, (String, String)>, String> {
    let out = git(
        repo,
        &[
            "log",
            "--follow",
            "-p",
            "-U0",
            "--format=%x1e%an%x1f%ae",
            "--",
            AUTHORS_FILE,
        ],
    )?;
    Ok(signature_adders_of(&out))
}

/// [`signature_adders`] from git log's output, newest commit first: the oldest commit that adds a line wins.
pub fn signature_adders_of(log: &str) -> HashMap<String, (String, String)> {
    let mut adders = HashMap::new();
    for record in log.split('\x1e') {
        let mut lines = record.lines();
        let Some(head) = lines.next() else { continue };
        let Some((name, email)) = head.split_once('\x1f') else {
            continue;
        };
        for line in lines {
            if line.starts_with("+++") {
                continue;
            }
            if let Some(added) = line.strip_prefix('+') {
                if let Some(sig) = signature(added, 0) {
                    adders.insert(sig.username, (name.trim().to_string(), email.trim().to_string()));
                }
            }
        }
    }
    adders
}

#[cfg(test)]
#[path = "authors_tests.rs"]
mod tests;
