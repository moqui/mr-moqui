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

//! Watching over MCP on the in-memory database: the tool `watch` of an agent outside, the events a client polls for, and what
//! belongs to which connection.

use std::time::{Duration, Instant};

use base64::Engine;
use moqui_core::context::ExecutionContext;
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_core::user;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use super::tests::{bed, grant, login_key, meta, request, row, rpc, serve, Bed, OTHER, USER};
use super::watch::{CHANGED, EVENTS};
use crate::agent_watch::{WATCH, WATCH_ALL};
use crate::run::quietly;
use crate::text_of;

pub(super) const EMAIL: &str = "moqui.basic.email.EmailMessage";

fn watching(settings: &str) -> Bed {
    watched(bed(&format!(
        r#"/><agent-watch enabled="true" quiet-seconds="0" longest-quiet-seconds="0" {settings}"#
    )))
}

/// `bed` with a record that two users may watch, and its keeper at work.
pub(super) fn watched(bed: Bed) -> Bed {
    {
        let _entered = bed.ctx.enter();
        for user in [USER, OTHER] {
            for permission in ["McpServerUse", "AgentUse", WATCH_ALL] {
                grant(&bed, user, permission);
            }
        }
        row(&bed.facade, EMAIL, &[("emailMessageId", "E1"), ("subject", "First")]);
    }
    crate::agent_watch::keeper::start(&bed.factory);
    bed
}

/// What a call of `watch` with `key` answers: its text and its fields.
pub(super) fn watch(bed: &Bed, key: &str, arguments: Json) -> (String, Json) {
    let params = json!({"name": "watch", "arguments": arguments, "_meta": meta(json!({}))});
    let (status, response) = rpc(bed, key, "tools/call", params);
    assert_eq!(status, 200, "{response}");
    user::logout().unwrap();
    let result = &response["result"];
    let text = result["content"][0]["text"].as_str().unwrap_or_default().to_string();
    (text, result["structuredContent"].clone())
}

fn poll(bed: &Bed, key: &str, params: Json) -> Json {
    let mut params = params;
    params["_meta"] = meta(json!({}));
    let (status, response) = rpc(bed, key, "events/poll", params);
    assert_eq!(status, 200, "{response}");
    user::logout().unwrap();
    response
}

fn change(facade: &EntityFacade, subject: &str) {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let mut row = facade.make_value(EMAIL).unwrap();
    row.set("emailMessageId", Value::string("E1"));
    row.set("subject", Value::string(subject));
    row.update(facade).unwrap();
}

/// Change the record as another user.
pub(super) fn other_changes(facade: &EntityFacade, subject: &str) {
    user::as_user(OTHER, || change(facade, subject)).unwrap();
}

/// Change the record in a request signed in with `key`.
pub(super) fn key_changes(bed: &Bed, key: &str, subject: &str) {
    user::login_user_key(key).unwrap();
    change(&bed.facade, subject);
    user::logout().unwrap();
}

pub(super) fn until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "not in time: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn kept(bed: &Bed, watch_id: &str) -> EntityValue {
    let row = quietly(|| {
        bed.facade
            .find(WATCH)
            .unwrap()
            .eq("agentWatchId", Value::string(watch_id))
            .one()
    });
    row.unwrap().unwrap()
}

pub(super) fn stored(bed: &Bed, watch_id: &str, field: &str) -> String {
    text_of(&kept(bed, watch_id), field).unwrap_or_default()
}

fn millis(bed: &Bed, watch_id: &str, field: &str) -> i64 {
    crate::millis_of(kept(bed, watch_id).get(field).unwrap()).unwrap()
}

pub(super) fn text<'a>(json: &'a Json, name: &str) -> &'a str {
    json[name].as_str().unwrap_or_default()
}

