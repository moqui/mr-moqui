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

//! What becomes of the files that a command changed in its container ([`super::container`]): which of them come back as a
//! change set, which do not and why, and which were not asked for. The server finds them itself
//! ([`TreeCopy::changes`]); a file comes back only as a text, to the repository it came from, over the very text the run was
//! given.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use moqui_llm::tools::format::ToolError;
use regex::Regex;
use serde_json::{json, Value as Json};
use sha2::{Digest, Sha256};

use super::act_place;
use super::propose::FileChange;
use crate::container_run::agent::WORKDIR;
use crate::container_run::session::{Origin, Session};
use crate::container_run::tree::{Change, Made, TreeCopy, What};
use crate::git::{Git, Mode};
use crate::roots::Root;
use crate::workspace::{decode, sha256};

/// The most globs of a call, and the most files and bytes that come back of one.
const MAX_GLOBS: usize = 50;
const MAX_FILES: usize = 200;
const MAX_BYTES: usize = 4 * 1024 * 1024;
/// The most files that did not come back, and that were not asked for, which an answer names.
const MAX_REFUSED: usize = 100;
const MAX_OTHERS: usize = 40;

/// Which files of the tree come back: globs, as `.gitignore` writes them, from the folder the command starts in.
#[derive(Debug, Default)]
pub(super) struct Keep(Vec<Regex>);

impl Keep {
    /// `globs` from `folder` of the tree, or from its top for one that starts with `/workspace/`.
    pub(super) fn of(globs: &[String], folder: &str) -> Result<Self, ToolError> {
        if globs.len() > MAX_GLOBS {
            return Err(ToolError::new(
                "bad_keep",
                format!("At most {MAX_GLOBS} globs in keep."),
            ));
        }
        let one = |glob: &String| {
            let bad = |why: &str| ToolError::new("bad_keep", format!("keep {glob}: {why}"));
            let glob = glob.trim();
            let (from, rest) = match glob.strip_prefix(WORKDIR) {
                Some(rest) if rest.is_empty() || rest.starts_with('/') => ("", rest),
                _ if glob.starts_with('/') => return Err(bad("name a file from where the command starts")),
                _ => (folder, glob),
            };
            let parts: Vec<&str> = rest.split('/').filter(|part| !matches!(*part, "" | ".")).collect();
            if parts.is_empty() {
                return Err(bad("it names no file"));
            }
            if parts.contains(&"..") {
                return Err(bad("no .. in it"));
            }
            let from = if from.is_empty() {
                String::new()
            } else {
                format!("{}/", regex::escape(from))
            };
            // a folder's name is for all that is in it
            Regex::new(&format!("^{from}{}(?:/.*)?$", pattern(&parts.join("/")))).map_err(|_| bad("it does not read"))
        };
        globs.iter().map(one).collect::<Result<_, _>>().map(Self)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn has(&self, path: &str) -> bool {
        self.0.iter().any(|glob| glob.is_match(path))
    }
}

/// A glob as a regular expression: `*` and `?` within a name, `**` over folders, `{a,b}` either.
fn pattern(glob: &str) -> String {
    let mut out = String::new();
    let mut rest = glob;
    let mut either = false;
    while let Some(next) = rest.chars().next() {
        let taken = if rest.starts_with("**/") {
            out.push_str("(?:.*/)?");
            3
        } else if rest.starts_with("**") {
            out.push_str(".*");
            2
        } else {
            match next {
                '*' => out.push_str("[^/]*"),
                '?' => out.push_str("[^/]"),
                '{' if !either && rest.contains('}') => {
                    either = true;
                    out.push_str("(?:");
                }
                ',' if either => out.push('|'),
                '}' if either => {
                    either = false;
                    out.push(')');
                }
                other => out.push_str(&regex::escape(&other.to_string())),
            }
            next.len_utf8()
        };
        rest = &rest[taken..];
    }
    out
}

/// What a run's tree was made of and where its files go.
pub(super) struct Source<'a> {
    pub session: &'a Session,
    pub made: &'a Made,
    pub tree: &'a TreeCopy,
    pub git: &'a Git,
    pub roots: &'a [Root],
    /// Where `propose_edit` takes a file named `root:path` to be.
    pub resolve: &'a dyn Fn(&str) -> Result<PathBuf, String>,
    /// The most bytes of a file that the editor writes.
    pub max_bytes: u64,
    /// The most of one that the main tree marks generated, which its generator wrote whole in the run, and of all of them
    /// that one call brings back; they are not counted in its other files' bytes.
    pub generated_max_bytes: u64,
}

