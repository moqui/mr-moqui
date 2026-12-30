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

//! K6c server gates (plan 08 §12, P5s): schedules, webhooks, notifications, push and offline replay.

use moqui_core::entity::EntityFacade;
use moqui_lib::object::Value;
use serde_json::json;

use super::notify::{self, Event, Kind};
use super::replay::{replay, Queued};
use super::schedule::{
    authorize, claim_due, delete, list, next_due, pending_authority, reconcile, run_now, set_enabled, settle, store,
    Outcome, Schedule, TaskSpec, LAUNCH,
};
use super::webhook::{deliveries, enroll, hmac_sha256, receive, rotate, HookSpec, Request, SecretBroker};
use super::{Refusal, DELIVERY, OCCURRENCE, PUSH, TRIGGER};
use crate::delegate::grant::Principal;
use crate::support::{millis_of, parse_iso, text_of};

const T: i64 = 1_800_000_000_000;
const MIN: i64 = 60_000;

fn facade() -> EntityFacade {
    let facade = crate::state_lease::tests::facade();
    for (user, role) in [("U", "AgpmMember"), ("V", "AgpmMember")] {
        let mut member = facade.make_value(super::PROJECT_MEMBER).unwrap();
        member.set("projectId", Value::string("P1"));
        member.set("userId", Value::string(user));
        member.set("roleEnumId", Value::string(role));
        member.create(&facade).unwrap();
    }
    facade
}

fn thread(facade: &EntityFacade, id: &str, user: &str) {
    let mut row = facade.make_value(crate::shell::CONVERSATION).unwrap();
    row.set("conversationId", Value::string(id));
    row.set("userId", Value::string(user));
    row.set("projectId", Value::string("P1"));
    row.set("statusId", Value::string("AgcActive"));
    row.create(facade).unwrap();
}

fn ui(user: &str) -> Principal {
    Principal::UserInterface { user_id: user.into() }
}

fn every(minutes: i64) -> TaskSpec {
    TaskSpec {
        project_id: Some("P1".into()),
        prompt: Some("check the build".into()),
        schedule: Some(Schedule::Interval { seconds: minutes * 60 }),
        ..TaskSpec::default()
    }
}

fn sign(facade: &EntityFacade, id: &str, user: &str) {
    let (_, hash) = pending_authority(facade, id).unwrap().unwrap();
    authorize(facade, id, &hash, &format!("r-{id}-{hash}"), &ui(user), T)
        .unwrap()
        .unwrap();
}

fn launches(facade: &EntityFacade) -> usize {
    facade
        .find(crate::effect::EFFECT)
        .unwrap()
        .eq("effectType", Value::string(LAUNCH))
        .disable_authz()
        .count()
        .unwrap() as usize
}

fn statuses(facade: &EntityFacade, id: &str) -> Vec<(String, String)> {
    facade
        .find(OCCURRENCE)
        .unwrap()
        .eq("triggerId", Value::string(id))
        .order_by("createdDate", false)
        .order_by("slotKey", false)
        .disable_authz()
        .list()
        .unwrap()
        .into_values()
        .iter()
        .map(|o| {
            (
                text_of(o, "statusId").unwrap_or_default(),
                text_of(o, "reason").unwrap_or_default(),
            )
        })
        .collect()
}

fn next_run(facade: &EntityFacade, id: &str) -> Option<i64> {
    let row = facade
        .find(TRIGGER)
        .unwrap()
        .eq("triggerId", Value::string(id))
        .disable_authz()
        .one()
        .unwrap();
    row.and_then(|r| millis_of(&r, "nextRunDate"))
}

fn at(text: &str) -> i64 {
    parse_iso(text).unwrap()
}

