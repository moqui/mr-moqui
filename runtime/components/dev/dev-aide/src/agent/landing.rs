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
//! The landing of worktrees (docs/tools/Dev-AIDE.md, Dev Assist): the branch of each merged into the tree it was made of, with
//! a merge commit and no push. Each is worked out whole before any is made ([`look`]): what the merge gives, with no file
//! touched, and what keeps it from being made. The merge itself ([`Landing::make`]) is held to the commits and the tree that
//! were shown. What a pair lands in is the caller's: a main tree, or another worktree of the repository.

use std::path::{Path, PathBuf};

use moqui_llm::tools::format::ToolError;
use moqui_llm::tools::title;

use super::act_place::{hooks_dir, runs_with, MERGE};
use crate::container_run::tree::{self, Swap};
use crate::git::{self, Commit, Git, Mode, StatusEntry};
use crate::roots::{Root, RootComponent};

pub(super) mod card;
mod files;
mod marks;

pub(super) use files::plain;
use files::{Between, File};
use marks::Mark;

/// The most commits a card names, and files an error does.
const COMMITS: usize = 50;
const NAMED: usize = 20;

/// A working tree of a landing.
#[derive(Clone, Debug)]
pub(super) struct Tree {
    /// Its root's id, and how the roots are called.
    pub id: String,
    pub label: String,
    pub dir: PathBuf,
    /// The components that are loaded from it.
    pub components: Vec<RootComponent>,
}

impl From<&Root> for Tree {
    fn from(root: &Root) -> Self {
        Self {
            id: root.id.clone(),
            label: root.label.clone(),
            dir: root.path.clone(),
            components: root.components.clone(),
        }
    }
}

/// A worktree and the tree its branch lands in.
#[derive(Clone, Debug)]
pub(super) struct Pair {
    pub from: Tree,
    pub into: Tree,
}

/// A merge worked out, with nothing changed yet.
#[derive(Clone, Debug)]
pub(super) struct Landing {
    pub pair: Pair,
    /// The branch it lands on, and its commit.
    pub on: String,
    pub head: String,
    /// The worktree's branch and its commit.
    pub branch: String,
    pub branch_head: String,
    /// The tree the merge gives.
    pub tree: String,
    /// That is the worktree's own tree, so what was tested there is what lands.
    pub as_tested: bool,
    /// The commits that land, the newest first, and how many there are.
    pub commits: Vec<Commit>,
    pub commit_count: usize,
    /// Those that decide security or run here first.
    pub files: Vec<File>,
    /// What git runs on this machine with the merge, by the repository's settings.
    pub runs: Vec<String>,
    pub signed: bool,
    /// Files with changes that are not committed where it lands, which it does not touch.
    pub others: Vec<String>,
}

/// What became of a merge that was not made as shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct NotMade {
    pub why: String,
    /// The tree is not as it was before.
    pub left: bool,
}

/// Work out each of `pairs`. Where one cannot land, every reason is told, as they land together or not at all.
///
/// # Errors
///
/// What keeps them from landing, and what to do about it.
pub(super) fn look(git: &Git, pairs: &[Pair]) -> Result<Vec<Landing>, ToolError> {
    let mut landings = Vec::new();
    let mut refused: Vec<ToolError> = Vec::new();
    for pair in pairs {
        match look_at(git, pair) {
            Ok(landing) => landings.push(landing),
            Err(why) => refused.push(why),
        }
    }
    let Some(first) = refused.first().cloned() else {
        return Ok(landings);
    };
    let told: Vec<&str> = refused.iter().map(|why| why.instruction.as_str()).collect();
    let mut all = ToolError::new(&first.code, format!("{} Nothing was changed.", told.join(" ")));
    all.more.hint = first.more.hint;
    Err(all)
}

fn look_at(git: &Git, pair: &Pair) -> Result<Landing, ToolError> {
    let Pair { from, into } = pair;
    let fault = |tree: &Tree, why: &moqui_lib::error::Error| ToolError::new("git", format!("{}: {why}.", tree.label));
    let branch = branch_of(git, from)?;
    let on = branch_of(git, into)?;
    all_committed(git, from)?;
    let head = commit_of(git, into)?;
    let branch_head = commit_of(git, from)?;
    let tree = merged(git, pair, (&on, &head), (&branch, &branch_head))?;
    let read = |args: &[&str]| git.read(&into.dir, args).map_err(|why| fault(into, &why));
    let mut files = files::changed(git, &into.dir, &head, &tree).map_err(|why| fault(into, &why))?;
    let others = beside(git, into, &files)?;
    let range = format!("{head}..{branch_head}");
    let newest = COMMITS.to_string();
    let commits = git::parse_log(&read(&["log", git::LOG_FORMAT, "-n", &newest, &range])?);
    let commit_count = read(&["rev-list", "--count", &range])?
        .trim()
        .parse()
        .unwrap_or(commits.len());
    let between = Between {
        git,
        dir: &into.dir,
        from: &head,
        to: &tree,
    };
    mark(&into.components, &between, &mut files).map_err(|why| fault(into, &why))?;
    between.show(&mut files).map_err(|why| fault(into, &why))?;
    let mut runs = runs_with(git, &into.dir, &MERGE).map_err(|why| fault(into, &why))?;
    runs.extend(landed_hooks(git, into, &files).map_err(|why| fault(into, &why))?);
    let signed = git
        .read(&into.dir, &["config", "--type=bool", "--get", "commit.gpgsign"])
        .is_ok_and(|set| set.trim() == "true");
    Ok(Landing {
        as_tested: tree == read(&["rev-parse", &format!("{branch_head}^{{tree}}")])?.trim(),
        pair: pair.clone(),
        on,
        head,
        branch,
        branch_head,
        tree,
        commits,
        commit_count,
        files,
        runs,
        signed,
        others,
    })
}

