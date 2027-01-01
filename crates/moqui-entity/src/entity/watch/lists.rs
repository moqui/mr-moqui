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
//! The lists that pages show, each by its condition (docs/logic/Entity-Watch.md): held from the find that makes it until
//! its page is gone, so a write that commits while the page is still being made is judged too. Equal conditions of equal
//! filters are held once, with a count. A write finds those of its entity here by one equality each, not by trying every one.
//!
//! What is held of a condition stays in this process's memory: a list is told to a tab by its key, a hash of it.

use std::cmp::Reverse;
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::hash::Hasher;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::sync::{lock, read as read_lock, write as write_lock};
use siphasher::sip::SipHasher13;

use super::super::cache;
use super::super::facade::EntityFacade;
use super::answer::{bytes_of, Cell, Judging, Term};
use super::column::{Column, NULL_HASH};
use super::facet::{first_now, made, narrowest, Facet, Filter, List, ListFind, Made, Version, Wrote};
use super::grounds::{Ground, Resting, GROUNDS};
use super::index::ByKey;
use super::key::HashKey;
use super::times::{has_mark, longest_text};
use super::wanted::{Needs, OfOthers, Others, Said, Wanted};

/// The most memory the conditions of one list may take, about: a longer one is not watched, as making it ready for each
/// entity, holding it and asking the database with it cost by its length.
const LIST_BYTES: usize = 128 * 1_024;
/// The longest text in the condition of a list that is watched, in bytes: as long as a value of a row may be that is kept
/// ([`super::written`]). The writers of the entity compare each row they write with it.
const TEXT_BYTES: usize = 4 * 1_024;

/// What finding a facet for a row costs beside the comparisons, in steps ([`Judging`]), and how many names of fields are
/// compared in the time of one.
const FACET_STEPS: usize = 8;
const NAMES_STEP: usize = 8;

/// How many grounds are asked for in one go for the news of one user.
const TOGETHER: usize = 10;

/// Why a list is not watched by its condition: mostly the limit it is over, under whose name it is counted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeftOut {
    /// Its page has `max-tab-lists`.
    TabLists,
    /// Its entity has `max-entity-lists`, and as many by one equality.
    EntityLists,
    /// Its user holds `max-user-percent` of the memory for lists, or of the lists of its entity.
    UserPercent,
    /// The memory for lists is full, which goes by `max-records`.
    Memory,
    /// Its condition, or a text in it, is longer than what is judged.
    Length,
    /// The maps of its filter make more finds than a page may rest on.
    PageFinds,
    /// A find of such a map has more rows than are followed.
    FindRows,
    /// It is read in a way that is not followed, whatever the limits, or such a map reads so.
    NotFollowed,
}

impl LeftOut {
    pub const ALL: [Self; 8] = [
        Self::TabLists,
        Self::EntityLists,
        Self::UserPercent,
        Self::Memory,
        Self::Length,
        Self::PageFinds,
        Self::FindRows,
        Self::NotFollowed,
    ];

    /// The name it is counted under: of the setting, where there is one.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::TabLists => "max-tab-lists",
            Self::EntityLists => "max-entity-lists",
            Self::UserPercent => "max-user-percent",
            Self::Memory => "max-records",
            Self::Length => "length",
            Self::PageFinds => "page-finds",
            Self::FindRows => "find-rows",
            Self::NotFollowed => "not-followed",
        }
    }
}

/// Where the facets of an entity stand that are found by one field.
#[derive(Default, Clone)]
struct OfField {
    /// None while every one of them asks for no value.
    column: Option<Column>,
    by_hash: ByKey<Vec<Arc<Facet>>>,
    count: usize,
}

/// The facets of one entity. A commit judges its rows by the ones there are as it begins, without the lock of the table: a
/// page that is made meanwhile puts another in the place of this ([`Arc::make_mut`]) and waits for nobody.
#[derive(Default, Clone)]
pub(super) struct OfEntity {
    count: usize,
    by_field: HashMap<Arc<str>, OfField>,
    /// Those with no equality to be found by.
    others: Vec<Arc<Facet>>,
    /// How many of them go by each field, and how many by fields that are not known.
    fields: HashMap<Arc<str>, usize>,
    any_field: usize,
    /// How many of them are judged by the value of each field.
    judged: HashMap<Arc<str>, usize>,
    /// What hashes say of them.
    needs: Needs,
}

/// One page's share in a list.
struct Holding {
    user: Arc<str>,
    /// The watch set that shows it, once its page is there.
    set: Option<u32>,
    /// It is a watch's that stands with no tab.
    stands: bool,
}

struct Held {
    list: Arc<List>,
    /// The facets, each with the number of its entity.
    facets: Vec<(u32, Arc<Facet>)>,
    holdings: Vec<Holding>,
}

/// The filter of some lists.
struct HeldFilter {
    filter: Arc<Filter>,
    lists: usize,
    /// How many of them each user has.
    users: HashMap<Arc<str>, usize>,
}

#[derive(Default)]
struct Table {
    lists: ByKey<Held>,
    entities: HashMap<u32, Arc<OfEntity>>,
    /// The facets of the grounds ([`List::ground`]).
    grounds: HashMap<u32, Arc<OfEntity>>,
    /// The fields of each entity by whose values its facets of both kinds are judged, and the lists on other members of the
    /// cluster, sorted.
    values: HashMap<u32, Arc<[Arc<str>]>>,
    /// What the lists on other members go by.
    others: HashMap<u32, Arc<OfOthers>>,
    /// The filters of the lists.
    filters: ByKey<HeldFilter>,
    /// The memory all lists take, about, and what each user holds of it: a list of several users is counted for each, and once
    /// for all pages of one.
    bytes: usize,
    users: HashMap<Arc<str>, OfUser>,
}

/// What a user holds.
#[derive(Default)]
struct OfUser {
    bytes: usize,
    /// How many facets of their lists each entity has.
    facets: HashMap<u32, usize>,
}

/// When rights moved: what a page was made of before tells nothing more, as its filter may be another one now.
#[derive(Default)]
struct Rights {
    number: u64,
    /// The last time they moved for everyone, with when that was in milliseconds of [`super::now`].
    all: (u64, u64),
    users: HashMap<Arc<str>, (u64, u64)>,
}

/// Why nobody is told of a row that may be in a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Silent {
    /// The questions to the database are at their limit.
    Limit,
    /// Only what the row was before says that it may have been in the list, and nobody can say who might see it there.
    Before,
    /// It is one of too many to be judged each.
    Rows,
    /// Another member of the cluster wrote it, and its key is not sent.
    Elsewhere,
}

impl Silent {
    pub const ALL: [Self; 4] = [Self::Limit, Self::Before, Self::Rows, Self::Elsewhere];

    /// The name it is counted under.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Limit => "max-turn-asks",
            Self::Before => "before",
            Self::Rows => "rows",
            Self::Elsewhere => "cluster-member",
        }
    }
}