#[test]
fn due_slots_follow_the_zone_across_daylight_saving() {
    let ny = |h, m| Schedule::FixedTime {
        hour: h,
        minute: m,
        weekdays: vec![],
        zone: "America/New_York".into(),
    };
    // 02:30 does not exist on 2027-03-14: it runs after the gap, at 03:30 EDT
    assert_eq!(
        next_due(&ny(2, 30), at("2027-03-14T05:00:00Z")),
        Some(at("2027-03-14T07:30:00Z"))
    );
    // 01:30 happens twice on 2027-11-07: it runs once, at the earlier instant
    let first = next_due(&ny(1, 30), at("2027-11-07T04:00:00Z")).unwrap();
    assert_eq!(first, at("2027-11-07T05:30:00Z"));
    assert_eq!(next_due(&ny(1, 30), first), Some(at("2027-11-08T06:30:00Z")));
    // weekdays: from Friday 2027-01-15 to Monday
    let monday = Schedule::FixedTime {
        hour: 9,
        minute: 0,
        weekdays: vec![1],
        zone: "UTC".into(),
    };
    assert_eq!(next_due(&monday, T), Some(at("2027-01-18T09:00:00Z")));
    assert_eq!(next_due(&Schedule::Interval { seconds: 300 }, T), Some(T + 5 * MIN));
    assert_eq!(next_due(&Schedule::Once { at_ms: T }, T), None);
    assert_eq!(next_due(&Schedule::Webhook, T), None);
}

#[test]
fn p5s_a_schedule_starts_only_with_signed_authority_and_once_per_slot() {
    let facade = facade();
    let short = TaskSpec {
        schedule: Some(Schedule::Interval { seconds: 30 }),
        ..every(1)
    };
    assert_eq!(
        store(&facade, "U", None, "c0", &short, T).unwrap(),
        Err(Refusal::IntervalTooShort)
    );
    let elsewhere = TaskSpec {
        project_id: Some("P9".into()),
        ..every(5)
    };
    assert_eq!(
        store(&facade, "U", None, "c0", &elsewhere, T).unwrap(),
        Err(Refusal::NoProject)
    );
    let id = store(&facade, "U", None, "c1", &every(5), T).unwrap().unwrap();
    // the same client request returns the same task
    assert_eq!(store(&facade, "U", None, "c1", &every(5), T).unwrap(), Ok(id.clone()));
    assert_eq!(next_run(&facade, &id), Some(T + 5 * MIN));

    // saving starts no run: the due slot is recorded as unsigned
    let claimed = claim_due(&facade, T + 5 * MIN).unwrap();
    assert_eq!(claimed[0].reason.as_deref(), Some("unsigned"));
    assert_eq!(launches(&facade), 0);

    // only the run-as user, from the user interface, signs the exact authority
    let (_, hash) = pending_authority(&facade, &id).unwrap().unwrap();
    let agent = Principal::Run { run_id: "R".into() };
    assert_eq!(
        authorize(&facade, &id, &hash, "r1", &agent, T).unwrap(),
        Err(Refusal::UserOnly)
    );
    assert_eq!(
        authorize(&facade, &id, &hash, "r1", &ui("V"), T).unwrap(),
        Err(Refusal::UserOnly)
    );
    assert_eq!(
        authorize(&facade, &id, "00", "r1", &ui("U"), T).unwrap(),
        Err(Refusal::AuthorityMismatch)
    );
    authorize(&facade, &id, &hash, "r1", &ui("U"), T).unwrap().unwrap();
    let claimed = claim_due(&facade, T + 10 * MIN).unwrap();
    assert_eq!((claimed.len(), claimed[0].status.as_str()), (1, "queued"));
    assert_eq!(launches(&facade), 1);
    // the cursor moved: the same instant claims nothing more
    assert!(claim_due(&facade, T + 10 * MIN).unwrap().is_empty());
    assert_eq!(next_run(&facade, &id), Some(T + 15 * MIN));

    // a prompt change keeps the authority; a schedule change needs a new signature
    let prompt = TaskSpec {
        prompt: Some("new prompt".into()),
        ..TaskSpec::default()
    };
    store(&facade, "U", Some(&id), "c2", &prompt, T).unwrap().unwrap();
    assert_eq!(list(&facade, "U", None).unwrap()[0]["authorized"], true);
    let slower = TaskSpec {
        schedule: Some(Schedule::Interval { seconds: 600 }),
        ..TaskSpec::default()
    };
    store(&facade, "U", Some(&id), "c3", &slower, T + 11 * MIN)
        .unwrap()
        .unwrap();
    let row = &list(&facade, "U", None).unwrap()[0];
    assert_eq!(
        (row["authorized"].as_bool(), row["nextRunAt"].as_i64()),
        (Some(false), Some(T + 21 * MIN))
    );
    assert_eq!(
        store(&facade, "V", Some(&id), "c4", &prompt, T).unwrap(),
        Err(Refusal::NotOwner)
    );
    sign(&facade, &id, "U");

    // pause blocks the claim; resume computes the next slot from now
    set_enabled(&facade, "U", &id, false, T + 20 * MIN).unwrap().unwrap();
    assert!(claim_due(&facade, T + 30 * MIN).unwrap().is_empty());
    set_enabled(&facade, "U", &id, true, T + 30 * MIN).unwrap().unwrap();
    assert_eq!(next_run(&facade, &id), Some(T + 40 * MIN));

    // lost project rights: the occurrence is denied and recorded
    let mut member = facade
        .find(super::PROJECT_MEMBER)
        .unwrap()
        .eq("userId", Value::string("U"))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    member.set("thruDate", crate::support::stamp(T + 35 * MIN));
    member.update(&facade).unwrap();
    assert_eq!(
        claim_due(&facade, T + 40 * MIN).unwrap()[0].reason.as_deref(),
        Some("denied")
    );
    member.set("thruDate", Value::Null);
    member.update(&facade).unwrap();
    assert_eq!(launches(&facade), 1);
}

