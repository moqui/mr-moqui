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
//! The finds that filters were made of are asked again here too ([`super::grounds`]), before the rows: a page whose filter is in
//! doubt waits for them.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use jiff::Timestamp;
use moqui_db::model::AliasExpr;
use moqui_db::sql::{Condition, FieldRef};
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use moqui_lib::sync::lock;

use super::super::facade::EntityFacade;
use super::answer::at;
use super::facet::{By, Facet};
use super::news::Change;
use super::written::Ask;
use super::{now, Watches};

/// The rows one question asks for, any of them.
const ROWS: usize = 50;
/// The rows of one list that wait, and the questions of all.
const WAITING_ROWS: usize = 1_000;
const WAITING: usize = 2_000;
/// How long one question may take, and what a turn goes on with another for.
const ONE: Duration = Duration::from_secs(1);
const TURN: Duration = Duration::from_secs(2);
/// How often a failure is logged, in milliseconds.
const WARN: u64 = 60_000;

/// Rows a list may have, to be asked for together: those of one writer, as a tab is told who wrote.
struct Waiting {
    facet: Arc<Facet>,
    by: By,
    change: Arc<Change>,
    /// One of those who have the list, whose turn it takes.
    user: Arc<str>,
    /// The values each is named by.
    rows: VecDeque<Vec<Value>>,
}

/// The questions that wait, in the order they came.
#[derive(Default)]
pub(super) struct Asks {
    waiting: Vec<Waiting>,
    /// When a failure was logged last, in milliseconds of [`super::now`].
    warned: u64,
}

impl Asks {
    /// Keep `ask` for `user`, who may have `most` waiting. Answers how many rows are left out.
    fn add(&mut self, ask: Ask, user: &Arc<str>, most: usize) -> usize {
        let same = |held: &&mut Waiting| {
            held.by == ask.by && Arc::ptr_eq(&held.facet, &ask.facet) && held.change.origin == ask.change.origin
        };
        if let Some(held) = self.waiting.iter_mut().find(same) {
            let mut left_out = 0;
            for row in ask.rows {
                if held.rows.contains(&row) {
                    continue;
                }
                if held.rows.len() < WAITING_ROWS {
                    held.rows.push_back(row);
                } else {
                    left_out += 1;
                }
            }
            return left_out;
        }
        let of_user = self.waiting.iter().filter(|held| held.user == *user).count();
        if self.waiting.len() >= WAITING || of_user >= most {
            return ask.rows.len();
        }
        let left_out = ask.rows.len().saturating_sub(WAITING_ROWS);
        self.waiting.push(Waiting {
            facet: ask.facet,
            by: ask.by,
            change: ask.change,
            user: Arc::clone(user),
            rows: ask.rows.into_iter().take(WAITING_ROWS).collect(),
        });
        left_out
    }
}

/// Whether anybody is to be told when a row of a list is found.
pub(super) enum Askers {
    /// No page would be: each was told to read again, or has another filter now.
    Nobody,
    /// It is not known yet whether their filter is still the one.
    Later,
    /// These tabs; with none a page that is still being made.
    Tabs(Vec<u32>),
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
        let mut left_out = 0;
        for ask in asks {
            let Some(user) = self.lists.user_of(ask.facet.list.key) else {
                continue;
            };
            left_out += lock(&self.asks).add(ask, &user, most);
        }
        self.lists.count_silent(left_out);
        self.wake();
    }

    /// Whether there is something for [`Self::answer_asks`].
    #[must_use]
    pub fn asks_wait(&self) -> bool {
        !lock(&self.asks).waiting.is_empty() || self.lists.has_doubts(now())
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
            let Some(mut one) = self.next_ask(&turn) else {
                break;
            };
            let list = one.facet.list.key;
            let tabs = match self.askers(list) {
                Askers::Nobody => continue,
                Askers::Later => {
                    later.push(one);
                    continue;
                }
                Askers::Tabs(tabs) => tabs,
            };
            let has_room = |tab: &&u32| turn.of_tab.get(*tab).is_none_or(|count| *count < settings.max_tab_asks);
            let within: Vec<u32> = tabs.iter().filter(has_room).copied().collect();
            if within.is_empty() && !tabs.is_empty() {
                later.push(one);
                continue;
            }
            turn.left -= 1;
            *turn.of_user.entry(Arc::clone(&one.user)).or_insert(0) += 1;
            for tab in within {
                *turn.of_tab.entry(tab).or_insert(0) += 1;
            }
            let rows: Vec<Vec<Value>> = one.rows.drain(..one.rows.len().min(ROWS)).collect();
            let sees = is_there(facade, &one.facet, one.by, &rows).unwrap_or_else(|_| {
                // not with the message, which may name a value
                self.warn_of("ask for the rows of a list", &one.facet.list.name);
                false
            });
            self.lists.count_asked(sees);
            if sees {
                self.tell_lists(&[(list, one.change)]);
            } else if !one.rows.is_empty() {
                later.push(one);
            }
        }
        if !later.is_empty() {
            let mut asks = lock(&self.asks);
            // before those that came meanwhile
            later.append(&mut asks.waiting);
            asks.waiting = later;
        }
        if self.asks_wait() {
            self.wake();
        }
    }

    /// Ask again for the finds that filters were made of and that a write may have changed: with half of the turn when rows
    /// wait too.
    fn settle_doubts(&self, facade: &EntityFacade, turn: &mut Turn) {
        let Some(key) = self.hash_key() else {
            return;
        };
        let (least, most) = if lock(&self.asks).waiting.is_empty() {
            (0, TURN)
        } else {
            (turn.left / 2, TURN / 2)
        };
        let mut is_any = false;
        while turn.left > least && turn.began.elapsed() < most {
            let now = now();
            let Some(list) = self.lists.take_doubt(now) else {
                break;
            };
            // one that no page rests on any more is not asked for
            let Some(ground) = list.ground.as_ref().filter(|_| self.lists.user_of(list.key).is_some()) else {
                continue;
            };
            turn.left -= 1;
            is_any = true;
            let moved = apart(facade, &list.name, || ground.settle(facade, key, &list, now)).unwrap_or_else(|_| {
                // no page rests on it any more: each is read again
                ground.fail(now);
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

    /// The next question, of the user who had the fewest in this turn.
    fn next_ask(&self, turn: &Turn) -> Option<Waiting> {
        let mut asks = lock(&self.asks);
        let had = |one: &Waiting| turn.of_user.get(&one.user).copied().unwrap_or(0);
        let next = asks.waiting.iter().enumerate().min_by_key(|(_, one)| had(one))?.0;
        Some(asks.waiting.remove(next))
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
    if fields.is_empty() {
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
        find = find.condition(at(condition, now));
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