#[test]
fn an_agent_outside_waits_for_changes_from_the_place_it_holds() {
    let bed = watching("");
    let _entered = bed.ctx.enter();
    let (key, others_key) = (login_key(USER), login_key(USER));
    // listed as a read, so a read-only grant has it too
    let listed = rpc(&bed, &key, "tools/list", json!({"_meta": meta(json!({}))})).1;
    user::logout().unwrap();
    let tools = listed["result"]["tools"].as_array().unwrap();
    let tool = tools.iter().find(|tool| tool["name"] == "watch").unwrap();
    assert_eq!(tool["annotations"]["readOnlyHint"], json!(true));
    let record = json!({"action": "start", "entity": EMAIL, "id": "E1"});
    let (words, begun) = watch(&bed, &key, record.clone());
    let (id, first) = (text(&begun, "watch"), text(&begun, "position"));
    assert!(words.contains(&format!("since=\"{first}\"")), "{words}");
    assert_eq!(first, format!("{id}.0"));
    // nothing yet
    let none = json!({"action": "wait", "since": first, "seconds": 0});
    let (words, nothing) = watch(&bed, &key, none.clone());
    assert_eq!(
        (nothing["changed"].as_bool(), text(&nothing, "position")),
        (Some(false), first),
        "{words}"
    );
    // a change of one's own, over the same connection, is none; it is taken in all the same
    let marked = stored(&bed, id, "markText");
    key_changes(&bed, &key, "Mine");
    until("the own change is in the mark", || {
        stored(&bed, id, "markText") != marked
    });
    assert_eq!(watch(&bed, &key, none).1["changed"], json!(false));
    // one by another ends the wait
    let (words, changed) = std::thread::scope(|scope| {
        let (factory, facade) = (bed.factory.clone(), bed.facade.clone());
        scope.spawn(move || {
            let context = factory.new_context();
            let _entered = context.enter();
            std::thread::sleep(Duration::from_millis(300));
            other_changes(&facade, "Theirs");
        });
        let began = Instant::now();
        let answer = watch(&bed, &key, json!({"action": "wait", "since": first, "seconds": 20}));
        assert!(began.elapsed() < Duration::from_secs(10), "it ended with the change");
        answer
    });
    let change = &changed["changes"][0];
    assert_eq!(changed["changed"], json!(true), "{words}");
    assert_eq!(
        (change["fields"].clone(), change["times"].clone()),
        (json!(["subject"]), json!(1))
    );
    assert!(
        words.contains("Fields: subject") && !words.contains("Theirs"),
        "{words}"
    );
    // names and titles are the words of others: in the text, which marks them, alone
    assert!(words.contains(&format!("changed by {OTHER}")), "{words}");
    assert!(!changed.to_string().contains(OTHER), "{changed}");
    let second = text(&changed, "position");
    assert_eq!(second, format!("{id}.1"));
    // from the same place the same again, as an answer may be lost; from the next nothing
    let again = watch(&bed, &key, json!({"action": "wait", "since": first, "seconds": 0})).1;
    assert_eq!(again["changes"], changed["changes"]);
    let after = watch(&bed, &key, json!({"action": "wait", "since": second, "seconds": 0})).1;
    assert_eq!(after["changed"], json!(false));
    // begun again it is the same watch, from now on
    let (_, known) = watch(&bed, &key, record);
    assert_eq!((text(&known, "watch"), text(&known, "position")), (id, second));

    // it is of its connection: the same user's other key has none of it
    let (words, foreign) = watch(
        &bed,
        &others_key,
        json!({"action": "wait", "since": first, "seconds": 0}),
    );
    assert!(words.contains("not watched any more"), "{words}");
    assert_eq!(
        (text(&foreign, "position"), foreign["changes"][0]["ended"].clone()),
        ("", json!("gone"))
    );
    assert!(watch(&bed, &others_key, json!({"action": "list"}))
        .0
        .contains("watches nothing"));
    assert!(watch(&bed, &others_key, json!({"action": "stop", "watch": id}))
        .0
        .contains("no_watch"));
    let (words, _) = watch(&bed, &key, json!({"action": "list"}));
    assert!(words.contains(&format!("position {second}")), "{words}");
    assert!(watch(&bed, &key, json!({"action": "stop", "watch": id}))
        .0
        .contains("no more"));
    let ended = watch(&bed, &key, json!({"action": "wait", "since": second, "seconds": 20})).0;
    assert!(ended.contains("it was stopped"), "{ended}");
    // one that shares the connection and was not told of the change yet hears of it before that
    let (ended, fields) = watch(&bed, &key, json!({"action": "wait", "since": first, "seconds": 20}));
    assert_eq!(text(&fields, "position"), "", "{fields}");
    let (told, stopped) = (ended.find("Fields: subject"), ended.find("it was stopped"));
    assert!(told.is_some() && told < stopped, "{ended}");
    let words = watch(&bed, &key, json!({"action": "wait"})).0;
    assert!(words.contains("needs since"), "{words}");
}

