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
//! News that wait for what their user's filters were made of, while others write rows that may be of it all the time.

use super::super::super::tabs::LAST_END;
use super::super::super::{Live, Stats};
use super::super::{create, limited, live, open, part, session, tab, text, THING};
use super::grounds::{by_map, by_map_of, own_page, thing, things_of};
use super::{change_task, find, nobody, page, read_page, task, told, TASK};
use crate::entity::EntityFacade;
use crate::transaction::TransactionAttribute;

fn world() -> EntityFacade {
    let facade = open();
    limited(facade.watches(), r#"max-records="4000000" max-user-percent="100""#);
    facade
}

/// A row that is nobody's comes and goes, and the write says only its key: it may be of every find of a map.
pub(super) fn strike(facade: &EntityFacade) {
    thing(facade, "nobody's", "nobody");
    let mut value = facade.make_value(THING).unwrap();
    value.set("thingId", text("nobody's"));
    value.delete(facade).unwrap();
}

/// The thing `id` is gone, and with it a right: read and deleted in one transaction, so it concerns only the finds that had it.
pub(super) fn take_away(facade: &EntityFacade, id: &str) {
    let tx = facade.transactions_for(THING).unwrap();
    let of_it = find(facade, THING).eq("thingId", text(id)).use_cache(false);
    let gone = tx.run(TransactionAttribute::ForceNew, None, || {
        of_it.one()?.unwrap().delete(facade)
    });
    gone.unwrap();
}

/// Read the task `id`, which the page shows then.
fn read(facade: &EntityFacade, id: &str) {
    let row = find(facade, TASK).eq("taskId", text(id)).use_cache(false);
    assert!(row.one().unwrap().is_some());
}

/// What a map reads that makes `count` finds of `user`.
fn finds(facade: &EntityFacade, user: &str, count: usize) {
    for at in 0..count {
        drop(things_of(facade, &format!("{user}-{at}")).list().unwrap());
    }
}

/// Pages of others, with a list of their own and ten finds each.
fn others(facade: &EntityFacade, finds_of_all: usize) {
    for at in 0..finds_of_all / 10 {
        let user: &'static str = format!("u{at}").leak();
        page(facade, user, || by_map_of(facade, user, || finds(facade, user, 10)));
    }
}

fn of_lists(facade: &EntityFacade) -> super::super::super::ListCounters {
    let stats: Stats = facade.watches().stats();
    stats.of_lists
}

/// The turns of the host until `user` is told, with a write before each half of a turn that puts all finds in doubt.
fn turns_until_told(facade: &EntityFacade, user: &str, most: usize) -> usize {
    for turn in 0..most {
        strike(facade);
        if told(facade).contains(&user.to_string()) {
            return turn;
        }
        strike(facade);
        facade.watches().answer_asks(facade);
    }
    most
}

/// However many finds of others are in doubt, and however often: each find of the page is asked for once for its news.
#[test]
fn news_wait_for_one_answer_of_each_find() {
    for (of_others, own) in [(1_000, 10), (1_000, 40), (3_000, 10)] {
        let facade = world();
        others(&facade, of_others);
        page(&facade, "ann", || by_map(&facade, || finds(&facade, "ann", own)));
        strike(&facade);
        task(&facade, "K1", "Open");
        let turns = turns_until_told(&facade, "ann", 20);
        assert_eq!(turns, 1, "with {own} finds of her own among {of_others}");
        assert_eq!(of_lists(&facade).late, 0);
    }

    // a row of the list of everybody: who is told first need not wait for all the finds of the others
    let facade = world();
    for at in 0..50 {
        let user: &'static str = format!("u{at}").leak();
        page(&facade, user, || by_map(&facade, || finds(&facade, user, 10)));
    }
    strike(&facade);
    task(&facade, "K1", "Open");
    let mut counts = Vec::new();
    while counts.iter().sum::<usize>() < 50 {
        assert!(counts.len() < 10, "{counts:?}");
        counts.push(told(&facade).len());
        strike(&facade);
        facade.watches().answer_asks(&facade);
    }
    assert_eq!(
        counts[..2],
        [0, 7],
        "a quarter of the turn is for finds that nobody waits for: {counts:?}"
    );
}

/// A page of which something changes all the time hears of it all the time, as the news that come do not hold up those that
/// wait.
#[test]
fn news_that_go_on_do_not_put_off_the_first() {
    let facade = world();
    task(&facade, "K1", "Open");
    page(&facade, "ann", || {
        by_map(&facade, || finds(&facade, "ann", 10));
        read(&facade, "K1");
    });
    let watches = facade.watches();
    let mut count = 0;
    for turn in 0..10 {
        strike(&facade);
        change_task(&facade, "K1", "label", text(&format!("label {turn}")));
        count += usize::from(!watches.take_news().is_empty());
        strike(&facade);
        watches.answer_asks(&facade);
    }
    assert_eq!(count, 9, "with each turn what was written in the one before");
}

/// The filter of ann is made of two finds. What was written while she had both rights she is told of, also when one of them is
/// taken away before the news go out; of what is written after that nothing.
#[test]
fn news_are_judged_by_the_rights_at_their_commit() {
    let facade = world();
    let watches = facade.watches();
    let page_of_two = || {
        page(&facade, "ann", || {
            by_map(&facade, || {
                drop(things_of(&facade, "ann-0").list().unwrap());
                drop(things_of(&facade, "ann-1").list().unwrap());
            });
        });
    };
    let said = || {
        let news = watches.take_news();
        news.iter()
            .map(|news| (news.scopes[0].changed, news.scopes[0].lapsed))
            .collect::<Vec<_>>()
    };
    let nothing: Vec<(bool, bool)> = Vec::new();

    thing(&facade, "R0", "ann-0");
    thing(&facade, "R1", "ann-1");
    page_of_two();
    strike(&facade);
    task(&facade, "K1", "Open");
    assert_eq!(said(), nothing, "both are in doubt");
    watches.answer_asks(&facade);
    take_away(&facade, "R0");
    assert_eq!(said(), [(true, false)], "she had them when it was written");
    // and nothing by the old filter after that
    task(&facade, "K2", "Open");
    assert_eq!(said(), nothing);
    watches.answer_asks(&facade);
    assert_eq!(said(), nothing);

    // taken away before the commit, and asked for after it; also when the other was asked for before
    for (first, id) in [("R0", "K3"), ("R1", "K4")] {
        let facade = world();
        let watches = facade.watches();
        thing(&facade, "R0", "ann-0");
        thing(&facade, "R1", "ann-1");
        page(&facade, "ann", || by_map(&facade, || finds(&facade, "ann", 2)));
        strike(&facade);
        take_away(&facade, first);
        task(&facade, id, "Open");
        for _ in 0..4 {
            let news = watches.take_news();
            assert!(
                news.iter().all(|news| !news.scopes[0].changed),
                "{news:?} without {first}"
            );
            strike(&facade);
            watches.answer_asks(&facade);
        }
    }
}

/// Of one page of two finds each is asked for in another turn, and the first is taken away between them: the row was written
/// after that, so its news find both answers after their commit, and the first is another one.
#[test]
fn an_answer_from_before_the_commit_does_not_count() {
    let facade = world();
    let watches = facade.watches();
    limited(
        watches,
        r#"max-records="4000000" max-user-percent="100" max-turn-asks="1""#,
    );
    thing(&facade, "R0", "ann-0");
    thing(&facade, "R1", "ann-1");
    page(&facade, "ann", || by_map(&facade, || finds(&facade, "ann", 2)));
    strike(&facade);
    task(&facade, "K1", "Open");
    assert_eq!(told(&facade), nobody());
    watches.answer_asks(&facade);
    // one of them is confirmed; now both are taken away, and another row is written
    take_away(&facade, "R0");
    take_away(&facade, "R1");
    task(&facade, "K2", "Open");
    for _ in 0..6 {
        assert_eq!(told(&facade), nobody());
        strike(&facade);
        watches.answer_asks(&facade);
    }
}

/// One who has very many pages of which something changes in each turn does not keep the news of another waiting, nor the pages
/// of a third, that nothing is to be said of, from being ended.
#[test]
fn nobody_waits_for_the_news_of_one_with_many_pages() {
    let facade = world();
    let watches = facade.watches();
    let of_no_list = [("taskId", text("K9")), ("thingId", text("T9"))];
    create(&facade, TASK, &of_no_list);
    for at in 0..20 {
        let seen = read_page(&facade, "mallory", || {
            by_map(&facade, || finds(&facade, &format!("mallory{at}"), 50));
            read(&facade, "K9");
        });
        let key = tab("mallory", &format!("t{at}"));
        assert!(watches.register(part(&key, "main", 1), seen));
        let shown: Live = live(&[("main", 1)], 1);
        watches.show(key, session("s2"), 5_000 + at, shown);
    }
    let stir = |turn: usize| {
        change_task(&facade, "K9", "label", text(&format!("label {turn}")));
        strike(&facade);
    };
    // the clock goes on by minutes, as a page is told to be read again at some moment of one
    let taken = |users: &mut Vec<String>, turn: usize| {
        let news = watches.take_news_after(turn as u64 * 2 * LAST_END);
        users.extend(news.iter().map(|news| news.user.to_string()));
    };
    let mut users = Vec::new();
    for turn in 0..5 {
        stir(turn);
        taken(&mut users, turn);
        watches.answer_asks(&facade);
    }
    page(&facade, "ann", || by_map(&facade, || finds(&facade, "ann", 20)));
    thing(&facade, "T-bob", "bob");
    page(&facade, "bob", || {
        by_map_of(&facade, "T8", || drop(things_of(&facade, "bob").list().unwrap()))
    });
    users.clear();
    take_away(&facade, "T-bob");
    task(&facade, "K1", "Open");
    let mut after = [0, 0];
    for turn in 5..25 {
        stir(turn);
        taken(&mut users, turn);
        for (user, after) in ["ann", "bob"].iter().zip(&mut after) {
            if *after == 0 && users.contains(&(*user).to_string()) {
                *after = turn - 4;
            }
        }
        watches.answer_asks(&facade);
    }
    let [ann, bob] = after;
    assert!((1..=3).contains(&ann), "ann is told in turn {ann}");
    // a quarter of each turn is for what nobody waits for
    assert!((1..=15).contains(&bob), "bob is told in turn {bob}");
}

/// News that wait for long are counted, each once.
#[test]
fn news_that_wait_for_long_are_counted() {
    let facade = world();
    let watches = facade.watches();
    page(&facade, "ann", || by_map(&facade, || finds(&facade, "ann", 2)));
    strike(&facade);
    task(&facade, "K1", "Open");
    let late = |millis: u64| {
        assert!(watches.take_news_after(millis).is_empty());
        of_lists(&facade).late
    };
    assert_eq!([late(0), late(4_000), late(6_000), late(9_000)], [0, 0, 1, 1]);
    watches.answer_asks(&facade);
    assert_eq!(told(&facade), ["ann"]);
}

/// The watches of a part go while its news wait. Nobody can say any more whether its user may hear of them, so they hear only
/// that it is to be read again.
#[test]
fn news_of_a_part_that_lost_its_watches_are_not_told() {
    // their time is up
    let facade = open();
    let watches = facade.watches();
    thing(&facade, "T-ann", "ann");
    own_page(&facade, "ann");
    take_away(&facade, "T-ann");
    task(&facade, "K1", "Open");
    watches.sweep_at(super::super::super::now() + 16 * 60_000);
    assert_eq!((watches.stats().tabs, watches.stats().lists), (1, 0));
    assert!(watches.take_news().is_empty());

    // or they are over a limit
    let facade = open();
    let watches = facade.watches();
    limited(watches, r#"max-records="2000" max-user-percent="10""#);
    thing(&facade, "T-ann", "ann");
    own_page(&facade, "ann");
    take_away(&facade, "T-ann");
    task(&facade, "K1", "Open");
    assert_eq!(told(&facade), nobody());
    // she opens another page, and with that the first is over her limit
    let seen = watches.seen_now((0..200).map(|at| (at, watches.number(THING))).collect(), Vec::new());
    let key = tab("ann", "other");
    assert!(watches.register(part(&key, "main", 1), seen));
    assert_eq!(watches.stats().counters.evicted, 1);
    let news = watches.take_news();
    let scopes: Vec<_> = news.iter().flat_map(|news| &news.scopes).collect();
    assert!(
        scopes.len() == 1 && scopes[0].lapsed && !scopes[0].changed,
        "{scopes:?}"
    );
}
