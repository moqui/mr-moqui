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
//! What a page was read by: the rights of its user and what the map of their entity filter read. When that is another one now
//! the page is told only that it is to be read again.

use std::sync::Arc;
use std::time::Duration;

use moqui_db::sql::Condition;
use moqui_lib::object::Value;

use super::super::super::read;
use super::super::super::tabs::{Tabs, LAST_END};
use super::super::super::{grounds, now, LeftOut, Live, Record, Shared, SharedChange, TabNews};
use super::super::{create, limited, live, part, relabel, session, tab, text, THING};
use super::{
    change_task, ended, filtered, find, news_within_a_minute, nobody, open, page, read_page, show, task, through_thing,
    told, TASK,
};
use crate::entity::{EntityFacade, EntityFind};
use crate::transaction::TransactionAttribute;

/// A list of the tasks of T1, by a filter whose map reads what `map` does.
pub(super) fn by_map(facade: &EntityFacade, map: impl FnOnce()) {
    by_map_of(facade, "T1", map);
}

/// So of the tasks of `thing`.
pub(super) fn by_map_of(facade: &EntityFacade, thing: &str, map: impl FnOnce()) {
    grounds::begin_filter();
    {
        // as the server's filters are made: what they read is not the page's
        let _paused = read::pause();
        let making = grounds::begin().unwrap();
        map();
        drop(making.end());
    }
    filtered(facade, TASK, None, Some(Condition::equals("thingId", text(thing))));
}

/// The things of `owner`, as a map finds which projects someone is on.
pub(super) fn things_of(facade: &EntityFacade, owner: &str) -> EntityFind {
    let find = find(facade, THING).eq("ownerId", text(owner));
    find.use_cache(false).select_field("thingId")
}

/// The page of `user`, who sees the tasks of the things they own.
pub(super) fn own_page(facade: &EntityFacade, user: &'static str) {
    page(facade, user, || {
        by_map(facade, || drop(things_of(facade, user).list().unwrap()))
    });
}

pub(super) fn thing(facade: &EntityFacade, id: &str, owner: &str) {
    create(facade, THING, &[("thingId", text(id)), ("ownerId", text(owner))]);
}

fn delete_thing(facade: &EntityFacade, id: &str) {
    let thing = find(facade, THING).eq("thingId", text(id)).one().unwrap().unwrap();
    thing.delete(facade).unwrap();
}

fn is_lapsed(news: &TabNews) -> bool {
    news.scopes
        .iter()
        .all(|scope| scope.lapsed && !scope.changed && !scope.own)
}

#[test]
fn a_page_ends_when_its_filter_would_be_another_one() {
    let facade = open();
    let watches = facade.watches();
    thing(&facade, "T1", "ann");
    own_page(&facade, "ann");
    task(&facade, "K1", "Open");
    assert_eq!(told(&facade), ["ann"]);

    // what the find is not of asks nothing
    own_page(&facade, "ann");
    let asked = watches.stats().of_lists.asked;
    thing(&facade, "T2", "bob");
    relabel(&facade, "T1", "a name that no filter reads");
    assert!(!watches.asks_wait());

    // the right is taken away, and what follows is told of no more
    delete_thing(&facade, "T1");
    task(&facade, "K2", "Open");
    assert_eq!(told(&facade), nobody(), "it is not known yet");
    watches.answer_asks(&facade);
    let news = news_within_a_minute(&facade);
    assert!(news.len() == 1 && is_lapsed(&news[0]), "{news:?}");
    task(&facade, "K3", "Open");
    watches.answer_asks(&facade);
    assert!(news_within_a_minute(&facade).is_empty());
    let counts = watches.stats().of_lists;
    assert_eq!((counts.asked - asked, counts.ended), (1, 1));
}

