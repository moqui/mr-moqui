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
//! What a user's entity filters were made of (docs/logic/Entity-Watch.md). The map of a filter may read the database: which
//! projects someone is on, which organizations they work for. A page rests on what its maps read, as on the rights of its user:
//! when one of those finds would answer otherwise now the filter is another one, and the page is told nothing more by the old
//! one but that it is to be read again.
//!
//! Each find of a map is held as the lists of pages are ([`super::lists`]), as a [`Ground`]. A commit that wrote a row that may
//! be of it puts it in doubt, and the database is asked again, not on the writer's thread, whether it answers as it did: the
//! answers are told apart by a hash. While one is in doubt what is to be told to the pages that rest on it waits.
//!
//! A map that reads in a way that is not followed (SQL of its own, an iterator, very many rows) makes a filter whose lists are
//! not watched by their conditions.

use std::cell::{Cell, RefCell};
use std::hash::Hasher;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use jiff::Timestamp;
use moqui_db::sql::OrderBy;
use moqui_lib::error::Error;
use moqui_lib::object::{to_plain_string, Value};
use siphasher::sip::SipHasher13;

use super::super::facade::EntityFacade;
use super::super::value::FieldMap;
use super::answer::at;
use super::facet::List;
use super::key::HashKey;
use super::lists::Hold;
use super::read;

/// The most rows of one find of a map that is followed.
const ROWS: usize = 5_000;
/// The most finds that one page rests on.
pub(super) const GROUNDS: usize = 60;
/// How long the answer of a find that goes by the time counts, in milliseconds: then it is in doubt without a write.
const TIMED: u64 = 60_000;
/// How long a find that was asked for is not asked for again, in milliseconds, however often it comes into doubt; sooner when
/// something waits for it.
const AGAIN: u64 = 5_000;
/// Stands for the answer of a find that failed: no page rests on it.
const FAILED: u64 = u64::MAX;

/// A find of a map beside its conditions: what it takes to make it again.
#[derive(Clone, Debug, Default)]
pub(crate) struct Again {
    /// The fields it selects, none for all of them.
    pub(crate) selected: Vec<String>,
    pub(crate) order: Vec<OrderBy>,
    pub(crate) limit: Option<i64>,
    pub(crate) offset: Option<i64>,
    pub(crate) distinct: bool,
    /// It counts the rows and reads none of them.
    pub(crate) counts: bool,
}

/// The state of a find that filters rest on.
#[derive(Debug)]
pub(super) struct Ground {
    pub(super) again: Again,
    /// Its condition goes by the time.
    timed: bool,
    /// How often it came into doubt, and the number of that when it was last asked for.
    doubts: AtomicU64,
    settled: AtomicU64,
    /// The answer it had then, or as the first page read it, as a hash; 0 before that.
    answer: AtomicU64,
    /// When that was, in milliseconds of [`super::now`], or when it was made.
    at: AtomicU64,
    /// Pages rest on more than one answer, so some of them on one that it does not have.
    is_split: AtomicBool,
}

impl Ground {
    pub(super) fn new(again: Again, timed: bool, now: u64) -> Self {
        Self {
            again,
            timed,
            doubts: AtomicU64::new(0),
            settled: AtomicU64::new(0),
            answer: AtomicU64::new(0),
            at: AtomicU64::new(now),
            is_split: AtomicBool::new(false),
        }
    }

    pub(super) fn doubt(&self) {
        self.doubts.fetch_add(1, Ordering::AcqRel);
    }

    pub(super) fn is_doubted(&self) -> bool {
        self.doubts.load(Ordering::Acquire) != self.settled.load(Ordering::Acquire)
    }

    /// Whether the time alone may have changed its answer.
    pub(super) fn is_old(&self, now: u64) -> bool {
        self.timed && self.at.load(Ordering::Acquire) + TIMED < now
    }

    /// Before which time the database is not asked again without need.
    pub(super) fn rests_until(&self) -> u64 {
        match self.settled.load(Ordering::Acquire) {
            0 => 0,
            _ => self.at.load(Ordering::Acquire) + AGAIN,
        }
    }

    /// Whether it has the answer `answer`, as far as it is known.
    pub(super) fn is(&self, answer: u64) -> bool {
        self.answer.load(Ordering::Acquire) == answer
    }

    /// A page read the answer `answer`: what it has, when no other was read before. False when that is another one.
    pub(super) fn first(&self, answer: u64) -> bool {
        let before = self
            .answer
            .compare_exchange(0, answer, Ordering::AcqRel, Ordering::Acquire);
        let is_it = before.is_ok() || before == Err(answer);
        if !is_it {
            self.is_split.store(true, Ordering::Release);
        }
        is_it
    }

