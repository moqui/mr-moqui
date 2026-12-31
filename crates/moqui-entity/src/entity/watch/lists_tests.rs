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
//! Lists watched by their conditions: who is told of a row that comes into a list, leaves it or moves in it, and who is not.

use std::sync::Arc;

use moqui_db::sql::{Condition, Exists};
use moqui_lib::object::Value;

use super::super::read::{self, Listed};
use super::super::tabs::LAST_END;
use super::super::{Record, ScopeNews, TabNews};
use super::{create, limited, live, open, part, session, tab, text, Seen, THING};
use crate::entity::watch::Watches;
use crate::entity::{EntityFacade, EntityFind};
use crate::hooks::viewer::{as_user, without_authz};
use crate::testing;
use crate::transaction::TransactionAttribute;

#[path = "lists_away_tests.rs"]
mod away;
#[path = "lists_clock_tests.rs"]
mod clock;
#[path = "lists_elsewhere_tests.rs"]
mod elsewhere;
#[path = "lists_grounds_tests.rs"]
mod grounds;
#[path = "lists_groups_tests.rs"]
mod groups;
#[path = "lists_limits_tests.rs"]
mod limits;
#[path = "lists_random_tests.rs"]
mod random;
#[path = "lists_rows_tests.rs"]
mod rows;
#[path = "lists_setup_tests.rs"]
mod setup;
#[path = "lists_standing_tests.rs"]
mod standing;
#[path = "lists_times_tests.rs"]
mod times;
#[path = "lists_waits_tests.rs"]
mod waits;

const TASK: &str = "moqui.test.WatchTask";
const TASK_THING: &str = "moqui.test.WatchTaskThing";
/// How many tasks there are of each status.
const TASK_COUNT: &str = "moqui.test.WatchTaskCount";

/// What `user` reads as the page of a tab.
fn read_page(facade: &EntityFacade, user: &'static str, body: impl FnOnce()) -> Seen {
    as_user(user, || {
        let reader = read::start_page(facade).unwrap();
        body();
        reader.finish()
    })
}

/// A tab of `user` with a socket, which shows what `seen` has.
fn show(facade: &EntityFacade, user: &str, seen: Seen) {
    let key = tab(user, user);
    let socket = user.bytes().fold(1, |socket, byte| socket * 31 + u64::from(byte));
    assert!(facade.watches().register(part(&key, "main", 1), seen));
    facade
        .watches()
        .show(key, session("s1"), socket, live(&[("main", 1)], 1));
}

/// The page of `user` is made anew and shows the lists that `body` reads.
fn page(facade: &EntityFacade, user: &'static str, body: impl FnOnce()) {
    let seen = read_page(facade, user, body);
    show(facade, user, seen);
}

/// The users who are told something, in order.
fn told(facade: &EntityFacade) -> Vec<String> {
    let news = facade.watches().take_news();
    let mut users: Vec<String> = news
        .iter()
        .filter(|news| news.scopes.iter().any(|scope| scope.changed))
        .map(|news| news.user.to_string())
        .collect();
    users.sort();
    users
}

/// What is told now, and what in the minute in which pages are told to be read again.
fn news_within_a_minute(facade: &EntityFacade) -> Vec<TabNews> {
    let watches = facade.watches();
    let mut news = watches.take_news();
    news.extend(watches.take_news_after(LAST_END + 1));
    news
}

/// The users who are told to read their page again, and nothing else of it.
fn ended(facade: &EntityFacade) -> Vec<String> {
    let news = news_within_a_minute(facade);
    let mut users: Vec<String> = news
        .iter()
        .filter(|news| {
            let alone = |scope: &&ScopeNews| scope.lapsed && !scope.changed && !scope.own && scope.focus.is_empty();
            news.scopes.iter().find(alone).is_some()
        })
        .map(|news| news.user.to_string())
        .collect();
    users.sort();
    users
}

fn nobody() -> Vec<String> {
    Vec::new()
}

fn find(facade: &EntityFacade, entity: &str) -> EntityFind {
    facade.find(entity).unwrap()
}

/// The open tasks in the order of their labels.
fn open_tasks(facade: &EntityFacade) {
    let open = find(facade, TASK).eq("statusId", text("Open"));
    open.order_by("label", false).list().unwrap();
}

fn task(facade: &EntityFacade, id: &str, status: &str) {
    let pairs = [
        ("taskId", text(id)),
        ("statusId", text(status)),
        ("label", text("one")),
        ("thingId", text("T1")),
    ];
    create(facade, TASK, &pairs);
}