#[test]
fn agents_that_share_a_connection_hear_of_each_other_when_they_ask_for_it() {
    let bed = watching("");
    let _entered = bed.ctx.enter();
    let key = login_key(USER);
    let start = json!({"action": "start", "entity": EMAIL, "id": "E1", "own": true});
    let (_, begun) = watch(&bed, &key, start);
    let position = text(&begun, "position").to_string();
    key_changes(&bed, &key, "By one of them");
    let wait = json!({"action": "wait", "since": position, "seconds": 20});
    let (words, changed) = watch(&bed, &key, wait.clone());
    assert_eq!(changed["changed"], json!(true), "{words}");
    // the other one is told too, as each holds a place of its own
    assert_eq!(watch(&bed, &key, wait).1["changes"], changed["changes"]);

    // the watch ends with the credential
    let id = text(&begun, "watch");
    quietly(|| {
        bed.facade
            .find("moqui.security.UserLoginKey")
            .unwrap()
            .eq("userId", Value::string(USER))
            .delete_all()
    })
    .unwrap();
    other_changes(&bed.facade, "After the key");
    until("the watch ended", || stored(&bed, id, "endReason") == "closed");
}

#[test]
fn a_client_polls_for_events() {
    let bed = watching("");
    let _entered = bed.ctx.enter();
    let key = login_key(USER);
    let discovered = rpc(&bed, &key, "server/discover", json!({"_meta": meta(json!({}))})).1;
    assert!(
        discovered["result"]["capabilities"]["extensions"][EVENTS].is_object(),
        "{discovered}"
    );
    let listed = rpc(&bed, &key, "events/list", json!({"_meta": meta(json!({}))})).1;
    user::logout().unwrap();
    let event = &listed["result"]["events"][0];
    assert_eq!(
        (text(event, "name"), event["delivery"].clone()),
        (CHANGED, json!(["poll"])),
        "{listed}"
    );
    assert!(event["inputSchema"].is_object() && event["payloadSchema"].is_object());

    let of_record = json!({"entity": EMAIL, "id": "E1"});
    let first = poll(
        &bed,
        &key,
        json!({"name": CHANGED, "arguments": of_record, "cursor": null}),
    )["result"]
        .clone();
    let cursor = text(&first, "cursor").to_string();
    assert_eq!(
        (
            first["events"].clone(),
            first["truncated"].clone(),
            first["hasMore"].clone()
        ),
        (json!([]), json!(false), json!(false)),
        "{first}"
    );
    let from = |cursor: &str, more: Json| {
        let mut params = json!({"name": CHANGED, "arguments": of_record, "cursor": cursor});
        for (name, value) in more.as_object().unwrap() {
            params[name.as_str()] = value.clone();
        }
        poll(&bed, &key, params)
    };
    let id = cursor.trim_end_matches(".0").to_string();
    for number in 1..=3 {
        other_changes(&bed.facade, &format!("Change {number}"));
        until("the change is kept", || {
            stored(&bed, &id, "changeSeq") == number.to_string()
        });
    }
    let some = from(&cursor, json!({"maxEvents": 2}))["result"].clone();
    let events = some["events"].as_array().unwrap();
    let ids: Vec<&str> = events.iter().map(|event| text(event, "eventId")).collect();
    assert_eq!(ids, [format!("{id}.1"), format!("{id}.2")]);
    assert_eq!((text(&some, "cursor"), some["hasMore"].clone()), (ids[1], json!(true)));
    assert_eq!(events[0]["data"]["fields"], json!(["subject"]));
    assert!(events[0]["timestamp"].as_str().unwrap().ends_with('Z'));
    let rest = from(ids[1], json!({}))["result"].clone();
    assert_eq!(
        (rest["events"].as_array().unwrap().len(), rest["hasMore"].clone()),
        (1, json!(false))
    );
    // those that are too old for the client are left out, and it is told so
    std::thread::sleep(Duration::from_millis(5));
    let old = from(&cursor, json!({"maxAgeMs": 0}))["result"].clone();
    assert_eq!(
        (old["events"].clone(), old["truncated"].clone()),
        (json!([]), json!(true))
    );
    // more than are kept one by one: the first are told as their number
    for number in 4..=24 {
        other_changes(&bed.facade, &format!("Change {number}"));
        until("the change is kept", || {
            stored(&bed, &id, "changeSeq") == number.to_string()
        });
    }
    let many = from(&format!("{id}.2"), json!({}))["result"].clone();
    let events = many["events"].as_array().unwrap();
    let first = &events[0]["data"];
    assert_eq!(
        (many["truncated"].clone(), first["times"].clone(), first["by"].clone()),
        (json!(true), json!(3), json!([]))
    );
    assert_eq!((events.len(), text(&many, "cursor")), (20, format!("{id}.24").as_str()));
    let kept = from(&format!("{id}.5"), json!({}))["result"].clone();
    let events = kept["events"].as_array().unwrap().len();
    assert_eq!((kept["truncated"].clone(), events), (json!(false), 19));
    // it goes an hour after the last poll, and one that a person stopped does not go on by itself
    let left = millis(&bed, &id, "expireDate") - crate::run::now_millis();
    assert!((3_000_000..=3_600_000).contains(&left), "{left}");
    crate::agent_watch::end(&bed.facade, &id, crate::agent_watch::EndReason::Stopped).unwrap();
    let stopped = from(&format!("{id}.24"), json!({}));
    assert_eq!(stopped["error"]["code"].as_i64(), Some(-32024), "{stopped}");
    // a cursor whose watch is no more begins another
    let lost = from("999999.4", json!({}))["result"].clone();
    assert_eq!(
        (lost["events"].clone(), lost["truncated"].clone()),
        (json!([]), json!(true))
    );

    for (params, code) in [
        (json!({"name": "other.event"}), -32023),
        (json!({"name": CHANGED}), -32602),
        (
            json!({"name": CHANGED, "arguments": of_record, "cursor": "none"}),
            -32602,
        ),
        (
            json!({"name": CHANGED, "arguments": {"entity": "moqui.security.UserGroupPermission", "id": "X"}}),
            -32024,
        ),
    ] {
        let refused = poll(&bed, &key, params);
        assert_eq!(refused["error"]["code"].as_i64(), Some(code), "{refused}");
    }
}

