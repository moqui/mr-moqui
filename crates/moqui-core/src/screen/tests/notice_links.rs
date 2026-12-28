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
//! The links of a notification with more than one, the topic's or its own: each recipient gets the first whose page they may open.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use indexmap::IndexMap;
use moqui_lib::object::Value;
use moqui_lib::sync::lock;

use super::World;
use crate::context::ExecutionContextFactory;
use crate::notify::{subscribe, NotificationMessage, TopicMessage, NOTIFICATION_MESSAGE, ROUTE_USER_IDS};

const FIRST: &str = "/qapps/Buy?orderId=A%201";
const SECOND: &str = "/qapps/Shop?orderId=A%201";

/// A root with two apps, `Buy` and `Shop`, each for the user group of its name.
fn world(name: &str, tape: &Arc<Mutex<Vec<String>>>) -> (World, PathBuf) {
    let dir = std::env::temp_dir().join(format!("moqui-notice-links-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Root/apps")).unwrap();
    let write = |path: &str, text: &str| std::fs::write(dir.join(path), text).unwrap();
    let frame = |auth: &str| {
        format!(
            r#"<screen require-authentication="{auth}"><subscreens/><widgets><subscreens-active/></widgets></screen>"#
        )
    };
    write("Root.xml", &frame("false"));
    write("Root/apps.xml", &frame("false"));
    for app in ["Buy", "Shop"] {
        write(
            &format!("Root/apps/{app}.xml"),
            r#"<screen require-authentication="true"><widgets><label text="page"/></widgets></screen>"#,
        );
    }
    let conf = format!(
        r#"<moqui-conf><webapp-list><webapp name="webroot"><root-screen host=".*" location="{}"/></webapp></webapp-list>
        <artifact-execution-facade><artifact-execution type="AT_XML_SCREEN" authz-enabled="true"/></artifact-execution-facade>
        </moqui-conf>"#,
        location(&dir, "Root.xml")
    );
    let world = World::open_on(
        ExecutionContextFactory::test_context_with_conf(&conf),
        crate::testing::open_with_tape(Arc::clone(tape)),
    );
    world.grant_screen("BUY_VIEW", "BUY", &location(&dir, "Root/apps/Buy.xml"), "AUTHZT_ALWAYS");
    world.grant_screen(
        "SHOP_VIEW",
        "SHOP",
        &location(&dir, "Root/apps/Shop.xml"),
        "AUTHZT_ALWAYS",
    );
    row(
        &world,
        "NotificationTopic",
        &[
            ("topic", "Approve"),
            ("titleTemplate", "Order ${orderId}"),
            ("linkTemplate", "/qapps/Buy?orderId=${encodeURIComponent(orderId)}"),
            ("emailNotifications", "N"),
        ],
    );
    row(
        &world,
        "NotificationTopicLink",
        &[
            ("topic", "Approve"),
            ("topicLinkId", "SHOP"),
            ("linkTemplate", "/qapps/Shop?orderId=${encodeURIComponent(orderId)}"),
        ],
    );
    (world, dir)
}

fn location(dir: &Path, name: &str) -> String {
    dir.join(name).to_string_lossy().into_owned()
}

fn row(world: &World, entity: &str, fields: &[(&str, &str)]) {
    let mut row = world
        .facade
        .make_value(&format!("moqui.security.user.{entity}"))
        .unwrap();
    for (name, value) in fields {
        row.set(*name, Value::string(*value));
    }
    row.create(&world.facade).unwrap();
}

fn send(users: &[String], persist: bool) -> NotificationMessage {
    let mut body = IndexMap::default();
    body.insert("orderId".to_string(), Value::string("A 1"));
    let mut note = NotificationMessage::new();
    note.topic("Approve")
        .user_ids(users.iter().map(String::as_str))
        .message_map(body)
        .persist(persist)
        .send()
        .unwrap();
    note
}

fn names(users: &[&str]) -> Vec<String> {
    users.iter().map(ToString::to_string).collect()
}

