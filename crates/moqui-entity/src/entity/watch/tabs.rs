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

//! The browser tabs that are watching and what each shows: one watch set for each load of a part of its screen.

use std::collections::{HashMap, VecDeque};
use std::hash::{BuildHasher, RandomState};
use std::sync::Arc;

use super::away::{Away, Renderer};
use super::forms::{Form, Forms};
use super::index::{ByKey, Index};
use super::lists::{Basis, Hold};
use super::news::{Focus, ScopeNews};
use super::people::Presence;
use super::wanted::SETTLE;

/// How long a tab without a socket is kept: one that reloads or loses its connection for a moment is still there.
pub(super) const SOCKETLESS: u64 = 60_000;
/// The tabs of one user that have no socket yet; past it the oldest goes. A page opens its socket in seconds.
const SOCKETLESS_TABS: usize = 8;

/// What signed the tab's requests in, which ends its watches when it ends.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Credential {
    /// A browser's session, by its id.
    Session(Arc<str>),
    /// A client app's login key, by its hash.
    LoginKey(Arc<str>),
    /// The link of a terminal client in this process, by its id: its watches end with it, and no other server knows it.
    Link(Arc<str>),
}

/// A tab: the id its page made up counts only beside the user.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TabKey {
    pub user: Arc<str>,
    pub tab: Arc<str>,
}

/// What a tab says it shows, sent over its socket at each navigation.
#[derive(Debug, Clone, Default)]
pub struct Live {
    pub visible: bool,
    /// Whether something was typed into one of its forms.
    pub editing: bool,
    /// The parts of its screens, each with the load it shows.
    pub scopes: Vec<(Arc<str>, u64)>,
    /// The last load the tab started: an earlier one that is not in `scopes` belongs to a screen it left.
    pub up_to: u64,
    /// The number of the last news it got; none before the first.
    pub heard: Option<u64>,
}

pub(super) struct Tab {
    pub(super) key: TabKey,
    pub(super) credential: Credential,
    pub(super) sets: Vec<u32>,
    pub(super) socket: Option<u64>,
    /// The member of the cluster that has its socket, when that is another: only the lists of what was rendered here are held for it,
    /// and what there is to say of them goes there ([`super::away`]).
    pub(super) home: Option<Arc<str>>,
    pub(super) live: Option<Live>,
    /// When it was last heard of, in milliseconds of [`super::now`].
    pub(super) seen: u64,
    pub(super) news: HashMap<Arc<str>, ScopeNews>,
    /// What waits for the database to say whether the user may hear of it, by the part it is of.
    pub(super) waits: HashMap<Arc<str>, Batch<ScopeNews>>,
    /// The number of the last news taken for it.
    pub(super) sent: u64,
    /// The parts it was told to look at again and has not yet ([`super::Watches::may_check`]).
    pub(super) told: Vec<Arc<str>>,
    /// The parts it looked at by the clock, and may look at once more.
    pub(super) again: Vec<Arc<str>>,
    /// What it was last told of who else is there, as a hash; 0 for nobody.
    pub(super) people: u64,
    /// When a part of it was last told to be read again for what its filters were made of ([`Tabs::end_later`]); 0 for never.
    pub(super) ended: u64,
}

/// News of one part of a page that wait. What comes after them is no part of them and waits for its own turn: else a page of
/// which something changes all the time would never hear of any of it.
pub(super) struct Batch<N> {
    pub(super) news: N,
    /// The questions asked before it was closed ([`super::lists::Lists::asked`]).
    pub(super) asked: u64,
    /// When that was, in milliseconds of [`super::now`].
    pub(super) since: u64,
    /// It is counted as one that waits long.
    pub(super) is_late: bool,
}

impl Tab {
    /// Whether there is somebody to tell its news to.
    pub(super) fn is_heard_by_any(&self) -> bool {
        self.socket.is_some() || self.home.is_some()
    }

    /// The tab is told to read `scopes` again.
    pub(super) fn may_check<'a>(&mut self, scopes: impl IntoIterator<Item = &'a Arc<str>>) {
        for scope in scopes {
            if !self.told.contains(scope) {
                self.told.push(Arc::clone(scope));
            }
        }
    }
}