/// What became of the files a command changed.
#[derive(Debug, Default)]
pub(super) struct Sorted {
    /// Those that come back, each named by its root.
    pub back: Vec<FileChange>,
    /// Those asked for that do not, with why.
    pub refused: Vec<(String, String)>,
    /// What comes back of one is its text alone.
    pub text_alone: Vec<String>,
    /// Those not asked for, with what was done to each.
    pub others: Vec<(String, &'static str)>,
    /// How many there are of those that git ignores, which are not named.
    pub ignored: usize,
}

impl Sorted {
    /// The files for the answer, each by its path in the tree. The run chose the names, so this is untrusted text.
    pub(super) fn told(&self) -> Json {
        let mut told = json!({});
        let mut put = |key: &str, named: Vec<Json>, all: usize| {
            if all > named.len() {
                told[format!("{key}More")] = json!(all - named.len());
            }
            if all > 0 {
                told[key] = Json::Array(named);
            }
        };
        let refused = self.refused.iter().take(MAX_REFUSED);
        let refused = refused.map(|(path, why)| json!({"file": path, "why": why}));
        put("notBroughtBack", refused.collect(), self.refused.len());
        let alone = self.text_alone.iter().take(MAX_REFUSED).map(|path| json!(path));
        put("permissionsNotBroughtBack", alone.collect(), self.text_alone.len());
        let others = self.others.iter().take(MAX_OTHERS);
        let others = others.map(|(path, what)| json!(format!("{path} ({what})")));
        put("changedAndDropped", others.collect(), self.others.len());
        if self.ignored > 0 {
            told["changedThatGitIgnores"] = json!(self.ignored);
        }
        told
    }
}

/// What was done to a path, in a word.
fn word(what: What) -> &'static str {
    match what {
        What::Added => "new",
        What::Modified => "changed",
        What::Deleted => "deleted",
        What::Mode => "permissions",
        What::Link => "link",
        What::Special => "no plain file",
    }
}

/// `path` up to the first part of it that is `.git`, when one is: what is in it goes by that one name.
fn git_folder(path: &str) -> Option<&str> {
    let mut end = 0;
    for part in path.split('/') {
        end += part.len();
        if part.eq_ignore_ascii_case(".git") {
            return Some(&path[..end]);
        }
        end += 1;
    }
    None
}

/// Sort `changes` by `keep`: what comes back, what does not, and what nobody asked for.
pub(super) fn sort(source: &Source<'_>, changes: &[Change], keep: &Keep) -> Sorted {
    let mut sorted = Sorted::default();
    let mut git_folders = BTreeSet::new();
    let mut rest: Vec<(&Change, Option<Origin>)> = Vec::new();
    for change in changes {
        match git_folder(&change.path) {
            Some(folder) => {
                git_folders.insert((folder, keep.has(&change.path)));
            }
            None => rest.push((change, source.session.origin(source.made, &change.path))),
        }
    }
    for (folder, asked) in git_folders {
        if asked {
            let why = "a part of .git never comes back: commit with vcs".to_string();
            sorted.refused.push((folder.to_string(), why));
        } else {
            sorted.others.push((folder.to_string(), "a repository's own"));
        }
    }
    let ignored = ignored(source.git, &rest);
    let generated = generated(source.git, &rest);
    let (mut bytes, mut generated_bytes) = (0, 0);
    for (change, origin) in rest {
        if origin
            .as_ref()
            .is_some_and(|at| ignored.contains(&(at.top.clone(), at.relative.clone())))
        {
            sorted.ignored += 1;
            continue;
        }
        if !keep.has(&change.path) {
            sorted.others.push((change.path.clone(), word(change.what)));
            continue;
        }
        let generated = origin
            .as_ref()
            .is_some_and(|at| generated.contains(&(at.top.clone(), at.relative.clone())));
        match bring(source, change, origin.as_ref(), generated) {
            Ok(file) => {
                let size = file.text.as_ref().map_or(0, String::len);
                if generated {
                    generated_bytes += size;
                } else {
                    bytes += size;
                }
                if change.mode_changed {
                    sorted.text_alone.push(change.path.clone());
                }
                sorted.back.push(file);
            }
            Err(why) => sorted.refused.push((change.path.clone(), why)),
        }
    }
    let most_generated = usize::try_from(source.generated_max_bytes.max(source.max_bytes)).unwrap_or(usize::MAX);
    if sorted.back.len() > MAX_FILES || bytes > MAX_BYTES || generated_bytes > most_generated {
        let why = format!(
            "keep names {} changed files of {} KB in all, and {} KB of generated files, more than come back at once \
             ({MAX_FILES} files, {} KB, and {} KB of generated files): keep fewer",
            sorted.back.len(),
            bytes / 1024,
            generated_bytes / 1024,
            MAX_BYTES / 1024,
            most_generated / 1024
        );
        let back = std::mem::take(&mut sorted.back);
        sorted
            .refused
            .extend(back.into_iter().map(|file| (file.file, why.clone())));
        sorted.text_alone.clear();
    }
    sorted
}