/// The first link for who may open it, and for who may open none; the next for who may open only that. The socket's
/// message, the stored notice and what a list reads of it agree, and nothing is recorded in a recipient's name.
#[test]
fn each_recipient_gets_the_first_link_they_may_open() {
    let (world, dir) = world("first", &Arc::default());
    let context = world.factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    // the socket bus drops a message id it has seen, and the parallel tests' databases sequence the same ids
    world
        .facade
        .temp_set_sequenced_id_primary("moqui.security.user.NotificationMessage", 7_700_000, 10);
    world.user("buyer", Some("BUY"));
    world.user("shop1", Some("SHOP"));
    world.user("shop2", Some("SHOP"));
    world.user("nobody", None);
    world.user("sender", None);
    crate::user::session::set_user("sender", "sender");
    let seen: Arc<Mutex<Vec<TopicMessage>>> = Arc::default();
    let keep = Arc::clone(&seen);
    let _subscription = subscribe(
        NOTIFICATION_MESSAGE,
        Arc::new(move |message| {
            if message.body.get("topic").and_then(|topic| topic.as_str()) == Some("Approve") {
                lock(&keep).push(message.clone());
            }
        }),
    )
    .unwrap();

    let note = send(&names(&["buyer", "nobody", "shop1", "shop2"]), true);
    let id = note.notification_message_id().unwrap().to_string();
    assert_eq!(note.link_text(), Some(FIRST));
    assert_eq!(
        crate::user::current_user_id().unwrap().as_deref(),
        Some("sender"),
        "the sender is who they were"
    );

    let published: Vec<_> = lock(&seen)
        .iter()
        .filter(|message| message.body["notificationMessageId"] == id.as_str())
        .map(|message| (message.body["link"].clone(), message.body[ROUTE_USER_IDS].clone()))
        .collect();
    assert_eq!(
        published,
        [
            (FIRST.into(), serde_json::json!(["buyer", "nobody"])),
            (SECOND.into(), serde_json::json!(["shop1", "shop2"])),
        ]
    );

    let listed = |id: &str, user: &str| {
        let row = world
            .facade
            .find("moqui.security.user.NotificationMessageByUser")
            .unwrap()
            .eq("notificationMessageId", Value::string(id))
            .eq("userId", Value::string(user))
            .one()
            .unwrap()
            .unwrap();
        row.get("linkText").and_then(Value::as_str).map(str::to_string)
    };
    for (user, link) in [
        ("buyer", FIRST),
        ("nobody", FIRST),
        ("shop1", SECOND),
        ("shop2", SECOND),
    ] {
        assert_eq!(listed(&id, user).as_deref(), Some(link), "{user}");
    }
    // the links a message has of its own take the place of the topic's, and are chosen from alike
    let mut own = NotificationMessage::new();
    own.topic("Approve")
        .user_ids(["buyer", "shop1"])
        .links(["/qapps/Shop?own=1", "/qapps/Buy?own=1"])
        .persist(true)
        .send()
        .unwrap();
    let own = own.notification_message_id().unwrap();
    assert_eq!(listed(own, "shop1").as_deref(), Some("/qapps/Shop?own=1"));
    assert_eq!(listed(own, "buyer").as_deref(), Some("/qapps/Buy?own=1"));
    for entity in [
        "moqui.security.ArtifactAuthzFailure",
        "moqui.security.UserLoginHistory",
        "moqui.server.Visit",
    ] {
        assert_eq!(world.facade.find(entity).unwrap().count().unwrap(), 0, "{entity}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Recipients in the same user groups are asked for once, so a hundred more of them cost no more reads.
#[test]
fn recipients_in_the_same_groups_are_asked_for_once() {
    let tape = Arc::default();
    let (world, dir) = world("once", &tape);
    let context = world.factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    let mut everyone = Vec::new();
    for index in 0..60 {
        let user = format!("shop{index}");
        world.user(&user, Some("SHOP"));
        everyone.push(user);
    }
    let reads = |users: &[String]| {
        let before = lock(&tape).len();
        let note = send(users, false);
        assert_eq!(note.notify_user_ids().len(), users.len());
        lock(&tape)[before..]
            .iter()
            .filter(|sql| sql.to_ascii_uppercase().starts_with("SELECT"))
            .count()
    };
    reads(&everyone[..2]);
    assert_eq!(reads(&everyone[..2]), reads(&everyone));
    let _ = std::fs::remove_dir_all(&dir);
}