pub(super) struct WatchSet {
    /// Tells a set from a later one in the same place.
    serial: u64,
    pub(super) tab: u32,
    pub(super) scope: Arc<str>,
    pub(super) load: u64,
    /// Sorted, each once.
    pub(super) keys: Box<[u64]>,
    pub(super) focus: Box<[Focus]>,
    pub(super) forms: Box<[Arc<Form>]>,
    /// When what it holds was read, in milliseconds of [`super::now`].
    pub(super) made: u64,
    /// A record one of its forms is about was changed since, and not by the tab itself last.
    pub(super) old: bool,
    /// The tab itself changed it since.
    pub(super) passed: bool,
    /// The lists it shows, each by its condition.
    pub(super) lists: Vec<Hold>,
    /// The tab was told that something of it changed, and is to read it again: its lists have nothing to add, and what their
    /// user may see is found anew then.
    pub(super) told: bool,
    /// What it was read by. When that holds no more the tab is told nothing of it but to read it again, at `ends`.
    pub(super) basis: Basis,
    pub(super) ends: Option<u64>,
    /// The member of the cluster that rendered it and has its lists, when that is another.
    pub(super) renderer: Option<Renderer>,
    /// A list of it is not held ([`super::Watches::unheld`]).
    pub(super) unheld: bool,
    /// When it was read, or looked at by the clock since with an answer that put nothing in its place.
    looked: u64,
}

impl WatchSet {
    /// What it counts for in the limits.
    fn size(&self) -> usize {
        self.keys.len() + self.lists.len()
    }
}

/// Values in numbered places, a freed one used again.
pub(super) struct Places<T> {
    items: Vec<Option<T>>,
    free: Vec<u32>,
}

impl<T> Default for Places<T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            free: Vec::new(),
        }
    }
}

impl<T> Places<T> {
    fn add(&mut self, item: T) -> u32 {
        match self.free.pop() {
            Some(place) => {
                self.items[place as usize] = Some(item);
                place
            }
            None => {
                self.items.push(Some(item));
                u32::try_from(self.items.len() - 1).unwrap_or(0)
            }
        }
    }

    pub(super) fn get(&self, place: u32) -> Option<&T> {
        self.items.get(place as usize)?.as_ref()
    }

    pub(super) fn get_mut(&mut self, place: u32) -> Option<&mut T> {
        self.items.get_mut(place as usize)?.as_mut()
    }

    fn take(&mut self, place: u32) -> Option<T> {
        let item = self.items.get_mut(place as usize)?.take()?;
        self.free.push(place);
        if self.free.len() == self.items.len() {
            *self = Self::default();
        }
        Some(item)
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (u32, &T)> {
        self.items
            .iter()
            .enumerate()
            .filter_map(|(place, item)| Some((u32::try_from(place).ok()?, item.as_ref()?)))
    }

    pub(super) fn len(&self) -> usize {
        self.items.len() - self.free.len()
    }
}

/// The limits in force ([`super::Settings`], with the total worked out).
#[derive(Debug, Clone, Copy)]
pub(super) struct Limits {
    pub(super) records: usize,
    pub(super) user_records: usize,
    pub(super) tab_records: usize,
    pub(super) tab_lists: usize,
    /// The most memory of the lists of the instance, and of those one user has.
    pub(super) list_bytes: usize,
    pub(super) user_list_bytes: usize,
    pub(super) user_tabs: usize,
    pub(super) expire: u64,
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Counters {
    /// Sets that went before their time because a limit was reached.
    pub evicted: u64,
    /// Records left out of a set because its tab was at its limit.
    pub left_out: u64,
    /// Lists left out of a set for that.
    pub lists_left_out: u64,
    /// Sets not taken because the tab had left the screen already.
    pub late: u64,
}

/// A set as a finished render gives it.
pub(super) struct NewSet {
    pub(super) key: TabKey,
    pub(super) credential: Credential,
    pub(super) scope: Arc<str>,
    pub(super) load: u64,
    /// Each record's key and its entity's number.
    pub(super) records: Vec<(u64, u32)>,
    pub(super) focus: Vec<Focus>,
    pub(super) forms: Vec<Arc<Form>>,
    /// When what it holds was read.
    pub(super) made: u64,
    pub(super) lists: Vec<Hold>,
    pub(super) unheld: bool,
    pub(super) basis: Basis,
    /// See [`Tab::home`] and [`WatchSet::renderer`].
    pub(super) home: Option<Arc<str>>,
    pub(super) renderer: Option<Renderer>,
}

/// Why a check is the server's doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Check {
    /// The tab was told to look.
    Told,
    /// It has a list that is not held, and the time for a look came.
    Clock,
    /// The second look after such a one.
    Again,
}

/// Why a page is to be read again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Why {
    /// The rights of its user are others.
    Rights,
    /// What its filters were made of is.
    Grounds,
    /// The other members of the cluster did not know yet what its lists go by ([`super::wanted`]).
    Unsaid,
    /// The member that had its lists is gone ([`super::away`]).
    Renderer,
    /// What other members said, or did not say, was missed.
    Gap,
}

