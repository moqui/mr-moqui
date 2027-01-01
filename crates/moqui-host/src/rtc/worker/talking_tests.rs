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

//! The live voice in a call on a scripted talker: whose sound it hears, what it says and when it was heard, what it asks for
//! and is told, and what is done when it cannot begin. The conversation itself is `moqui-llm`'s `assist::live`; one test here
//! holds one on the fake engine.

use std::sync::Mutex;
use std::time::Instant;

use moqui_core::context::ExecutionContextFactory;
use moqui_core::edge::owner::Owner;
use moqui_lib::sync::lock;

use super::super::tests::{event, fake_target, is, kinds, limits, send_frames, start_session, take_until, Got};
use super::super::*;
use super::*;

const WAIT: Duration = Duration::from_secs(5);

/// A talker that does what the test sends it, and keeps what it heard.
struct Scripted {
    refuses: bool,
    /// What each conversation gives next, by the test.
    says: Mutex<Option<Receiver<Said>>>,
    heard: Arc<Mutex<Vec<(String, In)>>>,
}

impl Talker for Scripted {
    fn talk(&self, who: &Who, input: &Receiver<In>, out: &Arc<Page>) -> Json {
        let end = |reason: &str| json!({"type": "end", "reason": reason, "text": ""});
        if self.refuses {
            return end("busy");
        }
        let says = lock(&self.says).take().expect("one conversation");
        out(Said::Message(json!({"type": "ready"})));
        loop {
            match input.recv_timeout(Duration::from_millis(2)) {
                Ok(input) => lock(&self.heard).push((who.leg.clone(), input)),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return end("left"),
                Err(_) => {}
            }
            for said in says.try_iter() {
                if said == Said::Message(json!({"type": "end", "reason": "quiet"})) {
                    return end("quiet");
                }
                out(said);
            }
        }
    }
}

type Heard = Arc<Mutex<Vec<(String, In)>>>;

fn live(refuses: bool) -> (ChannelTransport, Sender<Said>, Heard) {
    let (says, given) = channel();
    let heard = Heard::default();
    let talker = Scripted {
        refuses,
        says: Mutex::new(Some(given)),
        heard: Arc::clone(&heard),
    };
    let voices = speech::Bound::new(None, fake_target("fake:tts", json!({}))).with_talker(Arc::new(talker));
    let mut bridge = spawn(Map::new(), Box::new(move |_| Ok(Arc::new(voices))), limits()).expect("started");
    start_session(&mut bridge, json!({"hear": "live"}));
    let ready = take_until(&mut bridge, WAIT, is("session.ready"));
    assert_eq!(event(&ready, "session.ready")["hear"], "live");
    (bridge, says, heard)
}

fn send(bridge: &mut ChannelTransport, message: &Json) {
    bridge.send(Msg::Text(message.to_string())).expect("sent");
}

fn open(bridge: &mut ChannelTransport, leg: &str, n: u64, text: &str) {
    send(
        bridge,
        &json!({"type": "live.open", "leg": leg, "n": n, "name": "Pip", "speaker": "Ann", "text": text}),
    );
}

/// The bridge's frames of quiet until `done`, as it sends one every 20 ms.
fn quiet_until(bridge: &mut ChannelTransport, done: impl Fn(&Got) -> bool) -> Vec<Got> {
    let mut all = Vec::new();
    let began = Instant::now();
    while began.elapsed() < WAIT {
        send_frames(bridge, 1, false);
        all.extend(take_until(bridge, Duration::from_millis(20), &done));
        if all.last().is_some_and(&done) {
            return all;
        }
    }
    panic!("it did not come: {all:?}");
}

fn told(heard: &Heard, matches: impl Fn(&In) -> bool) -> bool {
    lock(heard).iter().any(|(_, input)| matches(input))
}

