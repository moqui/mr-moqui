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
//! Pages whose tab has its socket on another member of a cluster than the one that rendered them: two facades over one database,
//! which say to each other what the members do.

use std::collections::BTreeSet;
use std::sync::Arc;

use moqui_db::sql::Condition;
use moqui_lib::object::Value;
use moqui_lib::sync::lock;
use moqui_vault::keys::Key32;

use super::super::super::read::Seen;
use super::super::super::tabs::LAST_END;
use super::super::super::{now, AwayNews, AwayPart, HashKey, Origin, Renderer, ScopeNews, TabNews};
use super::super::{create, limited, live, open_members, part, session, tab, text, THING};
use super::grounds::{by_map, thing, things_of};
use super::{change_task, filtered, nobody, open_tasks, page, read_page, task, told, TASK};
use crate::entity::EntityFacade;
use crate::hooks::viewer::as_writer;

const SOCKET: &str = "socket";
const RENDERER: &str = "renderer";

/// The members, by what they are to the tabs.
pub(super) struct Members {
    pub(super) socket: Arc<EntityFacade>,
    pub(super) renderer: Arc<EntityFacade>,
}

fn run(number: u32) -> Renderer {
    Renderer {
        member: Arc::from(RENDERER),
        run: Arc::from(number.to_string()),
    }
}

pub(super) fn members() -> Members {
    let [socket, renderer] = open_members("").map(Arc::new);
    for facade in [&socket, &renderer] {
        let watches = facade.watches();
        assert!(watches.set_hash_key(HashKey::of_secret(b"one cluster")));
        watches.set_seal_key(Key32::from_bytes([7; 32]));
        watches.among_others(true);
        // for as long as the test runs, as the word of a member with tabs has it
        std::mem::forget(watches.take_interest());
        watches.share(true);
    }
    Members { socket, renderer }
}

impl Members {
    /// The page of `user` is rendered: its lists stay where that is, and its records go to the member with the socket.
    pub(super) fn render(&self, user: &'static str, load: u64, body: impl FnOnce()) {
        let sent = self.rendered(user, load, body);
        self.arrives(user, load, sent);
    }

    /// The first half: what is sent, as the records it read and whether lists of it are held.
    fn rendered(&self, user: &'static str, load: u64, body: impl FnOnce()) -> (Vec<(u64, u32)>, bool) {
        self.keep(user, load, read_page(&self.renderer, user, body))
    }

    /// So of what a render read.
    pub(super) fn take(&self, user: &str, load: u64, seen: Seen) {
        let sent = self.keep(user, load, seen);
        self.arrives(user, load, sent);
    }

    fn keep(&self, user: &str, load: u64, mut seen: Seen) -> (Vec<(u64, u32)>, bool) {
        let watches = self.renderer.watches();
        let lists = seen.split_lists();
        let holds = watches.register_for(SOCKET, part(&tab(user, user), "main", load), lists);
        (seen.records().to_vec(), holds)
    }

    fn arrives(&self, user: &str, load: u64, (records, holds): (Vec<(u64, u32)>, bool)) {
        let watches = self.socket.watches();
        let entity = |number: u32| watches.number(&self.renderer.watches().name(number));
        let records = records.into_iter().map(|(key, number)| (key, entity(number)));
        let seen = watches.seen_elsewhere(records.collect(), Vec::new(), 0);
        let part = part(&tab(user, user), "main", load);
        if holds {
            watches.register_from(run(1), part, seen);
        } else {
            watches.register(part, seen);
        }
    }

    /// The tab of `user` says over its socket that it shows this load. Answers whether it is to read it again.
    pub(super) fn shows(&self, user: &str, load: u64) -> bool {
        let socket = user.bytes().fold(1, |socket, byte| socket * 31 + u64::from(byte));
        let live = live(&[("main", load)], load);
        let missing = self.socket.watches().show(tab(user, user), session("s1"), socket, live);
        !missing.is_empty()
    }

    fn open(&self, user: &'static str, body: impl FnOnce()) {
        self.talk();
        self.shows(user, 1);
        self.render(user, 1, body);
        assert!(!self.shows(user, 1));
        // of its records those are told once more that were written a moment ago
        drop(self.socket.watches().take_news());
    }