/// The time within which a part of a page is told to be read again, in milliseconds, at a random moment for each, however many
/// they are: when somebody is told says nothing of when that was written which their filter was made of, and pages of many do
/// not all come at once.
pub(super) const LAST_END: u64 = 60_000;
/// So of one that the other members of a cluster did not know yet, after they do.
const UNSAID_END: u64 = 5_000;
/// After a gap this many parts of pages are read again at once, and of more so many milliseconds are given to each, within [`LAST_END`].
const GAP_AT_ONCE: u64 = 100;
const GAP_EACH: u64 = 12;
/// How long a tab is left alone after it was told so, for rights that move again and for filters.
pub(super) const RIGHTS_AGAIN: u64 = 10_000;
pub(super) const GROUNDS_AGAIN: u64 = 60_000;

#[derive(Default)]
pub(super) struct Tabs {
    pub(super) tabs: Places<Tab>,
    by_key: HashMap<TabKey, u32>,
    pub(super) sets: Places<WatchSet>,
    /// The sets with each record a screen is about.
    pub(super) focus: ByKey<Vec<u32>>,
    /// The watches and the tabs of each user.
    users: HashMap<Arc<str>, (usize, Vec<u32>)>,
    /// The sets in the order they were made, each with its serial and when it ends.
    ends: VecDeque<(u64, u32, u64)>,
    /// When the next part of a page is told to be read again ([`Self::end`]).
    next_end: Option<u64>,
    watches: usize,
    serial: u64,
    pub(super) counters: Counters,
    pub(super) presence: Presence,
    pub(super) forms: Forms,
    pub(super) away: Away,
}

impl Tabs {
    pub(super) fn watches(&self) -> usize {
        self.watches
    }

    pub(super) fn find(&self, key: &TabKey) -> Option<u32> {
        self.by_key.get(key).copied()
    }

    fn user_watches(&self, user: &str) -> usize {
        self.users.get(user).map_or(0, |(watches, _)| *watches)
    }

    /// The place of the tab `key`, made when it is new. The credential is the last request's: a session's id moves when
    /// its user signs in again. `home` is the member with its socket, when that is another.
    pub(super) fn tab(
        &mut self,
        key: TabKey,
        credential: Credential,
        home: Option<&Arc<str>>,
        now: u64,
        limits: &Limits,
        index: &Index,
    ) -> u32 {
        if let Some(place) = self.find(&key) {
            self.move_home(place, home, index);
            if let Some(tab) = self.tabs.get_mut(place) {
                tab.seen = now;
                if tab.credential != credential {
                    tab.credential = credential;
                }
            }
            return place;
        }
        self.make_room_for_tab(&key.user, limits, index);
        let user = Arc::clone(&key.user);
        let place = self.tabs.add(Tab {
            key: key.clone(),
            credential,
            sets: Vec::new(),
            socket: None,
            home: home.cloned(),
            live: None,
            seen: now,
            news: HashMap::new(),
            waits: HashMap::new(),
            sent: 0,
            told: Vec::new(),
            again: Vec::new(),
            people: 0,
            ended: 0,
        });
        self.by_key.insert(key, place);
        self.users.entry(user).or_default().1.push(place);
        place
    }

