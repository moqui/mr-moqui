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

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use indexmap::IndexMap;
use moqui_lib::object::{basic_convert, Value};
use moqui_lib::sync::lock;

use super::{
    install, mark_sent, mark_viewed, origin_id, publish, subscribe, NotificationMessage, TopicMessage,
    ENTITY_CACHE_INVALIDATE, NOTIFICATION_MESSAGE,
};
use crate::context::{ExecutionContext, ExecutionContextFactory};
use crate::entity::EntityFacade;

const TOPIC: &str = "moqui.security.user.NotificationTopic";
const TOPIC_USER: &str = "moqui.security.user.NotificationTopicUser";
const MESSAGE: &str = "moqui.security.user.NotificationMessage";
const MESSAGE_USER: &str = "moqui.security.user.NotificationMessageUser";
const USER_ACCOUNT: &str = "moqui.security.UserAccount";
const GROUP_MEMBER: &str = "moqui.security.UserGroupMember";

fn unique(prefix: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!(
        "{prefix}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

fn stamp(millis: i64) -> Value {
    basic_convert(&Value::I64(millis), "Timestamp").value
}

fn open() -> (ExecutionContext, EntityFacade) {
    let ctx = ExecutionContextFactory::test_context();
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    (ctx, facade)
}

fn open_taped() -> (ExecutionContext, EntityFacade, Arc<Mutex<Vec<String>>>) {
    let ctx = ExecutionContextFactory::test_context();
    let tape = Arc::new(Mutex::new(Vec::new()));
    let facade = crate::testing::open_with_tape(Arc::clone(&tape));
    ctx.factory().set_entity(facade.clone());
    (ctx, facade, tape)
}

fn account(facade: &EntityFacade, user_id: &str, email: Option<&str>, terminate: Option<Value>) {
    let mut row = facade.make_value(USER_ACCOUNT).unwrap();
    row.set("userId", Value::string(user_id));
    row.set("username", Value::string(user_id));
    if let Some(email) = email {
        row.set("emailAddress", Value::string(email));
    }
    if let Some(terminate) = terminate {
        row.set("terminateDate", terminate);
    }
    row.create(facade).unwrap();
}

fn member(facade: &EntityFacade, group: &str, user_id: &str, from: Value, thru: Option<Value>) {
    let mut row = facade.make_value(GROUP_MEMBER).unwrap();
    row.set("userGroupId", Value::string(group));
    row.set("userId", Value::string(user_id));
    row.set("fromDate", from);
    if let Some(thru) = thru {
        row.set("thruDate", thru);
    }
    row.create(facade).unwrap();
}

fn topic_row(facade: &EntityFacade, name: &str, fields: &[(&str, &str)]) {
    let mut row = facade.make_value(TOPIC).unwrap();
    row.set("topic", Value::string(name));
    for (field, value) in fields {
        row.set(*field, Value::string(*value));
    }
    row.create(facade).unwrap();
}

fn topic_user(facade: &EntityFacade, topic: &str, user_id: &str, fields: &[(&str, &str)]) {
    let mut row = facade.make_value(TOPIC_USER).unwrap();
    row.set("topic", Value::string(topic));
    row.set("userId", Value::string(user_id));
    for (field, value) in fields {
        row.set(*field, Value::string(*value));
    }
    row.create(facade).unwrap();
}

fn text(row: &crate::entity::EntityValue, field: &str) -> String {
    row.get(field).and_then(Value::as_str).unwrap_or("").to_string()
}

fn select_count(sqls: &[String], table: &str) -> usize {
    let quoted = format!("\"{table}\"");
    sqls.iter()
        .filter(|sql| sql.to_ascii_uppercase().starts_with("SELECT") && sql.contains(&quoted))
        .count()
}

fn kept(body_title: &str) -> (super::Subscription, Arc<Mutex<Vec<TopicMessage>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let keep = Arc::clone(&seen);
    let title = body_title.to_string();
    let sub = subscribe(
        NOTIFICATION_MESSAGE,
        Arc::new(move |message| {
            if message.body.get("title").and_then(|value| value.as_str()) == Some(title.as_str()) {
                lock(&keep).push(message.clone());
            }
        }),
    )
    .unwrap();
    (sub, seen)
}

#[test]
fn recipients_dedup_group_explicit_terminated_and_all() {
    let (ctx, facade, tape) = open_taped();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let topic = "Desk";
    topic_row(&facade, topic, &[("description", "Desk notes")]);
    for user in ["alice", "bob", "carol", "eve", "quiet"] {
        account(&facade, user, None, None);
    }
    account(&facade, "dave", None, Some(stamp(1_000)));
    let past = stamp(1_000);
    member(&facade, "OPS", "bob", past.clone(), None);
    member(&facade, "OPS", "carol", past.clone(), None);
    member(&facade, "OPS", "old", past, Some(stamp(2_000)));
    let future = jiff::Timestamp::now()
        .as_millisecond()
        .saturating_add(30 * 24 * 60 * 60 * 1_000);
    member(&facade, "OPS", "future", stamp(future), None);
    topic_user(&facade, topic, "quiet", &[("receiveNotifications", "N")]);
    topic_user(
        &facade,
        topic,
        "eve",
        &[("allNotifications", "Y"), ("receiveNotifications", "N")],
    );
    let before = lock(&tape).len();
    let mut note = NotificationMessage::new();
    note.topic(topic)
        .user_group_id("OPS")
        .user_id("alice")
        .user_id("carol")
        .user_id("dave")
        .user_id("quiet")
        .user_id("ghost")
        .persist(false)
        .send()
        .unwrap();
    assert_eq!(
        note.notify_user_ids(),
        ["alice", "bob", "carol", "eve", "ghost"].as_slice()
    );
    let sqls = lock(&tape)[before..].to_vec();
    assert_eq!(select_count(&sqls, "notification_topic"), 1, "{sqls:?}");
    assert_eq!(select_count(&sqls, "notification_topic_user"), 1, "{sqls:?}");
    assert_eq!(select_count(&sqls, "user_group_member"), 1, "{sqls:?}");
    assert_eq!(select_count(&sqls, "user_account"), 1, "{sqls:?}");
}

/// Every message of a private topic goes only to a subscriber in its registered audience
/// (`TopicRegistration.subscriptionPermission`); a private topic with no registration has no such subscriber. A
/// topic that is not private keeps every subscriber.
#[test]
fn every_message_of_a_private_topic_goes_only_to_its_audience() {
    let (ctx, facade) = open();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    for user in ["held", "outside"] {
        account(&facade, user, None, None);
    }
    member(&facade, "AUDIENCE", "held", stamp(1_000), None);
    let mut grant = facade.make_value("moqui.security.UserGroupPermission").unwrap();
    grant.set("userGroupId", Value::string("AUDIENCE"));
    grant.set("userPermissionId", Value::string("TOPIC_AUDIENCE"));
    grant.set("fromDate", stamp(1_000));
    grant.create(&facade).unwrap();
    let mut registered = facade.make_value("moqui.server.TopicRegistration").unwrap();
    registered.set("topic", Value::string("Registered"));
    registered.set("subscriptionPermission", Value::string("TOPIC_AUDIENCE"));
    registered.create(&facade).unwrap();
    topic_row(&facade, "Registered", &[("isPrivate", "Y")]);
    topic_row(&facade, "Unregistered", &[("isPrivate", "Y")]);
    topic_row(&facade, "Open", &[]);
    for topic in ["Registered", "Unregistered", "Open"] {
        for user in ["held", "outside"] {
            topic_user(&facade, topic, user, &[("allNotifications", "Y")]);
        }
    }
    let sent_to = |topic: &str| {
        let mut note = NotificationMessage::new();
        note.topic(topic).persist(false).send().unwrap();
        note.notify_user_ids().to_vec()
    };
    assert_eq!(sent_to("Registered"), ["held"]);
    assert!(sent_to("Unregistered").is_empty());
    assert_eq!(sent_to("Open"), ["held", "outside"]);
}

/// COM-UI-032: a send inside a transaction writes its rows in it, which a find in the transaction sees and a rollback
/// takes away, and publishes nothing until it commits, then once for every recipient; nothing at all for a rollback.
/// With no transaction in place the send writes and publishes in the call, as before.
#[test]
fn a_send_in_a_transaction_waits_for_its_commit() {
    let (ctx, facade) = open();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    // the socket bus drops a message id it has seen, and the parallel tests' databases sequence the same ids
    facade.temp_set_sequenced_id_primary(MESSAGE, 3_300_000, 10);
    for user in ["alice", "bob"] {
        account(&facade, user, None, None);
    }
    let label = unique("waits");
    let (sub, seen) = kept(&label);
    let send = || {
        let mut body = IndexMap::default();
        body.insert("note".to_string(), Value::string("kept-body"));
        let mut note = NotificationMessage::new();
        note.topic("PersistTopic")
            .user_ids(["alice", "bob"])
            .persist(true)
            .title(&label)
            .message_map(body)
            .send()
            .unwrap();
        assert_eq!(note.notify_user_ids(), ["alice", "bob"].as_slice());
        note.notification_message_id().expect("the id at once").to_string()
    };
    let users_of = |id: &str| {
        let rows = facade
            .find(MESSAGE_USER)
            .unwrap()
            .eq("notificationMessageId", Value::string(id))
            .list()
            .unwrap();
        let mut users: Vec<String> = rows.values().iter().map(|row| text(row, "userId")).collect();
        users.sort();
        users
    };
    let message_of = |id: &str| {
        facade
            .find(MESSAGE)
            .unwrap()
            .eq("notificationMessageId", Value::string(id))
            .one()
            .unwrap()
    };

    // rolled back: no rows, no socket message
    facade.begin(MESSAGE, None).unwrap();
    let dropped = send();
    assert!(message_of(&dropped).is_some(), "the row is in the transaction");
    assert!(lock(&seen).is_empty(), "no socket message before the commit");
    facade.rollback(MESSAGE).unwrap();
    assert!(message_of(&dropped).is_none());
    assert!(users_of(&dropped).is_empty());
    assert!(lock(&seen).is_empty(), "nothing published for a rollback");

    // committed: one message, a row for each recipient, one socket message for both
    facade.begin(MESSAGE, None).unwrap();
    let id = send();
    assert_eq!(users_of(&id), ["alice", "bob"], "the rows are in the transaction");
    assert!(lock(&seen).is_empty(), "no socket message before the commit");
    facade.commit(MESSAGE).unwrap();
    let row = message_of(&id).expect("committed");
    assert_eq!(text(&row, "titleText"), label);
    assert!(text(&row, "messageJson").contains("kept-body"));
    assert!(row.get("sentDate").is_some_and(|value| !value.is_null()));
    assert_eq!(users_of(&id), ["alice", "bob"]);
    {
        let got = lock(&seen);
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(
            got[0]
                .body
                .get("notificationMessageId")
                .and_then(|value| value.as_str()),
            Some(id.as_str())
        );
        assert_eq!(
            got[0].body.get(super::ROUTE_USER_IDS),
            Some(&serde_json::json!(["alice", "bob"]))
        );
    }

    // no transaction: written and published in the call
    let now = send();
    assert!(message_of(&now).is_some());
    assert_eq!(users_of(&now), ["alice", "bob"]);
    assert_eq!(lock(&seen).len(), 2);
    drop(sub);

    mark_sent("", "alice").unwrap();
    mark_sent(&id, "alice").unwrap();
    let sent = facade
        .find(MESSAGE_USER)
        .unwrap()
        .eq("notificationMessageId", Value::string(&id))
        .eq("userId", Value::string("alice"))
        .one()
        .unwrap()
        .unwrap();
    assert!(sent.get("sentDate").is_some_and(|value| !value.is_null()));
    mark_viewed(&id, "alice").unwrap();
    let viewed = facade
        .find(MESSAGE_USER)
        .unwrap()
        .eq("notificationMessageId", Value::string(&id))
        .eq("userId", Value::string("alice"))
        .one()
        .unwrap()
        .unwrap();
    assert!(viewed.get("viewedDate").is_some_and(|value| !value.is_null()));
    assert!(mark_viewed("", "alice").is_err());
    assert!(mark_viewed(&id, "").is_err());
    assert!(mark_sent(&id, "").is_err());
}

/// A send in a transaction of its own inside another goes out at the inner commit, whatever the outer one does; a send
/// from a commit hook, where no transaction is in place, goes at once.
#[test]
fn a_send_goes_out_at_the_commit_of_its_own_transaction_or_at_once_from_a_hook() {
    let (ctx, facade) = open();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    account(&facade, "alice", None, None);
    let label = unique("inner");
    let (sub, seen) = kept(&label);
    let send = {
        let label = label.clone();
        move || {
            NotificationMessage::new()
                .topic("InnerTopic")
                .user_id("alice")
                .persist(false)
                .title(&label)
                .send()
                .unwrap();
        }
    };
    let tx = facade.transactions_for(MESSAGE).unwrap();

    facade.begin(MESSAGE, None).unwrap();
    tx.run(crate::transaction::TransactionAttribute::ForceNew, None, || {
        send();
        assert!(lock(&seen).is_empty(), "nothing before the inner commit");
        Ok::<(), moqui_lib::error::Error>(())
    })
    .unwrap();
    assert_eq!(lock(&seen).len(), 1, "out at the inner commit");
    facade.rollback(MESSAGE).unwrap();
    assert_eq!(lock(&seen).len(), 1, "the outer rollback takes nothing back");

    // in a commit hook no transaction is in place: the send is out before the hook returns
    let in_hook = Arc::new(Mutex::new(None));
    facade.begin(MESSAGE, None).unwrap();
    {
        let in_hook = Arc::clone(&in_hook);
        let seen = Arc::clone(&seen);
        tx.on_commit(move || {
            send();
            *lock(&in_hook) = Some(lock(&seen).len());
        })
        .unwrap();
    }
    facade.commit(MESSAGE).unwrap();
    assert_eq!(*lock(&in_hook), Some(2));
    assert_eq!(lock(&seen).len(), 2);
    drop(sub);
}

/// The stored message keeps its own showAlert, N unless show_alert was called; the topic's default is for the message
/// sent now. (What the sockets get is not checked here: a persisted message is published under its sequenced id, which
/// the in-memory databases of parallel tests repeat, so another test may have taken it.)
#[test]
fn a_stored_message_keeps_its_own_show_alert() {
    let (ctx, facade) = open();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    account(&facade, "alice", None, None);
    topic_row(&facade, "AlertTopic", &[("showAlert", "Y"), ("persistOnSend", "Y")]);
    let stored = |show: Option<bool>| {
        let mut note = NotificationMessage::new();
        note.topic("AlertTopic").user_id("alice").title("alerting");
        if let Some(show) = show {
            note.show_alert(show);
        }
        note.send().unwrap();
        let id = note.notification_message_id().unwrap().to_string();
        let row = facade
            .find(MESSAGE)
            .unwrap()
            .eq("notificationMessageId", Value::string(&id))
            .one()
            .unwrap()
            .expect("persisted row");
        text(&row, "showAlert")
    };
    assert_eq!(stored(None), "N");
    assert_eq!(stored(Some(true)), "Y");
    assert_eq!(stored(Some(false)), "N");
}

/// SEC-SCR-05: a caller's link is a URL taken as written, never a template, where `${...}` from a request or a record
/// would run as script; the topic's `linkTemplate` and the title still are templates.
#[test]
fn a_callers_link_is_not_expanded() {
    let (ctx, facade) = open();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    topic_row(&facade, "LinkTopic", &[("linkTemplate", "go/${label}")]);
    let message = || {
        let mut map = IndexMap::default();
        map.insert("label".to_string(), Value::string("L1"));
        map
    };
    let mut given = NotificationMessage::new();
    given
        .topic("LinkTopic")
        .title_template("Hello ${label}")
        .link("/apps/x?q=${label}")
        .message_map(message())
        .persist(false)
        .send()
        .unwrap();
    assert_eq!(given.link_text(), Some("/apps/x?q=${label}"));
    assert_eq!(given.title_text(), Some("Hello L1"));
    let mut topic = NotificationMessage::new();
    topic
        .topic("LinkTopic")
        .message_map(message())
        .persist(false)
        .send()
        .unwrap();
    assert_eq!(topic.link_text(), Some("go/L1"));
}

/// A topic's links are its `linkTemplate` and then those added, by their order, each once and without the empty ones; one
/// that does not expand is left out alone. The links a message gives are its only ones. With one link nobody's groups or
/// account are read for it.
#[test]
fn a_topics_links_are_its_own_and_then_those_added() {
    use super::links::{given, of_topic};
    let (ctx, facade, tape) = open_taped();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    topic_row(&facade, "Many", &[("linkTemplate", "/a/${id}")]);
    topic_row(&facade, "Single", &[("linkTemplate", "/a/${id}")]);
    for (link_id, sequence, template) in [
        ("LAST", 30, "/c/${id}"),
        ("AGAIN", 20, "/a/${id}"),
        ("OTHER_KIND", 10, "${kind === 'bill' ? '/b/' + id : ''}"),
        ("BROKEN", 25, "/x/${id.nothing.here}"),
        ("NOT_FOLLOWED", 26, "file:///x"),
    ] {
        let mut row = facade.make_value("moqui.security.user.NotificationTopicLink").unwrap();
        row.set("topic", Value::string("Many"));
        row.set("topicLinkId", Value::string(link_id));
        row.set("sequenceNum", Value::I64(sequence));
        row.set("linkTemplate", Value::string(template));
        row.create(&facade).unwrap();
    }
    let topic = facade
        .find(TOPIC)
        .unwrap()
        .eq("topic", Value::string("Many"))
        .one()
        .unwrap();
    let of_kind = |kind: &str| {
        let mut message = IndexMap::default();
        message.insert("id".to_string(), Value::string("7"));
        message.insert("kind".to_string(), Value::string(kind));
        of_topic(&facade, "Many", topic.as_ref(), &message).unwrap()
    };
    assert_eq!(of_kind("order"), ["/a/7", "/c/7"]);
    assert_eq!(of_kind("bill"), ["/a/7", "/b/7", "/c/7"]);
    assert_eq!(given("Many", &["/mine"]), ["/mine"]);
    assert_eq!(
        given("Many", &["/mine", "file:///x", "/yours", "/mine"]),
        ["/mine", "/yours"]
    );

    account(&facade, "alice", None, None);
    let before = lock(&tape).len();
    let mut note = NotificationMessage::new();
    let mut message = IndexMap::default();
    message.insert("id".to_string(), Value::string("7"));
    note.topic("Single")
        .user_id("alice")
        .message_map(message)
        .persist(false)
        .send()
        .unwrap();
    assert_eq!(note.link_text(), Some("/a/7"));
    let sqls = lock(&tape)[before..].to_vec();
    assert_eq!(select_count(&sqls, "user_group_member"), 0, "{sqls:?}");
    assert_eq!(select_count(&sqls, "user_account"), 1, "{sqls:?}");
}

/// A notification's link is a path or a web, mail or phone address, by the browser's rule; the message goes without
/// another.
#[test]
fn a_link_is_a_path_or_a_web_mail_or_phone_address() {
    use super::message::followable_link;
    for link in [
        "/apps/x?next=a:b",
        "apps/x",
        "?a=1",
        "#top",
        "https://example.com/",
        "HTTP://example.com/",
        "mailto:a@example.com",
        "tel:+15550100",
        "1:2",
    ] {
        assert_eq!(followable_link(link).as_deref(), Some(link));
    }
    assert_eq!(followable_link(" /apps/x ").as_deref(), Some("/apps/x"));
    for link in [
        "",
        " ",
        "javascript:x",
        " java\nscript:x",
        "\u{1}data:text/html,x",
        "/apps\t/x",
        "/apps/x\n",
        "https://example.com/\u{7f}",
        "https://example.com/\u{85}",
        "file:///x",
        "app+x.y-z:1",
    ] {
        assert_eq!(followable_link(link), None, "{link:?}");
    }
    let (ctx, facade) = open();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    topic_row(&facade, "SchemeTopic", &[]);
    let mut sent = NotificationMessage::new();
    sent.topic("SchemeTopic")
        .title_template("Hello")
        .link("file:///x")
        .persist(false)
        .send()
        .unwrap();
    assert_eq!((sent.title_text(), sent.link_text()), (Some("Hello"), Some("")));
}

#[test]
fn subscriber_receives_one_message() {
    let (ctx, facade) = open();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let label = unique("Hello");
    let title = format!("Hello {label}");
    topic_row(
        &facade,
        "HelloTopic",
        &[
            ("titleTemplate", "ignored ${label}"),
            ("linkTemplate", "go/${label}"),
            ("errorTitleTemplate", "bad ${label}"),
        ],
    );
    let (sub, seen) = kept(&title);
    let mut message = IndexMap::default();
    message.insert("label".to_string(), Value::string(&label));
    let mut note = NotificationMessage::new();
    note.topic("HelloTopic")
        .title_template("Hello ${label}")
        .message_map(message)
        .persist(false)
        .send()
        .unwrap();
    assert_eq!(note.title_text(), Some(title.as_str()));
    assert_eq!(note.link_text(), Some(format!("go/{label}").as_str()));
    crate::script::set_context_name("label", Value::string("changed")).unwrap();
    assert_eq!(note.title_text(), Some(title.as_str()));
    assert_eq!(note.link_text(), Some(format!("go/{label}").as_str()));
    let got = lock(&seen);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].origin_id, origin_id());
    assert!(!got[0].message_id.is_empty());
    assert!(got[0]
        .body
        .get("notificationMessageId")
        .is_some_and(|value| value.is_null()));
    drop(got);
    drop(sub);

    let bad = unique("bad");
    topic_row(
        &facade,
        "DangerTopic",
        &[
            ("titleTemplate", "ok ${label}"),
            ("errorTitleTemplate", "bad ${label}"),
            ("typeString", "danger"),
        ],
    );
    let mut message = IndexMap::default();
    message.insert("label".to_string(), Value::string(&bad));
    let mut note = NotificationMessage::new();
    note.topic("DangerTopic")
        .message_map(message)
        .persist(false)
        .send()
        .unwrap();
    assert_eq!(note.title_text(), Some(format!("bad {bad}").as_str()));
}

