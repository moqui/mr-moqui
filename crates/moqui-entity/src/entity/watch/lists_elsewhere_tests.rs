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
//! Lists of pages on one member of a cluster, and rows that another member writes: two facades over one database, which say to
//! each other what the members do.

use std::sync::Arc;

use moqui_db::sql::Condition;
use moqui_lib::object::Value;
use moqui_lib::sync::lock;
use moqui_vault::keys::Key32;

use super::super::super::share::HASHES;
use super::super::super::tabs::LAST_END;
use super::super::super::written::HASHED_ROWS;
use super::super::super::{now, HashKey, Shared, Silent, Wanted};
use super::super::{create, open_members, text, THING};
use super::grounds::{own_page, thing};
use super::standing::{said_after, stand};
use super::{
    change_task, filtered, find, news_within_a_minute, nobody, open_tasks, page, task, through_thing, told, TASK,
    TASK_THING,
};
use crate::entity::{cache, EntityFacade};
use crate::transaction::TransactionAttribute;

/// The others know what the lists `here` go by, and did so long ago: no page is to look again for that.
pub(super) fn settle(here: &EntityFacade, there: &EntityFacade) {
    talk(here, there);
    lock(&here.watches().lists.said).settle();
}

/// The member with the pages and the one that writes, with the secrets of one cluster.
pub(super) fn members() -> [EntityFacade; 2] {
    let facades: [EntityFacade; 2] = open_members("");
    for facade in &facades {
        let watches = facade.watches();
        assert!(watches.set_hash_key(HashKey::of_secret(b"one cluster")));
        watches.set_seal_key(Key32::from_bytes([7; 32]));
    }
    let [here, there] = [&facades[0], &facades[1]].map(EntityFacade::watches);
    here.among_others(true);
    // for as long as the test runs, as the word of a member with tabs has it
    std::mem::forget(there.take_interest());
    there.share(true);
    facades
}

/// A turn of each: what the lists `here` go by is said, and what was written `there`. Answers the latter.
pub(super) fn talk(here: &EntityFacade, there: &EntityFacade) -> Option<Shared> {
    tell_wants(here, there);
    let shared = there.watches().take_shared(true)?;
    here.watches().receive(here, &shared);
    Some(shared)
}

fn tell_wants(here: &EntityFacade, there: &EntityFacade) {
    if let Some(wants) = here.watches().wants(false) {
        there.watches().wanted_by(there, "here", wants);
    }
}

/// So, with the database asked for what the hashes leave open. Answers who is told.
fn heard(here: &EntityFacade, there: &EntityFacade) -> Vec<String> {
    talk(here, there);
    here.watches().answer_asks(here);
    told(here)
}

fn silent(facade: &EntityFacade, why: Silent) -> u64 {
    facade.watches().stats().of_lists.silent_by[why as usize]
}

fn asked(facade: &EntityFacade) -> u64 {
    facade.watches().stats().of_lists.asked
}

/// `body` in a transaction: what it reads is sure.
fn in_one(facade: &EntityFacade, body: impl Fn()) {
    let tx = facade.transactions_for(TASK).unwrap();
    let body = || {
        body();
        Ok(())
    };
    tx.run(TransactionAttribute::ForceNew, None, body).unwrap();
}

fn delete_task(facade: &EntityFacade, id: &str) {
    let task = find(facade, TASK).eq("taskId", text(id)).one().unwrap().unwrap();
    task.delete(facade).unwrap();
}