/// What became of lists and of what was to be told of them, since the start.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ListCounters {
    /// Lists that are not watched by their conditions, and how many for each reason ([`LeftOut::ALL`]).
    pub left_out: u64,
    pub left_out_by: [u64; LeftOut::ALL.len()],
    /// Lists watched by one equality alone, as their entity was at its limit.
    pub narrowed: u64,
    /// Questions to the database whether a user may see a row or a filter is another one now, and those answered with yes.
    pub asked: u64,
    pub found: u64,
    /// Rows that no question was asked for, so nobody was told, and how many for each reason ([`Silent::ALL`]).
    pub silent: u64,
    pub silent_by: [u64; Silent::ALL.len()],
    /// News of a part of a page that waited some seconds for what its user's filters were made of.
    pub late: u64,
    /// Parts of pages told to be read again, as the rights of their user or what their filters were made of changed.
    pub ended: u64,
    /// Looks by the clock at parts of pages with a list that is not held ([`super::Watches::unheld`]).
    pub clock_looks: u64,
}

/// The grounds that the database is to be asked about, each once. A writer may put as many in doubt as there are users, so each
/// is found by its key, and none is looked for among the others.
#[derive(Default)]
struct Doubts {
    /// By [`List::key`].
    held: ByKey<Doubt>,
    /// The time each is due, a number in the order they came, and its key: who waited longest is asked for first.
    order: BTreeSet<(u64, u64, u64)>,
    last: u64,
    /// How many questions were asked.
    asked: u64,
    waited: Waited,
    /// How many questions were asked for the news of each user in this turn, and in the one before.
    of_turn: HashMap<Arc<str>, usize>,
    before: HashMap<Arc<str>, usize>,
}

/// The keys of the grounds that the news of each user wait for, those of the news that waited longest first.
pub(super) type Waited = HashMap<Arc<str>, VecDeque<u64>>;

struct Doubt {
    list: Arc<List>,
    due: u64,
    number: u64,
}

impl Doubts {
    /// Ask about `list` at `due`, or before when it is to be then.
    fn add(&mut self, list: &Arc<List>, due: u64) {
        if let Some(doubt) = self.held.get_mut(&list.key) {
            // the one of that key that is held now: pages let the other go
            if !Arc::ptr_eq(&doubt.list, list) {
                doubt.list = Arc::clone(list);
            }
            if due < doubt.due {
                self.order.remove(&(doubt.due, doubt.number, list.key));
                doubt.due = due;
                self.order.insert((due, doubt.number, list.key));
            }
            return;
        }
        self.last += 1;
        let number = self.last;
        self.order.insert((due, number, list.key));
        let list = Arc::clone(list);
        self.held.insert(list.key, Doubt { list, due, number });
    }

    fn is_due(&self, now: u64) -> bool {
        self.order.first().is_some_and(|(due, ..)| *due <= now)
    }

    fn is_waited(&self) -> bool {
        let mut waited = self.waited.values().flatten();
        waited.any(|key| self.held.contains_key(key))
    }

    fn take(&mut self, key: u64) -> Option<(Arc<List>, u64)> {
        let doubt = self.held.remove(&key)?;
        self.order.remove(&(doubt.due, doubt.number, key));
        self.asked += 1;
        Some((doubt.list, self.asked))
    }

    fn take_due(&mut self, now: u64) -> Option<(Arc<List>, u64)> {
        let (due, _, key) = *self.order.first()?;
        (due <= now).then(|| self.take(key)).flatten()
    }

    /// The next that the news of somebody wait for: of the user who had the fewest questions in this turn, and of those who
    /// had as many the one who had the fewest in the turn before. So nobody waits for all that the news of another need. Some
    /// are asked for in one go, as many as most pages rest on: those news go out then, and not all at the end.
    fn take_waited(&mut self) -> Option<(Arc<List>, u64)> {
        let count = |of: &HashMap<Arc<str>, usize>, user: &Arc<str>| of.get(user).copied().unwrap_or(0);
        loop {
            let had = |user: &Arc<str>| {
                let had = count(&self.of_turn, user);
                (had / TOGETHER, Reverse(had % TOGETHER), count(&self.before, user))
            };
            let user = Arc::clone(self.waited.keys().min_by_key(|user| had(user))?);
            let keys = self.waited.get_mut(&user)?;
            // some were asked for already, for another who waits for them too
            let next = std::iter::from_fn(|| keys.pop_front()).find(|key| self.held.contains_key(key));
            if keys.is_empty() {
                self.waited.remove(&user);
            }
            if let Some(key) = next {
                *self.of_turn.entry(user).or_insert(0) += 1;
                return self.take(key);
            }
        }
    }
}

impl ListCounters {
    pub(super) fn add_left_out(&mut self, why: LeftOut, more: u64) {
        self.left_out += more;
        self.left_out_by[why as usize] += more;
    }
}

#[derive(Default)]
struct Counts {
    left_out: [AtomicU64; LeftOut::ALL.len()],
    narrowed: AtomicU64,
    asked: AtomicU64,
    found: AtomicU64,
    silent: [AtomicU64; Silent::ALL.len()],
    late: AtomicU64,
    ended: AtomicU64,
    clock_looks: AtomicU64,
    /// Of pages, by the full names of their entities ([`Lists::not_own`]).
    not_own: Mutex<HashMap<Arc<str>, u64>>,
}

#[derive(Default)]
pub(super) struct Lists {
    /// The lists held, so that a write looks no further with none.
    len: AtomicUsize,
    table: RwLock<Table>,
    rights: RwLock<Rights>,
    /// A list was read as it was a while ago: from then on the ring keeps the prints of the rows written
    /// ([`super::written::Print`]), until none was for some time.
    prints: AtomicBool,
    behind_at: AtomicU64,
    doubts: Mutex<Doubts>,
    /// Pages may rest on what is no more: rights moved, or a ground has another answer.
    moved: AtomicBool,
    /// There are other members to tell what the lists go by, some of it was not told yet, and what was.
    among: AtomicBool,
    unsaid: AtomicBool,
    pub(super) said: Mutex<Said>,
    /// What the other members said, and whether that is anything.
    pub(super) others: Mutex<Others>,
    has_others: AtomicBool,
    counts: Counts,
}

/// Whether what a page was read by was so still at some commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Validity {
    Holds,
    /// The database is still to say: about the grounds with these keys.
    Waits(Vec<u64>),
    /// Its user's rights are others, or a filter is another one.
    Gone,
}

/// A page's share in a list, until it is dropped.
pub(super) struct Hold {
    lists: Arc<Lists>,
    pub(super) list: Arc<List>,
    user: Arc<str>,
    /// The watch set that shows it, once its page is there.
    set: Option<u32>,
    /// It is a watch's that stands with no tab.
    stands: bool,
    /// Its rows may be those of a while ago: from a replica, or the snapshot of a transaction.
    pub(super) behind: bool,
}

impl std::fmt::Debug for Hold {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "Hold({:x})", self.list.key)
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        self.lists.release(self.list.key, (&self.user, self.set, self.stands));
    }
}

impl Hold {
    /// The set `set` shows it.
    pub(super) fn shown_by(&mut self, set: u32) {
        self.set = Some(set);
        if let Some(held) = write_lock(&self.lists.table).lists.get_mut(&self.list.key) {
            let waits = held
                .holdings
                .iter_mut()
                .find(|holding| holding.set.is_none() && !holding.stands && holding.user == self.user);
            if let Some(waits) = waits {
                waits.set = Some(set);
            }
        }
    }

    /// No page shows it, but a watch that stands with no tab.
    pub(super) fn stands(&mut self) {
        self.stands = true;
        if let Some(held) = write_lock(&self.lists.table).lists.get_mut(&self.list.key) {
            let its = |holding: &&mut Holding| holding.set.is_none() && !holding.stands && holding.user == self.user;
            if let Some(holding) = held.holdings.iter_mut().find(its) {
                holding.stands = true;
            }
        }
    }

