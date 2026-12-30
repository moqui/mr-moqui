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
//! Whether the user of a list may see a row that was written, where the values do not say it: their entity filter goes by
//! another record. The database is asked, once the write is committed and not on its thread: whether it finds the row by its
//! key with the whole condition of the list, the filter in it. The list is told only when it does; nobody is asked for or told
//! past the limits, never on a guess.
//!
//! What a turn has no room for waits for the next one, within a bound, and the users take turns, so that the many lists of one
//! do not keep those of the others waiting. A question reads in a transaction of its own and ends after [`ONE`].
//!
//! A row that another member of a cluster wrote is named by its key, which came sealed: it is opened for the question alone
//! ([`super::sealed`]).
//!
//! The finds that filters were made of are asked again here too ([`super::grounds`]), before the rows, and those first that news
//! wait for, in turns among the users whose news they are. The rest have a part of each turn as well: they end the pages that
//! rest on them when they answer otherwise.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::hash::{BuildHasher, Hash, Hasher, RandomState};
use std::sync::Arc;
use std::time::{Duration, Instant};

use jiff::Timestamp;
use moqui_db::model::AliasExpr;
use moqui_db::sql::{Condition, FieldRef};
use moqui_lib::error::Error;
use moqui_lib::object::{to_plain_string, Value};
use moqui_lib::sync::lock;
use moqui_vault::keys::Key32;

use super::super::cache;
use super::super::facade::EntityFacade;
use super::facet::{By, Facet};
use super::lists::Silent;
use super::news::{Change, Origin};
use super::sealed;
use super::times::at;
use super::written::Ask;
use super::{now, Watches};

/// The rows one question asks for, any of them.
const ROWS: usize = 50;
/// The rows of one list that wait, and the questions of all.
pub(super) const WAITING_ROWS: usize = 1_000;
const WAITING: usize = 2_000;
/// How long one question may take, and what a turn goes on with another for.
const ONE: Duration = Duration::from_secs(1);
const TURN: Duration = Duration::from_secs(2);
/// How often a failure is logged, in milliseconds.
const WARN: u64 = 60_000;

/// What the database is asked for a row by.
#[derive(Clone)]
pub(super) enum Named {
    /// The values of the fields that are asked for, in their order.
    By(Vec<Value>),
    /// The sealed key of a row that another member of the cluster wrote.
    Sealed(Arc<SealedKey>),
}

pub(super) struct SealedKey {
    /// The key of the message that it came in ([`sealed::of_message`]).
    pub(super) with: Arc<Key32>,
    /// The full name of the row's entity.
    pub(super) entity: Arc<str>,
    /// The key the record is watched by.
    pub(super) record: u64,
    pub(super) sealed: Vec<u8>,
}

/// Rows a list may have, to be asked for together: those of one writer, as a tab is told who wrote.
struct Waiting {
    name: Name,
    facet: Arc<Facet>,
    change: Arc<Change>,
    /// One of those who have the list, whose turn it takes.
    user: Arc<str>,
    is_elsewhere: bool,
    /// Each with a hash of what names it, and those hashes: each row is asked for once.
    rows: VecDeque<(u64, Named)>,
    named: HashSet<u64>,
}

/// What tells the questions that wait apart: the facet, by its place in memory, which the question holds, by what a row is
/// named, who wrote, and whether that was on another member of the cluster.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Name(usize, By, Origin, bool);

/// The questions that wait. What a commit adds to them is found by its name and counted as it comes and goes: a writer looks
/// through none of them.
#[derive(Default)]
pub(super) struct Asks {
    /// By numbers in the order they came.
    waiting: BTreeMap<u64, Waiting>,
    numbers: HashMap<Name, u64>,
    of_user: HashMap<Arc<str>, usize>,
    /// How many questions each user had in the turn before.
    had: HashMap<Arc<str>, usize>,
    last: u64,
    hasher: RandomState,
    /// When a failure was logged last, in milliseconds of [`super::now`].
    warned: u64,
}

impl Waiting {
    /// Add `rows`. Answers how many are left out.
    fn add(&mut self, rows: impl Iterator<Item = (u64, Named)>) -> usize {
        let mut left_out = 0;
        for (hash, row) in rows {
            if self.named.contains(&hash) {
                continue;
            }
            if self.rows.len() < WAITING_ROWS {
                self.named.insert(hash);
                self.rows.push_back((hash, row));
            } else {
                left_out += 1;
            }
        }
        left_out
    }