#[test]
fn a_row_of_another_member_is_judged_as_one_of_this() {
    let [here, there] = members();
    let again = || {
        page(&here, "ann", || {
            filtered(&here, TASK, Some(Condition::equals("statusId", text("Open"))), None);
        });
        talk(&here, &there);
    };
    again();
    task(&there, "K1", "Done");
    assert_eq!(heard(&here, &there), nobody(), "made, and not of the list");
    task(&there, "K2", "Open");
    assert_eq!(heard(&here, &there), ["ann"], "made in the list");
    again();
    change_task(&there, "K1", "statusId", text("Held"));
    assert_eq!(heard(&here, &there), nobody(), "changed outside of it");
    change_task(&there, "K1", "statusId", text("Open"));
    assert_eq!(heard(&here, &there), ["ann"], "changed into it");
    again();
    change_task(&there, "K1", "label", text("two"));
    assert_eq!(heard(&here, &there), ["ann"], "changed in its order");
    again();
    change_task(&there, "K1", "amount", Value::I64(3));
    assert_eq!(heard(&here, &there), nobody(), "changed in what it does not go by");
    change_task(&there, "K1", "statusId", text("Done"));
    assert_eq!(heard(&here, &there), ["ann"], "changed out of it");
    again();
    delete_task(&there, "K1");
    assert_eq!(heard(&here, &there), nobody(), "deleted outside of it");
    delete_task(&there, "K2");
    assert_eq!(heard(&here, &there), ["ann"], "deleted from it");
    again();
    in_one(&there, || {
        task(&there, "K3", "Open");
        delete_task(&there, "K3");
    });
    assert_eq!(heard(&here, &there), nobody(), "nobody ever saw it");
    assert_eq!(asked(&here), 0);

    // written twice by values that were read before, of which the last are the oldest
    task(&there, "K4", "Done");
    let read = || find(&there, TASK).eq("taskId", text("K4")).one().unwrap().unwrap();
    let old = read();
    change_task(&there, "K4", "statusId", text("Open"));
    let new = read();
    heard(&here, &there);
    again();
    in_one(&there, || {
        for (mut row, name, value) in [
            (new.clone(), "label", text("three")),
            (old.clone(), "amount", Value::I64(4)),
        ] {
            row.set(name, value);
            row.update(&there).unwrap();
        }
    });
    assert_eq!(heard(&here, &there), ["ann"], "it is in the list all the time");
}

/// Where a filter goes by equalities of the row's own fields the hashes say who may see it, and its key stays where it is.
#[test]
fn hashes_alone_say_who_may_see_a_row() {
    let [here, there] = members();
    let own = Condition::is_in("thingId", vec![text("T1"), text("T9")]);
    page(&here, "ann", || filtered(&here, TASK, None, Some(own)));
    let not_one = Condition::not_equals("thingId", text("T1"));
    page(&here, "bob", || filtered(&here, TASK, None, Some(not_one)));
    talk(&here, &there);
    task(&there, "K1", "Open");
    let shared = talk(&here, &there).unwrap();
    assert_eq!(told(&here), ["ann"]);
    let rows = &shared.changes[0].rows;
    assert_eq!((rows.len(), &*rows[0].entity, rows[0].rows.len()), (1, TASK, 1));
    assert_eq!(rows[0].rows[0].key, None);
    assert_eq!(asked(&here), 0);
    let said = format!("{shared:?}");
    for value in ["K1", "T1", "Open", "\"one\""] {
        assert!(!said.contains(value), "{value} in {said}");
    }
    // moved from the one to the other: both had it or have it
    page(&here, "ann", || {
        filtered(&here, TASK, None, Some(Condition::equals("thingId", text("T1"))));
    });
    talk(&here, &there);
    in_one(&there, || change_task(&there, "K1", "thingId", text("T2")));
    assert_eq!(heard(&here, &there), ["ann", "bob"]);
    assert_eq!((asked(&here), here.watches().stats().of_lists.silent), (0, 0));
}

/// Where only the database can say it this member's is asked, by the key that came sealed.
#[test]
fn the_database_is_asked_for_a_row_of_another_member() {
    let [here, there] = members();
    thing(&there, "T1", "ann");
    let pages = || {
        for user in ["ann", "bob"] {
            page(&here, user, || {
                filtered(&here, TASK, None, Some(through_thing(&here, user)))
            });
        }
        talk(&here, &there);
    };
    pages();
    task(&there, "K1", "Open");
    let shared = talk(&here, &there).unwrap();
    assert!(told(&here).is_empty(), "nobody is told on a guess");
    here.watches().answer_asks(&here);
    assert_eq!((told(&here), asked(&here)), (vec!["ann".to_string()], 2));
    let row = &shared.changes[0].rows[0].rows[0];
    let sealed = row.key.as_ref().expect("it is asked for");
    assert!(!sealed.windows(2).any(|part| part == b"K1"));
    assert!(!format!("{shared:?}").contains("K1"));

    // of a row that is gone it cannot be asked for
    pages();
    delete_task(&there, "K1");
    let shared = talk(&here, &there).unwrap();
    assert_eq!(shared.changes[0].rows[0].rows[0].key, None);
    assert_eq!(heard(&here, &there), nobody());
    assert_eq!((silent(&here, Silent::Before), asked(&here)), (2, 2));
    assert_eq!(silent(&here, Silent::Elsewhere), 0);
}