    /// Whether it says no more than `other`.
    pub(super) fn same_as(&self, other: &Self) -> bool {
        self.list.key == other.list.key && self.behind == other.behind
    }

    /// Some of its rows are told to nobody.
    pub(super) fn is_untold(&self) -> bool {
        self.list.untold
    }

    pub(super) fn is_of(&self, list: u64) -> bool {
        self.list.key == list
    }
}

impl Hold {
    /// [`Lists::asked`].
    pub(super) fn asked(&self) -> u64 {
        self.lists.asked()
    }

    /// A page rests on this ground with the answer `answer`.
    pub(super) fn compare(&self, answer: u64) {
        if self.list.ground.as_ref().is_some_and(|ground| !ground.first(answer)) {
            self.lists.doubt([&self.list], 0);
        }
    }
}

/// What a page was read by: its user's rights as it began, and all that their entity filters were made of.
#[derive(Debug, Clone, Default)]
pub(super) struct Basis {
    pub(super) user: Arc<str>,
    /// [`Lists::rights`] before anything of the user was read.
    pub(super) rights: u64,
    pub(super) grounds: Vec<Resting>,
    /// The date at which they are another one with the same answers, in milliseconds of [`super::now`].
    pub(super) until: Option<u64>,
}

impl Basis {
    pub(super) fn is_over(&self, now: u64) -> bool {
        self.until.is_some_and(|until| until <= now)
    }

    /// False when it is more than is followed.
    pub(super) fn add(&mut self, grounds: &[Resting], until: Option<u64>) -> bool {
        self.until = self.until.into_iter().chain(until).min();
        for more in grounds {
            if more.is_in(&mut self.grounds) {
                continue;
            }
            if self.grounds.len() >= GROUNDS {
                return false;
            }
            self.grounds.push(more.clone());
        }
        true
    }
}

/// Whose page a list is on, and what it may hold.
pub(super) struct Holder {
    pub(super) user: Arc<str>,
    pub(super) behind: bool,
    /// The most lists of one entity, and those of one user.
    pub(super) most: usize,
    pub(super) user_most: usize,
    /// The most memory of all lists, and of those of one user.
    pub(super) bytes: usize,
    pub(super) user_bytes: usize,
}

impl Lists {
    #[inline]
    pub(super) fn is_empty(&self) -> bool {
        self.len.load(Ordering::Acquire) == 0
    }

    pub(super) fn len(&self) -> usize {
        self.len.load(Ordering::Acquire)
    }

    pub(super) fn bytes(&self) -> usize {
        read_lock(&self.table).bytes
    }

    /// The part of them that `user` holds.
    #[cfg(test)]
    pub(super) fn bytes_of_user(&self, user: &str) -> usize {
        read_lock(&self.table).of_user(user)
    }

    pub(super) fn counters(&self) -> ListCounters {
        let of = |count: &AtomicU64| count.load(Ordering::Relaxed);
        let left_out_by = std::array::from_fn(|at| of(&self.counts.left_out[at]));
        let silent_by = std::array::from_fn(|at| of(&self.counts.silent[at]));
        ListCounters {
            left_out: left_out_by.iter().sum(),
            left_out_by,
            narrowed: of(&self.counts.narrowed),
            asked: of(&self.counts.asked),
            found: of(&self.counts.found),
            silent: silent_by.iter().sum(),
            silent_by,
            late: of(&self.counts.late),
            ended: of(&self.counts.ended),
            clock_looks: of(&self.counts.clock_looks),
        }
    }

    /// The list of a page is not watched by its condition.
    pub(super) fn leave_out(&self, name: &str, why: LeftOut) {
        tracing::debug!("A list of {name} is not watched by its condition: {}", why.name());
        self.counts.left_out[why as usize].fetch_add(1, Ordering::Relaxed);
    }

    /// A page has a list of `entity` that was read without the authorization of its user. Nobody can say of a new row whether they
    /// would be shown it, so it is not watched.
    pub(super) fn count_not_own(&self, entity: Arc<str>) {
        *lock(&self.counts.not_own).entry(entity).or_insert(0) += 1;
    }

    /// How many of those there were since the start, those of the entity with the most first.
    pub(super) fn not_own(&self) -> Vec<(Arc<str>, u64)> {
        let counts = lock(&self.counts.not_own);
        let mut counts: Vec<(Arc<str>, u64)> = counts.iter().map(|(name, count)| (Arc::clone(name), *count)).collect();
        counts.sort_unstable_by(|(name, count), (other, more)| more.cmp(count).then_with(|| name.cmp(other)));
        counts
    }

    pub(super) fn count_clock_look(&self) {
        self.counts.clock_looks.fetch_add(1, Ordering::Relaxed);
    }

    pub(super) fn count_late(&self, more: usize) {
        self.counts.late.fetch_add(more as u64, Ordering::Relaxed);
    }

    pub(super) fn count_silent(&self, why: Silent, more: usize) {
        self.counts.silent[why as usize].fetch_add(more as u64, Ordering::Relaxed);
    }

    /// Whether there are other members to tell what the lists go by.
    pub(super) fn among_others(&self, on: bool) {
        if self.among.swap(on, Ordering::AcqRel) != on {
            *lock(&self.said) = Said::default();
            self.unsaid.store(on, Ordering::Release);
        }
    }

    pub(super) fn has_unsaid(&self) -> bool {
        self.unsaid.load(Ordering::Acquire)
    }

    /// What the lists go by, which counts as said from now on: when some of it was not said before, or with `again`.
    pub(super) fn wants(&self, now: u64, again: bool) -> Option<Vec<(u32, Wanted)>> {
        // before the lists are looked at: one that is held after sets it again
        if !(self.among.load(Ordering::Acquire) && (self.unsaid.swap(false, Ordering::AcqRel) || again)) {
            return None;
        }
        let of_all: Vec<(u32, Arc<OfEntity>)> = {
            let table = read_lock(&self.table);
            let both = table.entities.iter().chain(&table.grounds);
            both.map(|(entity, of)| (*entity, Arc::clone(of))).collect()
        };
        let mut said = lock(&self.said);
        let mut is_new = false;
        for (entity, of) in of_all {
            is_new |= said.add(entity, &of.needs, now);
        }
        if again {
            said.forget(now);
        }
        (is_new || again).then(|| said.all())
    }

    /// Whether a filter of `lists` goes by what the other members did not know yet at `began`.
    pub(super) fn is_unsaid(&self, lists: &[Hold], began: u64) -> bool {
        if !self.among.load(Ordering::Acquire) {
            return false;
        }
        let said = lock(&self.said);
        if !self.has_unsaid() && said.is_settled(began) {
            return false;
        }
        let filtered = lists.iter().filter(|hold| hold.list.filter.is_some());
        let keys: Vec<u64> = filtered.map(|hold| hold.list.key).collect();
        keys.into_iter().any(|key| {
            let facets = self.facets(key);
            facets
                .iter()
                .any(|(entity, facet)| !said.is_known(*entity, facet, began))
        })
    }