/// Change a task as a service does: read, set and written.
fn change_task(facade: &EntityFacade, id: &str, field: &str, value: Value) {
    let mut task = find(facade, TASK).eq("taskId", text(id)).one().unwrap().unwrap();
    task.set(field, value);
    task.update(facade).unwrap();
}

/// The list of the tasks that meet `own`, as a find of a user with the entity filter `filter` makes it.
fn filtered(facade: &EntityFacade, name: &str, own: Option<Condition>, filter: Option<Condition>) {
    let listed = Listed {
        name,
        own,
        filter,
        order: vec!["label"],
        distinct: None,
        members: None,
        behind: false,
    };
    read::show_list(read::list(facade, listed));
}

/// A filter through the thing a task is of: those of `owner`.
fn through_thing(facade: &EntityFacade, owner: &str) -> Condition {
    let keys = vec![("thingId".into(), "thingId".to_string())];
    let of_owner = Condition::equals("ownerId", text(owner));
    Condition::Exists(Box::new(Exists::new(facade.shared_model(), THING, keys, of_owner)))
}

#[test]
fn a_row_that_comes_moves_or_leaves_is_told_and_another_is_not() {
    let facade = open();
    page(&facade, "ann", || open_tasks(&facade));
    task(&facade, "K1", "Done");
    assert_eq!(told(&facade), nobody(), "made, and not of the list");
    task(&facade, "K2", "Open");
    assert_eq!(told(&facade), ["ann"], "made in the list");

    // the page is read again before each, without its rows, which would be known by their keys
    let again = || {
        page(&facade, "ann", || {
            filtered(&facade, TASK, Some(Condition::equals("statusId", text("Open"))), None);
        });
    };
    again();
    change_task(&facade, "K1", "statusId", text("Held"));
    assert_eq!(told(&facade), nobody(), "changed outside of it");
    change_task(&facade, "K1", "statusId", text("Open"));
    assert_eq!(told(&facade), ["ann"], "changed into it");
    again();
    change_task(&facade, "K1", "label", text("two"));
    assert_eq!(told(&facade), ["ann"], "changed in its order");
    again();
    change_task(&facade, "K1", "amount", Value::I64(3));
    assert_eq!(told(&facade), nobody(), "changed in what it does not go by");
    change_task(&facade, "K1", "statusId", text("Done"));
    assert_eq!(told(&facade), ["ann"], "changed out of it");
    again();
    let row = |id: &str| find(&facade, TASK).eq("taskId", text(id)).one().unwrap().unwrap();
    row("K1").delete(&facade).unwrap();
    assert_eq!(told(&facade), nobody(), "deleted outside of it");
    row("K2").delete(&facade).unwrap();
    assert_eq!(told(&facade), ["ann"], "deleted from it");
}

/// A value that was not read says less: what it does not have is perhaps, and the tab looks for itself.
#[test]
fn a_write_that_did_not_read_the_row_is_told_where_it_may_be_of_the_list() {
    let facade = open();
    task(&facade, "K1", "Done");
    let list = |status: &str| {
        let own = Condition::equals("statusId", text(status));
        page(&facade, "ann", || filtered(&facade, TASK, Some(own), None));
    };
    let unread = |pairs: &[(&str, Value)]| {
        let mut value = facade.make_value(TASK).unwrap();
        value.set("taskId", text("K1"));
        for (name, one) in pairs {
            value.set(*name, one.clone());
        }
        value
    };
    list("Open");
    unread(&[("statusId", text("Held"))]).update(&facade).unwrap();
    assert_eq!(told(&facade), ["ann"], "what it was is not known");
    list("Open");
    unread(&[("amount", Value::I64(1))]).update(&facade).unwrap();
    assert_eq!(told(&facade), nobody(), "of no field the list goes by");
    unread(&[]).delete(&facade).unwrap();
    assert_eq!(told(&facade), ["ann"]);
}

#[test]
fn a_transaction_is_told_as_it_ends() {
    let facade = open();
    let watches = facade.watches();
    task(&facade, "K1", "Open");
    let tx = facade.transactions_for(TASK).unwrap();
    let list = || {
        let own = Condition::equals("statusId", text("Open"));
        page(&facade, "ann", || filtered(&facade, TASK, Some(own), None));
    };
    let run = |body: &dyn Fn()| {
        tx.run(TransactionAttribute::ForceNew, None, || {
            body();
            assert!(watches.take_news().is_empty(), "nothing is said before the commit");
            Ok(())
        })
        .unwrap();
        told(&facade)
    };
    list();
    let rolled: Result<(), _> = tx.run(TransactionAttribute::ForceNew, None, || {
        task(&facade, "K2", "Open");
        Err(moqui_lib::error::Error::new("no"))
    });
    rolled.unwrap_err();
    assert_eq!(told(&facade), nobody(), "a rolled back write is no change");

    let passed = run(&|| {
        task(&facade, "K3", "Open");
        change_task(&facade, "K3", "statusId", text("Done"));
        task(&facade, "K4", "Open");
        find(&facade, TASK).eq("taskId", text("K4")).delete_all().unwrap();
    });
    assert_eq!(passed, nobody(), "rows that nobody could have seen in the list");
    let there_and_back = run(&|| {
        change_task(&facade, "K3", "statusId", text("Held"));
        change_task(&facade, "K3", "statusId", text("Open"));
    });
    assert_eq!(there_and_back, ["ann"]);
}