    /// Make the find of `list` again. True when some page may rest on another answer than the one it has now.
    pub(super) fn settle(&self, facade: &EntityFacade, key: HashKey, list: &List, now: u64) -> Result<bool, Error> {
        // one that comes while the database is asked is another
        let doubts = self.doubts.load(Ordering::Acquire);
        let answer = self.ask(facade, key, list)?;
        Ok(self.settled_as(answer, doubts, now))
    }

    /// The database did not say: no page rests on it any more.
    pub(super) fn fail(&self, now: u64) {
        self.settled_as(FAILED, self.doubts.load(Ordering::Acquire), now);
    }

    /// The answer is `answer`, as asked for when it had come into doubt `doubts` times. See [`Self::settle`].
    pub(super) fn settled_as(&self, answer: u64, doubts: u64, now: u64) -> bool {
        let is_split = self.is_split.swap(false, Ordering::AcqRel);
        let before = self.answer.swap(answer, Ordering::AcqRel);
        self.at.store(now, Ordering::Release);
        self.settled.store(doubts, Ordering::Release);
        before != answer || is_split
    }

    fn ask(&self, facade: &EntityFacade, key: HashKey, list: &List) -> Result<u64, Error> {
        let again = &self.again;
        let mut find = facade.find(&list.name)?.use_cache(false).disable_authz();
        let now = Timestamp::now();
        let filter = list.filter.as_ref().map(|filter| &filter.condition);
        for condition in list.own.iter().chain(filter) {
            find = find.condition(at(condition, now));
        }
        for name in &again.selected {
            find = find.select_field(name);
        }
        for order in &again.order {
            find = find.order_by_entry(order.clone());
        }
        find = find.distinct(again.distinct);
        if again.counts {
            return Ok(answer_of_count(key, find.count()?));
        }
        let most = i64::try_from(ROWS + 1).unwrap_or(i64::MAX);
        find = find.limit(again.limit.unwrap_or(most).min(most));
        if let Some(offset) = again.offset {
            find = find.offset(offset);
        }
        let rows = find.list()?;
        Ok(answer_of(
            key,
            rows.values().iter().map(|row| row.fields()),
            &again.selected,
        ))
    }
}

/// What stands for the rows of a find: one hash for all orders they may come in. `selected` are the fields it has, none for all.
fn answer_of<'a>(key: HashKey, rows: impl Iterator<Item = &'a FieldMap>, selected: &[String]) -> u64 {
    let (mut sum, mut count) = (0_u64, 0_u64);
    for row in rows {
        let mut hasher = SipHasher13::new_with_key(key.bytes());
        let mut add = |name: &str, value: &Value| {
            hasher.write(name.as_bytes());
            hasher.write_u8(0xff);
            if !value.is_null() {
                hasher.write(to_plain_string(value).as_bytes());
                hasher.write_u8(0xfe);
            }
        };
        if selected.is_empty() {
            row.iter().for_each(|(name, value)| add(name, value));
        } else {
            for name in selected {
                add(name, row.get(name.as_str()).unwrap_or(&Value::Null));
            }
        }
        sum = sum.wrapping_add(hasher.finish());
        count += 1;
    }
    answer_of_numbers(key, &[sum, count])
}

fn answer_of_count(key: HashKey, count: i64) -> u64 {
    answer_of_numbers(key, &[count.unsigned_abs()])
}

fn answer_of_numbers(key: HashKey, numbers: &[u64]) -> u64 {
    let mut hasher = SipHasher13::new_with_key(key.bytes());
    for number in numbers {
        hasher.write(&number.to_le_bytes());
    }
    // the first and the last stand for something else
    hasher.finish().clamp(1, FAILED - 1)
}

/// A find that a filter was made of, with the answer it had.
#[derive(Clone, Debug)]
pub(super) struct Resting {
    pub(super) hold: Arc<Hold>,
    pub(super) answer: u64,
}

/// What a filter's map rests on.
#[derive(Debug, Default)]
pub struct Rest {
    pub(super) grounds: Vec<Resting>,
    /// Something it read is not followed.
    pub(super) lost: bool,
}

impl Rest {
    fn add(&mut self, other: &Self) {
        self.lost |= other.lost;
        for resting in &other.grounds {
            let same = |held: &Resting| held.hold.list.key == resting.hold.list.key && held.answer == resting.answer;
            if !self.grounds.iter().any(same) {
                self.grounds.push(resting.clone());
            }
        }
        if self.grounds.len() > GROUNDS {
            if !self.lost {
                tracing::debug!("The map of an entity filter is not followed: more than {GROUNDS} finds");
            }
            self.lost = true;
        }
    }
}

