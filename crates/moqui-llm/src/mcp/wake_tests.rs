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

//! Agents outside that are woken for what they watch ([`crate::agent_watch::endpoint`]), on the in-memory database with a
//! receiver on loopback: what is sent and when, what ends or holds it, and the services an administrator sets it up with.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use moqui_core::context::ExecutionContext;
use moqui_core::user;
use moqui_lib::object::{to_plain_string, Value};
use serde_json::{json, Value as Json};

use super::tests::{bed_with_pools, grant, login_key, row, Bed, OTHER, USER};
use super::watch_tests::{key_changes, other_changes, stored, text, until, watch, watched, EMAIL};
use crate::a2a::push as outbox;
use crate::agent_watch::{keeper, WATCH};
use crate::run::{now_millis, quietly, stamp};
use crate::text_of;

const ADMIN: &str = "mcp.admin";
const ENDPOINT: &str = "moqui.agent.AgentWakeEndpoint";
const DELIVERY: &str = "moqui.agent.AgentPushDelivery";
const STORE: &str = "org.moqui.agent.RemoteAgentServices.store#AgentWakeEndpoint";
const TOKEN: &str = "hook-secret";

/// A receiver on loopback.
struct Hook {
    url: String,
    /// What it answers.
    status: Arc<AtomicU16>,
    /// It keeps its next answer back while this is set.
    holds: Arc<AtomicBool>,
    /// The requests it got, each with its headers.
    got: mpsc::Receiver<String>,
}

impl Hook {
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/hook", listener.local_addr().unwrap());
        let status = Arc::new(AtomicU16::new(200));
        let (tx, got) = mpsc::channel();
        let answers = Arc::clone(&status);
        let holds = Arc::new(AtomicBool::new(false));
        let held = Arc::clone(&holds);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                let (mut seen, mut chunk) = (Vec::new(), [0_u8; 8192]);
                // the bodies are small, and end with the object they are
                while let Ok(count) = stream.read(&mut chunk) {
                    seen.extend_from_slice(&chunk[..count]);
                    if count == 0 || seen.ends_with(b"}") {
                        break;
                    }
                }
                let status = answers.load(Ordering::SeqCst);
                let sent = tx.send(String::from_utf8_lossy(&seen).into_owned());
                while held.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(10));
                }
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
                );
                if sent.is_err() {
                    return;
                }
            }
        });
        Self {
            url,
            status,
            holds,
            got,
        }
    }

    fn answers(&self, status: u16) {
        self.status.store(status, Ordering::SeqCst);
    }

    /// The headers in lower case and the body of the one request it got since.
    fn one(&self) -> (String, Json) {
        let request = self.got.try_recv().expect("a wake was sent");
        assert!(self.got.try_recv().is_err(), "one wake alone");
        let (head, body) = request.split_once("\r\n\r\n").unwrap();
        (head.to_ascii_lowercase(), serde_json::from_str(body).unwrap())
    }

    fn none(&self) {
        assert!(self.got.try_recv().is_err(), "no wake");
    }
}

/// A bed whose keeper wakes, each wake tried `attempts` times, with an administrator of the agents.
fn waking(settings: &str, attempts: u32) -> Bed {
    let bed = watched(bed_with_pools(
        &format!(
            r#"/><a2a><push allow-hosts="127.0.0.1" max-attempts="{attempts}"/></a2a><agent-watch enabled="true" quiet-seconds="0"
                longest-quiet-seconds="0" {settings}"#
        ),
        "",
        moqui_core::service::ServicePools::inline(),
    ));
    let _entered = bed.ctx.enter();
    row(
        &bed.facade,
        "moqui.security.UserAccount",
        &[("userId", ADMIN), ("username", ADMIN), ("userFullName", ADMIN)],
    );
    grant(&bed, ADMIN, "AgentAdmin");
    row(
        &bed.facade,
        "moqui.security.user.NotificationTopic",
        &[
            ("topic", "AgentInbox"),
            ("persistOnSend", "Y"),
            ("receiveNotifications", "Y"),
        ],
    );
    drop(_entered);
    bed
}

/// Call the service `name` as `caller`: what it answers, and its errors.
fn serve(caller: &str, name: &str, parameters: Json) -> (BTreeMap<String, Value>, String) {
    let parameters = match moqui_lib::json::from_json(&parameters) {
        Value::Map(map) => map.into_iter().collect(),
        _ => BTreeMap::new(),
    };
    user::as_user(caller, || {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        let out = moqui_core::service::sync(name, &parameters).unwrap_or_default();
        let errors = ExecutionContext::with_current(|ec| ec.message().errors().join("\n"));
        (out, errors.unwrap_or_default())
    })
    .unwrap()
}

