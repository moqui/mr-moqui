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
//!
//! The lists of those tabs are judged here too. With each row that another member wrote come the keyed hashes of the fields that
//! lists of its entity go by ([`super::wanted`]), as they were and as they are, and the same function judges it as judges the rows
//! written here ([`super::written::judge`]). Where hashes do not say whether a user may see it, this member asks its own database, for
//! which the row's key comes along, sealed ([`super::sealed`]). Where that is not sent nobody is told, which is counted.
//!
//! The finds that filters are made of ([`super::grounds`]) are put in doubt only where the hashes meet them. Of rows that came with
//! none, as there were too many or the member is of another version, it is only known that the entity changed: all its finds
//! are in doubt then, and the lists with no filter are told.

use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use moqui_lib::object::Value;
use moqui_lib::sync::lock;

use super::super::cache;
use super::super::facade::EntityFacade;
use super::ask::{Named, SealedKey};
use super::facet::{By, Facet, Wrote};
use super::lists::Silent;
use super::news::{Change, Focus};
use super::plan::Plan;
use super::read::Seen;
use super::ring::{Mark, Record};
use super::sealed;
use super::tabs::Why;
use super::written::{grounds, judge, Grounds, Hash, Hashed, Judged, ListNews, Print};
use super::{now, Watches, MEMBER_LAG};

/// The changes that wait to be sent; past it the other members are told that anything may have changed.
const WAITING: usize = 8_192;
/// The fields whose hashes wait with them, of all rows: some 2 MB and 20 ms to send. Of a commit past it only the entities are said.
pub(super) const HASHES: usize = 40_000;

/// How long what filters were made of may wait after a write by another member, in milliseconds.
const ELSEWHERE: u64 = 10_000;

/// What waits to be sent.
#[derive(Default)]
pub(super) struct Outgoing {
    /// With the number of the entity that was written.
    changes: Vec<(Record, Arc<Change>, u32)>,
    rows: Vec<SentRow>,
    /// The fields that `rows` have hashes of.
    pub(super) hashes: usize,
    /// The entities of which some rows are not among `rows`.
    unknown: Vec<(u32, Arc<Change>)>,
    all: bool,
}

/// A row for the other members, with the names and the values of its key where one may have to ask for it.
type SentRow = (Print, Option<(Arc<[Arc<str>]>, Vec<Value>)>);

/// What the other members of a cluster are told of the rows of one commit.
#[derive(Default)]
pub(super) enum ForOthers {
    /// Not which ones they are: there are too many, or nobody has a list of them.
    #[default]
    Unknown,
    Rows(Vec<SentRow>),
}

/// One change and the records it was made to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SharedChange {
    pub change: Arc<Change>,
    pub keys: Vec<u64>,
    /// Entities of which some records changed, which ones is not known.
    pub entities: Vec<Arc<str>>,
    /// The entities that were written.
    pub written: Vec<Arc<str>>,
    /// Their rows, for the lists of the other members and for what filters were made of.
    pub rows: Vec<SharedRows>,
    /// Those of them of which `rows` does not have all; none when that is not said, as by a member of an earlier version.
    pub unknown: Option<Vec<Arc<str>>>,
}

/// Rows of one entity whose writes wrote the same fields.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SharedRows {
    /// Its full name.
    pub entity: Arc<str>,
    /// The fields that were written; none when any may be among them.
    pub written: Option<Vec<Arc<str>>>,
    /// The fields that each row has hashes of.
    pub fields: Vec<Arc<str>>,
    pub rows: Vec<SharedRow>,
}

/// A row that was written, with no value of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SharedRow {
    /// The key the record is watched by.
    pub record: u64,
    /// The transaction made it, or it is there no more.
    pub made: bool,
    pub gone: bool,
    /// For each of the fields the keyed hash of its value, and whether that is sure; none when it is not known. Of a row that is
    /// gone there are none.
    pub is: Vec<Option<(u64, bool)>>,
    /// So as it was before: for a changed row of those fields alone that were written, or of all where another differs too, and for
    /// one that is new there are none.
    pub was: Vec<Option<(u64, bool)>>,
    /// The values of its key, sealed.
    pub key: Option<Vec<u8>>,
}

impl SharedRows {
    fn has_written(&self, name: &str) -> bool {
        self.written
            .as_ref()
            .is_none_or(|written| written.iter().any(|held| **held == *name))
    }

