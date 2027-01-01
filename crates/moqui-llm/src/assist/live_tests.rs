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

//! Talking in the drawer: a whole conversation on the fake engine (a request handed on, its run's answer said, what was
//! said kept), who may begin one, and the pieces: the ear, where a piece of a reply ends, what the voice is told of a run.

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_lib::object::Value;

use super::*;
use crate::provider::fake;
use crate::run::{grant_agent_use, start_run, StartRequest};
use crate::text_of;

const WAIT: Duration = Duration::from_secs(15);

struct Bed {
    /// The tests share the process's places for those who talk: one at a time.
    _alone: std::sync::MutexGuard<'static, ()>,
    ctx: ExecutionContext,
    facade: EntityFacade,
    /// One of its own: a person has one conversation in the whole process.
    user: String,
}

/// A server with an agent on the scripted provider and, with `binds`, the models that talk.
fn bed(name: &str, binds: &str) -> Bed {
    static ALONE: Mutex<()> = Mutex::new(());
    let alone = ALONE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    moqui_core::script::clear_context_stack();
    let conf = format!(
        r#"<moqui-conf><llm-facade>
            <endpoint id="live-{name}" protocol="fake" local="true"/>
            <model id="live-{name}" endpoint="live-{name}" name="fake-1" context-window="32768"/>
            <endpoint id="here" protocol="local" local="true"/>
            <endpoint id="away" protocol="chat-completions" url="http://127.0.0.1:9"/>
            <model id="talks" endpoint="here" name="fake:live"/>
            <model id="talks-itself" endpoint="here" name="fake:live-whole"><api-config>{{"speaks": true, "sees": true}}</api-config></model>
            <model id="speaks" endpoint="here" name="fake:tts"/>
            <model id="speaks-away" endpoint="away" name="tts"/>
            <model id="hears" endpoint="here" name="fake:stt"/>
            <bind feature="assist" model="live-{name}" reasoning="none"/>
            {binds}
        </llm-facade></moqui-conf>"#
    );
    let ctx = ExecutionContextFactory::test_context_in(
        &conf,
        moqui_core::service::ServicePools::idle(),
        moqui_core::context::framework_dir(),
    );
    let user = format!("live.{name}");
    let facade = moqui_core::testing::open();
    ctx.factory().set_entity(facade.clone());
    fake::clear(&format!("live-{name}"));
    let row = |entity: &str, fields: &[(&str, &str)]| {
        let mut value = facade.make_value(entity).unwrap();
        for (field, text) in fields {
            value.set(*field, Value::string(*text));
        }
        value.create(&facade).unwrap();
    };
    row(
        "moqui.security.UserAccount",
        &[("userId", &user), ("username", &user), ("userFullName", "Live Tester")],
    );
    grant_agent_use(&facade, &user);
    row(
        "moqui.agent.AgentDefinition",
        &[
            ("agentId", "assist"),
            ("agentName", "Assist"),
            ("featureId", "assist"),
            ("surfaces", "drawer"),
        ],
    );
    Bed {
        _alone: alone,
        ctx,
        facade,
        user,
    }
}

const ALL: &str = r#"<bind feature="live" model="talks"/><bind feature="speak" model="speaks"/>
    <bind feature="transcribe" model="hears"/>"#;

fn begin(bed: &Bed, start: &Json) -> Result<Ready, DrawerError> {
    moqui_core::user::as_user(&bed.user, || prepare(start)).expect("the test's user")
}

/// `seconds` of a voice (a loud tone) or of quiet, as 80 ms pieces.
fn heard(seconds: f32, loud: bool) -> Vec<In> {
    let level = if loud { 0.2 } else { 0.0 };
    (0..(seconds / 0.08) as usize)
        .map(|_| In::Sound((0..BLOCK).map(|n| level * (n as f32 * 0.17).sin()).collect()))
        .collect()
}

/// A conversation on a thread, and what the page hears of it.
struct Page {
    input: Sender<In>,
    output: Receiver<Out>,
    thread: std::thread::JoinHandle<Json>,
}

impl Page {
    fn open(bed: &Bed, start: &Json) -> Self {
        Self::of(bed, begin(bed, start).map_err(|error| error.message).unwrap())
    }

