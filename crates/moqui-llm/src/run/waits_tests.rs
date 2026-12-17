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

//! A run that waits on a command ([`super::super::waits`]): it ends with the command, the user's message, the longest
//! wait or what it waits on gone, goes on after a restart, and is stopped at once; it holds no lease meanwhile.

use super::*;
use crate::tools::schema::{object, Property};
use crate::tools::{AgentTool, Classification, ToolInput, ToolOutcome, ToolSpec, Waited};

/// Its own capability, so the other tests' tool lists are without it.
const WAIT_CAP: &str = "test.wait";

/// What the test tool's waits have come to, by key.
static FOUND: Mutex<Vec<(String, Waited)>> = Mutex::new(Vec::new());

/// The calls that may pause now, of those whose key starts with `held`.
static LET_GO: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn comes_to(key: &str, found: Waited) {
    let mut known = lock(&FOUND);
    known.retain(|(other, _)| other != key);
    known.push((key.to_string(), found));
}

/// Pauses to wait on its `key`, and says how the wait ended.
struct TestWait(ToolSpec);

impl Default for TestWait {
    fn default() -> Self {
        let mut spec = ToolSpec::new(
            "test_wait",
            "Waits on something.",
            object(&[Property::required("key", "string", "")]),
            Classification::Read,
        )
        .needs(&[WAIT_CAP]);
        spec.may_pause = true;
        Self(spec)
    }
}

impl AgentTool for TestWait {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }

    fn call(&self, ctx: &mut TurnContext<'_>, args: Json) -> ToolOutcome {
        // works in place until the test lets it go
        let key = args["key"].as_str().unwrap_or_default();
        while key.starts_with("held") && !lock(&LET_GO).iter().any(|known| known == key) {
            std::thread::sleep(Duration::from_millis(10));
        }
        match waits::pause(ctx, args["key"].as_str().unwrap_or_default()) {
            Some(pause) => ToolOutcome::Pause(pause),
            None => ToolOutcome::text("still running"),
        }
    }

    fn waited(&self, args: &Json, key: &str) -> Waited {
        assert_eq!(args["key"], key, "the call's own arguments");
        lock(&FOUND).iter().find(|(known, _)| known == key).map_or(
            Waited::Going("building".to_string()),
            |(_, found)| match found {
                Waited::Unknown(why) if why == "panic" => panic!("a look that fails unexpectedly"),
                found => found.clone(),
            },
        )
    }

    fn resume(&self, _ctx: &mut TurnContext<'_>, _args: Json, input: &ToolInput) -> ToolOutcome {
        let ended = waits::Ended::of(input).expect("the end of the wait");
        ToolOutcome::text(format!("{:?} {} {}", ended.why, ended.key, ended.found))
    }
}

crate::submit_tool!(TestWait);

fn started(bed: &Bed, key: &str, surface: Surface) -> String {
    // nothing left of a run before it
    fake::clear(&bed.endpoint);
    fake::script(
        &bed.endpoint,
        vec![
            tools(vec![tool("w1", "test_wait", json!({"key": key}))]),
            fake::Reply::text("Read it."),
            fake::Reply::text("And the rest."),
        ],
    );
    let request = StartRequest {
        surface,
        extra_caps: vec![WAIT_CAP.to_string()],
        ..request("Build it")
    };
    start_run(&bed.factory, &request).unwrap().run_id
}

/// A run whose call waits on `key`, paused.
fn waiting(bed: &Bed, key: &str, surface: Surface) -> String {
    let run_id = started(bed, key, surface);
    wait_for(&bed.factory, &run_id, WAIT).unwrap();
    run_id
}

/// A run whose call works in place on `key`, until [`let_go`].
fn in_place(bed: &Bed, key: &str) -> String {
    let run_id = started(bed, key, Surface::Drawer);
    let deadline = Instant::now() + WAIT;
    while call_statuses(bed, &run_id) != [("test_wait".to_string(), "AgtcRunning".to_string())] {
        assert!(Instant::now() < deadline, "the call never started");
        std::thread::sleep(Duration::from_millis(10));
    }
    run_id
}

fn let_go(key: &str) {
    lock(&LET_GO).push(key.to_string());
}

