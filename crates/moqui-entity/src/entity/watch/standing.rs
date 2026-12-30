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

//! Watches that stand with no tab: those of agents, which are told of changes at a time of their own. A watch is named by
//! whoever keeps it (`moqui.agent.AgentWatch`) and holds the keys of a few records. A commit leaves news for it here, on
//! the server it was made on alone: every server holds the watches in force, so each change is found once in a cluster.
//! The keeper waits for the news ([`Watches::wait_standing`]) and says what became of them.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use moqui_lib::sync::{lock, read as read_lock, wait_timeout_while, write as write_lock};

use super::index::ByKey;
use super::news::Change;
use super::ring::{Mark, Record};
use super::standing_lists::Pages;
use super::Watches;

/// The news kept for a keeper that does not come for them; past it each watch is told that anything may have changed.
const WAITING: usize = 10_000;

/// What news of a standing watch are of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewsOf {
    /// A record it holds.
    Record,
    /// A list it holds: a row came into it, left it or moved in it.
    List,
    /// Nothing changed that is known: its lists are held no more, so it is to be looked at again.
    Lapse,
}

/// A change of a record or a list that a standing watch holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StandingNews {
    pub watch: Arc<str>,
    pub of: NewsOf,
    /// The record, or the list; none when all that is known is that some record of its entity changed, or that news were lost.
    pub key: Option<u64>,
    pub change: Arc<Change>,
    /// How many writes in a row this was.
    pub times: usize,
    /// When the first of them was committed, epoch milliseconds: a look that began later has it.
    pub at: i64,
}

#[derive(Default)]
pub(super) struct Held {
    by_key: ByKey<Vec<Arc<str>>>,
    /// The records of each watch: the key and the entity's number in this process.
    records: HashMap<Arc<str>, Vec<(u64, u32)>>,
}

impl Held {
    pub(super) fn holds(&self, watch: &str) -> bool {
        self.records.contains_key(watch)
    }

    fn remove(&mut self, watch: &str) -> bool {
        let Some(records) = self.records.remove(watch) else {
            return false;
        };
        for (key, _) in records {
            if let Some(watches) = self.by_key.get_mut(&key) {
                watches.retain(|one| &**one != watch);
                if watches.is_empty() {
                    self.by_key.remove(&key);
                }
            }
        }
        true
    }
}

#[derive(Default)]
struct Waiting {
    news: Vec<StandingNews>,
    lost: bool,
}

#[derive(Default)]
pub(super) struct Standing {
    count: AtomicUsize,
    pub(super) held: RwLock<Held>,
    /// Their lists. Locked after `held`, and before what [`super::lists`] holds.
    pub(super) pages: Mutex<Pages>,
    waiting: Mutex<Waiting>,
    came: Condvar,
}

impl Standing {
    pub(super) fn put(&self, news: Vec<StandingNews>) {
        if news.is_empty() {
            return;
        }
        let mut waiting = lock(&self.waiting);
        for one in news {
            let full = waiting.news.len() >= WAITING;
            let last = waiting.news.iter_mut().rev().take(8).find(|last| {
                last.watch == one.watch
                    && last.of == one.of
                    && last.key == one.key
                    && (Arc::ptr_eq(&last.change, &one.change) || last.change == one.change)
            });
            match last {
                Some(last) => last.times += one.times,
                None if full => waiting.lost = true,
                None => waiting.news.push(one),
            }
        }
        drop(waiting);
        self.came.notify_all();
    }

    fn of(&self, changes: &[(Record, Arc<Change>)]) -> Vec<StandingNews> {
        let held = read_lock(&self.held);
        let (mut news, at) = (Vec::new(), epoch(0));
        for (record, change) in changes {
            match record {
                Record::Key(key) => {
                    let watches = held.by_key.get(key).into_iter().flatten();
                    news.extend(watches.map(|watch| told(watch, NewsOf::Record, Some(*key), change, at)));
                }
                Record::AnyOf(entity) => {
                    let of_it = held
                        .records
                        .iter()
                        .filter(|(_, records)| records.iter().any(|(_, number)| number == entity));
                    news.extend(of_it.map(|(watch, _)| told(watch, NewsOf::Record, None, change, at)));
                }
                Record::List(_) => {}
            }
        }
        news
    }
}

pub(super) fn told(watch: &Arc<str>, of: NewsOf, key: Option<u64>, change: &Arc<Change>, at: i64) -> StandingNews {
    StandingNews {
        watch: Arc::clone(watch),
        of,
        key,
        change: Arc::clone(change),
        times: 1,
        at,
    }
}

/// The epoch milliseconds of `ago` milliseconds before now.
pub(super) fn epoch(ago: u64) -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    i64::try_from(now.as_millis().saturating_sub(u128::from(ago))).unwrap_or(i64::MAX)
}

impl Watches {
    /// Where a watch begins: what is committed after it is news to a watch that stands from it ([`Self::stand`]). While
    /// writes are noted only, which [`Self::take_interest`] sees to.
    #[must_use]
    pub fn mark_now(&self) -> Mark {
        self.mark()
    }