fn field(out: &BTreeMap<String, Value>, name: &str) -> String {
    out.get(name).map(to_plain_string).unwrap_or_default()
}

/// How the connection of `user_id` that was made last is named to an administrator.
fn connection(user_id: &str) -> String {
    let (out, errors) = serve(
        ADMIN,
        "org.moqui.agent.RemoteAgentServices.find#WakeConnections",
        json!({"userId": user_id}),
    );
    assert_eq!(errors, "");
    let list = moqui_lib::json::to_json(&out["connectionList"]);
    text(&list[0], "connection").to_string()
}

/// Set an endpoint at `hook` for the one connection of [`USER`].
fn endpoint(hook: &Hook, kind: &str) -> String {
    let (out, errors) = serve(
        ADMIN,
        STORE,
        json!({"userId": USER, "connection": connection(USER), "kindEnumId": kind, "url": hook.url, "token": TOKEN}),
    );
    assert_eq!(errors, "");
    assert!(!format!("{out:?}").contains(TOKEN), "{out:?}");
    field(&out, "wakeEndpointId")
}

fn change_endpoint(id: &str, mut change: Json) {
    change["wakeEndpointId"] = json!(id);
    assert_eq!(serve(ADMIN, STORE, change).1, "");
}

/// The state of the one endpoint, as an administrator sees it.
fn state() -> String {
    let (out, errors) = serve(
        ADMIN,
        "org.moqui.agent.RemoteAgentServices.find#AgentWakeEndpoint",
        json!({}),
    );
    assert_eq!(errors, "");
    let list = moqui_lib::json::to_json(&out["endpointList"]);
    text(&list[0], "state").to_string()
}

/// Write `value` to the field of the rows of `entity`, past the services.
fn put(bed: &Bed, entity: &str, field: &str, value: Value) {
    quietly(|| {
        let find = bed.facade.find(entity).unwrap();
        find.update_all([(field.to_string(), value)])
    })
    .unwrap();
}

/// A watch whose agent asks for a wake is told that none comes now, with `why`, when it begins the watch again and in its list.
fn not_woken(bed: &Bed, key: &str, why: &str) {
    let (words, begun) = watch(bed, key, json!({"action": "start", "entity": EMAIL, "id": "E1"}));
    assert_eq!(begun["wake"], json!(false), "{words}");
    assert!(words.contains("no change does now") && words.contains(why), "{words}");
    let (words, listed) = watch(bed, key, json!({"action": "list"}));
    assert_eq!(listed["watches"][0]["wake"], json!(false), "{words}");
    assert!(!words.contains("wakes you,") && words.contains(why), "{words}");
}

/// A field of the endpoint `id`.
fn kept(bed: &Bed, id: &str, name: &str) -> String {
    let found = quietly(|| {
        let find = bed.facade.find(ENDPOINT).unwrap();
        find.eq("wakeEndpointId", Value::string(id)).one()
    });
    text_of(&found.unwrap().unwrap(), name).unwrap_or_default()
}

/// How many wakes there are, and how many of them wait.
fn wakes(bed: &Bed) -> (usize, usize) {
    let rows = quietly(|| bed.facade.find(DELIVERY).unwrap().list()).unwrap();
    let over = |name: &str, row: &moqui_core::entity::EntityValue| text_of(row, name).is_some();
    let waiting = rows
        .values()
        .iter()
        .filter(|row| !over("deliveredDate", row) && !over("failedDate", row));
    (rows.values().len(), waiting.count())
}

/// One round of the push thread, the wakes that wait for another try due now.
fn push(bed: &Bed) {
    quietly(|| {
        bed.facade
            .find(DELIVERY)
            .unwrap()
            .update_all([("nextAttemptDate".to_string(), stamp(now_millis() - 1))])
    })
    .unwrap();
    crate::a2a::push::tick(&bed.factory).unwrap();
}

/// Watch the record with `key`, for changes to wake: the watch's id.
fn start(bed: &Bed, key: &str) -> String {
    let (words, begun) = watch(
        bed,
        key,
        json!({"action": "start", "entity": EMAIL, "id": "E1", "wake": true}),
    );
    assert_eq!(begun["wake"], json!(true), "{words}");
    text(&begun, "watch").to_string()
}

/// Another changes the record, which is the change `seq` of the watch.
fn changes(bed: &Bed, watch_id: &str, seq: i64) {
    other_changes(&bed.facade, &format!("Change {seq} of {watch_id}"));
    until("the change is kept", || {
        stored(bed, watch_id, "changeSeq") == seq.to_string()
    });
}

fn queued(bed: &Bed, count: usize) {
    until("a wake is queued", || wakes(bed) == (count, 1));
}

/// The keeper has read its rows again since, more than once.
fn settle() {
    std::thread::sleep(Duration::from_millis(700));
}