    /// The lists on other members go by `others`, by the numbers of the entities.
    pub(super) fn set_others(&self, others: HashMap<u32, OfOthers>) {
        let mut table = write_lock(&self.table);
        self.has_others.store(!others.is_empty(), Ordering::Release);
        let others = others.into_iter().map(|(entity, of)| (entity, Arc::new(of))).collect();
        let before: HashMap<u32, Arc<OfOthers>> = std::mem::replace(&mut table.others, others);
        let mut entities: Vec<u32> = before.keys().chain(table.others.keys()).copied().collect();
        entities.sort_unstable();
        entities.dedup();
        entities.into_iter().for_each(|entity| table.name_values(entity));
    }

    /// What the lists of `entity` on other members go by; none when there are none.
    pub(super) fn others_of(&self, entity: u32) -> Option<Arc<OfOthers>> {
        if !self.has_others.load(Ordering::Acquire) {
            return None;
        }
        read_lock(&self.table).others.get(&entity).cloned()
    }

    pub(super) fn count_ended(&self, more: usize) {
        self.counts.ended.fetch_add(more as u64, Ordering::Relaxed);
    }

    pub(super) fn count_asked(&self, found: bool) {
        self.counts.asked.fetch_add(1, Ordering::Relaxed);
        self.counts.found.fetch_add(u64::from(found), Ordering::Relaxed);
    }

    /// The number of the rights in force: what is read of a user after this was asked for is of these or later ones.
    pub(super) fn rights(&self) -> u64 {
        read_lock(&self.rights).number
    }

    /// The rights of `users` may be others from now on, or with none those of everyone.
    pub(super) fn rights_moved(&self, users: Option<&[Arc<str>]>, now: u64) {
        let mut rights = write_lock(&self.rights);
        rights.number += 1;
        let number = rights.number;
        self.moved.store(true, Ordering::Release);
        match users {
            None => {
                rights.all = (number, now);
                rights.users.clear();
            }
            Some(users) => {
                for user in users {
                    rights.users.insert(Arc::clone(user), (number, now));
                }
            }
        }
    }