    fn of(bed: &Bed, ready: Ready) -> Self {
        let factory = Arc::clone(bed.ctx.factory());
        let (input, hears) = channel();
        let (says, output) = channel();
        let says = Mutex::new(says);
        let page: Arc<super::Page> = Arc::new(move |out| lock(&says).send(out).is_ok());
        let thread = std::thread::spawn(move || talk(&factory, ready, &hears, &page));
        let page = Self { input, output, thread };
        page.until("ready");
        page
    }

    fn say(&self, input: impl IntoIterator<Item = In>) {
        for input in input {
            self.input.send(input).unwrap();
        }
    }

    /// The message of `kind`, the next there is, giving quiet while it waits.
    fn until(&self, kind: &str) -> Json {
        let began = Instant::now();
        while began.elapsed() < WAIT {
            match self.output.recv_timeout(Duration::from_millis(40)) {
                Ok(Out::Message(message)) if message["type"] == kind => return message,
                Ok(_) => {}
                Err(_) => {
                    let _ = self.input.send(In::Sound(vec![0.0; BLOCK / 2]));
                }
            }
        }
        panic!("no {kind} came");
    }
}

#[test]
fn a_request_is_handed_on_and_its_answer_is_said_and_kept() {
    let bed = bed("whole", ALL);
    let _entered = bed.ctx.enter();
    let page = Page::open(&bed, &json!({}));

    // a voice, then quiet: the model asks for it
    page.say(heard(0.8, true).into_iter().chain(heard(1.6, false)));
    let ask = page.until("ask");
    assert_eq!(
        (ask["kind"].as_str(), ask["call"].as_u64()),
        (Some("task"), Some(1)),
        "{ask}"
    );
    let text = ask["text"].as_str().unwrap().to_string();
    assert!(text.ends_with("ms of a voice"), "{ask}");
    assert_eq!(ask["with"], Json::Null, "the voice said nothing to it");

    // the page sends it as a turn, and the voice is told the answer
    fake::script("live-whole", vec![fake::Reply::text("**Forty** orders are open.")]);
    let run = start_run(
        bed.ctx.factory(),
        &StartRequest {
            user_id: bed.user.clone(),
            text,
            ..StartRequest::default()
        },
    )
    .unwrap();
    page.say([In::Message(json!({"type": "asked", "call": 1, "runId": run.run_id}))]);
    let reply = page.until("reply")["reply"].as_u64().unwrap();
    let mut said = String::new();
    let mut pcm = 0;
    let began = Instant::now();
    loop {
        assert!(began.elapsed() < WAIT, "the reply was not spoken");
        match page.output.recv_timeout(WAIT).unwrap() {
            Out::Message(message) if message["type"] == "text" => said.push_str(message["delta"].as_str().unwrap()),
            Out::Message(message) if message["type"] == "spoken" => break,
            Out::Speech { reply: of, pcm: sound } => {
                assert_eq!(of, reply);
                pcm += sound.len();
            }
            Out::Message(_) => {}
            other => panic!("not in the drawer: {other:?}"),
        }
    }
    assert_eq!(said.trim(), "Forty orders are open.");
    assert!(pcm > 2 * SPEAK_RATE as usize / 2, "{pcm} bytes of speech");

    // the page goes: what was said is in the conversation, and its use is on record
    drop(page.input);
    assert_eq!(page.thread.join().unwrap()["reason"], "left");
    let shown = super::super::spoken::shown(&bed.facade, &run.conversation_id);
    let lines: Vec<_> = shown
        .iter()
        .map(|line| (line["by"].as_str().unwrap(), line["text"].as_str().unwrap()))
        .collect();
    assert_eq!(lines, [("voice", "Forty orders are open.")], "{shown:?}");
    assert_eq!(shown[0]["afterSeq"], 2, "after the answer it tells: {shown:?}");
    let conversation = bed.facade.find(run::CONVERSATION).unwrap();
    let conversation = conversation
        .eq("conversationId", Value::string(&run.conversation_id))
        .one();
    let whole = super::super::history::transcript(&bed.facade, &conversation.unwrap().unwrap()).unwrap();
    assert!(whole.contains("**Assist**, aloud\n\nForty orders are open."), "{whole}");
    let calls = bed.facade.find("moqui.llm.LlmCall").unwrap();
    let calls = calls.eq("clientId", Value::string("assist:live")).list().unwrap();
    let models: HashSet<_> = calls
        .values()
        .iter()
        .filter_map(|row| text_of(row, "modelId"))
        .collect();
    assert!(models.contains("talks") && models.contains("speaks"), "{models:?}");
}