#[test]
fn p5s_run_now_failures_breaker_caps_delete_and_recovery() {
    let facade = facade();
    let id = store(&facade, "U", None, "c1", &every(60), T).unwrap().unwrap();
    sign(&facade, &id, "U");
    // run now races itself: one occurrence per request ID; the schedule stays
    let a = run_now(&facade, "U", &id, "q1", T).unwrap().unwrap();
    assert_eq!(run_now(&facade, "U", &id, "q1", T + 1).unwrap().unwrap(), a);
    assert_eq!(next_run(&facade, &id), Some(T + 60 * MIN));
    assert_eq!(run_now(&facade, "V", &id, "q9", T).unwrap(), Err(Refusal::NotOwner));
    // the pending cap
    run_now(&facade, "U", &id, "q2", T).unwrap().unwrap();
    run_now(&facade, "U", &id, "q3", T).unwrap().unwrap();
    let capped = run_now(&facade, "U", &id, "q4", T).unwrap().unwrap();
    assert_eq!(capped.reason.as_deref(), Some("pending_cap"));
    assert_eq!(launches(&facade), 3);

    // a lost member: the effect is gone, recovery enqueues it again under the same key
    for e in facade
        .find(crate::effect::EFFECT)
        .unwrap()
        .disable_authz()
        .list()
        .unwrap()
        .into_values()
    {
        e.delete(&facade).unwrap();
    }
    assert_eq!(reconcile(&facade, &id).unwrap(), 3);
    assert_eq!(reconcile(&facade, &id).unwrap(), 0);

    // three failures open the breaker; a failure counts once
    for q in ["manual:q1", "manual:q2", "manual:q3"] {
        assert!(settle(&facade, &id, q, &Outcome::Failed { reason: "error".into() }, T).unwrap());
        assert!(!settle(&facade, &id, q, &Outcome::Failed { reason: "error".into() }, T).unwrap());
    }
    assert_eq!(
        run_now(&facade, "U", &id, "q5", T).unwrap().unwrap().reason.as_deref(),
        Some("breaker")
    );

    // delete: queued occurrences are skipped, the late slot is ignored, admitted runs stay
    let id2 = store(&facade, "U", None, "c2", &every(60), T).unwrap().unwrap();
    sign(&facade, &id2, "U");
    run_now(&facade, "U", &id2, "r1", T).unwrap().unwrap();
    run_now(&facade, "U", &id2, "r2", T).unwrap().unwrap();
    settle(
        &facade,
        &id2,
        "manual:r1",
        &Outcome::Running { run_id: "RUN1".into() },
        T,
    )
    .unwrap();
    delete(&facade, "U", &id2, T).unwrap().unwrap();
    assert_eq!(
        statuses(&facade, &id2),
        vec![("running".into(), String::new()), ("skipped".into(), "deleted".into())]
    );
    assert!(claim_due(&facade, T + 120 * MIN)
        .unwrap()
        .iter()
        .all(|c| c.trigger_id != id2));

    // a one-time task stays due across downtime and runs once
    let once = TaskSpec {
        schedule: Some(Schedule::Once { at_ms: T + MIN }),
        ..every(1)
    };
    let id3 = store(&facade, "U", None, "c3", &once, T).unwrap().unwrap();
    sign(&facade, &id3, "U");
    let late = claim_due(&facade, T + 600 * MIN).unwrap();
    assert_eq!(late.iter().filter(|c| c.trigger_id == id3).count(), 1);
    assert_eq!(next_run(&facade, &id3), None);
}