    /// The answers of the grounds `lists` may be others now. The database is asked again at `due`, in milliseconds of
    /// [`super::now`], not very soon after the last time, or as soon as something waits for it ([`Self::validity`]).
    pub(super) fn doubt<'a>(&self, lists: impl IntoIterator<Item = &'a Arc<List>>, due: u64) {
        // at once is now and not before it, or one that comes into doubt again and again is asked for before all others
        let due = due.max(super::now());
        let mut doubts = lock(&self.doubts);
        for list in lists {
            if let Some(ground) = &list.ground {
                ground.doubt();
                doubts.add(list, due.max(ground.rests_until()));
            }
        }
    }

    /// Any row of `entity` may be another one now, which ones is not known: so for each of its grounds.
    pub(super) fn doubt_all(&self, entity: u32, due: u64) {
        if let Some(of) = self.grounds_of(entity) {
            self.doubt(of.facets().map(|facet| &facet.list), due);
        }
    }

    /// So for every ground there is.
    pub(super) fn doubt_every(&self) {
        let of_all: Vec<u32> = read_lock(&self.table).grounds.keys().copied().collect();
        for entity in of_all {
            self.doubt_all(entity, 0);
        }
    }

    /// Whether there is a ground at all.
    pub(super) fn has_grounds(&self) -> bool {
        !self.is_empty() && !read_lock(&self.table).grounds.is_empty()
    }

    /// Whether the database is to be asked about a ground.
    pub(super) fn has_doubts(&self, now: u64) -> bool {
        let doubts = lock(&self.doubts);
        doubts.is_due(now) || doubts.is_waited()
    }

    /// How many questions about grounds were asked: one with a higher number is begun after this. Under one lock with the
    /// numbers given ([`Self::take_doubt`]), so what was committed before this is seen by that one.
    pub(super) fn asked(&self) -> u64 {
        lock(&self.doubts).asked
    }

    /// What news wait for now.
    pub(super) fn wait_for(&self, waited: Waited) {
        lock(&self.doubts).waited = waited;
    }

    pub(super) fn begin_turn(&self) {
        let mut doubts = lock(&self.doubts);
        // a turn that asked for nobody took nothing from the others
        if !doubts.of_turn.is_empty() {
            doubts.before = std::mem::take(&mut doubts.of_turn);
        }
    }

    /// The next ground to ask about, with the number of the question: with `waited` one that news wait for, and else the one
    /// that is due for the longest time; the other when there is none.
    pub(super) fn take_doubt(&self, now: u64, waited: bool) -> Option<(Arc<List>, u64)> {
        let mut doubts = lock(&self.doubts);
        if waited {
            doubts.take_waited().or_else(|| doubts.take_due(now))
        } else {
            doubts.take_due(now).or_else(|| doubts.take_waited())
        }
    }

    /// A ground was asked for, and pages may rest on another answer.
    pub(super) fn note_moved(&self) {
        self.moved.store(true, Ordering::Release);
    }

    pub(super) fn has_moved(&self) -> bool {
        self.moved.load(Ordering::Acquire)
    }

    /// Whether pages are to be looked at for what they rest on. True once.
    pub(super) fn take_moved(&self) -> bool {
        self.moved.swap(false, Ordering::AcqRel)
    }

    /// Whether the rights of the user of `basis` moved since it began.
    pub(super) fn has_other_rights(&self, basis: &Basis) -> bool {
        let rights = read_lock(&self.rights);
        let moved = rights.users.get(&basis.user).map_or(0, |(number, _)| *number);
        basis.rights < rights.all.0.max(moved)
    }

    /// Whether one of the grounds of `basis` is known to have another answer now.
    pub(super) fn has_other_grounds(&self, basis: &Basis) -> bool {
        basis.grounds.iter().any(Resting::is_gone)
    }

    /// Whether what a page was read by, `basis`, was so at the commits that news are of. `asked` is [`Self::asked`] after those:
    /// a ground that was in doubt since counts by an answer to a later question, whatever put it in doubt after that. Why that is
    /// enough is said at [`super::grounds`].
    pub(super) fn validity(&self, basis: &Basis, now: u64, asked: u64) -> Validity {
        if self.has_other_rights(basis) {
            return Validity::Gone;
        }
        if basis.is_over(now) {
            // nothing else says that its date came
            self.note_moved();
            return Validity::Gone;
        }
        let mut waits = Vec::new();
        for resting in &basis.grounds {
            if resting.is_gone() {
                return Validity::Gone;
            }
            let list = &resting.hold.list;
            let Some(ground) = &list.ground else {
                continue;
            };
            // looked at first: the answer read after it is of that question or a later one
            let is_confirmed = ground.confirmed() > asked;
            if !is_confirmed && (ground.is_doubted() || ground.is_old(now)) {
                if !ground.is_doubted() {
                    self.doubt([list], 0);
                }
                waits.push(list.key);
            } else if !ground.is(resting.answer) {
                return Validity::Gone;
            }
        }
        if waits.is_empty() {
            Validity::Holds
        } else {
            Validity::Waits(waits)
        }
    }

    /// [`Self::rights`] for what was read of `user` at the time `at` of [`super::now`]: 0, as of rights no longer in force,
    /// when they moved since.
    pub(super) fn rights_at(&self, user: &str, at: u64) -> u64 {
        let rights = read_lock(&self.rights);
        let moved = rights.users.get(user).copied().unwrap_or_default();
        let still = |(number, moved): (u64, u64)| number == 0 || moved < at;
        if still(rights.all) && still(moved) {
            rights.number
        } else {
            0
        }
    }

    /// Forget whose rights moved before `before`: no page is watched for so long.
    pub(super) fn forget_rights(&self, before: u64) {
        let mut rights = write_lock(&self.rights);
        rights.users.retain(|_, (_, at)| *at >= before);
        if rights.users.is_empty() {
            rights.users = HashMap::new();
        }
    }

    pub(super) fn keeps_prints(&self) -> bool {
        self.prints.load(Ordering::Acquire)
    }

    /// A list is read as it was a while ago: keep prints from now on. True for the first who asks.
    pub(super) fn keep_prints(&self, now: u64) -> bool {
        self.behind_at.store(now, Ordering::Release);
        !self.prints.swap(true, Ordering::AcqRel)
    }

    /// Keep no more prints when no list was read so since `before`. True when those there are can go.
    pub(super) fn end_prints(&self, before: u64) -> bool {
        self.behind_at.load(Ordering::Acquire) < before && self.prints.swap(false, Ordering::AcqRel)
    }

    /// The key of the list of `find` when it is held whole.
    pub(super) fn key_of(key: HashKey, find: &ListFind<'_>) -> u64 {
        let filter = find.filter.as_ref();
        let filter = filter.map(|filter| filter_key(key, find.name, filter));
        list_key(key, find, find.own.as_ref(), filter, false)
    }

    /// Hold the list of `find` for a page, or say why it is not watched by its condition: none for one of entities that are not
    /// watched.
    pub(super) fn hold(
        self: &Arc<Self>,
        facade: &EntityFacade,
        key: HashKey,
        find: &ListFind<'_>,
        holder: &Holder,
    ) -> Result<Hold, Option<LeftOut>> {
        let is_ground = find.ground.is_some();
        let of_filter = find.filter.as_ref().map_or(0, bytes_of);
        let whole = find.own.as_ref().map_or(0, bytes_of);
        let conditions = || find.own.iter().chain(&find.filter);
        if whole + of_filter > LIST_BYTES || conditions().any(|condition| longest_text(condition) > TEXT_BYTES) {
            return Err(Some(LeftOut::Length));
        }
        let filter_key = find.filter.as_ref().map(|filter| filter_key(key, find.name, filter));
        let name = list_key(key, find, find.own.as_ref(), filter_key, false);
        if let Some(hold) = self.held_again(name, holder) {
            return hold.map_err(Some);
        }
        self.room(holder, whole, None)?;
        let fails = |err: Error| {
            // the find itself fails with the message
            tracing::debug!("A list of {} is not watched: {err}", find.name);
        };
        let filter = match find.filter.as_ref().zip(filter_key) {
            None => None,
            Some((condition, number)) => {
                let held = read_lock(&self.table)
                    .filters
                    .get(&number)
                    .map(|held| Arc::clone(&held.filter));
                let made = || Filter::made(facade, key, (number, find.name, condition)).map(Arc::new);
                Some(held.map_or_else(made, Ok).map_err(fails).map_err(|()| None)?)
            }
        };
        // of an entity whose records are not watched, its rows in a list are not either
        let numbered = |made: Vec<Made>| {
            let of_watched = made.into_iter().filter_map(|made| {
                // of what a filter is made of nothing is to be missed: any write of such an entity counts for it
                let entity = match cache::watch_plan(facade, &made.entity) {
                    Ok(Some(plan)) => plan.entity,
                    Ok(None) if is_ground => facade.watches().number(&made.entity),
                    _ => return None,
                };
                Some((entity, made))
            });
            of_watched.collect::<Vec<(u32, Made)>>()
        };
        let made_with = |own: Option<&Condition>| {
            let made = made(facade, key, find, own, filter.as_deref());
            let made = made.map_err(fails).map_err(|()| None)?;
            made.map(numbered).ok_or(Some(LeftOut::NotFollowed))
        };
        let mut facets = made_with(find.own.as_ref())?;
        let (mut name, mut own, mut bytes) = (name, find.own.clone(), whole);
        if is_ground {
            if self.is_crowded(&facets, holder.most) {
                return Err(Some(LeftOut::EntityLists));
            }
        } else if self.is_full(&facets, holder, 1).is_some() {
            // the lists of the entity past the limit are told apart by one equality, and by what their users may see
            own = narrowest(find.own.as_ref());
            name = list_key(key, find, own.as_ref(), filter_key, true);
            if let Some(hold) = self.held_again(name, holder) {
                return hold.map_err(Some);
            }
            bytes = own.as_ref().map_or(0, bytes_of);
            facets = made_with(own.as_ref())?;
            if let Some(why) = self.is_full(&facets, holder, 2) {
                return Err(Some(why));
            }
            self.counts.narrowed.fetch_add(1, Ordering::Relaxed);
        }
        if facets.is_empty() {
            return Err(None);
        }
        bytes += std::mem::size_of::<List>() + facets.iter().map(|(_, made)| made.bytes()).sum::<usize>();
        for (own, filter) in find.readings.iter().flat_map(|readings| readings.iter()) {
            bytes += own.iter().chain(filter).map(bytes_of).sum::<usize>();
        }
        self.room(holder, bytes, filter.as_deref())?;
        let mut wide = Vec::new();
        if find.filter.is_none() && !is_ground {
            wide.extend(facets.iter().map(|(entity, _)| *entity));
            wide.dedup();
        }
        let list = Arc::new(List {
            key: name,
            name: Arc::from(find.name),
            own,
            filter,
            since: first_now(find.now),
            ground: find
                .ground
                .clone()
                .map(|again| Ground::new(again, find.readings.clone(), conditions().any(has_mark), super::now())),
            wide: wide.into_boxed_slice(),
            untold: !is_ground && facets.iter().any(|(_, made)| made.is_untold()),
            bytes,
        });
        let mut facets: Vec<(u32, Arc<Facet>)> = facets
            .into_iter()
            .map(|(entity, made)| (entity, Arc::new(made.of_list(&list))))
            .collect();
        // the room of what they were made of is not to be held with them
        facets.shrink_to_fit();
        Ok(self.of_page(self.put(list, facets, holder), holder))
    }

    /// Put `list` into the table for one page, or take the one there is when another page made it meanwhile.
    fn put(&self, list: Arc<List>, facets: Vec<(u32, Arc<Facet>)>, holder: &Holder) -> Arc<List> {
        let mut table = write_lock(&self.table);
        if let Some(held) = table.lists.get_mut(&list.key) {
            let (list, is_new) = (Arc::clone(&held.list), !held.is_of(&holder.user));
            held.holdings.push(Holding::of(holder));
            if is_new {
                table.charge(&holder.user, &list, &entities_of(&facets));
            }
            return list;
        }
        table.add_filter(&list);
        table.charge(&holder.user, &list, &entities_of(&facets));
        let entities = table.entities_with(&list);
        let mut named = Vec::new();
        let mut is_unsaid = false;
        for (entity, facet) in &facets {
            let of = Arc::make_mut(entities.entry(*entity).or_default());
            is_unsaid |= of.needs.add(facet.by_hash()) || of.count == 0;
            if of.add(facet) {
                named.push(*entity);
            }
        }
        named.into_iter().for_each(|entity| table.name_values(entity));
        if is_unsaid && self.among.load(Ordering::Acquire) {
            self.unsaid.store(true, Ordering::Release);
        }
        table.bytes += list.bytes;
        let held = Held {
            list: Arc::clone(&list),
            facets,
            holdings: vec![Holding::of(holder)],
        };
        table.lists.insert(list.key, held);
        self.len.store(table.lists.len(), Ordering::Release);
        list
    }

    fn of_page(self: &Arc<Self>, list: Arc<List>, holder: &Holder) -> Hold {
        Hold {
            lists: Arc::clone(self),
            list,
            user: Arc::clone(&holder.user),
            set: None,
            stands: false,
            behind: holder.behind,
        }
    }

    /// One more page for the list `key`; none when it is not held.
    fn held_again(self: &Arc<Self>, key: u64, holder: &Holder) -> Option<Result<Hold, LeftOut>> {
        let mut table = write_lock(&self.table);
        let held = table.lists.get(&key)?;
        let list = Arc::clone(&held.list);
        // however many of a user's pages have it, it takes its room once
        if !held.is_of(&holder.user) {
            let more = table.more_of_user(&holder.user, list.bytes, list.filter.as_deref());
            if table.of_user(&holder.user) + more > holder.user_bytes {
                return Some(Err(LeftOut::UserPercent));
            }
            // it is judged already, so it does not count for how many may be
            let entities = entities_of(&held.facets);
            table.charge(&holder.user, &list, &entities);
        }
        table.lists.get_mut(&key)?.holdings.push(Holding::of(holder));
        drop(table);
        Some(Ok(self.of_page(list, holder)))
    }

    /// Whether a list of `bytes` more with the filter `filter` fits into the memory, for all and for the user of the page.
    fn room(&self, holder: &Holder, bytes: usize, filter: Option<&Filter>) -> Result<(), LeftOut> {
        let table = read_lock(&self.table);
        let is_held = |filter: &&Filter| table.filters.contains_key(&filter.key);
        let of_filter = filter
            .filter(|filter| !is_held(filter))
            .map_or(0, |filter| filter.bytes);
        let of_user = table.of_user(&holder.user) + table.more_of_user(&holder.user, bytes, filter);
        if table.bytes + bytes + of_filter > holder.bytes {
            Err(LeftOut::Memory)
        } else if of_user > holder.user_bytes {
            Err(LeftOut::UserPercent)
        } else {
            Ok(())
        }
    }

    /// Whether an entity of `facets` has all the lists it may, `times` as many as are judged whole, or all that one user may
    /// have of them: so no few users take the room of all.
    fn is_full(&self, facets: &[(u32, Made)], holder: &Holder, times: usize) -> Option<LeftOut> {
        let table = read_lock(&self.table);
        let is_over = |counts: &dyn Fn(u32) -> usize, most: usize| {
            facets
                .iter()
                .any(|(entity, _)| counts(*entity) >= most.saturating_mul(times))
        };
        let of_all = |entity| table.entities.get(&entity).map_or(0, |of| of.count);
        let of_user = |entity| {
            let of = table.users.get(&holder.user);
            of.and_then(|of| of.facets.get(&entity)).copied().unwrap_or(0)
        };
        if is_over(&of_all, holder.most) {
            Some(LeftOut::EntityLists)
        } else {
            is_over(&of_user, holder.user_most).then_some(LeftOut::UserPercent)
        }
    }

    /// Whether a row of one of `facets`, all of a ground, may be of `most` others too, by the equality that tells it best from
    /// them. There may be any number of them that no row has in common: each user has finds of their own.
    fn is_crowded(&self, facets: &[(u32, Made)], most: usize) -> bool {
        let table = read_lock(&self.table);
        let others = |(entity, made): &(u32, Made)| {
            let of = table.grounds.get(entity);
            of.map_or(0, |of| {
                of.best_term(&made.terms).map_or(of.others.len(), |(_, crowd)| crowd)
            })
        };
        facets.iter().any(|facet| others(facet) >= most)
    }

    fn release(&self, key: u64, (user, set, stands): (&Arc<str>, Option<u32>, bool)) {
        let mut table = write_lock(&self.table);
        let Some(held) = table.lists.get_mut(&key) else {
            return;
        };
        let its = |holding: &Holding| holding.set == set && holding.stands == stands && holding.user == *user;
        if let Some(at) = held.holdings.iter().position(its) {
            held.holdings.swap_remove(at);
        }
        let (list, is_held, is_theirs) = (Arc::clone(&held.list), !held.holdings.is_empty(), held.is_of(user));
        if !is_theirs {
            let entities = entities_of(&held.facets);
            table.discharge(user, &list, &entities);
        }
        if is_held {
            return;
        }
        let Some(held) = table.lists.remove(&key) else {
            return;
        };
        table.bytes -= list.bytes;
        table.remove_filter(&list);
        let entities = table.entities_with(&list);
        let mut named = Vec::new();
        for (entity, facet) in &held.facets {
            if let Some(of) = entities.get_mut(entity) {
                let of = Arc::make_mut(of);
                of.needs.remove(&facet.by_hash());
                if of.remove(facet) {
                    named.push(*entity);
                }
                if of.count == 0 {
                    entities.remove(entity);
                }
            }
        }
        named.into_iter().for_each(|entity| table.name_values(entity));
        if table.lists.is_empty() {
            let others = std::mem::take(&mut table.others);
            let of_others: Vec<u32> = others.keys().copied().collect();
            *table = Table {
                others,
                ..Table::default()
            };
            of_others.into_iter().for_each(|entity| table.name_values(entity));
        }
        self.len.store(table.lists.len(), Ordering::Release);
    }

    /// Add the sets that show the list `key` to `out`. Answers whether a page that is still being made holds it, and whether a
    /// watch that stands does.
    pub(super) fn sets(&self, key: u64, out: &mut Vec<u32>) -> (bool, bool) {
        let table = read_lock(&self.table);
        let holdings = table.lists.get(&key).map_or(&[][..], |held| &held.holdings);
        out.extend(holdings.iter().filter_map(|holding| holding.set));
        let any = |stands| {
            holdings
                .iter()
                .any(|holding| holding.set.is_none() && holding.stands == stands)
        };
        (any(false), any(true))
    }

    /// Whether a page has the list `key`.
    pub(super) fn is_held(&self, key: u64) -> bool {
        read_lock(&self.table).lists.contains_key(&key)
    }

    /// Of those who have the list `key` the one with the least by `had`: the first with nothing, and none beyond the first
    /// `most` of them.
    pub(super) fn user_with_least(&self, key: u64, most: usize, had: impl Fn(&str) -> usize) -> Option<Arc<str>> {
        let table = read_lock(&self.table);
        let mut seen: Vec<&Arc<str>> = Vec::new();
        let mut least: Option<(usize, &Arc<str>)> = None;
        for holding in &table.lists.get(&key)?.holdings {
            // the pages of one user mostly stand together
            if seen.last() == Some(&&holding.user) || seen.contains(&&holding.user) {
                continue;
            }
            let had = had(&holding.user);
            if least.is_none_or(|(least, _)| had < least) {
                least = Some((had, &holding.user));
            }
            seen.push(&holding.user);
            if had == 0 || seen.len() >= most {
                break;
            }
        }
        least.map(|(_, user)| Arc::clone(user))
    }

    /// The facets of the lists of `entity`.
    pub(super) fn of(&self, entity: u32) -> Option<Arc<OfEntity>> {
        if self.is_empty() {
            return None;
        }
        read_lock(&self.table).entities.get(&entity).cloned()
    }

    /// The facets of the grounds of `entity`.
    pub(super) fn grounds_of(&self, entity: u32) -> Option<Arc<OfEntity>> {
        if self.is_empty() {
            return None;
        }
        read_lock(&self.table).grounds.get(&entity).cloned()
    }

    /// The names of the fields of `entity` that lists and grounds are judged by, here and on other members, sorted: what is kept of
    /// a row that is written until its commit. None when there are no lists of it.
    pub(super) fn values(&self, entity: u32) -> Option<Arc<[Arc<str>]>> {
        if self.is_empty() && !self.has_others.load(Ordering::Acquire) {
            return None;
        }
        read_lock(&self.table).values.get(&entity).cloned()
    }

    /// The keys of the lists of `entity` that no filter is of, and whether there are others.
    pub(super) fn unfiltered(&self, entity: u32) -> (Vec<u64>, bool) {
        let of = self.of(entity);
        let lists = of.iter().flat_map(|of| of.facets()).map(|facet| &facet.list);
        let (wide, others): (Vec<_>, Vec<_>) = lists.partition(|list| list.wide.contains(&entity));
        let mut keys: Vec<u64> = wide.into_iter().map(|list| list.key).collect();
        keys.sort_unstable();
        keys.dedup();
        (keys, !others.is_empty())
    }

    /// The facets of the list `key`, each with the number of its entity.
    pub(super) fn facets(&self, key: u64) -> Vec<(u32, Arc<Facet>)> {
        let table = read_lock(&self.table);
        table
            .lists
            .get(&key)
            .map(|held| held.facets.clone())
            .unwrap_or_default()
    }
}

