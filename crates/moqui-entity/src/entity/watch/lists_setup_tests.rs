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
//! What a service reads to fill the context of a user, with what the maps of their filters name: a page rests on it, and those rows
//! are no records of the page.

use std::time::Duration;

use moqui_db::sql::Condition;
use moqui_lib::object::Value;

use super::super::super::tabs::LAST_END;
use super::super::super::{grounds, now, read};
use super::super::{create, relabel, text, THING};
use super::grounds::{thing, things_of};
use super::{ended, filtered, find, news_within_a_minute, open, page, read_page, show, task, told, TASK};
use crate::entity::EntityFacade;
use crate::hooks::viewer::without_authz;

/// A page whose setup reads what `reads` does, with a list of the tasks of T1 by a filter that names what it found.
fn page_after(facade: &EntityFacade, user: &'static str, reads: impl FnOnce()) {
    page(facade, user, || {
        without_authz(|| {
            let setup = read::begin_setup().unwrap();
            reads();
            setup.end();
        });
        filtered(facade, TASK, None, Some(Condition::equals("thingId", text("T1"))));
    });
}

/// Every thing with its owner, as the facilities are read, whose they are.
fn all_things(facade: &EntityFacade) {
    let all = find(facade, THING).use_cache(false);
    drop(all.select_field("thingId").select_field("ownerId").list().unwrap());
}

fn own_again(facade: &EntityFacade, id: &str, owner: &str) {
    let mut thing = find(facade, THING).eq("thingId", text(id)).one().unwrap().unwrap();
    thing.set("ownerId", text(owner));
    thing.update(facade).unwrap();
}

#[test]
fn what_a_setup_reads_is_no_record_of_the_page_and_the_page_rests_on_it() {
    let facade = open();
    let watches = facade.watches();
    thing(&facade, "T1", "ann");
    thing(&facade, "T2", "bob");
    page_after(&facade, "ann", || all_things(&facade));

    // what the setup does not read of a row is nothing to the page
    relabel(&facade, "T1", "another name");
    relabel(&facade, "T2", "another name");
    assert!(!watches.asks_wait());
    assert!(news_within_a_minute(&facade).is_empty());
    task(&facade, "K1", "Open");
    watches.answer_asks(&facade);
    assert_eq!(told(&facade), ["ann"], "its list goes on");

    // another owner, one more and one less: each time it is read again, and by the old filter nothing is told
    let changes: [(&str, &dyn Fn()); 3] = [
        ("another owner", &|| own_again(&facade, "T1", "bob")),
        ("one more", &|| thing(&facade, "T3", "ann")),
        ("one less", &|| {
            find(&facade, THING).eq("thingId", text("T3")).delete_all().unwrap();
        }),
    ];
    for (at, (what, change)) in changes.into_iter().enumerate() {
        let user = ["u1", "u2", "u3"][at];
        page_after(&facade, user, || all_things(&facade));
        change();
        task(&facade, &format!("L{at}"), "Open");
        assert!(
            !told(&facade).contains(&user.to_string()),
            "{what}: it is not known yet"
        );
        watches.answer_asks(&facade);
        assert!(ended(&facade).contains(&user.to_string()), "{what}");
    }
}

/// A row that the user's own authorization gave is shown by the page perhaps, so it is a record of it as before.
#[test]
fn what_a_setup_was_given_stays_a_record_of_the_page() {
    let facade = open();
    thing(&facade, "T1", "ann");
    page(&facade, "ann", || {
        let setup = read::begin_setup().unwrap();
        drop(things_of(&facade, "ann").list().unwrap());
        setup.end();
    });
    relabel(&facade, "T1", "another name");
    assert_eq!(told(&facade), ["ann"]);
}

/// A record that the page reads by a find of its own is told of, whether that is before the setup or after it.
#[test]
fn a_record_that_the_page_reads_too_is_told_of() {
    let facade = open();
    thing(&facade, "T1", "ann");
    let shown = || drop(find(&facade, THING).eq("thingId", text("T1")).one().unwrap());
    let setup = || {
        without_authz(|| {
            let setup = read::begin_setup().unwrap();
            all_things(&facade);
            setup.end();
        });
    };
    page(&facade, "ann", || {
        shown();
        setup();
    });
    page(&facade, "bob", || {
        setup();
        shown();
    });
    relabel(&facade, "T1", "another name");
    assert_eq!(told(&facade), ["ann", "bob"]);
}