struct Broker;

impl SecretBroker for Broker {
    fn redeem(&self, secret_ref: &str, _hook_id: &str) -> Option<Vec<u8>> {
        (secret_ref == "vault:hook").then(|| b"shh".to_vec())
    }
}

fn hook_task(facade: &EntityFacade, window_s: i64) -> (String, String, String) {
    let spec = TaskSpec {
        schedule: Some(Schedule::Webhook),
        ..every(1)
    };
    let id = store(facade, "U", None, "h1", &spec, T).unwrap().unwrap();
    sign(facade, &id, "U");
    let hook = HookSpec {
        signature_required: true,
        secret_ref: Some("vault:hook".into()),
        replay_header: Some("X-Delivery".into()),
        coalesce_window_s: window_s,
        fields: vec!["repo".into(), "ref".into()],
        prompt_template: "Build {{repo}} at {{ref}} {{token}}".into(),
        ..HookSpec::default()
    };
    let (hook_id, token) = enroll(facade, "U", &id, &hook).unwrap().unwrap();
    (id, hook_id, token)
}

fn signed(body: &[u8], delivery: &str) -> Vec<(String, String)> {
    let mac = moqui_lib::codec::hex_encode(&hmac_sha256(b"shh", body));
    vec![
        ("X-Hub-Signature-256".into(), format!("sha256={mac}")),
        ("X-Delivery".into(), delivery.into()),
    ]
}

fn post<'a>(hook_id: &'a str, token: &'a str, headers: &'a [(String, String)], body: &'a [u8]) -> Request<'a> {
    Request {
        hook_id,
        token,
        method: "POST",
        content_type: "application/json",
        headers,
        body,
    }
}