    /// The socket of the tab at `place` is at `home` now. What is held for it goes when it was elsewhere: of a part rendered for
    /// another member only the lists are here, and that member has what else the part shows.
    fn move_home(&mut self, place: u32, home: Option<&Arc<str>>, index: &Index) {
        if self.tabs.get(place).is_none_or(|tab| tab.home.as_ref() == home) {
            return;
        }
        self.moved(place);
        for set in self.tabs.get(place).map(|tab| tab.sets.clone()).unwrap_or_default() {
            self.remove_set(set, index);
        }
        if let Some(tab) = self.tabs.get_mut(place) {
            // a request that was on its way for long may name the one before: neither is to wait for what nobody will say
            if let Some(before) = &tab.home {
                let lapsed = tab.news.drain().map(|(_, news)| news).filter(|news| news.lapsed);
                self.away.say(before, &tab.key, lapsed.collect());
            }
            tab.home = home.cloned();
            (tab.socket, tab.live, tab.sent, tab.people) = (None, None, 0, 0);
            tab.news.clear();
            tab.waits.clear();
            tab.told.clear();
            tab.again.clear();
        }
    }

    /// Hold a user's tabs to the limits: the one heard of longest ago goes, first of those with no socket.
    fn make_room_for_tab(&mut self, user: &str, limits: &Limits, index: &Index) {
        loop {
            let Some((_, places)) = self.users.get(user) else {
                return;
            };
            let held = |place: &u32| {
                self.tabs
                    .get(*place)
                    .map(|tab| (tab.socket.is_some(), tab.seen, *place, tab.home.is_some()))
            };
            let is_socketless = |(socket, .., away): &(bool, u64, u32, bool)| !socket && !away;
            let socketless = places.iter().filter_map(held).filter(is_socketless).count();
            if places.len() < limits.user_tabs && socketless < SOCKETLESS_TABS {
                return;
            }
            let Some((_, _, oldest, _)) = places.iter().filter_map(held).min() else {
                return;
            };
            self.remove_tab(oldest, index);
        }
    }

    /// Whether the tab at `place` says that it does not show the load `load` of `scope`, and will not.
    pub(super) fn has_left(&self, place: u32, scope: &str, load: u64) -> bool {
        let live = self.tabs.get(place).and_then(|tab| tab.live.as_ref());
        live.is_some_and(|live| {
            let is_shown = |(shown, since): &(Arc<str>, u64)| **shown == *scope && *since <= load;
            load <= live.up_to && !live.scopes.iter().any(is_shown)
        })
    }