#[test]
fn same_message_id_delivers_once() {
    install();
    install();
    let id = unique("msg");
    let seen = Arc::new(Mutex::new(0_u32));
    let count = Arc::clone(&seen);
    let watch = id.clone();
    let _sub = subscribe(
        NOTIFICATION_MESSAGE,
        Arc::new(move |message| {
            if message.message_id == watch {
                *lock(&count) += 1;
            }
        }),
    )
    .unwrap();
    let message = TopicMessage {
        origin_id: origin_id().to_string(),
        message_id: id,
        body: serde_json::Value::Null,
    };
    publish(NOTIFICATION_MESSAGE, &message).unwrap();
    publish(NOTIFICATION_MESSAGE, &message).unwrap();
    assert_eq!(*lock(&seen), 1);

    let cache_id = unique("cache");
    let cache_seen = Arc::new(Mutex::new(0_u32));
    let cache_count = Arc::clone(&cache_seen);
    let watch = cache_id.clone();
    let _cache = subscribe(
        ENTITY_CACHE_INVALIDATE,
        Arc::new(move |message| {
            if message.message_id == watch {
                *lock(&cache_count) += 1;
            }
        }),
    )
    .unwrap();
    let cache = TopicMessage {
        origin_id: origin_id().to_string(),
        message_id: cache_id,
        body: serde_json::Value::Null,
    };
    publish(ENTITY_CACHE_INVALIDATE, &cache).unwrap();
    publish(ENTITY_CACHE_INVALIDATE, &cache).unwrap();
    assert_eq!(*lock(&cache_seen), 2);
    let err = publish(
        "no-such",
        &TopicMessage {
            origin_id: origin_id().to_string(),
            message_id: unique("nope"),
            body: serde_json::Value::Null,
        },
    )
    .unwrap_err();
    assert!(err.to_string().contains("unknown topic"), "{err}");
}

