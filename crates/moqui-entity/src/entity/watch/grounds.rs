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
//! answers are told apart by a hash.
//!
//! Rows of what maps read may be written all the time, so that some find of a page is always in doubt. What is to be told of a
//! commit therefore waits for no moment at which none is, but until each find of the page has answered as it did to a question
//! that was begun after that commit ([`super::lists::Lists::validity`]). That tells nobody of what they may not see: the find
//! answered so when the page was read, before the commit, and it does after it. So it did at the commit, the filter of the user
//! was then the one the page was judged by, and the page read at that moment would have shown them the row. What a later commit
//! takes away is no matter for that: news of what that one and those after it wrote wait for questions of their own, which
//! find the other answer. One thing is not seen, as it was not when all finds were to be free of doubt at one moment: a right
//! that was taken away and given back between two questions. Its user may be told of what was written meanwhile, having had the
//! right before and having it again.
//!
//! A map may name what a service put into the user's context before, as the organizations they work for. What that service read is
//! followed in the same way ([`read::Setup`]), once for the page.
//!
//! A map may go by the time, and so may what it reads. The times it was given as now are noted ([`gave_now`]): wherever one of
//! them is in the filter, or in a find of the map, it stands for now, and goes on with the clock. Any other time may have been
//! now and nobody knows, such as one of the last minute: where a right goes by it, it is taken so that it only takes away
//! ([`Unsure`]).
//!
//! Rows may be sorted out by their dates after the find, as those of a cached one are: their find answers the same when a date comes.
//! So the next date of them is noted ([`goes_by_date`]), and what a page was read by holds until then.
//!
//! A map that reads in a way that is not followed (SQL of its own, an iterator, very many rows) makes a filter whose lists are
//! not watched by their conditions.

use std::cell::{Cell, RefCell};
use std::hash::Hasher;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use jiff::Timestamp;
use moqui_db::sql::{Condition, OrderBy};
use moqui_lib::error::Error;
use moqui_lib::object::{to_plain_string, Value};
use siphasher::sip::SipHasher13;

use super::super::facade::EntityFacade;
use super::super::value::FieldMap;
use super::facet::List;
use super::key::HashKey;
use super::lists::{Hold, LeftOut};
use super::read;
use super::times::{at, Times};

/// The most rows of one find of a map that is followed.
const ROWS: usize = 5_000;
/// The most finds that one page rests on.
pub(super) const GROUNDS: usize = 60;
/// How long the answer of a find that goes by the time counts, in milliseconds: then it is in doubt without a write.
const TIMED: u64 = 60_000;
/// How long a find that was asked for is not asked for again, in milliseconds, however often it comes into doubt; sooner when
/// something waits for it.
const AGAIN: u64 = 5_000;
/// Stands for the answer of a find that failed, or has no one answer: no page rests on it.
const FAILED: u64 = u64::MAX;
/// The most times that maps are given as now which are noted: a map asks once, or for each of a few things.
const NOWS: usize = 100;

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

/// The own condition and the filter of a find of a map with each time in them that may have been now as it was given, and with
/// all of those as now.
pub(super) type Readings = [(Option<Condition>, Option<Condition>); 2];

/// The state of a find that filters rest on.
pub(super) struct Ground {
    pub(super) again: Again,
    /// What it is asked with, when that is not the condition of its list alone.
    readings: Option<Box<Readings>>,
    /// Its condition goes by the time.
    timed: bool,
    /// How often it came into doubt, and the number of that when it was last asked for.
    doubts: AtomicU64,
    settled: AtomicU64,
    /// The answer it had then, or as the first page read it, as a hash; 0 before that.
    answer: AtomicU64,
    /// The number of the last question it answered ([`super::lists::Lists::asked`]); 0 before the first.
    confirmed: AtomicU64,
    /// When that was, in milliseconds of [`super::now`], or when it was made.
    at: AtomicU64,
    /// Pages rest on more than one answer, so some of them on one that it does not have.
    is_split: AtomicBool,
}

