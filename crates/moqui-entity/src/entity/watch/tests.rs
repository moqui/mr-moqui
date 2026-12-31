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

use std::collections::BTreeSet;
use std::sync::Arc;

use moqui_db::sql::Condition;
use moqui_lib::node::MNode;
use moqui_lib::object::Value;

use super::read::{self, Seen};
use super::{Credential, Focus, Form, Live, Part, ScopeNews, Settings, TabKey, TabNews, Watches};
use crate::entity::{EntityFacade, FieldMap};
use crate::testing;
use crate::transaction::TransactionAttribute;

#[path = "lists_tests.rs"]
mod lists;

const THING: &str = "moqui.test.WatchThing";
const LINE: &str = "moqui.test.WatchLine";

fn values(pairs: &[(&str, Value)]) -> FieldMap {
    pairs
        .iter()
        .map(|(name, value)| ((*name).into(), value.clone()))
        .collect()
}

fn text(value: &str) -> Value {
    Value::string(value)
}

/// A facade over a few entities of the test's own beside the framework's.
fn open() -> EntityFacade {
    open_with("")
}

/// So with the entities `more` too.
fn open_with(more: &str) -> EntityFacade {
    let [facade] = open_members(more);
    facade
}

/// So the members of a cluster, on one database.
fn open_members<const COUNT: usize>(more: &str) -> [EntityFacade; COUNT] {
    let dir = std::env::temp_dir().join(format!(
        "moqui-watch-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("WatchEntities.xml"),
        r#"<entities>
        <entity entity-name="WatchThing" package="moqui.test">
            <field name="thingId" type="id" is-pk="true"/><field name="ownerId" type="id"/>
            <field name="label" type="text-medium"/>
        </entity>
        <entity entity-name="WatchLine" package="moqui.test">
            <field name="thingId" type="id" is-pk="true"/><field name="lineId" type="id" is-pk="true"/>
            <field name="note" type="text-medium"/>
            <relationship type="one" related="moqui.test.WatchThing"/>
        </entity>
        <entity entity-name="WatchTag" package="moqui.test">
            <field name="tagId" type="id" is-pk="true"/><field name="thingId" type="id"/>
            <relationship type="one" related="moqui.test.WatchThing" filter-through="all"/>
        </entity>
        <entity entity-name="WatchKind" package="moqui.test" use="configuration">
            <field name="kindId" type="id" is-pk="true"/>
        </entity>
        <entity entity-name="WatchCase" package="moqui.test" watch="changes">
            <field name="caseId" type="id" is-pk="true"/>
        </entity>
        <entity entity-name="WatchTimed" package="moqui.test">
            <field name="fromDate" type="date-time" is-pk="true"/><field name="amount" type="number-decimal" is-pk="true"/>
            <field name="count" type="number-integer" is-pk="true"/><field name="label" type="text-medium"/>
        </entity>
        <entity entity-name="WatchTask" package="moqui.test">
            <field name="taskId" type="id" is-pk="true"/><field name="thingId" type="id"/><field name="statusId" type="id"/>
            <field name="label" type="text-medium"/><field name="amount" type="number-decimal"/>
            <field name="fromDate" type="date-time"/>
        </entity>
        <entity entity-name="WatchToken" package="moqui.test">
            <field name="accessToken" type="id" is-pk="true"/><field name="ownerId" type="id"/>
        </entity>
        <entity entity-name="WatchClosed" package="moqui.test" generic-access="none">
            <field name="closedId" type="id" is-pk="true"/><field name="ownerId" type="id"/>
        </entity>
        <view-entity entity-name="WatchTaskThing" package="moqui.test">
            <member-entity entity-alias="TSK" entity-name="moqui.test.WatchTask"/>
            <member-entity entity-alias="THG" entity-name="moqui.test.WatchThing" join-from-alias="TSK" join-optional="true">
                <key-map field-name="thingId"/></member-entity>
            <alias name="taskId" entity-alias="TSK"/><alias name="statusId" entity-alias="TSK"/>
            <alias name="thingId" entity-alias="TSK"/><alias name="ownerId" entity-alias="THG"/>
            <alias name="thingLabel" entity-alias="THG" field="label"/>
        </view-entity>
        <view-entity entity-name="WatchTaskCount" package="moqui.test">
            <member-entity entity-alias="TSK" entity-name="moqui.test.WatchTask"/>
            <alias name="statusId" entity-alias="TSK"/><alias name="tasks" entity-alias="TSK" field="taskId" function="count"/>
        </view-entity>
        <view-entity entity-name="WatchLineCount" package="moqui.test">
            <member-entity entity-alias="LIN" entity-name="moqui.test.WatchLine"/>
            <alias name="thingId" entity-alias="LIN"/><alias name="lineCount" entity-alias="LIN" field="lineId" function="count"/>
        </view-entity>
        <view-entity entity-name="WatchTaskSum" package="moqui.test">
            <member-entity entity-alias="TSK" entity-name="moqui.test.WatchTask"/>
            <member-entity entity-alias="THG" entity-name="moqui.test.WatchThing" join-from-alias="TSK" join-optional="true">
                <key-map field-name="thingId"/></member-entity>
            <member-entity entity-alias="LIN" entity-name="moqui.test.WatchLine" join-from-alias="TSK" join-optional="true">
                <key-map field-name="thingId"/></member-entity>
            <member-entity entity-alias="CNT" entity-name="moqui.test.WatchLineCount" join-from-alias="THG" join-optional="true"
                    sub-select="true"><key-map field-name="thingId"/></member-entity>
            <alias name="taskId" entity-alias="TSK"/><alias name="statusId" entity-alias="TSK"/>
            <alias name="thingId" entity-alias="TSK"/><alias name="taskLabel" entity-alias="TSK" field="label"/>
            <alias name="ownerId" entity-alias="THG"/><alias name="thingLabel" entity-alias="THG" field="label"/>
            <alias name="note" entity-alias="LIN"/><alias name="lineCount" entity-alias="CNT"/>
            <alias name="tasks" entity-alias="TSK" field="taskId" function="count"/>
            <alias name="lastLabel" entity-alias="TSK" field="label" function="max"/>
            <alias name="notes" entity-alias="LIN" field="note" function="count"/>
        </view-entity>
        <view-entity entity-name="WatchBusyThing" package="moqui.test">
            <member-entity entity-alias="TSK" entity-name="moqui.test.WatchTask"/>
            <alias name="thingId" entity-alias="TSK"/><alias name="tasks" entity-alias="TSK" field="taskId" function="count"/>
            <entity-condition><having-econditions><econdition field-name="tasks" operator="greater" value="1"/></having-econditions>
            </entity-condition>
        </view-entity>
        <view-entity entity-name="WatchThingLine" package="moqui.test">
            <member-entity entity-alias="THG" entity-name="moqui.test.WatchThing"/>
            <member-entity entity-alias="LIN" entity-name="moqui.test.WatchLine" join-from-alias="THG">
                <key-map field-name="thingId"/></member-entity>
            <alias name="thingId" entity-alias="THG"/><alias name="label" entity-alias="THG"/>
            <alias name="lineId" entity-alias="LIN"/><alias name="note" entity-alias="LIN"/>
        </view-entity>"#
            .to_string()
            + more
            + "</entities>",
    )
    .unwrap();
    let facades = testing::open_members("logging", std::slice::from_ref(&dir));
    std::fs::remove_dir_all(&dir).unwrap();
    facades
}

fn create(facade: &EntityFacade, entity: &str, pairs: &[(&str, Value)]) {
    let mut value = facade.make_value(entity).unwrap();
    for (name, one) in pairs {
        value.set(*name, one.clone());
    }
    value.create(facade).unwrap();
}

fn relabel(facade: &EntityFacade, id: &str, label: &str) {
    let mut value = facade
        .find(THING)
        .unwrap()
        .eq("thingId", text(id))
        .one()
        .unwrap()
        .unwrap();
    value.set("label", text(label));
    value.update(facade).unwrap();
}

fn tab(user: &str, tab: &str) -> TabKey {
    TabKey {
        user: Arc::from(user),
        tab: Arc::from(tab),
    }
}

fn session(id: &str) -> Credential {
    Credential::Session(Arc::from(id))
}

fn part(key: &TabKey, scope: &str, load: u64) -> Part {
    Part {
        key: key.clone(),
        credential: session("s1"),
        scope: Arc::from(scope),
        load,
    }
}

fn live(scopes: &[(&str, u64)], up_to: u64) -> Live {
    Live {
        visible: true,
        editing: false,
        scopes: scopes.iter().map(|(scope, load)| (Arc::from(*scope), *load)).collect(),
        up_to,
        heard: None,
    }
}

/// What a render that runs `body` reads.
fn seen(facade: &EntityFacade, body: impl FnOnce()) -> Seen {
    let reader = read::start(facade).unwrap();
    body();
    reader.finish()
}

/// A tab with a socket that shows the things `ids` in the part `main`.
fn show_things(facade: &EntityFacade, key: &TabKey, socket: u64, ids: &[&str]) {
    let read = seen(facade, || {
        for id in ids {
            facade.find(THING).unwrap().eq("thingId", text(id)).one().unwrap();
        }
    });
    assert_eq!(read.len(), ids.len());
    assert!(facade.watches().register(part(key, "main", 1), read));
    let missing = facade
        .watches()
        .show(key.clone(), session("s1"), socket, live(&[("main", 1)], 1));
    assert!(missing.is_empty(), "{missing:?}");
}

/// The one scope of the news of one tab.
fn only(news: Vec<TabNews>) -> ScopeNews {
    assert_eq!(news.len(), 1, "{news:?}");
    let mut scopes = news.into_iter().next().unwrap().scopes;
    assert_eq!(scopes.len(), 1, "{scopes:?}");
    scopes.remove(0)
}

#[test]
fn a_change_reaches_the_tab_that_shows_the_record_after_the_commit() {
    let facade = open();
    let watches = facade.watches();
    for id in ["T1", "T2"] {
        create(&facade, THING, &[("thingId", text(id)), ("label", text("one"))]);
    }
    let (one, other) = (tab("U1", "a"), tab("U2", "b"));
    show_things(&facade, &one, 1, &["T1"]);
    show_things(&facade, &other, 2, &["T2"]);

    let tx = facade.transactions_for(THING).unwrap();
    tx.run(TransactionAttribute::ForceNew, None, || {
        relabel(&facade, "T1", "two");
        assert!(watches.take_news().is_empty(), "nothing is said before the commit");
        Ok(())
    })
    .unwrap();
    let news = watches.take_news();
    assert_eq!((&*news[0].user, &*news[0].tab, news[0].socket), ("U1", "a", 1));
    let scope = only(news);
    assert!(scope.changed && !scope.own && scope.focus.is_empty(), "{scope:?}");
    assert!(watches.take_news().is_empty(), "each is told once");

    let rolled: Result<(), _> = tx.run(TransactionAttribute::ForceNew, None, || {
        relabel(&facade, "T1", "three");
        Err(moqui_lib::error::Error::new("no"))
    });
    rolled.unwrap_err();
    assert!(watches.take_news().is_empty(), "a rolled back write is no change");

    // a write with no transaction around it, and one record read by nobody
    relabel(&facade, "T2", "two");
    create(&facade, THING, &[("thingId", text("T3"))]);
    assert_eq!(&*watches.take_news()[0].user, "U2");
}

#[test]
fn a_change_between_the_read_and_its_registration_is_told() {
    let facade = open();
    let watches = facade.watches();
    create(&facade, THING, &[("thingId", text("T1"))]);
    let key = tab("U1", "a");
    let read = seen(&facade, || {
        facade.find(THING).unwrap().eq("thingId", text("T1")).one().unwrap();
        // another connection commits while the screen still renders
        let paused = read::pause();
        relabel(&facade, "T1", "changed");
        drop(paused);
    });
    assert!(watches.register(part(&key, "main", 1), read));
    watches.show(key, session("s1"), 1, live(&[("main", 1)], 1));
    assert!(only(watches.take_news()).changed);
}

#[test]
fn a_write_made_before_anyone_watched_is_told_when_it_commits() {
    let facade = open();
    create(&facade, THING, &[("thingId", text("T1"))]);
    create(&facade, "moqui.test.WatchTag", &[("tagId", text("G1"))]);
    let tx = facade.transactions_for(THING).unwrap();
    assert!(!facade.watches().noting());
    let key = tab("U1", "a");
    tx.run(TransactionAttribute::ForceNew, None, || {
        relabel(&facade, "T1", "early");
        // the tab opens on another thread meanwhile
        std::thread::scope(|scope| {
            scope.spawn(|| show_things(&facade, &key, 1, &["T1"]));
        });
        Ok(())
    })
    .unwrap();
    assert!(only(facade.watches().take_news()).changed);
}

/// What a simulation writes is told to nobody: neither a write of its own nor those of its transactions.
#[test]
fn a_write_in_a_simulation_is_no_change() {
    let facade = open();
    let watches = facade.watches();
    create(&facade, THING, &[("thingId", text("T1"))]);
    show_things(&facade, &tab("U1", "a"), 1, &["T1"]);
    let writes = |label: &str| {
        relabel(&facade, "T1", &format!("{label} alone"));
        let told = watches.take_news().len();
        let tx = facade.transactions_for(THING).unwrap();
        tx.run(TransactionAttribute::ForceNew, None, || {
            relabel(&facade, "T1", &format!("{label} in a transaction"));
            Ok(())
        })
        .unwrap();
        (told, watches.take_news().len())
    };
    facade.set_sim_active(true);
    assert_eq!(writes("sim"), (0, 0));
    facade.set_sim_active(false);
    assert_eq!(writes("real"), (1, 1));
}

#[test]
fn a_new_or_deleted_row_changes_the_record_it_belongs_to() {
    let facade = open();
    let watches = facade.watches();
    create(&facade, THING, &[("thingId", text("T1"))]);
    let key = tab("U1", "a");
    show_things(&facade, &key, 1, &["T1"]);

    // the one whose key begins the row's own
    create(&facade, LINE, &[("thingId", text("T1")), ("lineId", text("1"))]);
    assert!(only(watches.take_news()).changed);
    // the one a filter-through relationship names
    create(
        &facade,
        "moqui.test.WatchTag",
        &[("tagId", text("G1")), ("thingId", text("T1"))],
    );
    assert!(only(watches.take_news()).changed);
    // an update of the row is no change of its owner
    let mut line = facade
        .find(LINE)
        .unwrap()
        .eq("thingId", text("T1"))
        .one()
        .unwrap()
        .unwrap();
    line.set("note", text("n"));
    line.update(&facade).unwrap();
    assert!(watches.take_news().is_empty());
    facade
        .find(LINE)
        .unwrap()
        .eq("thingId", text("T1"))
        .delete_all()
        .unwrap();
    assert!(only(watches.take_news()).changed);
}

#[test]
fn configuration_is_not_watched_and_an_entity_says_otherwise() {
    let facade = open();
    let watch = |name: &str| super::super::cache::watch_plan(&facade, name).unwrap();
    assert!(watch("moqui.test.WatchKind").is_none());
    assert!(watch("moqui.basic.Enumeration").is_none());
    assert!(!watch("moqui.test.WatchCase").unwrap().full);
    assert!(watch(THING).unwrap().full);
    // what is written at each use or as a sign of life, and is no part of a page
    for stamped in [
        "moqui.security.UserLoginKeyUse",
        "moqui.security.public.DelegatedSession",
        "moqui.server.BucketCounter",
        "moqui.server.ClusterMember",
        "moqui.agent.BrowserWorker",
        "moqui.call.CallMediaNode",
        "moqui.call.SipNode",
        "moqui.edge.EdgeMemberLinks",
    ] {
        assert!(watch(stamped).is_none(), "{stamped}");
    }
    create(&facade, "moqui.test.WatchCase", &[("caseId", text("C1"))]);
    let read = seen(&facade, || {
        assert!(read::record(
            &facade,
            "moqui.test.WatchCase",
            &values(&[("caseId", text("C1"))]),
            Some(read::About {
                viewers: true,
                read: true
            })
        ));
    });
    assert!(
        !read.focus()[0].viewers,
        "its viewers are not shown whatever the screen says"
    );
}

/// A screen that names a record in its context has it to show only when a find gave it, before or after; its script's own
/// word is taken. Those at the record are told apart by it, also on another member of the cluster.
#[test]
fn a_record_that_a_screen_only_names_was_not_read() {
    let facade = open();
    let watches = facade.watches();
    create(&facade, THING, &[("thingId", text("T1"))]);
    let find = |id: &str| facade.find(THING).unwrap().eq("thingId", text(id)).one().unwrap();
    let names = |id: &str, read: bool| {
        let about = read::About { viewers: true, read };
        assert!(read::record(
            &facade,
            THING,
            &values(&[("thingId", text(id))]),
            Some(about)
        ));
    };
    let had = |run: &dyn Fn()| seen(&facade, run).focus()[0].read;
    assert!(!had(&|| {
        find("T2");
        names("T2", false);
    }));
    assert!(had(&|| {
        find("T1");
        names("T1", false);
    }));
    assert!(had(&|| {
        names("T1", false);
        find("T1");
    }));
    assert!(had(&|| names("T2", true)));

    let read = seen(&facade, || names("T2", false));
    let key = read.focus()[0].key;
    let ada = tab("ada", "a1");
    assert!(watches.register(part(&ada, "s1", 1), read));
    watches.show(ada, session("s"), 1, live(&[("s1", 1)], 1));
    watches.announce_people(true);
    let shared = watches.take_people().share;
    assert!(!shared[0].people[0].read, "{shared:?}");
    let there = super::Present {
        key,
        people: vec![super::Person {
            user: Arc::from("bob"),
            editing: false,
            read: true,
        }],
    };
    watches.people_elsewhere("other", vec![there]);
    let watchers = watches.watchers_of(key);
    let had: Vec<(&str, bool)> = watchers.iter().map(|one| (&*one.key.user, one.read)).collect();
    assert_eq!(had, [("ada", false), ("bob", true)]);
}

/// The rows, and their fields, are the same with and without a collector, and both members are noted when both are read.
#[test]
fn a_view_find_gives_the_same_rows_when_it_is_noted() {
    let facade = open();
    create(&facade, THING, &[("thingId", text("T1")), ("label", text("bare"))]);
    create(&facade, THING, &[("thingId", text("T2")), ("label", text("full"))]);
    for line in ["1", "2"] {
        create(
            &facade,
            LINE,
            &[("thingId", text("T2")), ("lineId", text(line)), ("note", text("n"))],
        );
    }
    let list = |fields: &[&str], distinct: bool| {
        let mut find = facade.find("moqui.test.WatchThingLine").unwrap().distinct(distinct);
        for field in fields {
            find = find.select_field(field);
        }
        find.order_by("label", false).list().unwrap()
    };
    let check = |fields: &[&str], distinct: bool, noted: usize| {
        let plain = list(fields, distinct);
        let mut watched = None;
        let read = seen(&facade, || watched = Some(list(fields, distinct)));
        let watched = watched.unwrap();
        let fields_of = |list: &crate::entity::EntityList| -> Vec<FieldMap> {
            list.iter().map(|value| value.fields().clone()).collect()
        };
        assert_eq!(fields_of(&plain), fields_of(&watched), "{fields:?}");
        assert_eq!(read.len(), noted, "{fields:?}");
    };
    // only the thing is read: the line, an inner join, is not joined for its key, so T1 with no line stays
    check(&["label"], false, 2);
    check(&["note"], false, 3);
    // another column would give more rows
    check(&["label"], true, 0);
    check(&["thingId", "label"], true, 2);
}

#[test]
fn a_selected_cached_and_streamed_find_is_noted() {
    let facade = open();
    for id in ["T1", "T2", "T3"] {
        create(&facade, THING, &[("thingId", text(id)), ("label", text("x"))]);
    }
    let labels = seen(&facade, || {
        let rows = facade.find(THING).unwrap().select_field("label").list().unwrap();
        assert!(rows.iter().all(|row| row.fields().len() == 1));
    });
    assert_eq!(labels.len(), 3);
    let cached = || {
        facade
            .find(THING)
            .unwrap()
            .condition(Condition::equals("label", text("x")))
            .use_cache(true)
    };
    cached().list().unwrap();
    let hit = seen(&facade, || assert!(cached().list_from_cache().unwrap().is_some()));
    assert_eq!(hit.len(), 3);
    let streamed = seen(&facade, || {
        let mut rows = facade.find(THING).unwrap().iterator().unwrap();
        while rows.next_value().unwrap().is_some() {}
    });
    assert_eq!(streamed.len(), 3);
    let left_out = seen(&facade, || {
        let _paused = read::pause();
        facade.find(THING).unwrap().list().unwrap();
    });
    assert!(left_out.is_empty());
}

/// A key as a script gives it, as a write converts it and as the database gives it back are one.
#[test]
fn a_key_is_one_however_it_is_written() {
    let facade = open();
    let entity = "moqui.test.WatchTimed";
    let key = |from: Value, amount: Value, count: Value| {
        super::record_key(
            &facade,
            entity,
            &values(&[("fromDate", from), ("amount", amount), ("count", count)]),
        )
        .unwrap()
        .unwrap()
    };
    let stamp = |text: &str| Value::Timestamp(text.parse().unwrap());
    let decimal = |text: &str| Value::Decimal(text.parse().unwrap());
    let stored = key(stamp("2026-12-24T10:00:00.123457Z"), decimal("1.5"), Value::I64(7));
    assert_eq!(
        stored,
        key(stamp("2026-12-24T10:00:00.1234567Z"), decimal("1.500"), Value::I32(7)),
        "Postgres keeps six digits"
    );
    assert_eq!(
        stored,
        key(stamp("2026-12-24T10:00:00.123457Z"), text("1.50"), text("7"))
    );
    assert_ne!(
        stored,
        key(stamp("2026-12-24T10:00:00.123457Z"), decimal("1.5"), Value::I64(8))
    );
    assert!(super::record_key(&facade, entity, &values(&[("count", Value::I64(7))]))
        .unwrap()
        .is_none());
}

#[test]
fn a_tab_shows_what_it_says_and_nothing_it_left() {
    let facade = open();
    let watches = facade.watches();
    create(&facade, THING, &[("thingId", text("T1"))]);
    let key = tab("U1", "a");
    let read = || {
        seen(&facade, || {
            facade.find(THING).unwrap().eq("thingId", text("T1")).one().unwrap();
        })
    };
    assert!(watches.register(part(&key, "page", 3), read()));
    assert!(watches.register(part(&key, "list", 4), read()));
    assert_eq!(watches.stats().sets, 2);
    // on to another screen, whose own answer is not registered yet
    let missing = watches.show(key.clone(), session("s1"), 1, live(&[("next", 6)], 6));
    assert_eq!(missing, [Arc::from("next")]);
    assert_eq!((watches.stats().sets, watches.stats().watches), (0, 0));
    // the slow answer of the screen it left
    assert!(!watches.register(part(&key, "list", 5), read()));
    assert!(watches.register(part(&key, "next", 6), read()));
    assert!(
        watches.register(part(&key, "next", 8), read()),
        "a later load takes its place"
    );
    assert!(!watches.register(part(&key, "next", 7), read()));
    assert_eq!(watches.stats().sets, 1);
    assert_eq!(watches.stats().counters.late, 2);
    watches.clear_tab(&key);
    assert_eq!((watches.stats().tabs, watches.stats().records), (0, 0));
    assert!(!watches.noting());
}

#[test]
fn a_tab_ends_with_its_session_its_key_or_its_socket() {
    let facade = open();
    let watches = facade.watches();
    let show = |name: &str, credential: Credential, socket: u64| {
        watches.show(tab("U1", name), credential, socket, live(&[], 0));
    };
    show("a", session("s1"), 1);
    show("b", session("s2"), 2);
    show("c", Credential::LoginKey(Arc::from("k1")), 3);
    show("d", session("s4"), 4);
    assert_eq!(watches.clear_session("s1"), 1);
    assert_eq!(watches.clear_session("k1"), 0);
    assert_eq!(watches.clear_login_key("k1"), 1);
    watches.move_session("s2", "s9");
    assert_eq!(watches.clear_session("s2"), 0);
    // a socket lost for a moment leaves the tab a minute; one closed because its session ended does not
    watches.socket_closed(2, false);
    let now = super::now();
    watches.sweep_at(now + 30_000);
    assert_eq!(watches.stats().tabs, 2);
    watches.socket_closed(4, true);
    assert_eq!(watches.stats().tabs, 1);
    watches.sweep_at(now + 70_000);
    assert_eq!(watches.stats().tabs, 0);
}

/// Records of a made up entity, so a limit is reached without rows.
fn made_up(watches: &Watches, from: u64, count: u64) -> Seen {
    let records = (from..from + count).map(|key| (made_up_key(key), 0));
    watches.seen_now(records.collect(), Vec::new())
}

/// A number spread over the 64 bits, as a hash is.
fn made_up_key(number: u64) -> u64 {
    let mixed = number.wrapping_add(1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    let mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    mixed ^ (mixed >> 31)
}

fn limited(watches: &Watches, attributes: &str) {
    let conf = format!("<moqui-conf><entity-facade><entity-watch {attributes}/></entity-facade></moqui-conf>");
    watches.configure(&MNode::parse_text("test", &conf).unwrap());
}

#[test]
fn a_limit_takes_from_the_one_who_holds_the_most() {
    let watches = Watches::default();
    limited(
        &watches,
        r#"max-records="1000" max-user-percent="60" max-tab-records="400""#,
    );
    let put = |user: &str, name: &str, scope: &str, from: u64, count: u64| {
        let key = tab(user, name);
        assert!(watches.register(part(&key, scope, 1), made_up(&watches, from, count)));
        watches.show(key, session(user), from + 1, live(&[], 0));
    };
    let held = |user: &str| -> usize {
        let tabs = super::lock(&watches.tabs);
        let sets = tabs
            .sets
            .iter()
            .filter(|(_, set)| tabs.tabs.get(set.tab).is_some_and(|tab| &*tab.key.user == user));
        sets.map(|(_, set)| set.keys.len()).sum()
    };
    // a tab over its own limit keeps what fits
    put("big", "a", "main", 0, 500);
    assert_eq!((held("big"), watches.stats().counters.left_out), (400, 100));
    // a user over their share loses their own oldest
    put("big", "b", "main", 1_000, 300);
    assert_eq!(held("big"), 300);
    put("big", "c", "main", 2_000, 300);
    put("small", "a", "main", 3_000, 200);
    assert_eq!((held("big"), held("small")), (600, 200));
    // at the total, the one with the most does, whoever comes
    put("other", "a", "main", 4_000, 350);
    assert_eq!((held("big"), held("small"), held("other")), (300, 200, 350));
    assert_eq!(watches.stats().watches, 850);
    let told: BTreeSet<String> = watches
        .take_news()
        .into_iter()
        .filter(|news| news.scopes.iter().any(|scope| scope.lapsed))
        .map(|news| format!("{}/{}", news.user, news.tab))
        .collect();
    assert_eq!(told, BTreeSet::from(["big/a".to_string(), "big/b".to_string()]));
}

#[test]
fn a_watch_ends_at_its_time_and_a_switched_off_registry_is_empty() {
    let watches = Watches::default();
    limited(&watches, r#"expire-minutes="2""#);
    let key = tab("U1", "a");
    assert!(watches.register(part(&key, "main", 1), made_up(&watches, 0, 10)));
    watches.show(key.clone(), session("s1"), 1, live(&[("main", 1)], 1));
    let now = super::now();
    watches.sweep_at(now + 60_000);
    assert_eq!(watches.stats().watches, 10);
    watches.sweep_at(now + 121_000);
    assert_eq!((watches.stats().watches, watches.stats().tabs), (0, 1));
    assert_eq!(watches.missing(&key, &[Arc::from("main")]).len(), 1);
    limited(&watches, r#"enabled="false""#);
    assert_eq!(watches.stats().tabs, 0);
    assert!(!watches.register(part(&key, "main", 2), made_up(&watches, 0, 10)));
    assert!(!watches.noting());
}

#[test]
fn one_user_cannot_open_tabs_without_end() {
    let watches = Watches::default();
    limited(&watches, r#"max-user-tabs="20""#);
    for at in 0..40 {
        watches.register(part(&tab("U1", &format!("t{at}")), "main", 1), made_up(&watches, at, 1));
    }
    assert_eq!(watches.stats().tabs, 8, "tabs no socket came for");
    for at in 0..40 {
        watches.show(tab("U2", &format!("t{at}")), session("s"), at, live(&[], 0));
    }
    assert_eq!(watches.stats().tabs, 28);
}

#[test]
fn a_render_older_than_the_changes_kept_is_told_to_check() {
    let watches = Watches::default();
    let key = tab("U1", "a");
    let old = made_up(&watches, 0, 1);
    let change = Arc::default();
    for at in 0..20_000 {
        watches.publish(&[(super::Record::Key(at), Arc::clone(&change))], 0);
    }
    let new = made_up(&watches, 0, 1);
    watches.register(part(&key, "old", 1), old);
    watches.register(part(&key, "new", 2), new);
    watches.show(key, session("s1"), 1, live(&[("old", 1), ("new", 2)], 2));
    assert_eq!(&*only(watches.take_news()).scope, "old");
}

#[test]
fn a_tab_is_not_told_of_its_own_change_as_anothers() {
    let watches = Watches::default();
    let key = tab("U1", "a");
    let mut seen = made_up(&watches, 5, 1);
    let record = seen.records[0].0;
    seen.focus.push(super::Focus {
        entity: Arc::from(THING),
        id: Arc::from("T1"),
        key: record,
        viewers: true,
        read: true,
    });
    watches.register(part(&key, "main", 1), seen);
    watches.show(key.clone(), session("s1"), 1, live(&[("main", 1)], 1));
    let change = |user: &str, tab: &str, document: Option<&str>| {
        let change = Arc::new(super::Change {
            origin: super::Origin {
                user: Some(Arc::from(user)),
                tab: Some(Arc::from(tab)),
                document: document.map(Arc::from),
                ..Default::default()
            },
            fields: vec![Arc::from("label")],
        });
        watches.publish(&[(super::Record::Key(record), change)], 0);
        only(watches.take_news())
    };
    let own = change("U1", "a", None);
    assert!(own.own && !own.changed && own.focus.is_empty());
    // the same tab id of another user is another tab
    let other = change("U2", "a", None);
    assert!(other.changed && !other.own);
    assert_eq!(
        (&*other.focus[0].id, &*other.focus[0].change.fields[0]),
        ("T1", "label")
    );
    let document = change("U2", "b", Some("WIKI:1"));
    assert!(!document.changed);
    assert_eq!(document.documents, [Arc::from("WIKI:1")]);
    assert_eq!(watches.watchers_of(record).len(), 1);
    // a part that shows the record in the screen that names it is told whose change it is too
    watches.register(part(&key, "within", 2), made_up(&watches, 5, 1));
    watches.show(key.clone(), session("s1"), 1, live(&[("main", 1), ("within", 2)], 2));
    let _ = watches.take_news();
    let change = Arc::new(super::Change::default());
    watches.publish(&[(super::Record::Key(record), change)], 0);
    let news = watches.take_news();
    let told = news[0].scopes.iter().map(|scope| (&*scope.scope, scope.focus.len()));
    assert_eq!(told.collect::<Vec<_>>(), [("main", 1), ("within", 1)]);
}

#[test]
fn the_settings_come_from_the_conf_with_their_defaults() {
    let conf = MNode::parse_file(testing::framework_dir().join("conf/MoquiDefaultConf.xml")).unwrap();
    assert_eq!(
        Settings::from_conf(&conf),
        Settings::default(),
        "the written defaults are the code's"
    );
    let settings = Settings::default();
    assert_eq!(settings.record_limit(Some(64 << 30)), 2_000_000);
    assert_eq!(settings.record_limit(Some(256 << 20)), 55_924);
    assert_eq!(settings.record_limit(None), 50_000);
}

/// Changes of made up records, as a commit leaves them.
fn change(watches: &Watches, keys: impl IntoIterator<Item = u64>) {
    let change = Arc::new(super::Change::default());
    let changes: Vec<_> = keys
        .into_iter()
        .map(|key| (super::Record::Key(made_up_key(key)), Arc::clone(&change)))
        .collect();
    watches.publish(&changes, 0);
}

/// News that were sent and not heard before the socket closed are made up for: the tab, back on another socket, is told
/// to look at all it shows again. One that heard them is told nothing, and news that could not be sent wait.
#[test]
fn news_lost_with_a_socket_are_made_up_for() {
    let watches = Watches::default();
    let key = tab("ada", "t1");
    let shown = |heard| Live {
        heard,
        ..live(&[("s1", 1)], 1)
    };
    assert!(watches.register(part(&key, "s1", 1), made_up(&watches, 0, 3)));
    assert!(watches.show(key.clone(), session("s"), 1, shown(None)).is_empty());
    change(&watches, [1]);
    let news = watches.take_news();
    assert_eq!((news.len(), news[0].number), (1, 1));
    // the same socket has it on its way
    assert!(watches.show(key.clone(), session("s"), 1, shown(None)).is_empty());
    watches.socket_closed(1, false);
    let missing = watches.show(key.clone(), session("s"), 2, shown(None));
    assert_eq!(missing, [Arc::from("s1")]);
    watches.socket_closed(2, false);
    assert!(watches.show(key.clone(), session("s"), 3, shown(Some(1))).is_empty());

    change(&watches, [2]);
    let mut news = watches.take_news();
    watches.put_back(news.remove(0));
    change(&watches, [2]);
    let again = watches.take_news();
    assert_eq!((again.len(), again[0].scopes.len(), again[0].number), (1, 1, 3));
}

/// A check is the server's doing once for each time the tab was told, and only for the part it was told of.
#[test]
fn a_tab_may_check_what_it_was_told_of_once() {
    let watches = Watches::default();
    let key = tab("ada", "t1");
    assert!(watches.register(part(&key, "s1", 1), made_up(&watches, 0, 3)));
    let missing = watches.show(key.clone(), session("s"), 1, live(&[("s1", 1), ("s2", 1)], 1));
    assert_eq!(missing, [Arc::from("s2")]);
    assert!(!watches.may_check(&key, "s1"), "it was told nothing of it");
    assert!(watches.may_check(&key, "s2") && !watches.may_check(&key, "s2"));
    change(&watches, [1]);
    assert!(!watches.may_check(&key, "s1"), "not told yet");
    let _news = watches.take_news();
    assert!(!watches.may_check(&tab("bob", "t1"), "s1"), "another user's tab");
    assert!(watches.may_check(&key, "s1") && !watches.may_check(&key, "s1"));
}

/// A tab that goes on naming parts nothing is held for is told to read each, but only so many of its user's checks a minute
/// are the server's doing, whichever tab they are of.
#[test]
fn a_user_cannot_have_checks_without_end() {
    let watches = Watches::default();
    let now = super::now();
    let checks = |user: &str, name: &str, from: u64, at: u64| {
        let key = tab(user, name);
        let asked = (from..from + 100).filter(|load| {
            let missing = watches.show(key.clone(), session("s"), 1, live(&[("made-up", *load)], *load));
            assert_eq!(missing.len(), 1, "told to read it");
            watches.may_check_at(&key, "made-up", at)
        });
        asked.count()
    };
    assert_eq!(checks("ada", "t1", 1, now), 100);
    assert_eq!(checks("ada", "t2", 1, now), 20);
    assert_eq!(checks("bob", "t1", 1, now), 100, "another user's");
    assert_eq!(checks("ada", "t1", 200, now + 59_999), 0);
    assert_eq!(checks("ada", "t1", 400, now + 60_000), 100, "the next minute");
    watches.sweep_at(now + 200_000);
    assert!(moqui_lib::sync::lock(&watches.checks).is_empty());
}

/// The tab `key` shows the record "T1" as what its screen is about, and is in view with `socket`.
fn at_record(watches: &Watches, key: &TabKey, socket: u64, viewers: bool, editing: bool) {
    let focus = Focus {
        entity: Arc::from(THING),
        id: Arc::from("T1"),
        key: 7,
        viewers,
        read: true,
    };
    assert!(watches.register(part(key, "s1", 1), watches.seen_now(vec![(7, 1)], vec![focus])));
    let mut live = live(&[("s1", 1)], 1);
    live.editing = editing;
    watches.show(key.clone(), session("S"), socket, live);
}

/// Those told, each with how many records others have open too.
fn told(watches: &Watches) -> Vec<(String, usize)> {
    let mut told: Vec<(String, usize)> = watches
        .take_people()
        .tabs
        .iter()
        .map(|news| (news.key.tab.to_string(), news.records.len()))
        .collect();
    told.sort();
    told
}

fn names(names: &[(&str, usize)]) -> Vec<(String, usize)> {
    names
        .iter()
        .map(|(name, count)| ((*name).to_string(), *count))
        .collect()
}

/// People at one record are told when another user comes, types or leaves, and of nothing else: not of the same user's
/// other tab, a tab out of view, or one whose screen shows no viewers.
#[test]
fn people_at_a_record_are_told_who_comes_and_goes() {
    let facade = open();
    let watches = facade.watches();
    let (ada, ada2, bob, cy) = (tab("ada", "a1"), tab("ada", "a2"), tab("bob", "b1"), tab("cy", "c1"));
    at_record(watches, &ada, 1, true, false);
    at_record(watches, &ada2, 2, true, false);
    at_record(watches, &cy, 3, false, false);
    assert!(told(watches).is_empty(), "one user, and one who is not shown");
    at_record(watches, &bob, 4, true, false);
    assert_eq!(told(watches), names(&[("a1", 1), ("a2", 1), ("b1", 1)]));
    assert!(told(watches).is_empty(), "told once");

    let shows = |key: &TabKey, socket: u64, visible: bool, editing: bool| {
        let mut live = live(&[("s1", 1)], 1);
        (live.visible, live.editing) = (visible, editing);
        watches.show(key.clone(), session("S"), socket, live);
    };
    shows(&bob, 4, true, true);
    assert_eq!(told(watches), names(&[("a1", 1), ("a2", 1)]), "he types");
    shows(&bob, 4, false, true);
    assert_eq!(
        told(watches),
        names(&[("a1", 0), ("a2", 0)]),
        "his tab is behind another"
    );
    shows(&bob, 4, true, true);
    assert_eq!(
        told(watches),
        names(&[("a1", 1), ("a2", 1)]),
        "and back: nothing changed for him"
    );
    let news = watches.take_people();
    assert!(news.tabs.is_empty());
    watches.people_not_told(&super::PeopleNews {
        key: ada.clone(),
        socket: 1,
        records: Vec::new(),
    });
    assert_eq!(
        told(watches),
        names(&[("a1", 1)]),
        "what did not reach it is told again"
    );
    shows(&bob, 4, true, false);
    shows(&bob, 4, true, true);
    assert_eq!(
        told(watches),
        names(&[("a1", 1), ("a2", 1)]),
        "he stopped and went on: who asked in between asks again"
    );
    assert!(told(watches).is_empty(), "once");
    shows(&ada, 1, true, true);
    shows(&ada, 1, true, false);
    assert_eq!(told(watches), names(&[("b1", 1)]), "what one did oneself is no news");
    for key in [&ada, &ada2] {
        watches.people_not_told(&super::PeopleNews {
            key: key.clone(),
            socket: 1,
            records: Vec::new(),
        });
    }
    assert_eq!(
        told(watches),
        names(&[("a1", 1), ("a2", 1)]),
        "neither tab was reached: that is no news of their user"
    );
    watches.clear_tab(&bob);
    assert_eq!(told(watches), names(&[("a1", 0), ("a2", 0)]));
}

/// Past the most users that are told apart, one who comes and goes is among the many and no news.
#[test]
fn one_of_very_many_at_a_record_is_no_news() {
    let facade = open();
    let watches = facade.watches();
    let users: Vec<TabKey> = (100..170).map(|at| tab(&format!("u{at}"), &format!("t{at}"))).collect();
    for (socket, key) in (1..).zip(&users) {
        at_record(watches, key, socket, true, false);
    }
    assert_eq!(told(watches).len(), 70);
    let types_twice = |at: usize| {
        for editing in [true, false] {
            let mut live = live(&[("s1", 1)], 1);
            live.editing = editing;
            watches.show(users[at].clone(), session("S"), at as u64 + 1, live);
        }
    };
    types_twice(69);
    assert!(told(watches).is_empty(), "the last of 70");
    types_twice(0);
    assert_eq!(told(watches).len(), 69, "one of the first is news to all others");
}

/// The people of another member of the cluster are told as those here are, and it is told of these.
#[test]
fn people_on_another_member_are_seen() {
    let facade = open();
    let watches = facade.watches();
    let ada = tab("ada", "a1");
    at_record(watches, &ada, 1, true, false);
    assert!(watches.take_people().share.is_empty(), "no other member has tabs");
    watches.announce_people(true);
    let here = |people: &[(&str, bool)]| super::Present {
        key: 7,
        people: people
            .iter()
            .map(|(user, editing)| super::Person {
                user: Arc::from(*user),
                editing: *editing,
                read: true,
            })
            .collect(),
    };
    assert_eq!(watches.take_people().share, [here(&[("ada", false)])]);
    watches.people_elsewhere("other", vec![here(&[("ada", false), ("bob", true)])]);
    let people = watches.take_people();
    assert_eq!((people.tabs.len(), people.share.len()), (1, 0), "{people:?}");
    let watchers = watches.watchers_of(7);
    assert_eq!(watchers.len(), 3);
    assert!(watchers
        .iter()
        .any(|one| &*one.key.user == "bob" && one.key.tab.is_empty() && one.editing));
    for editing in [false, true] {
        watches.people_elsewhere("other", vec![here(&[("ada", false), ("bob", editing)])]);
    }
    assert_eq!(told(watches), names(&[("a1", 1)]), "he stopped there and went on");
    watches.people_elsewhere("other", vec![here(&[("ada", false), ("bob", true)])]);
    assert!(told(watches).is_empty(), "told the same twice");
    watches.nobody_at("other");
    assert_eq!(told(watches), names(&[("a1", 0)]));
    watches.clear_tab(&ada);
    assert_eq!(watches.take_people().share, [here(&[])], "the last one left");
}

/// An agent at a page is among its people, also for one who is there alone and on another member, until its time is over.
#[test]
fn an_agent_at_a_page_is_among_its_people() {
    let facade = open();
    let watches = facade.watches();
    let ada = tab("ada", "a1");
    at_record(watches, &ada, 1, true, false);
    watches.announce_people(true);
    assert!(told(watches).is_empty());
    let at = |part: &str, millis, edits| watches.agent_at(7, ("agent:k", part), millis, edits);
    let edits = || {
        let agent = |one: &super::Watcher| one.key.user.starts_with("agent:").then_some(one.editing);
        watches.watchers_of(7).iter().find_map(agent)
    };
    at("tasks", 60_000, 60_000);
    let news = watches.take_people();
    assert_eq!((news.tabs.len(), news.share.len()), (1, 1), "{news:?}");
    assert!(watches
        .watchers_of(7)
        .iter()
        .any(|one| &*one.key.user == "agent:k:tasks" && one.editing));
    at("tasks", 60_000, 60_000);
    assert!(told(watches).is_empty(), "still there is no news");
    at("notes", 60_000, 20);
    assert_eq!(told(watches).len(), 1, "it went on to another part");
    assert_eq!((watches.watchers_of(7).len(), edits()), (2, Some(true)));
    std::thread::sleep(std::time::Duration::from_millis(40));
    assert_eq!(told(watches).len(), 1, "it is there, and edited nothing for a while");
    assert_eq!(edits(), Some(false));
    assert!(told(watches).is_empty());
    at("notes", 0, 0);
    assert_eq!(told(watches).len(), 1, "it is done");
    assert_eq!(watches.watchers_of(7).len(), 1);
}

/// Who made the last change is known for as long as someone has the record open.
#[test]
fn the_last_change_has_its_user() {
    let facade = open();
    let watches = facade.watches();
    let ada = tab("ada", "a1");
    at_record(watches, &ada, 1, true, false);
    assert_eq!(watches.last_change(7), None);
    let by = |user: Option<&str>| {
        Arc::new(super::Change {
            origin: super::Origin {
                user: user.map(Arc::from),
                ..Default::default()
            },
            fields: Vec::new(),
        })
    };
    watches.apply(&[(super::Record::Key(7), by(Some("bob")))]);
    assert_eq!(&*watches.last_change(7).unwrap().0, "bob");
    let again = Focus {
        entity: Arc::from(THING),
        id: Arc::from("T1"),
        key: 7,
        viewers: true,
        read: true,
    };
    assert!(watches.register(part(&ada, "s1", 2), watches.seen_now(vec![(7, 1)], vec![again])));
    assert_eq!(
        &*watches.last_change(7).unwrap().0,
        "bob",
        "the only page about it looked again"
    );
    watches.apply(&[(super::Record::Key(7), by(None))]);
    assert_eq!(watches.last_change(7), None, "a job");
    watches.apply(&[(super::Record::Key(7), by(Some("bob")))]);
    watches.clear_tab(&ada);
    assert_eq!(watches.last_change(7), None);
}

/// Two members of a cluster: what is committed on one is told to the tabs of the other, when it was read before; too many
/// changes at once become one word that anything may have changed.
#[test]
fn a_change_on_another_member_is_told_to_the_tabs_here() {
    let facades: [EntityFacade; 2] = open_members("");
    let [here, there] = [&facades[0], &facades[1]].map(EntityFacade::watches);
    let key = tab("ada", "t1");
    assert!(here.register(part(&key, "s1", 1), made_up(here, 0, 3)));
    here.show(key.clone(), session("s"), 1, live(&[("s1", 1)], 1));
    change(there, [1]);
    assert_eq!(there.take_shared(true), None, "nobody asked for them");
    there.share(true);
    change(there, [1, 7]);
    let shared = there.take_shared(true).unwrap();
    assert_eq!(
        (shared.changes.len(), shared.changes[0].keys.len(), shared.all),
        (1, 2, false)
    );
    assert_eq!(there.take_shared(true), None);
    here.receive(&facades[0], &shared);
    assert_eq!(here.take_news().len(), 1);
    change(there, [9]);
    here.receive(&facades[0], &there.take_shared(true).unwrap());
    assert!(here.take_news().is_empty(), "a record no tab shows");

    // read on the other member before the change came here, and registered here after it
    let read = there.seen_now(vec![(made_up_key(20), 0)], Vec::new());
    change(there, [20]);
    here.receive(&facades[0], &there.take_shared(true).unwrap());
    let seen = here.seen_elsewhere(read.records().to_vec(), Vec::new(), there.age_of(&read));
    assert!(here.register(part(&key, "s1", 2), seen));
    assert_eq!(here.take_news().len(), 1);

    for from in 0..9 {
        change(there, from * 1_000 + 100..from * 1_000 + 1_100);
    }
    let shared = there.take_shared(true).unwrap();
    assert!(shared.all && shared.changes.is_empty());
    here.receive(&facades[0], &shared);
    let news = here.take_news();
    assert!(news[0].scopes[0].lapsed, "{news:?}");

    // that anything may have changed is told to a page too that was being made when it was heard
    let making = made_up(here, 0, 3);
    here.receive(&facades[0], &shared);
    let _to_the_page_before = here.take_news();
    let made_after = made_up(here, 0, 3);
    assert!(here.register(part(&key, "s1", 3), making));
    assert!(only(here.take_news()).changed);
    assert!(here.register(part(&key, "s1", 4), made_after));
    assert!(here.take_news().is_empty(), "read after it");
    there.share(false);
    change(there, [1]);
    assert_eq!(there.take_shared(true), None);
}

/// What another member rendered was on its way here for a moment: a change of that time is told, and one of a while before it is not
/// told at each read again.
#[test]
fn a_page_of_another_member_is_not_told_of_what_it_shows_already() {
    let facades: [EntityFacade; 2] = open_members("");
    let [here, there] = [&facades[0], &facades[1]].map(EntityFacade::watches);
    let key = tab("ada", "t1");
    let mut load = 0;
    let mut told = |ago: u64, age: u64| {
        load += 1;
        let of = Arc::new(super::Change::default());
        moqui_lib::sync::lock(&here.ring).push(super::now() - ago, super::Record::Key(made_up_key(load)), &of);
        let read = there.seen_now(vec![(made_up_key(load), 0)], Vec::new());
        let seen = here.seen_elsewhere(read.records().to_vec(), Vec::new(), there.age_of(&read) + age);
        assert!(here.register(part(&key, "s1", load), seen));
        here.show(key.clone(), session("s"), 1, live(&[("s1", load)], load));
        !here.take_news().is_empty()
    };
    assert!(told(1_000, 0));
    assert!(!told(5_000, 0));
    // read from a replica, or long under way
    assert!(told(5_000, 4_000));
}

/// After a gap a few pages are read again at once, and of many not all at the same moment.
#[test]
fn many_pages_are_read_again_one_after_the_other_after_a_gap() {
    for (tabs, at_once) in [(50_u64, 50), (2_000, 200)] {
        let facade = open();
        let watches = facade.watches();
        for at in 0..tabs {
            let key = tab(&format!("u{at}"), "one");
            assert!(watches.register(part(&key, "main", 1), made_up(watches, at, 1)));
            watches.show(key, session("s1"), 1_000 + at, live(&[("main", 1)], 1));
        }
        watches.all_changed();
        let began = super::now();
        let counts: Vec<usize> = (0..=60)
            .map(|second| watches.take_news_at(began + second * 1_000).len())
            .collect();
        assert_eq!(counts.iter().sum::<usize>() as u64, tabs, "{counts:?}");
        assert!(counts.iter().all(|count| *count <= at_once), "{counts:?}");
        let last = counts.iter().rposition(|count| *count > 0).unwrap();
        assert!(last as u64 <= tabs * 12 / 1_000 + 1, "{counts:?}");
    }
}

/// The process's memory in use, in bytes.
#[cfg(target_os = "linux")]
fn resident() -> usize {
    let pages = std::fs::read_to_string("/proc/self/statm").unwrap();
    pages.split(' ').nth(1).unwrap().parse::<usize>().unwrap() * 4096
}

/// What a million watches cost, and the time of each step with them there. Every tab has the 100 records of its own and
/// 20 that a hundred tabs share. `cargo test --release -p moqui-entity --lib watch_scale -- --ignored --nocapture`
#[test]
#[ignore = "measures memory and time, in a release build"]
#[cfg(target_os = "linux")]
fn watch_scale() {
    use std::hint::black_box;
    use std::time::Instant;
    const TABS: u64 = 10_000;
    const OWN: u64 = 100;
    const SHARED: u64 = 20;
    let watches = Watches::default();
    limited(&watches, r#"max-records="2000000""#);
    let read = |at: u64| {
        let mut seen = made_up(&watches, at * OWN, OWN);
        let shared = 1 << 40 | (at / 100 * SHARED);
        seen.records
            .extend((shared..shared + SHARED).map(|key| (made_up_key(key), 1)));
        seen
    };
    let key = |at: u64| tab(&format!("user{}", at / 2), &format!("tab-0123456789abcdef-{at}"));
    let before = resident();
    let start = Instant::now();
    for at in 0..TABS {
        for (scope, from) in [("s1", 0), ("s2", 60)] {
            let mut seen = read(at);
            seen.records = seen.records[from..from + 60].to_vec();
            assert!(watches.register(part(&key(at), scope, 1), seen));
        }
        watches.show(key(at), session("s1"), at, live(&[("s1", 1), ("s2", 1)], 1));
    }
    let registered = start.elapsed();
    let stats = watches.stats();
    println!("{stats:?}");
    println!(
        "{} watches of {} records in {} tabs: {:.1} MB resident, {:.1} MB by its own count, {:.0} bytes a watch",
        stats.watches,
        stats.records,
        stats.tabs,
        (resident() - before) as f64 / 1e6,
        stats.bytes as f64 / 1e6,
        (resident() - before) as f64 / stats.watches as f64
    );
    println!(
        "register and show: {:.1} us a tab",
        registered.as_secs_f64() * 1e6 / TABS as f64
    );
    let time = |what: &str, calls: u64, body: &dyn Fn(u64)| {
        let start = Instant::now();
        for at in 0..calls {
            body(at);
        }
        println!("{what}: {:.0} ns", start.elapsed().as_secs_f64() * 1e9 / calls as f64);
    };
    let change = Arc::new(super::Change::default());
    time("whether to note a write", 100_000_000, &|_| {
        black_box(black_box(&watches).noting());
    });
    time("a change nobody watches", 1_000_000, &|at| {
        watches.publish(
            &[(super::Record::Key(made_up_key(at | 1 << 50)), Arc::clone(&change))],
            0,
        );
    });
    time("a change one tab watches", 1_000_000, &|at| {
        watches.publish(&[(super::Record::Key(made_up_key(at)), Arc::clone(&change))], 0);
    });
    time("the news of every tab", 1, &|_| {
        assert_eq!(watches.take_news().len(), 10_000)
    });
    watches.publish(&[(super::Record::AnyOf(1), change)], 0);
    time("an entity changed, 200,000 watches of it", 1, &|_| {
        assert_eq!(watches.take_news().len(), 10_000);
    });
    time("a sweep", 1, &|_| watches.sweep());
    time("a tab closed", TABS, &|at| watches.clear_tab(&key(at)));
    assert_eq!(watches.stats().records, 0);
    watches.sweep();
    println!(
        "{:.1} MB resident once all are gone",
        (resident() - before) as f64 / 1e6
    );
}

/// A form is there for as long as its part of the page is, with the fields its user's own page let them edit; not on a page
/// that says its viewers are not to be shown, and not for another user or on another socket.
#[test]
fn a_form_is_shared_while_its_page_shows_it() {
    let facade = open();
    let watches = facade.watches();
    let (ada, bob) = (tab("ada", "a1"), tab("bob", "b1"));
    let form = |fields: &[(&str, &str)]| Form {
        key: 70,
        record: 7,
        entity: Arc::from(THING),
        id: Arc::from("T1"),
        fields: fields
            .iter()
            .map(|(name, kind)| (Arc::from(*name), Arc::from(*kind)))
            .collect(),
    };
    let show = |key: &TabKey, load: u64, socket: u64, viewers: bool, forms: Vec<Form>| {
        let focus = Focus {
            entity: Arc::from(THING),
            id: Arc::from("T1"),
            key: 7,
            viewers,
            read: true,
        };
        let seen = watches.seen_now(vec![(7, 1)], vec![focus]);
        assert!(watches.register(
            part(key, "s1", load),
            seen.with_forms(forms.into_iter().map(Arc::new).collect())
        ));
        watches.show(key.clone(), session("S"), socket, live(&[("s1", load)], load));
    };
    show(&ada, 1, 1, true, vec![form(&[("name", "text")])]);
    show(&bob, 1, 2, true, vec![form(&[("name", "text"), ("pay", "number")])]);
    let new: Vec<TabKey> = watches.take_new_forms().into_iter().map(|(tab, _)| tab).collect();
    assert_eq!(new, [ada.clone(), bob.clone()]);
    assert!(watches.take_new_forms().is_empty());
    let at = |key: &TabKey, socket: u64| watches.form_of(key, socket, 70).map(|shown| shown.form);
    assert_eq!(at(&ada, 1).unwrap().kind("pay"), None);
    assert_eq!(at(&bob, 2).unwrap().kind("pay"), Some("number"));
    assert!(at(&ada, 2).is_none() && watches.form_of(&ada, 1, 71).is_none());
    assert_eq!(watches.tabs_with_form(70), [(ada.clone(), 1), (bob.clone(), 2)]);

    // the record whose people the tab hears of: the form's own, else what the screen is about
    let about = |record: u64| {
        let of_part = Form {
            key: 71,
            record,
            ..form(&[("name", "text")])
        };
        show(&ada, 1, 1, true, vec![of_part]);
        watches.form_of(&ada, 1, 71).map(|shown| shown.about)
    };
    assert_eq!((about(7), about(8)), (Some(7), Some(7)));

    // and a change of the form's record is named as one of that; of any other the page shows, it is not known whose it is
    let of_part = Form {
        record: 8,
        ..form(&[("name", "text")])
    };
    let seen = watches.seen_now(vec![(8, 1), (9, 1)], Vec::new());
    assert!(watches.register(part(&ada, "s2", 2), seen.with_forms(vec![Arc::new(of_part)])));
    watches.show(ada.clone(), session("S"), 1, live(&[("s1", 1), ("s2", 2)], 2));
    let _ = watches.take_news();
    let named = |record: u64| {
        let origin = super::Origin {
            user: Some(Arc::from("cy")),
            ..Default::default()
        };
        let change = super::Change {
            origin,
            ..Default::default()
        };
        watches.publish(&[(super::Record::Key(record), Arc::new(change))], 0);
        let told = watches.take_news().into_iter().flat_map(|news| news.scopes);
        told.flat_map(|scope| scope.focus)
            .map(|focus| focus.id.to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!((named(8), named(9)), (vec!["T1".to_string()], Vec::new()));
    assert_eq!(
        watches.last_change(7).map(|(user, _)| user.to_string()).as_deref(),
        Some("cy")
    );

    show(&ada, 2, 1, false, vec![form(&[("name", "text")])]);
    assert!(at(&ada, 1).is_none(), "nobody is shown there");
    show(&bob, 2, 2, true, Vec::new());
    assert!(at(&bob, 2).is_none() && watches.tabs_with_form(70).is_empty());
    assert_eq!(watches.mark_of("ada", 7), watches.mark_of("ada", 7));
    assert_ne!(watches.mark_of("ada", 7), watches.mark_of("ada", 8));
}

/// The key of the thing `id` and its entity's number, as a standing watch holds it.
fn thing(facade: &EntityFacade, id: &str) -> (u64, u32) {
    let key = super::record_key(facade, THING, &values(&[("thingId", text(id))]));
    (key.unwrap().unwrap(), facade.watches().number(THING))
}

const AT_ONCE: std::time::Duration = std::time::Duration::ZERO;

#[test]
fn a_standing_watch_is_told_of_changes_with_no_tab_open() {
    let facade = open();
    let watches = facade.watches();
    for id in ["T1", "T2"] {
        create(&facade, THING, &[("thingId", text(id)), ("label", text("one"))]);
    }
    assert!(!watches.noting() && !watches.any_standing());
    let one = thing(&facade, "T1");
    watches.stand("W1", vec![one], None);
    watches.stand("W2", vec![one, thing(&facade, "T2")], None);
    assert!(watches.noting() && watches.any_standing());
    assert!(watches.wait_standing(AT_ONCE).is_empty());

    relabel(&facade, "T1", "two");
    relabel(&facade, "T1", "three");
    let mut news = watches.wait_standing(AT_ONCE);
    news.sort_by(|a, b| a.watch.cmp(&b.watch));
    let told: Vec<_> = news.iter().map(|one| (&*one.watch, one.key, one.times)).collect();
    assert_eq!(told, [("W1", Some(one.0), 2), ("W2", Some(one.0), 2)]);
    assert_eq!(news[0].change.fields, [Arc::<str>::from("label")]);

    relabel(&facade, "T2", "two");
    let news = watches.wait_standing(AT_ONCE);
    assert_eq!(news.iter().map(|one| &*one.watch).collect::<Vec<_>>(), ["W2"]);

    // what another member committed is found there, by the same watch
    let elsewhere = super::Shared {
        changes: vec![super::SharedChange {
            keys: vec![one.0],
            ..Default::default()
        }],
        ..Default::default()
    };
    watches.receive(&facade, &elsewhere);
    assert!(watches.wait_standing(AT_ONCE).is_empty());

    // an edit of an open document is told as a commit is
    watches.changed_live(one.0, &Arc::default());
    assert_eq!(watches.wait_standing(AT_ONCE).len(), 2);

    watches.changed_live(one.0, &Arc::default());
    assert!(watches.stand_down("W1") && !watches.stand_down("W1"));
    assert_eq!(
        watches.wait_standing(AT_ONCE).len(),
        1,
        "one that ended is told nothing more"
    );
    assert!(watches.stand_down("W2"));
    assert!(!watches.noting());
    relabel(&facade, "T1", "four");
    assert!(watches.wait_standing(AT_ONCE).is_empty());
}

#[test]
fn a_standing_watch_misses_nothing_between_its_mark_and_its_start() {
    let facade = open();
    let watches = facade.watches();
    create(&facade, THING, &[("thingId", text("T1"))]);
    let one = thing(&facade, "T1");
    let interest = watches.take_interest();
    relabel(&facade, "T1", "before");
    let mark = watches.mark_now();
    relabel(&facade, "T1", "after");
    watches.stand("W1", vec![one], Some(mark));
    drop(interest);
    let news = watches.wait_standing(AT_ONCE);
    assert_eq!(news.iter().map(|one| one.times).collect::<Vec<_>>(), [1]);
    // held anew it holds the new records alone, and still counts once
    watches.stand("W1", vec![thing(&facade, "T2")], None);
    relabel(&facade, "T1", "again");
    assert!(watches.wait_standing(AT_ONCE).is_empty());
    assert_eq!(watches.standing().len(), 1);
    watches.stand_down("W1");
    assert!(!watches.noting());
}

/// A screen that is looked at again reads the same records, or others.
#[test]
fn a_standing_watch_found_on_the_same_records_again_is_told_of_nothing_twice() {
    let facade = open();
    let watches = facade.watches();
    for id in ["T1", "T2"] {
        create(&facade, THING, &[("thingId", text(id))]);
    }
    let (one, two) = (thing(&facade, "T1"), thing(&facade, "T2"));
    watches.stand("W1", vec![one], None);
    let mark = watches.mark_now();
    relabel(&facade, "T1", "seen");
    relabel(&facade, "T2", "not held yet");
    assert_eq!(watches.wait_standing(AT_ONCE).len(), 1);
    watches.stand_on("W1", &[one], mark);
    assert!(watches.wait_standing(AT_ONCE).is_empty());
    // with one more, what was committed since the look began is told
    watches.stand_on("W1", &[one, two], mark);
    let news = watches.wait_standing(AT_ONCE);
    assert!(news.iter().any(|told| told.key == Some(two.0)), "{news:?}");
    watches.stand_down("W1");
}

#[test]
fn a_standing_watch_is_told_when_which_records_changed_is_not_known() {
    let facade = open();
    let watches = facade.watches();
    create(&facade, THING, &[("thingId", text("T1"))]);
    let one = thing(&facade, "T1");
    let tx = facade.transactions_for(THING).unwrap();
    tx.run(TransactionAttribute::ForceNew, None, || {
        relabel(&facade, "T1", "before anyone watched");
        watches.stand("W1", vec![one], None);
        Ok(())
    })
    .unwrap();
    let news = watches.wait_standing(AT_ONCE);
    assert_eq!(news.iter().map(|one| one.key).collect::<Vec<_>>(), [None]);
    watches.stand_down("W1");
}

#[test]
fn who_waits_for_news_is_woken_by_them() {
    let facade = open();
    create(&facade, THING, &[("thingId", text("T1"))]);
    facade.watches().stand("W1", vec![thing(&facade, "T1")], None);
    let waiting = {
        let facade = facade.clone();
        std::thread::spawn(move || facade.watches().wait_standing(std::time::Duration::from_secs(10)))
    };
    let began = std::time::Instant::now();
    relabel(&facade, "T1", "two");
    assert_eq!(waiting.join().unwrap().len(), 1);
    assert!(began.elapsed() < std::time::Duration::from_secs(5));
}