#[test]
fn writes_of_many_rows_are_judged_row_by_row() {
    let facade = open();
    for (id, status) in [("K1", "Open"), ("K2", "Done"), ("K3", "Held")] {
        task(&facade, id, status);
    }
    let list = || {
        let own = Condition::equals("statusId", text("Open"));
        page(&facade, "ann", || filtered(&facade, TASK, Some(own), None));
    };
    let of = |id: &str| find(&facade, TASK).eq("taskId", text(id));
    let set = |name: &str, value: Value| [(name.to_string(), value)];
    list();
    of("K2").update_all(set("label", text("two"))).unwrap();
    of("K2").update_all(set("statusId", text("Held"))).unwrap();
    of("K2").delete_all().unwrap();
    assert_eq!(told(&facade), nobody(), "what the list goes by was read of each");
    of("K1").update_all(set("label", text("two"))).unwrap();
    assert_eq!(told(&facade), ["ann"]);
    list();
    of("K1").delete_all().unwrap();
    assert_eq!(told(&facade), ["ann"]);
}

/// The user's entity filter: a row it hides is told of to nobody, one of which the values do not say it only when the database
/// finds it for them.
#[test]
fn a_row_the_filter_hides_is_never_told_of() {
    let facade = open();
    let watches = facade.watches();
    for (id, owner) in [("T1", "O1"), ("T2", "O2")] {
        create(&facade, THING, &[("thingId", text(id)), ("ownerId", text(owner))]);
    }
    // by a field of the row: the values say it
    let by_status = Condition::is_in("statusId", vec![text("Open")]);
    page(&facade, "ann", || filtered(&facade, TASK, None, Some(by_status)));
    task(&facade, "K1", "Done");
    assert_eq!(told(&facade), nobody());
    task(&facade, "K2", "Open");
    assert_eq!(told(&facade), ["ann"]);

    // by another record: the values do not
    let list = |user: &'static str, owner: &str| {
        let own = Condition::equals("statusId", text("Open"));
        page(&facade, user, || {
            filtered(&facade, TASK, Some(own), Some(through_thing(&facade, owner)));
        });
    };
    list("ann", "O1");
    list("bob", "O2");
    task(&facade, "K3", "Open");
    assert_eq!(told(&facade), nobody(), "never on a guess");
    watches.answer_asks(&facade);
    assert_eq!(told(&facade), ["ann"], "the thing is of O1");
    let counts = watches.stats().of_lists;
    assert_eq!((counts.asked, counts.found, counts.silent), (2, 1, 0));

    // told already: not asked for again
    task(&facade, "K4", "Open");
    watches.answer_asks(&facade);
    assert_eq!(told(&facade), nobody());
    assert_eq!(watches.stats().of_lists.asked, 3, "for bob alone");
    // its own condition says no: not asked for
    list("ann", "O1");
    task(&facade, "K5", "Done");
    watches.answer_asks(&facade);
    assert_eq!((told(&facade), watches.stats().of_lists.asked), (nobody(), 3));
    // nobody can say who could see a row that is gone
    let gone = find(&facade, TASK).eq("taskId", text("K3")).one().unwrap().unwrap();
    gone.delete(&facade).unwrap();
    watches.answer_asks(&facade);
    assert_eq!((told(&facade), watches.stats().of_lists.asked), (nobody(), 3));
    assert_eq!(watches.stats().of_lists.silent, 2);
}