impl Ground {
    pub(super) fn new(again: Again, readings: Option<Box<Readings>>, timed: bool, now: u64) -> Self {
        Self {
            again,
            timed: timed || readings.is_some(),
            readings,
            doubts: AtomicU64::new(0),
            settled: AtomicU64::new(0),
            answer: AtomicU64::new(0),
            confirmed: AtomicU64::new(0),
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

    /// The number of the last question that it answered: the answer it has now is of that one or a later one.
    pub(super) fn confirmed(&self) -> u64 {
        self.confirmed.load(Ordering::Acquire)
    }

    /// Make the find of `list` again, as the question `asked`. True when some page may rest on another answer than the one it
    /// has now.
    pub(super) fn settle(
        &self,
        facade: &EntityFacade,
        key: HashKey,
        list: &List,
        (now, asked): (u64, u64),
    ) -> Result<bool, Error> {
        // one that comes while the database is asked is another
        let doubts = self.doubts.load(Ordering::Acquire);
        let answer = self.ask(facade, key, list)?;
        Ok(self.settled_as(answer, doubts, (now, asked)))
    }

    /// The database did not say: no page rests on it any more.
    pub(super) fn fail(&self, when: (u64, u64)) {
        self.settled_as(FAILED, self.doubts.load(Ordering::Acquire), when);
    }

    /// The answer to the question `asked` is `answer`, as asked for when it had come into doubt `doubts` times. See
    /// [`Self::settle`].
    pub(super) fn settled_as(&self, answer: u64, doubts: u64, (now, asked): (u64, u64)) -> bool {
        let is_split = self.is_split.swap(false, Ordering::AcqRel);
        // before the rest, by which whoever reads it knows that it counts
        let before = self.answer.swap(answer, Ordering::AcqRel);
        self.at.store(now, Ordering::Release);
        self.settled.store(doubts, Ordering::Release);
        self.confirmed.store(asked, Ordering::Release);
        before != answer || is_split
    }

    fn ask(&self, facade: &EntityFacade, key: HashKey, list: &List) -> Result<u64, Error> {
        let now = Timestamp::now();
        let Some(readings) = &self.readings else {
            let filter = list.filter.as_ref().map(|filter| &filter.condition);
            return self.ask_with(facade, key, list, [list.own.as_ref(), filter], now);
        };
        // whichever its times were: a page rests on it only while it answers the same with both
        let [given, as_now] = &**readings;
        let first = self.ask_with(facade, key, list, [given.0.as_ref(), given.1.as_ref()], now)?;
        let second = self.ask_with(facade, key, list, [as_now.0.as_ref(), as_now.1.as_ref()], now)?;
        Ok(if first == second { first } else { FAILED })
    }

    fn ask_with(
        &self,
        facade: &EntityFacade,
        key: HashKey,
        list: &List,
        conditions: [Option<&Condition>; 2],
        now: Timestamp,
    ) -> Result<u64, Error> {
        let again = &self.again;
        let mut find = facade.find(&list.name)?.use_cache(false).disable_authz();
        for condition in conditions.into_iter().flatten() {
            find = find.condition(at(condition, list.since, now));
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
    /// How many questions were asked when it had answered so ([`super::lists::Lists::asked`]).
    pub(super) asked: u64,
}

impl Resting {
    /// Whether `held` has the find with that answer already; then with when it answered so last.
    pub(super) fn is_in(&self, held: &mut [Self]) -> bool {
        let same = |held: &&mut Self| held.hold.list.key == self.hold.list.key && held.answer == self.answer;
        let held = held.iter_mut().find(same);
        held.map(|held| held.asked = held.asked.max(self.asked)).is_some()
    }

    /// Whether the find is known to have answered otherwise since: to a question begun after this. Or before it, when nothing
    /// was written since that may be of it. What puts it in doubt after that is no matter: the filter was another one already.
    pub(super) fn is_gone(&self) -> bool {
        self.hold.list.ground.as_ref().is_some_and(|ground| {
            let is_known = ground.confirmed() > self.asked || !ground.is_doubted();
            is_known && !ground.is(self.answer)
        })
    }
}

/// When the maps of a filter were made, and by what time.
#[derive(Clone, Debug, Default)]
pub(super) struct Made {
    /// When the first of them was begun.
    began: Option<Timestamp>,
    /// The times that were given out as now meanwhile, each once.
    nows: Vec<Timestamp>,
}

impl Made {
    fn gave(&mut self, now: Timestamp) {
        // one that is not noted is taken for a time that may have been now
        if self.nows.len() < NOWS && !self.nows.contains(&now) {
            self.nows.push(now);
        }
    }

    fn add(&mut self, other: &Self) {
        self.began = self.began.into_iter().chain(other.began).min();
        other.nows.iter().for_each(|now| self.gave(*now));
    }

    /// What the times of a condition may be that has what they made in it, and is there at `now`.
    pub(super) fn times(self, now: Timestamp) -> Times {
        Times::of(self.nows, self.began.unwrap_or(now), now)
    }
}

/// What a filter's map rests on.
#[derive(Debug, Default)]
pub struct Rest {
    pub(super) grounds: Vec<Resting>,
    /// When it is another one with the same rows ([`goes_by_date`]), in milliseconds of [`super::now`].
    pub(super) until: Option<u64>,
    made: Made,
    /// Something it read is not followed, and why.
    pub(super) lost: Option<LeftOut>,
}

impl Rest {
    /// Whether the date has come at which it is another one.
    #[must_use]
    pub fn is_over(&self) -> bool {
        self.until.is_some_and(|until| until <= super::now())
    }

    fn add(&mut self, other: &Self) {
        self.lost = self.lost.or(other.lost);
        self.until = self.until.into_iter().chain(other.until).min();
        self.made.add(&other.made);
        for resting in &other.grounds {
            if !resting.is_in(&mut self.grounds) {
                self.grounds.push(resting.clone());
            }
        }
        if self.grounds.len() > GROUNDS {
            self.lose(LeftOut::PageFinds, "more finds than a page may rest on");
        }
    }

    /// It rests on what is not followed: `why`, as its lists are counted, and `what` for the log.
    fn lose(&mut self, why: LeftOut, what: &str) {
        if self.lost.is_none() {
            tracing::debug!("The map of an entity filter is not followed: {what}");
            self.lost = Some(why);
        }
    }
}

thread_local! {
    /// What the maps being made on this thread read, each within the one before.
    static MAKING: RefCell<Vec<Rest>> = const { RefCell::new(Vec::new()) };
    /// A filter was made since [`begin_filter`] of what is not followed.
    static LOST: Cell<Option<LeftOut>> = const { Cell::new(None) };
    /// The maps of the filter made since then.
    static MADE: RefCell<Made> = const { RefCell::new(Made { began: None, nows: Vec::new() }) };
}

/// `millis`, of the clock, is given out as now: to a map being made on this thread, it may be. For each place that says what
/// time it is now, but not with a time that was set for it (`ec.user.setEffectiveTime`), which does not go on.
pub(crate) fn gave_now(millis: i64) {
    MAKING.with(|slot| {
        if let Some(rest) = slot.borrow_mut().last_mut() {
            if let Ok(now) = Timestamp::from_millisecond(millis) {
                rest.made.gave(now);
            }
        }
    });
}

/// Whether the dates of rows are asked for ([`goes_by_date`]).
#[must_use]
pub fn notes_dates() -> bool {
    making()
}

/// Rows that a map read were sorted out by their dates as of now, not by its find: with the same rows it is another one at `date`, the
/// first of them that is still to come, in milliseconds of the clock.
pub fn goes_by_date(date: i64) {
    let wait = date.saturating_sub(Timestamp::now().as_millisecond());
    let until = super::now().saturating_add(u64::try_from(wait).unwrap_or_default());
    MAKING.with(|slot| {
        if let Some(rest) = slot.borrow_mut().last_mut() {
            rest.until = Some(rest.until.map_or(until, |before| before.min(until)));
        }
    });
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
    let made = Made {
        began: Some(Timestamp::now()),
        nows: Vec::new(),
    };
    MAKING.with(|slot| {
        slot.borrow_mut().push(Rest {
            made,
            ..Rest::default()
        });
    });
    Some(Making {
        _thread: std::marker::PhantomData,
    })
}

impl Making {
    /// The context of the user is filled ([`read::Setup`]). Whether the page rests on all that was read for it.
    pub(super) fn end_setup(self) -> bool {
        let rest = MAKING.with(|slot| slot.borrow_mut().pop()).unwrap_or_default();
        std::mem::forget(self);
        rest.lost.is_none() && read::rest_on(&rest)
    }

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
    if within {
        return;
    }
    MADE.with(|made| made.borrow_mut().add(&rest.made));
    let lost = rest
        .lost
        .or_else(|| (!read::rest_on(rest)).then_some(LeftOut::PageFinds));
    LOST.with(|slot| slot.set(slot.get().or(lost)));
}

/// Something is read on this thread in a way that is not followed; `what` is for the log.
pub(crate) fn lose(what: &'static str) {
    lose_for(LeftOut::NotFollowed, what);
}

pub(super) fn lose_for(why: LeftOut, what: &str) {
    MAKING.with(|slot| {
        if let Some(rest) = slot.borrow_mut().last_mut() {
            rest.lose(why, what);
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
    LOST.with(|lost| lost.set(None));
    MADE.with(|made| made.take());
}

/// The maps of the filter made since then.
pub(super) fn made_filter() -> Made {
    MADE.with(|made| made.borrow().clone())
}

/// The map being made on this thread, as far as it is, with those within it.
pub(super) fn made_so_far() -> Made {
    MAKING.with(|slot| slot.borrow().last().map(|rest| rest.made.clone()).unwrap_or_default())
}

/// Why the filter made since then rests on what is not followed; none when all of it is.
pub(super) fn filter_lost() -> Option<LeftOut> {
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
        } else {
            self.done = true;
            lose_for(LeftOut::FindRows, "a find of too many rows");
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
        // before the find comes into doubt for that: another page may rest on another answer, and which of them it has now is to be
        // asked for
        let asked = hold.asked();
        hold.compare(answer);
        MAKING.with(|slot| {
            if let Some(rest) = slot.borrow_mut().last_mut() {
                rest.add(&Rest {
                    grounds: vec![Resting { hold, answer, asked }],
                    ..Rest::default()
                });
            }
        });
    }
}

impl Drop for Asked {
    fn drop(&mut self) {
        if !self.done {
            lose("a find that failed");
        }
    }
}
