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

use std::collections::HashMap;
use std::hash::Hasher;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};

use moqui_db::sql::Condition;
use moqui_lib::sync::{read as read_lock, write as write_lock};
use siphasher::sip::SipHasher13;

use super::super::cache;
use super::super::facade::EntityFacade;
use super::answer::{Cell, Cells, Moment};
use super::column::{Column, NULL_HASH};
use super::facet::{first_now, made, narrowest, Facet, List, ListFind, Stand};
use super::index::ByKey;
use super::key::HashKey;
use super::settings::BYTES_PER_LIST;

/// Where the facets of an entity stand that are found by one field.
#[derive(Default)]
struct OfField {
    /// None while every one of them asks for no value.
    column: Option<Column>,
    by_hash: ByKey<Vec<Arc<Facet>>>,
    count: usize,
}

/// The facets of one entity.
#[derive(Default)]
struct OfEntity {
    count: usize,
    by_field: HashMap<Arc<str>, OfField>,
    /// Those with no equality to be found by.
    others: Vec<Arc<Facet>>,
    /// How many of them go by each field, and how many by fields that are not known.
    fields: HashMap<Arc<str>, usize>,
    any_field: usize,
    /// The serial of the last that came.
    newest: u64,
}

struct Held {
    list: Arc<List>,
    /// The facets, each with the number of its entity.
    facets: Vec<(u32, Arc<Facet>)>,
    holds: usize,
    /// The watch sets that show it.
    sets: Vec<u32>,
}

#[derive(Default)]
struct Table {
    lists: ByKey<Held>,
    entities: HashMap<u32, OfEntity>,
    serial: u64,
}

/// When rights moved: a list made before tells nothing more, as its filter may be another one now.
#[derive(Default)]
struct Rights {
    number: u64,
    /// The last time they moved for everyone.
    all: u64,
    /// For one user, and when that was, in milliseconds of [`super::now`].
    users: HashMap<Arc<str>, (u64, u64)>,
}

/// What became of lists and of what was to be told of them, since the start.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ListCounters {
    /// Lists not watched because their page or their entity was at its limit.
    pub left_out: u64,
    /// Lists watched by one equality alone, as their entity was at its limit.
    pub narrowed: u64,
    /// Questions to the database whether a user may see a row, and those it answered with yes.
    pub asked: u64,
    pub found: u64,
    /// Rows that no question was asked for, being over the limit or gone, so nobody was told.
    pub silent: u64,
}

#[derive(Default)]
struct Counts {
    left_out: AtomicU64,
    narrowed: AtomicU64,
    asked: AtomicU64,
    found: AtomicU64,
    silent: AtomicU64,
}

#[derive(Default)]
pub(super) struct Lists {
    /// The lists held, so that a write looks no further with none.
    len: AtomicUsize,
    table: RwLock<Table>,
    rights: RwLock<Rights>,
    /// A list was read as it was a while ago: from then on the ring keeps the prints of the rows written
    /// ([`super::written::Print`]).
    prints: AtomicBool,
    counts: Counts,
}

/// A page's share in a list, until it is dropped.
pub(super) struct Hold {
    lists: Arc<Lists>,
    pub(super) key: u64,
    /// The watch set that shows it, once its page is there.
    set: Option<u32>,
    /// Whose page it is, and when their filter was made ([`Rights`]).
    user: Arc<str>,
    rights: u64,
    /// The entities of a list with no filter: told when some records of one of them changed, which ones is not known.
    pub(super) wide: Vec<u32>,
    /// Its rows may be those of a while ago: from a replica, or the snapshot of a transaction.
    pub(super) behind: bool,
}

impl std::fmt::Debug for Hold {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "Hold({:x})", self.key)
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        self.lists.release(self.key, self.set);
    }
}

impl Hold {
    /// The set `set` shows it.
    pub(super) fn shown_by(&mut self, set: u32) {
        self.set = Some(set);
        if let Some(held) = write_lock(&self.lists.table).lists.get_mut(&self.key) {
            held.sets.push(set);
        }
    }