/// A find can gain a row as well: the user may see more now, which the page does not have.
#[test]
fn a_filter_that_would_find_more_ends_the_page_too() {
    let facade = open();
    let watches = facade.watches();
    own_page(&facade, "ann");
    own_page(&facade, "bob");
    let tx = facade.transactions_for(THING).unwrap();
    // in one transaction with a row of the list
    tx.run(TransactionAttribute::ForceNew, None, || {
        task(&facade, "K1", "Open");
        thing(&facade, "T1", "ann");
        Ok(())
    })
    .unwrap();
    assert_eq!(told(&facade), ["bob"], "whose filter is the one it was");
    watches.answer_asks(&facade);
    assert_eq!(ended(&facade), ["ann"]);
}

/// A write that may have changed the filter and did not ends nothing: what was to be told meanwhile is told then.
#[test]
fn the_same_answer_ends_nothing() {
    let facade = open();
    let watches = facade.watches();
    thing(&facade, "T1", "ann");
    own_page(&facade, "ann");
    let mut unread = facade.make_value(THING).unwrap();
    unread.set("thingId", text("T1"));
    unread.set("ownerId", text("ann"));
    unread.update(&facade).unwrap();
    task(&facade, "K1", "Open");
    assert_eq!(told(&facade), nobody());
    assert!(watches.asks_wait());
    watches.answer_asks(&facade);
    assert_eq!(told(&facade), ["ann"]);
    assert_eq!(watches.stats().of_lists.ended, 0);
}

/// One list that two users have by the same filter: the rights of one of them move, or what their map read is gone, and the
/// other is told as before. Also when that is between the write and the question to the database, or in the same transaction.
#[test]
fn a_list_of_two_users_goes_by_the_rights_of_each() {
    let said = |facade: &EntityFacade| {
        let watches = facade.watches();
        let mut news = watches.take_news();
        for _ in 0..3 {
            watches.answer_asks(facade);
            news.extend(watches.take_news());
        }
        news.extend(watches.take_news_after(LAST_END + 1));
        let of = |news: &TabNews| (news.user.to_string(), news.scopes[0].changed, news.scopes[0].lapsed);
        let mut said: Vec<_> = news.iter().map(of).collect();
        said.sort_unstable();
        said
    };
    let expected = [("ann".to_string(), true, false), ("bob".to_string(), false, true)];
    let bob = [Arc::from("bob")];

    let facade = open();
    for (user, ids) in [("ann", ["T1", "T2"]), ("bob", ["T2", "T1"])] {
        let filter = Condition::is_in("thingId", ids.map(text).to_vec());
        page(&facade, user, || filtered(&facade, TASK, None, Some(filter)));
    }
    assert_eq!(facade.watches().stats().lists, 1);
    facade.watches().rights_moved(Some(&bob));
    task(&facade, "K1", "Open");
    assert_eq!(said(&facade), expected);

    let facade = open();
    thing(&facade, "T1", "O1");
    for user in ["ann", "bob"] {
        page(&facade, user, || {
            filtered(&facade, TASK, None, Some(through_thing(&facade, "O1")))
        });
    }
    task(&facade, "K1", "Open");
    assert!(facade.watches().asks_wait());
    facade.watches().rights_moved(Some(&bob));
    assert_eq!(said(&facade), expected);

    let facade = open();
    for user in ["ann", "bob"] {
        thing(&facade, &format!("T-{user}"), user);
    }
    own_page(&facade, "ann");
    own_page(&facade, "bob");
    let tx = facade.transactions_for(TASK).unwrap();
    let done = tx.run(TransactionAttribute::ForceNew, None, || {
        find(&facade, THING).eq("thingId", text("T-bob")).delete_all()?;
        task(&facade, "K1", "Open");
        Ok(())
    });
    done.unwrap();
    assert_eq!(said(&facade), expected);
}