    /// Those of `row` as this member judges it.
    fn print(&self, entity: u32, change: &Arc<Change>, row: &SharedRow) -> Print {
        let mut was = row.was.iter().copied();
        let mut next = || was.next().flatten();
        let has_all = row.was.len() == self.fields.len();
        let hashed = |(at, name): (usize, &Arc<str>)| {
            let is: Hash = row.is.get(at).copied().flatten();
            let was = if row.made {
                None
            } else if row.gone || has_all || self.has_written(name) {
                next()
            } else {
                is
            };
            Hashed {
                name: Arc::clone(name),
                was,
                is,
            }
        };
        Print {
            entity,
            made: row.made,
            gone: row.gone,
            written: self.written.clone(),
            change: Arc::clone(change),
            record: row.record,
            hashes: self.fields.iter().enumerate().map(hashed).collect(),
        }
    }

    /// Whether the row of `print` can be among them.
    fn takes(&self, entity: &str, print: &Print) -> bool {
        let names = print.hashes.iter().map(|held| &held.name);
        *self.entity == *entity && self.written == print.written && self.fields.iter().eq(names)
    }

    fn push(&mut self, print: &Print, key: Option<Vec<u8>>) {
        let is_other = |held: &Hashed| held.was != held.is && !self.has_written(&held.name);
        let has_all = print.gone || print.hashes.iter().any(is_other);
        let was = print
            .hashes
            .iter()
            .filter(|held| has_all || self.has_written(&held.name));
        let row = SharedRow {
            record: print.record,
            made: print.made,
            gone: print.gone,
            is: if print.gone {
                Vec::new()
            } else {
                print.hashes.iter().map(|held| held.is).collect()
            },
            was: if print.made {
                Vec::new()
            } else {
                was.map(|held| held.was).collect()
            },
            key,
        };
        self.rows.push(row);
    }
}

/// A row that another member wrote.
struct RowOfOther {
    print: Print,
    key: Option<Arc<SealedKey>>,
}

impl Judged for RowOfOther {
    fn each_state(&self, _: &Plan, each: impl FnOnce(&Wrote<'_>) -> bool) -> bool {
        self.print.with_states(each)
    }

    fn change(&self) -> &Arc<Change> {
        self.print.change()
    }

    fn named(&self, _: &Plan, _: &Facet, by: By) -> Result<Named, Silent> {
        // the row it was joined to is named by values that are not sent
        let key = self.key.as_ref().filter(|_| by != By::Joined);
        key.map(|key| Named::Sealed(Arc::clone(key))).ok_or(Silent::Elsewhere)
    }
}

impl SharedChange {
    fn of(change: Arc<Change>) -> Self {
        Self {
            change,
            unknown: Some(Vec::new()),
            ..Self::default()
        }
    }
}

/// The changes of one member since it last sent them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Shared {
    pub changes: Vec<SharedChange>,
    /// What the key is made with that the keys of the rows are sealed under; none when there are none.
    pub salt: Option<Vec<u8>>,
    /// There were too many: anything may have changed.
    pub all: bool,
}

/// How many of the last changes are looked through for one that is the same: those of one transaction stand together.
const SAME: usize = 16;

impl Shared {
    /// What is said of `change`.
    fn of(&mut self, change: &Arc<Change>) -> &mut SharedChange {
        let last = self.changes.len().saturating_sub(SAME);
        let is_it = |one: &SharedChange| Arc::ptr_eq(&one.change, change) || one.change == *change;
        let at = self.changes[last..].iter().rposition(is_it).map(|at| last + at);
        let at = at.unwrap_or_else(|| {
            self.changes.push(SharedChange::of(Arc::clone(change)));
            self.changes.len() - 1
        });
        &mut self.changes[at]
    }
}

impl Watches {
    /// Keep what is committed here for [`Self::take_shared`], or no longer.
    pub fn share(&self, on: bool) {
        if self.sharing.swap(on, Ordering::SeqCst) && !on {
            *lock(&self.outgoing) = None;
        }
    }

    /// Keep `changes`, a commit's of rows of `entity`, for the other members, when some have tabs.
    pub(super) fn put_out(&self, changes: &[(Record, Arc<Change>)], entity: u32, rows: ForOthers) {
        if changes.is_empty() || !self.sharing.load(Ordering::Relaxed) {
            return;
        }
        let first = {
            let mut slot = lock(&self.outgoing);
            let first = slot.is_none();
            let waiting = slot.get_or_insert_with(Outgoing::default);
            if waiting.all || waiting.changes.len() + changes.len() > WAITING {
                *waiting = Outgoing {
                    all: true,
                    ..Outgoing::default()
                };
            } else {
                let of_it = changes
                    .iter()
                    .map(|(record, change)| (*record, Arc::clone(change), entity));
                waiting.changes.extend(of_it);
                let hashes = |rows: &[SentRow]| rows.iter().map(|(print, _)| print.hashes.len()).sum::<usize>();
                match rows {
                    ForOthers::Rows(rows) if waiting.hashes + hashes(&rows) <= HASHES => {
                        waiting.hashes += hashes(&rows);
                        waiting.rows.extend(rows);
                    }
                    ForOthers::Unknown | ForOthers::Rows(_) => {
                        let change = changes.last().map(|(_, change)| Arc::clone(change));
                        waiting.unknown.push((entity, change.unwrap_or_default()));
                    }
                }
            }
            first
        };
        if first {
            self.wake();
        }
    }

