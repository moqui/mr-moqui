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
//! Parts of a tab's page that another member of the cluster rendered than the one with the tab's socket. The records of such a part
//! are watched by the member with the socket, as those of any other. Its lists stay with the member that rendered it, as neither a
//! condition nor the filter of a user leaves that: it judges them by what is written on any member and by the rights of the user as
//! they are then, and says to the member with the socket only that this part of this tab is to look ([`AwayNews`]).
//!
//! It lets them go when the tab is gone or its page has moved on, which the member with the socket says, and else when the time of a
//! watch is up. When it is gone itself, nobody could say any more what comes into them: the tabs are then told to read those parts
//! again, each at a random moment within a minute ([`Watches::renderer_gone`]).

use std::collections::VecDeque;
use std::sync::Arc;

use moqui_lib::sync::lock;

use super::lists::Silent;
use super::news::ScopeNews;
use super::read::Seen;
use super::tabs::{TabKey, Tabs, WatchSet, Why};
use super::{now, Part, Watches};

/// How long news of a part are kept that is still on its way from the member that rendered it, in milliseconds, and how many.
const EARLY: u64 = 30_000;
const EARLY_NEWS: usize = 1_000;

/// A part of a tab's page, as one member names it to another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AwayPart {
    pub key: TabKey,
    pub scope: Arc<str>,
    pub load: u64,
}

impl AwayPart {
    #[must_use]
    pub fn of(part: &Part) -> Self {
        Self {
            key: part.key.clone(),
            scope: Arc::clone(&part.scope),
            load: part.load,
        }
    }
}

/// What the member with the lists of a part says of it: no list, no row and not why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AwayNews {
    pub part: AwayPart,
    /// Something in them changed, by another than the tab, or by a request of the tab itself.
    pub changed: bool,
    pub own: bool,
    /// They are watched no more: the part is to be read again.
    pub lapsed: bool,
    /// The documents whose own saves changed something in them.
    pub documents: Vec<Arc<str>>,
}

/// The member that rendered a part and has its lists, and which run of it: one that was started again has none of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Renderer {
    pub member: Arc<str>,
    pub run: Arc<str>,
}

/// What there is to say to other members, each with its id.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct AwayWord {
    /// To those with the sockets of tabs whose parts have their lists here.
    pub news: Vec<(Arc<str>, AwayNews)>,
    /// To those that have lists of tabs with sockets here: parts that are gone.
    pub left: Vec<(Arc<str>, AwayPart)>,
}

impl AwayWord {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.news.is_empty() && self.left.is_empty()
    }
}

/// What waits to be said, and what came before the part that it is of.
#[derive(Default)]
pub(super) struct Away {
    word: AwayWord,
    early: VecDeque<(u64, Renderer, AwayNews)>,
}

impl Away {
    /// Say `scopes`, the news of the tab `key`, to the member `home`, which has its socket.
    pub(super) fn say(&mut self, home: &Arc<str>, key: &TabKey, scopes: Vec<ScopeNews>) {
        let news = scopes.into_iter().map(|news| AwayNews {
            part: AwayPart {
                key: key.clone(),
                scope: news.scope,
                load: news.load,
            },
            changed: news.changed,
            own: news.own,
            lapsed: news.lapsed,
            documents: news.documents,
        });
        self.word.news.extend(news.map(|news| (Arc::clone(home), news)));
    }

    /// Say to the member that rendered `set`, of the tab `key`, that it is gone.
    pub(super) fn say_left(&mut self, set: &WatchSet, key: &TabKey) {
        if let Some(renderer) = &set.renderer {
            let part = AwayPart {
                key: key.clone(),
                scope: Arc::clone(&set.scope),
                load: set.load,
            };
            self.word.left.push((Arc::clone(&renderer.member), part));
        }
    }

    pub(super) fn bytes(&self) -> usize {
        self.word.news.capacity() * std::mem::size_of::<(Arc<str>, AwayNews)>()
            + self.word.left.capacity() * std::mem::size_of::<(Arc<str>, AwayPart)>()
            + self.early.capacity() * std::mem::size_of::<(u64, Renderer, AwayNews)>()
    }
}

/// What became of what another member said.
enum Heard {
    Taken,
    /// The page has moved on, or the tab is gone.
    Late,
    /// The part is not one that the member rendered.
    Refused,
    /// The part is not here yet.
    Early(AwayNews),
}

impl Tabs {
    fn hear(&mut self, from: &Renderer, one: AwayNews, now: u64) -> Heard {
        let AwayPart { key, scope, load } = &one.part;
        let Some(place) = self.find(key) else {
            if !one.lapsed {
                self.away.word.left.push((Arc::clone(&from.member), one.part));
            }
            return Heard::Late;
        };
        let set = self.set_of(place, scope);
        let Some((set, held)) = set.and_then(|set| Some((set, self.sets.get_mut(set)?))) else {
            return self.not_here(place, one);
        };
        if held.load != *load {
            return if held.load > *load {
                Heard::Late
            } else {
                self.not_here(place, one)
            };
        }
        if held.renderer.as_ref() != Some(from) {
            return Heard::Refused;
        }
        if one.lapsed {
            // it has let go of them itself
            held.renderer = None;
            self.end_soon(set, now);
            return Heard::Taken;
        }
        held.told |= one.changed;
        let mut news = ScopeNews::of(scope, *load);
        (news.changed, news.own) = (one.changed, one.own);
        news.documents = one.documents;
        if let Some(tab) = self.tabs.get_mut(place) {
            match tab.news.get_mut(&news.scope) {
                Some(before) => before.join(news),
                None => drop(tab.news.insert(Arc::clone(&news.scope), news)),
            }
        }
        Heard::Taken
    }

