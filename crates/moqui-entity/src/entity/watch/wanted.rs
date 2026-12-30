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
//! What the lists of the pages on each member of a cluster go by, as the members tell each other. A member that has tabs names,
//! for each entity of which its pages have lists, the fields whose hashes say something of them; the others send those hashes
//! with each row that they write ([`super::share`]). Where a user's filter goes by more than hashes say, that is told too: such
//! a row is sent with its key, sealed ([`super::sealed`]), so that this member's database can be asked. No value of a condition is
//! told, nor whose list it is.
//!
//! What a list goes by that is new to the others is not known to them for a moment. A row that they write then may come
//! without what a filter asks for, and nobody is told of it. So a page with such a filter looks again soon after they were told
//! ([`Watches::is_unsaid`]), whether anything was written or not: when it does says nothing of what others write. What was said
//! once is said for an hour more ([`KEEP`]), so that this is seldom.

use std::collections::HashMap;
use std::sync::Arc;

use moqui_lib::sync::lock;

use super::super::cache;
use super::super::facade::EntityFacade;
use super::column::Column;
use super::facet::{ByHash, Facet};
use super::written::Print;
use super::{now, read, Watches};

/// How long, in milliseconds, it takes at most until the other members go by what they were told.
pub(super) const SETTLE: u64 = 2_000;
/// How long what no list goes by any more is still said.
const KEEP: u64 = 60 * 60_000;

/// What the lists of one entity on a member go by.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Wanted {
    /// The full name of the entity.
    pub entity: Arc<str>,
    /// The fields whose hashes say something of the lists.
    pub fields: Vec<Arc<str>>,
    /// Those by which it is said whether a user may see a row: where one has no hash the row is asked for.
    pub seen_by: Vec<Arc<str>>,
    /// Hashes do not say that for every list.
    pub asks: bool,
}

impl Wanted {
    /// Whether what is sent for this is all that `other` wants.
    fn has(&self, other: &Self) -> bool {
        let all = |held: &[Arc<str>], names: &[Arc<str>]| names.iter().all(|name| held.contains(name));
        self.entity == other.entity
            && all(&self.fields, &other.fields)
            && all(&self.seen_by, &other.seen_by)
            && (self.asks || !other.asks)
    }
}

/// What the lists of an entity on this member go by, with how many of them do.
#[derive(Default, Clone)]
pub(super) struct Needs {
    fields: HashMap<Arc<str>, (Column, usize)>,
    seen_by: HashMap<Arc<str>, usize>,
    asks: usize,
}

impl Needs {
    /// One more list. True when it goes by something that none did.
    pub(super) fn add(&mut self, by: ByHash) -> bool {
        let before = self.len();
        for (name, column) in by.fields {
            self.fields.entry(name).or_insert((column, 0)).1 += 1;
        }
        for name in by.seen_by {
            *self.seen_by.entry(name).or_insert(0) += 1;
        }
        self.asks += usize::from(by.asks);
        self.len() > before
    }

    pub(super) fn remove(&mut self, by: &ByHash) {
        for (name, _) in &by.fields {
            if let Some((_, count)) = self.fields.get_mut(name) {
                *count -= 1;
                if *count == 0 {
                    self.fields.remove(name);
                }
            }
        }
        for name in &by.seen_by {
            if let Some(count) = self.seen_by.get_mut(name) {
                *count -= 1;
                if *count == 0 {
                    self.seen_by.remove(name);
                }
            }
        }
        self.asks -= usize::from(by.asks);
    }

    fn len(&self) -> usize {
        self.fields.len() + self.seen_by.len() + usize::from(self.asks > 0)
    }

    /// The fields whose hashes say something of the lists.
    pub(super) fn columns(&self) -> impl Iterator<Item = (&Arc<str>, &Column)> {
        self.fields.iter().map(|(name, (column, _))| (name, column))
    }
}

/// When something was first said, and when a list last went by it.
#[derive(Clone, Copy)]
struct Age {
    said: u64,
    used: u64,
}

/// What the others were told of one entity.
struct SaidOf {
    of: Age,
    fields: HashMap<Arc<str>, Age>,
    seen_by: HashMap<Arc<str>, Age>,
    asks: Option<Age>,
}