    /// Whether it says no more than `other`.
    pub(super) fn same_as(&self, other: &Self) -> bool {
        self.key == other.key && self.rights == other.rights && self.behind == other.behind
    }

    /// Whether its filter is still its user's.
    pub(super) fn in_force(&self) -> bool {
        let rights = read_lock(&self.lists.rights);
        let moved = rights.users.get(&self.user).map_or(0, |(number, _)| *number);
        self.rights >= rights.all.max(moved)
    }
}

/// Whose page a list is on, and what it may hold.
pub(super) struct Holder {
    pub(super) user: Arc<str>,
    /// [`Lists::rights`] before the filter was made.
    pub(super) rights: u64,
    pub(super) behind: bool,
    /// The most lists of one entity, and of all.
    pub(super) most: usize,
    pub(super) most_of_all: usize,
}

impl Lists {
    #[inline]
    pub(super) fn is_empty(&self) -> bool {
        self.len.load(Ordering::Acquire) == 0
    }

    pub(super) fn len(&self) -> usize {
        self.len.load(Ordering::Acquire)
    }

    pub(super) fn counters(&self) -> ListCounters {
        let of = |count: &AtomicU64| count.load(Ordering::Relaxed);
        ListCounters {
            left_out: of(&self.counts.left_out),
            narrowed: of(&self.counts.narrowed),
            asked: of(&self.counts.asked),
            found: of(&self.counts.found),
            silent: of(&self.counts.silent),
        }
    }

    pub(super) fn count_left_out(&self, more: usize) {
        self.counts.left_out.fetch_add(more as u64, Ordering::Relaxed);
    }

    pub(super) fn count_silent(&self, more: usize) {
        self.counts.silent.fetch_add(more as u64, Ordering::Relaxed);
    }

    pub(super) fn count_asked(&self, found: bool) {
        self.counts.asked.fetch_add(1, Ordering::Relaxed);
        self.counts.found.fetch_add(u64::from(found), Ordering::Relaxed);
    }

    /// The number of the rights in force: a filter made after this was asked for is of these or later ones.
    pub(super) fn rights(&self) -> u64 {
        read_lock(&self.rights).number
    }

    /// The rights of `users` may be others from now on, or with none those of everyone.
    pub(super) fn rights_moved(&self, users: Option<&[Arc<str>]>, now: u64) {
        let mut rights = write_lock(&self.rights);
        rights.number += 1;
        let number = rights.number;
        match users {
            None => {
                rights.all = number;
                rights.users.clear();
            }
            Some(users) => {
                for user in users {
                    rights.users.insert(Arc::clone(user), (number, now));
                }
            }
        }
    }

    /// Forget whose rights moved before `before`: no list is held for so long.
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

    /// Keep prints from now on. True for the first who asks.
    pub(super) fn keep_prints(&self) -> bool {
        !self.prints.swap(true, Ordering::AcqRel)
    }