    /// Of a part that the tab at `place` has no watches for: it may come, or the page has left it.
    fn not_here(&self, place: u32, one: AwayNews) -> Heard {
        if self.has_left(place, &one.part.scope, one.part.load) {
            Heard::Late
        } else {
            Heard::Early(one)
        }
    }
}

impl Watches {
    /// Watch the lists of `seen`, which this member read for `part`, for the member `home`, which has the tab's socket: what there
    /// is to say of them goes there ([`Self::take_away`]). False when none are held.
    pub fn register_for(&self, home: &str, part: Part, seen: Seen) -> bool {
        !seen.lists.is_empty() && self.register_as(part, seen, Some(Arc::from(home)), None)
    }

    /// Register what `renderer` read for a tab whose socket is here, and whose lists it has.
    pub fn register_from(&self, renderer: Renderer, part: Part, seen: Seen) -> bool {
        let named = AwayPart::of(&part);
        let is_held = self.register_as(part, seen, None, Some(renderer.clone()));
        let early = self.with_tabs(|tabs| {
            if !is_held {
                let left = (Arc::clone(&renderer.member), named);
                tabs.away.word.left.push(left);
                return Vec::new();
            }
            let is_of_it = |(_, from, one): &(u64, Renderer, AwayNews)| one.part == named && *from == renderer;
            let early = std::mem::take(&mut tabs.away.early);
            let (of_it, others): (VecDeque<_>, VecDeque<_>) = early.into_iter().partition(is_of_it);
            tabs.away.early = others;
            of_it.into_iter().map(|(_, _, one)| one).collect()
        });
        if !early.is_empty() {
            self.hear_away(&renderer, early);
        }
        is_held
    }

    /// Take what the member that `from` names says of parts whose lists it has. Answers how many of them it did not render: those
    /// are refused.
    pub fn hear_away(&self, from: &Renderer, news: Vec<AwayNews>) -> usize {
        let now = now();
        let (refused, lost) = self.with_tabs(|tabs| {
            let (mut refused, mut lost) = (0, 0);
            for one in news {
                match tabs.hear(from, one, now) {
                    Heard::Taken | Heard::Late => {}
                    Heard::Refused => refused += 1,
                    Heard::Early(one) => {
                        let early = &mut tabs.away.early;
                        early.retain(|(at, ..)| at + EARLY > now);
                        if early.len() >= EARLY_NEWS {
                            early.pop_front();
                            lost += 1;
                        }
                        early.push_back((now, from.clone(), one));
                    }
                }
            }
            (refused, lost)
        });
        self.lists.count_silent(Silent::Limit, lost);
        self.wake();
        refused
    }

    /// Take what there is to say to other members: for the host's turn, after [`Self::take_news`].
    #[must_use]
    pub fn take_away(&self) -> AwayWord {
        std::mem::take(&mut lock(&self.tabs).away.word)
    }

    /// The member `home` says that the tabs with their sockets there show `parts` no more: their lists here go.
    pub fn let_go(&self, home: &str, parts: &[AwayPart]) {
        self.with_tabs(|tabs| {
            for AwayPart { key, scope, load } in parts {
                let Some(place) = tabs.find(key) else {
                    continue;
                };
                let is_there = tabs
                    .tabs
                    .get(place)
                    .is_some_and(|tab| tab.home.as_deref() == Some(home));
                let set = tabs.set_of(place, scope).filter(|_| is_there);
                let is_it = |set: &u32| tabs.sets.get(*set).is_some_and(|held| held.load == *load);
                if let Some(set) = set.filter(is_it) {
                    tabs.take_set(set, &self.index);
                }
            }
        });
    }

    /// The member `home` is gone: nobody has the sockets of its tabs, and what is held here for them goes.
    pub fn home_gone(&self, home: &str) {
        self.with_tabs(|tabs| tabs.remove_tabs(&self.index, |tab| tab.home.as_deref() == Some(home)));
    }

    /// The member `member` is gone, or with `run` every run of it but that one: what it had of the lists of tabs with sockets here
    /// nobody has. Each of those parts is to be read again, at a random moment within a minute.
    pub fn renderer_gone(&self, member: &str, run: Option<&str>) {
        let is_gone = |of: &Renderer| *of.member == *member && run.is_none_or(|run| *of.run != *run);
        let is_any = self.with_tabs(|tabs| {
            let gone = tabs
                .sets
                .iter()
                .filter(|(_, held)| held.renderer.as_ref().is_some_and(is_gone));
            let gone: Vec<(u32, Why)> = gone.map(|(set, _)| (set, Why::Renderer)).collect();
            tabs.end_later(&gone, now());
            !gone.is_empty()
        });
        if is_any {
            self.wake();
        }
    }
}