    /// Keep the watch `watch` of `records` (each one's key and its entity's number), in the place of what it held, until
    /// [`Self::stand_down`]. With `since` what was committed after that is news at once; when that is no longer known, that
    /// anything may have changed.
    pub fn stand(&self, watch: &str, records: Vec<(u64, u32)>, since: Option<Mark>) {
        let watch: Arc<str> = Arc::from(watch);
        {
            let mut held = write_lock(&self.standing.held);
            let again = held.remove(&watch);
            for (key, _) in &records {
                held.by_key.entry(*key).or_default().push(Arc::clone(&watch));
            }
            held.records.insert(Arc::clone(&watch), records.clone());
            if !again {
                self.standing.count.fetch_add(1, Ordering::SeqCst);
                self.interest.fetch_add(1, Ordering::SeqCst);
            }
        }
        let Some(mark) = since else { return };
        // held first, then the changes: a commit puts its changes there first and looks here after
        let missed: Option<Vec<StandingNews>> = {
            let ring = lock(&self.ring);
            let now = super::now();
            let changes = ring.since(mark, None).map(|entries| {
                entries
                    .filter_map(|entry| {
                        let (key, held) = match entry.record {
                            Record::Key(key) => (Some(key), records.iter().any(|(held, _)| *held == key)),
                            Record::AnyOf(entity) => (None, records.iter().any(|(_, number)| *number == entity)),
                            Record::List(_) => return None,
                        };
                        held.then(|| {
                            told(
                                &watch,
                                NewsOf::Record,
                                key,
                                &entry.change,
                                epoch(now.saturating_sub(entry.at)),
                            )
                        })
                    })
                    .collect()
            });
            changes.ok()
        };
        self.standing
            .put(missed.unwrap_or_else(|| vec![told(&watch, NewsOf::Record, None, &Arc::default(), epoch(0))]));
    }

    /// [`Self::stand`] with what was committed since `since`, unless the watch holds the same records already.
    pub fn stand_on(&self, watch: &str, records: &[(u64, u32)], since: Mark) {
        let same = read_lock(&self.standing.held)
            .records
            .get(watch)
            .is_some_and(|held| held.len() == records.len() && records.iter().all(|one| held.contains(one)));
        if !same {
            self.stand(watch, records.to_vec(), Some(since));
        }
    }

    /// End the watch `watch`. False when it did not stand.
    pub fn stand_down(&self, watch: &str) -> bool {
        let gone = write_lock(&self.standing.held).remove(watch);
        // the lists after it: who holds some for it now looks first whether it stands
        lock(&self.standing.pages).forget(watch);
        if gone {
            self.standing.count.fetch_sub(1, Ordering::SeqCst);
            self.interest.fetch_sub(1, Ordering::SeqCst);
            lock(&self.standing.waiting).news.retain(|one| &*one.watch != watch);
        }
        gone
    }

    /// The watches that stand.
    #[must_use]
    pub fn standing(&self) -> Vec<Arc<str>> {
        read_lock(&self.standing.held).records.keys().cloned().collect()
    }

    /// Whether any watch stands, for one who would have to work out what to say.
    #[inline]
    #[must_use]
    pub fn any_standing(&self) -> bool {
        self.standing.count.load(Ordering::Relaxed) != 0
    }

    /// Leave the changes committed here for the standing watches.
    pub(super) fn tell_standing(&self, changes: &[(Record, Arc<Change>)]) {
        if self.any_standing() {
            self.standing.put(self.standing.of(changes));
            for (record, change) in changes {
                if let Record::AnyOf(entity) = record {
                    self.tell_standing_wide(*entity, change);
                }
            }
        }
    }

    /// Say that the record `key` changed in a way no commit tells: an edit of a document that is open, before a version of
    /// it is saved. For the standing watches alone, as who has it open sees it already.
    pub fn changed_live(&self, key: u64, change: &Arc<Change>) {
        self.tell_standing(&[(Record::Key(key), Arc::clone(change))]);
    }

    /// The news of the standing watches, waited for at most `longest`.
    #[must_use]
    pub fn wait_standing(&self, longest: Duration) -> Vec<StandingNews> {
        let waiting = lock(&self.standing.waiting);
        let (mut waiting, _) = wait_timeout_while(&self.standing.came, waiting, longest, |waiting| {
            waiting.news.is_empty() && !waiting.lost
        });
        let taken = std::mem::take(&mut *waiting);
        drop(waiting);
        if !taken.lost {
            return taken.news;
        }
        let change = Arc::<Change>::default();
        let all = self.standing();
        let mut news = taken.news;
        news.extend(
            all.iter()
                .map(|watch| told(watch, NewsOf::Record, None, &change, epoch(0))),
        );
        news
    }

    /// End the wait of [`Self::wait_standing`] now, with what there is: its server stops.
    pub fn stop_waiting(&self) {
        self.standing.came.notify_all();
    }
}
