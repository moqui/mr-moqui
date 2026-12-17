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

//! The tools of screens the agent is not on, for `find_tools` and `discover`: those of the screen index
//! ([`moqui_core::screen::index`]) that match words, with the paths to go to. The index is in memory and names each
//! screen's tools, so a search with no match asks nothing more; only the best few screens are then asked what this user
//! and agent may run there ([`screen_tool::entries`]).

use std::sync::Arc;

use super::catalog::{Catalog, Entry};
use super::discover::{query_of, score, Judge, Place, Reach};
use super::screen_tool::ScreenBinding;
use super::ToolPolicy;
use moqui_core::context::ExecutionContextFactory;
use moqui_core::screen::index::{is_built, screen_index, ScreenIndex};

/// The most screens with tools for the user that one search reads, and the most it asks: those that refuse the user take
/// none of the places of those that do not.
const OFFERING: usize = 12;
const ASKED: usize = 50;
/// The most screens named for a tool.
const PATHS: usize = 3;

/// A tool of screens the user may open.
pub(super) struct Found {
    pub entry: Entry,
    /// The screens that have it, at most [`PATHS`].
    pub paths: Vec<String>,
    pub score: i64,
}

/// Who asks, and where the screens are.
pub(super) struct Search<'a> {
    pub factory: &'a Arc<ExecutionContextFactory>,
    pub place: Place<'a>,
    pub policy: &'a ToolPolicy,
    pub role_groups: &'a [String],
}

impl<'a> Search<'a> {
    /// The search of the agent `judge` bounds; None for one that may not go to a screen and run the tools it has there.
    pub fn of(judge: &Judge<'a>, factory: &'a Arc<ExecutionContextFactory>, place: Place<'a>) -> Option<Self> {
        judge.searches_screens().then_some(Self {
            factory,
            place,
            policy: judge.policy,
            role_groups: judge.role_groups,
        })
    }
}

impl Search<'_> {
    /// Whether a search reads no screen first.
    pub fn ready(&self) -> bool {
        is_built(self.factory, self.place.root, self.place.top)
    }

    fn index(&self) -> Option<Arc<ScreenIndex>> {
        screen_index(self.factory, self.place.root, self.place.top)
            .map_err(|error| tracing::error!("the screen index for the screens' tools could not be built: {error}"))
            .ok()
    }

    /// The tools on the screen at `path` that this user and agent may run.
    pub fn of_screen(&self, path: &str) -> Vec<Entry> {
        let Some(page) = ScreenBinding::new(path, &std::collections::BTreeMap::new()) else {
            return Vec::new();
        };
        let offered = Catalog::default().with_screens(self.factory, [&page], self.policy, self.role_groups);
        offered.entries.into_iter().filter(|entry| entry.allowed).collect()
    }

    /// The tools that match `text`, best first, at most `limit`; with no words, the first ones. Each is named once, with
    /// the screens that have it. One that `known` says the caller has already takes no place.
    pub fn matching(&self, text: &str, limit: usize, known: impl Fn(&str) -> bool) -> Vec<Found> {
        let Some(index) = self.index().filter(|_| limit > 0) else {
            return Vec::new();
        };
        let query = query_of(text);
        let whole = text.trim().to_lowercase();
        if query.is_empty() && !whole.is_empty() {
            return Vec::new();
        }
        let reach = Reach::now();
        let mut hits: Vec<(i64, &str, &str)> = Vec::new();
        for screen in index.screens.iter().filter(|screen| !screen.tools.is_empty()) {
            if !self.place.within(&screen.path) || !reach.to(&screen.user_groups) {
                continue;
            }
            for tool in screen.tools.iter().filter(|tool| !known(&tool.name)) {
                let about = format!("{} {}", tool.description, screen.title);
                let found = score(&query, &whole, &tool.name, &tool.title, &about);
                if found > 0 || query.is_empty() {
                    hits.push((found, &screen.path, &tool.name));
                }
            }
        }
        // stable, so the menu's order decides between equals
        hits.sort_by_key(|(score, ..)| std::cmp::Reverse(*score));
        let mut asked: Vec<(&str, Vec<Entry>)> = Vec::new();
        let mut out: Vec<Found> = Vec::new();
        for (score, path, name) in hits {
            let at = out.iter().position(|found| found.entry.name == name);
            if at.is_none() && out.len() >= limit {
                continue;
            }
            let before = asked.iter().position(|(one, _)| *one == path);
            let offering = || asked.iter().filter(|(_, tools)| !tools.is_empty()).count();
            let full = before.is_none() && (asked.len() >= ASKED || offering() >= OFFERING);
            if full || at.is_some_and(|at| out[at].paths.len() >= PATHS) {
                continue;
            }
            let here = before.unwrap_or_else(|| {
                asked.push((path, self.of_screen(path)));
                asked.len() - 1
            });
            let Some(entry) = asked[here].1.iter().find(|entry| entry.name == name) else {
                continue;
            };
            match at {
                Some(at) => out[at].paths.push(path.to_string()),
                None => out.push(Found {
                    entry: entry.clone(),
                    paths: vec![path.to_string()],
                    score,
                }),
            }
        }
        out
    }
}