#[test]
fn a_right_taken_away_ends_the_lists_of_its_user() {
    let facade = open();
    let watches = facade.watches();
    let list = |user: &'static str| {
        page(&facade, user, || {
            filtered(&facade, TASK, None, Some(Condition::equals("thingId", text("T1"))));
        });
    };
    let member = |user: &str| {
        let mut row = facade.make_value("moqui.security.UserGroupMember").unwrap();
        row.set("userGroupMemberId", text(&format!("M-{user}")));
        row.set("userGroupId", text("G1"));
        row.set("userId", text(user));
        row.set("fromDate", Value::Timestamp("2026-01-01T00:00:00Z".parse().unwrap()));
        row
    };
    member("ann").create(&facade).unwrap();
    list("ann");
    list("bob");
    let tx = facade.transactions_for(TASK).unwrap();
    // in one transaction with a row of their list too
    tx.run(TransactionAttribute::ForceNew, None, || {
        task(&facade, "K1", "Open");
        member("ann").delete(&facade)?;
        Ok(())
    })
    .unwrap();
    assert_eq!(told(&facade), ["bob"]);
    // read again, it is by the rights of now
    list("ann");
    list("bob");
    task(&facade, "K2", "Open");
    assert_eq!(told(&facade), ["ann", "bob"]);

    // not for one that is asked for either, nor for a page that was being made
    let list = |user: &'static str| {
        page(&facade, user, || {
            filtered(&facade, TASK, None, Some(through_thing(&facade, "O1")))
        });
    };
    create(&facade, THING, &[("thingId", text("T1")), ("ownerId", text("O1"))]);
    list("ann");
    let being_made = read_page(&facade, "bob", || {
        filtered(&facade, TASK, None, Some(through_thing(&facade, "O1")));
    });
    task(&facade, "K3", "Open");
    let changed_filter = || {
        let mut filter = facade.make_value("moqui.security.EntityFilterSet").unwrap();
        filter.set("entityFilterSetId", text("S1"));
        filter.create_or_update(&facade).unwrap();
    };
    changed_filter();
    watches.answer_asks(&facade);
    show(&facade, "bob", being_made);
    task(&facade, "K4", "Open");
    watches.answer_asks(&facade);
    assert_eq!(told(&facade), nobody());

    // of a record that is known by its key alone, as another server tells of one, it may be anyone's
    list("ann");
    list("bob");
    let key = [("userGroupMemberId".into(), text("M-ann"))].into();
    crate::entity::cache::clear_one_cache(&facade, "moqui.security.UserGroupMember", Some(&key)).unwrap();
    task(&facade, "K5", "Open");
    watches.answer_asks(&facade);
    assert_eq!(told(&facade), nobody());

    // the organization someone works in, and no other preference
    let prefer = |key: &str| {
        let mut row = facade.make_value("moqui.security.UserPreference").unwrap();
        row.set("userId", text("ann"));
        row.set("preferenceKey", text(key));
        row.set("preferenceValue", text("O2"));
        row.create_or_update(&facade).unwrap();
    };
    for (key, expected) in [("COLUMNS", vec!["ann"]), ("ACTIVE_ORGANIZATION", vec![])] {
        list("ann");
        prefer(key);
        task(&facade, &format!("K-{key}"), "Open");
        watches.answer_asks(&facade);
        assert_eq!(told(&facade), expected, "{key}");
    }
}

/// A render reads its list while a write is under way: it does not have the row, and is told of it.
#[test]
fn a_list_found_while_a_write_commits_is_told() {
    let facade = open();
    let watches = facade.watches();
    create(&facade, THING, &[("thingId", text("T1")), ("ownerId", text("O1"))]);
    let tx = facade.transactions_for(TASK).unwrap();
    let during = |write: &dyn Fn(), filter: Option<Condition>, show_first: bool| {
        let mut seen = None;
        tx.run(TransactionAttribute::ForceNew, None, || {
            write();
            // another transaction, as another thread's
            tx.run(TransactionAttribute::ForceNew, None, || {
                let own = Condition::equals("statusId", text("Open"));
                let read = read_page(&facade, "ann", || filtered(&facade, TASK, Some(own), filter.clone()));
                if show_first {
                    show(&facade, "ann", read);
                } else {
                    seen = Some(read);
                }
                Ok(())
            })
        })
        .unwrap();
        // the answer to a question too comes before the page is whole
        watches.answer_asks(&facade);
        if let Some(seen) = seen {
            show(&facade, "ann", seen);
        }
        let told = told(&facade);
        watches.clear_user("ann");
        told
    };
    // with nobody there a write is not noted: which rows it wrote is not known when a page comes meanwhile. And with no list
    // that goes by them the values are not kept
    page(&facade, "zed", || {
        filtered(&facade, TASK, Some(Condition::equals("statusId", text("None"))), None);
    });
    for (at, show_first) in [true, false].into_iter().enumerate() {
        let id = |name: &str| format!("{name}{at}");
        assert_eq!(during(&|| task(&facade, &id("A"), "Open"), None, show_first), ["ann"]);
        assert_eq!(during(&|| task(&facade, &id("B"), "Done"), None, show_first), nobody());
        let through = |owner: &str| Some(through_thing(&facade, owner));
        assert_eq!(
            during(&|| task(&facade, &id("C"), "Open"), through("O1"), show_first),
            ["ann"]
        );
        assert_eq!(
            during(&|| task(&facade, &id("D"), "Open"), through("O2"), show_first),
            nobody()
        );
        let moved = || change_task(&facade, &id("A"), "statusId", text("Done"));
        assert_eq!(
            during(&moved, None, show_first),
            ["ann"],
            "it may have been in the list"
        );
        let relabeled = || change_task(&facade, &id("A"), "amount", Value::I64(5));
        assert_eq!(during(&relabeled, None, show_first), nobody());
        // made with a value of the list, and moved on before the commit
        let passed = || {
            task(&facade, &id("E"), "Open");
            change_task(&facade, &id("E"), "statusId", text("Done"));
        };
        assert_eq!(during(&passed, None, show_first), nobody());
    }
}