/// Mark each of `files`, and put those first that decide security, then those that run here.
fn mark(
    components: &[RootComponent],
    between: &Between<'_>,
    files: &mut [File],
) -> Result<(), moqui_lib::error::Error> {
    for file in files.iter_mut() {
        file.mark = marks::of_path(components, file);
    }
    let decided =
        |file: &File| matches!(file.mark, Some(Mark::Decides(_))) || file.after.is_none() && file.mark.is_some();
    let some: Vec<&File> = files.iter().filter(|file| !decided(file)).collect();
    let texts = between.texts(&some)?;
    let found: Vec<(String, Mark)> = some
        .iter()
        .zip(texts)
        .filter_map(|(file, text)| {
            let mark = marks::of_text(&file.path, text.as_deref());
            mark.map(|mark| (file.path.clone(), mark))
        })
        .collect();
    for (path, mark) in found {
        if let Some(file) = files.iter_mut().find(|file| file.path == path) {
            file.mark = Some(mark);
        }
    }
    files.sort_by_key(|file| match &file.mark {
        Some(Mark::Decides(_)) => 0,
        Some(Mark::Runs(_)) => 1,
        None => 2,
    });
    Ok(())
}

/// The branch that `tree` is on, with nothing of git's half done there.
pub(super) fn branch_of(git: &Git, tree: &Tree) -> Result<String, ToolError> {
    if let Some(what) = half_done(git, &tree.dir) {
        return Err(ToolError::new(
            "in_progress",
            format!("{} has a {what} that is not finished.", tree.label),
        ));
    }
    let head = git.read(&tree.dir, &["symbolic-ref", "-q", "HEAD"]).unwrap_or_default();
    match head.trim().strip_prefix("refs/heads/") {
        Some(branch) => Ok(branch.to_string()),
        None => Err(ToolError::new("no_branch", format!("{} is on no branch.", tree.label))),
    }
}

/// The merge, rebase or the like that is not finished in `dir`.
pub(super) fn half_done(git: &Git, dir: &Path) -> Option<&'static str> {
    let found = git.read(dir, &["rev-parse", "--absolute-git-dir"]).ok()?;
    crate::repo::operation_in(Path::new(found.trim_end_matches(['\n', '\r'])))
}

pub(super) fn commit_of(git: &Git, tree: &Tree) -> Result<String, ToolError> {
    git.read(&tree.dir, &["rev-parse", "--verify", "HEAD^{commit}"])
        .map(|id| id.trim().to_string())
        .map_err(|why| ToolError::new("git", format!("{}: {why}.", tree.label)))
}

/// `files`, the first of them, as an error names them.
fn named(files: &[String]) -> String {
    let some: Vec<String> = files.iter().take(NAMED).map(|file| plain(file)).collect();
    match files.len().saturating_sub(NAMED) {
        0 => some.join(", "),
        more => format!("{} and {more} more", some.join(", ")),
    }
}

fn paths_of(entries: &[StatusEntry]) -> Vec<String> {
    let each = entries
        .iter()
        .flat_map(|entry| [Some(&entry.path), entry.original.as_ref()]);
    each.flatten().cloned().collect()
}