/// The entity of each of `facets`.
fn entities_of(facets: &[(u32, Arc<Facet>)]) -> Vec<u32> {
    facets.iter().map(|(entity, _)| *entity).collect()
}

impl Held {
    /// Whether a page of `user` has it.
    fn is_of(&self, user: &str) -> bool {
        self.holdings.iter().any(|holding| *holding.user == *user)
    }
}

impl Holding {
    fn of(holder: &Holder) -> Self {
        Self {
            user: Arc::clone(&holder.user),
            set: None,
            stands: false,
        }
    }
}

impl Table {
    /// Where the facets of `list` stand.
    fn entities_with(&mut self, list: &List) -> &mut HashMap<u32, Arc<OfEntity>> {
        if list.ground.is_some() {
            &mut self.grounds
        } else {
            &mut self.entities
        }
    }

    /// Gather the names of the fields that the facets of `entity` are judged by.
    fn name_values(&mut self, entity: u32) {
        let of_both = [self.entities.get(&entity), self.grounds.get(&entity)];
        let mut names: Vec<Arc<str>> = of_both
            .into_iter()
            .flatten()
            .flat_map(|of| of.judged.keys().cloned())
            .collect();
        let others = self.others.get(&entity);
        if of_both.iter().all(Option::is_none) && others.is_none() {
            self.values.remove(&entity);
            return;
        }
        names.extend(
            others
                .iter()
                .flat_map(|of| &of.fields)
                .map(|(name, _)| Arc::clone(name)),
        );
        names.sort_unstable();
        names.dedup();
        self.values.insert(entity, names.into());
    }