    /// Hold the list of `find` for a page. None for one that is not watched.
    pub(super) fn hold(
        self: &Arc<Self>,
        facade: &EntityFacade,
        key: HashKey,
        find: &ListFind<'_>,
        holder: &Holder,
    ) -> Option<Hold> {
        let name = list_key(key, find, find.own.as_ref(), false);
        if let Some(wide) = self.held_again(name) {
            return Some(self.of_page(name, holder, wide));
        }
        if self.len() >= holder.most_of_all {
            self.count_left_out(1);
            return None;
        }
        let made_with = |own: Option<&Condition>| match made(facade, key, find, own) {
            Ok(made) => made,
            // the find itself fails with the message
            Err(err) => {
                tracing::debug!("A list of {} is not watched: {err}", find.name);
                Vec::new()
            }
        };
        let numbered = |made: super::facet::Made| {
            // of an entity whose records are not watched, its rows in a list are not either
            let plan = cache::watch_plan(facade, &made.entity).ok().flatten()?;
            Some((plan.entity, made))
        };
        let mut facets: Vec<_> = made_with(find.own.as_ref()).into_iter().filter_map(numbered).collect();
        let (mut name, mut own) = (name, find.own.clone());
        if self.is_full(&facets, holder.most) {
            // the lists of the entity past the limit are told apart by one equality, and by what their users may see
            own = narrowest(find.own.as_ref());
            name = list_key(key, find, own.as_ref(), true);
            if let Some(wide) = self.held_again(name) {
                return Some(self.of_page(name, holder, wide));
            }
            facets = made_with(own.as_ref()).into_iter().filter_map(numbered).collect();
            if self.is_full(&facets, holder.most.saturating_mul(2)) {
                self.count_left_out(1);
                return None;
            }
            self.counts.narrowed.fetch_add(1, Ordering::Relaxed);
        }
        if facets.is_empty() {
            return None;
        }
        let mut table = write_lock(&self.table);
        let wide = match table.lists.get_mut(&name) {
            Some(held) => {
                held.holds += 1;
                held.wide()
            }
            None => {
                table.serial += 1;
                let list = Arc::new(List {
                    key: name,
                    name: Arc::from(find.name),
                    own,
                    filter: find.filter.clone(),
                    since: first_now(find.now),
                    serial: table.serial,
                });
                let mut facets: Vec<(u32, Arc<Facet>)> = facets
                    .into_iter()
                    .map(|(entity, made)| (entity, Arc::new(made.of_list(&list))))
                    .collect();
                // the room of what they were made of is not to be held with them
                facets.shrink_to_fit();
                for (entity, facet) in &facets {
                    table.entities.entry(*entity).or_default().add(facet);
                }
                let held = Held {
                    list,
                    facets,
                    holds: 1,
                    sets: Vec::new(),
                };
                let wide = held.wide();
                table.lists.insert(name, held);
                self.len.store(table.lists.len(), Ordering::Release);
                wide
            }
        };
        drop(table);
        Some(self.of_page(name, holder, wide))
    }

    fn of_page(self: &Arc<Self>, key: u64, holder: &Holder, wide: Vec<u32>) -> Hold {
        Hold {
            lists: Arc::clone(self),
            key,
            set: None,
            user: Arc::clone(&holder.user),
            rights: holder.rights,
            wide,
            behind: holder.behind,
        }
    }

    /// Count one more page for the list `key`, when it is held.
    fn held_again(&self, key: u64) -> Option<Vec<u32>> {
        let mut table = write_lock(&self.table);
        let held = table.lists.get_mut(&key)?;
        held.holds += 1;
        Some(held.wide())
    }

    fn is_full(&self, facets: &[(u32, super::facet::Made)], most: usize) -> bool {
        let table = read_lock(&self.table);
        facets
            .iter()
            .any(|(entity, _)| table.entities.get(entity).is_some_and(|of| of.count >= most))
    }

    fn release(&self, key: u64, set: Option<u32>) {
        let mut table = write_lock(&self.table);
        let Some(held) = table.lists.get_mut(&key) else {
            return;
        };
        if let Some(at) = held.sets.iter().position(|one| Some(*one) == set) {
            held.sets.swap_remove(at);
        }
        held.holds -= 1;
        if held.holds > 0 {
            return;
        }
        let Some(held) = table.lists.remove(&key) else {
            return;
        };
        for (entity, facet) in &held.facets {
            if let Some(of) = table.entities.get_mut(entity) {
                of.remove(facet);
                if of.count == 0 {
                    table.entities.remove(entity);
                }
            }
        }
        if table.lists.is_empty() {
            table.lists = ByKey::default();
            table.entities = HashMap::new();
        }
        self.len.store(table.lists.len(), Ordering::Release);
    }