/// The change of the file at `change`, for the change set, or why it does not come back.
fn bring(source: &Source<'_>, change: &Change, origin: Option<&Origin>, generated: bool) -> Result<FileChange, String> {
    match change.what {
        What::Link => return Err("a link never comes back".into()),
        What::Special => {
            return Err("it is no plain file, runs as another user, or has a name that cannot be used".into());
        }
        What::Mode => return Err("its permissions alone changed, and they never come back".into()),
        What::Added | What::Modified | What::Deleted => {}
    }
    let origin = origin.ok_or("it is in no repository of this server")?;
    if source.session.has_worktrees() && !origin.in_worktree {
        return Err("it is in a main tree, and this conversation works in its worktree".into());
    }
    let root = source
        .roots
        .iter()
        .find(|root| root.path == origin.top)
        .ok_or("it is in no root of the Workspace")?;
    if !act_place::stays(&origin.top, &origin.relative) {
        return Err("a link is in its place or on its way here".into());
    }
    // what is here is what the run was given, so nothing that someone did meanwhile is written over
    let here = origin.top.join(&origin.relative);
    let as_given = match source.tree.file_before(&change.path) {
        Some(given) => std::fs::read(&here).is_ok_and(|now| Sha256::digest(&now)[..] == given[..]),
        None => std::fs::symlink_metadata(&here).is_err(),
    };
    if !as_given {
        return Err(
            "the file here is not what the run was given: it changed meanwhile, or is a conf file with \
                    changes not committed"
                .into(),
        );
    }
    let file = FileChange {
        file: format!("{}:{}", root.id, origin.relative),
        ..FileChange::default()
    };
    // a name with a backslash or a space at its end is another file's to a change set
    let resolved = (source.resolve)(&file.file)?;
    if resolved != here {
        return Err("its name cannot be used here: it would be taken for another file's".into());
    }
    if change.what == What::Deleted {
        return Ok(FileChange { delete: true, ..file });
    }
    let most = if generated {
        source.generated_max_bytes.max(source.max_bytes)
    } else {
        source.max_bytes
    };
    let bytes = source.tree.read(&change.path, most)?;
    let (text, _) = decode(&bytes).ok_or("it is not a text")?;
    Ok(FileChange {
        base_hash: source
            .tree
            .file_before(&change.path)
            .map(|_| std::fs::read(&here).map(|now| sha256(&now)).unwrap_or_default())
            .unwrap_or_default(),
        text: Some(text),
        ..file
    })
}

/// Those of `changes` that the head of their repository's main tree marks generated ([`Git::generated`]), each by its
/// repository and its path there, asked once a repository.
fn generated(git: &Git, changes: &[(&Change, Option<Origin>)]) -> HashSet<(PathBuf, String)> {
    let mut by_top: BTreeMap<&Path, Vec<&str>> = BTreeMap::new();
    for origin in changes.iter().filter_map(|(_, origin)| origin.as_ref()) {
        by_top
            .entry(origin.top.as_path())
            .or_default()
            .push(origin.relative.as_str());
    }
    let mut found = HashSet::new();
    for (top, paths) in by_top {
        let marked = git.generated(top, &paths);
        found.extend(marked.into_iter().map(|path| (top.to_path_buf(), path)));
    }
    found
}

/// Those of `changes` that git ignores where they are from, each by its repository and its path there. Where git does not
/// say, none is taken for ignored.
fn ignored(git: &Git, changes: &[(&Change, Option<Origin>)]) -> HashSet<(PathBuf, String)> {
    let mut by_top: BTreeMap<&Path, String> = BTreeMap::new();
    let mut plain: BTreeMap<PathBuf, bool> = BTreeMap::new();
    for origin in changes.iter().filter_map(|(_, origin)| origin.as_ref()) {
        // git answers for none when one path is beyond a link, or is a pattern by its first character
        let folder = origin.relative.rsplit_once('/').map_or("", |(folder, _)| folder);
        let known = plain
            .entry(origin.top.join(folder))
            .or_insert_with(|| folder.is_empty() || act_place::stays(&origin.top, folder));
        if *known && !origin.relative.starts_with(':') {
            let list = by_top.entry(origin.top.as_path()).or_default();
            list.push_str(&origin.relative);
            list.push('\0');
        }
    }
    let mut found = HashSet::new();
    for (top, list) in by_top {
        // it takes no paths that are said to be no patterns, and knows none in them
        let env = [("GIT_LITERAL_PATHSPECS", "0".to_string())];
        match git.run(top, Mode::Read, &["check-ignore", "-z", "--stdin"], &env, Some(&list)) {
            // 1 is that it ignores none of them
            Ok(out) if matches!(out.code, Some(0 | 1)) => {
                let paths = out.stdout.split('\0').filter(|path| !path.is_empty());
                found.extend(paths.map(|path| (top.to_path_buf(), path.to_string())));
            }
            Ok(out) => tracing::warn!("Dev AIDE: git check-ignore in {}: {}", top.display(), out.stderr.trim()),
            Err(err) => tracing::warn!("Dev AIDE: git check-ignore in {}: {err}", top.display()),
        }
    }
    found
}

#[cfg(all(test, unix))]
#[path = "container_files_tests.rs"]
mod tests;
