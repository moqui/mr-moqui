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

//! The lists of the watches that stand with no tab ([`super::standing`]): of a row that comes into one, leaves it or moves in it the
//! keeper of the watch is told as a tab would be, by the same rules. So what there is to say waits until it is known that the
//! user of the watch may hear of it, as [`super::grounds`] has it.
//!
//! When what the lists were read by holds no more, or they are held for as long as a page is watched at most, they go, and the
//! keeper is told to look again: a look holds the lists anew, by the rights of then. That is said as to a tab: at a random
//! moment within a minute, and for the filters of one watch once a minute at most.

use std::collections::hash_map::RandomState;
use std::collections::{BTreeSet, HashMap};
use std::hash::BuildHasher;
use std::sync::Arc;

use moqui_lib::sync::{lock, read as read_lock};

use super::facet::List;
use super::lists::{Basis, Hold, Silent};
use super::news::Change;
use super::ring::{Mark, Record};
use super::standing::{told, NewsOf, StandingNews};
use super::tabs::{Batch, GROUNDS_AGAIN, LAST_END, RIGHTS_AGAIN};
use super::{now, read, Watches, Why, ENDS_SOON};

/// The news of one watch that are told apart while they wait; of more it is only counted how many.
const APART: usize = 100;
/// The looks at one watch of which news may wait at a time.
const LOOKS: usize = 8;

/// The lists that a render read, for a watch that stands ([`Watches::stand_lists`]). They go with this when none takes them.
#[derive(Debug, Default)]
pub struct HeldLists {
    lists: Vec<Hold>,
    basis: Option<Basis>,
}

impl HeldLists {
    pub(super) fn of(seen: &mut read::Seen) -> Self {
        Self {
            lists: std::mem::take(&mut seen.lists),
            basis: seen.basis.take(),
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.lists.is_empty()
    }
}

/// The lists of one watch.
struct Page {
    lists: Vec<Hold>,
    basis: Arc<Basis>,
    /// When they go, and whether that is as what they were read by holds no more.
    ends: u64,
    is_gone: bool,
}

/// What came of the lists of one look, until it is known whether it may be said. That goes by what this look read by, also when
/// the watch was looked at again since: what it found is in the screen then, and who made it is still to be told.
struct Heard {
    basis: Arc<Basis>,
    waits: Option<Batch<Vec<StandingNews>>>,
    /// What came since the last turn.
    fresh: Option<Vec<StandingNews>>,
}

#[derive(Default)]
pub(super) struct Pages {
    by_watch: HashMap<Arc<str>, Page>,
    by_list: HashMap<u64, Vec<Arc<str>>>,
    ends: BTreeSet<(u64, Arc<str>)>,
    /// What is still to be said to each, by the looks it is of.
    heard: HashMap<Arc<str>, Vec<Heard>>,
    /// When the keeper was last told to look at each again, for the while that this counts.
    ended: HashMap<Arc<str>, u64>,
}

impl Pages {
    fn put(&mut self, watch: &Arc<str>, page: Page) {
        for hold in &page.lists {
            self.by_list.entry(hold.list.key).or_default().push(Arc::clone(watch));
        }
        self.ends.insert((page.ends, Arc::clone(watch)));
        self.by_watch.insert(Arc::clone(watch), page);
    }

    /// Let go of the lists of `watch`.
    fn remove(&mut self, watch: &str) {
        let Some((watch, page)) = self.by_watch.remove_entry(watch) else {
            return;
        };
        for hold in &page.lists {
            if let Some(watches) = self.by_list.get_mut(&hold.list.key) {
                watches.retain(|one| *one != watch);
                if watches.is_empty() {
                    self.by_list.remove(&hold.list.key);
                }
            }
        }
        self.ends.remove(&(page.ends, watch));
    }

    /// `watch` stands no more.
    pub(super) fn forget(&mut self, watch: &str) {
        self.remove(watch);
        self.heard.remove(watch);
        self.ended.remove(watch);
    }

