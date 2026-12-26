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
//! What an activity said when a link to it was made or last confirmed (plans/Dev-HEMP.md §3.3): the sentence of its
//! link's pin, looked for in the git history of the story's file. The versions of the file are read the newest first until
//! each pin wanted is found, at most [`MOST_VERSIONS`] of them; where the activity or its file was moved or renamed, the
//! search goes on in the file it came from (`was`). It is read when the changed links' dialog opens ([`super::changed`]),
//! never for a list. A root with no git, or a sentence never committed, has none, and the dialog says so.

use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};

use moqui_devkit::hemp::pin::Said;
use moqui_devkit::hemp::Reference;
use moqui_lib::xml_edit::OutlineNode;

use super::pins::Place;
use super::{find_id, outline_of, qualified};
use crate::roots::RootKind;
use crate::workspace::Context;

/// The most versions of story files that are read for the pins of one activity.
pub(crate) const MOST_VERSIONS: usize = 60;

/// A version of a file: its commit and when that was made (ISO-8601).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Version {
    pub commit: String,
    pub date: String,
}

/// The history of the HEMP files: the roots' git ([`Git`]), or a test's.
pub(crate) trait History {
    /// The versions of `file`, the newest first, at most `most`; none for a file with no history.
    fn versions(&self, file: &Place, most: usize) -> Vec<Version>;
    /// The text of `file` at `commit`, `None` when it was not there.
    fn text(&self, file: &Place, commit: &str) -> Option<String>;
}

/// The history of the roots that are git repositories; a worktree has its own branch's.
pub(crate) struct Git<'a>(pub &'a Context);

impl Git<'_> {
    fn read(&self, file: &Place, args: &[&str]) -> Option<String> {
        let root = self.0.root(&file.root_id).ok()?;
        if root.kind != RootKind::Git {
            return None;
        }
        self.0
            .git()
            .read(&root.path, args)
            .map_err(|err| tracing::warn!("HEMP: the history of {} was not read: {err}", file.relative))
            .ok()
    }
}

impl History for Git<'_> {
    fn versions(&self, file: &Place, most: usize) -> Vec<Version> {
        let most = most.to_string();
        self.read(
            file,
            &[
                "log",
                "-n",
                &most,
                // not the commits that removed it: there is no text of it there
                "--diff-filter=d",
                "--format=%H%x09%cI",
                "--",
                &file.relative,
            ],
        )
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .map(|(commit, date)| Version {
            commit: commit.to_string(),
            date: date.to_string(),
        })
        .collect()
    }

    fn text(&self, file: &Place, commit: &str) -> Option<String> {
        self.read(file, &["show", &format!("{commit}:{}", file.relative)])
    }
}

/// What an activity said, and the version that said it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Earlier {
    pub said: Said,
    pub version: Version,
}

/// Where `node`, an activity in a story file of `component` with the outline `outline`, was before it was moved or
/// renamed, the newest first: its own earlier references, then its file's.
fn earlier_places(outline: &OutlineNode, node: &OutlineNode, component: &str) -> Vec<Reference> {
    let of = |at: &OutlineNode| -> Vec<Reference> {
        let mut was: Vec<Reference> = at
            .attr("was")
            .unwrap_or_default()
            .split_whitespace()
            .filter_map(|written| qualified(written, component))
            .collect();
        was.reverse();
        was
    };
    let id = node.attr("id").map(str::to_string);
    let mut found = of(node);
    found.extend(of(outline).into_iter().map(|file| Reference { id: id.clone(), ..file }));
    found
}

/// What the activity `activity` said for each of the pins `wanted`, by pin, from at most `most` versions of the files it
/// is and was in; `locate` is where a story's file is. A pin that no version read has is not in the answer.
pub(crate) fn find(
    history: &dyn History,
    locate: &dyn Fn(&Reference) -> Option<Place>,
    activity: &Reference,
    wanted: &BTreeSet<String>,
    most: usize,
) -> BTreeMap<String, Earlier> {
    let mut found = BTreeMap::new();
    let mut left = most;
    let mut seen: HashSet<Reference> = HashSet::from([activity.clone()]);
    let mut places = VecDeque::from([activity.clone()]);
    while let Some(at) = places.pop_front() {
        let (Some(file), Some(id)) = (locate(&at), at.id.as_deref()) else {
            continue;
        };
        for version in history.versions(&file, left) {
            if left == 0 || wanted.iter().all(|pin| found.contains_key(pin)) {
                return found;
            }
            left -= 1;
            let Some(outline) = history
                .text(&file, &version.commit)
                .and_then(|text| outline_of(&text).ok())
            else {
                continue;
            };
            let Some(node) = find_id(&outline, id).filter(|node| node.name == "activity") else {
                continue;
            };
            let said = Said::of_outline(node);
            let pin = said.pin();
            if wanted.contains(&pin) {
                found.entry(pin).or_insert(Earlier { said, version });
            }
            for place in earlier_places(&outline, node, &file.component) {
                if seen.insert(place.clone()) {
                    places.push_back(place);
                }
            }
        }
    }
    found
}

#[cfg(test)]
#[path = "earlier_tests.rs"]
mod tests;
