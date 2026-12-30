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

//! The changes of one member of a cluster for the tabs of the others. Each member keeps the watches of the tabs whose
//! sockets it has; what is committed on another reaches them here, as keys and never as values.

use std::sync::atomic::Ordering;
use std::sync::Arc;

use moqui_lib::sync::lock;

use super::news::{Change, Focus};
use super::read::Seen;
use super::ring::{Mark, Record};
use super::{now, Watches, REPLICA_LAG};

/// The changes that wait to be sent; past it the other members are told that anything may have changed.
const WAITING: usize = 8_192;

/// How long what filters were made of may wait after a write by another member, in milliseconds.
const ELSEWHERE: u64 = 10_000;

/// What waits to be sent.
#[derive(Default)]
pub(super) struct Outgoing {
    /// With the number of the entity that was written.
    changes: Vec<(Record, Arc<Change>, u32)>,
    all: bool,
}

/// One change and the records it was made to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SharedChange {
    pub change: Arc<Change>,
    pub keys: Vec<u64>,
    /// Entities of which some records changed, which ones is not known.
    pub entities: Vec<Arc<str>>,
    /// The entities of the records of `keys`, for what filters were made of ([`super::grounds`]).
    pub written: Vec<Arc<str>>,
}

/// The changes of one member since it last sent them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Shared {
    pub changes: Vec<SharedChange>,
    /// There were too many: anything may have changed.
    pub all: bool,
}

impl Watches {
    /// Keep what is committed here for [`Self::take_shared`], or no longer.
    pub fn share(&self, on: bool) {
        if self.sharing.swap(on, Ordering::SeqCst) && !on {
            *lock(&self.outgoing) = None;
        }
    }

    pub(super) fn put_out(&self, changes: &[(Record, Arc<Change>)], entity: u32) {
        let first = {
            let mut slot = lock(&self.outgoing);
            let first = slot.is_none();
            let waiting = slot.get_or_insert_with(Outgoing::default);
            if waiting.all || waiting.changes.len() + changes.len() > WAITING {
                waiting.all = true;
                waiting.changes = Vec::new();
            } else {
                let of_it = changes
                    .iter()
                    .map(|(record, change)| (*record, Arc::clone(change), entity));
                waiting.changes.extend(of_it);
            }
            first
        };
        if first {
            self.wake();
        }
    }

    /// What was committed here since the last time, for the other members of the cluster.
    #[must_use]
    pub fn take_shared(&self) -> Option<Shared> {
        let taken = lock(&self.outgoing).take()?;
        let mut shared = Shared {
            changes: Vec::new(),
            all: taken.all,
        };
        for (record, change, entity) in taken.changes {
            // the records of one write, or of one transaction with the same fields, stand together
            let same = shared
                .changes
                .last()
                .is_some_and(|last: &SharedChange| Arc::ptr_eq(&last.change, &change) || last.change == change);
            if !same {
                shared.changes.push(SharedChange {
                    change,
                    ..SharedChange::default()
                });
            }
            if let Some(last) = shared.changes.last_mut() {
                let name = self.name(entity);
                if !last.written.contains(&name) {
                    last.written.push(name);
                }
                match record {
                    Record::Key(key) => last.keys.push(key),
                    Record::AnyOf(entity) => last.entities.push(self.name(entity)),
                    // of the pages of this server; the others judge the rows by their own lists
                    Record::List(_) => {}
                }
            }
        }
        Some(shared)
    }

    /// Take the changes another member committed.
    pub fn receive(&self, shared: &Shared) {
        if shared.all {
            self.all_changed();
        }
        // which rows were written is not said; so soon as something waits for it, and else with others that come meanwhile
        let due = now() + ELSEWHERE;
        for name in shared.changes.iter().flat_map(|one| &one.written) {
            if self.has_grounds(name) {
                self.lists.doubt_all(self.number(name), due);
            }
        }
        let mut changes = Vec::new();
        for one in &shared.changes {
            changes.extend(one.keys.iter().map(|key| (Record::Key(*key), Arc::clone(&one.change))));
            let entities = one.entities.iter().map(|name| Record::AnyOf(self.number(name)));
            changes.extend(entities.map(|entity| (entity, Arc::clone(&one.change))));
        }
        self.apply(&changes);
    }

    /// Anything may have changed, as after a gap in what other members said: every tab is to look again, also one whose
    /// page is being made now.
    pub fn all_changed(&self) {
        // before the sets are looked at, as a registration goes into them first and looks here after
        lock(&self.ring).lose(now());
        self.lists.doubt_every();
        let change = Arc::<Change>::default();
        let told = self.with_tabs(|tabs| {
            let sets: Vec<u32> = tabs.sets.iter().map(|(place, _)| place).collect();
            let mut told = false;
            for set in sets {
                told |= super::tell(tabs, set, None, &change);
            }
            told
        });
        if told {
            self.wake();
        }
    }

    /// How long ago, in milliseconds, what `seen` holds was read, at the most.
    #[must_use]
    pub fn age_of(&self, seen: &Seen) -> u64 {
        let lag = if seen.replica { REPLICA_LAG } else { 0 };
        now().saturating_sub(seen.mark.at) + lag
    }

    /// What a render on another member read, `age` milliseconds ago ([`Self::age_of`]), for a tab whose socket is here. Its
    /// changes since are looked for from half a minute before that, as those of a replica's read.
    #[must_use]
    pub fn seen_elsewhere(&self, records: Vec<(u64, u32)>, focus: Vec<Focus>, age: u64) -> Seen {
        let mark = self.mark();
        Seen {
            records,
            focus,
            forms: Vec::new(),
            mark: Mark {
                number: mark.number,
                at: mark.at.saturating_sub(age),
            },
            replica: true,
            lists: Vec::new(),
            basis: None,
            _interest: None,
        }
    }
}