fn inbox(bed: &Bed) -> Vec<String> {
    let rows = quietly(|| {
        bed.facade
            .find("moqui.security.user.NotificationMessage")
            .unwrap()
            .list()
    });
    let rows = rows.unwrap();
    rows.values()
        .iter()
        .filter_map(|row| text_of(row, "messageJson"))
        .collect()
}

#[test]
fn a_change_wakes_an_agent_outside_at_the_endpoint_of_its_connection() {
    let bed = waking("", 2);
    let _entered = bed.ctx.enter();
    let key = login_key(USER);
    let record = json!({"action": "start", "entity": EMAIL, "id": "E1"});
    let asking = |more: Json| {
        let mut arguments = record.clone();
        for (name, value) in more.as_object().unwrap() {
            arguments[name.as_str()] = value.clone();
        }
        watch(&bed, &key, arguments)
    };
    // nothing to be woken at: it is said, and nothing is watched
    let none = asking(json!({"wake": true})).0;
    assert!(none.contains("no_endpoint"), "{none}");
    assert!(watch(&bed, &key, json!({"action": "list"}))
        .0
        .contains("watches nothing"));
    let hook = Hook::new();
    let endpoint_id = endpoint(&hook, "ArekWebhook");
    // one that is told of its own changes would be woken by what it does then
    let own = asking(json!({"wake": true, "own": true})).0;
    assert!(own.contains("arguments") && own.contains("own"), "{own}");
    let id = start(&bed, &key);
    let listed = watch(&bed, &key, json!({"action": "list"})).0;
    assert!(listed.contains("wakes you"), "{listed}");

    let marked = stored(&bed, &id, "markText");
    key_changes(&bed, &key, "Mine");
    until("the own change is in the mark", || {
        stored(&bed, &id, "markText") != marked
    });
    settle();
    assert_eq!(wakes(&bed), (0, 0));

    // two changes before the first is sent are one wake, from before them
    changes(&bed, &id, 1);
    queued(&bed, 1);
    changes(&bed, &id, 2);
    settle();
    assert_eq!(wakes(&bed), (1, 1));
    assert_eq!(stored(&bed, &id, "wakeSeq"), "0", "none got through yet");
    push(&bed);
    let (head, body) = hook.one();
    assert_eq!(body, json!({"watch": id, "position": format!("{id}.0")}));
    assert!(
        head.contains(&format!("x-a2a-notification-token: {TOKEN}")) && !head.contains("authorization"),
        "{head}"
    );
    assert_eq!(stored(&bed, &id, "wakeSeq"), "2");
    assert_ne!(kept(&bed, &endpoint_id, "lastWakeDate"), "");
    // what it is sent is what it goes on with
    let woken = json!({"action": "wait", "since": text(&body, "position"), "seconds": 0});
    let (_, told) = watch(&bed, &key, woken);
    assert_eq!(told["changes"][0]["times"], json!(2), "{told}");
    settle();
    assert_eq!(wakes(&bed), (1, 0), "once for a change");

    // another agent of the connection that begins the same watch does not turn it off, unless it says so
    assert_eq!(asking(json!({})).1["wake"], json!(true));
    changes(&bed, &id, 3);
    queued(&bed, 2);
    push(&bed);
    assert_eq!(text(&hook.one().1, "position"), format!("{id}.2"));
    assert_eq!(asking(json!({"wake": false})).1["wake"], json!(false));
    changes(&bed, &id, 4);
    settle();
    assert_eq!(wakes(&bed), (2, 0));
    // turned on again it is for what comes after that
    start(&bed, &key);
    settle();
    assert_eq!(wakes(&bed), (2, 0));
    changes(&bed, &id, 5);
    queued(&bed, 3);
    push(&bed);
    assert_eq!(text(&hook.one().1, "position"), format!("{id}.4"));
}