    /// Add the sets that show the list `key` to `out`. Answers how many pages that are still being made hold it.
    pub(super) fn sets(&self, key: u64, out: &mut Vec<u32>) -> usize {
        read_lock(&self.table).lists.get(&key).map_or(0, |held| {
            out.extend_from_slice(&held.sets);
            held.holds.saturating_sub(held.sets.len())
        })
    }

    /// The keys of the lists of `entity` that no filter is of.
    pub(super) fn unfiltered(&self, entity: u32) -> Vec<u64> {
        if self.is_empty() {
            return Vec::new();
        }
        let table = read_lock(&self.table);
        let of_it = table.lists.iter().filter(|(_, held)| held.wide().contains(&entity));
        of_it.map(|(key, _)| *key).collect()
    }

    /// The serial of the last list of `entity` that came.
    pub(super) fn newest(&self, entity: u32) -> u64 {
        let table = read_lock(&self.table);
        table.entities.get(&entity).map_or(0, |of| of.newest)
    }

    /// The fields that lists of `entity` go by: what a delete or an update of many rows reads of them beside their keys.
    pub(super) fn fields(&self, entity: u32) -> Vec<Arc<str>> {
        let table = read_lock(&self.table);
        table
            .entities
            .get(&entity)
            .map(|of| of.fields.keys().cloned().collect())
            .unwrap_or_default()
    }

    /// The fields a list of `entity` can be found by, whose hashes a print has.
    pub(super) fn hashed(&self, entity: u32) -> Vec<(Arc<str>, Column)> {
        let table = read_lock(&self.table);
        let Some(of) = table.entities.get(&entity) else {
            return Vec::new();
        };
        let mut out: Vec<(Arc<str>, Column)> = Vec::new();
        let facets = of.by_field.values().flat_map(|field| field.by_hash.values().flatten());
        for term in facets.chain(&of.others).flat_map(|facet| &facet.terms) {
            if let Some(column) = term.column.filter(|_| !out.iter().any(|(name, _)| *name == term.field)) {
                out.push((Arc::clone(&term.field), column));
            }
        }
        out
    }