    /// The next rows to ask for.
    fn take(&mut self) -> Vec<Named> {
        let count = self.rows.len().min(ROWS);
        let mut rows = Vec::with_capacity(count);
        for (hash, row) in self.rows.drain(..count) {
            self.named.remove(&hash);
            rows.push(row);
        }
        rows
    }
}

impl Asks {
    fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }

    fn count_of(&self, user: &str) -> usize {
        self.of_user.get(user).copied().unwrap_or(0)
    }

    /// Keep `ask` for one of those who have its list, as `user_of` finds them by how many each has waiting; one may have
    /// `most`. Answers how many rows are left out.
    fn add(&mut self, ask: Ask, most: usize, user_of: impl FnOnce(&Self) -> Option<Arc<str>>) -> usize {
        let origin = ask.change.origin.clone();
        let name = Name(Arc::as_ptr(&ask.facet) as usize, ask.by, origin, ask.is_elsewhere);
        let hash_of = |row: Named| {
            let mut hasher = self.hasher.build_hasher();
            match &row {
                Named::By(values) => values.iter().for_each(|value| to_plain_string(value).hash(&mut hasher)),
                Named::Sealed(key) => key.record.hash(&mut hasher),
            }
            (hasher.finish(), row)
        };
        let count = ask.rows.len();
        let held = self.numbers.get(&name).and_then(|number| self.waiting.get_mut(number));
        if let Some(held) = held {
            return held.add(ask.rows.into_iter().map(hash_of));
        }
        if self.waiting.len() >= WAITING {
            return count;
        }
        // nobody has the list any more
        let Some(user) = user_of(self) else {
            return 0;
        };
        if self.count_of(&user) >= most {
            return count;
        }
        let mut one = Waiting {
            name,
            facet: ask.facet,
            change: ask.change,
            user,
            is_elsewhere: ask.is_elsewhere,
            rows: VecDeque::new(),
            named: HashSet::new(),
        };
        let left_out = one.add(ask.rows.into_iter().map(hash_of));
        self.last += 1;
        self.put(self.last, one);
        left_out
    }

    fn put(&mut self, number: u64, one: Waiting) {
        *self.of_user.entry(Arc::clone(&one.user)).or_insert(0) += 1;
        self.numbers.insert(one.name.clone(), number);
        self.waiting.insert(number, one);
    }

    fn take(&mut self, number: u64) -> Option<Waiting> {
        let one = self.waiting.remove(&number)?;
        self.numbers.remove(&one.name);
        if let Some(count) = self.of_user.get_mut(&one.user) {
            *count -= 1;
            if *count == 0 {
                self.of_user.remove(&one.user);
            }
        }
        Some(one)
    }

    /// `one` waits on, in its place `number`, with the rows that came for it meanwhile. Answers how many are left out.
    fn put_back(&mut self, number: u64, mut one: Waiting) -> usize {
        let newer = self.numbers.get(&one.name).copied().and_then(|newer| self.take(newer));
        let left_out = newer.map_or(0, |newer| one.add(newer.rows.into_iter()));
        self.put(number, one);
        left_out
    }
}

/// What a turn did so far.
struct Turn {
    began: Instant,
    /// The questions left to it.
    left: usize,
    of_user: HashMap<Arc<str>, usize>,
    of_tab: HashMap<u32, usize>,
}

impl Turn {
    fn is_over(&self) -> bool {
        self.left == 0 || self.began.elapsed() >= TURN
    }
}

impl Watches {
    pub(super) fn keep_asks(&self, asks: Vec<Ask>) {
        if asks.is_empty() {
            return;
        }
        let most = self.settings().max_turn_asks;
        // no more users than that can have all they may at one time, so one of so many has room
        let users = WAITING / most.max(1) + 1;
        let mut left_out = 0;
        for ask in asks {
            let key = ask.facet.list.key;
            // a list that many have takes the turn of the one who has the fewest waiting: one who has all they may keeps nobody
            // else from being told
            left_out += lock(&self.asks).add(ask, most, |asks| {
                self.lists.user_with_least(key, users, |user| asks.count_of(user))
            });
        }
        self.lists.count_silent(Silent::Limit, left_out);
        self.wake();
    }

