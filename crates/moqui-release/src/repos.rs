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

//! The repositories of a release, found as `./moq git` finds them (`git_repos` in scripts/moq/git.sh): the root,
//! `helpers/*`, `runtime/` when it is a repository of its own, and each `runtime/components/<set>/<name>` that is one.
//! Each one's state is read from local git only: no fetch, so ahead and behind are as of the last fetch.

use std::path::{Path, PathBuf};

use crate::cmd::git;

/// A repository of the release.
#[derive(Debug, Clone)]
pub struct Repo {
    pub path: PathBuf,
    /// Its path from the root, `.` for the root.
    pub rel: String,
    /// Its name: its origin's last path segment, else its directory's name.
    pub name: String,
}

/// Where a repository stands.
#[derive(Debug, Clone, Default)]
pub struct RepoState {
    pub branch: Option<String>,
    pub head: String,
    pub remote: Option<String>,
    pub default_branch: Option<String>,
    pub changes: Vec<String>,
    pub upstream: Option<String>,
    pub ahead: usize,
    pub behind: usize,
    /// The greatest `v<semver>` tag.
    pub last_tag: Option<String>,
    /// Commits since that tag, or in all when there is none.
    pub since_tag: usize,
}

impl RepoState {
    pub fn clean(&self) -> bool {
        self.changes.is_empty()
    }
}

pub fn discover(root: &Path) -> Vec<Repo> {
    let mut found = Vec::new();
    let is_repo = |dir: &Path| dir.join(".git").exists();
    if is_repo(root) {
        found.push(root.to_path_buf());
    }
    let add_children = |dir: &Path, found: &mut Vec<PathBuf>| {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        let mut dirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        dirs.sort();
        for dir in dirs {
            if is_repo(&dir) {
                found.push(dir);
            }
        }
    };
    add_children(&root.join("helpers"), &mut found);
    let runtime = root.join("runtime");
    if is_repo(&runtime) {
        found.push(runtime.clone());
    }
    for set in ["base", "addon", "dev", "test"] {
        add_children(&runtime.join("components").join(set), &mut found);
    }
    found
        .into_iter()
        .map(|path| {
            let rel = match path.strip_prefix(root) {
                Ok(p) if p.as_os_str().is_empty() => ".".to_string(),
                Ok(p) => p.to_string_lossy().into_owned(),
                Err(_) => path.to_string_lossy().into_owned(),
            };
            let name = remote_name(&path).unwrap_or_else(|| {
                path.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| rel.clone())
            });
            Repo { path, rel, name }
        })
        .collect()
}

/// The last path segment of the origin's URL, without `.git`.
fn remote_name(path: &Path) -> Option<String> {
    let url = git(path, &["remote", "get-url", "origin"]).ok()?;
    let url = url.trim().trim_end_matches('/').trim_end_matches(".git");
    let name = url.rsplit(['/', ':']).next()?;
    (!name.is_empty()).then(|| name.to_string())
}

/// The state of a repository; each part that git cannot give is left at its default.
pub fn state(repo: &Path) -> Result<RepoState, String> {
    let head = git(repo, &["rev-parse", "--short=12", "HEAD"])?.trim().to_string();
    let branch = git(repo, &["symbolic-ref", "--short", "-q", "HEAD"])
        .ok()
        .map(|b| b.trim().to_string());
    let remote = git(repo, &["remote", "get-url", "origin"])
        .ok()
        .map(|u| u.trim().to_string());
    let default_branch = git(repo, &["symbolic-ref", "--short", "-q", "refs/remotes/origin/HEAD"])
        .ok()
        .map(|b| b.trim().trim_start_matches("origin/").to_string())
        .or_else(|| {
            ["master", "main"]
                .iter()
                .find(|b| git(repo, &["rev-parse", "--verify", "-q", &format!("refs/heads/{b}")]).is_ok())
                .map(|b| b.to_string())
        });
    let changes = git(repo, &["status", "--porcelain"])?
        .lines()
        .map(str::to_string)
        .collect();
    let upstream = git(repo, &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"])
        .ok()
        .map(|u| u.trim().to_string());
    let (mut behind, mut ahead) = (0, 0);
    if upstream.is_some() {
        if let Ok(counts) = git(repo, &["rev-list", "--left-right", "--count", "@{u}...HEAD"]) {
            let mut parts = counts.split_whitespace().map(|n| n.parse::<usize>().unwrap_or(0));
            behind = parts.next().unwrap_or(0);
            ahead = parts.next().unwrap_or(0);
        }
    }
    let last_tag = last_version_tag(repo);
    let range = match &last_tag {
        Some(tag) => format!("{tag}..HEAD"),
        None => "HEAD".to_string(),
    };
    let since_tag = git(repo, &["rev-list", "--count", &range])
        .ok()
        .and_then(|n| n.trim().parse().ok())
        .unwrap_or(0);
    Ok(RepoState {
        branch,
        head,
        remote,
        default_branch,
        changes,
        upstream,
        ahead,
        behind,
        last_tag,
        since_tag,
    })
}

/// The tags of a repository named `v<semver>`.
pub fn version_tags(repo: &Path) -> Vec<(semver::Version, String)> {
    let Ok(out) = git(repo, &["tag", "-l", "v*"]) else {
        return Vec::new();
    };
    let mut tags: Vec<(semver::Version, String)> = out
        .lines()
        .filter_map(|t| {
            semver::Version::parse(t.trim().trim_start_matches('v'))
                .ok()
                .map(|v| (v, t.trim().to_string()))
        })
        .collect();
    tags.sort();
    tags
}

pub fn last_version_tag(repo: &Path) -> Option<String> {
    version_tags(repo).pop().map(|(_, tag)| tag)
}

pub fn tag_exists(repo: &Path, tag: &str) -> bool {
    git(repo, &["rev-parse", "--verify", "-q", &format!("refs/tags/{tag}")]).is_ok()
}

/// The newest commits since a tag (all when none), one line each: hash, date, author, subject.
pub fn commits_since(repo: &Path, tag: Option<&str>, limit: usize) -> Vec<String> {
    let range = tag.map(|t| format!("{t}..HEAD")).unwrap_or_else(|| "HEAD".to_string());
    let max = format!("-n{limit}");
    git(
        repo,
        &[
            "log",
            "--no-merges",
            &max,
            "--date=short",
            "--format=%h %ad %an: %s",
            &range,
        ],
    )
    .map(|out| out.lines().map(str::to_string).collect())
    .unwrap_or_default()
}

#[cfg(test)]
#[path = "repos_tests.rs"]
mod tests;
