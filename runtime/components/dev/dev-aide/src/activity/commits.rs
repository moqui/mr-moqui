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

//! The commits that name each activity (plans/archive/Dev-HEMP.md H21, §3.5): the `Activity:` lines of every root's
//! history, read from the whole lines of each message's body ([`crate::git::activity_lines`]). The log is read once per
//! root, at most [`MAX_COMMITS`] commits from HEAD, and kept until HEAD moves; only the commits that name an activity
//! are kept. A list on a story row: the trace never walks it and no state depends on it.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use moqui_lib::sync::lock;
use serde::Serialize;

use crate::git::{activity_lines, Commit, Git};

/// The most commits of a root's history read, from HEAD.
pub(crate) const MAX_COMMITS: usize = 2000;
/// The most bytes of a root's log read.
const MAX_BYTES: usize = 16 << 20;

/// The format of the log the activities are read from: a commit's id, short id, author, email, date (and its seconds),
/// subject and body, the fields split by US and the commits by RS.
pub(crate) const ACTIVITY_LOG_FORMAT: &str = "--format=%H%x1f%h%x1f%an%x1f%ae%x1f%aI%x1f%at%x1f%s%x1f%b%x1e";

/// The arguments of the log of a root's history: at most `max` commits from HEAD.
#[must_use]
pub(crate) fn log_args(max: usize) -> Vec<String> {
    vec![
        "log".to_string(),
        "--no-color".to_string(),
        // a signed commit's check would put gpg's output in the record
        "--no-show-signature".to_string(),
        format!("--max-count={max}"),
        ACTIVITY_LOG_FORMAT.to_string(),
        "HEAD".to_string(),
    ]
}

/// A commit and the activities it names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Named {
    pub commit: Commit,
    /// The author date in seconds, to sort the commits of several roots.
    pub time: i64,
    pub activities: Vec<String>,
}

/// The commits of a log in [`ACTIVITY_LOG_FORMAT`] that name an activity, and how many commits it had; with `cut`, the
/// output ended early and its last record is left out.
#[must_use]
pub(crate) fn parse_activity_log(out: &str, cut: bool) -> (Vec<Named>, usize) {
    let mut records: Vec<&str> = out
        .split('\u{1e}')
        .map(|record| record.trim_start_matches(['\n', '\r']))
        .filter(|record| !record.is_empty())
        .collect();
    if cut {
        records.pop();
    }
    let count = records.len();
    let named = records
        .into_iter()
        .filter_map(|record| {
            let fields: Vec<&str> = record.splitn(8, '\u{1f}').collect();
            let [id, short_id, author_name, author_email, date, time, subject, body] = fields[..] else {
                return None;
            };
            let activities = activity_lines(&format!("{subject}\n{body}"));
            (!activities.is_empty()).then(|| Named {
                commit: Commit {
                    id: id.to_string(),
                    short_id: short_id.to_string(),
                    author_name: author_name.to_string(),
                    author_email: author_email.to_string(),
                    date: date.to_string(),
                    subject: subject.to_string(),
                },
                time: time.trim().parse().unwrap_or(0),
                activities,
            })
        })
        .collect();
    (named, count)
}

/// A repository's commits that name an activity, as read at a HEAD.
#[derive(Clone, Debug)]
struct Read {
    named: Arc<Vec<Named>>,
    truncated: bool,
}

/// The reads by repository (its common git directory, which a worktree shares) and HEAD's commit: a root and its
/// worktrees at one HEAD share a read, and a HEAD that moves is read again.
fn read_by_head() -> &'static Mutex<HashMap<(PathBuf, String), Read>> {
    static READ: OnceLock<Mutex<HashMap<(PathBuf, String), Read>>> = OnceLock::new();
    READ.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The most reads kept: a repository's older HEADs are dropped past it.
const MAX_READS: usize = 64;

/// The commits of the root at `path` that name an activity, read once for its repository and HEAD; and whether its
/// history was longer than was read. A root with no commit has none.
pub(crate) fn of_root(git: &Git, path: &Path) -> (Arc<Vec<Named>>, bool) {
    let parsed = git
        .read(
            path,
            &["rev-parse", "--path-format=absolute", "--git-common-dir", "HEAD"],
        )
        .unwrap_or_default();
    let mut lines = parsed.lines().map(str::trim);
    let (Some(common), Some(head)) = (lines.next(), lines.next()) else {
        return (Arc::new(Vec::new()), false);
    };
    if head.is_empty() {
        return (Arc::new(Vec::new()), false);
    }
    let key = (PathBuf::from(common), head.to_string());
    if let Some(read) = lock(read_by_head()).get(&key) {
        return (Arc::clone(&read.named), read.truncated);
    }
    let args = log_args(MAX_COMMITS);
    let argv: Vec<&str> = args.iter().map(String::as_str).collect();
    let (named, truncated) = match git.read_capped(path, &argv, MAX_BYTES) {
        Ok((output, cut)) if output.success() || cut => {
            let (named, count) = parse_activity_log(&output.stdout, cut);
            (named, cut || count >= MAX_COMMITS)
        }
        Ok((output, _)) => {
            tracing::error!(
                "The activities' commits: git log in {} failed: {}",
                path.display(),
                output.stderr.trim()
            );
            (Vec::new(), false)
        }
        Err(err) => {
            tracing::error!("The activities' commits: git log in {} failed: {err}", path.display());
            (Vec::new(), false)
        }
    };
    let named = Arc::new(named);
    let mut reads = lock(read_by_head());
    // a repository keeps only its newest read
    reads.retain(|(common, _), _| common != &key.0);
    if reads.len() >= MAX_READS {
        reads.clear();
    }
    reads.insert(
        key,
        Read {
            named: Arc::clone(&named),
            truncated,
        },
    );
    (named, truncated)
}

/// A commit as a story row lists it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Listed {
    pub id: String,
    pub short_id: String,
    pub subject: String,
    pub author_name: String,
    pub author_email: String,
    pub date: String,
    /// The root it was read from.
    pub root: String,
    #[serde(skip)]
    time: i64,
}

/// The commits that name each activity `wanted` accepts, over every root's (`label`, commits), each commit once per
/// activity (a worktree shares its root's history), newest first by author date across the roots.
#[must_use]
pub(crate) fn by_activity(
    roots: &[(String, Arc<Vec<Named>>)],
    wanted: &dyn Fn(&str) -> bool,
) -> BTreeMap<String, Vec<Listed>> {
    let mut found: BTreeMap<String, Vec<Listed>> = BTreeMap::new();
    for (label, named) in roots {
        for each in named.iter() {
            for activity in each.activities.iter().filter(|activity| wanted(activity)) {
                let listed = found.entry(activity.clone()).or_default();
                if !listed.iter().any(|have| have.id == each.commit.id) {
                    listed.push(Listed {
                        id: each.commit.id.clone(),
                        short_id: each.commit.short_id.clone(),
                        subject: each.commit.subject.clone(),
                        author_name: each.commit.author_name.clone(),
                        author_email: each.commit.author_email.clone(),
                        date: each.commit.date.clone(),
                        root: label.clone(),
                        time: each.time,
                    });
                }
            }
        }
    }
    for listed in found.values_mut() {
        listed.sort_by_key(|listed| std::cmp::Reverse(listed.time));
    }
    found
}

#[cfg(test)]
#[path = "commits_tests.rs"]
mod tests;