    /// What each member wrote and what the lists of its pages go by is said to the other.
    pub(super) fn talk(&self) {
        for (from, name, to) in [
            (&self.socket, SOCKET, &self.renderer),
            (&self.renderer, RENDERER, &self.socket),
        ] {
            if let Some(wants) = from.watches().wants(false) {
                to.watches().wanted_by(to, name, wants);
            }
        }
        for (from, to) in [(&self.socket, &self.renderer), (&self.renderer, &self.socket)] {
            if let Some(shared) = from.watches().take_shared(true) {
                to.watches().receive(to, &shared);
            }
        }
    }

    pub(super) fn settle(&self) {
        self.talk();
        lock(&self.renderer.watches().lists.said).settle();
    }

    /// A turn of each at `at`, with the database asked for what is open. Answers what the tabs are told.
    pub(super) fn news_at(&self, at: u64) -> Vec<TabNews> {
        self.talk();
        while self.renderer.watches().asks_wait() {
            self.renderer.watches().answer_asks(&self.renderer);
        }
        self.turn_at(at)
    }

    /// So with what the database said already.
    pub(super) fn turn_at(&self, at: u64) -> Vec<TabNews> {
        assert!(
            self.renderer.watches().take_news_at(at).is_empty(),
            "no socket is there"
        );
        self.exchange();
        // what was said just now is of a moment after `at`
        self.socket.watches().take_news_at(at.max(now()))
    }

    /// What there is to say of the pages. Answers how much of it was refused.
    fn exchange(&self) -> usize {
        let word = self.renderer.watches().take_away();
        assert!(word.left.is_empty() && word.news.iter().all(|(home, _)| **home == *SOCKET));
        let news = word.news.into_iter().map(|(_, news)| news).collect();
        let refused = self.socket.watches().hear_away(&run(1), news);
        let word = self.socket.watches().take_away();
        assert!(word.news.is_empty() && word.left.iter().all(|(member, _)| **member == *RENDERER));
        let left: Vec<AwayPart> = word.left.into_iter().map(|(_, part)| part).collect();
        self.renderer.watches().let_go(SOCKET, &left);
        refused
    }

    fn told(&self) -> Vec<String> {
        users(&self.news_at(now()), |scope| scope.changed)
    }

    fn ended(&self) -> Vec<String> {
        users(&self.news_at(now() + LAST_END + 1), |scope| {
            scope.lapsed && !scope.changed
        })
    }
}

fn users(news: &[TabNews], is_it: impl Fn(&ScopeNews) -> bool) -> Vec<String> {
    let of_it = news.iter().filter(|news| news.scopes.iter().any(&is_it));
    let users: BTreeSet<String> = of_it.map(|news| news.user.to_string()).collect();
    users.into_iter().collect()
}

#[test]
fn a_list_of_a_page_that_another_member_rendered_is_told_by_that_one() {
    let members = members();
    let Members { socket, renderer } = &members;
    members.open("ann", || open_tasks(renderer));
    assert_eq!(
        (renderer.watches().stats().lists, socket.watches().stats().lists),
        (1, 0)
    );
    assert_eq!(members.told(), nobody());
    task(renderer, "K1", "Done");
    assert_eq!(members.told(), nobody(), "not of the list");
    task(renderer, "K2", "Open");
    assert_eq!(members.told(), ["ann"], "written where it was rendered");
    task(renderer, "K3", "Open");
    assert_eq!(members.told(), nobody(), "the tab is to look already");
    members.render("ann", 2, || open_tasks(renderer));
    task(socket, "K4", "Open");
    assert_eq!(members.told(), ["ann"], "written where the socket is");
    // the tab's own write is told as its own
    task(socket, "K5", "Held");
    let own = || filtered(renderer, TASK, Some(Condition::equals("statusId", text("Held"))), None);
    members.talk();
    members.render("ann", 3, own);
    let origin = Origin {
        user: Some(Arc::from("ann")),
        tab: Some(Arc::from("ann")),
        ..Origin::default()
    };
    as_writer(origin, || change_task(socket, "K5", "label", text("two")));
    let news = members.news_at(now());
    let scope = &news[0].scopes[0];
    assert!(scope.own && !scope.changed && !scope.lapsed, "{news:?}");
}