    /// Put `new` in the place of its scope's set, or answer None when the tab has left that screen or has a later load.
    pub(super) fn register(&mut self, new: NewSet, now: u64, limits: &Limits, index: &Index) -> Option<u32> {
        let place = self.tab(new.key, new.credential, new.home.as_ref(), now, limits, index);
        let left = self.has_left(place, &new.scope, new.load);
        let tab = self.tabs.get(place)?;
        let before = tab
            .sets
            .iter()
            .copied()
            .find(|set| self.sets.get(*set).is_some_and(|set| set.scope == new.scope));
        let later = before
            .and_then(|set| self.sets.get(set))
            .is_some_and(|set| set.load > new.load);
        if left || later {
            self.counters.late += 1;
            return None;
        }
        // a page that looks again after a change is to be told next who made it
        let changers = self.presence.changers_of(&new.focus);
        if let Some(before) = before.and_then(|before| self.take_set(before, index)) {
            // the member that renders it again knows that
            let is_same = |now: &Renderer| before.renderer.as_ref().is_some_and(|then| then.member == now.member);
            if let Some(tab) = self
                .tabs
                .get(place)
                .filter(|_| !new.renderer.as_ref().is_some_and(is_same))
            {
                self.away.say_left(&before, &tab.key);
            }
        }

        let mut records = new.records;
        records.sort_unstable();
        records.dedup_by_key(|(key, _)| *key);
        let (held, held_lists) = self.tabs.get(place).map_or((0, 0), |tab| {
            let sets = tab.sets.iter().filter_map(|set| self.sets.get(*set));
            sets.fold((0, 0), |(keys, lists), set| {
                (keys + set.keys.len(), lists + set.lists.len())
            })
        });
        let mut lists = new.lists;
        let room = limits.tab_lists.saturating_sub(held_lists);
        let unheld = new.unheld || lists.len() > room;
        self.counters.lists_left_out += lists.len().saturating_sub(room) as u64;
        lists.truncate(room);
        let room = limits.tab_records.saturating_sub(held);
        if records.len() > room {
            // what the screen is about stays; any others go
            self.counters.left_out += (records.len() - room) as u64;
            let (mut kept, others): (Vec<_>, Vec<_>) = records
                .into_iter()
                .partition(|(key, _)| new.focus.iter().any(|focus| focus.key == *key));
            let more = room.saturating_sub(kept.len());
            kept.extend(others.into_iter().take(more));
            kept.sort_unstable();
            records = kept;
        }
        let user = Arc::clone(&self.tabs.get(place)?.key.user);
        let size = records.len() + lists.len();
        self.make_room(&user, size, limits, index);

        self.serial += 1;
        let serial = self.serial;
        let set = self.sets.add(WatchSet {
            serial,
            tab: place,
            scope: new.scope,
            load: new.load,
            keys: records.iter().map(|(key, _)| *key).collect(),
            focus: new.focus.into_boxed_slice(),
            forms: new.forms.into_boxed_slice(),
            made: new.made,
            old: false,
            passed: false,
            lists,
            told: false,
            basis: new.basis,
            ends: None,
            renderer: new.renderer,
            unheld,
            looked: new.made,
        });
        if let Some(made) = self.sets.get_mut(set) {
            for list in &mut made.lists {
                list.shown_by(set);
            }
        }
        self.add_forms(set);
        for (key, entity) in &records {
            index.insert(*key, set, *entity);
        }
        if let Some(made) = self.sets.get(set) {
            for focus in &made.focus {
                self.focus.entry(focus.key).or_default().push(set);
                if focus.viewers {
                    self.presence.moved.insert(focus.key);
                }
            }
        }
        self.presence.keep_changers(changers);
        self.watches += size;
        self.users.entry(user).or_default().0 += size;
        if let Some(tab) = self.tabs.get_mut(place) {
            tab.sets.push(set);
        }
        self.ends.push_back((now + limits.expire, set, serial));
        Some(set)
    }

    /// Drop sets until `more` watches of `user` fit: the user's own oldest at their share, and at the total the oldest of
    /// the user who holds the most.
    fn make_room(&mut self, user: &Arc<str>, more: usize, limits: &Limits, index: &Index) {
        while self.user_watches(user) + more > limits.user_records {
            if !self.evict_oldest_of(user, index) {
                break;
            }
        }
        while self.watches + more > limits.records {
            let most = self
                .users
                .iter()
                .max_by_key(|(_, (watches, _))| *watches)
                .map(|(user, _)| Arc::clone(user));
            if !most.is_some_and(|most| self.evict_oldest_of(&most, index)) {
                break;
            }
        }
    }

    /// Drop the oldest set of `user` that holds a watch and tell its tab. False when there is none.
    fn evict_oldest_of(&mut self, user: &str, index: &Index) -> bool {
        let Some((_, places)) = self.users.get(user) else {
            return false;
        };
        let oldest = places
            .iter()
            .filter_map(|place| self.tabs.get(*place))
            .flat_map(|tab| tab.sets.iter().copied())
            .filter_map(|set| {
                let held = self.sets.get(set)?;
                (held.size() > 0).then_some((held.serial, set))
            })
            .min();
        let Some((_, set)) = oldest else {
            return false;
        };
        if let Some(held) = self.sets.get(set) {
            let (tab, scope, load) = (held.tab, Arc::clone(&held.scope), held.load);
            if let Some(tab) = self.tabs.get_mut(tab) {
                tab.news.insert(Arc::clone(&scope), ScopeNews::lapse(&scope, load));
            }
        }
        self.counters.evicted += 1;
        self.remove_set(set, index);
        true
    }