    /// Leave a change for `watch`, which has a list that it is of. False when what was heard of an earlier look goes for it.
    fn tell(&mut self, watch: &Arc<str>, key: Option<u64>, change: &Arc<Change>, at: i64) -> bool {
        let Some(page) = self.by_watch.get(watch).filter(|page| !page.is_gone) else {
            return true;
        };
        let looks = self.heard.entry(Arc::clone(watch)).or_default();
        if looks.last().is_none_or(|last| !Arc::ptr_eq(&last.basis, &page.basis)) {
            looks.push(Heard {
                basis: Arc::clone(&page.basis),
                waits: None,
                fresh: None,
            });
        }
        let is_over = looks.len() > LOOKS;
        if is_over {
            looks.remove(0);
        }
        if let Some(heard) = looks.last_mut() {
            let fresh = heard.fresh.get_or_insert_default();
            let is_full = fresh.len() >= APART;
            let is_same = |last: &&mut StandingNews| is_full || (last.key == key && last.change == *change);
            match fresh.iter_mut().rev().find(is_same) {
                Some(last) => last.times += 1,
                None => fresh.push(told(watch, NewsOf::List, key, change, at)),
            }
        }
        !is_over
    }

    fn with_list(&self, is_it: impl Fn(&List) -> bool) -> Vec<Arc<str>> {
        let has = |page: &Page| page.lists.iter().any(|hold| is_it(&hold.list));
        let watches = self.by_watch.iter().filter(|(_, page)| has(page));
        watches.map(|(watch, _)| Arc::clone(watch)).collect()
    }

    /// The lists of those go that `why` finds were read by what holds no more, each at its time.
    fn end_later(&mut self, why: impl Fn(&Basis) -> Option<Why>, now: u64) {
        let random = RandomState::new();
        for (watch, page) in self.by_watch.iter_mut().filter(|(_, page)| !page.is_gone) {
            let Some(why) = why(&page.basis) else {
                continue;
            };
            let again = match why {
                Why::Rights => RIGHTS_AGAIN,
                Why::Grounds | Why::Unsaid | Why::Renderer | Why::Gap => GROUNDS_AGAIN,
            };
            let at = now + random.hash_one(watch) % (LAST_END + 1);
            let at = self.ended.get(watch).map_or(at, |last| at.max(last + again));
            self.ends.remove(&(page.ends, Arc::clone(watch)));
            (page.ends, page.is_gone) = (at, true);
            self.ends.insert((at, Arc::clone(watch)));
        }
    }

    /// Let go of what ends now. Answers the watches that it was of.
    fn end(&mut self, now: u64) -> Vec<Arc<str>> {
        let mut gone = Vec::new();
        while self.ends.first().is_some_and(|(at, _)| *at <= now) {
            let Some((_, watch)) = self.ends.pop_first() else {
                break;
            };
            self.remove(&watch);
            gone.push(watch);
        }
        if !gone.is_empty() {
            self.ended.retain(|_, at| *at + GROUNDS_AGAIN > now);
            self.ended.extend(gone.iter().map(|watch| (Arc::clone(watch), now)));
        }
        gone
    }
}

impl Watches {
    /// The watch `watch`, which stands, is told of the rows of `lists` too, in the place of those that it had, until they go.
    /// `since` is the mark that their render began at: what was committed after it is news.
    pub fn stand_lists(&self, watch: &str, lists: HeldLists, since: Mark) {
        let watch: Arc<str> = Arc::from(watch);
        let ends = now() + self.in_force_expire();
        // one that was let go meanwhile keeps none, and one that is let go now finds them
        let held = read_lock(&self.standing.held);
        let mut lists = lists;
        lists.lists.iter_mut().for_each(Hold::stands);
        let keys: Vec<u64> = lists.lists.iter().map(|hold| hold.list.key).collect();
        let wide: Vec<u32> = lists
            .lists
            .iter()
            .flat_map(|hold| hold.list.wide.iter().copied())
            .collect();
        let basis = lists.basis.filter(|_| !keys.is_empty() && held.holds(&watch));
        {
            let mut pages = lock(&self.standing.pages);
            pages.remove(&watch);
            let Some(basis) = basis else { return };
            let page = Page {
                lists: lists.lists,
                basis: Arc::new(basis),
                ends,
                is_gone: false,
            };
            pages.put(&watch, page);
        }
        drop(held);
        // held first, then the changes, as in `stand`
        let missed: Option<Vec<_>> = {
            let ring = lock(&self.ring);
            let now = now();
            let entries = ring.since(since, None).ok();
            entries.map(|entries| {
                let of_it = entries.filter_map(|entry| match entry.record {
                    Record::List(key) => keys.contains(&key).then_some((Some(key), entry)),
                    Record::AnyOf(entity) => wide.contains(&entity).then_some((None, entry)),
                    Record::Key(_) => None,
                });
                of_it
                    .map(|(key, entry)| {
                        (
                            key,
                            Arc::clone(&entry.change),
                            super::standing::epoch(now.saturating_sub(entry.at)),
                        )
                    })
                    .collect()
            })
        };
        let missed = missed.unwrap_or_else(|| vec![(None, Arc::default(), super::standing::epoch(0))]);
        let mut pages = lock(&self.standing.pages);
        let lost = missed
            .iter()
            .filter(|(key, change, at)| !pages.tell(&watch, *key, change, *at));
        let lost = lost.count();
        drop(pages);
        self.lists.count_silent(Silent::Limit, lost);
        // it may have been read by what holds no more already
        self.lists.note_moved();
        self.wake();
    }

