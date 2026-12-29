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
//! What an activity said when a link to it was made or last confirmed (plans/archive/Dev-HEMP.md §3.3): the sentence of
//! its link's pin, looked for in the git history of the story's file. The versions of the file are read the newest
//! first until each pin wanted is found, at most [`MOST_VERSIONS`] of them, what a merge wrote and what one left out
//! too; where the activity or its file was moved or renamed, as the file on disk or a version says (`was`), the search
//! goes on in the file it came from. It is read when the changed links' dialog opens ([`super::changed`]), never for a
//! list. A root with no git, or a sentence never committed, has none, and the dialog says so.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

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
    /// The versions of `file`, the newest first, at most `most`, on every branch merged into the present one; none for a
    /// file with no history.
    fn versions(&self, file: &Place, most: usize) -> Vec<Version>;
    /// The text of `file` at `commit`, `None` when it was not there.
    fn text(&self, file: &Place, commit: &str) -> Option<String>;
}

/// The history of the roots that are git repositories; a worktree has its own branch's.
pub(crate) struct Git<'a> {
    context: &'a Context,
    /// What was read, by root and command: the activities of one dialog are mostly of one story.
    known: RefCell<HashMap<(String, String), Result<String, String>>>,
}

impl<'a> Git<'a> {
    pub(crate) fn new(context: &'a Context) -> Self {
        Self {
            context,
            known: RefCell::new(HashMap::new()),
        }
    }

    /// What git answers to `args` in the root of `file`, asked once.
    fn read(&self, file: &Place, args: &[&str]) -> Result<String, String> {
        let key = (file.root_id.clone(), args.join(" "));
        if let Some(known) = self.known.borrow().get(&key) {
            return known.clone();
        }
        let root = self.context.root(&file.root_id).map_err(|err| err.to_string());
        let found = root.and_then(|root| {
            let read = self.context.git().read(&root.path, args);
            read.map_err(|err| err.to_string())
        });
        self.known.borrow_mut().insert(key, found.clone());
        found
    }
}

impl History for Git<'_> {
    fn versions(&self, file: &Place, most: usize) -> Vec<Version> {
        if !matches!(self.context.root(&file.root_id), Ok(root) if root.kind == RootKind::Git) {
            return Vec::new();
        }
        let most = most.to_string();
        let args = [
            "log",
            "-n",
            &most,
            // a sentence that a merge wrote, or one of a branch whose merge took the other side's, is history too: git
            // leaves both out of the log of a path by default. A merge that only took one side says nothing new, and
            // with many branches such merges would use up the versions that are read
            "--full-history",
            "--simplify-merges",
            "--date-order",
            "--format=%H%x09%cI",
            "--",
            &file.relative,
        ];
        self.read(file, &args)
            .map_err(|err| tracing::warn!("HEMP: the history of {} was not read: {err}", file.relative))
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
        // it fails for a commit that removed the file, which is no fault
        self.read(file, &["show", &format!("{commit}:{}", file.relative)])
            .map_err(|err| tracing::debug!("HEMP: {} at {commit} was not read: {err}", file.relative))
            .ok()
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

/// A file whose versions are read: its place, the id the activity has in it, and the versions left, the newest first.
struct Look {
    file: Place,
    id: String,
    versions: VecDeque<Version>,
    /// The activity was in it, in a version read or as it is on disk.
    seen: bool,
}

/// What the activity `activity` said for each of the pins `wanted`, by pin, from at most `most` versions of the files it
/// is and was in; `story` is its story as it is on disk, and `locate` where a story's file is. A file's versions from
/// before the activity was in it are read last: what it said then is in the file it came from. A pin that no version read
/// has is not in the answer.
pub(crate) fn find(
    history: &dyn History,
    locate: &dyn Fn(&Reference) -> Option<Place>,
    activity: &Reference,
    story: Option<&OutlineNode>,
    wanted: &BTreeSet<String>,
    most: usize,
) -> BTreeMap<String, Earlier> {
    let mut found = BTreeMap::new();
    let mut left = most;
    let mut known: HashSet<Reference> = HashSet::from([activity.clone()]);
    let mut places = VecDeque::from([(activity.clone(), false)]);
    let on_disk = story.and_then(|story| Some((story, find_id(story, activity.id.as_deref()?)?)));
    if let Some((story, node)) = on_disk {
        places[0].1 = true;
        let earlier = earlier_places(story, node, activity.component.as_deref().unwrap_or_default());
        places.extend(
            earlier
                .into_iter()
                .filter(|place| known.insert(place.clone()))
                .map(|place| (place, false)),
        );
    }
    let mut later: VecDeque<Look> = VecDeque::new();
    loop {
        let look = match places.pop_front() {
            Some((at, seen)) => locate(&at).zip(at.id).map(|(file, id)| Look {
                versions: history.versions(&file, left).into(),
                file,
                id,
                seen,
            }),
            None => match later.pop_front() {
                Some(look) => Some(look),
                None => return found,
            },
        };
        let Some(mut look) = look else {
            continue;
        };
        while let Some(version) = look.versions.pop_front() {
            if left == 0 || wanted.iter().all(|pin| found.contains_key(pin)) {
                return found;
            }
            left -= 1;
            let Some(outline) = history
                .text(&look.file, &version.commit)
                .and_then(|text| outline_of(&text).ok())
            else {
                continue;
            };
            let Some(node) = find_id(&outline, &look.id).filter(|node| node.name == "activity") else {
                if look.seen && !(places.is_empty() && later.is_empty()) {
                    later.push_back(look);
                    break;
                }
                continue;
            };
            look.seen = true;
            let said = Said::of_outline(node);
            let pin = said.pin();
            if wanted.contains(&pin) {
                found.entry(pin).or_insert(Earlier { said, version });
            }
            for place in earlier_places(&outline, node, &look.file.component) {
                if known.insert(place.clone()) {
                    places.push_back((place, false));
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "earlier_tests.rs"]
mod tests;