/// The rights are those that the member with the lists knows, and a sign-out ends them there.
#[test]
fn a_right_that_is_taken_away_or_a_session_that_ends_is_the_end_of_it() {
    let members = members();
    let Members { socket, renderer } = &members;
    thing(renderer, "T1", "ann");
    let own_page = || by_map(renderer, || drop(things_of(renderer, "ann").list().unwrap()));
    members.open("ann", own_page);
    members.settle();
    members.open("ann", own_page);
    task(renderer, "K1", "Open");
    assert_eq!(members.told(), ["ann"], "a task of the thing that they own");

    members.render("ann", 2, own_page);
    let mut row = super::find(renderer, THING)
        .eq("thingId", text("T1"))
        .one()
        .unwrap()
        .unwrap();
    row.set("ownerId", text("bob"));
    row.update(renderer).unwrap();
    task(renderer, "K2", "Open");
    assert_eq!(members.told(), nobody(), "it is not theirs any more");
    assert_eq!(members.ended(), ["ann"], "and the page is to be read again");
    assert_eq!(renderer.watches().stats().lists, 0);

    // rights that move are said to every member, here that with the lists hears it first
    members.open("bob", || open_tasks(renderer));
    renderer.watches().rights_moved(Some(&[Arc::from("bob")]));
    task(renderer, "K3", "Open");
    assert_eq!((members.told(), members.ended()), (nobody(), vec!["bob".to_string()]));

    members.open("cid", || open_tasks(renderer));
    renderer.watches().clear_session("s1");
    assert_eq!(renderer.watches().stats().lists, 0);
    let lapsed = |at: u64| users(&members.news_at(at), |scope| scope.lapsed && !scope.changed);
    // it is told as soon as that is heard
    assert_eq!(
        lapsed(now() + 100),
        ["cid"],
        "nothing more is known of it where the lists were"
    );
    // whichever member says so, a tab is to read again once a minute at most
    members.open("cid", || open_tasks(renderer));
    renderer.watches().clear_session("s1");
    assert_eq!(lapsed(now() + 100), nobody());
    assert_eq!(lapsed(now() + 2 * LAST_END), ["cid"]);
    socket.watches().clear_session("s1");
    task(renderer, "K4", "Open");
    assert_eq!(members.told(), nobody());
}

#[test]
fn the_lists_go_with_the_page() {
    let members = members();
    let Members { socket, renderer } = &members;
    let lists = || {
        assert_eq!(members.exchange(), 0);
        renderer.watches().stats().lists
    };
    let other = || filtered(renderer, TASK, Some(Condition::equals("statusId", text("Done"))), None);
    members.open("ann", || open_tasks(renderer));
    members.render("ann", 2, other);
    assert_eq!(lists(), 1, "another load of it");
    let earlier = AwayPart::of(&part(&tab("ann", "ann"), "main", 1));
    renderer.watches().let_go(SOCKET, &[earlier]);
    assert_eq!(lists(), 1, "what is said of the one before is late");
    socket
        .watches()
        .show(tab("ann", "ann"), session("s1"), 7, live(&[("other", 3)], 3));
    assert_eq!(lists(), 0, "the page has moved on");
    members.render("ann", 2, other);
    assert_eq!(lists(), 0, "it had moved on as that came");

    members.open("bob", || open_tasks(renderer));
    socket.watches().clear_tab(&tab("bob", "bob"));
    assert_eq!(lists(), 0, "the tab is gone");

    // the next one is rendered where the socket is
    members.open("cid", || open_tasks(renderer));
    page(socket, "cid", || open_tasks(socket));
    assert_eq!((lists(), socket.watches().stats().lists), (0, 1));

    // with nobody who says so, they go when their time is up, and the tab hears of it if it is there after all
    members.open("dan", || open_tasks(renderer));
    renderer.watches().sweep_at(now() + 14 * 60_000);
    assert_eq!(renderer.watches().stats().lists, 1, "no socket is waited for there");
    renderer.watches().sweep_at(now() + 15 * 60_000 + 1);
    assert_eq!(renderer.watches().stats().lists, 0);
    assert_eq!(users(&members.news_at(now()), |scope| scope.lapsed), ["dan"]);
    renderer.watches().sweep_at(now() + 2 * LAST_END);
    assert_eq!(renderer.watches().stats().tabs, 0);
}

