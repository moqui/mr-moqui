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
//! The lists of a watch that stands with no tab, as an agent's of a screen: it is told by the rules of a tab.

use std::time::Duration;

use moqui_db::sql::Condition;

use super::super::super::tabs::LAST_END;
use super::super::super::{HeldLists, NewsOf};
use super::super::{limited, open, tab, text, THING};
use super::grounds::{by_map, by_map_of, thing, things_of};
use super::waits::take_away;
use super::{change_task, filtered, find, open_tasks, read_page, task, through_thing, TASK};
use crate::entity::EntityFacade;
use crate::transaction::TransactionAttribute;

/// The watch `watch` of `user` stands on the lists that `body` reads.
pub(super) fn stand(facade: &EntityFacade, watch: &str, user: &'static str, body: impl FnOnce()) {
    let watches = facade.watches();
    let _interest = watches.take_interest();
    let since = watches.mark_now();
    let mut seen = read_page(facade, user, body);
    watches.stand(watch, Vec::new(), None);
    watches.stand_lists(watch, seen.take_lists(), since);
}

/// What is said to the watches after the next turn: whose it is, what it is of, and how many writes.
pub(super) fn said_after(facade: &EntityFacade, millis: u64) -> Vec<(String, NewsOf, usize)> {
    assert!(facade.watches().take_news_after(millis).is_empty(), "no tab is open");
    let news = facade.watches().wait_standing(Duration::ZERO);
    news.iter()
        .map(|news| (news.watch.to_string(), news.of, news.times))
        .collect()
}

fn said(facade: &EntityFacade) -> Vec<(String, NewsOf, usize)> {
    said_after(facade, 0)
}

fn of_list(watch: &str) -> Vec<(String, NewsOf, usize)> {
    vec![(watch.to_string(), NewsOf::List, 1)]
}

fn lapse(watch: &str) -> Vec<(String, NewsOf, usize)> {
    vec![(watch.to_string(), NewsOf::Lapse, 1)]
}

#[test]
fn a_row_that_comes_into_a_list_is_told_with_no_tab_open() {
    let facade = open();
    let watches = facade.watches();
    stand(&facade, "W1", "ann", || open_tasks(&facade));
    task(&facade, "K1", "Done");
    assert_eq!(said(&facade), []);
    task(&facade, "K2", "Open");
    assert_eq!(said(&facade), of_list("W1"));
    assert_eq!(said(&facade), [], "once");
    change_task(&facade, "K2", "statusId", text("Done"));
    assert_eq!(said(&facade), of_list("W1"), "it left the list");
    // of rows of which it is not known which they were, too
    let tx = facade.transactions_for(TASK).unwrap();
    let many = tx.run(TransactionAttribute::ForceNew, None, || {
        (0..5_001).for_each(|at| task(&facade, &format!("M{at}"), "Done"));
        Ok(())
    });
    many.unwrap();
    assert_eq!(said(&facade), of_list("W1"));

    // the lists go with the watch, and none is kept for one that does not stand
    assert_eq!(watches.stats().lists, 1);
    task(&facade, "K3", "Open");
    watches.stand_down("W1");
    assert_eq!((watches.stats().lists, said(&facade)), (0, Vec::new()));
    let mark = watches.mark_now();
    let mut seen = read_page(&facade, "ann", || open_tasks(&facade));
    watches.stand_lists("W1", seen.take_lists(), mark);
    assert_eq!(watches.stats().lists, 0);
    drop(seen);
    assert!(!watches.noting(), "nothing is noted for nobody");
}

/// What was committed while the lists were read is told, and nothing twice when they are read again.
#[test]
fn a_watch_misses_nothing_while_it_is_looked_at() {
    let facade = open();
    let watches = facade.watches();
    stand(&facade, "W1", "ann", || {
        open_tasks(&facade);
        task(&facade, "K1", "Open");
    });
    assert_eq!(said(&facade), of_list("W1"));
    stand(&facade, "W1", "ann", || open_tasks(&facade));
    assert_eq!((said(&facade), watches.stats().lists), (Vec::new(), 1));
    // read again with no list
    stand(&facade, "W1", "ann", || ());
    task(&facade, "K2", "Open");
    assert_eq!((said(&facade), watches.stats().lists), (Vec::new(), 0));
}

/// Where only the database can say whether the user may see the row it is asked, and of a row they may not see nothing is told.
#[test]
fn a_watch_is_told_of_no_row_that_its_user_may_not_see() {
    let facade = open();
    let watches = facade.watches();
    thing(&facade, "T1", "bob");
    for user in ["ann", "bob"] {
        let filter = through_thing(&facade, user);
        stand(&facade, user, user, || filtered(&facade, TASK, None, Some(filter)));
    }
    task(&facade, "K1", "Open");
    assert_eq!(said(&facade), []);
    watches.answer_asks(&facade);
    assert_eq!(said(&facade), of_list("bob"));
}