    /// The part `scope` of the tab at `place` is about to be registered anew. With `holds`, by what it was read by its user may
    /// hear all that is waiting to be said of it: that stays. Else answers whether there is something.
    pub(super) fn keep_news(&mut self, place: u32, scope: &Arc<str>, holds: bool) -> bool {
        let Some(tab) = self.tabs.get_mut(place) else {
            return false;
        };
        if !holds {
            return tab.waits.contains_key(scope) || tab.news.contains_key(scope);
        }
        if let Some(batch) = tab.waits.remove(scope) {
            match tab.news.get_mut(scope) {
                Some(news) => news.join(batch.news),
                None => drop(tab.news.insert(Arc::clone(scope), batch.news)),
            }
        }
        false
    }

    /// Whether the check that the tab at `place` makes of `scope` now is the server's doing, each time once; by the clock when it
    /// was read `least` milliseconds ago or more, with none never.
    pub(super) fn may_check(&mut self, place: u32, scope: &str, now: u64, least: Option<u64>) -> Option<Check> {
        let set = self.set_of(place, scope);
        let held = set.and_then(|set| self.sets.get_mut(set)).filter(|held| held.unheld);
        let is_due = |held: &&mut WatchSet| least.is_some_and(|least| held.looked + least <= now);
        let by_clock = held.filter(is_due).map(|held| {
            held.looked = now;
            Arc::clone(&held.scope)
        });
        let tab = self.tabs.get_mut(place)?;
        let take = |from: &mut Vec<Arc<str>>| {
            let at = from.iter().position(|held| &**held == scope);
            at.map(|at| from.swap_remove(at)).is_some()
        };
        if take(&mut tab.told) {
            Some(Check::Told)
        } else if let Some(scope) = by_clock {
            take(&mut tab.again);
            tab.again.push(scope);
            Some(Check::Clock)
        } else {
            take(&mut tab.again).then_some(Check::Again)
        }
    }

    /// The set of `scope` of the tab at `place`.
    pub(super) fn set_of(&self, place: u32, scope: &str) -> Option<u32> {
        let sets = &self.tabs.get(place)?.sets;
        let of_it = |set: &&u32| self.sets.get(**set).is_some_and(|held| &*held.scope == scope);
        sets.iter().find(of_it).copied()
    }

    /// What the sets `gone` were read by holds no more: their tabs are to read them again, not all at once, and no tab
    /// all the time.
    pub(super) fn end_later(&mut self, gone: &[(u32, Why)], now: u64) {
        let random = RandomState::new();
        // a few pages at once, as somebody may look at one of them
        let of_gap = match gone.len() as u64 {
            0..=GAP_AT_ONCE => 0,
            many => LAST_END.min(many * GAP_EACH),
        };
        for (set, why) in gone {
            let Some(held) = self.sets.get_mut(*set).filter(|held| held.ends.is_none()) else {
                continue;
            };
            let random = random.hash_one(held.serial);
            let mut at = match why {
                Why::Rights | Why::Grounds | Why::Renderer => now + random % (LAST_END + 1),
                Why::Gap => now + random % (of_gap + 1),
                Why::Unsaid => now + SETTLE + random % (UNSAID_END + 1),
            };
            let last = self.tabs.get(held.tab).map_or(0, |tab| tab.ended);
            let again = match why {
                Why::Rights => RIGHTS_AGAIN,
                Why::Grounds | Why::Unsaid | Why::Renderer | Why::Gap => GROUNDS_AGAIN,
            };
            if last > 0 {
                at = at.max(last + again);
            }
            held.ends = Some(at);
            self.next_end = Some(self.next_end.map_or(at, |next| next.min(at)));
        }
    }