#[test]
fn a_watch_that_ran_out_wakes_once_and_one_that_was_stopped_or_whose_connection_ended_never() {
    let bed = waking("", 2);
    let _entered = bed.ctx.enter();
    let key = login_key(USER);
    let hook = Hook::new();
    let endpoint_id = endpoint(&hook, "ArekWebhook");
    let expire = |id: &str| {
        quietly(|| {
            bed.facade
                .find(WATCH)
                .unwrap()
                .eq("agentWatchId", Value::string(id))
                .update_all([("expireDate".to_string(), stamp(now_millis() - 1))])
        })
        .unwrap();
    };
    let id = start(&bed, &key);
    expire(&id);
    queued(&bed, 1);
    push(&bed);
    let position = hook.one().1["position"].clone();
    settle();
    assert_eq!(wakes(&bed), (1, 0));
    let ended = watch(&bed, &key, json!({"action": "wait", "since": position, "seconds": 0})).0;
    assert!(ended.contains("ran out"), "{ended}");

    // stopped with a wake that waits: it is not sent
    let id = start(&bed, &key);
    changes(&bed, &id, 1);
    queued(&bed, 2);
    watch(&bed, &key, json!({"action": "stop", "watch": id}));
    push(&bed);
    hook.none();
    settle();
    assert_eq!(wakes(&bed), (2, 0));
    assert_eq!(
        kept(&bed, &endpoint_id, "failureCount"),
        "0",
        "no fault of the endpoint"
    );

    // turned off by the administrator: what waits is failed, and sent once it is on again
    let id = start(&bed, &key);
    changes(&bed, &id, 1);
    queued(&bed, 3);
    change_endpoint(&endpoint_id, json!({"disabled": "Y"}));
    assert_eq!(wakes(&bed), (3, 0));
    push(&bed);
    settle();
    hook.none();
    assert_eq!((wakes(&bed), stored(&bed, &id, "wakeSeq")), ((3, 0), "0".to_string()));
    change_endpoint(&endpoint_id, json!({"disabled": "N"}));
    queued(&bed, 4);

    // the login key ends while it waits
    quietly(|| {
        bed.facade
            .find("moqui.security.UserLoginKey")
            .unwrap()
            .eq("userId", Value::string(USER))
            .delete_all()
    })
    .unwrap();
    push(&bed);
    hook.none();
    settle();
    assert_eq!(wakes(&bed), (4, 0));
    // and the endpoint says so
    assert_eq!(state(), "ended");
}