/// Nobody would say what comes into the lists of a member that is gone. Its pages look again, and not all at once.
#[test]
fn when_the_member_with_the_lists_is_gone_each_page_looks_again_at_a_moment_of_its_own() {
    let members = members();
    let Members { socket, renderer } = &members;
    let users = ["ann", "bob", "cid", "dan", "eve", "fay", "gus", "hal"];
    let open = || {
        users
            .iter()
            .for_each(|user| members.open(user, || open_tasks(renderer)))
    };
    let watches = socket.watches();
    let begun = now();
    let ends_at = || {
        let mut ends = BTreeSet::new();
        let mut told = 0;
        for second in 0..=60 {
            let news = watches.take_news_at(begun + second * 1_000 + 999);
            assert!(news
                .iter()
                .flat_map(|news| &news.scopes)
                .all(|scope| scope.lapsed && !scope.changed));
            told += news.len();
            ends.extend(news.iter().map(|_| second));
        }
        (told, ends.len())
    };
    open();
    watches.renderer_gone("another", None);
    watches.renderer_gone(RENDERER, Some("1"));
    assert_eq!(ends_at().0, 0, "it is there");
    // it was started again
    watches.renderer_gone(RENDERER, Some("2"));
    let (told, moments) = ends_at();
    assert!(told == users.len() && moments >= 3, "{told} told at {moments} moments");

    open();
    watches.nobody_at(RENDERER);
    let at_once = watches.take_news_at(now()).len();
    let all = at_once + watches.take_news_at(now() + 2 * LAST_END).len();
    assert!(
        at_once < users.len() && all == users.len(),
        "{at_once} at once of {all}"
    );
}

/// A member may name parts alone that it rendered, by the load and by the run of it.
#[test]
fn what_a_member_says_of_a_part_that_it_did_not_render_is_refused() {
    let members = members();
    let Members { socket, renderer } = &members;
    members.open("ann", || open_tasks(renderer));
    page(socket, "bob", || open_tasks(socket));
    let news = |user: &str, load: u64| AwayNews {
        part: AwayPart {
            key: tab(user, user),
            scope: Arc::from("main"),
            load,
        },
        changed: true,
        own: false,
        lapsed: false,
        documents: Vec::new(),
    };
    let watches = socket.watches();
    let other = Renderer {
        member: Arc::from("another"),
        run: Arc::from("1"),
    };
    assert_eq!(watches.hear_away(&other, vec![news("ann", 1), news("bob", 1)]), 2);
    assert_eq!(watches.hear_away(&run(2), vec![news("ann", 1)]), 1, "another run of it");
    assert_eq!(watches.hear_away(&run(1), vec![news("bob", 1)]), 1, "rendered here");
    // what the page has left, or a tab that is not there, is late and no more
    assert_eq!(watches.hear_away(&run(1), vec![news("ann", 0), news("cid", 1)]), 0);
    assert_eq!(
        watches.hear_away(&run(1), vec![news("ann", 2)]),
        0,
        "of one that is still to come"
    );
    assert_eq!(told(socket), nobody());
    assert_eq!(watches.take_away().left.len(), 1, "no such tab is here");
    // nor does a member let go of what another has the socket of
    renderer.watches().let_go("another", &[news("ann", 1).part]);
    assert_eq!(renderer.watches().stats().lists, 1);
    assert_eq!(watches.hear_away(&run(1), vec![news("ann", 1)]), 0);
    assert_eq!(told(socket), ["ann"]);
}

/// The word that something changed may come before the part that it is of.
#[test]
fn news_that_come_before_their_part_are_not_lost() {
    let members = members();
    let renderer = &members.renderer;
    members.shows("ann", 1);
    let sent = members.rendered("ann", 1, || open_tasks(renderer));
    task(renderer, "K1", "Open");
    assert_eq!(members.told(), nobody());
    members.arrives("ann", 1, sent);
    assert_eq!(members.told(), ["ann"]);
}

