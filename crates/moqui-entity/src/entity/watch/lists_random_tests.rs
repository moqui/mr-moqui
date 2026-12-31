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
//! Transactions made at random, with several kinds of filter: nobody is told of a row that they could not see before the
//! transaction nor can after it, nor of one that was rolled back. What each may see is worked out here from the rows alone. Also
//! while others keep the finds of all maps in doubt, and the questions are few, so that news wait over several transactions.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::{to_plain_string, Value};

use super::super::super::tabs::LAST_END;
use super::super::super::{grounds, now, read, NewsOf, TabNews};
use super::super::{create, limited, open, text, THING};
use super::groups::{self, TASK_SUM};
use super::{away, elsewhere, filtered, find, read_page, show, through_thing, TASK, TASK_THING};
use crate::entity::{EntityFacade, EntityValue};
use crate::transaction::TransactionAttribute;

pub(super) const OWNERS: [&str; 4] = ["ann", "bob", "cid", "dan"];
const THINGS: [&str; 6] = ["T1", "T2", "T3", "T4", "T5", "T6"];
pub(super) const STATUS: [&str; 3] = ["Open", "Done", "New"];
pub(super) const LABELS: [&str; 4] = ["one", "two", "secret", "four"];

struct Thing {
    owner: String,
    label: String,
}

struct State {
    /// The thing of each task.
    tasks: BTreeMap<String, Option<String>>,
    things: BTreeMap<String, Thing>,
}

/// The same numbers in each run.
pub(super) struct Rng(pub(super) u64);

impl Rng {
    pub(super) fn below(&mut self, most: usize) -> usize {
        let next = self.0.wrapping_mul(6_364_136_223_846_793_005);
        self.0 = next.wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) as usize) % most
    }

    pub(super) fn of<'a>(&mut self, all: &[&'a str]) -> &'a str {
        all[self.below(all.len())]
    }
}

/// What a user may see of the tasks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// Those of the things they own, whose ids the map reads.
    Ids,
    /// The same by the record itself, which the database is asked for.
    Through,
    /// All but those of secret things, whose ids the map reads.
    NotSecret,
    /// All, in a view with the thing, which they see when they own it.
    Member,
    /// How many there are of each status in all, of the things they own.
    Groups,
}

const KINDS: [Kind; 5] = [Kind::Ids, Kind::Through, Kind::NotSecret, Kind::Member, Kind::Groups];

struct Page {
    user: &'static str,
    kind: Kind,
    /// The things that its map read.
    read: BTreeSet<String>,
}

fn state(facade: &EntityFacade) -> State {
    let of = |row: &EntityValue, name: &str| row.get(name).filter(|value| !value.is_null()).map(to_plain_string);
    let or_empty = |row: &EntityValue, name: &str| of(row, name).unwrap_or_default();
    let rows = |entity: &str| find(facade, entity).use_cache(false).list().unwrap();
    let task = |row: &EntityValue| (or_empty(row, "taskId"), of(row, "thingId"));
    let thing = |row: &EntityValue| {
        let (owner, label) = (or_empty(row, "ownerId"), or_empty(row, "label"));
        (or_empty(row, "thingId"), Thing { owner, label })
    };
    State {
        tasks: rows(TASK).iter().map(task).collect(),
        things: rows(THING).iter().map(thing).collect(),
    }
}

/// What the map of `kind` reads.
fn ids_of(kind: Kind, user: &str, state: &State) -> BTreeSet<String> {
    let wanted = |thing: &Thing| match kind {
        Kind::Ids => thing.owner == user,
        Kind::NotSecret => thing.label == "secret",
        Kind::Through | Kind::Member | Kind::Groups => false,
    };
    let of = state.things.iter().filter(|(_, thing)| wanted(thing));
    of.map(|(id, _)| id.clone()).collect()
}