#[test]
fn an_endpoint_past_its_wakes_an_hour_or_a_day_waits_and_loses_nothing() {
    let bed = waking(r#"wakes-per-hour="1" wakes-per-day="2""#, 2);
    let _entered = bed.ctx.enter();
    let key = login_key(USER);
    let hook = Hook::new();
    endpoint(&hook, "ArekWebhook");
    let id = start(&bed, &key);
    changes(&bed, &id, 1);
    queued(&bed, 1);
    push(&bed);
    hook.one();
    changes(&bed, &id, 2);
    changes(&bed, &id, 3);
    settle();
    assert_eq!(wakes(&bed), (1, 0));
    // every wake so far was `hours` ago: the rows are made again, as an update does not change when they were
    let ago = |hours: i64| {
        quietly(|| {
            let sent = bed.facade.find("moqui.agent.AgentPushConfig").unwrap().list();
            for row in sent.unwrap().values() {
                let mut row = row.clone();
                row.delete(&bed.facade).unwrap();
                row.set("createdDate", stamp(now_millis() - hours * 3_600_000 - 1000));
                row.create(&bed.facade).unwrap();
            }
        });
    };
    ago(1);
    queued(&bed, 2);
    push(&bed);
    assert_eq!(text(&hook.one().1, "position"), format!("{id}.1"));
    assert_eq!(stored(&bed, &id, "wakeSeq"), "3");
    changes(&bed, &id, 4);
    ago(1);
    settle();
    assert_eq!(wakes(&bed), (2, 0), "as many as it has in a day");
    ago(24);
    queued(&bed, 3);
}

#[test]
fn an_endpoint_that_fails_is_paused_and_its_user_told_once() {
    let bed = waking(r#"wakes-per-hour="50" wakes-per-day="50""#, 1);
    let _entered = bed.ctx.enter();
    let key = login_key(USER);
    let hook = Hook::new();
    let endpoint_id = endpoint(&hook, "ArekWebhook");
    let id = start(&bed, &key);
    // three in a row, each made again as nothing got through
    hook.answers(500);
    changes(&bed, &id, 1);
    for count in 1..=3 {
        queued(&bed, count);
        push(&bed);
        hook.one();
        assert_eq!(kept(&bed, &endpoint_id, "failureCount"), count.to_string());
        assert_eq!(kept(&bed, &endpoint_id, "pausedDate").is_empty(), count < 3);
    }
    settle();
    assert_eq!((wakes(&bed), stored(&bed, &id, "wakeSeq")), ((3, 0), "0".to_string()));
    let told = inbox(&bed);
    assert!(told.len() == 1 && told[0].contains("it answered 500"), "{told:?}");
    assert!(
        !told[0].contains("127.0.0.1"),
        "the address is the administrator's: {told:?}"
    );
    assert!(
        told[0].contains("An administrator turns it on again") && told[0].contains("within 30 days."),
        "{told:?}"
    );
    // the title is all that a user without the agent screens reads
    let titles = quietly(|| {
        bed.facade
            .find("moqui.security.user.NotificationMessage")
            .unwrap()
            .list()
    });
    let title = text_of(&titles.unwrap().values()[0], "titleText").unwrap_or_default();
    assert!(title.contains("An administrator can turn that on again"), "{title}");
    // an agent that asks now is told that none comes
    let (words, _) = watch(
        &bed,
        &key,
        json!({"action": "start", "entity": EMAIL, "id": "E1", "wake": true}),
    );
    assert!(words.contains("no_endpoint") && words.contains("paused"), "{words}");
    not_woken(&bed, &key, "is paused");

    // saved again it goes on with what was not told; an answer that says the token is wrong is not tried three times
    hook.answers(401);
    change_endpoint(&endpoint_id, json!({}));
    queued(&bed, 4);
    push(&bed);
    hook.one();
    assert_ne!(kept(&bed, &endpoint_id, "pausedDate"), "");
    assert_eq!(inbox(&bed).len(), 2);
    hook.answers(200);
    change_endpoint(&endpoint_id, json!({"token": "another"}));
    queued(&bed, 5);
    push(&bed);
    let (head, body) = hook.one();
    assert!(head.contains("x-a2a-notification-token: another"), "{head}");
    assert_eq!(text(&body, "position"), format!("{id}.0"));
    assert_eq!(kept(&bed, &endpoint_id, "failureCount"), "0");
    assert_eq!(kept(&bed, &endpoint_id, "lastError"), "");
}

#[test]
fn a_routine_is_fired_with_a_text_and_not_again_when_it_may_have_begun() {
    let bed = waking("", 3);
    let _entered = bed.ctx.enter();
    let key = login_key(USER);
    let hook = Hook::new();
    let endpoint_id = endpoint(&hook, "ArekRoutine");
    let id = start(&bed, &key);
    hook.answers(502);
    changes(&bed, &id, 1);
    queued(&bed, 1);
    push(&bed);
    let (head, body) = hook.one();
    assert_eq!(
        body,
        json!({"text": format!("Moqui watch {id} changed. Position: {id}.0")})
    );
    assert!(
        head.contains(&format!("authorization: bearer {TOKEN}")) && head.contains("anthropic-version"),
        "{head}"
    );
    settle();
    assert_eq!(wakes(&bed), (1, 0), "a session may be at work on it");
    assert_eq!(stored(&bed, &id, "wakeSeq"), "1");
    assert_eq!(kept(&bed, &endpoint_id, "failureCount"), "1");
    // one that was refused began none
    hook.answers(400);
    changes(&bed, &id, 2);
    queued(&bed, 2);
    push(&bed);
    hook.one();
    assert_eq!(stored(&bed, &id, "wakeSeq"), "1");
    // a 503 is tried again, the same wake
    hook.answers(503);
    queued(&bed, 3);
    push(&bed);
    hook.one();
    assert_eq!(wakes(&bed), (3, 1));
    assert!(kept(&bed, &endpoint_id, "lastError").contains("503"));
    hook.answers(200);
    push(&bed);
    assert_eq!(
        text(&hook.one().1, "text"),
        format!("Moqui watch {id} changed. Position: {id}.1")
    );
    assert_eq!((wakes(&bed), stored(&bed, &id, "wakeSeq")), ((3, 0), "2".to_string()));
}

#[test]
fn an_administrator_alone_sets_an_endpoint_and_sees_neither_token_nor_key() {
    let bed = waking("", 2);
    let _entered = bed.ctx.enter();
    let (key, _others) = (login_key(USER), login_key(OTHER));
    let connected = connection(USER);
    let hash = user::hash_login_key(&key).unwrap();
    assert!(!hash.contains(&connected), "no part of the key's hash");
    let new = |url: &str| json!({"userId": USER, "connection": connected, "kindEnumId": "ArekWebhook", "url": url, "token": TOKEN});
    let hook = Hook::new();
    for name in [
        "find#WakeConnections",
        "find#AgentWakeEndpoint",
        "store#AgentWakeEndpoint",
        "delete#AgentWakeEndpoint",
    ] {
        let mut parameters = new(&hook.url);
        parameters["wakeEndpointId"] = if name.starts_with("delete") {
            json!("1")
        } else {
            Json::Null
        };
        let (out, errors) = serve(USER, &format!("org.moqui.agent.RemoteAgentServices.{name}"), parameters);
        assert!(
            errors.contains("AgentAdmin") && out.values().all(Value::is_null),
            "{name}: {errors} {out:?}"
        );
    }
    let refused = |change: Json| {
        let mut parameters = new(&hook.url);
        for (name, value) in change.as_object().unwrap() {
            parameters[name.as_str()] = value.clone();
        }
        serve(ADMIN, STORE, parameters).1
    };
    // the address: https and public, unless the conf names its host
    for url in [
        "http://hooks.example.com/wake",
        "https://10.0.0.7/wake",
        "https://localhost/wake",
        "https://me:it@hooks.example.com/",
    ] {
        assert!(refused(json!({"url": url})).contains("url: "), "{url}");
    }
    assert!(refused(json!({"url": format!("https://hooks.example.com/{}", "a".repeat(255))})).contains("longer"));
    assert!(refused(json!({"token": "one\r\nX-Other: two"})).contains("token"));
    assert!(refused(json!({"kindEnumId": "Other"})).contains("kindEnumId"));
    assert!(refused(json!({"connection": connection(OTHER)})).contains("no such connection"));
    // one who may not use the MCP server, and a remote chat member, whose rooms are its turns' alone
    user::as_user(ADMIN, || ()).unwrap();
    let admins = login_key(ADMIN);
    assert!(!admins.is_empty());
    assert!(refused(json!({"userId": ADMIN, "connection": connection(ADMIN)})).contains("may not watch"));
    row(
        &bed.facade,
        "moqui.agent.AgentDefinition",
        &[
            ("agentId", "member"),
            ("chatUserId", OTHER),
            ("remoteEndpointId", "MEMBER"),
        ],
    );
    assert!(refused(json!({"userId": OTHER, "connection": connection(OTHER)})).contains("may not watch"));

    let endpoint_id = endpoint(&hook, "ArekWebhook");
    // it has one now, so it is no more offered, nor taken
    let (out, _) = serve(
        ADMIN,
        "org.moqui.agent.RemoteAgentServices.find#WakeConnections",
        json!({"userId": USER}),
    );
    assert_eq!(moqui_lib::json::to_json(&out["connectionList"]), json!([]));
    assert!(refused(json!({})).contains("has a wake endpoint"));
    let other = serve(ADMIN, STORE, json!({"wakeEndpointId": endpoint_id, "userId": OTHER}));
    assert!(other.1.contains("does not change"), "{}", other.1);
    let (out, _) = serve(
        ADMIN,
        "org.moqui.agent.RemoteAgentServices.find#AgentWakeEndpoint",
        json!({}),
    );
    let shown = moqui_lib::json::to_json(&out["endpointList"]);
    assert_eq!(
        (text(&shown[0], "state"), shown[0]["tokenSet"].clone()),
        ("on", json!(true)),
        "{shown}"
    );
    assert!(
        !shown.to_string().contains(TOKEN) && !shown.to_string().contains(&hash),
        "{shown}"
    );

    // another address without a token clears the one there is
    let moved = json!({"wakeEndpointId": endpoint_id, "url": "https://hooks.example.com/wake"});
    let (out, errors) = serve(ADMIN, STORE, moved);
    assert_eq!((errors.as_str(), field(&out, "tokenCleared").as_str()), ("", "true"));
    assert_eq!(kept(&bed, &endpoint_id, "token"), "");
    // deleted with a wake that waits, which is not sent
    change_endpoint(&endpoint_id, json!({"url": hook.url, "token": TOKEN}));
    let id = start(&bed, &key);
    changes(&bed, &id, 1);
    queued(&bed, 1);
    let gone = json!({"wakeEndpointId": endpoint_id});
    let (_, errors) = serve(
        ADMIN,
        "org.moqui.agent.RemoteAgentServices.delete#AgentWakeEndpoint",
        gone,
    );
    assert_eq!((errors.as_str(), wakes(&bed)), ("", (1, 0)));
    push(&bed);
    hook.none();
    not_woken(&bed, &key, "No wake endpoint is set");
}

/// What a person reads of a wake is in their language: a refusal in the administrator's, a pause in the user's own.
#[test]
fn a_wake_refusal_and_a_pause_are_said_in_the_language_of_who_reads_them() {
    let bed = waking("", 1);
    let _entered = bed.ctx.enter();
    for (original, localized) in [
        ("there is no wake endpoint ${id}", "no hay punto de activación ${id}"),
        ("url: ${why}", "url: ${why}"),
        ("the push URL must be https", "la URL debe ser https"),
        (
            "An administrator turns it on again (System, LLM and Agents, Triggers, Wake Endpoints).",
            "Un administrador lo activa de nuevo.",
        ),
        (
            "Nothing is sent any more to the address where your agent of another program is woken, as that failed (it answered \
             ${status}).",
            "Falló (respondió ${status}).",
        ),
    ] {
        row(
            &bed.facade,
            "moqui.basic.LocalizedMessage",
            &[("original", original), ("locale", "es"), ("localized", localized)],
        );
    }
    let key = login_key(USER);
    let hook = Hook::new();
    endpoint(&hook, "ArekWebhook");
    quietly(|| {
        bed.facade
            .find("moqui.security.UserAccount")
            .unwrap()
            .eq("userId", Value::string(USER))
            .update_all([("locale".to_string(), Value::string("es"))])
    })
    .unwrap();
    let id = start(&bed, &key);
    hook.answers(401);
    changes(&bed, &id, 1);
    queued(&bed, 1);
    push(&bed);
    hook.one();
    let told = inbox(&bed);
    assert!(
        told.len() == 1 && told[0].contains("Falló (respondió 401). Un administrador lo activa de nuevo. What"),
        "{told:?}"
    );
    let refused = user::as_user(ADMIN, || {
        user::session::set_locale(Some("es"));
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        let parameters = BTreeMap::from([("wakeEndpointId".to_string(), Value::string("NONE"))]);
        let _ = moqui_core::service::sync(STORE, &parameters);
        ExecutionContext::with_current(|ec| ec.message().errors().join("\n"))
    });
    assert_eq!(refused.flatten().as_deref(), Some("no hay punto de activación NONE"));
}

#[test]
fn the_last_wake_of_a_watch_that_ran_out_is_held_for_a_month() {
    let bed = waking("", 2);
    let _entered = bed.ctx.enter();
    let key = login_key(USER);
    let hook = Hook::new();
    let endpoint_id = endpoint(&hook, "ArekWebhook");
    let id = start(&bed, &key);
    change_endpoint(&endpoint_id, json!({"disabled": "Y"}));
    put(&bed, WATCH, "expireDate", stamp(now_millis() - 1));
    until("it ran out", || stored(&bed, &id, "endReason") == "expired");
    let day = 86_400_000;
    let left_after = |days: i64| {
        keeper::clean(&bed.facade, now_millis() + days * day).unwrap();
        quietly(|| bed.facade.find(WATCH).unwrap().count()).unwrap()
    };
    assert_eq!(left_after(29), 1);
    change_endpoint(&endpoint_id, json!({"disabled": "N"}));
    queued(&bed, 1);
    push(&bed);
    assert_eq!(text(&hook.one().1, "position"), format!("{id}.0"));
    // told of, it goes as any other, a day after that
    put(&bed, WATCH, "endedDate", stamp(now_millis() - 20 * day));
    assert_eq!((left_after(0), left_after(2)), (1, 0));

    // not for longer, nor for a connection that has no endpoint
    let again = |disabled: &str| {
        change_endpoint(&endpoint_id, json!({"disabled": "N"}));
        let id = start(&bed, &key);
        change_endpoint(&endpoint_id, json!({"disabled": disabled}));
        put(&bed, WATCH, "expireDate", stamp(now_millis() - 1));
        until("it ran out", || stored(&bed, &id, "endReason") == "expired");
    };
    again("Y");
    assert_eq!((left_after(29), left_after(31)), (1, 0));
    again("Y");
    let gone = json!({"wakeEndpointId": endpoint_id});
    let (_, errors) = serve(
        ADMIN,
        "org.moqui.agent.RemoteAgentServices.delete#AgentWakeEndpoint",
        gone,
    );
    assert_eq!((errors.as_str(), left_after(2)), ("", 0));
}

#[test]
fn an_endpoint_changed_while_a_wake_is_on_its_way_has_one_wake_for_a_change() {
    let bed = waking(r#"wakes-per-hour="50" wakes-per-day="50""#, 1);
    let _entered = bed.ctx.enter();
    let key = login_key(USER);
    let hook = Hook::new();
    let endpoint_id = endpoint(&hook, "ArekWebhook");
    let id = start(&bed, &key);
    // the token is changed as a wake with the old one waits for its answer, and the next wake is queued
    let on_its_way = |count: usize, status: u16, token: &str| {
        hook.answers(status);
        hook.holds.store(true, Ordering::SeqCst);
        std::thread::scope(|scope| {
            let factory = bed.factory.clone();
            let sender = scope.spawn(move || {
                let context = factory.new_context();
                let _entered = context.enter();
                outbox::tick(&factory).unwrap();
            });
            let request = hook.got.recv_timeout(Duration::from_secs(10));
            change_endpoint(&endpoint_id, json!({"token": token}));
            queued(&bed, count + 1);
            hook.holds.store(false, Ordering::SeqCst);
            sender.join().unwrap();
            request.expect("a wake was sent");
        });
    };
    changes(&bed, &id, 1);
    queued(&bed, 1);
    // refused with the old token, which says nothing of the new one
    on_its_way(1, 401, "second");
    assert_eq!(kept(&bed, &endpoint_id, "pausedDate"), "");
    assert_eq!(kept(&bed, &endpoint_id, "failureCount"), "0");
    hook.answers(200);
    push(&bed);
    assert!(hook.one().0.contains("x-a2a-notification-token: second"));
    assert_eq!((wakes(&bed), stored(&bed, &id, "wakeSeq")), ((2, 0), "1".to_string()));
    // it got through all the same: the other is not sent
    changes(&bed, &id, 2);
    queued(&bed, 3);
    on_its_way(3, 200, "third");
    assert_eq!(stored(&bed, &id, "wakeSeq"), "2");
    push(&bed);
    hook.none();
    settle();
    assert_eq!(wakes(&bed), (4, 0));

    // changed between the read of a wake and its claim: it does not go with the token that was changed
    changes(&bed, &id, 3);
    queued(&bed, 5);
    let (config, waiting) = quietly(|| {
        let configs = bed.facade.find("moqui.agent.AgentPushConfig").unwrap().list().unwrap();
        let rows = configs.values().iter().find_map(|config| {
            let config_id = text_of(config, "pushConfigId")?;
            let waiting = outbox::head_of(&bed.facade, &config_id, now_millis()).unwrap()?;
            Some((config.clone(), waiting))
        });
        rows.unwrap()
    });
    change_endpoint(&endpoint_id, json!({"token": "fourth"}));
    let conf = crate::facade(&bed.factory).conf().a2a.push.clone();
    let sent = quietly(|| outbox::deliver_one(&bed.factory, &bed.facade, &config, &waiting, &conf));
    assert!(!sent.unwrap());
    hook.none();
}

#[test]
fn nobody_is_woken_where_waking_is_turned_off_or_the_address_is_no_longer_allowed() {
    for off in [r#"wakes-per-day="0""#, r#"wakes-per-hour="0""#] {
        let bed = waking(off, 2);
        let _entered = bed.ctx.enter();
        let key = login_key(USER);
        endpoint(&Hook::new(), "ArekWebhook");
        assert_eq!(state(), "off");
        let asked = json!({"action": "start", "entity": EMAIL, "id": "E1", "wake": true});
        let refused = watch(&bed, &key, asked).0;
        assert!(
            refused.contains("no_endpoint") && refused.contains("turned off"),
            "{refused}"
        );
    }

    let bed = waking("", 2);
    let _entered = bed.ctx.enter();
    let key = login_key(USER);
    let hook = Hook::new();
    let endpoint_id = endpoint(&hook, "ArekWebhook");
    let id = start(&bed, &key);
    assert_eq!(state(), "on");
    // Entity Watch is turned off with a wake that waits, and on again
    let switch = |on: bool| {
        let conf = format!(r#"<moqui-conf><entity-facade><entity-watch enabled="{on}"/></entity-facade></moqui-conf>"#);
        let conf = moqui_lib::node::MNode::parse_text("conf", &conf).unwrap();
        bed.facade.watches().configure(&conf);
    };
    changes(&bed, &id, 1);
    queued(&bed, 1);
    switch(false);
    push(&bed);
    hook.none();
    assert_eq!((wakes(&bed), stored(&bed, &id, "wakeSeq")), ((1, 0), "0".to_string()));
    assert_eq!(state(), "off");
    switch(true);
    queued(&bed, 2);
    push(&bed);
    hook.one();

    // an address that passed as it was set, and does not by now
    put(&bed, ENDPOINT, "url", Value::string("https://10.0.0.7/wake"));
    changes(&bed, &id, 2);
    // its user is told once the pause is kept
    until("it is paused and its user told", || {
        state() == "paused" && !inbox(&bed).is_empty()
    });
    assert!(kept(&bed, &endpoint_id, "lastError").contains("public address"));
    assert_eq!((wakes(&bed), inbox(&bed).len()), ((2, 0), 1));
}

#[test]
fn an_endpoint_whose_connection_cannot_be_read_leaves_the_others_shown() {
    let bed = waking("", 2);
    let _entered = bed.ctx.enter();
    login_key(USER);
    // an account with no name cannot be entered, which is a failure and no answer
    row(&bed.facade, "moqui.security.UserAccount", &[("userId", "A_NAMELESS")]);
    row(
        &bed.facade,
        "moqui.security.UserLoginKey",
        &[
            ("loginKey", "nameless-hash"),
            ("userId", "A_NAMELESS"),
            ("scope", "account"),
        ],
    );
    let fields = [
        ("wakeEndpointId", "FIRST"),
        ("userId", "A_NAMELESS"),
        ("callerId", "key:nameless-hash"),
        ("kindEnumId", "ArekWebhook"),
        ("url", "https://hooks.example.com/wake"),
    ];
    row(&bed.facade, ENDPOINT, &fields);
    endpoint(&Hook::new(), "ArekWebhook");
    let (out, errors) = serve(
        ADMIN,
        "org.moqui.agent.RemoteAgentServices.find#AgentWakeEndpoint",
        json!({}),
    );
    let shown = moqui_lib::json::to_json(&out["endpointList"]);
    let states: Vec<&str> = shown.as_array().unwrap().iter().map(|row| text(row, "state")).collect();
    assert_eq!((errors.as_str(), states), ("", vec!["unknown", "on"]), "{shown}");
}
