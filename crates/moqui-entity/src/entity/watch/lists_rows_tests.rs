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
//! What a row that is written says of a list, where that is not as plain as its values: rows written more than once in a
//! transaction, values that were read a while ago, members of a view that may not be there.

use std::sync::Arc;

use moqui_db::sql::{quote_column, quote_physical_ident, Condition};

use super::super::super::news::Origin;
use super::super::super::read::{self, Listed};
use super::super::super::written::{RowWrite, Written};
use super::super::{create, open_with, tab, text, values, THING};
use super::{change_task, filtered, find, nobody, open, page, task, through_thing, told, TASK, TASK_THING};
use crate::entity::cache;
use crate::entity::{EntityFacade, EntityValue};
use crate::hooks::viewer::as_writer;
use crate::transaction::TransactionAttribute;

fn is_open() -> Option<Condition> {
    Some(Condition::equals("statusId", text("Open")))
}

fn of_thing(id: &str) -> Option<Condition> {
    Some(Condition::equals("thingId", text(id)))
}

fn read_task(facade: &EntityFacade, id: &str) -> EntityValue {
    find(facade, TASK).eq("taskId", text(id)).one().unwrap().unwrap()
}

fn thing(facade: &EntityFacade, id: &str, owner: &str) {
    create(facade, THING, &[("thingId", text(id)), ("ownerId", text(owner))]);
}

/// `body` in a transaction of its own.
fn within(facade: &EntityFacade, body: impl FnOnce()) {
    let tx = facade.transactions_for(TASK).unwrap();
    let done = tx.run(TransactionAttribute::ForceNew, None, || {
        body();
        Ok(())
    });
    done.unwrap();
}

/// The list of the view `name` that ann's page shows.
fn view(facade: &EntityFacade, name: &str, own: Option<Condition>, filter: Option<Condition>) {
    let listed = Listed {
        name,
        own,
        filter,
        order: vec!["taskId"],
        distinct: None,
        members: None,
        behind: false,
    };
    page(facade, "ann", || read::show_list(read::list(facade, listed)));
}

/// What the page was shown and who may see it go by the row as it was before the transaction and as it is after, whatever it
/// was in between: a rule that runs after a write and writes the row again has the last word.
#[test]
fn a_row_is_judged_as_it_is_in_the_end() {
    let facade = open();
    let list = || page(&facade, "ann", || filtered(&facade, TASK, None, of_thing("T1")));
    let made = |id: &str, first: &str, last: &str| {
        within(&facade, || {
            create(&facade, TASK, &[("taskId", text(id)), ("thingId", text(first))]);
            change_task(&facade, id, "thingId", text(last));
        });
    };
    list();
    made("K1", "T1", "T9");
    assert_eq!(told(&facade), nobody(), "she never could see it");
    made("K2", "T9", "T1");
    assert_eq!(told(&facade), ["ann"], "in the end she can");
    list();
    within(&facade, || {
        change_task(&facade, "K2", "thingId", text("T9"));
        change_task(&facade, "K2", "label", text("two"));
    });
    assert_eq!(told(&facade), ["ann"], "she could before");
}

/// Every row counts, also when very many others were written before it.
#[test]
fn a_row_late_in_a_long_transaction_counts() {
    let facade = open();
    page(&facade, "ann", || filtered(&facade, TASK, is_open(), None));
    for (at, others) in [10, 1_200].into_iter().enumerate() {
        within(&facade, || {
            for other in 0..others {
                task(&facade, &format!("D{at}-{other}"), "Done");
            }
            if at == 1 {
                task(&facade, "L", "Open");
            }
        });
        assert_eq!(told(&facade).len(), at);
    }
    assert_eq!(facade.watches().stats().of_lists.silent, 0);
}

