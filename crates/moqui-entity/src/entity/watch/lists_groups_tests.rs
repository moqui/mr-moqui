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
//! Lists whose rows are groups: of a view with a sum, whether or not the find selects it, with a condition on the groups, and
//! with a member that is a sum itself. And of any view, that only the members that a find reads count.

use std::collections::BTreeMap;

use moqui_db::sql::Condition;
use moqui_lib::object::{to_plain_string, Value};

use super::super::super::lists::LeftOut;
use super::super::super::read::{self, Listed};
use super::super::{create, open, text, LINE, THING};
use super::random::{Rng, LABELS, OWNERS, STATUS};
use super::{change_task, change_thing, find, grounds, nobody, page, task, through_thing, told, TASK, TASK_COUNT};
use crate::entity::{EntityFacade, EntityFind};
use crate::transaction::TransactionAttribute;

/// Tasks with their things and the lines of those, and with sums of both: as the finds of orders are made.
pub(super) const TASK_SUM: &str = "moqui.test.WatchTaskSum";
const THING_LINE: &str = "moqui.test.WatchThingLine";
/// The things of which there are more than one task, by a condition of the view itself.
const BUSY: &str = "moqui.test.WatchBusyThing";

fn line(facade: &EntityFacade, thing: &str, id: &str, note: &str) {
    let pairs = [("thingId", text(thing)), ("lineId", text(id)), ("note", text(note))];
    create(facade, LINE, &pairs);
}

/// A page of ann shows a find of [`TASK_SUM`] that selects `fields`. The list is held before the query, which the test database
/// may not know: it has no `HAVING` and no `LATERAL`.
fn shows(facade: &EntityFacade, fields: &[&str], more: impl Fn(EntityFind) -> EntityFind) {
    let find = fields
        .iter()
        .fold(find(facade, TASK_SUM), |find, field| find.select_field(field));
    page(facade, "ann", || drop(more(find).use_cache(false).list()));
}

/// How many tasks there are of each status, as a find of a user with the entity filter `filter` counts them.
pub(super) fn filtered(facade: &EntityFacade, own: Option<Condition>, filter: &Condition) {
    let listed = Listed {
        name: TASK_SUM,
        own,
        filter: Some(filter.clone()),
        order: Vec::new(),
        distinct: Some(vec!["statusId".to_string(), "tasks".to_string()]),
        members: None,
        behind: false,
    };
    read::show_list(read::list(facade, listed));
}

#[test]
fn a_list_of_a_view_with_a_sum_is_told_of_a_new_row() {
    let facade = open();
    let open_ones = |find: EntityFind| find.eq("statusId", text("Open")).order_by("taskId", false);
    grounds::thing(&facade, "T1", "ann");
    task(&facade, "K1", "Open");
    // the sum is not selected: the rows are those of the tasks
    let plain = ["taskId", "taskLabel"];
    shows(&facade, &plain, open_ones);
    assert_eq!(facade.watches().stats().lists, 1);
    task(&facade, "K2", "Done");
    line(&facade, "T1", "L1", "of no list that reads it");
    change_thing(&facade, "T1", "label", text("another"));
    assert_eq!(told(&facade), nobody());
    task(&facade, "K3", "Open");
    assert_eq!(told(&facade), ["ann"]);

    // and with it: a line of the thing is in the sum
    for (at, sum) in ["notes", "lineCount"].into_iter().enumerate() {
        shows(&facade, &["taskId", sum], open_ones);
        change_thing(&facade, "T1", "label", text(sum));
        assert_eq!(told(&facade), nobody(), "{sum}: a field that it does not show");
        line(&facade, "T1", &format!("L{}", at + 5), "one more");
        assert_eq!(told(&facade), ["ann"], "{sum}");
    }
    assert_eq!(facade.watches().stats().of_lists.left_out, 0);
}

/// Two finds with the same condition are lists of their own when one reads a member that the other does not.
#[test]
fn only_the_members_that_a_find_reads_count() {
    let facade = open();
    grounds::thing(&facade, "T1", "ann");
    let lines = |user: &'static str, fields: &[&str]| {
        let find = fields
            .iter()
            .fold(find(&facade, THING_LINE), |find, field| find.select_field(field));
        page(&facade, user, || drop(find.use_cache(false).list().unwrap()));
    };
    lines("ann", &["thingId"]);
    lines("bob", &["thingId", "note"]);
    assert_eq!(facade.watches().stats().lists, 2);
    // of a thing that neither page shows, as a new line changes the thing that it is of too
    line(&facade, "T2", "L1", "new");
    assert_eq!(told(&facade), ["bob"]);
}