#[test]
fn email_failure_does_not_fail_send() {
    let (ctx, facade) = open();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let title = unique("mail");
    topic_row(
        &facade,
        "MailTopic",
        &[("emailNotifications", "Y"), ("emailTemplateId", "NOTE")],
    );
    account(&facade, "alice", Some("alice@example.com"), None);
    ctx.message().add_error("keep-me");
    let (sub, seen) = kept(&title);
    let mut note = NotificationMessage::new();
    note.topic("MailTopic")
        .user_id("alice")
        .title(&title)
        .persist(false)
        .send()
        .unwrap();
    assert_eq!(ctx.message().errors(), ["keep-me".to_string()]);
    assert_eq!(lock(&seen).len(), 1);
    drop(sub);
}

#[test]
fn job_error_publishes_danger_with_job_name() {
    let (ctx, facade) = open();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let job = unique("job");
    // an error that quotes text with an expression in it: the title shows it as it is, nothing in it runs
    let error = unique("broke") + " ${'run' + 'ning'}";
    let seen = Arc::new(Mutex::new(Vec::new()));
    let keep = Arc::clone(&seen);
    let watch = job.clone();
    let _sub = subscribe(
        NOTIFICATION_MESSAGE,
        Arc::new(move |message| {
            let name = message
                .body
                .get("message")
                .and_then(|value| value.get("jobName"))
                .and_then(|value| value.as_str());
            if name == Some(watch.as_str()) {
                lock(&keep).push(message.clone());
            }
        }),
    )
    .unwrap();
    crate::service::send_job_error_notification(&job, "run-1", &error);
    let got = lock(&seen);
    assert_eq!(got.len(), 1);
    assert_eq!(
        got[0].body.get("topic").and_then(|value| value.as_str()),
        Some("ServiceJobError")
    );
    assert_eq!(got[0].body.get("type").and_then(|value| value.as_str()), Some("danger"));
    assert_eq!(
        got[0]
            .body
            .get("message")
            .and_then(|value| value.get("errors"))
            .and_then(|value| value.as_str()),
        Some(error.as_str())
    );
    assert_eq!(
        got[0]
            .body
            .get("message")
            .and_then(|value| value.get("message"))
            .and_then(|value| value.as_str()),
        Some(error.as_str())
    );
    let title = got[0].body.get("title").and_then(|value| value.as_str()).unwrap_or("");
    assert!(title.contains(&job), "{title}");
    assert!(title.ends_with(&error), "{title}");
    assert!(!title.contains("running"), "{title}");
    drop(got);
    let rows = facade
        .find(MESSAGE)
        .unwrap()
        .eq("topic", Value::string("ServiceJobError"))
        .list()
        .unwrap();
    assert!(rows.is_empty());
}