thread_local! {
    /// What the maps being made on this thread read, each within the one before.
    static MAKING: RefCell<Vec<Rest>> = const { RefCell::new(Vec::new()) };
    /// A filter was made since [`begin_filter`] of what is not followed.
    static LOST: Cell<bool> = const { Cell::new(false) };
}

/// Whether what a map on this thread reads is to be followed: for the page of a tab whose lists are watched.
#[must_use]
pub fn wanted() -> bool {
    read::is_page()
}

/// A map is being made on this thread, until [`Making::end`] or it is dropped.
#[must_use = "what the map reads is followed only while this lives"]
pub struct Making {
    _thread: std::marker::PhantomData<*const ()>,
}

/// Follow what is read on this thread from now on, as what a map rests on. None where nothing is [`wanted`].
pub fn begin() -> Option<Making> {
    if !wanted() {
        return None;
    }
    MAKING.with(|slot| slot.borrow_mut().push(Rest::default()));
    Some(Making {
        _thread: std::marker::PhantomData,
    })
}

impl Making {
    /// The map is made: what it rests on, for one that is kept.
    #[must_use]
    pub fn end(self) -> Arc<Rest> {
        let rest = Arc::new(MAKING.with(|slot| slot.borrow_mut().pop()).unwrap_or_default());
        std::mem::forget(self);
        rests_on(&rest);
        rest
    }
}

impl Drop for Making {
    fn drop(&mut self) {
        // it failed, and so does the find it was made for
        MAKING.with(|slot| drop(slot.borrow_mut().pop()));
        lose("a map within it failed");
    }
}

/// The filter being made on this thread rests on `rest` too: of a map within its own, or one made before and kept.
pub fn rests_on(rest: &Arc<Rest>) {
    let within = MAKING.with(|slot| {
        let mut maps = slot.borrow_mut();
        maps.last_mut().map(|outer| outer.add(rest)).is_some()
    });
    if !within && (rest.lost || !read::rest_on(&rest.grounds)) {
        LOST.with(|lost| lost.set(true));
    }
}

/// Something is read on this thread that is not followed; `why` is for the log.
pub(crate) fn lose(why: &'static str) {
    MAKING.with(|slot| {
        if let Some(rest) = slot.borrow_mut().last_mut() {
            if !rest.lost {
                tracing::debug!("The map of an entity filter is not followed: {why}");
            }
            rest.lost = true;
        }
    });
}

/// Whether a map is being made on this thread whose reads are followed.
#[inline]
pub(crate) fn making() -> bool {
    MAKING.with(|slot| !slot.borrow().is_empty())
}

/// The filter of a list is about to be made on this thread.
pub(crate) fn begin_filter() {
    LOST.with(|lost| lost.set(false));
}

/// Whether the filter made since then rests on what is not followed.
pub(crate) fn is_filter_lost() -> bool {
    LOST.with(Cell::get)
}

/// A find of a map, held from before its query. Dropped with no answer it is one that is not followed.
#[must_use = "a find with no answer is not followed"]
pub(crate) struct Asked {
    hold: Option<Arc<Hold>>,
    key: HashKey,
    selected: Vec<String>,
    done: bool,
}

impl Asked {
    pub(super) fn new(hold: Hold, key: HashKey, selected: Vec<String>) -> Self {
        Self {
            hold: Some(Arc::new(hold)),
            key,
            selected,
            done: false,
        }
    }

    /// The find answered `rows`.
    pub(crate) fn rows<'a>(mut self, rows: impl ExactSizeIterator<Item = &'a FieldMap>) {
        if rows.len() <= ROWS {
            let answer = answer_of(self.key, rows, &self.selected);
            self.found(answer);
        }
    }

    pub(crate) fn count(mut self, count: i64) {
        self.found(answer_of_count(self.key, count));
    }

    /// The find is made another way: nothing was read.
    pub(crate) fn not_made(mut self) {
        self.done = true;
    }

    fn found(&mut self, answer: u64) {
        let Some(hold) = self.hold.take() else {
            return;
        };
        self.done = true;
        // another page rests on another answer: which of them it has now is to be asked for
        hold.compare(answer);
        MAKING.with(|slot| {
            if let Some(rest) = slot.borrow_mut().last_mut() {
                rest.add(&Rest {
                    grounds: vec![Resting { hold, answer }],
                    lost: false,
                });
            }
        });
    }
}

impl Drop for Asked {
    fn drop(&mut self) {
        if !self.done {
            lose("a find that failed or of too many rows");
        }
    }
}