/// Over a way that may store what is sent no key goes, and of an entity whose key is a secret none does at all.
#[test]
fn without_its_key_a_row_is_told_to_nobody_and_counted() {
    let [here, there] = members();
    thing(&there, "T1", "ann");
    page(&here, "ann", || {
        filtered(&here, TASK, None, Some(through_thing(&here, "ann")))
    });
    page(&here, "cid", || filtered(&here, TASK, None, None));
    tell_wants(&here, &there);
    drop(there.watches().take_shared(true));
    task(&there, "K1", "Open");
    let shared = there.watches().take_shared(false).unwrap();
    assert_eq!(shared.changes[0].rows[0].rows[0].key, None);
    here.watches().receive(&here, &shared);
    assert!(!here.watches().asks_wait());
    assert_eq!(told(&here), ["cid"], "with no filter there is nothing to ask");
    assert_eq!(silent(&here, Silent::Elsewhere), 1);

    // one that was sealed by another secret opens nothing
    page(&here, "ann", || {
        filtered(&here, TASK, None, Some(through_thing(&here, "ann")))
    });
    task(&there, "K2", "Open");
    let mut shared = there.watches().take_shared(true).unwrap();
    shared.changes[0].rows[0].rows[0].key.as_mut().unwrap()[20] ^= 1;
    here.watches().receive(&here, &shared);
    here.watches().answer_asks(&here);
    assert_eq!(told(&here), nobody());
    assert_eq!(silent(&here, Silent::Elsewhere), 2);

    let may_send = |entity: &str| {
        cache::watch_plan(&there, entity)
            .unwrap()
            .map(|plan| plan.may_send_keys)
    };
    assert_eq!(may_send(TASK), Some(true));
    for (entity, key) in [
        ("moqui.test.WatchToken", "accessToken"),
        ("moqui.test.WatchClosed", "closedId"),
    ] {
        assert_eq!(may_send(entity), Some(false), "{entity}");
        let own = Condition::like("ownerId", text("a%"));
        page(&here, "ann", || filtered(&here, entity, None, Some(own)));
        talk(&here, &there);
        create(&there, entity, &[(key, text("X1")), ("ownerId", text("ann"))]);
        let shared = there.watches().take_shared(true).unwrap();
        assert_eq!((shared.changes[0].rows[0].rows.len(), &shared.salt), (1, &None));
        assert_eq!(shared.changes[0].rows[0].rows[0].key, None);
    }
}

/// A find that a filter was made of is asked again when a row that another member wrote may be of it, and for no other.
#[test]
fn only_what_the_hashes_meet_is_in_doubt() {
    let [here, there] = members();
    thing(&there, "T1", "ann");
    talk(&here, &there);
    own_page(&here, "ann");
    talk(&here, &there);
    let before = asked(&here);
    thing(&there, "T5", "bob");
    talk(&here, &there);
    assert!(!here.watches().asks_wait(), "a thing of somebody else");
    task(&there, "K1", "Open");
    assert_eq!((heard(&here, &there), asked(&here)), (vec!["ann".to_string()], before));
    own_page(&here, "ann");
    thing(&there, "T6", "ann");
    talk(&here, &there);
    assert!(here.watches().asks_wait());
    here.watches().answer_asks(&here);
    assert_eq!(asked(&here), before + 1);
    task(&there, "K2", "Open");
    assert_eq!(heard(&here, &there), nobody(), "their things are others now");
    let news = here.watches().take_news_after(LAST_END + 1);
    assert!(news.len() == 1 && news[0].scopes[0].lapsed, "{news:?}");
}

