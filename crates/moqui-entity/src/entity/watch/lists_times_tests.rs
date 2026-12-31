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
//! Rights that begin and end: which time in a filter is now, and what is told where that is not known. Most filters write now
//! by hand, as the time that the server says it is.

use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use moqui_db::sql::{Condition, Exists};
use moqui_lib::object::Value;

use super::super::super::{grounds, read};
use super::super::{create, open_with, text};
use super::{change_task, ended, filtered, find, nobody, page, told, TASK};
use crate::entity::EntityFacade;
use crate::hooks::{now_effective_millis, stamp_value};

const PART: &str = "moqui.test.WatchPart";

/// Tasks, and who has a part in one from when to when.
fn world() -> EntityFacade {
    open_with(
        r#"<entity entity-name="WatchPart" package="moqui.test">
            <field name="partId" type="id" is-pk="true"/><field name="taskId" type="id"/><field name="userId" type="id"/>
            <field name="fromDate" type="date-time"/><field name="thruDate" type="date-time"/></entity>"#,
    )
}

fn ago(seconds: i64) -> Value {
    Value::Timestamp(Timestamp::now() - SignedDuration::from_secs(seconds))
}

fn pause() {
    std::thread::sleep(Duration::from_millis(3));
}

fn part(facade: &EntityFacade, task: &str, user: &str, from: Value) {
    let pairs = [
        ("partId", text(&format!("{task}-{user}"))),
        ("taskId", text(task)),
        ("userId", text(user)),
        ("fromDate", from),
    ];
    create(facade, PART, &pairs);
}

fn end_part(facade: &EntityFacade, task: &str, user: &str) {
    let id = text(&format!("{task}-{user}"));
    let mut part = find(facade, PART).eq("partId", id).one().unwrap().unwrap();
    part.set("thruDate", ago(0));
    part.update(facade).unwrap();
}

fn write_task(facade: &EntityFacade, id: &str, from: Value) {
    create(facade, TASK, &[("taskId", text(id)), ("fromDate", from)]);
}

fn relabel_task(facade: &EntityFacade, id: &str, label: &str) {
    change_task(facade, id, "label", text(label));
}

/// From before `time` to after it.
fn holds_at(time: &Value) -> Condition {
    let is_open = Condition::or(vec![
        Condition::is_null("thruDate"),
        Condition::greater("thruDate", time.clone()),
    ]);
    Condition::and(vec![Condition::less_equal("fromDate", time.clone()), is_open])
}

/// The tasks that `user` has a part in at `time`.
fn mine(facade: &EntityFacade, user: &str, time: &Value) -> Condition {
    let keys = vec![("taskId".into(), "taskId".to_string())];
    let own = Condition::and(vec![Condition::equals("userId", text(user)), holds_at(time)]);
    Condition::Exists(Box::new(Exists::new(facade.shared_model(), PART, keys, own)))
}

/// A list of tasks by the filter that a map makes with `map`, which is given what it asks for as now.
fn by_map(facade: &EntityFacade, map: impl FnOnce(Value) -> Condition) {
    grounds::begin_filter();
    let filter = {
        let _paused = read::pause();
        let making = grounds::begin().unwrap();
        let filter = map(stamp_value(now_effective_millis()));
        drop(making.end());
        filter
    };
    filtered(facade, TASK, None, Some(filter));
}

/// Those told once the database was asked.
fn all_told(facade: &EntityFacade) -> Vec<String> {
    facade.watches().answer_asks(facade);
    told(facade)
}

/// As the filter of who works on what is written: the parts that hold by the time the map asked for. That time goes on.
#[test]
fn a_part_that_begins_later_is_told_and_one_that_ended_is_not() {
    let facade = world();
    page(&facade, "ann", || by_map(&facade, |now| mine(&facade, "ann", &now)));
    pause();
    page(&facade, "bob", || by_map(&facade, |now| mine(&facade, "ann", &now)));
    assert_eq!(facade.watches().stats().lists, 1, "another now is the same filter");

    // someone gives her a task while her list is open
    pause();
    part(&facade, "K1", "ann", ago(0));
    write_task(&facade, "K1", ago(0));
    assert_eq!(all_told(&facade), ["ann", "bob"]);

    // and takes it from her again
    page(&facade, "ann", || by_map(&facade, |now| mine(&facade, "ann", &now)));
    end_part(&facade, "K1", "ann");
    relabel_task(&facade, "K1", "not hers");
    assert_eq!(all_told(&facade), nobody());
    // nor of what was never hers
    part(&facade, "K2", "carl", ago(0));
    write_task(&facade, "K2", ago(0));
    assert_eq!(all_told(&facade), nobody());
}

/// The map reads the parts too, by the same time: when one ends the filter is another one.
#[test]
fn a_page_ends_with_the_part_its_filter_was_made_of() {
    let facade = world();
    part(&facade, "K1", "ann", ago(5));
    page(&facade, "ann", || {
        by_map(&facade, |now| {
            let own = find(&facade, PART).eq("userId", text("ann")).condition(holds_at(&now));
            let of = own.use_cache(false).select_field("taskId").list().unwrap();
            let tasks = of.values().iter().filter_map(|part| part.get("taskId").cloned());
            Condition::is_in("taskId", tasks.collect())
        });
    });
    write_task(&facade, "K1", ago(0));
    let told = all_told(&facade);
    assert_eq!(
        told,
        ["ann"],
        "a time that was given out goes on, and the answer is the same"
    );
    end_part(&facade, "K1", "ann");
    relabel_task(&facade, "K1", "not hers");
    facade.watches().answer_asks(&facade);
    assert_eq!(ended(&facade), ["ann"]);
}