/// The news of a watch go by what its lists were read by, as those of a tab.
#[test]
fn a_watch_whose_filter_is_another_is_told_only_to_look_again() {
    let facade = open();
    let watches = facade.watches();
    let of_ann = || {
        stand(&facade, "W1", "ann", || {
            by_map(&facade, || drop(things_of(&facade, "ann").list().unwrap()));
        });
    };
    thing(&facade, "R1", "ann");
    of_ann();
    take_away(&facade, "R1");
    task(&facade, "K1", "Open");
    assert_eq!(said(&facade), [], "it waits for the database");
    watches.answer_asks(&facade);
    assert_eq!(said(&facade), []);
    assert_eq!(said_after(&facade, LAST_END + 1), lapse("W1"));
    task(&facade, "K2", "Open");
    assert_eq!((said(&facade), watches.stats().lists), (Vec::new(), 0));

    // what another wrote to that is no matter once the find answered as it had
    of_ann();
    thing(&facade, "R9", "ann");
    take_away(&facade, "R9");
    task(&facade, "K3", "Open");
    assert_eq!(said(&facade), []);
    watches.answer_asks(&facade);
    assert_eq!(said(&facade), of_list("W1"));

    // the rights of its user
    watches.rights_moved(Some(&["ann".into()]));
    task(&facade, "K4", "Open");
    assert_eq!(said(&facade), []);
    assert_eq!(said_after(&facade, 3 * LAST_END), lapse("W1"));
}

/// The watch is looked at again while news of its lists wait. Those are judged by what the look before went by.
#[test]
fn news_that_wait_go_by_the_look_they_are_of() {
    for is_taken in [false, true] {
        let facade = open();
        let watches = facade.watches();
        thing(&facade, "R1", "ann");
        let of_ann = |map: &dyn Fn()| stand(&facade, "W1", "ann", || by_map(&facade, map));
        of_ann(&|| drop(things_of(&facade, "ann").list().unwrap()));
        thing(&facade, "R2", "ann");
        take_away(&facade, "R2");
        if is_taken {
            take_away(&facade, "R1");
        }
        task(&facade, "K1", "Open");
        assert_eq!(said(&facade), []);
        // now by a map that reads nothing: this one holds
        of_ann(&|| ());
        assert_eq!(said(&facade), []);
        watches.answer_asks(&facade);
        let expected = if is_taken { Vec::new() } else { of_list("W1") };
        assert_eq!(said(&facade), expected, "taken away: {is_taken}");
    }
}

/// No list is held for longer than a page is watched: then the watch is looked at again.
#[test]
fn a_watch_that_was_not_looked_at_for_long_is_to_be() {
    let facade = open();
    let watches = facade.watches();
    limited(watches, r#"expire-minutes="2""#);
    stand(&facade, "W1", "ann", || open_tasks(&facade));
    assert_eq!(said_after(&facade, 119_000), []);
    assert_eq!(said_after(&facade, 121_000), lapse("W1"));
    assert_eq!(watches.stats().lists, 0);
    assert_eq!(watches.standing().len(), 1, "its records are held on");
}

/// However many finds of others are in doubt, the finds of a watch are asked for in the turns of its user.
#[test]
fn a_watch_waits_in_turns_as_a_tab_does() {
    let facade = open();
    let watches = facade.watches();
    limited(watches, r#"max-records="4000000" max-user-percent="100""#);
    for at in 0..50 {
        let user: &'static str = format!("u{at}").leak();
        stand(&facade, user, user, || {
            by_map_of(&facade, user, || {
                (0..10).for_each(|find| drop(things_of(&facade, &format!("{user}-{find}")).list().unwrap()));
            });
        });
    }
    stand(&facade, "W1", "ann", || {
        by_map(&facade, || drop(things_of(&facade, "ann").list().unwrap()));
    });
    let strike = || {
        thing(&facade, "nobody's", "nobody");
        let mut value = facade.make_value(THING).unwrap();
        value.set("thingId", text("nobody's"));
        value.delete(&facade).unwrap();
    };
    strike();
    task(&facade, "K1", "Open");
    assert_eq!(said(&facade), []);
    strike();
    watches.answer_asks(&facade);
    strike();
    assert_eq!(said(&facade), of_list("W1"));
}

/// The lists of a watch are in the share of its user, as those of their pages, and one that is left out is not told of.
#[test]
fn the_lists_of_a_watch_count_for_its_user() {
    let facade = open();
    let watches = facade.watches();
    limited(watches, r#"max-tab-lists="1""#);
    stand(&facade, "W1", "ann", || {
        open_tasks(&facade);
        filtered(&facade, TASK, Some(Condition::equals("statusId", text("Done"))), None);
    });
    let stats = watches.stats();
    assert_eq!((stats.lists, stats.of_lists.left_out), (1, 1));
    assert!(watches.missing(&tab("ann", "ann"), &["main".into()]).len() == 1);
    let rows = find(&facade, TASK).list().unwrap();
    assert!(HeldLists::default().is_empty() && rows.is_empty());
}