    /// Whether there is something for [`Self::answer_asks`].
    #[must_use]
    pub fn asks_wait(&self) -> bool {
        !lock(&self.asks).is_empty() || self.lists.has_doubts(now())
    }

    /// Ask the database what the commits since the last time leave open: whether the finds that filters were made of answer as
    /// they did, and whether the users of lists may see the rows written. For the host, with each of its turns: never on the
    /// thread of a write.
    pub fn answer_asks(&self, facade: &EntityFacade) {
        let settings = self.settings();
        let mut turn = Turn {
            began: Instant::now(),
            left: settings.max_turn_asks,
            of_user: HashMap::new(),
            of_tab: HashMap::new(),
        };
        self.settle_doubts(facade, &mut turn);
        // each is looked at once in a turn
        let mut later = Vec::new();
        while !turn.is_over() {
            let Some((number, mut one)) = self.next_ask(&turn) else {
                break;
            };
            let list = one.facet.list.key;
            let Some(tabs) = self.askers(list, one.is_elsewhere) else {
                continue;
            };
            let has_room = |tab: &&u32| turn.of_tab.get(*tab).is_none_or(|count| *count < settings.max_tab_asks);
            let within: Vec<u32> = tabs.iter().filter(has_room).copied().collect();
            if within.is_empty() && !tabs.is_empty() {
                later.push((number, one));
                continue;
            }
            turn.left -= 1;
            *turn.of_user.entry(Arc::clone(&one.user)).or_insert(0) += 1;
            for tab in within {
                *turn.of_tab.entry(tab).or_insert(0) += 1;
            }
            let rows = one.take();
            let taken = rows.len();
            let open = |row| match row {
                Named::By(values) => Some(values),
                Named::Sealed(key) => self.opened(facade, &one.facet, &key),
            };
            let rows: Vec<Vec<Value>> = rows.into_iter().filter_map(open).collect();
            self.lists.count_silent(Silent::Elsewhere, taken - rows.len());
            let sees = is_there(facade, &one.facet, one.name.1, &rows).unwrap_or_else(|_| {
                // not with the message, which may name a value
                self.warn_of("ask for the rows of a list", &one.facet.list.name);
                false
            });
            self.lists.count_asked(sees);
            if sees {
                self.tell_lists(&[(list, one.change)], one.is_elsewhere);
            } else if !one.rows.is_empty() {
                later.push((number, one));
            }
        }
        // a turn that asked for nothing of a user took nothing from the others
        if !turn.of_user.is_empty() {
            lock(&self.asks).had = turn.of_user;
        }
        for (number, one) in later {
            let left_out = lock(&self.asks).put_back(number, one);
            self.lists.count_silent(Silent::Limit, left_out);
        }
        if self.asks_wait() {
            self.wake();
        }
    }

    /// The values of the key `key` as the find of `facet` is asked for them. None when it was not sealed for this member and entity.
    fn opened(&self, facade: &EntityFacade, facet: &Facet, key: &SealedKey) -> Option<Vec<Value>> {
        let plan = cache::watch_plan(facade, &key.entity).ok()??;
        let names: Vec<&str> = plan.maker.names().map(|name| &**name).collect();
        let Some(values) = sealed::open(&key.with, &key.entity, &names, &key.sealed) else {
            self.warn_of("read the key of a row from another member", &key.entity);
            return None;
        };
        let value = |(name, _): &(String, FieldRef)| {
            let at = names.iter().position(|held| held == name)?;
            values.get(at).cloned()
        };
        facet.keys.as_ref()?.iter().map(value).collect()
    }

