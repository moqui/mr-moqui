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

//! Talking with Assist in a call, the call's side, on the scripted fake provider: a director's name for their assistant opens
//! a conversation and starts no run; what their leg asks in it is their own run, whose answer the worker is told; no other
//! leg asks, nor any where Assist does not talk; a correction stops the run before it.

use super::*;
use crate::call_assist::tests::{bed, call_with_assist, field, install, login, set, Bed};
use crate::call_assist::{hear_call_assist, TEST_SAID, TEST_SENT};
use crate::provider::fake::{self, Step};
use crate::run::RunState;
use moqui_lib::object::Value;
use std::collections::BTreeMap;

const WAIT: Duration = Duration::from_secs(10);

/// What `user`'s leg said, or with `kind` asked.
fn hear(bed: &Bed, call: &str, user: &str, text: &str, kind: &str) -> BTreeMap<String, Value> {
    let leg = format!("{call}-{user}");
    let parameters = [
        ("callSessionId", call),
        ("callLegId", &leg),
        ("text", text),
        ("askKind", kind),
    ]
    .map(|(name, value)| (name.to_string(), Value::string(value)));
    hear_call_assist(&BTreeMap::from(parameters), &bed.facade).unwrap()
}

/// The messages sent to the call's Assist leg, once there are `count`.
fn sent(call: &str, count: usize) -> Vec<Json> {
    let began = Instant::now();
    loop {
        let sent: Vec<Json> = lock(&TEST_SENT)
            .iter()
            .filter(|(leg, _)| *leg == format!("{call}-AG"))
            .map(|(_, message)| message.clone())
            .collect();
        if sent.len() >= count {
            return sent;
        }
        assert!(began.elapsed() < WAIT, "{count} messages did not come: {sent:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn talking(name: &str, call: &str) -> Bed {
    let bed = bed(name);
    {
        let _entered = bed.ctx.enter();
        install();
        call_with_assist(&bed.facade, call);
        set(
            &bed.facade,
            "moqui.call.CallCaptions",
            ("callSessionId", call),
            "assistLive",
            "Y",
        );
        login("ann");
    }
    bed
}

#[test]
fn a_name_opens_a_conversation_and_what_is_asked_in_it_is_the_directors_run() {
    let bed = talking("live", "CV1");
    let _entered = bed.ctx.enter();
    let out = hear(&bed, "CV1", "carl", "Pip, how many orders are open?", "");
    assert_eq!(
        (field(&out, "heard"), field(&out, "runId")),
        ("talk".to_string(), String::new())
    );
    let opened = sent("CV1", 1).pop().unwrap();
    assert_eq!(
        opened,
        json!({"type": "live.open", "leg": "CV1-carl", "name": "Pip", "speaker": "carl", "text": "how many orders are open?"})
    );
    // one who does not direct opens none
    assert_eq!(
        field(&hear(&bed, "CV1", "bob", "Assist, open the orders.", ""), "heard"),
        "ignored"
    );
    assert_eq!(sent("CV1", 1).len(), 1);

    // no name is needed in it
    fake::script(&bed.endpoint, vec![fake::Reply::text("**Forty** orders are open.")]);
    let out = hear(&bed, "CV1", "carl", "How many orders are open?", "task");
    let run_id = field(&out, "runId");
    assert_eq!(run::wait_for(&bed.factory, &run_id, WAIT).unwrap(), RunState::Completed);
    let run = run::load_run(&bed.facade, &run_id).unwrap().unwrap();
    assert_eq!((run.user_id.as_str(), run.agent_id.as_str()), ("carl", "assist"));
    assert_eq!(
        sent("CV1", 2)[1],
        json!({"type": "live.told", "leg": "CV1-carl", "text": "result done\nForty orders are open.",
            "say": "Forty orders are open.", "over": true})
    );
    assert!(
        !lock(&TEST_SAID).iter().any(|(leg, _, _)| leg == "CV1-AG"),
        "the voice says it, not the run"
    );

    // nor may another leg ask by the way of the conversation, or a stop find anything
    let out = hear(&bed, "CV1", "bob", "Delete the orders.", "task");
    assert_eq!(field(&out, "reasonCode"), "notDirector");
    let refused = &sent("CV1", 3)[2];
    assert_eq!((&refused["leg"], &refused["over"]), (&json!("CV1-bob"), &json!(true)));
    assert!(
        refused["text"].as_str().unwrap().starts_with("result failed\n"),
        "{refused}"
    );
    hear(&bed, "CV1", "carl", "Stop.", "cancel");
    assert_eq!(sent("CV1", 4)[3]["say"], "Nothing was running.");

    // where Assist does not talk a request needs the name
    set(
        &bed.facade,
        "moqui.call.CallCaptions",
        ("callSessionId", "CV1"),
        "assistLive",
        "N",
    );
    let out = hear(&bed, "CV1", "carl", "How many orders are open?", "task");
    assert_eq!(field(&out, "reasonCode"), "notListening");
}

#[test]
fn a_correction_stops_the_run_before_it() {
    let bed = talking("correct", "CV2");
    let _entered = bed.ctx.enter();
    fake::script(
        &bed.endpoint,
        vec![
            fake::Reply::steps(vec![
                Step::Text("The red".to_string()),
                Step::Gate("CV2-never".to_string()),
            ]),
            fake::Reply::text("Three blue ones."),
        ],
    );
    let first = field(&hear(&bed, "CV2", "ann", "How many red ones?", "task"), "runId");
    let began = Instant::now();
    while fake::requests(&bed.endpoint).is_empty() {
        assert!(began.elapsed() < WAIT);
        std::thread::sleep(Duration::from_millis(10));
    }
    let second = field(&hear(&bed, "CV2", "ann", "No, the blue ones.", "interrupt"), "runId");
    assert_ne!(first, second);
    assert_eq!(run::wait_for(&bed.factory, &first, WAIT).unwrap(), RunState::Canceled);
    assert_eq!(run::wait_for(&bed.factory, &second, WAIT).unwrap(), RunState::Completed);
    let says: Vec<Json> = sent("CV2", 1).iter().map(|told| told["say"].clone()).collect();
    assert_eq!(says, ["Three blue ones."], "who stopped the first knows");
}

/// A plain stop needs no request of the model's, and only the one who asked stops their run.
#[test]
fn a_stop_that_is_heard_stops_the_run_whatever_the_voice_makes_of_it() {
    let bed = talking("heard-stop", "CV3");
    let _entered = bed.ctx.enter();
    fake::script(
        &bed.endpoint,
        vec![fake::Reply::steps(vec![
            Step::Text("The red".to_string()),
            Step::Gate("CV3-never".to_string()),
        ])],
    );
    let asked = field(&hear(&bed, "CV3", "ann", "How many red ones?", "task"), "runId");
    let began = Instant::now();
    while fake::requests(&bed.endpoint).is_empty() {
        assert!(began.elapsed() < WAIT);
        std::thread::sleep(Duration::from_millis(10));
    }
    for (user, said) in [("carl", "Stop."), ("ann", "Stop at the second one.")] {
        assert_eq!(field(&hear(&bed, "CV3", user, said, ""), "heard"), "ignored");
    }
    assert_eq!(
        field(&hear(&bed, "CV3", "ann", "Stop, never mind.", ""), "heard"),
        "stop"
    );
    assert_eq!(run::wait_for(&bed.factory, &asked, WAIT).unwrap(), RunState::Canceled);
    assert_eq!(field(&hear(&bed, "CV3", "ann", "Stop.", ""), "heard"), "ignored");
    let told = sent("CV3", 1);
    assert_eq!((told.len(), &told[0]["say"]), (1, &json!("The user stopped it.")));
}

#[test]
fn a_stop_is_nothing_but_one() {
    for said in [
        "Stop.",
        "Stop, never mind.",
        "No, cancel that please.",
        "Olvídalo.",
        "Arrête, s'il te plaît.",
    ] {
        assert!(name::is_stop(said), "{said}");
    }
    for said in [
        "",
        "Okay.",
        "Please.",
        "Stop at the second one.",
        "Never do that.",
        "Para el lunes.",
    ] {
        assert!(!name::is_stop(said), "{said}");
    }
}

#[test]
fn what_waits_on_the_screen_is_said_plainly_with_no_voice() {
    assert_eq!(
        said_plainly("progress\nThe assistant asks the user, on their screen: which?"),
        crate::call_assist::ON_SCREEN
    );
    assert_eq!(said_plainly("result done\nForty.\nAnd two."), "Forty.\nAnd two.");
}