    /// The facets of `entity` that a write may have to do with, each once, and the serial of the last list there is.
    /// `states` are the row as it was and as it is, as far as each is there; `fields` those an update wrote.
    pub(super) fn found(
        &self,
        entity: u32,
        states: &[&dyn Cells],
        update: Option<Option<&[String]>>,
        mut each: impl FnMut(&Arc<Facet>),
    ) -> u64 {
        let table = read_lock(&self.table);
        let Some(of) = table.entities.get(&entity) else {
            return table.serial;
        };
        if let Some(Some(fields)) = update {
            if of.any_field == 0 && !fields.iter().any(|name| of.fields.contains_key(name.as_str())) {
                return table.serial;
            }
        }
        let mut each = |facet: &Arc<Facet>| {
            if update.is_none_or(|fields| facet.goes_by(fields)) {
                each(facet);
            }
        };
        for (name, field) in &of.by_field {
            let hashes: Vec<Option<u64>> = states
                .iter()
                .map(|state| match state.cell(name) {
                    Cell::Unknown => None,
                    Cell::Hash(hash) => Some(hash),
                    Cell::Value(value) if value.is_null() => Some(NULL_HASH),
                    // no facet asks for a value: any stands for one that none of them has
                    Cell::Value(value) => field
                        .column
                        .as_ref()
                        .map_or(Some(NULL_HASH + 1), |column| column.hash(value)),
                })
                .collect();
            if hashes.contains(&None) {
                field.each(&mut each);
                continue;
            }
            for (at, hash) in hashes.iter().enumerate() {
                let hash = hash.unwrap_or(NULL_HASH);
                for facet in field.by_hash.get(&hash).into_iter().flatten() {
                    // one that a state before this one led to already
                    let known = hashes[..at]
                        .iter()
                        .flatten()
                        .any(|hash| facet.found_by().contains(hash));
                    if !known {
                        each(facet);
                    }
                }
            }
        }
        of.others.iter().for_each(&mut each);
        table.serial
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

    pub(super) fn bytes(&self) -> usize {
        self.len() * BYTES_PER_LIST
    }
}

impl Held {
    fn wide(&self) -> Vec<u32> {
        if self.list.filter.is_some() {
            return Vec::new();
        }
        let mut entities: Vec<u32> = self.facets.iter().map(|(entity, _)| *entity).collect();
        entities.dedup();
        entities
    }
}

impl OfField {
    fn each(&self, each: &mut impl FnMut(&Arc<Facet>)) {
        for (hash, facets) in &self.by_hash {
            for facet in facets {
                // one with several hashes stands under each of them
                if facet.found_by().first() == Some(hash) {
                    each(facet);
                }
            }
        }
    }
}

impl OfEntity {
    fn add(&mut self, facet: &Arc<Facet>) {
        self.count += 1;
        self.newest = self.newest.max(facet.list.serial);
        for name in facet.fields() {
            *self.fields.entry(Arc::clone(name)).or_insert(0) += 1;
        }
        self.any_field += usize::from(facet.goes_by_any());
        // by the equality that tells it best from those there are: the fewest facets under its hashes
        let crowd = |at: &usize| {
            let term = &facet.terms[*at];
            let of_field = self.by_field.get(&term.field);
            let held = |hash: &u64| of_field.and_then(|of| of.by_hash.get(hash)).map_or(0, Vec::len);
            (term.hashes.iter().map(held).max().unwrap_or(0), term.hashes.len())
        };
        let Some(at) = (0..facet.terms.len())
            .filter(|at| !facet.terms[*at].hashes.is_empty())
            .min_by_key(crowd)
        else {
            self.others.push(Arc::clone(facet));
            return;
        };
        facet.find_by(at);
        let term = &facet.terms[at];
        let of_field = self.by_field.entry(Arc::clone(&term.field)).or_default();
        of_field.count += 1;
        of_field.column = of_field.column.or(term.column);
        for hash in &term.hashes {
            of_field.by_hash.entry(*hash).or_default().push(Arc::clone(facet));
        }
    }

    fn remove(&mut self, facet: &Arc<Facet>) {
        self.count -= 1;
        for name in facet.fields() {
            if let Some(count) = self.fields.get_mut(name) {
                *count -= 1;
                if *count == 0 {
                    self.fields.remove(name);
                }
            }
        }
        self.any_field -= usize::from(facet.goes_by_any());
        let out = |facets: &mut Vec<Arc<Facet>>| {
            if let Some(at) = facets.iter().position(|held| Arc::ptr_eq(held, facet)) {
                facets.swap_remove(at);
            }
        };
        let Some(term) = facet.found_term() else {
            out(&mut self.others);
            return;
        };
        let Some(of_field) = self.by_field.get_mut(&term.field) else {
            return;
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
    }
}

/// The key of the list of `find` with its own condition `own`; `narrowed`, when that is one equality of it.
fn list_key(key: HashKey, find: &ListFind<'_>, own: Option<&Condition>, narrowed: bool) -> u64 {
    let mut text = String::with_capacity(256);
    for condition in [own, find.filter.as_ref()] {
        if let Some(condition) = condition {
            cache::write_condition(condition, &mut text);
        }
        text.push('\u{1}');
    }
    if !narrowed {
        let mut order = find.order.clone();
        order.sort_unstable();
        order.dedup();
        for name in order {
            text.push_str(name);
            text.push('\u{1}');
        }
    }
    let mut hasher = SipHasher13::new_with_key(key.bytes());
    for part in [if narrowed { "narrowed" } else { "list" }, find.name, &text] {
        hasher.write(part.as_bytes());
        hasher.write_u8(0xff);
    }
    hasher.finish()
}

/// What the facet `facet` says of a row that is there or not.
pub(super) fn stand(facet: &Facet, state: Option<&dyn Cells>) -> Stand {
    state.map_or(Stand::Out, |row| facet.stand(row, &Moment::since(facet.list.since)))
}