/// The bridge's frames of quiet until the talker was given what `matches`.
fn quiet_until_told(bridge: &mut ChannelTransport, heard: &Heard, matches: impl Fn(&In) -> bool) {
    let began = Instant::now();
    while !told(heard, &matches) {
        assert!(began.elapsed() < WAIT, "the talker was not told");
        send_frames(bridge, 1, false);
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_conversation_hears_its_person_says_its_words_and_asks() {
    let (mut bridge, says, heard) = live(false);
    // before it nothing is heard
    send_frames(&mut bridge, 5, false);
    open(&mut bridge, "L1", 1, "what is open?");
    let mut lead = pcm_message(&[16_384; 640]);
    lead[0] = LEAD_BYTE;
    bridge.send(Msg::Binary(lead)).expect("sent");
    let got = quiet_until(&mut bridge, is("live.began"));
    assert_eq!(event(&got, "live.began")["leg"], "L1");
    quiet_until_told(&mut bridge, &heard, |input| matches!(input, In::Sound(_)));
    match &lock(&heard)[0] {
        (leg, In::Sound(sound)) => assert_eq!((leg.as_str(), sound.len(), sound[0]), ("L1", 640, 0.5)),
        other => panic!("not what was said before it: {other:?}"),
    }

    // a picture of the call goes to it as it is, and is no sound
    let picture = vec![0xff, 0xd8, 0xff, 9];
    bridge
        .send(Msg::Binary([&[PICTURE_BYTE][..], &picture].concat()))
        .expect("sent");
    quiet_until_told(
        &mut bridge,
        &heard,
        |input| matches!(input, In::Picture(file) if *file == picture),
    );

    // its words are said with their caption, and it is told when they were heard
    for text in ["Let me look.", "One moment."] {
        let text = text.to_string();
        says.send(Said::Piece { reply: 4, text }).unwrap();
    }
    says.send(Said::PieceEnd(4)).unwrap();
    let is_done = |got: &Got| matches!(got, Got::Event(event) if event["type"] == "say.done");
    let mut got = quiet_until(&mut bridge, is_done);
    assert_eq!(event(&got, "say.first_audio")["text"], "Let me look.");
    let hears = |input: &In| matches!(input, In::Message(message) if *message == json!({"type": "heard", "reply": 4}));
    assert!(!told(&heard, hears), "it still plays");
    got = quiet_until(&mut bridge, is_done);
    assert_eq!(event(&got, "say.first_audio")["text"], "One moment.");
    quiet_until_told(&mut bridge, &heard, hears);

    // a request goes out with whose it is, and what comes of it back in
    says.send(Said::Message(
        json!({"type": "ask", "call": 1, "kind": "task", "text": "open orders", "with": null}),
    ))
    .unwrap();
    let got = quiet_until(&mut bridge, is("live.ask"));
    assert_eq!(
        event(&got, "live.ask"),
        &json!({"type": "live.ask", "leg": "L1", "kind": "task", "text": "open orders"})
    );
    send(
        &mut bridge,
        &json!({"type": "live.told", "leg": "L1", "text": "result done\nForty.", "say": "Forty.", "over": true}),
    );
    quiet_until_told(
        &mut bridge,
        &heard,
        |input| matches!(input, In::Told { text, over: true } if text == "result done\nForty."),
    );

    // it stops when it hears its person
    let text = "This is a long sentence that is cut before it was all heard by anyone in the call.".to_string();
    says.send(Said::Piece { reply: 5, text }).unwrap();
    quiet_until(&mut bridge, is("say.first_audio"));
    says.send(Said::Message(json!({"type": "stop", "reply": 5}))).unwrap();
    let got = quiet_until(&mut bridge, is("barge"));
    assert!(kinds(&got).contains(&"clear"), "{got:?}");

    // the name again goes on with it, and its end names the last opening
    open(&mut bridge, "L1", 2, "");
    says.send(Said::Message(json!({"type": "end", "reason": "quiet"})))
        .unwrap();
    let got = quiet_until(&mut bridge, is("live.ended"));
    assert_eq!(
        event(&got, "live.ended"),
        &json!({"type": "live.ended", "leg": "L1", "n": 2, "reason": "quiet"})
    );
    assert!(!kinds(&got).contains(&"live.began"), "one conversation: {got:?}");
    // an answer that comes after it is said as it is
    send(
        &mut bridge,
        &json!({"type": "live.told", "leg": "L1", "text": "result done\nTwo more.", "say": "Two more.", "over": true}),
    );
    let got = quiet_until(&mut bridge, is("say.first_audio"));
    assert_eq!(event(&got, "say.first_audio")["text"], "Two more.");
}

#[test]
fn what_was_asked_by_name_is_answered_with_no_conversation() {
    let (mut bridge, _says, _) = live(true);
    open(&mut bridge, "L1", 1, "what is open?");
    let got = quiet_until(&mut bridge, is("live.ask"));
    assert_eq!(
        event(&got, "live.ask"),
        &json!({"type": "live.ask", "leg": "L1", "kind": "task", "text": "what is open?"})
    );
    assert_eq!(event(&got, "live.ended")["reason"], "busy");
    // the name alone, whose next words the server takes for the request
    open(&mut bridge, "L1", 2, "");
    let got = quiet_until(&mut bridge, is("say.first_audio"));
    assert_eq!(event(&got, "say.first_audio")["text"], "Yes?");
}

#[test]
fn another_person_s_conversation_takes_the_place_of_the_one_before() {
    let (mut bridge, _says, _) = live(false);
    open(&mut bridge, "L1", 1, "");
    quiet_until(&mut bridge, is("live.began"));
    open(&mut bridge, "L2", 2, "");
    let got = quiet_until(&mut bridge, is("live.ended"));
    assert_eq!(
        event(&got, "live.ended"),
        &json!({"type": "live.ended", "leg": "L1", "n": 1, "reason": "switched"})
    );
}

/// The whole of it on the fake engine: a voice in the leg's sound is a request, its answer is said, and it ends when quiet.
#[test]
fn the_node_s_talker_holds_one_on_the_live_model() {
    let conf = r#"<moqui-conf><calls><assist follow-seconds="1"/></calls><llm-facade>
        <endpoint id="here" protocol="local" local="true"/>
        <model id="talks" endpoint="here" name="fake:live"/>
        <bind feature="live" model="talks"/></llm-facade></moqui-conf>"#;
    let context = ExecutionContextFactory::test_context_in(
        conf,
        moqui_core::service::ServicePools::idle(),
        moqui_core::context::framework_dir(),
    );
    context.factory().set_entity(moqui_core::testing::open());
    let talker = NodeTalker {
        factory: Arc::clone(context.factory()),
        leg: Leg {
            room: String::new(),
            call: "TALKS".to_string(),
            user: None,
            owner: Owner::Own,
        },
        language: None,
        warming: std::sync::Mutex::default(),
    };
    talker.check().expect("a live model is bound");
    let voices = speech::Bound::new(None, fake_target("fake:tts", json!({}))).with_talker(Arc::new(talker));
    let mut bridge = spawn(Map::new(), Box::new(move |_| Ok(Arc::new(voices))), limits()).expect("started");
    start_session(&mut bridge, json!({"hear": "live"}));
    take_until(&mut bridge, WAIT, is("session.ready"));
    open(&mut bridge, "L1", 1, "");
    // it begins with what was said before it
    send_frames(&mut bridge, 40, true);
    let got = quiet_until(&mut bridge, is("live.ask"));
    let ask = event(&got, "live.ask");
    assert_eq!((&ask["leg"], &ask["kind"]), (&json!("L1"), &json!("task")));
    send(
        &mut bridge,
        &json!({"type": "live.told", "leg": "L1", "text": "result done\nForty orders are open.", "say": "", "over": true}),
    );
    let got = quiet_until(&mut bridge, is("say.first_audio"));
    assert_eq!(event(&got, "say.first_audio")["text"], "Forty orders are open.");
    let got = quiet_until(&mut bridge, is("live.ended"));
    assert_eq!(event(&got, "live.ended")["reason"], "quiet");
}
