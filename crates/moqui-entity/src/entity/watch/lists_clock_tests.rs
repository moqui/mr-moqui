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

//! Lists that are not held, which the page of a tab looks at by the clock: which parts have one, and that nothing which is
//! written moves the time of a look.

use std::sync::Arc;

use moqui_db::sql::Condition;

use super::super::super::now;
use super::super::super::read::{self, pause_lists, Listed};
use super::super::{create, limited, live, part, session, tab, text, LINE, THING};
use super::grounds::{by_map, thing, things_of};
use super::groups::TASK_SUM;
use super::waits::strike;
use super::{change_task, ended, filtered, find, nobody, open, open_tasks, page, read_page, show, task};
use super::{through_thing, told, TASK};
use crate::entity::EntityFacade;
use crate::hooks::viewer::without_authz;

const BUSY: &str = "moqui.test.WatchBusyThing";
const KIND: &str = "moqui.test.WatchKind";
/// Three quarters of the two minutes, in milliseconds: the soonest that a client looks again.
const SOONEST: u64 = 90_000;

fn unheld(facade: &EntityFacade, user: &str) -> Vec<Arc<str>> {
    facade.watches().unheld(&tab(user, user))
}

#[test]
fn a_part_with_a_list_that_is_not_held_is_looked_at_by_the_clock() {
    let facade = open();
    let watches = facade.watches();
    task(&facade, "K1", "Open");
    let main = [Arc::from("main")];
    let none: [Arc<str>; 0] = [];

    page(&facade, "ann", || without_authz(|| open_tasks(&facade)));
    assert_eq!(unheld(&facade, "ann"), main, "read without her authorization");
    page(&facade, "ann", || open_tasks(&facade));
    assert_eq!(
        unheld(&facade, "ann"),
        none,
        "it goes with the next load, which has only one that is held"
    );
    page(&facade, "ann", || drop(find(&facade, BUSY).use_cache(false).list()));
    assert_eq!(unheld(&facade, "ann"), main, "not followed");
    page(&facade, "ann", || open_tasks(&facade));
    // as a nearest find says it before its query
    page(&facade, "ann", || read::not_followed(&facade, TASK));
    assert_eq!(unheld(&facade, "ann"), main, "nor is a nearest find");

    // what is no list, one of what is not watched at all, and one that is read for a write
    page(&facade, "ann", || {
        without_authz(|| {
            find(&facade, TASK).eq("taskId", text("K1")).one().unwrap();
            find(&facade, TASK).use_cache(false).count().unwrap();
            find(&facade, KIND).list().unwrap();
            let _paused = pause_lists();
            open_tasks(&facade);
        });
    });
    assert_eq!(unheld(&facade, "ann"), none);

    // past a limit: of the tab, over all of its parts, and with no list held at all
    limited(watches, r#"max-tab-lists="1""#);
    page(&facade, "ann", || open_tasks(&facade));
    assert_eq!(unheld(&facade, "ann"), none);
    let more = read_page(&facade, "ann", || filtered(&facade, TASK, None, None));
    assert!(watches.register(part(&tab("ann", "ann"), "side", 2), more));
    assert_eq!(unheld(&facade, "ann"), [Arc::from("side")]);
    limited(watches, r#"max-tab-lists="0""#);
    page(&facade, "bob", || {
        find(&facade, KIND).list().unwrap();
        let _paused = pause_lists();
        open_tasks(&facade);
    });
    assert_eq!(unheld(&facade, "bob"), none);
    page(&facade, "bob", || open_tasks(&facade));
    assert_eq!(unheld(&facade, "bob"), main);

    // the conf says how often, and may say never
    let seconds = |attributes: &str| {
        limited(watches, attributes);
        watches.settings().unheld_look_seconds
    };
    assert_eq!(seconds(r#"unheld-look-seconds="5""#), 30);
    assert_eq!(seconds(""), 120);
    assert_eq!(unheld(&facade, "bob"), main);
    assert_eq!(seconds(r#"unheld-look-seconds="0""#), 0);
    assert_eq!(unheld(&facade, "bob"), none);
    let key = tab("bob", "bob");
    assert!(!watches.may_check_at(&key, "main", now() + 2 * SOONEST));
}

/// A list with a sum in it is held, and a user with a filter is told of its other rows alone: nothing says whether they may see
/// a row of the sum. So their page looks by the clock, also where another page held the list first.
#[test]
fn a_list_of_a_sum_is_looked_at_too_for_a_user_with_a_filter() {
    let facade = open();
    thing(&facade, "T1", "ann");
    task(&facade, "K1", "Open");
    let shows = |members: &[&str], filter: Option<Condition>| {
        let listed = Listed {
            name: TASK_SUM,
            own: None,
            filter,
            order: Vec::new(),
            distinct: None,
            members: Some(members.iter().map(ToString::to_string).collect()),
            behind: false,
        };
        page(&facade, "ann", || read::show_list(read::list(&facade, listed)));
    };
    let answered = || {
        while facade.watches().asks_wait() {
            facade.watches().answer_asks(&facade);
        }
        told(&facade)
    };
    let line = |id: &str| {
        let row = [("thingId", text("T1")), ("lineId", text(id)), ("note", text("one"))];
        create(&facade, LINE, &row);
        answered()
    };
    let hers = || Some(through_thing(&facade, "ann"));
    let main = [Arc::from("main")];
    let none: [Arc<str>; 0] = [];

    let with_sum = ["TSK", "THG", "CNT"];
    for _ in 0..2 {
        shows(&with_sum, hers());
        assert_eq!(facade.watches().stats().lists, 1);
        assert_eq!(unheld(&facade, "ann"), main);
    }
    assert_eq!(line("L1"), nobody());
    task(&facade, "K2", "Open");
    assert_eq!(answered(), ["ann"], "a row that names itself");

    shows(&with_sum, None);
    assert_eq!(unheld(&facade, "ann"), none, "no filter");
    assert_eq!(line("L2"), ["ann"]);
    shows(&["TSK", "THG"], hers());
    assert_eq!(unheld(&facade, "ann"), none, "the sum is not read");
}

/// The member that has the tab's socket hears that a list of the part is not held.
#[test]
fn a_part_that_another_member_rendered_says_so_too() {
    let facade = open();
    let seen = read_page(&facade, "ann", || without_authz(|| open_tasks(&facade)));
    assert!(seen.is_unheld());
    let sent = facade.watches().seen_elsewhere(Vec::new(), Vec::new(), 0);
    show(&facade, "ann", sent.or_unheld(seen.is_unheld()));
    assert_eq!(unheld(&facade, "ann"), [Arc::from("main")]);
}

/// A row that comes into a list that is not held may be one that the user may not see: their tab is told nothing, and the time
/// from which a look is the server's doing is that of a tab whose list no row came into.
#[test]
fn what_is_written_moves_no_look() {
    let facade = open();
    let watches = facade.watches();
    let before = now();
    page(&facade, "ann", || without_authz(|| open_tasks(&facade)));
    page(&facade, "bob", || {
        without_authz(|| drop(find(&facade, THING).list().unwrap()))
    });
    let after = now();
    task(&facade, "K1", "Open");
    assert!(!watches.asks_wait());
    assert_eq!(told(&facade), nobody());
    assert!(watches.take_news_after(60_001).is_empty());
    let counts = watches.stats().of_lists;
    assert_eq!((counts.asked, counts.silent, counts.clock_looks), (0, 0, 0));
    for user in ["ann", "bob"] {
        let key = tab(user, user);
        assert_eq!(unheld(&facade, user), [Arc::from("main")], "{user}");
        assert!(!watches.may_check_at(&key, "main", before + SOONEST - 1), "{user}");
        assert!(watches.may_check_at(&key, "main", after + SOONEST), "{user}");
    }
    assert_eq!(watches.stats().of_lists.clock_looks, 2);
}

/// A look by the clock leaves what is another in a record to the news of it, so news that wait as it registers its page anew
/// stay; where what the page was read by is another by then, it is to be read again and that is all that is said.
#[test]
fn a_look_by_the_clock_takes_no_news_away() {
    let facade = open();
    let watches = facade.watches();
    task(&facade, "K1", "Open");
    let key = tab("ann", "ann");
    let look = |load: u64| {
        let seen = read_page(&facade, "ann", || without_authz(|| open_tasks(&facade)));
        assert!(watches.register(part(&key, "main", load), seen));
    };
    page(&facade, "ann", || without_authz(|| open_tasks(&facade)));
    change_task(&facade, "K1", "label", text("two"));
    look(2);
    let news = watches.take_news();
    assert_eq!(news.len(), 1);
    assert!(news[0].scopes[0].changed && news[0].scopes[0].load == 1, "{news:?}");

    change_task(&facade, "K1", "label", text("three"));
    watches.rights_moved(Some(&[Arc::from("ann")]));
    look(3);
    assert_eq!(ended(&facade), ["ann"]);
}

/// So with news that wait until the database says whether the filter of their user is another one now: when it has said so by
/// then they are told, else the page is to be read again.
#[test]
fn a_look_by_the_clock_keeps_news_that_wait() {
    let facade = open();
    let watches = facade.watches();
    task(&facade, "K1", "Open");
    for (user, is_answered) in [("ann", true), ("bob", false)] {
        let body = || {
            by_map(&facade, || drop(things_of(&facade, user).list().unwrap()));
            without_authz(|| open_tasks(&facade));
        };
        page(&facade, user, body);
        drop(watches.take_news());
        strike(&facade);
        change_task(&facade, "K1", "label", text(user));
        assert_eq!(told(&facade), nobody(), "they wait");
        if is_answered {
            watches.answer_asks(&facade);
        }
        let seen = read_page(&facade, user, body);
        assert!(watches.register(part(&tab(user, user), "main", 2), seen));
        if is_answered {
            assert_eq!(told(&facade), [user]);
        } else {
            watches.answer_asks(&facade);
            assert_eq!(ended(&facade), [user]);
        }
    }
}

/// A look by the clock and one after it are no requests of the user's, and any other is. What the tab was told of is counted as
/// that.
#[test]
fn a_look_by_the_clock_is_the_servers_doing() {
    let facade = open();
    let watches = facade.watches();
    task(&facade, "K1", "Open");
    let key = tab("ann", "ann");
    let load = |load: u64| {
        let seen = read_page(&facade, "ann", || without_authz(|| open_tasks(&facade)));
        assert!(watches.register(part(&key, "main", load), seen));
        watches.show(key.clone(), session("s1"), 1, live(&[("main", load)], load));
    };
    let looks = || watches.stats().of_lists.clock_looks;
    load(1);
    let start = now();
    let may = |at: u64| watches.may_check_at(&key, "main", start + at);
    assert!(!may(1_000), "too soon");
    assert!(may(SOONEST) && may(SOONEST + 1));
    assert!(!may(SOONEST + 2), "one more, and no third");
    assert_eq!(looks(), 1);
    // one that nothing came of begins a period all the same
    assert!(!may(2 * SOONEST - 1));
    assert!(may(2 * SOONEST));
    assert_eq!(looks(), 2);

    load(2);
    change_task(&facade, "K1", "label", text("two"));
    assert_eq!(told(&facade), ["ann"], "a row that the page shows");
    let late = now() + SOONEST;
    assert!(watches.may_check_at(&key, "main", late));
    assert_eq!(looks(), 2, "it was told to look");
    assert!(
        !watches.may_check_at(&tab("bob", "ann"), "main", late),
        "another user's"
    );

    // a part whose lists are held has no looks of the kind
    let seen = read_page(&facade, "ann", || open_tasks(&facade));
    assert!(watches.register(part(&key, "main", 3), seen));
    let late = now() + 2 * SOONEST;
    assert!(watches.may_check_at(&key, "main", late), "the one more that was left");
    assert!(!watches.may_check_at(&key, "main", late));
    assert_eq!(looks(), 2);
}