#[test]
fn equal_lists_are_held_once_and_go_with_their_pages() {
    let facade = open();
    let watches = facade.watches();
    let held = || watches.stats().lists;
    page(&facade, "ann", || open_tasks(&facade));
    page(&facade, "bob", || open_tasks(&facade));
    assert_eq!(held(), 1);
    task(&facade, "K1", "Open");
    assert_eq!(told(&facade), ["ann", "bob"]);
    page(&facade, "bob", || {
        find(&facade, TASK).eq("statusId", text("Done")).list().unwrap();
    });
    assert_eq!(held(), 2);
    watches.clear_tab(&tab("ann", "ann"));
    assert_eq!(held(), 1);
    watches.clear_user("bob");
    assert_eq!(held(), 0);

    // of a page that failed, that no tab took, or that is no page of a tab
    as_user("ann", || {
        let reader = read::start_page(&facade).unwrap();
        open_tasks(&facade);
        assert_eq!(held(), 1);
        drop(reader);
        assert_eq!(held(), 0);
        let reader = read::start(&facade).unwrap();
        open_tasks(&facade);
        assert_eq!(held(), 0);
        drop(reader.finish());
        open_tasks(&facade);
    });
    let seen = read_page(&facade, "ann", || open_tasks(&facade));
    assert!(watches.register(part(&tab("ann", "ann"), "main", 1), seen));
    assert_eq!(held(), 1);
    watches.sweep_at(super::super::now() + 61_000);
    assert_eq!(held(), 0, "a tab that opened no socket in a minute");

    // what is no list, and what the user's own authorization is not of
    let seen = read_page(&facade, "ann", || {
        let open = || find(&facade, TASK).eq("statusId", text("Open"));
        open().one().unwrap();
        open().count().unwrap();
        let _paused = read::pause();
        open().list().unwrap();
    });
    assert_eq!((held(), seen.lists.len()), (0, 0));
}

/// Change a thing as a service does: read and written in one transaction.
fn change_thing(facade: &EntityFacade, id: &str, field: &str, value: Value) {
    let tx = facade.transactions_for(THING).unwrap();
    let done = tx.run(TransactionAttribute::ForceNew, None, || {
        let mut thing = find(facade, THING).eq("thingId", text(id)).one()?.unwrap();
        thing.set(field, value);
        thing.update(facade)
    });
    done.unwrap();
}

/// A distinct find is a list as any other. Its rows do not name their records where the key is not selected: then what they
/// show is what the list goes by too.
#[test]
fn a_distinct_find_is_a_list_and_goes_by_what_it_shows() {
    let facade = open();
    let watches = facade.watches();
    let distinct = |name: &str, fields: &[&str]| {
        page(&facade, "ann", || {
            let find = find(&facade, name).eq("statusId", text("Open")).distinct(true);
            let find = fields.iter().fold(find, |find, field| find.select_field(field));
            find.list().unwrap();
        });
        watches.stats().lists
    };
    task(&facade, "K1", "Open");
    let as_one_more = |fields: &[&str], id: &str| {
        assert_eq!(distinct(TASK, fields), 1, "{fields:?}");
        task(&facade, &format!("{id}-done"), "Done");
        assert_eq!(told(&facade), nobody(), "{fields:?}");
        task(&facade, id, "Open");
        assert_eq!(told(&facade), ["ann"], "{fields:?}");
        assert_eq!(distinct(TASK, fields), 1);
        change_task(&facade, "K1", "thingId", text(id));
        assert_eq!(told(&facade), nobody(), "of no row it shows and no field: {fields:?}");
        change_task(&facade, "K1", "label", text(id));
        assert_eq!(told(&facade), ["ann"], "{fields:?}");
    };
    as_one_more(&["label"], "K2");
    distinct(TASK, &["label", "taskId"]);
    change_task(&facade, "K1", "label", text("three"));
    assert_eq!(told(&facade), ["ann"], "a record that is shown");
    distinct(TASK, &["label", "taskId"]);
    task(&facade, "K4", "Open");
    assert_eq!(told(&facade), ["ann"]);
    let first = |fields: &[&str]| {
        page(&facade, "ann", || {
            let find = find(&facade, TASK).eq("statusId", text("Open")).distinct(true);
            let find = fields.iter().fold(find, |find, field| find.select_field(field));
            find.order_by("taskId", false).limit(1).list().unwrap();
        });
        change_task(&facade, "K4", "label", text(&format!("four of {}", fields.len())));
        told(&facade)
    };
    assert_eq!(
        first(&["taskId", "label"]),
        nobody(),
        "a record further down, known by its key"
    );

    // of a view, what it shows of each member
    grounds::thing(&facade, "T1", "bob");
    assert_eq!(distinct(TASK_THING, &["thingLabel"]), 1);
    change_thing(&facade, "T1", "ownerId", text("cid"));
    assert_eq!(told(&facade), nobody());
    change_thing(&facade, "T1", "label", text("another"));
    assert_eq!(told(&facade), ["ann"]);
}