/// A writer read the row before another moved it to where ann may not see it. What its value says of the fields it does not
/// write is old, and so is what it had of those it does.
#[test]
fn a_value_read_a_while_ago_does_not_say_who_may_see_the_row() {
    let facade = open();
    let watches = facade.watches();
    let write: [(&str, &dyn Fn(EntityValue)); 3] = [
        ("another field", &|mut old| {
            old.set("label", text("x"));
            old.update(&facade).unwrap();
        }),
        ("the field it goes by", &|mut old| {
            old.set("thingId", text("T3"));
            old.update(&facade).unwrap();
        }),
        ("a delete", &|old| old.delete(&facade).unwrap()),
    ];
    for (at, (what, write)) in write.into_iter().enumerate() {
        let id = format!("K{at}");
        task(&facade, &id, "Open");
        let old = read_task(&facade, &id);
        change_task(&facade, &id, "thingId", text("T2"));
        page(&facade, "ann", || filtered(&facade, TASK, None, of_thing("T1")));
        write(old);
        watches.answer_asks(&facade);
        assert_eq!(told(&facade), nobody(), "{what}: ann sees what is of T1");
        watches.clear_user("ann");
    }

    // where it was read in the transaction of the write nothing has to be asked
    task(&facade, "K5", "Open");
    page(&facade, "ann", || filtered(&facade, TASK, None, of_thing("T1")));
    let asked = watches.stats().of_lists.asked;
    within(&facade, || change_task(&facade, "K5", "label", text("x")));
    assert_eq!(told(&facade), ["ann"]);
    assert_eq!(watches.stats().of_lists.asked, asked);
    // and else the database finds the row
    page(&facade, "ann", || filtered(&facade, TASK, None, of_thing("T1")));
    let old = read_task(&facade, "K5");
    let mut again = old;
    again.set("label", text("y"));
    again.update(&facade).unwrap();
    watches.answer_asks(&facade);
    assert_eq!(told(&facade), ["ann"]);
}

/// A field that is null in the database is one that the value read does not have.
#[test]
fn a_null_that_was_read_is_known() {
    let facade = open();
    create(&facade, TASK, &[("taskId", text("K1")), ("statusId", text("Open"))]);
    let filter = Condition::is_null("thingId");
    page(&facade, "ann", || filtered(&facade, TASK, is_open(), Some(filter)));
    within(&facade, || change_task(&facade, "K1", "statusId", text("Done")));
    assert_eq!(told(&facade), ["ann"], "it left the list");
}

/// The application moves a row with SQL of its own, says so, and then writes another field of a value that it read before: that
/// value has the row where it was.
#[test]
fn a_value_read_before_sql_of_its_own_says_nothing_of_what_that_wrote() {
    let facade = open();
    let watches = facade.watches();
    task(&facade, "K1", "Open");
    let sql = |thing: &str, fields: Option<&[String]>| {
        let tx = facade.transactions_for(TASK).unwrap();
        let sql = facade.with_entity(TASK, |entity, dialect, _| {
            let column = |field: &str| quote_column(dialect, &entity.field(field).unwrap().column_name);
            let table = quote_physical_ident(dialect, &entity.table_name);
            let (thing, task) = (column("thingId"), column("taskId"));
            Ok(format!("UPDATE {table} SET {thing} = ? WHERE {task} = ?"))
        });
        let values = [text(thing), text("K1")];
        let count = tx.with_connection(|conn| conn.execute(&sql?, &values));
        assert_eq!(count.unwrap(), 1);
        let mut key = crate::entity::FieldMap::default();
        key.insert(Arc::from("taskId"), text("K1"));
        crate::entity::watch::note_changed(&facade, TASK, &key, fields).unwrap();
    };
    let written_by_sql = |fields: Option<&[String]>| {
        page(&facade, "ann", || filtered(&facade, TASK, None, of_thing("T1")));
        within(&facade, || {
            sql("T1", fields);
            let mut row = read_task(&facade, "K1");
            sql("T9", fields);
            row.set("label", text(if fields.is_some() { "two" } else { "three" }));
            row.update(&facade).unwrap();
        });
        watches.answer_asks(&facade);
        told(&facade)
    };
    assert_eq!(written_by_sql(Some(&["thingId".to_string()])), nobody());
    assert_eq!(written_by_sql(None), nobody());

    // until it is written again
    page(&facade, "ann", || filtered(&facade, TASK, None, of_thing("T1")));
    within(&facade, || {
        let mut row = read_task(&facade, "K1");
        sql("T8", None);
        row.set("thingId", text("T1"));
        row.update(&facade).unwrap();
    });
    assert_eq!(told(&facade), ["ann"]);
}

