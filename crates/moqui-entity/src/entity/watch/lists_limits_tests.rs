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
//! What the lists of one user may cost the writes, the pages and the memory of the others.

use std::time::{Duration, Instant};

use moqui_db::sql::Condition;
use moqui_lib::object::Value;
use moqui_lib::sync::{lock, read as read_lock};

use super::super::super::read::{self, Listed};
use super::super::super::settings::LEAST_LIST_BYTES;
use super::super::super::LeftOut;
use super::super::{create, limited, live, part, session, tab, text, THING};
use super::{filtered, find, nobody, open, open_tasks, page, read_page, show, task, through_thing, told, TASK};
use crate::entity::EntityFacade;
use crate::transaction::TransactionAttribute;

/// How long `body` takes.
fn time(body: impl FnOnce()) -> Duration {
    let start = Instant::now();
    body();
    start.elapsed()
}

/// Tabs of `user`, each with the lists that `lists` reads for its number.
fn tabs(facade: &EntityFacade, user: &'static str, count: u64, lists: impl Fn(u64)) {
    let watches = facade.watches();
    for at in 0..count {
        let key = tab(user, &format!("t{at}"));
        let seen = read_page(facade, user, || lists(at));
        assert!(watches.register(part(&key, "main", 1), seen));
        watches.show(key, session("s2"), 1_000 + at, live(&[("main", 1)], 1));
    }
}