/// Someone may see the tasks up to the time their right ended, which is not long ago.
#[test]
fn a_time_of_the_last_minute_is_no_now() {
    let facade = world();
    let ended_ago = |user: &'static str, seconds: i64| {
        let until = Condition::less_equal("fromDate", ago(seconds));
        page(&facade, user, || by_map(&facade, |_| until));
    };
    ended_ago("ann", 40);
    ended_ago("bob", 10);
    assert_eq!(facade.watches().stats().lists, 2, "two rights are two lists");
    write_task(&facade, "K1", ago(25));
    assert_eq!(all_told(&facade), ["bob"], "dated after the end of the other");
    ended_ago("bob", 10);
    write_task(&facade, "K2", ago(2));
    assert_eq!(all_told(&facade), nobody());
    write_task(&facade, "K3", ago(55));
    assert_eq!(all_told(&facade), ["ann", "bob"]);

    // the same said by what is not
    let not_after = Condition::Not(Box::new(Condition::greater("fromDate", ago(40))));
    page(&facade, "ann", || by_map(&facade, |_| not_after));
    write_task(&facade, "K4", ago(25));
    assert_eq!(all_told(&facade), nobody());
    write_task(&facade, "K5", ago(55));
    assert_eq!(all_told(&facade), ["ann"]);
}

/// A time that nobody gave out may have been now or not: a right that goes by it is taken for the less it may be.
#[test]
fn a_time_that_may_have_been_now_only_takes_away() {
    let facade = world();
    part(&facade, "K1", "ann", ago(300));
    part(&facade, "K2", "ann", ago(300));
    let read = || {
        let now = ago(0);
        page(&facade, "ann", || by_map(&facade, |_| mine(&facade, "ann", &now)));
    };
    read();
    write_task(&facade, "K1", ago(0));
    assert_eq!(all_told(&facade), ["ann"]);
    // a part that ends between the read and the write
    read();
    end_part(&facade, "K2", "ann");
    write_task(&facade, "K2", ago(0));
    assert_eq!(all_told(&facade), nobody());
    // one that begins after the read is not told of until the page is read again
    part(&facade, "K3", "ann", ago(0));
    write_task(&facade, "K3", ago(0));
    assert_eq!(all_told(&facade), nobody());
    pause();
    read();
    relabel_task(&facade, "K3", "hers");
    assert_eq!(all_told(&facade), ["ann"]);
}

/// One right that ended and one that holds now in one filter: a row that is in it by neither, though by one with the times as
/// given and by the other as of now, is not told of.
#[test]
fn two_times_of_one_filter_are_two_things() {
    let facade = world();
    let (end, read_at) = (ago(30), ago(0));
    let old = Condition::and(vec![
        Condition::less_equal("fromDate", end),
        Condition::equals("userId", text("U1")),
    ]);
    let of_now = Condition::and(vec![
        Condition::greater("thruDate", read_at),
        Condition::equals("taskId", text("K1")),
    ]);
    page(&facade, "ann", || {
        grounds::begin_filter();
        drop(grounds::begin().unwrap().end());
        filtered(&facade, PART, None, Some(Condition::or(vec![old, of_now])));
    });
    std::thread::sleep(Duration::from_millis(20));
    // begun after the end of the one, and ended after the read of the other
    let ended = Value::Timestamp(Timestamp::now() - SignedDuration::from_millis(5));
    let pairs = [
        ("partId", text("P1")),
        ("taskId", text("K1")),
        ("userId", text("U1")),
        ("fromDate", ago(10)),
        ("thruDate", ended),
    ];
    create(&facade, PART, &pairs);
    assert_eq!(all_told(&facade), nobody());
    assert_eq!(facade.watches().stats().lists, 1);
}

/// A find of a map by a time that may be one of the user's own: what it answers with that counts, and not only as of now.
#[test]
fn what_a_map_reads_by_a_time_of_its_own_is_asked_for_with_it() {
    let facade = world();
    part(&facade, "K1", "ann", ago(300));
    let end = ago(30);
    page(&facade, "ann", || {
        by_map(&facade, |_| {
            let until = find(&facade, PART).condition(Condition::less_equal("fromDate", end));
            drop(until.use_cache(false).select_field("taskId").list().unwrap());
            Condition::equals("taskId", text("K1"))
        });
    });
    // it is of now as before, and of the time before the end no more
    let its = find(&facade, PART).eq("partId", text("K1-ann"));
    let mut moved = its.one().unwrap().unwrap();
    moved.set("fromDate", ago(10));
    moved.update(&facade).unwrap();
    write_task(&facade, "K1", ago(0));
    facade.watches().answer_asks(&facade);
    assert_eq!(ended(&facade), ["ann"]);
}

/// A list's own time is guessed at: the page looks for itself, and is told rather once too often than once too few.
#[test]
fn a_time_of_the_lists_own_costs_a_needless_read_at_most() {
    let facade = world();
    part(&facade, "K1", "ann", ago(300));
    page(&facade, "ann", || {
        grounds::begin_filter();
        let making = grounds::begin().unwrap();
        let filter = mine(&facade, "ann", &stamp_value(now_effective_millis()));
        drop(making.end());
        let after = Condition::greater("fromDate", ago(20));
        filtered(&facade, TASK, Some(after), Some(filter));
    });
    // after that time, and before now
    write_task(&facade, "K1", ago(10));
    assert_eq!(all_told(&facade), ["ann"]);
}