    /// The member that had the lists of `set` says that its tab is to read it again: it chose the moment, but knows not when others
    /// said so, and a tab is told that once a minute at most.
    pub(super) fn end_soon(&mut self, set: u32, now: u64) {
        let Some(held) = self.sets.get_mut(set) else {
            return;
        };
        let last = self.tabs.get(held.tab).map_or(0, |tab| tab.ended);
        let at = if last > 0 { now.max(last + GROUNDS_AGAIN) } else { now };
        held.ends = Some(held.ends.map_or(at, |ends| ends.min(at)));
        self.next_end = Some(self.next_end.map_or(at, |next| next.min(at)));
    }

    pub(super) fn next_end(&self) -> Option<u64> {
        self.next_end
    }

    /// Tell the tabs to read again what ends now, and nothing else of it. Answers how many parts of pages those are.
    pub(super) fn end(&mut self, now: u64, index: &Index) -> usize {
        if self.next_end.is_none_or(|next| next > now) {
            return 0;
        }
        let ends = |(set, held): (u32, &WatchSet)| held.ends.is_some_and(|at| at <= now).then_some(set);
        let due: Vec<u32> = self.sets.iter().filter_map(ends).collect();
        for set in &due {
            let Some(held) = self.sets.get(*set) else {
                continue;
            };
            let (scope, load) = (Arc::clone(&held.scope), held.load);
            if let Some(tab) = self.tabs.get_mut(held.tab) {
                tab.ended = now;
                tab.news.insert(Arc::clone(&scope), ScopeNews::lapse(&scope, load));
            }
            self.remove_set(*set, index);
        }
        self.next_end = self.sets.iter().filter_map(|(_, held)| held.ends).min();
        due.len()
    }

    /// Drop the set at `place`. Another member that has its lists is to let them go, and one that has its tab's socket is told
    /// that nothing more is known of them here.
    pub(super) fn remove_set(&mut self, place: u32, index: &Index) {
        let Some(set) = self.take_set(place, index) else {
            return;
        };
        let Some(tab) = self.tabs.get_mut(set.tab) else {
            return;
        };
        self.away.say_left(&set, &tab.key);
        if tab.home.is_some() {
            let lapse = ScopeNews::lapse(&set.scope, set.load);
            tab.news.insert(Arc::clone(&set.scope), lapse);
        }
    }

    /// Drop the set at `place`, and tell no other member.
    pub(super) fn take_set(&mut self, place: u32, index: &Index) -> Option<WatchSet> {
        let set = self.sets.take(place)?;
        for key in &set.keys {
            index.remove(*key, place);
        }
        for focus in &set.focus {
            if let Some(sets) = self.focus.get_mut(&focus.key) {
                sets.retain(|held| *held != place);
                if sets.is_empty() {
                    self.focus.remove(&focus.key);
                    self.unfocused(focus.key);
                }
            }
            if focus.viewers {
                self.presence.moved.insert(focus.key);
            }
        }
        self.remove_forms(place, &set.forms);
        self.watches -= set.size();
        if let Some(tab) = self.tabs.get_mut(set.tab) {
            tab.sets.retain(|held| *held != place);
            tab.waits.remove(&set.scope);
            if let Some((watches, _)) = self.users.get_mut(&tab.key.user) {
                *watches -= set.size();
            }
        }
        Some(set)
    }

    pub(super) fn remove_tab(&mut self, place: u32, index: &Index) {
        let Some(tab) = self.tabs.get_mut(place) else {
            return;
        };
        for set in tab.sets.clone() {
            self.remove_set(set, index);
        }
        let Some(tab) = self.tabs.take(place) else {
            return;
        };
        self.by_key.remove(&tab.key);
        if let Some(home) = &tab.home {
            let lapsed = tab.news.into_values().filter(|news| news.lapsed);
            self.away.say(home, &tab.key, lapsed.collect());
        }
        if let Some((_, places)) = self.users.get_mut(&tab.key.user) {
            places.retain(|held| *held != place);
            if places.is_empty() {
                self.users.remove(&tab.key.user);
            }
        }
    }