/// What the groups show and are left out by counts, where the rows do not name their records.
#[test]
fn a_list_of_groups_goes_by_what_it_shows() {
    let facade = open();
    task(&facade, "K1", "Open");
    let of_status = |having: bool| {
        shows(&facade, &["statusId", "lastLabel"], |find| {
            if having {
                find.having(Condition::Greater("tasks".into(), Value::I64(1)))
            } else {
                find
            }
        });
    };
    of_status(false);
    change_task(&facade, "K1", "fromDate", Value::Null);
    change_task(&facade, "K1", "amount", Value::I64(3));
    assert_eq!(told(&facade), nobody(), "a field that no group shows");
    change_task(&facade, "K1", "label", text("two"));
    assert_eq!(told(&facade), ["ann"]);
    of_status(true);
    task(&facade, "K2", "Open");
    assert_eq!(told(&facade), ["ann"], "the group comes in with its second");
    of_status(true);
    change_task(&facade, "K2", "statusId", text("Done"));
    assert_eq!(told(&facade), ["ann"], "and goes with it");
    page(&facade, "ann", || {
        drop(find(&facade, TASK_COUNT).use_cache(false).list().unwrap());
    });
    task(&facade, "K3", "Open");
    assert_eq!(told(&facade), ["ann"], "all that the view has");
}

/// A sum is told to be another only to a user who may see what was written.
#[test]
fn groups_keep_to_the_filter() {
    let facade = open();
    grounds::thing(&facade, "T1", "bob");
    let sums = || {
        page(&facade, "ann", || {
            filtered(&facade, None, &through_thing(&facade, "ann"))
        })
    };
    let asked = || {
        facade.watches().answer_asks(&facade);
        told(&facade)
    };
    sums();
    task(&facade, "K1", "Open");
    line(&facade, "T1", "L1", "hidden");
    assert_eq!(asked(), nobody());
    change_thing(&facade, "T1", "ownerId", text("ann"));
    drop(asked());
    sums();
    task(&facade, "K2", "Open");
    assert_eq!(asked(), ["ann"]);

    // a having condition on the count would go by the same fields: of it a list holds only their names
    grounds::thing(&facade, "T2", "bob");
    sums();
    create(
        &facade,
        TASK,
        &[
            ("taskId", text("K3")),
            ("statusId", text("Open")),
            ("thingId", text("T2")),
        ],
    );
    change_task(&facade, "K3", "statusId", text("Done"));
    assert_eq!(asked(), nobody(), "a row that is in no sum of hers");
    change_task(&facade, "K2", "statusId", text("Done"));
    assert_eq!(asked(), ["ann"]);
    sums();
    let silent = facade.watches().stats().of_lists.silent;
    let gone = find(&facade, TASK).eq("taskId", text("K3")).one().unwrap().unwrap();
    gone.delete(&facade).unwrap();
    assert_eq!(asked(), nobody());
    assert_eq!(
        facade.watches().stats().of_lists.silent,
        silent + 1,
        "and it is counted"
    );
}

/// Of a view that leaves out groups by itself one row says nothing, and a nearest find has no condition to be judged by.
#[test]
fn a_list_that_is_not_followed_is_counted() {
    let facade = open();
    page(&facade, "ann", || drop(find(&facade, BUSY).use_cache(false).list()));
    let watches = facade.watches();
    let stats = watches.stats();
    let not_followed = stats.of_lists.left_out_by[LeftOut::NotFollowed as usize];
    assert_eq!((stats.lists, stats.of_lists.left_out, not_followed), (0, 1, 1));
}