    /// What was committed here since the last time, for the other members of the cluster. `keys` is whether the way to them keeps
    /// what is sent from everybody else, and stores nothing: without that no key of a row goes, sealed or not.
    #[must_use]
    pub fn take_shared(&self, keys: bool) -> Option<Shared> {
        let taken = lock(&self.outgoing).take()?;
        let mut shared = Shared {
            changes: Vec::new(),
            salt: None,
            all: taken.all,
        };
        for (record, change, entity) in taken.changes {
            // the records of one write, or of one transaction with the same fields, stand together
            let same = shared
                .changes
                .last()
                .is_some_and(|last: &SharedChange| Arc::ptr_eq(&last.change, &change) || last.change == change);
            if !same {
                shared.changes.push(SharedChange::of(change));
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
        for (entity, change) in taken.unknown {
            let name = self.name(entity);
            if let Some(unknown) = &mut shared.of(&change).unknown {
                if !unknown.contains(&name) {
                    unknown.push(name);
                }
            }
        }
        let is_any = taken.rows.iter().any(|(_, key)| key.is_some());
        let with = self.seal_key().filter(|_| keys && is_any).map(|own| {
            let salt = sealed::salt();
            shared.salt = Some(salt.to_vec());
            sealed::of_message(own, &salt)
        });
        for (print, key) in taken.rows {
            let entity = self.name(print.entity);
            let key = key.zip(with.as_ref()).and_then(|((names, values), with)| {
                let names: Vec<&str> = names.iter().map(|name| &**name).collect();
                sealed::seal(with, &entity, &names, &values)
            });
            let of_change = shared.of(&print.change);
            if of_change.rows.last().is_none_or(|last| !last.takes(&entity, &print)) {
                of_change.rows.push(SharedRows {
                    entity,
                    written: print.written.clone(),
                    fields: print.hashes.iter().map(|held| Arc::clone(&held.name)).collect(),
                    rows: Vec::new(),
                });
            }
            if let Some(last) = of_change.rows.last_mut() {
                last.push(&print, key);
            }
        }
        Some(shared)
    }

    /// Take the changes another member committed.
    pub fn receive(&self, facade: &EntityFacade, shared: &Shared) {
        if shared.all {
            self.all_changed();
        }
        let rows = self.rows_of(facade, shared);
        let mut unknown: Vec<(u32, &Arc<Change>)> = Vec::new();
        for one in &shared.changes {
            for name in one.unknown.as_ref().unwrap_or(&one.written) {
                let entity = self.number(name);
                if !unknown.iter().any(|(held, _)| *held == entity) {
                    unknown.push((entity, &one.change));
                }
            }
        }
        // what filters are made of is in doubt before anyone is told of anything
        for (plan, rows) in &rows {
            if let Some(of) = self.lists.grounds_of(plan.entity) {
                match grounds(rows, &of, plan) {
                    Grounds::Of(lists) => self.doubt(&lists),
                    Grounds::All => self.doubt_all(plan.entity),
                }
            }
        }
        // so soon as something waits for it, and else with others that come meanwhile
        let due = now() + ELSEWHERE;
        for (entity, _) in &unknown {
            self.lists.doubt_all(*entity, due);
        }
        let mut changes = Vec::new();
        for one in &shared.changes {
            changes.extend(one.keys.iter().map(|key| (Record::Key(*key), Arc::clone(&one.change))));
            let entities = one.entities.iter().map(|name| Record::AnyOf(self.number(name)));
            changes.extend(entities.map(|entity| (entity, Arc::clone(&one.change))));
        }
        self.apply(&changes);
        for (plan, rows) in rows {
            let mut news = ListNews::default();
            if let Some(of) = self.lists.of(plan.entity) {
                judge(&rows, (&of, &plan, true), &mut news);
            }
            if news.is_wide {
                self.add_unfiltered(&mut news, plan.entity, &Arc::default());
            }
            if self.lists.keeps_prints() {
                news.prints = rows.into_iter().map(|row| row.print).collect();
            }
            self.publish_lists(news, true);
        }
        for (entity, change) in unknown {
            if self.lists.of(entity).is_some() {
                let mut news = ListNews::default();
                self.add_unfiltered(&mut news, entity, change);
                self.publish_lists(news, true);
            }
        }
    }

    /// Which rows of `entity` changed is not known: the lists with no filter are told, and of the others that is counted. To tell them
    /// too would say that there are rows their users may not see ([`Self::take_news`]).
    pub(super) fn add_unfiltered(&self, news: &mut ListNews, entity: u32, change: &Arc<Change>) {
        let (unfiltered, are_others) = self.lists.unfiltered(entity);
        for list in unfiltered {
            if !news.told.iter().any(|(told, _)| *told == list) {
                news.told.push((list, Arc::clone(change)));
            }
        }
        if are_others {
            news.count_silent(Silent::Rows);
        }
    }

    /// The rows of `shared` as they are judged here, those of each entity together.
    fn rows_of(&self, facade: &EntityFacade, shared: &Shared) -> Vec<(Arc<Plan>, Vec<RowOfOther>)> {
        let mut out: Vec<(Arc<Plan>, Vec<RowOfOther>)> = Vec::new();
        let salt = shared.salt.as_ref().zip(self.seal_key());
        let with = salt.map(|(salt, own)| Arc::new(sealed::of_message(own, salt)));
        for (change, of) in shared
            .changes
            .iter()
            .flat_map(|one| one.rows.iter().map(|of| (&one.change, of)))
        {
            // no page here has a list of an entity that is not known or not watched here
            let Ok(Some(plan)) = cache::watch_plan(facade, &of.entity) else {
                continue;
            };
            let rows = of.rows.iter().map(|row| RowOfOther {
                print: of.print(plan.entity, change, row),
                key: row.key.as_ref().zip(with.as_ref()).map(|(key, with)| {
                    Arc::new(SealedKey {
                        with: Arc::clone(with),
                        entity: Arc::clone(&of.entity),
                        record: row.record,
                        sealed: key.clone(),
                    })
                }),
            });
            let rows: Vec<RowOfOther> = rows.collect();
            match out.iter_mut().find(|(held, _)| held.entity == plan.entity) {
                Some((_, held)) => held.extend(rows),
                None => out.push((plan, rows)),
            }
        }
        out
    }

    /// Anything may have changed, as after a gap in what other members said: every tab is to read its page again, also one whose
    /// page is being made now. Where there are many not all at once ([`Why::Gap`]).
    pub fn all_changed(&self) {
        // before the sets are looked at, as a registration goes into them first and looks here after
        lock(&self.ring).lose(now());
        self.lists.doubt_every();
        self.end_after_gap(|_| true);
    }

    /// Another member did not know that lists here go by `entities`, or by some fields of them, and may have written rows of theirs
    /// without saying what those are: the tabs with such lists are to read them again.
    pub fn unheard(&self, entities: &[Arc<str>]) {
        let mut of = HashSet::new();
        let mut sets = Vec::new();
        for entity in entities.iter().map(|name| self.number(name)) {
            self.doubt_all(entity);
            for list in self
                .lists
                .of(entity)
                .iter()
                .flat_map(|of| of.facets())
                .map(|facet| &facet.list)
            {
                self.lists.sets(list.key, &mut sets);
                of.extend(sets.drain(..));
            }
        }
        self.end_after_gap(|set| of.contains(&set));
    }

    fn end_after_gap(&self, is_of_it: impl Fn(u32) -> bool) {
        let is_any = self.with_tabs(|tabs| {
            let sets = tabs.sets.iter().map(|(place, _)| place);
            let gone: Vec<(u32, Why)> = sets.filter(|set| is_of_it(*set)).map(|set| (set, Why::Gap)).collect();
            tabs.end_later(&gone, now());
            !gone.is_empty()
        });
        if is_any {
            self.wake();
        }
    }

    /// How long ago, in milliseconds, what `seen` holds was read, at the most.
    #[must_use]
    pub fn age_of(&self, seen: &Seen) -> u64 {
        now().saturating_sub(seen.mark.at) + seen.lag.unwrap_or(0)
    }

    /// What a render on another member read, `age` milliseconds ago ([`Self::age_of`]), for a tab whose socket is here. Its
    /// changes since are looked for from a little before that, as it was on its way.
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
            lag: Some(MEMBER_LAG),
            lists: Vec::new(),
            unheld: false,
            basis: None,
            _interest: None,
        }
    }
}