/// Of very many rows, and of those of a member that does not say more, it is known that the entity changed.
#[test]
fn of_rows_that_are_not_known_only_lists_with_no_filter_are_told() {
    let [here, there] = members();
    let filter = || Condition::equals("thingId", text("T1"));
    let pages = || {
        page(&here, "ann", || filtered(&here, TASK, None, Some(filter())));
        page(&here, "cid", || filtered(&here, TASK, Some(filter()), None));
        talk(&here, &there);
    };
    let write = |count: usize, from: &str| {
        in_one(&there, || {
            (0..count).for_each(|at| task(&there, &format!("{from}{at}"), "Open"));
        });
    };
    page(&here, "cid", || filtered(&here, TASK, Some(filter()), None));
    talk(&here, &there);
    write(HASHED_ROWS + 1, "Z");
    let all_are_told = (vec!["cid".to_string()], 0);
    assert_eq!((heard(&here, &there), silent(&here, Silent::Rows)), all_are_told);
    pages();
    write(HASHED_ROWS, "A");
    assert_eq!(heard(&here, &there), ["ann", "cid"]);
    pages();
    write(HASHED_ROWS + 1, "B");
    let shared = talk(&here, &there).unwrap();
    assert_eq!((told(&here), silent(&here, Silent::Rows)), (vec!["cid".to_string()], 1));
    assert!(shared.changes[0].rows.is_empty() && shared.changes[0].unknown.as_deref() == Some(&[Arc::from(TASK)]));

    // so of what is past the hashes of one turn
    pages();
    write(1, "D");
    if let Some(waiting) = lock(&there.watches().outgoing).as_mut() {
        waiting.hashes = HASHES;
    }
    write(1, "E");
    let shared = talk(&here, &there).unwrap();
    assert_eq!(
        (told(&here), silent(&here, Silent::Rows)),
        (vec!["ann".to_string(), "cid".to_string()], 2)
    );
    assert_eq!(
        shared
            .changes
            .iter()
            .flat_map(|one| &one.rows)
            .map(|of| of.rows.len())
            .sum::<usize>(),
        1
    );

    pages();
    write(1, "C");
    let mut shared = there.watches().take_shared(true).unwrap();
    shared.changes[0].rows.clear();
    shared.changes[0].unknown = None;
    here.watches().receive(&here, &shared);
    assert_eq!((told(&here), silent(&here, Silent::Rows)), (vec!["cid".to_string()], 3));
}

/// Until the others know what a filter goes by, a row of theirs may come without it. The page looks again when they do, written or
/// not, and only the first that goes by it.
#[test]
fn a_page_whose_filter_is_new_to_the_others_looks_again() {
    let [here, there] = members();
    page(&here, "cid", || open_tasks(&here));
    let by_thing = |user: &'static str, thing: &str| {
        page(&here, user, || {
            filtered(&here, TASK, None, Some(Condition::equals("thingId", text(thing))))
        });
    };
    by_thing("ann", "T1");
    tell_wants(&here, &there);
    let soon = now() + 7_001;
    assert!(
        here.watches().take_news_at(now() + 1_900).is_empty(),
        "the others are still to hear it"
    );
    let news = here.watches().take_news_at(soon);
    assert_eq!(news.len(), 1, "{news:?}");
    assert!(&*news[0].user == "ann" && news[0].scopes[0].lapsed && !news[0].scopes[0].changed);

    lock(&here.watches().lists.said).settle();
    by_thing("ann", "T1");
    by_thing("bob", "T2");
    assert_eq!(news_within_a_minute(&here), Vec::new(), "they know the field");
    assert_eq!(here.watches().wants(false), None, "nothing is new");
    page(&here, "bob", || {
        filtered(&here, TASK, None, Some(through_thing(&here, "bob")))
    });
    let wants = here.watches().wants(false).expect("hashes do not say it");
    assert!(wants.iter().any(|one| &*one.entity == TASK && one.asks), "{wants:?}");
    assert_eq!(news_within_a_minute(&here).len(), 1);

    // where there is nobody else nothing is said, and no page looks again
    here.watches().among_others(false);
    page(&here, "dan", || {
        filtered(&here, TASK, None, Some(Condition::equals("label", text("two"))))
    });
    assert_eq!(
        (here.watches().wants(true), news_within_a_minute(&here)),
        (None, Vec::new())
    );
}