/// Refuse a worktree with work that is in no commit: it would not land, and its specs ran with it. A file that git was told not
/// to look at is looked at here.
pub(super) fn all_committed(git: &Git, tree: &Tree) -> Result<(), ToolError> {
    let fault = |why: String| ToolError::new("git", format!("{}: {why}.", tree.label));
    let status = git
        .status(&tree.dir, &["--untracked-files=all"])
        .map_err(|why| fault(why.to_string()))?;
    let mut files = paths_of(&status.entries);
    let marked = told_not_to_look(git, &tree.dir).map_err(|why| fault(why.to_string()))?;
    if !marked.is_empty() {
        // against its own commit
        let own = [Swap {
            main: tree.dir.clone(),
            worktree: tree.dir.clone(),
        }];
        let found = tree::look(git, &own, &tree.dir, u64::MAX).and_then(|there| there.changed);
        for file in found.map_err(fault)? {
            // a sparse checkout has none of it
            if marked.contains(&file.path) && tree.dir.join(&file.path).symlink_metadata().is_ok() {
                files.push(file.path);
            }
        }
    }
    files.sort();
    files.dedup();
    if files.is_empty() {
        return Ok(());
    }
    Err(ToolError::new(
        "uncommitted",
        format!("{} has work that is not committed: {}.", tree.label, named(&files)),
    )
    .hint("Commit it there (vcs commit), or take it back, and run the specs on what is committed."))
}

/// The files that git was told not to look at for changes (`assume-unchanged`, `skip-worktree`).
fn told_not_to_look(git: &Git, dir: &Path) -> Result<Vec<String>, moqui_lib::error::Error> {
    let listed = git.read(dir, &["ls-files", "-v", "-z"])?;
    Ok(listed
        .split('\0')
        .filter_map(|line| line.split_once(' '))
        .filter(|(tag, _)| *tag == "S" || tag.starts_with(|tag: char| tag.is_ascii_lowercase()))
        .map(|(_, path)| path.to_string())
        .collect())
}

/// The tree that git's merge of `branch` gives on `on`, worked out in git's store with no file touched.
fn merged(
    git: &Git,
    pair: &Pair,
    (on, head): (&str, &str),
    (branch, branch_head): (&str, &str),
) -> Result<String, ToolError> {
    let args = [
        "merge-tree",
        "--write-tree",
        "-z",
        "--name-only",
        "--no-messages",
        head,
        branch_head,
    ];
    let fault = |why: &str| {
        ToolError::new(
            "git",
            format!("{}: the merge was not worked out: {why}.", pair.into.label),
        )
    };
    let out = git
        .run(&pair.into.dir, Mode::Read, &args, &[], None)
        .map_err(|why| fault(&why.to_string()))?;
    let mut parts = out.stdout.split('\0').filter(|part| !part.is_empty());
    let tree = parts.next().unwrap_or_default().trim().to_string();
    match out.code {
        Some(0) if !tree.is_empty() => Ok(tree),
        Some(1) if !tree.is_empty() => {
            let mut files: Vec<String> = parts.map(str::to_string).collect();
            files.dedup();
            Err(ToolError::new(
                "conflict",
                format!(
                    "{branch} conflicts with {on} of {} in {}.",
                    pair.into.label,
                    named(&files)
                ),
            )
            .hint(
                "Merge the main tree's branch into the worktree (vcs merge_main), solve the conflict there, commit it, run the \
                 specs again, and land then.",
            ))
        }
        // git before 2.38 has no such merge
        _ => Err(fault(out.stderr.trim())),
    }
}

/// What is not committed in the tree that `files` land in, when none of it is in their way.
fn beside(git: &Git, into: &Tree, files: &[File]) -> Result<Vec<String>, ToolError> {
    let fault = |why: moqui_lib::error::Error| ToolError::new("git", format!("{}: {why}.", into.label));
    let status = git.status(&into.dir, &["--untracked-files=all"]).map_err(fault)?;
    let staged: Vec<StatusEntry> = status.entries.iter().filter(|entry| entry.staged()).cloned().collect();
    if !staged.is_empty() && !files.is_empty() {
        return Err(ToolError::new(
            "staged",
            format!(
                "Changes are staged in {}, with which git does not merge: {}.",
                into.label,
                named(&paths_of(&staged))
            ),
        )
        .hint("They are the user's: ask them to commit or unstage them."));
    }
    let hidden = told_not_to_look(git, &into.dir).map_err(fault)?;
    let there = |path: &str| into.dir.join(path).symlink_metadata();
    let (mut in_way, mut others): (Vec<String>, Vec<String>) = paths_of(&status.entries)
        .into_iter()
        .partition(|path| files.iter().any(|file| meets(path, &file.path)));
    for file in files {
        let deleted = |path: &str| files.iter().any(|one| one.after.is_none() && meets(&one.path, path));
        // git writes over a file that it ignores, and says nothing
        let unknown = file.before.is_none()
            && Path::new(&file.path).ancestors().any(|at| {
                let at = at.to_string_lossy();
                !at.is_empty() && there(&at).is_ok_and(|meta| at == file.path || !meta.is_dir()) && !deleted(&at)
            });
        let marked = hidden.contains(&file.path) && there(&file.path).is_ok();
        if (unknown || marked) && !in_way.contains(&file.path) {
            in_way.push(file.path.clone());
        }
    }
    if in_way.is_empty() {
        others.sort();
        return Ok(others);
    }
    Err(ToolError::new(
        "in_the_way",
        format!(
            "{} has files that the landing changes and that are not as they were committed there: {}.",
            into.label,
            named(&in_way)
        ),
    )
    .hint("They are the user's: ask them to commit them or take them back. No spec ran on that mix."))
}