fn sees_task(page: &Page, read: &BTreeSet<String>, id: &str, state: &State) -> bool {
    let Some(thing) = state.tasks.get(id) else {
        return false;
    };
    let owns = |id: &String| state.things.get(id).is_some_and(|thing| thing.owner == page.user);
    match page.kind {
        Kind::Ids => thing.as_ref().is_some_and(|thing| read.contains(thing)),
        Kind::NotSecret => thing.as_ref().is_none_or(|thing| !read.contains(thing)),
        Kind::Through | Kind::Groups => thing.as_ref().is_some_and(owns),
        Kind::Member => true,
    }
}

/// The members of a cluster, or the one that is alone, by what they do.
struct Setting {
    /// Renders the pages.
    facade: Arc<EntityFacade>,
    writer: Arc<EntityFacade>,
    /// With it another member has the sockets of the tabs: the one that writes.
    away: Option<away::Members>,
}

impl Setting {
    fn of_one() -> Self {
        let facade = Arc::new(open());
        Self {
            writer: Arc::clone(&facade),
            facade,
            away: None,
        }
    }

    fn of_two() -> Self {
        let [facade, writer] = elsewhere::members().map(Arc::new);
        Self {
            facade,
            writer,
            away: None,
        }
    }

    fn of_two_with_the_sockets_elsewhere() -> Self {
        let members = away::members();
        Self {
            facade: Arc::clone(&members.renderer),
            writer: Arc::clone(&members.socket),
            away: Some(members),
        }
    }

    fn is_one(&self) -> bool {
        Arc::ptr_eq(&self.facade, &self.writer)
    }

    fn show(&self, user: &'static str, seen: read::Seen) {
        match &self.away {
            None => show(&self.facade, user, seen),
            Some(members) => {
                members.take(user, 1, seen);
                members.shows(user, 1);
            }
        }
    }

    fn talk(&self) {
        match &self.away {
            None if self.is_one() => {}
            None => drop(elsewhere::talk(&self.facade, &self.writer)),
            Some(members) => members.talk(),
        }
    }

    /// The other knows long since what the pages go by.
    fn settle(&self) {
        match &self.away {
            None if self.is_one() => {}
            None => elsewhere::settle(&self.facade, &self.writer),
            Some(members) => members.settle(),
        }
    }

    /// What the tabs are told at `at`, with what the database is asked for meanwhile or as it is.
    fn news_at(&self, at: u64) -> Vec<TabNews> {
        while self.facade.watches().asks_wait() {
            self.facade.watches().answer_asks(&self.facade);
        }
        self.turn_at(at)
    }

    fn turn_at(&self, at: u64) -> Vec<TabNews> {
        match &self.away {
            Some(members) => members.turn_at(at),
            None => self.facade.watches().take_news_at(at),
        }
    }
}