fn ended(bed: &Bed, run_id: &str) -> RunState {
    let deadline = Instant::now() + WAIT;
    loop {
        let state = wait_for(&bed.factory, run_id, WAIT).unwrap();
        if state.is_terminal() || Instant::now() > deadline {
            return state;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The result the model read of the waiting call.
fn read_of(bed: &Bed) -> String {
    fake::requests(&bed.endpoint).last().unwrap()["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|message| message["role"] == "tool")
        .and_then(|message| message["text"].as_str())
        .unwrap_or_default()
        .to_string()
}

#[test]
fn a_run_that_waits_on_a_command_holds_nothing_and_goes_on_when_it_ends_also_after_a_restart() {
    let bed = bed("wait-over");
    let _entered = bed.ctx.enter();
    let run_id = waiting(&bed, "w-over", Surface::Drawer);
    let run = load_run(&bed.facade, &run_id).unwrap().unwrap();
    assert_eq!(
        (run.state, run.pause_kind),
        (RunState::InputRequired, Some(PauseKind::Wait))
    );
    assert!(run.lease_owner.is_none() && !run.waits_for_user());
    assert!(!engine(&bed.factory).is_local(&run_id));
    // it is at work for its user, and only its watcher says what it waits on
    assert!(submit_input(&bed.factory, &run_id, USER, "remote", "done", None).is_err());
    // the server restarts: its sweep takes the wait up again
    waits::forget_all(&bed.factory);
    lease::sweep_logged(&bed.factory);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(
        load_run(&bed.facade, &run_id).unwrap().unwrap().state,
        RunState::InputRequired
    );
    comes_to("w-over", Waited::Over(json!({"matched": "prompt"})));
    assert_eq!(ended(&bed, &run_id), RunState::Completed);
    assert_eq!(read_of(&bed), r#"Over w-over {"matched":"prompt"}"#);
    // the last line of its output came live, and was not stored
    let live = engine(&bed.factory).hub().wait(&run_id, None, Duration::ZERO);
    assert!(live
        .iter()
        .any(|event| event.event_type == "tool.output" && event.payload["line"] == "building"));
    assert!(!types(&stored(&bed, &run_id)).contains(&"tool.output"));
}

#[test]
fn a_message_ends_the_wait_and_is_read_after_its_result() {
    let bed = bed("wait-message");
    let _entered = bed.ctx.enter();
    let run_id = waiting(&bed, "w-message", Surface::Drawer);
    submit_input(&bed.factory, &run_id, USER, "message", "How far is it?", None).unwrap();
    assert_eq!(ended(&bed, &run_id), RunState::Completed);
    assert_eq!(read_of(&bed), "Message w-message null");
    let sent = fake::requests(&bed.endpoint);
    let last = sent.last().unwrap()["messages"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert!(
        last["role"] == "user" && last["text"].as_str().unwrap().contains("How far is it?"),
        "{last}"
    );
}

/// The watcher and the user's message may each end the same wait: the spare end is the runtime's own, and the model
/// never reads it as an empty message of the user's.
#[test]
fn a_wait_ended_twice_is_no_message_of_the_users() {
    let bed = bed("wait-twice");
    let _entered = bed.ctx.enter();
    let run_id = waiting(&bed, "w-twice", Surface::Drawer);
    let end = json!({"wait": "w-twice", "why": "message", "found": null, "seconds": 0});
    for _ in 0..2 {
        super::super::add_input(&bed.facade, &run_id, USER, "AgikWait", "", Some(&end), None).unwrap();
    }
    submit_input(&bed.factory, &run_id, USER, "message", "How far is it?", None).unwrap();
    assert_eq!(ended(&bed, &run_id), RunState::Completed);
    let sent = fake::requests(&bed.endpoint);
    let messages = sent.last().unwrap()["messages"].as_array().unwrap().clone();
    let said: Vec<&str> = messages
        .iter()
        .filter(|message| message["role"] == "user")
        .map(|message| message["text"].as_str().unwrap())
        .collect();
    assert!(
        said.last().unwrap().contains("How far is it?") && said.iter().all(|text| !text.is_empty()),
        "{said:?}"
    );
}

#[test]
fn stop_ends_a_waiting_run_at_once_and_says_the_command_goes_on() {
    let bed = bed("wait-stop");
    let _entered = bed.ctx.enter();
    let run_id = waiting(&bed, "w-stop", Surface::Drawer);
    assert_eq!(
        cancel_run(&bed.factory, &run_id, Some(USER)).unwrap(),
        RunState::Canceled
    );
    let result = stored(&bed, &run_id)
        .into_iter()
        .find(|event| event.event_type == "tool.result")
        .unwrap()
        .payload;
    assert!(
        result["text"].as_str().unwrap().contains("may still be running"),
        "{result}"
    );
    assert_eq!(result["brief"], "left running");
    // what it waited on ends later, and nothing goes on
    comes_to("w-stop", Waited::Over(Json::Null));
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(
        load_run(&bed.facade, &run_id).unwrap().unwrap().state,
        RunState::Canceled
    );
}

#[test]
fn a_wait_ends_at_the_longest_and_when_what_it_waits_on_is_gone() {
    let bed = bed_with("wait-time", "", r#"<limits long-wait-seconds="1"/>"#);
    let _entered = bed.ctx.enter();
    let run_id = waiting(&bed, "w-time", Surface::Tui);
    assert_eq!(ended(&bed, &run_id), RunState::Completed);
    assert_eq!(read_of(&bed), "Time w-time null");

    let bed = self::bed("wait-lost");
    let _entered = bed.ctx.enter();
    comes_to("w-lost", Waited::Gone);
    let run_id = waiting(&bed, "w-lost", Surface::Drawer);
    assert_eq!(ended(&bed, &run_id), RunState::Completed);
    assert_eq!(read_of(&bed), "Lost w-lost null");
}

#[test]
fn a_run_nobody_watches_is_not_paused_to_wait() {
    let bed = bed("wait-job");
    let _entered = bed.ctx.enter();
    let run_id = waiting(&bed, "w-job", Surface::Job);
    assert_eq!(ended(&bed, &run_id), RunState::Completed);
    assert_eq!(read_of(&bed), "still running");
}

#[test]
fn a_message_sent_while_the_tool_waits_in_place_ends_the_pause_too() {
    let bed = bed("wait-early-message");
    let _entered = bed.ctx.enter();
    let run_id = in_place(&bed, "held-message");
    let at = submit_input(&bed.factory, &run_id, USER, "message", "How far is it?", None).unwrap();
    assert_eq!(at, RunState::Working);
    let_go("held-message");
    assert_eq!(ended(&bed, &run_id), RunState::Completed);
    assert_eq!(read_of(&bed), "Message held-message null");
}

#[test]
fn a_stop_sent_while_the_tool_waits_in_place_stops_the_run_at_its_pause() {
    let bed = bed("wait-early-stop");
    let _entered = bed.ctx.enter();
    let run_id = in_place(&bed, "held-stop");
    assert_eq!(
        cancel_run(&bed.factory, &run_id, Some(USER)).unwrap(),
        RunState::Working
    );
    let_go("held-stop");
    assert_eq!(ended(&bed, &run_id), RunState::Canceled);
    let results = stored(&bed, &run_id);
    let result = results.iter().find(|event| event.event_type == "tool.result").unwrap();
    assert_eq!(result.payload["brief"], "left running");
}

#[test]
fn a_look_that_fails_ends_no_wait_and_a_stopped_run_is_not_looked_at() {
    let bed = bed("wait-fails");
    let _entered = bed.ctx.enter();
    comes_to("w-fails", Waited::Unknown("the database is down".to_string()));
    comes_to("w-panics", Waited::Unknown("panic".to_string()));
    let (fails, panics) = (
        waiting(&bed, "w-fails", Surface::Drawer),
        waiting(&bed, "w-panics", Surface::Drawer),
    );
    // longer than what is gone takes to be given up
    std::thread::sleep(Duration::from_millis(600));
    for run_id in [&fails, &panics] {
        let state = load_run(&bed.facade, run_id).unwrap().unwrap().state;
        assert_eq!(state, RunState::InputRequired, "a look that fails is no end");
    }
    let watched = |run_id: &str| engine(&bed.factory).waits().has(run_id);
    assert!(watched(&fails) && watched(&panics));
    cancel_run(&bed.factory, &panics, Some(USER)).unwrap();
    comes_to("w-fails", Waited::Over(Json::Null));
    assert_eq!(ended(&bed, &fails), RunState::Completed);
    let deadline = Instant::now() + WAIT;
    while watched(&panics) {
        assert!(Instant::now() < deadline, "a stopped run is looked at no more");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Runs that wait for weeks do not keep the newer ones from being looked at after a restart, however many they are.
#[test]
fn every_waiting_run_is_armed() {
    let bed = bed("waits-many");
    let _entered = bed.ctx.enter();
    waits::unwatched(&bed.factory);
    let most = usize::try_from(crate::run::lease::SWEEP_MAX).unwrap();
    let ids: Vec<String> = (0..most * 2 + 1).map(|at| format!("W{at:05}")).collect();
    for run_id in &ids {
        let fields = [
            ("agentRunId", run_id.as_str()),
            ("statusId", "AgrInputRequired"),
            ("pauseKindEnumId", PauseKind::Worker.enum_id()),
            ("pauseRef", "all@1"),
        ];
        crate::run::model::tests::row(&bed.facade, RUN, &fields);
    }
    waits::sweep(&bed.factory);
    let armed = |run_id: &String| engine(&bed.factory).waits().has(run_id);
    assert_eq!(ids.iter().filter(|run_id| armed(run_id)).count(), ids.len());
}