/// The tasks whose thing has no owner, or that have no thing at all: a thing that comes takes a task out of the list, and one
/// that goes puts it in.
#[test]
fn a_member_that_may_be_missing_counts_when_it_comes_and_goes() {
    let facade = open();
    let watches = facade.watches();
    task(&facade, "K1", "Open"); // of T1, which is not there
    let no_owner = || Some(Condition::is_null("ownerId"));
    let of_tasks = |status: &str| {
        let own = Condition::equals("statusId", text(status));
        Some(Condition::OfMember("TSK".into(), Box::new(own)))
    };
    let go = |id: &str| {
        let row = find(&facade, THING).eq("thingId", text(id)).one().unwrap().unwrap();
        within(&facade, || row.delete(&facade).unwrap());
    };
    let told = || {
        watches.answer_asks(&facade);
        told(&facade)
    };
    view(&facade, TASK_THING, no_owner(), None);
    thing(&facade, "T1", "O1");
    assert_eq!(told(), ["ann"], "the task has an owner now");
    view(&facade, TASK_THING, no_owner(), None);
    super::super::relabel(&facade, "T1", "two");
    assert_eq!(told(), nobody());
    go("T1");
    assert_eq!(told(), ["ann"], "and none again");

    // whether she may see the task the database says, by the thing or by what it was joined to
    for (status, expected) in [("Open", vec!["ann"]), ("Done", vec![])] {
        view(&facade, TASK_THING, no_owner(), of_tasks(status));
        thing(&facade, "T1", "O1");
        assert_eq!(told(), expected, "a thing of a task that is {status}");
        view(&facade, TASK_THING, no_owner(), of_tasks(status));
        // read and deleted in one transaction, so that it is sure what it was joined to
        within(&facade, || {
            let row = find(&facade, THING).eq("thingId", text("T1")).one().unwrap().unwrap();
            row.delete(&facade).unwrap();
        });
        assert_eq!(told(), expected, "its end, of a task that is {status}");
    }

    // a thing that she may see now, or no more, is one that comes or goes
    let give = |owner: &str| {
        within(&facade, || {
            let mut row = find(&facade, THING).eq("thingId", text("T2")).one().unwrap().unwrap();
            row.set("ownerId", text(owner));
            row.update(&facade).unwrap();
        });
    };
    let of_owner = || {
        let own = Condition::equals("ownerId", text("O2"));
        Some(Condition::OfMember("THG".into(), Box::new(own)))
    };
    thing(&facade, "T2", "O1");
    let of_second = [("taskId", text("K2")), ("thingId", text("T2"))];
    create(&facade, TASK, &of_second);
    for (owner, expected) in [("O2", vec!["ann"]), ("O1", vec!["ann"]), ("O3", vec![])] {
        view(&facade, TASK_THING, no_owner(), of_owner());
        give(owner);
        assert_eq!(told(), expected, "it is of {owner} now");
    }

    // a thing she may not see comes and goes unsaid
    view(&facade, TASK_THING, no_owner(), of_owner());
    thing(&facade, "T1", "O1");
    assert_eq!(told(), nobody());
    go("T1");
    assert_eq!(told(), nobody());
}

/// So for one whose join has a condition of its own: a part that is not active any more is as one that is not there.
#[test]
fn a_member_that_stops_meeting_its_join_is_as_one_that_goes() {
    const PART: &str = "moqui.test.WatchPart";
    let facade = open_with(
        r#"<entity entity-name="WatchPart" package="moqui.test"><field name="partId" type="id" is-pk="true"/>
            <field name="taskId" type="id"/><field name="active" type="id"/><field name="note" type="id"/></entity>
        <view-entity entity-name="WatchTaskPart" package="moqui.test">
            <member-entity entity-alias="TSK" entity-name="moqui.test.WatchTask"/>
            <member-entity entity-alias="PRT" entity-name="moqui.test.WatchPart" join-from-alias="TSK" join-optional="true">
                <key-map field-name="taskId"/>
                <entity-condition><econdition field-name="active" value="Y"/></entity-condition></member-entity>
            <alias name="taskId" entity-alias="TSK"/><alias name="partId" entity-alias="PRT"/>
        </view-entity>"#,
    );
    task(&facade, "K1", "Open");
    let part = [("partId", text("P1")), ("taskId", text("K1")), ("active", text("Y"))];
    create(&facade, PART, &part);
    let change = |field: &str, value: &str| {
        let mut part = find(&facade, PART).eq("partId", text("P1")).one().unwrap().unwrap();
        part.set(field, text(value));
        part.update(&facade).unwrap();
        told(&facade)
    };
    let list = || {
        view(
            &facade,
            "moqui.test.WatchTaskPart",
            Some(Condition::is_null("partId")),
            None,
        )
    };
    list();
    assert_eq!(change("note", "x"), nobody());
    assert_eq!(change("active", "N"), ["ann"], "its task has none now");
    list();
    assert_eq!(change("active", "Y"), ["ann"]);
}

