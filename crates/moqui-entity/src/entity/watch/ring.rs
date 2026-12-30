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

//! The changes committed last, numbered. A render reads a record at one moment and its watches are registered later, when
//! it is done: what was committed between is found here. A writer adds its changes here first and looks in the index
//! after; a registration goes into the index first and looks here after, so one of the two sees the other.

use std::collections::VecDeque;
use std::sync::Arc;

use super::news::Change;
use super::written::Print;

/// The changes kept. A render that began before the oldest is told to check.
const KEPT: usize = 16_384;

pub(super) struct Entry {
    pub(super) number: u64,
    /// Milliseconds of [`super::now`].
    pub(super) at: u64,
    pub(super) record: Record,
    pub(super) change: Arc<Change>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Record {
    Key(u64),
    /// Records of this entity, which ones is not known.
    AnyOf(u32),
    /// A row came into this list, left it or moved in it: the list's key ([`super::lists`]). Of this server's pages alone.
    List(u64),
}

/// Where a reader stands: the changes after it are news to what it read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mark {
    pub(super) number: u64,
    pub(super) at: u64,
}

#[derive(Default)]
pub(super) struct Ring {
    entries: VecDeque<Entry>,
    /// The number of the last change.
    last: u64,
    /// When the last change that is not here any more was made; none while all are.
    dropped_at: Option<u64>,
    /// The rows written, by their hashes, those of one commit together with its time.
    prints: VecDeque<(u64, Arc<[Print]>)>,
    /// How many there are.
    prints_len: usize,
    /// Those after this time are all here; none while they are not kept.
    prints_from: Option<u64>,
}

impl Ring {
    pub(super) fn mark(&self, now: u64) -> Mark {
        Mark {
            number: self.last,
            at: now,
        }
    }

    pub(super) fn push_prints(&mut self, now: u64, prints: Vec<Print>) {
        self.prints_len += prints.len();
        self.prints.push_back((now, prints.into()));
        while self.prints_len > KEPT {
            self.drop_prints();
        }
    }

    /// Drop the oldest.
    fn drop_prints(&mut self) {
        let Some((at, prints)) = self.prints.pop_front() else {
            return;
        };
        self.prints_len -= prints.len();
        self.prints_from = Some(at);
    }

    /// Prints are kept from now on.
    pub(super) fn begin_prints(&mut self, now: u64) {
        self.prints_from = Some(now);
    }

    /// No print is kept any more.
    pub(super) fn end_prints(&mut self) {
        self.prints = VecDeque::new();
        self.prints_len = 0;
        self.prints_from = None;
    }

    /// The prints since `lag` milliseconds before `mark`, the last ones first: to be looked at without the ring. None when some
    /// of them are not here.
    pub(super) fn prints_since(&self, mark: Mark, lag: u64) -> Option<Vec<Arc<[Print]>>> {
        let from = mark.at.saturating_sub(lag);
        if self.prints_from.is_none_or(|at| at >= from) {
            return None;
        }
        let since = self.prints.iter().rev().take_while(|(at, _)| *at >= from);
        Some(since.map(|(_, prints)| Arc::clone(prints)).collect())
    }

    pub(super) fn push(&mut self, now: u64, record: Record, change: &Arc<Change>) {
        if self.entries.len() >= KEPT {
            self.dropped_at = self.entries.pop_front().map(|entry| entry.at);
        }
        self.last += 1;
        self.entries.push_back(Entry {
            number: self.last,
            at: now,
            record,
            change: Arc::clone(change),
        });
    }

    /// The changes after `mark`, and with `lag` those made in that many milliseconds before it too (a read of a replica
    /// may be that far behind). `Err` when some of them are no longer here.
    pub(super) fn since(&self, mark: Mark, lag: Option<u64>) -> Result<impl Iterator<Item = &Entry>, ()> {
        let from = lag.map(|lag| mark.at.saturating_sub(lag));
        let oldest = self.entries.front().map_or(self.last + 1, |entry| entry.number);
        let lost =
            mark.number + 1 < oldest || from.is_some_and(|from| self.dropped_at.is_some_and(|dropped| dropped >= from));
        if lost {
            return Err(());
        }
        Ok(self
            .entries
            .iter()
            .rev()
            .take_while(move |entry| entry.number > mark.number || from.is_some_and(|from| entry.at >= from)))
    }

    /// Anything may have changed: what is kept here says nothing any more, and every reader so far is told to check.
    pub(super) fn lose(&mut self, now: u64) {
        self.entries = VecDeque::new();
        self.last += 1;
        self.dropped_at = Some(now);
        self.prints = VecDeque::new();
        self.prints_len = 0;
        self.prints_from = self.prints_from.map(|_| now);
    }

    /// Forget changes older than `age` milliseconds: no render takes that long.
    pub(super) fn trim(&mut self, now: u64, age: u64) {
        while self.entries.front().is_some_and(|entry| entry.at + age < now) {
            self.dropped_at = self.entries.pop_front().map(|entry| entry.at);
        }
        if self.entries.is_empty() {
            self.entries = VecDeque::new();
        }
        while self.prints.front().is_some_and(|(at, _)| at + age < now) {
            self.drop_prints();
        }
    }

    pub(super) fn bytes(&self) -> usize {
        self.entries.capacity() * std::mem::size_of::<Entry>()
            + self.prints.capacity() * std::mem::size_of::<(u64, Arc<[Print]>)>()
            + self.prints_len * std::mem::size_of::<Print>()
    }
}