#[test]
fn job_error_notification_failure_does_not_panic() {
    crate::service::send_job_error_notification("orphan-job", "run-9", "no facade");
}

/// The app fields: a reason by its short name or id, the record, the actor and the app are stored on the
/// `NotificationMessage` row and sent in the wrapped message, beside the topic's inbox; the actor is the user who sent
/// it unless set.
#[test]
fn reason_record_actor_and_app_are_stored_and_sent() {
    let (ctx, facade) = open();
    let _entered = ctx.enter();
    let sender = unique("sender");
    account(&facade, &sender, None, None);
    let recipient = unique("recipient");
    account(&facade, &recipient, None, None);
    {
        let _authz = ctx.disable_authz();
        crate::user::internal_login_user(&sender).unwrap();
    }
    let topic = unique("Fields");
    topic_row(
        &facade,
        &topic,
        &[("description", "Fields"), ("inboxEnumId", "NinUpdates")],
    );
    let title = unique("Assigned");
    let send = |persist: bool| {
        let mut note = NotificationMessage::new();
        note.topic(&topic)
            .user_id(&recipient)
            .title(&title)
            .reason("assignment")
            .record("moqui.test.Task", "TASK1")
            .app_name("Hub")
            .persist(persist)
            .send()
            .unwrap();
        note
    };
    let note = send(true);
    assert_eq!(note.reason_enum_id(), Some("NrAssignment"));
    let id = note.notification_message_id().unwrap().to_string();
    let _authz = ctx.disable_authz();
    let row = facade
        .find(MESSAGE)
        .unwrap()
        .eq("notificationMessageId", Value::string(&id))
        .one()
        .unwrap()
        .unwrap();
    for (field, expected) in [
        ("reasonEnumId", "NrAssignment"),
        ("recordEntityName", "moqui.test.Task"),
        ("recordId", "TASK1"),
        ("actorUserId", sender.as_str()),
        ("appName", "Hub"),
    ] {
        assert_eq!(text(&row, field), expected, "{field}");
    }
    // (a persisted message is published under its sequenced id, which the in-memory databases of the tests repeat)
    let (sub, seen) = kept(&title);
    send(false);
    let got = lock(&seen);
    assert_eq!(got.len(), 1);
    let body = &got[0].body;
    assert_eq!(
        body.get("reasonEnumId").and_then(|value| value.as_str()),
        Some("NrAssignment")
    );
    assert_eq!(body.get("recordId").and_then(|value| value.as_str()), Some("TASK1"));
    assert_eq!(
        body.get("actorUserId").and_then(|value| value.as_str()),
        Some(sender.as_str())
    );
    assert_eq!(body.get("appName").and_then(|value| value.as_str()), Some("Hub"));
    assert_eq!(
        body.get("inboxEnumId").and_then(|value| value.as_str()),
        Some("NinUpdates")
    );
    // the fields Java sends are still there
    assert_eq!(body.get("title").and_then(|value| value.as_str()), Some(title.as_str()));
    assert_eq!(body.get("topic").and_then(|value| value.as_str()), Some(topic.as_str()));
    drop(got);
    drop(sub);

    // an actor set wins over the sender, an enumId is kept as it is, and a topic without a record is in Notifications
    let title = unique("Mentioned");
    let (sub, seen) = kept(&title);
    let mut note = NotificationMessage::new();
    note.topic(unique("NoRow"))
        .user_id(&recipient)
        .title(&title)
        .reason("NrMention")
        .actor_user_id("someone")
        .persist(false)
        .send()
        .unwrap();
    let got = lock(&seen);
    let body = &got[0].body;
    assert_eq!(
        body.get("reasonEnumId").and_then(|value| value.as_str()),
        Some("NrMention")
    );
    assert_eq!(
        body.get("actorUserId").and_then(|value| value.as_str()),
        Some("someone")
    );
    assert_eq!(
        body.get("inboxEnumId").and_then(|value| value.as_str()),
        Some("NinNotifications")
    );
    assert!(body.get("recordEntityName").is_some_and(serde_json::Value::is_null));
    drop(got);
    drop(sub);
}

/// Every topic the cluster carries exists on the bus, so a member can subscribe to it and a peer's message applies
/// (component-deploy was missing once, and its subscription failed with "unknown topic").
#[test]
fn every_cluster_topic_can_be_subscribed_and_published() {
    install();
    for topic in super::TOPICS {
        let seen = Arc::new(Mutex::new(0_usize));
        let counter = Arc::clone(&seen);
        let sub = subscribe(
            topic,
            Arc::new(move |_message: &TopicMessage| {
                *lock(&counter) += 1;
            }),
        )
        .unwrap_or_else(|err| panic!("{topic}: {err}"));
        let message = TopicMessage {
            origin_id: "elsewhere".to_string(),
            message_id: unique("topic"),
            body: serde_json::json!({}),
        };
        publish(topic, &message).unwrap_or_else(|err| panic!("{topic}: {err}"));
        assert!(*lock(&seen) >= 1, "{topic} reached no listener");
        drop(sub);
    }
}