    fn of_user(&self, user: &str) -> usize {
        self.users.get(user).map_or(0, |of| of.bytes)
    }

    /// How much more `user` holds with a list of `bytes` that has the filter `filter`.
    fn more_of_user(&self, user: &str, bytes: usize, filter: Option<&Filter>) -> usize {
        let has = |filter: &&Filter| {
            let held = self.filters.get(&filter.key);
            held.is_some_and(|held| held.users.contains_key(user))
        };
        bytes + filter.filter(|filter| !has(filter)).map_or(0, |filter| filter.bytes)
    }

    /// `user` has the list `list`, which they had not, with a facet of each of `entities`.
    fn charge(&mut self, user: &Arc<str>, list: &List, entities: &[u32]) {
        let mut bytes = list.bytes;
        if let Some(held) = list
            .filter
            .as_ref()
            .and_then(|filter| self.filters.get_mut(&filter.key))
        {
            let lists = held.users.entry(Arc::clone(user)).or_insert(0);
            *lists += 1;
            if *lists == 1 {
                bytes += held.filter.bytes;
            }
        }
        let of = self.users.entry(Arc::clone(user)).or_default();
        of.bytes += bytes;
        if list.ground.is_none() {
            for entity in entities {
                *of.facets.entry(*entity).or_insert(0) += 1;
            }
        }
    }

    /// `user` has the list `list` no more.
    fn discharge(&mut self, user: &Arc<str>, list: &List, entities: &[u32]) {
        let mut bytes = list.bytes;
        if let Some(held) = list
            .filter
            .as_ref()
            .and_then(|filter| self.filters.get_mut(&filter.key))
        {
            if let Some(lists) = held.users.get_mut(user) {
                *lists -= 1;
                if *lists == 0 {
                    held.users.remove(user);
                    bytes += held.filter.bytes;
                }
            }
        }
        let Some(of) = self.users.get_mut(user) else {
            return;
        };
        of.bytes = of.bytes.saturating_sub(bytes);
        if list.ground.is_none() {
            for entity in entities {
                if let Some(count) = of.facets.get_mut(entity) {
                    *count -= 1;
                    if *count == 0 {
                        of.facets.remove(entity);
                    }
                }
            }
        }
        if of.bytes == 0 {
            self.users.remove(user);
        }
    }

    /// One more list has the filter of `list`.
    fn add_filter(&mut self, list: &List) {
        let Some(filter) = &list.filter else {
            return;
        };
        if let Some(held) = self.filters.get_mut(&filter.key) {
            held.lists += 1;
            return;
        }
        self.bytes += filter.bytes;
        let held = HeldFilter {
            filter: Arc::clone(filter),
            lists: 1,
            users: HashMap::new(),
        };
        self.filters.insert(filter.key, held);
    }

    fn remove_filter(&mut self, list: &List) {
        let Some(filter) = &list.filter else {
            return;
        };
        let Some(held) = self.filters.get_mut(&filter.key) else {
            return;
        };
        held.lists -= 1;
        if held.lists == 0 {
            self.bytes -= held.filter.bytes;
            self.filters.remove(&filter.key);
        }
    }
}

impl OfField {
    fn each<'f>(&'f self, each: &mut impl FnMut(&'f Arc<Facet>)) {
        self.facets().for_each(each);
    }

    /// Each facet once: one with several hashes stands under each of them.
    fn facets(&self) -> impl Iterator<Item = &Arc<Facet>> {
        self.by_hash.iter().flat_map(|(hash, facets)| {
            facets
                .iter()
                .filter(move |facet| facet.found_by().first() == Some(hash))
        })
    }
}

/// One more of each of `names`. True when one of them is new.
fn count_in(counts: &mut HashMap<Arc<str>, usize>, names: &[Arc<str>]) -> bool {
    let before = counts.len();
    for name in names {
        *counts.entry(Arc::clone(name)).or_insert(0) += 1;
    }
    counts.len() > before
}