/// What the others were told, by the numbers of the entities.
#[derive(Default)]
pub(super) struct Said {
    entities: HashMap<u32, SaidOf>,
    /// When something was last said for the first time.
    last: u64,
}

impl Said {
    /// Take `needs`, what the lists of `entity` go by now. True when some of it was not said yet.
    pub(super) fn add(&mut self, entity: u32, needs: &Needs, now: u64) -> bool {
        let age = Age { said: now, used: now };
        let mut is_new = !self.entities.contains_key(&entity);
        let of = self.entities.entry(entity).or_insert_with(|| SaidOf {
            of: age,
            fields: HashMap::new(),
            seen_by: HashMap::new(),
            asks: None,
        });
        of.of.used = now;
        for (held, names) in [
            (&mut of.fields, needs.fields.keys().collect::<Vec<_>>()),
            (&mut of.seen_by, needs.seen_by.keys().collect()),
        ] {
            for name in names {
                if let Some(held) = held.get_mut(name) {
                    held.used = now;
                } else {
                    held.insert(Arc::clone(name), age);
                    is_new = true;
                }
            }
        }
        if needs.asks > 0 {
            is_new |= of.asks.is_none();
            of.asks.get_or_insert(age).used = now;
        }
        if is_new {
            self.last = now;
        }
        is_new
    }

    /// All of it was said long ago, for a test that does not wait.
    #[cfg(test)]
    pub(super) fn settle(&mut self) {
        self.last = 0;
        for of in self.entities.values_mut() {
            let ages = of.fields.values_mut().chain(of.seen_by.values_mut());
            ages.chain(&mut of.asks)
                .chain([&mut of.of])
                .for_each(|age| age.said = 0);
        }
    }

    /// Forget what no list went by for long.
    pub(super) fn forget(&mut self, now: u64) {
        let is_kept = |age: &Age| age.used + KEEP > now;
        self.entities.retain(|_, of| {
            of.fields.retain(|_, age| is_kept(age));
            of.seen_by.retain(|_, age| is_kept(age));
            of.asks = of.asks.filter(is_kept);
            is_kept(&of.of)
        });
    }

    /// Whether all there is was said long enough before `began`.
    pub(super) fn is_settled(&self, began: u64) -> bool {
        self.last + SETTLE <= began
    }

    /// Whether the others knew at `began` by what the filter of `facet`, of the entity `entity`, tells who may see a row.
    pub(super) fn is_known(&self, entity: u32, facet: &Facet, began: u64) -> bool {
        let is_known = |age: &Age| age.said + SETTLE <= began;
        let by = facet.by_hash();
        self.entities.get(&entity).is_some_and(|of| {
            let has = |name: &Arc<str>| {
                [&of.fields, &of.seen_by]
                    .into_iter()
                    .all(|held| held.get(name).is_some_and(is_known))
            };
            is_known(&of.of) && by.seen_by.iter().all(has) && (!by.asks || of.asks.as_ref().is_some_and(is_known))
        })
    }

    /// All of it, with no names of the entities.
    pub(super) fn all(&self) -> Vec<(u32, Wanted)> {
        let sorted = |held: &HashMap<Arc<str>, Age>| {
            let mut names: Vec<Arc<str>> = held.keys().cloned().collect();
            names.sort_unstable();
            names
        };
        let wanted = |(entity, of): (&u32, &SaidOf)| {
            let wanted = Wanted {
                entity: Arc::default(),
                fields: sorted(&of.fields),
                seen_by: sorted(&of.seen_by),
                asks: of.asks.is_some(),
            };
            (*entity, wanted)
        };
        self.entities.iter().map(wanted).collect()
    }
}

/// What the lists of one entity on the other members go by.
#[derive(Default, Clone)]
pub(super) struct OfOthers {
    pub(super) fields: Vec<(Arc<str>, Column)>,
    seen_by: Vec<Arc<str>>,
    asks: bool,
}

impl OfOthers {
    fn add(&mut self, other: &Self) {
        for (name, column) in &other.fields {
            if !self.fields.iter().any(|(held, _)| held == name) {
                self.fields.push((Arc::clone(name), *column));
            }
        }
        for name in &other.seen_by {
            if !self.seen_by.contains(name) {
                self.seen_by.push(Arc::clone(name));
            }
        }
        self.asks |= other.asks;
    }