/// Whether two paths are one, or one of them is in the other.
fn meets(one: &str, other: &str) -> bool {
    let within = |inner: &str, outer: &str| {
        let outer = outer.trim_end_matches('/');
        inner
            .strip_prefix(outer)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    within(one, other) || within(other, one)
}

/// The hooks that git runs once the files have landed, as they bring them: those after a merge, where git looks for hooks in the
/// tree itself.
fn landed_hooks(git: &Git, into: &Tree, files: &[File]) -> Result<Vec<String>, moqui_lib::error::Error> {
    let hooks = hooks_dir(git, &into.dir)?;
    let Ok(folder) = hooks.strip_prefix(&into.dir) else {
        return Ok(Vec::new());
    };
    let folder = folder.to_string_lossy().replace('\\', "/");
    let brought = |name: &str| {
        let path = format!("{}/{name}", folder.trim_start_matches("./").trim_end_matches('/'));
        // git runs none that is a plain file
        let runs = |file: &File| file.after.as_ref().is_some_and(|(mode, _)| mode != "100644");
        files.iter().any(|file| file.path == path && runs(file))
    };
    let found = MERGE.hooks.iter().filter(|name| brought(name));
    Ok(found.map(|name| format!("{name}, as this landing has it")).collect())
}

impl Landing {
    /// Whether there is anything to land.
    pub(super) fn lands(&self) -> bool {
        self.commit_count > 0
    }

    /// What was shown and is approved: a commit made since, on either side, is not it.
    pub(super) fn held(&self, message: &str) -> serde_json::Value {
        serde_json::json!({
            "root": self.pair.into.id, "into": self.on, "head": self.head,
            "branch": self.branch, "branchHead": self.branch_head, "tree": self.tree,
            "message": message, "gitRuns": self.runs,
        })
    }

    /// Make the merge commit, with the author `env` says, and answer it. One whose tree or parents are not those shown is taken
    /// back.
    ///
    /// # Errors
    ///
    /// Why there is none.
    pub(super) fn make(&self, git: &Git, env: &[(&str, String)], message: &str) -> Result<String, NotMade> {
        let dir = &self.pair.into.dir;
        // what the branch's own settings add, as a strategy that drops one side
        let options = format!("branch.{}.mergeOptions=", self.on);
        let args = [
            "-c",
            &options,
            "merge",
            "--no-ff",
            "--commit",
            "--no-squash",
            "--no-autostash",
            "--no-edit",
            "--strategy=ort",
            "-m",
            message,
            &self.branch_head,
        ];
        let said = match git.run(dir, Mode::Write, &args, env, None) {
            Ok(out) if out.success() => None,
            Ok(out) => Some(format!("{}{}", out.stdout, out.stderr).trim().to_string()),
            Err(why) => Some(why.to_string()),
        };
        let one = |name: &str| {
            let found = git.read(dir, &["rev-parse", "--verify", "--quiet", name]);
            found.map(|id| id.trim().to_string()).unwrap_or_default()
        };
        if let Some(why) = said {
            // a hook refused it, or git was stopped: the files are merged and no commit is made
            if half_done(git, dir) == Some("merge") {
                let _ = git.run(dir, Mode::Write, &["merge", "--abort"], &[], None);
            }
            let left = half_done(git, dir).is_some() || one("HEAD") != self.head;
            return Err(NotMade { why, left });
        }
        let made = one("HEAD");
        if made == self.head || one("HEAD^2") != self.branch_head {
            return Err(NotMade {
                why: "git made no merge commit of the branch".into(),
                left: made != self.head,
            });
        }
        let before = one("HEAD^1");
        if before == self.head && one("HEAD^{tree}") == self.tree {
            return Ok(made);
        }
        let back = git.run(dir, Mode::Write, &["reset", "--keep", &before], &[], None);
        let left = !back.is_ok_and(|out| out.success());
        Err(NotMade {
            why: "the merge gave other files than were shown: a hook, a setting or a commit made meanwhile changed it"
                .into(),
            left,
        })
    }
}

/// What a landing is called: `worktree of mr-mantle` and its files.
pub(super) fn told(landings: &[&Landing]) -> String {
    let each: Vec<String> = landings
        .iter()
        .map(|one| {
            format!(
                "{} into {} of {}",
                title::counted(one.commit_count, "commit"),
                one.on,
                one.pair.into.label
            )
        })
        .collect();
    each.join(" and ")
}

#[cfg(all(test, unix))]
#[path = "landing/tests.rs"]
mod tests;