/// One less of each. True when one of them is no more.
fn count_out(counts: &mut HashMap<Arc<str>, usize>, names: &[Arc<str>]) -> bool {
    let before = counts.len();
    for name in names {
        if let Some(count) = counts.get_mut(name) {
            *count -= 1;
            if *count == 0 {
                counts.remove(name);
            }
        }
    }
    counts.len() < before
}

impl OfEntity {
    /// Each facet once.
    pub(super) fn facets(&self) -> impl Iterator<Item = &Arc<Facet>> {
        self.by_field.values().flat_map(OfField::facets).chain(&self.others)
    }

    /// The fields whose hashes say something of the lists, which a print has.
    pub(super) fn hashed(&self) -> Vec<(Arc<str>, Column)> {
        let columns = self.needs.columns();
        columns.map(|(name, column)| (Arc::clone(name), *column)).collect()
    }

    /// The facets that the row `row` may have to do with, each once; with `sure` by those values alone that are. What each that
    /// is looked at costs is counted by `judging`.
    pub(super) fn found<'f>(
        &'f self,
        row: &Wrote<'_>,
        sure: bool,
        judging: &Judging,
        mut each: impl FnMut(&'f Arc<Facet>),
    ) {
        let is_update = row.was.is_some() && row.is.is_some();
        let fields = row.fields.filter(|_| is_update);
        let goes_by_none =
            |fields: &[Arc<str>]| self.any_field == 0 && !fields.iter().any(|name| self.fields.contains_key(name));
        if fields.is_some_and(goes_by_none) {
            return;
        }
        let mut each = |facet: &'f Arc<Facet>| {
            let names = fields.map_or(0, |fields| fields.len() * facet.fields().len());
            judging.takes(FACET_STEPS + names / NAMES_STEP);
            if !is_update || facet.goes_by(fields) {
                each(facet);
            }
        };
        for (name, field) in &self.by_field {
            let hash = |state: &dyn Version| match state.cell(name, sure) {
                Cell::Unknown => None,
                Cell::Hash(hash) => Some(hash),
                Cell::Value(value) if value.is_null() => Some(NULL_HASH),
                // no facet asks for a value: any stands for one that none of them has
                Cell::Value(value) => field
                    .column
                    .as_ref()
                    .map_or(Some(NULL_HASH + 1), |column| column.hash(value)),
            };
            let hashes = [row.was.map(hash), row.is.map(hash)];
            if hashes.contains(&Some(None)) {
                field.each(&mut each);
                continue;
            }
            let [was, is] = hashes.map(Option::flatten);
            for (hash, known) in [(was, None), (is, was)] {
                let facets = hash.and_then(|hash| field.by_hash.get(&hash));
                for facet in facets.into_iter().flatten() {
                    // one that the row before led to already
                    if !known.is_some_and(|known| facet.found_by().contains(&known)) {
                        each(facet);
                    }
                }
            }
        }
        self.others.iter().for_each(&mut each);
    }

    /// Which of `terms` tells a facet best from those there are, and how many of them a row that it finds has to do with: the
    /// fewest under its hashes.
    fn best_term(&self, terms: &[Term]) -> Option<(usize, usize)> {
        let crowd = |at: usize| {
            let term = &terms[at];
            let of_field = self.by_field.get(&term.field);
            let held = |hash: &u64| of_field.and_then(|of| of.by_hash.get(hash)).map_or(0, Vec::len);
            (term.hashes.iter().map(held).max().unwrap_or(0), term.hashes.len())
        };
        let usable = (0..terms.len()).filter(|at| !terms[*at].hashes.is_empty());
        let (at, (crowd, _)) = usable.map(|at| (at, crowd(at))).min_by_key(|(_, crowd)| *crowd)?;
        Some((at, crowd))
    }

    /// True when it is judged by fields that none was before, or is the first.
    fn add(&mut self, facet: &Arc<Facet>) -> bool {
        self.count += 1;
        count_in(&mut self.fields, facet.fields());
        let is_new = count_in(&mut self.judged, &facet.values()) || self.count == 1;
        self.any_field += usize::from(facet.goes_by_any());
        let Some((at, _)) = self.best_term(&facet.terms) else {
            self.others.push(Arc::clone(facet));
            return is_new;
        };
        facet.find_by(at);
        let term = &facet.terms[at];
        let of_field = self.by_field.entry(Arc::clone(&term.field)).or_default();
        of_field.count += 1;
        of_field.column = of_field.column.or(term.column);
        for hash in &term.hashes {
            of_field.by_hash.entry(*hash).or_default().push(Arc::clone(facet));
        }
        is_new
    }

    /// True when no other is judged by one of its fields, or it was the last.
    fn remove(&mut self, facet: &Arc<Facet>) -> bool {
        self.count -= 1;
        count_out(&mut self.fields, facet.fields());
        let is_gone = count_out(&mut self.judged, &facet.values()) || self.count == 0;
        self.any_field -= usize::from(facet.goes_by_any());
        let out = |facets: &mut Vec<Arc<Facet>>| {
            if let Some(at) = facets.iter().position(|held| Arc::ptr_eq(held, facet)) {
                facets.swap_remove(at);
            }
        };
        let Some(term) = facet.found_term() else {
            out(&mut self.others);
            return is_gone;
        };
        let Some(of_field) = self.by_field.get_mut(&term.field) else {
            return is_gone;
        };
        for hash in &term.hashes {
            if let Some(facets) = of_field.by_hash.get_mut(hash) {
                out(facets);
                if facets.is_empty() {
                    of_field.by_hash.remove(hash);
                }
            }
        }
        of_field.count -= 1;
        if of_field.count == 0 {
            self.by_field.remove(&term.field);
        }
        is_gone
    }
}

/// The number of the filter `filter` of finds of `name`.
fn filter_key(key: HashKey, name: &str, filter: &Condition) -> u64 {
    let mut text = String::with_capacity(256);
    cache::write_condition(filter, &mut text);
    key_of(key, ["filter", name, &text])
}

fn key_of(key: HashKey, parts: [&str; 3]) -> u64 {
    let mut hasher = SipHasher13::new_with_key(key.bytes());
    for part in parts {
        hasher.write(part.as_bytes());
        hasher.write_u8(0xff);
    }
    hasher.finish()
}

/// The key of the list of `find` with its own condition `own`; `narrowed`, when that is one equality of it.
fn list_key(key: HashKey, find: &ListFind<'_>, own: Option<&Condition>, filter: Option<u64>, narrowed: bool) -> u64 {
    let mut text = String::with_capacity(256);
    if let Some(own) = own {
        cache::write_condition(own, &mut text);
    }
    if let Some(members) = &find.members {
        // the rows of the others are not told of
        text.push_str(&format!("\u{1}members {members:?}"));
    }
    text.push('\u{1}');
    if let Some(filter) = filter {
        text.push_str(&filter.to_string());
    }
    text.push('\u{1}');
    if !narrowed {
        if let Some(again) = &find.ground {
            // a debug text tells any two apart
            text.push_str(&format!("{again:?}\u{1}"));
        }
        let mut names = find.order.clone();
        names.sort_unstable();
        names.dedup();
        for name in names {
            text.push_str(name);
            text.push('\u{1}');
        }
        if let Some(selected) = &find.distinct {
            text.push_str(&format!("distinct {selected:?}\u{1}"));
        }
    }
    let kind = match &find.ground {
        Some(_) => "ground",
        None if narrowed => "narrowed",
        None => "list",
    };
    key_of(key, [kind, find.name, &text])
}