    /// Ask again for the finds that filters were made of and that a write may have changed: with half of the turn when rows
    /// wait too, and of that with a quarter for those that nobody's news wait for.
    fn settle_doubts(&self, facade: &EntityFacade, turn: &mut Turn) {
        let Some(key) = self.hash_key() else {
            return;
        };
        let (least, most) = if lock(&self.asks).is_empty() {
            (0, TURN)
        } else {
            (turn.left / 2, TURN / 2)
        };
        let room = turn.left - least;
        let for_others = if room > 1 { room.div_ceil(4) } else { 0 };
        self.lists.begin_turn();
        let mut is_any = false;
        while turn.left > least && turn.began.elapsed() < most {
            let now = now();
            let waited = turn.left > least + for_others && turn.began.elapsed() < most * 3 / 4;
            let Some((list, asked)) = self.lists.take_doubt(now, waited) else {
                break;
            };
            // one that no page rests on any more is not asked for
            let Some(ground) = list.ground.as_ref().filter(|_| self.lists.is_held(list.key)) else {
                continue;
            };
            turn.left -= 1;
            is_any = true;
            let settle = || ground.settle(facade, key, &list, (now, asked));
            let moved = apart(facade, &list.name, settle).unwrap_or_else(|_| {
                // no page rests on it any more: each is read again
                ground.fail((now, asked));
                self.warn_of("ask again for what filters were made of", &list.name);
                true
            });
            self.lists.count_asked(moved);
            if moved {
                self.lists.note_moved();
            }
        }
        if is_any {
            // news may wait for them
            self.wake();
        }
    }

    /// The next question, of the user who had the fewest in this turn, and of those who had as many the one who had the fewest
    /// in the turn before: where a turn has no room for all, those who had none begin the next.
    fn next_ask(&self, turn: &Turn) -> Option<(u64, Waiting)> {
        let mut asks = lock(&self.asks);
        let count = |of: &HashMap<Arc<str>, usize>, user: &Arc<str>| of.get(user).copied().unwrap_or(0);
        let had = |one: &Waiting| (count(&turn.of_user, &one.user), count(&asks.had, &one.user));
        let next = *asks.waiting.iter().min_by_key(|(_, one)| had(one))?.0;
        asks.take(next).map(|one| (next, one))
    }

    /// Log a failure to `what` of the entity `name`, once in a while.
    fn warn_of(&self, what: &str, name: &str) {
        let now = now();
        {
            let mut asks = lock(&self.asks);
            if asks.warned != 0 && now < asks.warned + WARN {
                return;
            }
            asks.warned = now;
        }
        tracing::warn!("Entity Watch could not {what} of {name}");
    }
}

/// `body` in a transaction of its own that only reads, of the database of the entity `name`, and for no longer than [`ONE`].
fn apart<T>(facade: &EntityFacade, name: &str, body: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
    facade.transactions_for(name)?.run_reading(ONE, body)
}

/// Whether the find of the list has one of the rows, each named by its values as `by` says.
fn is_there(facade: &EntityFacade, facet: &Facet, by: By, rows: &[Vec<Value>]) -> Result<bool, Error> {
    let list = &facet.list;
    let fields: Vec<&FieldRef> = match by {
        By::Key | By::KeySeen => facet.keys.iter().flatten().map(|(_, field)| field).collect(),
        By::Joined => facet
            .joined_from()
            .into_iter()
            .flatten()
            .map(|(field, _)| field)
            .collect(),
    };
    if fields.is_empty() || rows.is_empty() {
        return Ok(false);
    }
    let row = |values: &Vec<Value>| {
        let named = fields.iter().zip(values);
        Condition::And(
            named
                .map(|(field, value)| Condition::Equals((*field).clone(), value.clone()))
                .collect(),
        )
    };
    let mut find = facade
        .find(&list.name)?
        .use_cache(false)
        .disable_authz()
        .condition(Condition::Or(rows.iter().map(row).collect()));
    let now = Timestamp::now();
    // a row that was in the list for having none of the member has this one now, which the list's own condition may not find
    let own = list.own.as_ref().filter(|_| by != By::KeySeen);
    let filter = list.filter.as_ref().map(|filter| &filter.condition);
    for condition in own.into_iter().chain(filter) {
        find = find.condition(at(condition, list.since, now));
    }
    if let Some(name) = one_field(facade, &list.name)? {
        find = find.select_field(&name);
    }
    apart(facade, &list.name, || Ok(!find.limit(1).list()?.is_empty()))
}

/// A field of the entity or view `name` that tells nothing: of its key, or a plain one.
fn one_field(facade: &EntityFacade, name: &str) -> Result<Option<String>, Error> {
    facade.with_entity(name, |entity, _, _| {
        if !entity.is_view {
            return Ok(entity.pk_field_names().first().map(|name| (*name).to_string()));
        }
        let plain = entity
            .aliases
            .iter()
            .find(|alias| matches!(alias.expr, AliasExpr::Column) && alias.function.is_none());
        Ok(plain.map(|alias| alias.name.clone()))
    })
}