/// Texts that a search by trying each place takes seconds for in a release build, for one row, and hours for those here. The
/// times are for a debug build beside other work.
#[test]
fn what_someone_looks_for_slows_no_write() {
    let facade = open();
    limited(facade.watches(), r#"max-user-percent="100""#);
    let worst = "a".repeat(1_000);
    page(&facade, "ann", || {
        for at in 0..60 {
            let label = || "label".into();
            let own = match at % 3 {
                0 => Condition::Contains(label(), text(&format!("{worst}b{at}"))),
                1 => Condition::Like(label(), text(&format!("%{}%{worst}b{at}", "a%".repeat(400)))),
                _ => Condition::Like(label(), text(&format!("%{}b{at}%", "a_".repeat(500)))),
            };
            filtered(&facade, TASK, Some(Condition::ignore_case(own)), None);
        }
    });
    assert_eq!(facade.watches().stats().lists, 60);
    let long = text(&"a".repeat(4_000));
    let took = time(|| create(&facade, TASK, &[("taskId", text("K1")), ("label", long.clone())]));
    assert!(took < Duration::from_secs(1), "{took:?}");
    // and very many rows of it
    let tx = facade.transactions_for(TASK).unwrap();
    let mut wrote = Duration::ZERO;
    let took = time(|| {
        tx.run(TransactionAttribute::ForceNew, None, || {
            wrote = time(|| {
                for at in 0..300 {
                    let pairs = [("taskId", text(&format!("M{at}"))), ("label", long.clone())];
                    create(&facade, TASK, &pairs);
                }
            });
            Ok(())
        })
        .unwrap();
    });
    assert!(
        took - wrote < Duration::from_secs(5),
        "the commit took {:?}",
        took - wrote
    );
}

/// A page that is made while a commit judges its rows waits for nobody, nor does the commit for it.
#[test]
fn no_list_is_judged_under_a_lock() {
    let facade = open();
    let lists = &facade.watches().lists;
    page(&facade, "ann", || open_tasks(&facade));
    let number = facade.watches().number(TASK);
    let of = lists.of(number).unwrap();
    // as a commit has them now
    page(&facade, "bob", || filtered(&facade, TASK, None, None));
    assert_eq!(
        (of.facets().count(), lists.of(number).unwrap().facets().count()),
        (1, 2)
    );
}

/// A condition that is long costs memory, time to make it ready and a long question: it is not watched, and one that is not
/// so long is counted as what it is.
#[test]
fn a_long_condition_is_counted_or_not_watched() {
    let facade = open();
    let watches = facade.watches();
    let ids = |count: usize| {
        let ids = (0..count).map(|at| text(&format!("{count}-{at:08}")));
        Some(Condition::is_in("thingId", ids.collect()))
    };
    let held = |count: usize| {
        let before = watches.stats();
        page(&facade, "ann", || filtered(&facade, TASK, ids(count), None));
        let after = watches.stats();
        let more = after.bytes.saturating_sub(before.bytes);
        watches.clear_user("ann");
        (after.lists, after.of_lists.left_out - before.of_lists.left_out, more)
    };
    let (lists, left_out, short) = held(10);
    assert_eq!((lists, left_out), (1, 0));
    let (lists, left_out, long) = held(1_000);
    assert_eq!((lists, left_out), (1, 0));
    assert!(long > short + 60_000, "{short} and {long} bytes");
    let (lists, left_out, _) = held(50_000);
    assert_eq!((lists, left_out), (0, 1));

    // one long text is compared with each row that is written
    let search = |length: usize| {
        let own = Condition::Contains("label".into(), text(&"a".repeat(length)));
        page(&facade, "ann", || filtered(&facade, TASK, Some(own), None));
        watches.stats().lists
    };
    assert_eq!((search(4_000), search(5_000)), (1, 0));
    assert_eq!(left_out_by(&facade), [("length", 2)]);
}

/// How many lists were left out, by the names of the limits.
fn left_out_by(facade: &EntityFacade) -> Vec<(&'static str, u64)> {
    let counts = facade.watches().stats().of_lists.left_out_by;
    let named = LeftOut::ALL.iter().map(|why| why.name()).zip(counts);
    named.filter(|(_, count)| *count > 0).collect()
}

/// Those who open all the lists they may leave the others room: of one entity each has a part of them too.
#[test]
fn a_few_users_do_not_take_the_lists_of_an_entity() {
    let facade = open();
    let watches = facade.watches();
    limited(watches, r#"max-entity-lists="50" max-user-percent="10""#);
    let search = |label: &str| {
        let own = Condition::Contains("label".into(), text(label));
        filtered(&facade, TASK, Some(own), None);
    };
    for user in ["eve", "mallory", "oscar", "trudy", "victor"] {
        tabs(&facade, user, 2, |at| {
            (0..10).for_each(|list| search(&format!("{user}{at}{list}")))
        });
    }
    assert_eq!(
        watches.stats().lists,
        5 * 5 + 1,
        "and one for all of the others together"
    );
    page(&facade, "ann", || (0..5).for_each(|list| search(&format!("ann{list}"))));
    let stats = watches.stats();
    assert_eq!((stats.lists, stats.of_lists.narrowed), (31, 1), "hers are judged whole");
    // whoever has one that is held already takes no room, and what someone lets go is theirs again
    watches.clear_user("eve");
    page(&facade, "bob", || (0..5).for_each(|list| search(&format!("ann{list}"))));
    assert_eq!(watches.stats().lists, 26);
    tabs(&facade, "eve", 1, |_| {
        (0..5).for_each(|list| search(&format!("new{list}")))
    });
    assert_eq!(watches.stats().lists, 31);
}

/// A row waits once for the database, and a commit does not look through those that wait.
#[test]
fn rows_that_wait_are_kept_once() {
    let facade = open();
    let watches = facade.watches();
    limited(watches, r#"max-user-percent="100""#);
    let lists = 15;
    page(&facade, "ann", || {
        for at in 0..lists {
            let own = Condition::not_equals("label", text(&format!("{at}")));
            filtered(&facade, TASK, Some(own), Some(through_thing(&facade, "O2")));
        }
    });
    let tx = facade.transactions_for(TASK).unwrap();
    let commit = |from: &str, rows: usize| {
        let mut wrote = Duration::ZERO;
        let took = time(|| {
            let write = || {
                (0..rows).for_each(|at| task(&facade, &format!("{from}-{at}"), "Open"));
                Ok(())
            };
            tx.run(TransactionAttribute::ForceNew, None, || {
                let mut done = Ok(());
                wrote = time(|| done = write());
                done
            })
            .unwrap();
        });
        took.saturating_sub(wrote)
    };
    let silent = || watches.stats().of_lists.silent;
    // the best of some, as another program may take the processor
    let few = |from: &str| (0..5).map(|at| commit(&format!("{from}{at}"), 20)).min().unwrap();
    let first = few("A");
    commit("B", 900);
    assert_eq!(silent(), 0);
    commit("C", 100);
    assert_eq!(silent(), lists * 100, "there is room for 1,000");
    let full = few("D");
    assert_eq!(silent(), lists * 200);
    assert!(full < first * 6, "{first:?}, and with 1,000 waiting {full:?}");

    // the same rows again are no more
    let one = |id: &str| super::change_task(&facade, id, "label", text("another"));
    one("B-5");
    assert_eq!(silent(), lists * 200);
    one("C-5");
    assert_eq!(silent(), lists * 201, "it had no room before");
}

/// The lists of all users share one memory, and each has a part of it.
#[test]
fn one_user_does_not_take_the_room_of_all() {
    let facade = open();
    let watches = facade.watches();
    limited(watches, r#"max-user-percent="10" max-entity-lists="100000""#);
    let ids = |user: u64, list: u64| {
        let ids = (0..500).map(|at| text(&format!("{user}-{list}-{at}")));
        filtered(&facade, TASK, Some(Condition::is_in("thingId", ids.collect())), None);
    };
    tabs(&facade, "mallory", 6, |at| (0..60).for_each(|list| ids(at, list)));
    let stats = watches.stats();
    let of_mallory = watches.lists.bytes();
    assert!(
        stats.of_lists.left_out > 0 && of_mallory <= LEAST_LIST_BYTES / 10,
        "{stats:?}"
    );
    page(&facade, "ann", || open_tasks(&facade));
    task(&facade, "K1", "Open");
    assert_eq!(told(&facade), ["ann"]);
    // it is given back
    watches.clear_user("mallory");
    watches.clear_user("ann");
    assert_eq!((watches.lists.len(), watches.lists.bytes()), (0, 0));
}

/// A list that many pages of a user have takes its room once: of what the filters of all their pages read there is one.
#[test]
fn a_list_of_many_pages_counts_once_for_its_user() {
    let facade = open();
    let watches = facade.watches();
    limited(watches, r#"max-user-percent="10" max-entity-lists="100000""#);
    let ids = |from: usize| {
        let ids = (from..from + 500).map(|at| text(&format!("T{at:08}")));
        filtered(&facade, TASK, Some(Condition::is_in("thingId", ids.collect())), None);
    };
    tabs(&facade, "ann", 40, |_| ids(0));
    let (stats, of_one) = (watches.stats(), watches.lists.bytes());
    assert_eq!((stats.lists, stats.of_lists.left_out), (1, 0));
    assert!(of_one * 40 > LEAST_LIST_BYTES / 10, "{of_one} bytes");
    // and it is given back once, with the last of them
    let of_user = || watches.lists.bytes_of_user("ann");
    assert_eq!(of_user(), of_one);
    page(&facade, "ann", || ids(1_000));
    let both = of_user();
    assert!(both > of_one);
    page(&facade, "ann", || ());
    assert_eq!(of_user(), of_one);
    watches.clear_user("ann");
    assert_eq!((of_user(), watches.lists.bytes()), (0, 0));
}

/// The filter of a user may name all that they may see. Their lists have the same one, which is held once.
#[test]
fn the_filter_of_many_lists_is_held_once() {
    let facade = open();
    let watches = facade.watches();
    limited(watches, r#"max-user-percent="10""#);
    let filter = |of: &str| {
        let ids = (0..500).map(|at| text(&format!("{of}{at:08}")));
        Some(Condition::is_in("thingId", ids.collect()))
    };
    let lists = |of: &str, count: usize| {
        for at in 0..count {
            filtered(
                &facade,
                TASK,
                Some(Condition::equals("label", text(&format!("L{at}")))),
                filter(of),
            );
        }
    };
    page(&facade, "ann", || lists("ann", 1));
    let one = watches.lists.bytes();
    page(&facade, "ann", || lists("ann", 40));
    let forty = watches.lists.bytes();
    assert!(one > 40_000 && forty < one * 4, "{one} and {forty} bytes");
    assert_eq!(watches.stats().of_lists.left_out, 0);
    // its ids in another order are the same filter
    let turned = |of: &str| match filter(of) {
        Some(Condition::In(field, ids)) => Some(Condition::In(field, ids.into_iter().rev().collect())),
        other => other,
    };
    let seen = read_page(&facade, "ann", || {
        filtered(
            &facade,
            TASK,
            Some(Condition::equals("label", text("L0"))),
            turned("ann"),
        );
    });
    assert_eq!(
        (seen.lists.len(), watches.stats().lists, watches.lists.bytes()),
        (1, 40, forty)
    );
    drop(seen);
    // another user's is another one, whom no row of the first is told of
    page(&facade, "bob", || lists("bob", 40));
    assert_eq!((watches.stats().lists, watches.lists.bytes_of_user("ann")), (80, forty));
    let pairs = [
        ("taskId", text("K1")),
        ("thingId", text("ann00000007")),
        ("label", text("L3")),
    ];
    create(&facade, TASK, &pairs);
    assert_eq!(told(&facade), ["ann"]);
    // it goes with the last list that has it
    page(&facade, "ann", || lists("ann", 1));
    assert_eq!(watches.lists.bytes_of_user("ann"), one);
    watches.clear_user("ann");
    watches.clear_user("bob");
    assert_eq!((watches.lists.bytes(), watches.lists.bytes_of_user("ann")), (0, 0));
}

/// The questions of one who has very many lists do not keep those of another waiting: users take turns.
#[test]
fn many_questions_of_one_user_do_not_hold_up_another() {
    let facade = open();
    let watches = facade.watches();
    limited(watches, r#"max-user-percent="100""#);
    for (id, owner) in [("T1", "O1"), ("T2", "O2")] {
        create(&facade, THING, &[("thingId", text(id)), ("ownerId", text(owner))]);
    }
    tabs(&facade, "mallory", 10, |at| {
        for list in 0..50 {
            let own = Condition::not_equals("label", text(&format!("{at}-{list}")));
            filtered(&facade, TASK, Some(own), Some(through_thing(&facade, "O2")));
        }
    });
    page(&facade, "ann", || {
        let own = Condition::equals("statusId", text("Open"));
        filtered(&facade, TASK, Some(own), Some(through_thing(&facade, "O1")));
    });
    task(&facade, "K1", "Open");
    watches.answer_asks(&facade);
    assert_eq!(told(&facade), ["ann"], "in the first turn");
    let settings = watches.settings();
    let most = settings.max_turn_asks as u64;
    assert!(watches.stats().of_lists.asked <= most);
    // of what is left out it is known that it was
    let mut turns = 1;
    while watches.asks_wait() {
        watches.answer_asks(&facade);
        turns += 1;
    }
    let counts = watches.stats().of_lists;
    assert_eq!(counts.asked + counts.silent, 501, "{turns} turns: {counts:?}");
    assert_eq!(counts.silent, 500 - most);
}

/// One who had a list first, and has all the questions they may waiting, does not keep the others who have it from being told.
#[test]
fn a_shared_list_takes_the_turn_of_who_has_the_fewest_waiting() {
    let facade = open();
    let watches = facade.watches();
    limited(watches, r#"max-user-percent="100""#);
    create(&facade, THING, &[("thingId", text("T1")), ("ownerId", text("O1"))]);
    let shared = || filtered(&facade, TASK, None, Some(through_thing(&facade, "O1")));
    tabs(&facade, "mallory", 5, |at| {
        if at == 0 {
            shared();
        }
        for list in 0..50 {
            let own = Condition::not_equals("label", text(&format!("{at}-{list}")));
            filtered(&facade, TASK, Some(own), Some(through_thing(&facade, "O2")));
        }
    });
    for at in 0..5 {
        page(&facade, "ann", shared);
        task(&facade, &format!("K{at}"), "Open");
        watches.answer_asks(&facade);
        assert!(told(&facade).contains(&"ann".to_string()), "of the row {at}");
    }
}

/// Where a turn has no room for all, those who had none begin the next.
#[test]
fn a_turn_begins_with_those_who_had_none_before() {
    let facade = open();
    let watches = facade.watches();
    limited(watches, r#"max-user-percent="100" max-turn-asks="3""#);
    create(&facade, THING, &[("thingId", text("T1")), ("ownerId", text("O1"))]);
    let of = |owner: &str, count: usize| {
        for at in 0..count {
            let own = Condition::not_equals("label", text(&format!("{owner}{at}")));
            filtered(&facade, TASK, Some(own), Some(through_thing(&facade, owner)));
        }
    };
    page(&facade, "bob", || of("O2", 3));
    page(&facade, "cid", || of("O3", 3));
    page(&facade, "dan", || of("O4", 3));
    page(&facade, "ann", || of("O1", 1));
    // in this order they wait
    for user in ["bob", "cid", "dan", "ann"] {
        assert!(watches.lists.len() == 10, "{user}");
    }
    task(&facade, "K1", "Open");
    let mut turns = 0;
    while told(&facade).is_empty() {
        turns += 1;
        assert!(turns <= 2, "she waits for the second turn at most");
        watches.answer_asks(&facade);
    }
}

/// One question that fails is one row that is not told of, and the others go on.
#[test]
fn a_question_that_fails_is_told_to_nobody() {
    let facade = open();
    let watches = facade.watches();
    create(&facade, THING, &[("thingId", text("T1")), ("ownerId", text("O1"))]);
    let through = |status: &str, owner: Value| {
        let own = Condition::equals("statusId", text(status));
        let Condition::Exists(mut exists) = through_thing(&facade, "O1") else {
            panic!("a filter through its thing");
        };
        let field = if owner.is_null() { "noSuchField" } else { "ownerId" };
        exists.condition = Condition::equals(field, owner);
        filtered(&facade, TASK, Some(own), Some(Condition::Exists(exists)));
    };
    page(&facade, "bob", || through("Open", Value::Null));
    page(&facade, "ann", || through("Open", text("O1")));
    task(&facade, "K1", "Open");
    watches.answer_asks(&facade);
    assert_eq!(told(&facade), ["ann"]);
    assert!(!watches.asks_wait());
}

/// A page read from a replica looks through the rows of the last while: not under the lock that every commit takes, and only
/// so far.
#[test]
fn rows_kept_for_a_replica_are_judged_within_a_limit_and_dropped_again() {
    let facade = open();
    let watches = facade.watches();
    let behind = |own: Condition| {
        let listed = Listed {
            name: TASK,
            own: Some(own),
            filter: None,
            order: Vec::new(),
            distinct: None,
            members: None,
            behind: true,
        };
        read::show_list(read::list(&facade, listed));
    };
    page(&facade, "ann", || behind(Condition::equals("statusId", text("Open"))));
    lock(&watches.ring).begin_prints(0);
    let tx = facade.transactions_for(TASK).unwrap();
    for part_of in 0..3 {
        tx.run(TransactionAttribute::ForceNew, None, || {
            (0..1_000).for_each(|at| task(&facade, &format!("K{part_of}-{at}"), "Done"));
            Ok(())
        })
        .unwrap();
    }
    let seen = read_page(&facade, "bob", || {
        (0..60).for_each(|at| behind(Condition::equals("statusId", text(&format!("n{at}")))));
    });
    let mut found = 0;
    let took = time(|| found = watches.lists_behind(&seen).len());
    assert!(took < Duration::from_millis(500), "{took:?}");
    assert!(
        found == 0 || found < 60,
        "past the limit a list with no filter is told: {found}"
    );
    drop(seen);
    assert!(watches.lists.keeps_prints());
    let expire = read_lock(&watches.in_force).limits.expire;
    watches.sweep_at(super::super::super::now() + expire + 16 * 60_000);
    assert!(!watches.lists.keeps_prints());
    let mark = watches.mark();
    assert!(lock(&watches.ring).prints_since(mark, 0).is_none());
}

/// Nothing of all this is there for a list with no user, or when none are to be watched.
#[test]
fn a_row_of_no_list_costs_no_question() {
    let facade = open();
    page(&facade, "ann", || {
        find(&facade, THING).eq("thingId", text("none")).one().unwrap();
    });
    task(&facade, "K1", "Open");
    assert_eq!(told(&facade), nobody());
    assert!(!facade.watches().asks_wait());
    show(&facade, "ann", read_page(&facade, "ann", || ()));
}