/// Of a row that the user may not see a distinct find says no more than another.
#[test]
fn a_distinct_find_keeps_to_the_filter() {
    let facade = open();
    let distinct = || {
        page(&facade, "ann", || {
            let listed = Listed {
                name: TASK,
                own: None,
                filter: Some(through_thing(&facade, "ann")),
                order: Vec::new(),
                distinct: Some(vec!["label".to_string()]),
                members: None,
                behind: false,
            };
            read::show_list(read::list(&facade, listed));
        });
    };
    grounds::thing(&facade, "T1", "bob");
    distinct();
    task(&facade, "K1", "Open");
    let asked = || {
        facade.watches().answer_asks(&facade);
        told(&facade)
    };
    assert_eq!(asked(), nobody());
    change_task(&facade, "K1", "label", text("two"));
    assert_eq!(asked(), nobody());
    change_thing(&facade, "T1", "ownerId", text("ann"));
    change_task(&facade, "K1", "label", text("three"));
    assert_eq!(asked(), ["ann"]);
}

#[test]
fn a_list_read_without_the_authorization_of_the_user_is_not_watched_but_counted() {
    let facade = open();
    task(&facade, "K1", "Open");
    let groups = || find(&facade, TASK_COUNT).use_cache(false).list().unwrap();
    without_authz(|| open_tasks(&facade));
    page(&facade, "ann", || {
        without_authz(|| {
            open_tasks(&facade);
            open_tasks(&facade);
            groups();
            find(&facade, TASK).eq("taskId", text("K1")).one().unwrap();
            find(&facade, THING).list().unwrap();
        });
    });
    let watches = facade.watches();
    assert_eq!((watches.stats().lists, watches.stats().of_lists.left_out), (0, 0));
    let counted = watches.lists_without_authz();
    assert_eq!(
        counted,
        [(Arc::from(TASK), 2), (Arc::from(TASK_COUNT), 1), (Arc::from(THING), 1)]
    );
    task(&facade, "K2", "Open");
    assert_eq!(told(&facade), nobody(), "a new row is not told");
    change_task(&facade, "K1", "label", text("two"));
    assert_eq!(told(&facade), ["ann"], "one that it has is");
}