/// Each user's filter is made of finds of their own: however many users there are, a write is judged by those of its value, and
/// no page is without its lists for the number of the others. Where a row may be of all of them there is a limit.
#[test]
fn finds_of_many_users_are_no_limit_of_an_entity() {
    let facade = open();
    let watches = facade.watches();
    limited(watches, r#"max-entity-lists="20""#);
    let page_of = |at: usize, map: &dyn Fn(&str)| {
        let user: &'static str = format!("u{at}").leak();
        let seen = read_page(&facade, user, || by_map(&facade, || map(user)));
        let lists = seen.lists.len();
        show(&facade, user, seen);
        lists
    };
    let own = |user: &str| drop(things_of(&facade, user).list().unwrap());
    assert_eq!((0..100).map(|at| page_of(at, &own)).sum::<usize>(), 100);
    let asked = watches.stats().of_lists.asked;
    thing(&facade, "T7", "u7");
    watches.answer_asks(&facade);
    assert_eq!(watches.stats().of_lists.asked, asked + 1, "of one user alone");
    assert_eq!(ended(&facade), ["u7"]);

    // of those with no equality any row may be of all
    let any = |user: &str| {
        let find = find(&facade, THING).condition(Condition::not_equals("ownerId", text(user)));
        drop(find.use_cache(false).list().unwrap());
    };
    assert_eq!((100..130).map(|at| page_of(at, &any)).sum::<usize>(), 20);
    let left_out = watches.stats().of_lists;
    assert_eq!(
        (left_out.left_out, left_out.left_out_by[LeftOut::EntityLists as usize]),
        (10, 10)
    );
}

/// So for what else a page is told: that a record it shows was changed.
#[test]
fn records_shown_are_told_of_by_the_same_rule() {
    let facade = open();
    let watches = facade.watches();
    thing(&facade, "T1", "ann");
    task(&facade, "K1", "Open");
    let shown = |user: &'static str| {
        page(&facade, user, || {
            by_map(&facade, || drop(things_of(&facade, user).list().unwrap()));
            find(&facade, TASK).eq("taskId", text("K1")).one().unwrap();
        });
    };
    shown("ann");
    delete_thing(&facade, "T1");
    change_task(&facade, "K1", "amount", Value::I64(1));
    assert_eq!(told(&facade), nobody());
    watches.answer_asks(&facade);
    assert_eq!(ended(&facade), ["ann"]);

    // rights that moved are known at once
    shown("ann");
    shown("bob");
    let users = [Arc::from("ann")];
    watches.rights_moved(Some(&users));
    change_task(&facade, "K1", "amount", Value::I64(2));
    let mut news = news_within_a_minute(&facade);
    // she was told so a moment ago
    news.extend(watches.take_news_after(2 * LAST_END));
    let of = |user: &str| news.iter().find(|news| &*news.user == user).unwrap();
    assert!(is_lapsed(of("ann")) && of("bob").scopes[0].changed, "{news:?}");
}

/// The rights a page is read by are those there were as its request began, before anything of its user was read.
#[test]
fn rights_that_move_while_a_page_is_made_end_it() {
    let facade = open();
    let watches = facade.watches();
    let _request = read::begin_request(&facade);
    // the user's groups are read here, and then they change
    watches.rights_moved(Some(&[Arc::from("ann")]));
    page(&facade, "ann", || filtered(&facade, TASK, None, None));
    task(&facade, "K1", "Open");
    assert_eq!(ended(&facade), ["ann"]);
}

/// A map that reads in a way that is not followed: its lists are not watched by their conditions, its records are.
#[test]
fn a_list_whose_filter_is_not_followed_is_not_watched() {
    let facade = open();
    let watches = facade.watches();
    thing(&facade, "T1", "ann");
    let reads: [(&str, &dyn Fn()); 5] = [
        ("an iterator", &|| drop(things_of(&facade, "ann").iterator().unwrap())),
        ("SQL", &|| {
            let tx = facade.transactions_for(THING).unwrap();
            tx.run(TransactionAttribute::UseOrBegin, None, || {
                tx.with_connection(|_| Ok(()))
            })
            .unwrap();
        }),
        ("very many finds", &|| {
            for at in 0..70 {
                things_of(&facade, &format!("n{at}")).list().unwrap();
            }
        }),
        ("a map within it", &|| {
            let making = grounds::begin().unwrap();
            drop(things_of(&facade, "ann").iterator().unwrap());
            drop(making.end());
        }),
        ("a map that failed", &|| drop(grounds::begin().unwrap())),
    ];
    for (what, read) in reads {
        let left_out = watches.stats().of_lists.left_out;
        let seen = read_page(&facade, "ann", || by_map(&facade, read));
        assert!(seen.lists.is_empty(), "{what}");
        assert_eq!(watches.stats().of_lists.left_out, left_out + 1, "{what}");
    }
    let followed: [(&str, &dyn Fn()); 3] = [
        ("a count", &|| assert_eq!(things_of(&facade, "ann").count().unwrap(), 1)),
        ("one", &|| drop(things_of(&facade, "ann").one().unwrap())),
        ("nothing", &|| ()),
    ];
    for (what, read) in followed {
        let seen = read_page(&facade, "ann", || by_map(&facade, read));
        assert_eq!(seen.lists.len(), 1, "{what}");
    }
}