/// A model with a voice of its own needs none bound to `speak`, and one that sees is shown the newest picture, until its user
/// shows none. The others get neither.
#[test]
fn a_model_that_speaks_and_sees_itself() {
    let bed = bed("itself", r#"<bind feature="live" model="talks-itself"/>"#);
    let _entered = bed.ctx.enter();
    let registry = crate::facade(bed.ctx.factory()).registry(&bed.facade);
    let both = LiveTraits {
        speaks: true,
        sees: true,
    };
    assert_eq!((offered(&registry, 1), offered(&registry, 0)), (Some(both), None));
    let page = Page::open(&bed, &json!({}));
    let ask = |loud: Vec<In>| {
        page.say(loud.into_iter().chain(heard(0.8, false)));
        page.until("ask")["text"].as_str().unwrap().to_string()
    };
    page.say([In::Picture(vec![1; 5]), In::Picture(vec![1; 7])]);
    assert!(ask(heard(0.8, true)).ends_with("of a voice and a picture of 7"));
    page.say([In::Message(json!({"type": "unseen"}))]);
    assert!(ask(heard(0.8, true)).ends_with("of a voice"));

    // the page's own answer is told in its voice, and all of it was given before `spoken`
    page.say([In::Message(
        json!({"type": "done", "call": 1, "text": "It is stopped."}),
    )]);
    page.until("reply");
    let mut pcm = 0;
    loop {
        match page.output.recv_timeout(WAIT).unwrap() {
            Out::Speech { reply, pcm: sound } => {
                assert_eq!((reply, sound[..2].to_vec()), (1, 8191i16.to_le_bytes().to_vec()));
                pcm += sound.len();
            }
            Out::Message(message) if message["type"] == "spoken" => break,
            Out::Message(_) => {}
            other => panic!("not in the drawer: {other:?}"),
        }
    }
    assert_eq!(pcm, 3 * 1920 * 2);
}

/// What a conversation in a call is opened with was said before it: one that watches hears it with the first picture, which
/// comes a moment after it began, and goes on without one that does not come.
#[test]
fn a_question_is_heard_with_the_first_picture_of_a_call() {
    let bed = bed("watches", r#"<bind feature="live" model="talks-itself"/>"#);
    let _entered = bed.ctx.enter();
    for (call, watches, comes, ends) in [
        ("SHOWN", true, true, "of a voice and a picture of 7"),
        ("NOT_SHOWN", true, false, "of a voice"),
        ("NOT_WATCHED", false, false, "of a voice"),
    ] {
        let who = InCall {
            call,
            name: "Pip",
            speaker: "Ann",
            watches,
            quiet: Duration::from_secs(20),
            ..InCall::default()
        };
        let ready = prepare_call(bed.ctx.factory(), &who)
            .map_err(|error| error.message)
            .unwrap();
        let page = Page::of(&bed, ready);
        page.say(heard(0.8, true).into_iter().chain(heard(1.6, false)));
        if comes {
            std::thread::sleep(Duration::from_millis(150));
            page.say([In::Picture(vec![1; 7])]);
        }
        let ask = page.until("ask");
        assert!(ask["text"].as_str().unwrap().ends_with(ends), "{call}: {ask}");
    }
}

/// A conversation in a call ends when it was quiet, and not while its own voice still says an answer.
#[test]
fn a_call_is_not_quiet_while_the_voice_speaks() {
    let bed = bed("speaks", r#"<bind feature="live" model="talks-itself"/>"#);
    let _entered = bed.ctx.enter();
    let quiet = Duration::from_millis(400);
    let who = InCall {
        call: "SPEAKS",
        name: "Pip",
        speaker: "Ann",
        quiet,
        ..InCall::default()
    };
    let ready = prepare_call(bed.ctx.factory(), &who)
        .map_err(|error| error.message)
        .unwrap();
    let page = Page::of(&bed, ready);
    page.say([In::Told {
        text: "result done\nForty orders are open.".to_string(),
        over: true,
    }]);
    let reply = page.until("reply")["reply"].clone();
    page.until("written");
    let began = Instant::now();
    while began.elapsed() < quiet * 3 {
        page.say(heard(0.08, false));
        std::thread::sleep(Duration::from_millis(40));
        assert!(!page.thread.is_finished(), "its answer was cut off");
    }
    page.say([In::Message(json!({"type": "heard", "reply": reply}))]);
    let ended = Instant::now();
    assert_eq!(page.thread.join().unwrap()["reason"], "quiet");
    assert!(ended.elapsed() >= quiet, "it goes on listening after its answer");
}

/// The run of another user is not followed, and what the model asks for with nobody speaking is not done.
#[test]
fn only_its_users_runs_and_requests_count() {
    let bed = bed("own", ALL);
    let _entered = bed.ctx.enter();
    let mut row = bed.facade.make_value(run::RUN).unwrap();
    for (field, text) in [
        ("agentRunId", "OTHERS"),
        ("conversationId", "OTHERS"),
        ("userId", "someone"),
        ("statusId", "AgrCompleted"),
    ] {
        row.set(field, Value::string(text));
    }
    row.create(&bed.facade).unwrap();
    let page = Page::open(&bed, &json!({}));
    page.say(heard(0.8, true).into_iter().chain(heard(1.6, false)));
    page.until("ask");
    page.say([In::Message(json!({"type": "asked", "call": 1, "runId": "OTHERS"}))]);
    page.say(heard(0.4, false));
    drop(page.input);
    page.thread.join().unwrap();
    assert!(super::super::spoken::shown(&bed.facade, "OTHERS").is_empty());

    let mut ear = Ear::default();
    let Some(In::Sound(quiet)) = heard(0.1, false).pop() else {
        panic!()
    };
    let Some(In::Sound(voice)) = heard(0.1, true).pop() else {
        panic!()
    };
    (0..50).for_each(|_| ear.hear(&quiet));
    assert!(!ear.asks());
    assert_eq!(ear.sound.len(), 4 * BLOCK, "only what is just before a voice is kept");
    (0..6).for_each(|_| ear.hear(&voice));
    assert_eq!(ear.take().map(|sound| sound.len()), Some(10 * BLOCK));
    assert!(ear.asks() && !ear.asks(), "one request for one thing said");
    assert_eq!(ear.take(), None);
}

#[test]
fn who_may_begin() {
    let refused = |binds: &str, start: Json| {
        let bed = bed("may", binds);
        let _entered = bed.ctx.enter();
        begin(&bed, &start).err().map(|error| (error.status, error.code))
    };
    let only =
        |speaks: &str| format!(r#"<bind feature="live" model="talks"/><bind feature="speak" model="{speaks}"/>"#);
    assert_eq!(refused(&only("speaks"), json!({})), None);
    assert_eq!(refused("", json!({})), Some((501, "not_available")));
    assert_eq!(
        refused(&format!(r#"{ALL}<assist live-limit="0"/>"#), json!({})),
        Some((501, "not_available"))
    );
    // what is private is not spoken by a model elsewhere
    assert_eq!(refused(&only("speaks-away"), json!({})), None);
    assert_eq!(
        refused(&only("speaks-away"), json!({"private": true})),
        Some((409, "private"))
    );
    assert_eq!(
        refused(ALL, json!({"conversationId": "NONE"})),
        Some((404, "not_found"))
    );

    // nor once it is made private while they talk
    let bed = bed("made", &only("speaks-away"));
    let _entered = bed.ctx.enter();
    let page = Page::open(&bed, &json!({}));
    page.say(heard(0.8, true).into_iter().chain(heard(1.6, false)));
    page.until("ask");
    fake::script("live-made", vec![fake::Reply::text("Forty orders are open.")]);
    let request = StartRequest {
        user_id: bed.user.clone(),
        text: "How many?".to_string(),
        private: Some(crate::private::Start { told: None }),
        ..StartRequest::default()
    };
    let run = start_run(bed.ctx.factory(), &request).unwrap();
    page.say([In::Message(json!({"type": "asked", "call": 1, "runId": run.run_id}))]);
    page.until("reply");
    let mut end = None;
    for _ in 0..200 {
        if page.thread.is_finished() {
            end = Some(page.thread.join().unwrap());
            break;
        }
        let _ = page.input.send(In::Sound(vec![0.0; BLOCK / 2]));
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(end.expect("it ended")["reason"], "private");

    // one a person, the newest, and a limit for all
    let first = Place::take("place.a", 1).unwrap();
    assert!(Place::take("place.b", 1).is_none());
    let second = Place::take("place.a", 1).unwrap();
    assert!(first.over.load(Ordering::SeqCst) && !second.over.load(Ordering::SeqCst));
    drop(first);
    assert!(
        Place::take("place.b", 1).is_none(),
        "the one that took over still talks"
    );
    drop(second);
    assert!(Place::take("place.b", 1).is_some());
}

#[test]
fn a_model_that_sees_is_told_so() {
    let framework = moqui_core::context::framework_dir();
    let who = InCall {
        name: "Pip",
        speaker: "Ann",
        ..InCall::default()
    };
    let [asks, watches] = [false, true].map(|watches| call_instructions(&framework, &who, watches));
    assert!(!asks.contains('{') && !watches.contains('{'), "{asks}{watches}");
    assert!(
        asks.contains("or a shared screen, for") && !asks.contains("picture"),
        "{asks}"
    );
    assert!(
        !watches.contains("or a shared screen, for") && watches.contains("latest picture"),
        "{watches}"
    );
    let [blind, sees] = [false, true].map(|sees| instructions(&framework, "Pip", sees));
    assert!(
        blind.starts_with("You are Pip,") && !blind.contains(['{', '}']),
        "{blind}"
    );
    assert!(!blind.contains("camera") && !blind.contains("\n\n\n"), "{blind}");
    assert!(
        sees.contains("their camera or their screen") && !sees.contains(['{', '}']),
        "{sees}"
    );
}

#[test]
fn a_reply_is_said_a_sentence_at_a_time_and_starts_at_a_comma() {
    let long = "There are forty open orders, and";
    assert_eq!(piece_end(long, true), Some(28));
    assert_eq!(piece_end(long, false), None);
    assert_eq!(piece_end("Yes, there", true), None, "too short to say alone");
    assert_eq!(piece_end("Done. And", false), Some(5));
    let text = format!("{} {}", "A sentence of it. ".repeat(80), "x".repeat(300));
    let short = shortened(&text);
    assert!(
        short.ends_with("of it. The rest is on the screen.") && short.chars().count() < RESULT_CHARS + 40,
        "{short}"
    );
}

#[test]
fn one_stall_is_made_up_for_and_a_model_too_slow_is_not() {
    let over = |waits: &[f64]| {
        let mut lag = Lag::default();
        waits.iter().any(|seconds| lag.is_over(*seconds))
    };
    assert!(!over(&[0.1, 15.0, 4.0, 1.0, 15.0, 3.0]));
    assert!(over(&[0.1, 13.0, 14.0]));
    assert!(over(&[31.0]));
}

#[test]
fn a_stop_with_a_question_in_it_is_a_new_request() {
    assert_eq!(kind_of("cancel", "Stop please, never mind that"), "cancel");
    assert_eq!(
        kind_of("cancel", "Stop please, how many legs does a spider have?"),
        "interrupt"
    );
    assert_eq!(kind_of("interrupt", "No, the red ones"), "interrupt");
    // the other way round: a correction that only stops
    assert_eq!(kind_of("interrupt", "Stop the story."), "cancel");
    assert_eq!(kind_of("interrupt", "Stop, please."), "cancel");
    assert_eq!(kind_of("interrupt", "Stop, show me the invoices"), "interrupt");
    assert_eq!(kind_of("interrupt", "Stop and show the invoices"), "interrupt");
    assert_eq!(kind_of("anything", "Forty"), "task");
}

#[test]
fn the_voice_is_told_how_a_run_goes() {
    let mut answer = Answer::default();
    let piece = |message: &str, offset: usize, text: &str| json!({"messageId": message, "part": 0, "offset": offset, "text": text});
    // a step's words before its tool are not the answer
    answer.hear("text.delta", &piece("1", 0, "Let me look."));
    answer.hear("tool.call", &json!({"name": "screen"}));
    let (told, over) = answer.hear("approval.requested", &json!({}));
    assert!(told.unwrap().starts_with("progress\n") && !over);
    // live pieces, then the stored one that has them all
    answer.hear("text.delta", &piece("2", 0, "It is "));
    answer.hear("text.chunk", &piece("2", 0, "It is **done**."));
    // another was asked for while it worked
    answer.hear("text.chunk", &piece("3", 0, "So is that."));
    let done = |answer: &mut Answer, state: RunState| answer.hear("run.done", &json!({"state": state.wire()}));
    assert_eq!(
        done(&mut answer, RunState::Completed),
        (Some("result done\nIt is done. So is that.".to_string()), true)
    );
    assert!(done(&mut answer, RunState::Failed)
        .0
        .unwrap()
        .starts_with("result failed\n"));
    assert!(done(&mut answer, RunState::Canceled)
        .0
        .unwrap()
        .starts_with("result stopped\n"));
}