fn make_page(setting: &Setting, rng: &mut Rng, user: &'static str) -> Page {
    let facade = &*setting.facade;
    let kind = KINDS[rng.below(KINDS.len())];
    let read = ids_of(kind, user, &state(facade));
    let own = match rng.below(if kind == Kind::Member { 5 } else { 3 }) {
        0 => Some(Condition::equals("statusId", text(rng.of(&STATUS)))),
        1 => Some(Condition::not_equals("statusId", text(rng.of(&STATUS)))),
        2 => None,
        3 => Some(Condition::is_null("ownerId")),
        _ => Some(Condition::equals("thingLabel", text(rng.of(&LABELS)))),
    };
    let ids: Vec<Value> = read.iter().map(|id| text(id)).collect();
    let (name, filter) = match kind {
        Kind::Ids => (TASK, Condition::is_in("thingId", ids)),
        Kind::NotSecret => {
            let not_in = Condition::not_in("thingId", ids);
            (TASK, Condition::Or(vec![Condition::is_null("thingId"), not_in]))
        }
        Kind::Through => (TASK, through_thing(facade, user)),
        Kind::Groups => (TASK_SUM, through_thing(facade, user)),
        Kind::Member => {
            let own = Condition::equals("ownerId", text(user));
            (TASK_THING, Condition::OfMember("THG".to_string(), Box::new(own)))
        }
    };
    let watches = facade.watches();
    let since = watches.mark_now();
    let look = || {
        read_page(facade, user, || {
            grounds::begin_filter();
            if matches!(kind, Kind::Ids | Kind::NotSecret) {
                let _paused = read::pause();
                let making = grounds::begin().unwrap();
                let by = if kind == Kind::Ids {
                    Condition::equals("ownerId", text(user))
                } else {
                    Condition::equals("label", text("secret"))
                };
                let rows = find(facade, THING).condition(by).use_cache(false);
                assert_eq!(rows.select_field("thingId").list().unwrap().len(), read.len());
                drop(making.end());
            }
            if kind == Kind::Groups {
                groups::filtered(facade, own.clone(), &filter);
            } else {
                filtered(facade, name, own.clone(), Some(filter.clone()));
            }
        })
    };
    setting.show(user, look());
    // a watch that stands on the same is told by the same rules
    watches.stand(user, Vec::new(), None);
    watches.stand_lists(user, look().take_lists(), since);
    Page { user, kind, read }
}

/// The ids of the tasks and of the things that a transaction wrote.
#[derive(Debug, Default)]
struct Wrote {
    tasks: BTreeSet<String>,
    things: BTreeSet<String>,
}

fn change_of(rng: &mut Rng) -> (&'static str, Value) {
    match rng.below(3) {
        0 if rng.below(6) == 0 => ("thingId", Value::Null),
        0 => ("thingId", text(rng.of(&THINGS))),
        1 => ("statusId", text(rng.of(&STATUS))),
        _ => ("label", text(rng.of(&LABELS))),
    }
}

/// One write of a task or a thing: of a value read now or a while ago, or of many with one statement.
fn write(facade: &EntityFacade, rng: &mut Rng, old: &mut Vec<EntityValue>, wrote: &mut Wrote) -> Result<(), Error> {
    let id = format!("K{}", rng.below(8));
    let one = |entity: &str, key: &str, id: &str| {
        let row = find(facade, entity).eq(key, text(id)).use_cache(false);
        row.one().unwrap()
    };
    match rng.below(10) {
        0 | 1 => {
            wrote.tasks.insert(id.clone());
            let mut row = facade.make_value(TASK)?;
            row.set("taskId", text(&id));
            row.set("thingId", text(rng.of(&THINGS)));
            row.set("statusId", text(rng.of(&STATUS)));
            row.set("label", text(rng.of(&LABELS)));
            row.create_or_update(facade).map(drop)
        }
        2 | 3 => {
            let Some(mut row) = one(TASK, "taskId", &id) else {
                return Ok(());
            };
            wrote.tasks.insert(id);
            let (name, value) = change_of(rng);
            row.set(name, value);
            row.update(facade)
        }
        4 | 5 if !old.is_empty() => {
            let mut row = old.swap_remove(rng.below(old.len()));
            wrote.tasks.insert(to_plain_string(row.get("taskId").unwrap()));
            if rng.below(4) == 0 {
                return row.delete(facade);
            }
            let (name, value) = change_of(rng);
            row.set(name, value);
            row.update(facade)
        }
        6 => {
            let of_status = || find(facade, TASK).eq("statusId", text("Open"));
            let rows = of_status().use_cache(false).list()?;
            let ids = rows.iter().map(|row| to_plain_string(row.get("taskId").unwrap()));
            wrote.tasks.extend(ids);
            let (name, value) = change_of(rng);
            of_status().update_all([(name.to_string(), value)]).map(drop)
        }
        7 => {
            wrote.tasks.insert(id.clone());
            find(facade, TASK).eq("taskId", text(&id)).delete_all().map(drop)
        }
        _ => {
            let id = rng.of(&THINGS);
            wrote.things.insert(id.to_string());
            let (owner, label) = (rng.of(&OWNERS), rng.of(&LABELS));
            let Some(mut row) = one(THING, "thingId", id) else {
                let pairs = [("thingId", text(id)), ("ownerId", text(owner)), ("label", text(label))];
                create(facade, THING, &pairs);
                return Ok(());
            };
            match rng.below(3) {
                0 => return row.delete(facade),
                1 => row.set("ownerId", text(owner)),
                _ => row.set("label", text(label)),
            };
            row.update(facade)
        }
    }
}