/// A find from the entity cache is followed as one from the database.
#[test]
fn what_a_map_has_from_a_cache_is_followed() {
    let facade = open();
    let watches = facade.watches();
    thing(&facade, "T1", "ann");
    let cached = || {
        find(&facade, THING)
            .eq("ownerId", text("ann"))
            .use_cache(true)
            .list()
            .unwrap()
    };
    for _ in 0..2 {
        page(&facade, "ann", || by_map(&facade, || drop(cached())));
        assert_eq!(watches.stats().of_lists.left_out, 0);
    }
    delete_thing(&facade, "T1");
    watches.answer_asks(&facade);
    assert_eq!(ended(&facade), ["ann"]);
}

/// A count of rows, and one with a limit, ends the page when it is another one.
#[test]
fn a_count_that_changes_ends_the_page() {
    let facade = open();
    let watches = facade.watches();
    page(&facade, "ann", || {
        by_map(&facade, || assert_eq!(things_of(&facade, "ann").count().unwrap(), 0));
    });
    thing(&facade, "T1", "bob");
    assert!(!watches.asks_wait());
    thing(&facade, "T2", "ann");
    watches.answer_asks(&facade);
    assert_eq!(ended(&facade), ["ann"]);
}

/// A tab is told for its filters once a minute at most, however often they change.
#[test]
fn a_page_is_ended_for_its_filter_once_a_minute() {
    let facade = open();
    let watches = facade.watches();
    own_page(&facade, "ann");
    let began = now();
    let change = |id: &str| {
        thing(&facade, id, "ann");
        watches.answer_asks(&facade);
    };
    let ends = |after: u64| {
        watches
            .take_news_at(began + after)
            .iter()
            .filter(|news| is_lapsed(news))
            .count()
    };
    change("T1");
    // at some moment of the next minute
    assert_eq!(ends(0) + ends(61_000), 1);
    own_page(&facade, "ann");
    change("T2");
    assert_eq!(ends(62_000), 0);
    task(&facade, "K1", "Open");
    assert!(
        watches.take_news_at(began + 90_000).is_empty(),
        "nor is it told anything else"
    );
    assert_eq!(ends(120_000), 0);
    assert_eq!(ends(123_000), 1);

    // it hears nothing else from the moment its rights moved
    own_page(&facade, "ann");
    watches.rights_moved(Some(&[Arc::from("ann")]));
    task(&facade, "K2", "Open");
    assert!(watches.take_news_at(began + 124_000).is_empty());
    assert_eq!(ends(185_000), 1);
}

/// When a page is told to be read again says nothing of when its filter became another one, also where it is the only one: that
/// may have been a record that its user may not know of.
#[test]
fn the_moment_a_page_ends_is_any_of_a_minute() {
    let facade = open();
    let watches = facade.watches();
    let began = now();
    for at in 0..40 {
        let user: &'static str = format!("u{at}").leak();
        own_page(&facade, user);
        // one alone each time
        thing(&facade, &format!("T{at}"), user);
        watches.answer_asks(&facade);
        drop(watches.take_news());
    }
    let ends = |tabs: &mut Tabs| tabs.sets.iter().filter_map(|(_, held)| held.ends).collect::<Vec<u64>>();
    let waits: Vec<u64> = watches.with_tabs(ends).iter().map(|at| (at - began) / 20_000).collect();
    for third in 0..3 {
        let count = waits.iter().filter(|wait| **wait == third).count();
        assert!((3..=27).contains(&count), "of 40 in the third {third}: {waits:?}");
    }
}