/// One of the finds of groups, in the ways that pages make them.
fn any_find(facade: &EntityFacade, rng: &mut Rng) -> (String, EntityFind) {
    const SHOWN: [&[&str]; 8] = [
        &["taskId"],
        &["taskId", "taskLabel", "notes"],
        &["statusId", "tasks"],
        &["thingLabel", "tasks", "notes"],
        &["ownerId", "notes"],
        &["statusId", "lastLabel"],
        &["thingId", "ownerId"],
        &["note", "tasks"],
    ];
    let shown = SHOWN[rng.below(SHOWN.len())];
    let find = shown
        .iter()
        .fold(find(facade, TASK_SUM), |find, field| find.select_field(field));
    let own = match rng.below(5) {
        0 => Some(Condition::equals("statusId", text(rng.of(&STATUS)))),
        1 => Some(Condition::equals("ownerId", text(rng.of(&OWNERS)))),
        2 => Some(Condition::is_null("ownerId")),
        3 => Some(Condition::equals("note", text(rng.of(&LABELS)))),
        _ => None,
    };
    let what = format!("{shown:?} where {own:?}");
    (what, own.into_iter().fold(find.use_cache(false), EntityFind::condition))
}

fn any_write(facade: &EntityFacade, rng: &mut Rng) {
    let any = |entity: &str, keys: &[(&str, &str)]| {
        let find = keys
            .iter()
            .fold(find(facade, entity), |find, (name, id)| find.eq(name, text(id)));
        find.use_cache(false).one().unwrap()
    };
    let things = ["T1", "T2", "T3"];
    let (thing, status, label) = (rng.of(&things), rng.of(&STATUS), rng.of(&LABELS));
    let task = format!("K{}", rng.below(6));
    let number = format!("L{}", rng.below(4));
    let (entity, keys, fields) = match rng.below(3) {
        0 => (
            TASK,
            vec![("taskId", task.as_str())],
            vec![("thingId", thing), ("statusId", status), ("label", label)],
        ),
        1 => (
            THING,
            vec![("thingId", thing)],
            vec![("ownerId", rng.of(&OWNERS)), ("label", label)],
        ),
        _ => (
            LINE,
            vec![("thingId", thing), ("lineId", number.as_str())],
            vec![("note", label)],
        ),
    };
    match any(entity, &keys) {
        Some(row) if rng.below(3) == 0 => row.delete(facade).unwrap(),
        Some(mut row) => {
            let (name, value) = fields[rng.below(fields.len())];
            row.set(name, text(value));
            row.update(facade).unwrap();
        }
        None => {
            let pairs: Vec<(&str, Value)> = keys.iter().chain(&fields).map(|(name, id)| (*name, text(id))).collect();
            create(facade, entity, &pairs);
        }
    }
}

/// Whenever the rows of a find of groups are others after a transaction its page is told, and mostly only then.
#[test]
fn no_change_of_groups_is_missed() {
    let rows = |find: EntityFind| {
        let list = find.list().unwrap();
        let row = |fields: BTreeMap<String, String>| format!("{fields:?}");
        let mut rows: Vec<String> = list
            .iter()
            .map(|value| {
                let fields = value.fields().iter();
                row(fields
                    .map(|(name, value)| (name.to_string(), to_plain_string(value)))
                    .collect())
            })
            .collect();
        rows.sort();
        rows
    };
    let (mut changed, mut for_nothing, mut quiet) = (0, 0, 0);
    for run in 0..10 {
        let facade = open();
        let mut rng = Rng(4_000 + run);
        for _ in 0..12 {
            any_write(&facade, &mut rng);
        }
        for step in 0..120 {
            let (what, find) = any_find(&facade, &mut rng);
            page(&facade, "ann", || drop(find.clone().list().unwrap()));
            let before = rows(find.clone());
            let tx = facade.transactions_for(TASK).unwrap();
            let done = tx.run(TransactionAttribute::ForceNew, None, || {
                for _ in 0..=rng.below(2) {
                    any_write(&facade, &mut rng);
                }
                Ok(())
            });
            done.unwrap();
            let is_told = told(&facade) == ["ann"];
            let is_another = rows(find) != before;
            assert!(
                is_told || !is_another,
                "run {run}, step {step}: nobody was told of {what}"
            );
            changed += usize::from(is_another);
            for_nothing += usize::from(is_told && !is_another);
            quiet += usize::from(!is_told);
        }
    }
    assert!(
        changed > 200 && quiet > 400,
        "{changed} changed, {for_nothing} were told for nothing and {quiet} not at all"
    );
}