#[test]
fn past_the_limits_a_list_is_left_out_or_told_by_one_equality() {
    let facade = open();
    let watches = facade.watches();
    limited(
        watches,
        r#"max-tab-lists="2" max-entity-lists="2" max-user-percent="100""#,
    );
    let by_label = |label: &str| {
        let own = vec![
            Condition::equals("statusId", text("Open")),
            Condition::Contains("label".into(), text(label)),
        ];
        filtered(&facade, TASK, Some(Condition::And(own)), None);
    };
    page(&facade, "ann", || ["a", "b", "c"].into_iter().for_each(by_label));
    let left_out = || watches.stats().of_lists.left_out;
    assert_eq!((watches.stats().lists, left_out()), (2, 1));
    // what is no list, or is one of the page already, is not left out
    page(&facade, "ann", || {
        ["a", "b", "a"].into_iter().for_each(by_label);
        find(&facade, TASK_COUNT).use_cache(false).one().unwrap();
        find(&facade, TASK).use_cache(false).count().unwrap();
    });
    assert_eq!((watches.stats().lists, left_out()), (2, 1));
    // the entity is full: the status is all that counts for these
    page(&facade, "bob", || ["d", "e"].into_iter().for_each(by_label));
    let stats = watches.stats();
    assert_eq!((stats.lists, stats.of_lists.narrowed), (3, 1), "both in one");
    task(&facade, "K1", "Done");
    assert_eq!(told(&facade), nobody());
    task(&facade, "K2", "Open");
    assert_eq!(told(&facade), ["bob"], "the label is one: no list of the first has it");

    // of all entities as many as the memory for watches has room for once more
    let full = watches.lists.bytes() / 48 + 1;
    limited(watches, &format!(r#"max-records="{full}" max-user-percent="100""#));
    let left_out = watches.stats().of_lists.left_out;
    page(&facade, "cid", || by_label("f"));
    let stats = watches.stats();
    assert_eq!((stats.lists, stats.of_lists.left_out), (3, left_out + 1));

    limited(watches, r#"max-tab-lists="0""#);
    let seen = read_page(&facade, "ann", || by_label("a"));
    assert!(seen.lists.is_empty());

    // the questions of one turn, and of one tab
    limited(watches, r#"max-turn-asks="1" max-tab-asks="1""#);
    create(&facade, THING, &[("thingId", text("T1")), ("ownerId", text("O1"))]);
    let through = |status: &str| {
        let own = Condition::equals("statusId", text(status));
        filtered(&facade, TASK, Some(own), Some(through_thing(&facade, "O1")));
    };
    page(&facade, "ann", || through("Held"));
    page(&facade, "bob", || through("Late"));
    task(&facade, "K3", "Held");
    task(&facade, "K4", "Late");
    for turn in 1..=2 {
        watches.answer_asks(&facade);
        let counts = watches.stats().of_lists;
        assert_eq!((told(&facade).len(), counts.asked, counts.silent), (1, turn, 0));
    }
    assert!(!watches.asks_wait());
}

/// Which rows of an entity changed is not known: a list with a filter is not told, as its user could learn from it that
/// there are rows they may not see.
#[test]
fn too_many_rows_are_told_to_the_lists_with_no_filter() {
    let facade = open();
    let watches = facade.watches();
    page(&facade, "ann", || filtered(&facade, TASK, None, None));
    page(&facade, "bob", || {
        filtered(&facade, TASK, None, Some(Condition::equals("thingId", text("T1"))));
    });
    let being_made = read_page(&facade, "cid", || filtered(&facade, TASK, None, None));
    let number = watches.number(TASK);
    watches.publish(&[(Record::AnyOf(number), Arc::default())], number);
    show(&facade, "cid", being_made);
    assert_eq!(told(&facade), ["ann", "cid"]);
}

#[test]
fn a_view_is_judged_by_the_member_that_is_written() {
    let facade = open();
    let watches = facade.watches();
    let things = |owner: &str| {
        Condition::And(vec![
            Condition::equals("statusId", text("Open")),
            Condition::equals("ownerId", text(owner)),
        ])
    };
    create(&facade, THING, &[("thingId", text("T1")), ("ownerId", text("O1"))]);
    let list = |own: Condition, filter: Option<Condition>| {
        let listed = Listed {
            name: TASK_THING,
            own: Some(own),
            filter,
            order: vec!["taskId"],
            distinct: None,
            members: None,
            behind: false,
        };
        page(&facade, "ann", || read::show_list(read::list(&facade, listed)));
    };
    list(things("O1"), None);
    task(&facade, "K1", "Done");
    assert_eq!(told(&facade), nobody(), "the term of the task says no");
    task(&facade, "K2", "Open");
    assert_eq!(told(&facade), ["ann"], "that of its thing is perhaps");
    list(things("O1"), None);
    create(&facade, THING, &[("thingId", text("T2")), ("ownerId", text("O2"))]);
    assert_eq!(told(&facade), nobody());
    super::relabel(&facade, "T1", "two");
    assert_eq!(told(&facade), nobody(), "a field the list does not go by");
    create(&facade, THING, &[("thingId", text("T3")), ("ownerId", text("O1"))]);
    assert_eq!(told(&facade), ["ann"]);

    // a filter of the member: of its own rows the values say it, of a task the database
    let of_thing = |owner: &str| Condition::OfMember("THG".into(), Box::new(Condition::equals("ownerId", text(owner))));
    list(Condition::equals("ownerId", text("O1")), Some(of_thing("O2")));
    create(&facade, THING, &[("thingId", text("T4")), ("ownerId", text("O1"))]);
    watches.answer_asks(&facade);
    assert_eq!(told(&facade), nobody(), "hidden");
    let by_task =
        |status: &str| Condition::OfMember("TSK".into(), Box::new(Condition::equals("statusId", text(status))));
    list(Condition::is_not_null("taskId"), Some(by_task("Open")));
    task(&facade, "K3", "Done");
    assert_eq!(told(&facade), nobody(), "hidden");
    task(&facade, "K4", "Open");
    assert_eq!(told(&facade), ["ann"]);
    assert_eq!(watches.stats().of_lists.asked, 0);
}

/// A date filter goes by the time of the find: the list as it is read again has a row that began since.
#[test]
fn a_list_of_what_holds_now_is_told_of_a_row_that_begins() {
    let facade = open();
    let watches = facade.watches();
    let now = || Value::Timestamp(jiff::Timestamp::now());
    let current = || {
        let own = Condition::less_equal("fromDate", now());
        page(&facade, "ann", || filtered(&facade, TASK, Some(own), None));
    };
    current();
    std::thread::sleep(std::time::Duration::from_millis(5));
    page(&facade, "bob", || {
        filtered(&facade, TASK, Some(Condition::less_equal("fromDate", now())), None);
    });
    assert_eq!(watches.stats().lists, 1, "another now is the same list");
    create(&facade, TASK, &[("taskId", text("K1")), ("fromDate", now())]);
    assert_eq!(told(&facade), ["ann", "bob"]);
    current();
    let next_year = Value::Timestamp(jiff::Timestamp::now() + jiff::SignedDuration::from_hours(24 * 365));
    create(&facade, TASK, &[("taskId", text("K2")), ("fromDate", next_year)]);
    assert_eq!(told(&facade), nobody());
}

/// The rows of a replica are those of a while ago: what was committed just before is told too, by the hashes the ring has.
#[test]
fn a_list_read_from_a_replica_is_told_of_what_that_may_not_have() {
    let facade = open();
    let watches = facade.watches();
    let behind = |status: &str, filter: Option<Condition>| {
        let listed = Listed {
            name: TASK,
            own: Some(Condition::equals("statusId", text(status))),
            filter,
            order: Vec::new(),
            distinct: None,
            members: None,
            behind: true,
        };
        page(&facade, "ann", || read::show_list(read::list(&facade, listed)));
    };
    behind("Open", None);
    assert_eq!(
        told(&facade),
        ["ann"],
        "what was written before is not known the first time"
    );
    // from here on it is, once that is longer ago than a replica may be behind
    super::super::lock(&watches.ring).begin_prints(0);
    task(&facade, "K1", "Done");
    told(&facade);
    behind("Open", None);
    assert_eq!(told(&facade), nobody());
    behind("Done", None);
    assert_eq!(told(&facade), ["ann"]);
    behind("Done", Some(through_thing(&facade, "O1")));
    assert_eq!(
        told(&facade),
        nobody(),
        "the hashes do not say whether the user may see it"
    );
    // nor of a field that no list went by when it was written, and of one that is among them they do
    let of_thing = |id: &str| Some(Condition::equals("thingId", text(id)));
    behind("Done", of_thing("T1"));
    assert_eq!(told(&facade), nobody());
    task(&facade, "K2", "Done");
    assert_eq!(told(&facade), ["ann"], "by its values");
    behind("Done", of_thing("T2"));
    assert_eq!(told(&facade), nobody());
    behind("Done", of_thing("T1"));
    assert_eq!(told(&facade), ["ann"]);
}

/// What the tab wrote itself is told as its own, and does not keep it from hearing of the next.
#[test]
fn what_a_document_save_or_the_tab_itself_changed_ends_nothing() {
    let facade = open();
    let watches = facade.watches();
    page(&facade, "ann", || filtered(&facade, TASK, None, None));
    let key = tab("ann", "ann");
    let own = super::super::Change {
        origin: super::super::Origin {
            user: Some(Arc::clone(&key.user)),
            tab: Some(Arc::clone(&key.tab)),
            ..Default::default()
        },
        fields: Vec::new(),
    };
    let list = watches.lists.unfiltered(watches.number(TASK)).0;
    watches.tell_lists(&[(list[0], Arc::new(own))], false);
    let scope = super::only(watches.take_news());
    assert!(scope.own && !scope.changed);
    task(&facade, "K1", "Open");
    let scope = super::only(watches.take_news());
    assert!(
        scope.changed && scope.focus.is_empty(),
        "nothing of the row is said: {scope:?}"
    );
    task(&facade, "K2", "Open");
    assert_eq!(told(&facade), nobody(), "it is to read the page again already");
}

fn assert_send<T: Send + Sync>() {}

#[test]
fn the_registry_is_shared_by_threads() {
    assert_send::<Watches>();
    drop(testing::framework_dir());
}