#[test]
fn p5s_webhooks_verify_first_and_start_one_run_per_replay_key() {
    let facade = facade();
    let (id, hook_id, token) = hook_task(&facade, 0);
    let body = br#"{"repo":"app","ref":"main","token":"x"}"#;
    let headers = signed(body, "d1");
    assert_eq!(
        receive(&facade, &post(&hook_id, "wrong", &headers, body), &Broker, T).unwrap(),
        Err(Refusal::BadToken)
    );
    let big = vec![b' '; super::MAX_BODY + 1];
    assert_eq!(
        receive(&facade, &post(&hook_id, &token, &headers, &big), &Broker, T).unwrap(),
        Err(Refusal::TooLarge)
    );
    assert_eq!(
        receive(&facade, &post(&hook_id, &token, &[], body), &Broker, T).unwrap(),
        Err(Refusal::SignatureMissing)
    );
    let forged = signed(b"other", "d1");
    assert_eq!(
        receive(&facade, &post(&hook_id, &token, &forged, body), &Broker, T).unwrap(),
        Err(Refusal::BadSignature)
    );
    // bad requests store nothing and start nothing
    assert_eq!(facade.find(DELIVERY).unwrap().disable_authz().count().unwrap(), 0);
    assert_eq!(launches(&facade), 0);

    let first = receive(&facade, &post(&hook_id, &token, &headers, body), &Broker, T)
        .unwrap()
        .unwrap();
    assert_eq!(first.outcome, "accepted");
    // another member gets the same replay key: one run
    let again = receive(&facade, &post(&hook_id, &token, &headers, body), &Broker, T + 1)
        .unwrap()
        .unwrap();
    assert_eq!(
        (again.outcome.as_str(), again.delivery_id),
        ("duplicate", first.delivery_id.clone())
    );
    assert_eq!(launches(&facade), 1);
    // only enrolled fields render; an unenrolled placeholder stays as written
    let effect = facade
        .find(crate::effect::EFFECT)
        .unwrap()
        .eq("effectType", Value::string(LAUNCH))
        .disable_authz()
        .list()
        .unwrap()
        .into_values()
        .remove(0);
    assert_eq!(
        crate::support::json_of(&effect, "payloadJson")["prompt"],
        "Build app at main {{token}}"
    );

    // a secret-shaped value in an enrolled field holds the delivery
    let leak = br#"{"repo":"ghp_abcdefghijklmnopqrstuvwxyz0123456789","ref":"main"}"#;
    let leak_headers = signed(leak, "d2");
    assert_eq!(
        receive(&facade, &post(&hook_id, &token, &leak_headers, leak), &Broker, T).unwrap(),
        Err(Refusal::Held)
    );
    assert_eq!(launches(&facade), 1);

    // manual start refuses; pause disables; rotation ends the old token
    assert_eq!(
        run_now(&facade, "U", &id, "m1", T).unwrap(),
        Err(Refusal::WebhookManual)
    );
    set_enabled(&facade, "U", &id, false, T).unwrap().unwrap();
    let h3 = signed(body, "d3");
    assert_eq!(
        receive(&facade, &post(&hook_id, &token, &h3, body), &Broker, T).unwrap(),
        Err(Refusal::Disabled)
    );
    set_enabled(&facade, "U", &id, true, T).unwrap().unwrap();
    let fresh = rotate(&facade, "U", &id).unwrap().unwrap();
    assert_eq!(
        receive(&facade, &post(&hook_id, &token, &h3, body), &Broker, T).unwrap(),
        Err(Refusal::BadToken)
    );
    assert_eq!(
        receive(&facade, &post(&hook_id, &fresh, &h3, body), &Broker, T)
            .unwrap()
            .unwrap()
            .outcome,
        "accepted"
    );

    // the list and the delivery log carry no token, secret or body
    let listed = json!([
        list(&facade, "U", None).unwrap(),
        deliveries(&facade, "U", &id).unwrap().unwrap()
    ])
    .to_string();
    for hidden in [token.as_str(), fresh.as_str(), "vault:hook", "main"] {
        assert!(!listed.contains(hidden), "{hidden}");
    }
    assert_eq!(deliveries(&facade, "V", &id).unwrap(), Err(Refusal::NotOwner));
}