/// The answer to a question about several rows is told as the tab's own only when all of them are.
#[test]
fn a_question_is_of_the_rows_of_one_writer() {
    let facade = open();
    let watches = facade.watches();
    thing(&facade, "T1", "O1");
    let key = tab("ann", "ann");
    let make = |id: &str, user: &str, tab: &str| {
        let origin = Origin {
            user: Some(user.into()),
            tab: Some(tab.into()),
            ..Origin::default()
        };
        as_writer(origin, || task(&facade, id, "Open"));
    };
    for own_last in [false, true] {
        page(&facade, "ann", || {
            filtered(&facade, TASK, is_open(), Some(through_thing(&facade, "O1")));
        });
        let own = || make(&format!("A{own_last}"), &key.user, &key.tab);
        let other = || make(&format!("B{own_last}"), "bob", "other");
        if own_last {
            other();
            own();
        } else {
            own();
            other();
        }
        watches.answer_asks(&facade);
        let news = watches.take_news();
        let scope = &news[0].scopes[0];
        assert!(scope.changed, "bob made one: {scope:?}");
    }
}

/// Fifty rows that are hidden do not keep the one after them from being asked for.
#[test]
fn a_row_after_many_hidden_ones_is_found() {
    let facade = open();
    let watches = facade.watches();
    thing(&facade, "T1", "O1");
    thing(&facade, "T2", "O2");
    page(&facade, "ann", || {
        filtered(&facade, TASK, is_open(), Some(through_thing(&facade, "O1")));
    });
    within(&facade, || {
        for at in 0..120 {
            let thing = if at == 119 { "T1" } else { "T2" };
            let pairs = [
                ("taskId", text(&format!("K{at:03}"))),
                ("statusId", text("Open")),
                ("thingId", text(thing)),
            ];
            create(&facade, TASK, &pairs);
        }
    });
    let mut turns = 0;
    while watches.asks_wait() {
        assert_eq!(told(&facade), nobody());
        watches.answer_asks(&facade);
        turns += 1;
    }
    assert_eq!((told(&facade), turns), (vec!["ann".to_string()], 3));
    let counts = watches.stats().of_lists;
    assert_eq!((counts.asked, counts.silent), (3, 0));
}

/// What is kept of a row until the commit is what the lists of its entity go by, and nothing of it where there are none.
#[test]
fn values_are_kept_for_lists_alone() {
    let facade = open();
    let lists = &facade.watches().lists;
    let plan = cache::watch_plan(&facade, TASK).unwrap().unwrap();
    let row = values(&[
        ("taskId", text("K1")),
        ("statusId", text("Open")),
        ("label", text(&"x".repeat(1_000))),
        ("thingId", text(&"y".repeat(5_000))),
    ]);
    let kept = || {
        let mut written = Written::default();
        written.add(lists, &plan, 1, &row, &RowWrite::of("create", None), &Arc::default());
        written.bytes()
    };
    let with_none = kept();
    assert!(with_none < 1_000);
    page(&facade, "ann", || filtered(&facade, TASK, is_open(), None));
    assert!(kept() < with_none + 1_000, "the label is of no list");
    page(&facade, "bob", || {
        filtered(&facade, TASK, Some(Condition::equals("label", text("y"))), None);
    });
    let with_label = kept();
    assert!(with_label > with_none + 1_000);
    page(&facade, "cid", || filtered(&facade, TASK, of_thing("T1"), None));
    assert!(kept() < with_label + 1_000, "one that is too long is not");
}