/// The users whose standing watches are told that a row came into a list of theirs, or left one.
fn told_to_watches(facade: &EntityFacade) -> BTreeSet<String> {
    let news = facade.watches().wait_standing(std::time::Duration::ZERO);
    let of_lists = news.iter().filter(|news| news.of == NewsOf::List);
    of_lists.map(|news| news.watch.to_string()).collect()
}

/// Whether the user of `page` may be told of what was written: a row that they see before or after.
fn may_hear(page: &Page, wrote: &Wrote, before: &State, after: &State) -> bool {
    let read = ids_of(page.kind, page.user, after);
    let sees = |id: &String| sees_task(page, &page.read, id, before) || sees_task(page, &read, id, after);
    // whoever sees every task may hear of one that was made and is gone again
    let sees_all = page.kind == Kind::Member || (page.kind == Kind::NotSecret && page.read.is_empty());
    let owns = |id: &String| {
        let of = |state: &State| state.things.get(id).is_some_and(|thing| thing.owner == page.user);
        of(before) || of(after)
    };
    let hears_of_thing = matches!(page.kind, Kind::Member | Kind::Groups) && wrote.things.iter().any(owns);
    wrote.tasks.iter().any(sees) || (sees_all && !wrote.tasks.is_empty()) || hears_of_thing
}

#[test]
fn nobody_is_told_of_a_row_they_may_not_see() {
    // so where another member of the cluster writes than the one with the pages
    let of_other = rows_at_random(Setting::of_two);
    let of_one = rows_at_random(Setting::of_one);
    assert_eq!(of_one, of_other, "the hashes say the same as the values");
    // and where that other one has the sockets of the tabs too
    let of_away = rows_at_random(Setting::of_two_with_the_sockets_elsewhere);
    assert_eq!(
        of_one, of_away,
        "the member with the lists says the same as if it had the sockets"
    );
}