/// A setup that is called where the reads of the page are left out, as when its app is asked whether a record is shown: what the
/// page read before that is still a record of it.
#[test]
fn a_setup_while_reads_are_left_out_drops_no_record() {
    let facade = open();
    thing(&facade, "T1", "ann");
    thing(&facade, "T2", "ann");
    let one = |id: &str| drop(find(&facade, THING).eq("thingId", text(id)).one().unwrap());
    page(&facade, "ann", || {
        without_authz(|| {
            one("T1");
            let _paused = read::pause();
            let setup = read::begin_setup();
            one("T2");
            assert!(setup.is_none());
        });
    });
    relabel(&facade, "T2", "another name");
    assert!(told(&facade).is_empty(), "it was left out");
    relabel(&facade, "T1", "another name");
    assert_eq!(told(&facade), ["ann"]);
}

/// Rows that are sorted out by their dates after a find, as those of a cached one: the find answers the same when a date comes, and
/// the page holds until then. Of two dates the first counts, and one page's is not another's.
#[test]
fn a_date_that_comes_ends_the_page_whose_find_does_not_go_by_it() {
    let facade = open();
    let watches = facade.watches();
    let after = |millis: i64| jiff::Timestamp::now().as_millisecond() + millis;
    let page_until = |user: &'static str, dates: &[i64]| {
        page_after(&facade, user, || {
            all_things(&facade);
            dates.iter().for_each(|date| grounds::goes_by_date(*date));
        });
    };
    page_until("ann", &[after(60_000), after(300)]);
    page_until("bob", &[after(60_000)]);
    page_until("cid", &[]);
    task(&facade, "K1", "Open");
    assert_eq!(told(&facade), ["ann", "bob", "cid"], "no date has come");
    page_until("ann", &[after(60_000), after(300)]);
    page_until("bob", &[after(60_000)]);
    std::thread::sleep(Duration::from_millis(310));
    task(&facade, "K2", "Open");
    assert!(!watches.asks_wait(), "nothing is asked for it");
    let mut news = watches.take_news();
    news.extend(news_within_a_minute(&facade));
    let of = |user: &str| news.iter().find(|news| &*news.user == user).map(|news| &news.scopes[0]);
    assert!(of("ann").unwrap().lapsed && !of("ann").unwrap().changed, "{news:?}");
    assert!(of("bob").unwrap().changed && !of("bob").unwrap().lapsed, "{news:?}");
}

/// What cannot be followed is as it was before setups were: the rows are records of the page, it looks by the clock for those that
/// come, and its lists are held.
#[test]
fn a_setup_that_is_not_followed_leaves_its_rows_as_records() {
    let facade = open();
    let watches = facade.watches();
    thing(&facade, "T1", "ann");
    let reads: [(&str, &dyn Fn()); 3] = [
        ("an iterator", &|| drop(things_of(&facade, "ann").iterator().unwrap())),
        ("very many finds", &|| {
            for at in 0..70 {
                things_of(&facade, &format!("n{at}")).list().unwrap();
            }
        }),
        ("a setup that failed", &|| ()),
    ];
    for (what, read) in reads {
        let counted = watches.lists_without_authz().len();
        let seen = read_page(&facade, "ann", || {
            without_authz(|| {
                let setup = read::begin_setup().unwrap();
                all_things(&facade);
                read();
                if what != "a setup that failed" {
                    setup.end();
                }
            });
            filtered(&facade, TASK, None, None);
        });
        assert_eq!((seen.lists.len(), seen.unheld), (1, true), "{what}");
        assert!(watches.lists_without_authz().len() >= counted.max(1), "{what}");
        show(&facade, "ann", seen);
        relabel(&facade, "T1", what);
        assert_eq!(told(&facade), ["ann"], "{what}");
    }
}

/// An employment that ends by its date, with no write: the page is read again as soon as something is to be told, and is told nothing
/// by the old filter.
#[test]
fn a_right_that_ends_by_its_date_ends_the_page_at_the_next_news() {
    let facade = open();
    let watches = facade.watches();
    let until = jiff::Timestamp::now() + jiff::SignedDuration::from_millis(300);
    create(
        &facade,
        TASK,
        &[("taskId", text("K0")), ("fromDate", Value::Timestamp(until))],
    );
    page_after(&facade, "ann", || {
        let ends = Condition::greater("fromDate", Value::Timestamp(jiff::Timestamp::now()));
        drop(
            find(&facade, TASK)
                .condition(ends)
                .select_field("taskId")
                .list()
                .unwrap(),
        );
    });
    std::thread::sleep(Duration::from_millis(310));
    let later = now() + 61_000;
    assert!(watches.take_news_at(later).is_empty());
    task(&facade, "K1", "Open");
    assert!(watches.take_news_at(later).is_empty(), "it is asked for first");
    watches.answer_asks(&facade);
    let mut news = watches.take_news_at(later);
    news.extend(watches.take_news_at(later + LAST_END + 1));
    assert!(
        news.len() == 1 && news[0].scopes.iter().all(|scope| scope.lapsed && !scope.changed),
        "{news:?}"
    );
}