/// One that comes into doubt with each write is asked for once in a while, unless there is something to tell.
#[test]
fn a_find_in_doubt_all_the_time_is_asked_for_now_and_then() {
    let facade = open();
    let watches = facade.watches();
    thing(&facade, "T1", "ann");
    own_page(&facade, "ann");
    let asked = || watches.stats().of_lists.asked;
    let write = || {
        // what the owner was is not read, so it may be another one now
        let mut unread = facade.make_value(THING).unwrap();
        unread.set("thingId", text("T1"));
        unread.set("ownerId", text("ann"));
        unread.update(&facade).unwrap();
        watches.answer_asks(&facade);
    };
    (0..10).for_each(|_| write());
    assert_eq!(asked(), 1);
    task(&facade, "K1", "Open");
    assert_eq!(told(&facade), nobody());
    watches.answer_asks(&facade);
    assert_eq!((told(&facade), asked()), (vec!["ann".to_string()], 2));
}

/// A write that does not say what the row was, as a delete by its key alone, may be of the finds of all users. The writer puts
/// each in doubt without a look at the others, however many there are, and who waited longest is asked for first.
#[test]
fn a_write_that_may_be_of_all_finds_is_not_slow_by_their_number() {
    let facade = open();
    let watches = facade.watches();
    limited(watches, r#"max-records="4000000""#);
    // 40 finds in each page
    let pages = |from: usize, to: usize| -> Vec<read::Seen> {
        let page = |at: usize| {
            let user: &'static str = format!("u{at}").leak();
            let finds = || (0..40).for_each(|one| drop(things_of(&facade, &format!("{user}-{one}")).list().unwrap()));
            read_page(&facade, user, || by_map(&facade, finds))
        };
        (from..to).map(page).collect()
    };
    let took = || {
        let once = |at: usize| {
            let mut unread = facade.make_value(THING).unwrap();
            unread.set("thingId", text(&format!("T{at}")));
            let began = std::time::Instant::now();
            unread.delete(&facade).unwrap();
            began.elapsed()
        };
        for at in 0..5 {
            thing(&facade, &format!("T{at}"), "nobody");
        }
        (0..5).map(once).min().unwrap()
    };
    let some = pages(0, 25);
    assert_eq!(watches.stats().lists, 25 * 40 + 1);
    let few = took();
    let more = pages(25, 100);
    assert_eq!(watches.stats().lists, 100 * 40 + 1);
    // on a busy machine one of them may be slow for another cause
    let many = (0..4).map(|_| took()).min().unwrap();
    assert!(many < few * 8, "{few:?} with 1,000 finds, and {many:?} with 4,000");
    drop((some, more));
}

/// A change of everybody's rights does not have all pages read again in one moment.
#[test]
fn many_pages_end_one_after_the_other() {
    const TABS: u64 = 600;
    let facade = open();
    let watches = facade.watches();
    for at in 0..TABS {
        let key = tab(&format!("u{at}"), "one");
        let seen = watches.seen_now(vec![(at, watches.number(THING))], Vec::new());
        assert!(watches.register(part(&key, "main", 1), seen));
        let shown: Live = live(&[("main", 1)], 1);
        watches.show(key, session("s1"), 1_000 + at, shown);
    }
    watches.rights_moved(None);
    let began = now();
    let mut counts = Vec::new();
    for second in 0..=61 {
        let news = watches.take_news_at(began + second * 1_000);
        assert!(news.iter().all(is_lapsed));
        counts.push(news.len());
    }
    assert_eq!(counts.iter().sum::<usize>(), 600);
    assert!(counts.iter().all(|count| *count <= 60), "{counts:?}");
    // told to no one meanwhile
    watches.publish(&[(Record::Key(1), Arc::default())], watches.number(THING));
    assert!(watches.take_news().is_empty());
}

/// Another member of the cluster, of an earlier version, says of which entity it wrote rows, not which: then the database is asked, at once when
/// something waits for it, and else in a while for all that came till then.
#[test]
fn a_write_elsewhere_asks_for_what_filters_were_made_of() {
    let facade = open();
    let watches = facade.watches();
    thing(&facade, "T1", "ann");
    own_page(&facade, "ann");
    let asked = || watches.stats().of_lists.asked;
    let before = asked();
    let elsewhere = |entity: &str| {
        let change = SharedChange {
            keys: vec![7],
            written: vec![entity.into()],
            ..SharedChange::default()
        };
        let shared = Shared {
            changes: vec![change],
            ..Shared::default()
        };
        watches.receive(&facade, &shared);
    };
    elsewhere(TASK);
    elsewhere(THING);
    elsewhere(THING);
    assert!(!watches.asks_wait(), "it can wait");
    task(&facade, "K1", "Open");
    assert_eq!(told(&facade), nobody());
    assert!(watches.asks_wait());
    watches.answer_asks(&facade);
    assert_eq!((told(&facade), asked()), (vec!["ann".to_string()], before + 1));

    // what is committed here is said so
    watches.share(true);
    thing(&facade, "T5", "bob");
    let shared = watches.take_shared(true).unwrap();
    assert_eq!(shared.changes[0].written, [Arc::from(THING)]);
}

/// A map that goes by the time: its answer counts for a minute, and then it is asked for as soon as something is to be told.
#[test]
fn a_filter_by_the_time_is_asked_for_again() {
    let facade = open();
    let watches = facade.watches();
    let begun = || Condition::less_equal("fromDate", Value::Timestamp(jiff::Timestamp::now()));
    let soon = jiff::Timestamp::now() + jiff::SignedDuration::from_millis(300);
    let pairs = [("taskId", text("K0")), ("fromDate", Value::Timestamp(soon))];
    create(&facade, TASK, &pairs);
    let read = || {
        find(&facade, TASK)
            .condition(begun())
            .select_field("taskId")
            .list()
            .unwrap()
    };
    page(&facade, "ann", || by_map(&facade, || drop(read())));
    std::thread::sleep(Duration::from_millis(310));
    let later = now() + 61_000;
    assert!(watches.take_news_at(later).is_empty());
    assert!(!watches.asks_wait(), "nothing waits for it");
    task(&facade, "K1", "Open");
    assert!(watches.take_news_at(later).is_empty());
    assert!(watches.asks_wait());
    watches.answer_asks(&facade);
    let mut news = watches.take_news_at(later);
    news.extend(watches.take_news_at(later + LAST_END + 1));
    assert!(news.len() == 1 && is_lapsed(&news[0]), "{news:?}");
}

/// A page whose session gave it an old state of what its filter reads, beside one with the state of now.
#[test]
fn pages_with_different_answers_are_told_apart() {
    let ground = grounds::Ground::new(grounds::Again::default(), None, false, 0);
    assert!(ground.first(5));
    assert!(!ground.first(6));
    ground.doubt();
    assert!(ground.is_doubted());
    assert!(
        ground.settled_as(5, 1, (10, 1)),
        "the page that rests on the other one is to be told"
    );
    assert!(!ground.is_doubted() && ground.is(5));
    assert!(!ground.settled_as(5, 1, (20, 2)));
}

/// The state of a page being made is not lost with those that show already.
#[test]
fn what_a_filter_reads_changes_while_its_page_is_made() {
    let facade = open();
    let watches = facade.watches();
    let being_made = read_page(&facade, "ann", || {
        by_map(&facade, || drop(things_of(&facade, "ann").list().unwrap()));
    });
    thing(&facade, "T1", "ann");
    watches.answer_asks(&facade);
    show(&facade, "ann", being_made);
    task(&facade, "K1", "Open");
    assert_eq!(ended(&facade), ["ann"]);
}