/// Answers who is told or is to look again, by run and step.
fn rows_at_random(open: impl Fn() -> Setting) -> BTreeSet<(u64, usize, &'static str)> {
    let mut heard = BTreeSet::new();
    let (mut told, mut ended) = (0, 0);
    for run in 0..12 {
        let setting = open();
        let (facade, writer) = (&*setting.facade, &*setting.writer);
        let watches = facade.watches();
        limited(writer.watches(), r#"max-user-percent="100" expire-minutes="1000""#);
        limited(watches, r#"max-user-percent="100" expire-minutes="1000""#);
        let mut rng = Rng(77 + run);
        // later each time, so that a page may be ended again
        let mut clock = 0;
        for id in &THINGS[..4] {
            let (owner, label) = (rng.of(&OWNERS), rng.of(&LABELS));
            let pairs = [("thingId", text(id)), ("ownerId", text(owner)), ("label", text(label))];
            create(facade, THING, &pairs);
        }
        // another member knows what all these pages go by
        for _ in 0..30 {
            make_page(&setting, &mut rng, "ann");
            setting.settle();
        }
        let mut old: Vec<EntityValue> = Vec::new();
        for step in 0..40 {
            let pages: Vec<Page> = OWNERS.iter().map(|user| make_page(&setting, &mut rng, user)).collect();
            let before = state(facade);
            let mut wrote = Wrote::default();
            setting.talk();
            let tx = writer.transactions_for(TASK).unwrap();
            let done = tx.run(TransactionAttribute::ForceNew, None, || {
                for _ in 0..=rng.below(4) {
                    write(writer, &mut rng, &mut old, &mut wrote)?;
                }
                if rng.below(8) == 0 {
                    return Err(Error::new("rolled back at will"));
                }
                Ok(())
            });
            setting.talk();
            let after = state(facade);
            clock += 4 * LAST_END;
            let mut news = Vec::new();
            for wait in [0, 0, LAST_END + 1] {
                news.extend(setting.news_at(now() + clock + wait));
            }
            let watched = told_to_watches(facade);
            for page in &pages {
                let scopes = news.iter().filter(|news| *news.user == *page.user);
                let scopes: Vec<_> = scopes.flat_map(|news| &news.scopes).collect();
                ended += scopes.iter().filter(|scope| scope.lapsed).count();
                let is_told = scopes.iter().any(|scope| scope.changed);
                let user = page.user;
                if !scopes.is_empty() {
                    heard.insert((run, step, user));
                }
                // of what another member wrote that one tells the watches
                assert_eq!(
                    is_told && setting.is_one(),
                    watched.contains(user),
                    "run {run}, step {step}: a tab and a watch of {user}"
                );
                if !is_told {
                    continue;
                }
                told += 1;
                let (tasks, things) = (&wrote.tasks, &wrote.things);
                assert!(
                    done.is_ok() && may_hear(page, &wrote, &before, &after),
                    "run {run}, step {step}: {} ({:?}) was told of {tasks:?} and {things:?}, {done:?}",
                    page.user,
                    page.kind
                );
            }
            let some = find(facade, TASK).use_cache(false).list().unwrap();
            old.extend(some.into_values().into_iter().filter(|_| rng.below(4) == 0));
            old.drain(..old.len().saturating_sub(12));
        }
    }
    assert!(
        told > 200 && ended > 50,
        "{told} told and {ended} ended are too few to say anything"
    );
    heard
}

/// A transaction as it was, and what there was before and after it.
struct Step {
    wrote: Wrote,
    before: State,
    after: State,
}

/// Whether the user of `page` could see a row that one of `steps` wrote, by the filter they had then: before it was written, or
/// ever since.
fn could_hear(page: &Page, steps: &[Step]) -> bool {
    let sees = |id: &String, state: &State| sees_task(page, &ids_of(page.kind, page.user, state), id, state);
    steps.iter().enumerate().any(|(at, step)| {
        let of_task = |id: &String| sees(id, &step.before) || steps[at..].iter().any(|later| sees(id, &later.after));
        let sees_all = |state: &State| page.kind == Kind::NotSecret && ids_of(page.kind, page.user, state).is_empty();
        let all = page.kind == Kind::Member || sees_all(&step.before) || sees_all(&step.after);
        let owns = |id: &String, state: &State| state.things.get(id).is_some_and(|thing| thing.owner == page.user);
        let of_thing = |id: &String| owns(id, &step.before) || owns(id, &step.after);
        let hears_of_thing = matches!(page.kind, Kind::Member | Kind::Groups) && step.wrote.things.iter().any(of_thing);
        step.wrote.tasks.iter().any(of_task) || (all && !step.wrote.tasks.is_empty()) || hears_of_thing
    })
}

/// Whether the right by which `page` was read was taken away in one of `steps` and given back in a later one: between two
/// questions that is not seen.
fn was_given_back(page: &Page, steps: &[Step]) -> bool {
    let same = |step: &Step| ids_of(page.kind, page.user, &step.after) == page.read;
    let lost = steps.iter().position(|step| !same(step));
    lost.is_some_and(|lost| steps[lost..].iter().any(same))
}

#[test]
fn nobody_is_told_of_more_while_the_finds_of_maps_are_in_doubt() {
    doubts_at_random(Setting::of_one);
}

/// So where another member of the cluster writes than the one with the pages.
#[test]
fn nobody_is_told_of_more_while_what_another_member_wrote_is_in_doubt() {
    doubts_at_random(Setting::of_two);
}

/// So where that one has the sockets of the tabs too.
#[test]
fn nobody_is_told_of_more_by_a_member_that_has_the_lists_and_not_the_sockets() {
    doubts_at_random(Setting::of_two_with_the_sockets_elsewhere);
}

fn doubts_at_random(open: impl Fn() -> Setting) {
    let (mut told, mut waited, mut given_back) = (0, 0, 0);
    for run in 0..12 {
        let setting = open();
        let (facade, writer) = (&*setting.facade, &*setting.writer);
        let watches = facade.watches();
        limited(watches, r#"max-user-percent="100" max-turn-asks="2""#);
        let mut rng = Rng(977 + run);
        for id in &THINGS[..4] {
            let (owner, label) = (rng.of(&OWNERS), rng.of(&LABELS));
            let pairs = [("thingId", text(id)), ("ownerId", text(owner)), ("label", text(label))];
            create(facade, THING, &pairs);
        }
        if !setting.is_one() {
            // the other member knows what all these pages go by
            for _ in 0..30 {
                make_page(&setting, &mut rng, "ann");
                setting.settle();
            }
        }
        for round in 0..25 {
            setting.talk();
            // what is left of the round before is of rows that a page read now shows already: it would be told for nothing
            while watches.asks_wait() {
                watches.answer_asks(facade);
            }
            drop(setting.turn_at(now()));
            drop(told_to_watches(facade));
            let pages: Vec<Page> = OWNERS.iter().map(|user| make_page(&setting, &mut rng, user)).collect();
            setting.talk();
            let mut heard = BTreeSet::new();
            let mut steps: Vec<Step> = Vec::new();
            for _ in 0..6 {
                let before = state(facade);
                let mut wrote = Wrote::default();
                let tx = writer.transactions_for(TASK).unwrap();
                let done = tx.run(TransactionAttribute::ForceNew, None, || {
                    write(writer, &mut rng, &mut Vec::new(), &mut wrote)
                });
                done.unwrap();
                let after = state(facade);
                setting.talk();
                steps.push(Step { wrote, before, after });
                for _ in 0..rng.below(3) {
                    if rng.below(2) == 0 {
                        // by its key alone: it may be of any find
                        let mut nobodys = writer.make_value(THING).unwrap();
                        nobodys.set("thingId", text("T99"));
                        create(writer, THING, &[("thingId", text("T99")), ("ownerId", text("nobody"))]);
                        nobodys.delete(writer).unwrap();
                        setting.talk();
                    }
                    if rng.below(2) == 0 {
                        watches.answer_asks(facade);
                    }
                }
                let news = setting.turn_at(now());
                waited += usize::from(news.is_empty());
                let of = |page: &&Page| {
                    news.iter()
                        .any(|news| *news.user == *page.user && news.scopes[0].changed)
                };
                let watched = told_to_watches(facade);
                for page in &pages {
                    // a tab is told once, a watch of each
                    let is_first = of(&page) && heard.insert(page.user);
                    if !is_first && !watched.contains(page.user) {
                        continue;
                    }
                    told += 1;
                    if could_hear(page, &steps) {
                        continue;
                    }
                    assert!(
                        was_given_back(page, &steps),
                        "run {run}, round {round}: {} ({:?}) was told after {:?}",
                        page.user,
                        page.kind,
                        steps.iter().map(|step| &step.wrote).collect::<Vec<_>>()
                    );
                    given_back += 1;
                }
            }
        }
    }
    assert!(
        told > 300 && waited > 300,
        "{told} told and {waited} turns without news are too few to say anything"
    );
    assert!(given_back < 5, "{given_back} times by a right that was given back");
}