/// The names of fields are said for as long as a list goes by them and for an hour more, and what is sent goes by all members.
#[test]
fn a_member_sends_what_the_others_said_and_no_more() {
    let [here, there] = members();
    page(&here, "ann", || open_tasks(&here));
    let wants = here.watches().wants(false).unwrap();
    let of = |entity: &str, wants: &[Wanted]| {
        let one = wants.iter().find(|one| &*one.entity == entity).cloned();
        one.map(|one| one.fields.iter().map(|name| name.to_string()).collect::<Vec<_>>())
    };
    assert_eq!(of(TASK, &wants), Some(vec!["statusId".to_string()]));
    let watches = there.watches();
    let hashed = || {
        task(&there, &format!("K{}", now()), "Open");
        std::thread::sleep(std::time::Duration::from_millis(2));
        let shared = watches.take_shared(true).unwrap();
        let rows = shared.changes[0].rows.first();
        rows.map(|rows| rows.fields.iter().map(|name| name.to_string()).collect::<Vec<_>>())
    };
    assert_eq!(hashed(), None);
    watches.wanted_by(&there, "here", wants);
    assert_eq!(hashed(), Some(vec!["statusId".to_string()]));
    let other = |fields: &[&str]| Wanted {
        entity: Arc::from(TASK),
        fields: fields.iter().map(|name| Arc::from(*name)).collect(),
        ..Default::default()
    };
    // a field that is not there is no matter, nor an entity
    let nowhere = Wanted {
        entity: Arc::from("moqui.test.Nowhere"),
        ..other(&["a"])
    };
    watches.wanted_by(&there, "third", vec![other(&["label", "nothing"]), nowhere]);
    let mut both = hashed().unwrap();
    both.sort();
    assert_eq!(both, ["label", "statusId"]);
    watches.nobody_at("here");
    assert_eq!(hashed(), Some(vec!["label".to_string()]));
    watches.nobody_at("third");
    assert_eq!(hashed(), None);

    // here the page is gone, and the field is still said for a while
    here.watches().clear_tab(&super::super::tab("ann", "ann"));
    let lists = &here.watches().lists;
    let after = |millis: u64| lists.wants(now() + millis, true).unwrap().len();
    assert_eq!((after(0), after(59 * 60_000), after(61 * 60_000)), (1, 1, 0));
}

/// Every member has the watches that stand, and tells them of its own writes: one that hears of another's says nothing to them.
#[test]
fn a_watch_that_stands_is_told_by_the_member_that_wrote() {
    let [here, there] = members();
    thing(&there, "T1", "ann");
    stand(&here, "w1", "ann", || open_tasks(&here));
    stand(&here, "w2", "ann", || {
        filtered(&here, TASK, None, Some(through_thing(&here, "ann")))
    });
    let _tab = here.watches().take_interest();
    talk(&here, &there);
    task(&there, "K1", "Open");
    talk(&here, &there);
    let asks = asked(&here);
    here.watches().answer_asks(&here);
    assert_eq!((said_after(&here, 0), asked(&here)), (Vec::new(), asks));
    task(&here, "K2", "Open");
    here.watches().answer_asks(&here);
    assert_eq!(said_after(&here, 0).len(), 2);
}

/// A member that may be missing in a view, whose own rows say who may see the row it is joined to: all is said that is said of
/// what this member writes.
#[test]
fn an_optional_member_of_a_view_is_judged_from_afar() {
    let mut said = Vec::new();
    for is_here in [true, false] {
        let [here, other] = members();
        let there = if is_here { &here } else { &other };
        create(there, THING, &[("thingId", text("T1")), ("ownerId", text("ann"))]);
        task(there, "K1", "Open");
        let page_of = |user: &'static str| {
            let own = Condition::OfMember("THG".to_string(), Box::new(Condition::equals("ownerId", text(user))));
            page(&here, user, || {
                filtered(&here, TASK_THING, Some(Condition::is_null("ownerId")), Some(own));
            });
        };
        let mut told = Vec::new();
        for owner in ["cid", "bob", "ann"] {
            page_of("ann");
            page_of("bob");
            talk(&here, &other);
            in_one(there, || {
                let mut row = find(there, THING).eq("thingId", text("T1")).one().unwrap().unwrap();
                row.set("ownerId", text(owner));
                row.update(there).unwrap();
            });
            told.push(heard(&here, &other));
        }
        said.push(told);
    }
    assert_eq!(said[0], said[1]);
    // a thing that its owner alone may see is missing to the others
    assert_eq!(said[0], [vec!["ann"], vec!["bob"], vec!["ann", "bob"]]);
}