    fn in_force_expire(&self) -> u64 {
        read_lock(&self.in_force).limits.expire
    }

    /// Leave the changes of the lists with these keys for the watches that stand on them. True when there are any.
    pub(super) fn tell_standing_lists(&self, told: &[(u64, Arc<Change>)]) -> bool {
        if !self.any_standing() {
            return false;
        }
        let at = super::standing::epoch(0);
        let mut pages = lock(&self.standing.pages);
        let (mut is_any, mut lost) = (false, 0);
        for (key, change) in told {
            for watch in pages.by_list.get(key).cloned().unwrap_or_default() {
                lost += usize::from(!pages.tell(&watch, Some(*key), change, at));
                is_any = true;
            }
        }
        drop(pages);
        self.lists.count_silent(Silent::Limit, lost);
        is_any
    }

    /// So of a write of rows of `entity` of which it is not known which they were: for the lists with no filter.
    pub(super) fn tell_standing_wide(&self, entity: u32, change: &Arc<Change>) {
        let at = super::standing::epoch(0);
        let mut pages = lock(&self.standing.pages);
        let watches = pages.with_list(|list| list.wide.contains(&entity));
        let lost = watches
            .iter()
            .filter(|watch| !pages.tell(watch, None, change, at))
            .count();
        drop(pages);
        self.lists.count_silent(Silent::Limit, lost);
    }

    /// Say what the watches that stand may hear of their lists by now, and to whom that is to look again. `is_moved` is whether
    /// what pages were read by may hold no more. Answers whether some of them end soon.
    pub(super) fn turn_standing(&self, now: u64, is_moved: bool, waited: &mut super::WaitedBy) -> bool {
        if !self.any_standing() {
            return false;
        }
        let mut news = Vec::new();
        let ends_soon = {
            let mut pages = lock(&self.standing.pages);
            if is_moved {
                pages.end_later(|basis| self.is_gone(basis), now);
            }
            let gone = pages.end(now);
            self.lists.count_ended(gone.len());
            let change = Arc::<Change>::default();
            news.extend(
                gone.iter()
                    .map(|watch| told(watch, NewsOf::Lapse, None, &change, super::standing::epoch(0))),
            );
            // all that is in the news was committed before this
            let asked = self.lists.asked();
            pages.heard.retain(|_, looks| {
                looks.retain_mut(|heard| {
                    let said = self.may_say(&heard.basis, (now, asked), (&mut heard.waits, &mut heard.fresh), waited);
                    news.extend(said.into_iter().flatten());
                    heard.waits.is_some() || heard.fresh.is_some()
                });
                !looks.is_empty()
            });
            pages.ends.first().is_some_and(|(at, _)| *at < now + ENDS_SOON)
        };
        self.standing.put(news);
        ends_soon
    }
}