    /// Whether some member may have to ask its database for the row of `print`.
    pub(super) fn may_ask(&self, print: &Print) -> bool {
        !print.is_gone() && (self.asks || self.seen_by.iter().any(|name| !print.is_sure(name)))
    }
}

/// What each of the other members said, by its id, and that made ready: by the numbers of the entities.
#[derive(Default)]
pub(super) struct Others {
    members: HashMap<String, (Vec<Wanted>, HashMap<u32, OfOthers>)>,
}

impl Others {
    fn all(&self) -> HashMap<u32, OfOthers> {
        let mut all: HashMap<u32, OfOthers> = HashMap::new();
        for (entity, of) in self.members.values().flat_map(|(_, made)| made) {
            all.entry(*entity).or_default().add(of);
        }
        all
    }
}

impl Watches {
    /// Whether there are other members to tell what the lists here go by.
    pub fn among_others(&self, on: bool) {
        self.lists.among_others(on);
    }

    /// What the lists here go by, for the other members: when some of it was not said yet, or with `again` in any case. None
    /// also when there is nobody to tell ([`Self::among_others`]).
    #[must_use]
    pub fn wants(&self, again: bool) -> Option<Vec<Wanted>> {
        let named = |(entity, wanted): (u32, Wanted)| Wanted {
            entity: self.name(entity),
            ..wanted
        };
        let mut wanted: Vec<Wanted> = self.lists.wants(now(), again)?.into_iter().map(named).collect();
        wanted.sort_unstable_by(|one, other| one.entity.cmp(&other.entity));
        Some(wanted)
    }

    /// What the other members were told of the lists here, for one that did not hear it.
    #[must_use]
    pub fn wanted(&self) -> Vec<Wanted> {
        let said = lock(&self.lists.said).all();
        let named = said.into_iter().map(|(entity, wanted)| Wanted {
            entity: self.name(entity),
            ..wanted
        });
        named.collect()
    }

    /// The lists of the member `member` go by `wanted`: what is written here is sent with that from now on. Answers the entities of
    /// which some of it was not known here.
    pub fn wanted_by(&self, facade: &EntityFacade, member: &str, wanted: Vec<Wanted>) -> Vec<Arc<str>> {
        let Some(key) = self.hash_key() else {
            return Vec::new();
        };
        let unknown = {
            let others = lock(&self.lists.others);
            let held = others.members.get(member).map_or(&[][..], |(held, _)| held);
            if *held == wanted[..] {
                return Vec::new();
            }
            let is_new = |one: &&Wanted| !held.iter().any(|held| held.has(one));
            let new = wanted.iter().filter(is_new).map(|one| Arc::clone(&one.entity));
            new.collect()
        };
        let mut made = HashMap::new();
        for one in &wanted {
            // one that is not known here, or whose records are not watched, is not written here either
            let Ok(Some(plan)) = cache::watch_plan(facade, &one.entity) else {
                continue;
            };
            let columns = facade.with_entity(&one.entity, |entity, dialect, model| {
                let of = |name: &Arc<str>| {
                    let column = Column::of(key, entity, name, dialect, model)?;
                    column.hashes().then(|| (Arc::clone(name), column))
                };
                Ok(one.fields.iter().filter_map(of).collect())
            });
            let of = OfOthers {
                fields: columns.unwrap_or_default(),
                seen_by: one.seen_by.clone(),
                asks: one.asks,
            };
            made.insert(plan.entity, of);
        }
        let mut others = lock(&self.lists.others);
        others.members.insert(member.to_string(), (wanted, made));
        self.lists.set_others(others.all());
        unknown
    }

    /// The member `member` has no lists any more.
    pub(super) fn wanted_by_no_more(&self, member: &str) {
        let mut others = lock(&self.lists.others);
        if others.members.remove(member).is_some() {
            self.lists.set_others(others.all());
        }
    }

    /// Whether the other members did not know, when the render of `seen` began, by what a filter of its lists tells who may see
    /// a row: of one that they wrote meanwhile the tab may not hear.
    pub(super) fn is_unsaid(&self, seen: &read::Seen) -> bool {
        self.lists.is_unsaid(&seen.lists, seen.mark.at)
    }
}