#[test]
fn p5s_a_coalescing_window_joins_deliveries_to_one_queued_occurrence() {
    let facade = facade();
    let (id, hook_id, token) = hook_task(&facade, 60);
    let body = |n: u8| format!(r#"{{"repo":"app","ref":"r{n}"}}"#).into_bytes();
    let send = |n: u8, now: i64| {
        let b = body(n);
        let h = signed(&b, &format!("d{n}"));
        receive(&facade, &post(&hook_id, &token, &h, &b), &Broker, now)
            .unwrap()
            .unwrap()
            .outcome
    };
    assert_eq!(send(1, T), "accepted");
    assert_eq!(send(2, T + 10_000), "coalesced");
    // the window state is in rows: a restarted member sees it
    assert_eq!(send(3, T + 20_000), "coalesced");
    assert_eq!(launches(&facade), 1);
    // after the window a new occurrence starts
    assert_eq!(send(4, T + 61_000), "accepted");
    // once the queued occurrence runs, a new delivery does not join it
    let slot = format!("hook:{}", {
        let rows = facade
            .find(DELIVERY)
            .unwrap()
            .eq("outcomeEnumId", Value::string("accepted"))
            .order_by("receivedDate", true)
            .disable_authz()
            .list()
            .unwrap()
            .into_values();
        text_of(&rows[0], "deliveryId").unwrap()
    });
    settle(&facade, &id, &slot, &Outcome::Running { run_id: "R".into() }, T).unwrap();
    assert_eq!(send(5, T + 62_000), "accepted");
    assert_eq!(launches(&facade), 3);
}

fn device(facade: &EntityFacade, id: &str, user: &str, prefs: serde_json::Value) {
    let mut row = facade.make_value("moqui.security.user.WebPushSubscription").unwrap();
    row.set("webPushSubscriptionId", Value::string(id));
    row.set("userId", Value::string(user));
    row.set("agentPrefs", Value::string(prefs.to_string()));
    row.create(facade).unwrap();
}

#[test]
fn p5s_notifications_write_one_entry_per_event_and_respect_preferences() {
    let facade = facade();
    thread(&facade, "TU", "U");
    thread(&facade, "TV", "V");
    device(
        &facade,
        "dev-u",
        "U",
        json!({"notificationsEnabled": true, "notifyOnFailure": false}),
    );
    device(&facade, "dev-v", "V", json!({}));
    let ev = |id: &'static str, kind, thread: &'static str| Event {
        event_id: id,
        kind,
        conversation_id: thread,
        phase: "completed",
    };

    assert_eq!(
        notify::record(&facade, &ev("e1", Kind::Completion, "TU"), T).unwrap(),
        1
    );
    // a replayed event writes nothing new
    assert_eq!(
        notify::record(&facade, &ev("e1", Kind::Completion, "TU"), T + 1).unwrap(),
        0
    );
    assert_eq!(notify::record(&facade, &ev("e2", Kind::Approval, "TV"), T).unwrap(), 1);
    // device opt-out: the entry is written, no push
    assert_eq!(notify::record(&facade, &ev("e3", Kind::Failure, "TU"), T).unwrap(), 1);
    let pushes: Vec<String> = facade
        .find(PUSH)
        .unwrap()
        .disable_authz()
        .list()
        .unwrap()
        .into_values()
        .iter()
        .filter_map(|p| text_of(p, "eventId"))
        .collect();
    assert_eq!(pushes, vec!["e1", "e2"]);
    // the push carries phase, link and event ID only
    let body = notify::payload(&ev("e1", Kind::Completion, "TU"));
    let mut keys: Vec<&String> = body.as_object().unwrap().keys().collect();
    keys.sort();
    assert_eq!(keys, vec!["eventId", "kind", "link", "phase"]);

    // topic preference and thread preference
    let mut pref = facade.make_value("moqui.security.user.NotificationTopicUser").unwrap();
    pref.set("topic", Value::string("AgentCodeInput"));
    pref.set("userId", Value::string("U"));
    pref.set("receiveNotifications", Value::string("N"));
    pref.create(&facade).unwrap();
    assert_eq!(notify::record(&facade, &ev("e4", Kind::Input, "TU"), T).unwrap(), 0);
    let mut tu = facade.make_value(crate::shell::CONVERSATION_USER).unwrap();
    tu.set("conversationId", Value::string("TV"));
    tu.set("userId", Value::string("V"));
    tu.set("notifyEnumId", Value::string("AgcnNone"));
    tu.create(&facade).unwrap();
    assert_eq!(
        notify::record(&facade, &ev("e5", Kind::Completion, "TV"), T).unwrap(),
        0
    );

    // counts per user; open marks read
    let (items, unread) = notify::inbox(&facade, "U").unwrap();
    assert_eq!((items.len(), unread), (2, 2));
    assert_eq!(notify::open(&facade, "U", "e1", T).unwrap(), Ok("TU".into()));
    assert_eq!(notify::inbox(&facade, "U").unwrap().1, 1);
    assert_eq!(notify::open(&facade, "V", "e1", T).unwrap(), Err(Refusal::NotFound));
    // a lost thread: the item leaves the inbox and cannot open
    let mut gone = facade
        .find(crate::shell::CONVERSATION)
        .unwrap()
        .eq("conversationId", Value::string("TU"))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    gone.set("statusId", Value::string("AgcDeleted"));
    gone.update(&facade).unwrap();
    assert_eq!(notify::inbox(&facade, "U").unwrap(), (vec![], 0));
    assert_eq!(notify::open(&facade, "U", "e3", T).unwrap(), Err(Refusal::Forbidden));
}

#[test]
fn p5s_offline_replay_keeps_the_request_id_and_rechecks_access() {
    let facade = facade();
    let create = json!({"type": "thread.create", "commandId": "c-t", "threadId": "TR", "title": "t"});
    crate::command::dispatch(&facade, "U", &create, false).unwrap();
    let pin = Queued::Command {
        request_id: "q-pin".into(),
        command: json!({"type": "thread.pin", "threadId": "TR"}),
    };
    let first = replay(&facade, "U", true, &pin).unwrap();
    assert!(!first.replayed);
    // the reconnect after an ambiguous send returns the receipt and runs nothing new
    let again = replay(&facade, "U", true, &pin).unwrap();
    assert!(again.replayed);
    assert_eq!(again.sequence, first.sequence);
    // revoked access: nothing runs
    assert_eq!(replay(&facade, "U", false, &pin).unwrap_err().code, "forbidden");
    let other = Queued::Command {
        request_id: "q-v".into(),
        command: json!({"type": "thread.pin", "threadId": "TR"}),
    };
    assert_eq!(replay(&facade, "V", true, &other).unwrap_err().code, "not_found");
    // the request ID is the command ID
    let renamed = Queued::Command {
        request_id: "q-x".into(),
        command: json!({"type": "thread.pin", "commandId": "other"}),
    };
    assert_eq!(
        replay(&facade, "U", true, &renamed).unwrap_err().code,
        "invalid_command"
    );
    // a server-only command is not accepted from the queue
    let internal = Queued::Command {
        request_id: "q-i".into(),
        command: json!({"type": "thread.title.regeneration.complete", "threadId": "TR"}),
    };
    assert_eq!(replay(&facade, "U", true, &internal).unwrap_err().code, "internal_only");
    // a message to a thread the user does not own
    let msg = Queued::Message {
        request_id: "q-m".into(),
        thread_id: "TR".into(),
        text: "hi".into(),
    };
    assert_eq!(replay(&facade, "V", true, &msg).unwrap_err().code, "not_found");
}

/// DE-SCHEDULE (plan 20 §6), the part the memory driver can prove: a second member at the same instant finds the
/// cursor moved, downtime collapses missed slots into one launch, and a pause over downtime launches nothing. The race
/// of two members on a row lock needs Postgres (the memory driver has no row locks).
#[test]
fn de_schedule_second_member_downtime_and_pause_launch_once_per_slot() {
    let facade = facade();
    let id = store(&facade, "U", None, "ds1", &every(5), T).unwrap().unwrap();
    sign(&facade, &id, "U");
    let slot = T + 5 * MIN;
    assert_eq!(claim_due(&facade, slot).unwrap().len(), 1);
    // member B claims the same instant after member A committed
    assert!(claim_due(&facade, slot).unwrap().is_empty());
    assert_eq!((launches(&facade), statuses(&facade, &id).len()), (1, 1));

    // the scheduler is down for five hours: the 60 missed slots collapse into one launch
    let back = slot + 5 * 60 * MIN + MIN;
    assert_eq!(claim_due(&facade, back).unwrap().len(), 1);
    assert_eq!(launches(&facade), 2);
    assert_eq!(next_run(&facade, &id), Some(slot + 61 * 5 * MIN));
    assert!(claim_due(&facade, back).unwrap().is_empty());

    // paused before a second outage: nothing launches, and resume starts from now
    set_enabled(&facade, "U", &id, false, back + MIN).unwrap().unwrap();
    let later = back + 3 * 60 * MIN;
    assert!(claim_due(&facade, later).unwrap().is_empty());
    set_enabled(&facade, "U", &id, true, later).unwrap().unwrap();
    assert_eq!(next_run(&facade, &id), Some(later + 5 * MIN));
    assert_eq!(launches(&facade), 2);
}