#[test]
fn an_app_password_is_a_connection_too_and_its_own_changes_are_not_told() {
    let bed = watching("");
    let _entered = bed.ctx.enter();
    let password = user::new_app_password().unwrap();
    let hash = user::hash_login_key(&user::app_password_key(&password)).unwrap();
    row(
        &bed.facade,
        "moqui.security.UserAppPassword",
        &[
            ("appPasswordId", "WATCH_AP"),
            ("userId", USER),
            ("passwordHash", &hash),
            ("scope", "ai"),
        ],
    );
    let basic = base64::engine::general_purpose::STANDARD.encode(format!("{USER}:{password}"));
    let basic = format!("Basic {basic}");
    let ask = |arguments: Json| {
        let params = json!({"name": "watch", "arguments": arguments, "_meta": meta(json!({}))});
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params});
        let (status, response) = serve(&bed, &request("", &body, &[("authorization", basic.as_str())]));
        assert_eq!(status, 200, "{response}");
        user::logout().unwrap();
        response["result"]["structuredContent"].clone()
    };
    let begun = ask(json!({"action": "start", "entity": EMAIL, "id": "E1"}));
    let (id, since) = (text(&begun, "watch"), text(&begun, "position"));
    let marked = stored(&bed, id, "markText");
    user::login_app_password(USER, &password, "ai").unwrap();
    change(&bed.facade, "Mine");
    user::logout().unwrap();
    until("the own change is in the mark", || {
        stored(&bed, id, "markText") != marked
    });
    let wait = json!({"action": "wait", "since": since, "seconds": 0});
    assert_eq!(ask(wait.clone())["changed"], json!(false));
    other_changes(&bed.facade, "Theirs");
    until("the change is kept", || stored(&bed, id, "changeSeq") == "1");
    assert_eq!(ask(wait)["changed"], json!(true));
}

#[test]
fn at_the_limit_a_page_that_is_hidden_and_one_that_is_not_there_are_answered_alike() {
    let bed = watching("max-per-user=\"1\"");
    let _entered = bed.ctx.enter();
    let key = login_key(USER);
    row(
        &bed.facade,
        "moqui.resource.wiki.WikiSpace",
        &[("wikiSpaceId", "WATCHHR"), ("restrictView", "Y")],
    );
    row(
        &bed.facade,
        "moqui.resource.wiki.WikiPage",
        &[
            ("wikiPageId", "WATCH_P"),
            ("wikiSpaceId", "WATCHHR"),
            ("pagePath", "Plan"),
        ],
    );
    let start = |page: &str| watch(&bed, &key, json!({"action": "start", "page": page})).0;
    let before = (start("WATCHHR/Plan"), start("WATCHHR/Nothing"));
    assert!(before.0.contains("not_watched") && before.0 == before.1, "{before:?}");
    watch(&bed, &key, json!({"action": "start", "entity": EMAIL, "id": "E1"}));
    let full = (start("WATCHHR/Plan"), start("WATCHHR/Nothing"));
    assert!(full.0.contains("too_many") && full.0 == full.1, "{full:?}");
}