/// The socket of a tab comes to the member that rendered its page, or a request that names another member was late.
#[test]
fn a_tab_whose_socket_moves_waits_for_nobody() {
    let members = members();
    let Members { socket, renderer } = &members;
    members.open("ann", || open_tasks(renderer));
    let missing = renderer
        .watches()
        .show(tab("ann", "ann"), session("s1"), 9, live(&[("main", 1)], 1));
    assert_eq!(missing.len(), 1, "its records are not held there");
    assert_eq!(
        users(&members.news_at(now()), |scope| scope.lapsed),
        ["ann"],
        "where it was"
    );
    let _ = socket.watches().take_away();
    page(renderer, "ann", || open_tasks(renderer));
    task(socket, "K1", "Open");
    members.talk();
    assert_eq!(told(renderer), ["ann"]);
}

/// The shares of a user count where the lists are held.
#[test]
fn the_limits_count_on_the_member_with_the_lists() {
    let members = members();
    let renderer = &members.renderer;
    limited(renderer.watches(), r#"max-tab-lists="1""#);
    members.open("ann", || {
        open_tasks(renderer);
        let own = Condition::greater("amount", Value::I64(1));
        filtered(renderer, TASK, Some(own), None);
    });
    let stats = renderer.watches().stats();
    assert_eq!((stats.lists, stats.of_lists.left_out), (1, 1));
    // the tabs of a user that wait for no socket there are not those that have none yet
    for at in 0..20 {
        let key = tab("bob", &format!("t{at}"));
        let seen = read_page(renderer, "bob", || open_tasks(renderer)).split_lists();
        assert!(renderer.watches().register_for(SOCKET, part(&key, "main", 1), seen));
    }
    assert_eq!(renderer.watches().stats().tabs, 21);
    create(renderer, THING, &[("thingId", text("T1"))]);
}

/// A member that has the sockets of tabs is lost: the lists that are held here for them go, and those of others stay.
#[test]
fn the_lists_go_with_the_member_that_has_the_sockets() {
    let members = members();
    let Members { renderer, .. } = &members;
    members.open("ann", || open_tasks(renderer));
    let watches = renderer.watches();
    watches.home_gone(RENDERER);
    assert_eq!(watches.stats().lists, 1, "that is not the one with its socket");
    watches.home_gone(SOCKET);
    assert_eq!((watches.stats().lists, watches.stats().tabs), (0, 0));
}

/// Another member did not know that lists here go by an entity, and may have written rows of it: who has a list of it is to read
/// that again, and nobody else.
#[test]
fn only_lists_that_another_member_did_not_know_of_are_read_again() {
    let members = members();
    let Members { socket, .. } = &members;
    let watches = socket.watches();
    for (user, name) in [("ann", TASK), ("bob", THING)] {
        let body = || filtered(socket, name, None, None);
        let seen = read_page(socket, user, body);
        assert!(watches.register(part(&tab(user, user), "main", 1), seen));
        assert!(!members.shows(user, 1));
    }
    let wants = watches.wants(true).unwrap();
    let there = members.renderer.watches();
    let of = |wants: Vec<super::super::super::Wanted>| -> Vec<String> {
        let unknown = there.wanted_by(&members.renderer, SOCKET, wants);
        unknown.iter().map(|name| name.to_string()).collect()
    };
    let (task, others): (Vec<super::super::super::Wanted>, Vec<super::super::super::Wanted>) =
        wants.iter().cloned().partition(|one| *one.entity == *TASK);
    of(others);
    assert_eq!(of(wants.clone()), [TASK], "the one it did not know");
    assert_eq!(of(wants), nobody());
    assert_eq!(of(task), nobody(), "less than before");
    watches.unheard(&[Arc::from(TASK)]);
    let lapsed = |at: u64| users(&watches.take_news_at(at), |scope| scope.lapsed && !scope.changed);
    assert_eq!(lapsed(now() + 100), ["ann"]);
    assert_eq!(lapsed(now() + 2 * LAST_END), nobody());
}