    pub(super) fn remove_tabs(&mut self, index: &Index, gone: impl Fn(&Tab) -> bool) -> usize {
        let places: Vec<u32> = self
            .tabs
            .iter()
            .filter(|(_, tab)| gone(tab))
            .map(|(place, _)| place)
            .collect();
        for place in &places {
            self.remove_tab(*place, index);
        }
        places.len()
    }

    /// Take the tab's word for what it shows, over the socket `socket`: its sets for anything else go. Answers the scopes
    /// it is to read again: those no set is held for, and all of them when news were lost with the socket before.
    pub(super) fn show(&mut self, place: u32, socket: u64, live: Live, now: u64, index: &Index) -> Vec<Arc<str>> {
        let Some(tab) = self.tabs.get(place) else {
            return Vec::new();
        };
        let lost = tab.socket != Some(socket) && tab.sent > live.heard.unwrap_or(0);
        let mut missing: Vec<Arc<str>> = live.scopes.iter().map(|(scope, _)| Arc::clone(scope)).collect();
        let mut left = Vec::new();
        for held in &tab.sets {
            let Some(set) = self.sets.get(*held) else {
                continue;
            };
            let shown = live
                .scopes
                .iter()
                .any(|(scope, load)| *scope == set.scope && *load <= set.load);
            if shown && !lost {
                missing.retain(|scope| *scope != set.scope);
            } else if !shown && set.load <= live.up_to {
                left.push(*held);
            }
        }
        for set in left {
            self.remove_set(set, index);
        }
        let seen_as = |tab: &Tab| {
            let live = tab.live.as_ref();
            (
                tab.socket.is_some(),
                live.is_some_and(|live| live.visible),
                live.is_some_and(|live| live.editing),
            )
        };
        if self
            .tabs
            .get(place)
            .is_some_and(|tab| seen_as(tab) != (true, live.visible, live.editing))
        {
            self.moved(place);
        }
        if let Some(tab) = self.tabs.get_mut(place) {
            tab.seen = now;
            tab.socket = Some(socket);
            tab.news
                .retain(|scope, _| live.scopes.iter().any(|(shown, _)| shown == scope));
            for scopes in [&mut tab.told, &mut tab.again] {
                scopes.retain(|scope| live.scopes.iter().any(|(shown, _)| shown == scope));
            }
            tab.live = Some(live);
            tab.may_check(&missing);
        }
        missing
    }

    /// Drop the sets whose time is up and the tabs that lost their socket for good.
    pub(super) fn sweep(&mut self, now: u64, index: &Index) {
        while self.ends.front().is_some_and(|(end, _, _)| *end <= now) {
            let Some((_, set, serial)) = self.ends.pop_front() else {
                break;
            };
            if self.sets.get(set).is_some_and(|held| held.serial == serial) {
                self.remove_set(set, index);
            }
        }
        // the ends of sets that were replaced stay until their time, so a busy instance does not grow the list
        if self.ends.len() > 1_024 && self.ends.len() > self.sets.len() * 4 {
            let sets = &self.sets;
            self.ends
                .retain(|(_, set, serial)| sets.get(*set).is_some_and(|held| held.serial == *serial));
            self.ends.shrink_to_fit();
        }
        self.remove_tabs(index, |tab| match tab.home {
            None => tab.socket.is_none() && tab.seen + SOCKETLESS <= now,
            Some(_) => tab.sets.is_empty() && tab.news.is_empty(),
        });
    }

    pub(super) fn bytes(&self) -> usize {
        let sets: usize = self
            .sets
            .iter()
            .map(|(_, set)| {
                set.keys.len() * 8
                    + set.lists.len() * std::mem::size_of::<Hold>()
                    + std::mem::size_of_val(&set.basis.grounds[..])
                    + set.focus.len() * std::mem::size_of::<Focus>()
                    + set.scope.len()
            })
            .sum();
        sets + self.sets.items.capacity() * std::mem::size_of::<Option<WatchSet>>()
            + self.tabs.items.capacity() * std::mem::size_of::<Option<Tab>>()
            + self.by_key.capacity() * (std::mem::size_of::<TabKey>() + 5)
            + self.ends.capacity() * 24
            + self.presence.bytes()
            + self.forms.bytes()
            + self.away.bytes()
    }
}
