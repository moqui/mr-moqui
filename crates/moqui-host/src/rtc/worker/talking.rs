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

//! The live voice of Assist in a call (docs/ai/Assist.md, "Talking in a call"), with `hear` `live`: the worker holds a live
//! conversation ([`moqui_llm::assist::live`]) with one person of the call at a time, whom the server names.
//!
//! - `live.open {leg, name, speaker, text, n}` begins one with the person of `leg`, who said their assistant's name. The bridge
//!   then sends the sound of that leg alone, what they said just before it first ([`super::super::leads`]). One with another
//!   leg ends then; with the same leg it goes on.
//! - The model's words are says like any other ([`super::speaking`]), captioned as they play, and the model is told when it has
//!   been heard. It stops when it hears its person, not the others.
//! - What it asks for goes out as `live.ask {leg, kind, text}`, and what comes of it back as `live.told {leg, text, say,
//!   over}`: for the voice, or said as it is when no conversation with that leg is open.
//! - One that cannot begin (no place, no model, no quota) is no loss: `text` is asked for as it was heard.
//! - `live.began` and `live.ended {leg, n, reason}` tell the bridge and everyone in the call whom it listens to.

use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

use moqui_core::context::{conf_env, ExecutionContextFactory};
use moqui_core::llm_hooks::SpeechError;
use moqui_llm::assist::live::{self, In, InCall, Out as Said, Page};
use serde_json::{json, Map, Value as Json};

use super::speaking::Say;
use super::{Leg, Out};

/// `calls/assist@follow-seconds` when it does not read.
const FOLLOW_SECONDS: u64 = 20;
/// What the name alone is answered when no conversation can be held.
const NAME_REPLY: &str = "Yes?";

/// Whom a conversation is with.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Who {
    pub leg: String,
    /// What they call their assistant.
    pub name: String,
    /// What the call calls them.
    pub speaker: String,
}

/// What holds a conversation.
pub(crate) trait Talker: Send + Sync {
    /// Makes ready for the first one.
    fn warm(&self) {}
    /// One conversation, to its end: the `end` message.
    fn talk(&self, who: &Who, input: &Receiver<In>, out: &Arc<Page>) -> Json;
}

/// The server's: the model bound to `live` on this node, counted against the leg's principal.
pub(crate) struct NodeTalker {
    pub factory: Arc<ExecutionContextFactory>,
    pub leg: Leg,
    pub language: Option<String>,
    /// Held while the model is made ready: that takes the place of a conversation, and a model may have one alone.
    warming: std::sync::Mutex<()>,
}

impl NodeTalker {
    pub(crate) fn new(factory: Arc<ExecutionContextFactory>, leg: Leg, language: Option<String>) -> Self {
        NodeTalker {
            factory,
            leg,
            language,
            warming: std::sync::Mutex::default(),
        }
    }

    fn ready(&self, who: &Who) -> Result<live::Ready, SpeechError> {
        let quiet = conf_env::setting_or_property("calls/assist@follow-seconds");
        let who = InCall {
            call: &self.leg.call,
            user_id: self.leg.user.as_deref(),
            name: &who.name,
            speaker: &who.speaker,
            language: self.language.as_deref(),
            watches: super::super::watch::is_on(&self.leg.room),
            quiet: Duration::from_secs(quiet.trim().parse().unwrap_or(FOLLOW_SECONDS).max(1)),
        };
        live::prepare_call(&self.factory, &who).map_err(|error| SpeechError::new("notConfigured", error.message))
    }

    /// Runs `work` in a context of its own, for the call's owner.
    fn within<T>(&self, work: impl FnOnce() -> T) -> T {
        let context = self.factory.new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        moqui_core::edge::owner::with(self.leg.owner.clone(), work)
    }

    /// Whether one could be held now.
    ///
    /// # Errors
    ///
    /// `notConfigured`, with why not.
    pub(crate) fn check(&self) -> Result<(), SpeechError> {
        self.within(|| self.ready(&Who::default()).map(|_| ()))
    }
}

impl Talker for NodeTalker {
    fn warm(&self) {
        let _warming = moqui_lib::sync::lock(&self.warming);
        self.within(|| {
            if let Ok(ready) = self.ready(&Who::default()) {
                ready.warm();
            }
        });
    }

    fn talk(&self, who: &Who, input: &Receiver<In>, out: &Arc<Page>) -> Json {
        // one called for as the model still loads begins once that is done
        drop(moqui_lib::sync::lock(&self.warming));
        self.within(|| match self.ready(who) {
            Ok(ready) => live::talk(&self.factory, ready, input, out),
            Err(error) => json!({"type": "end", "reason": error.code, "text": error.message}),
        })
    }
}

/// The conversation that is open.
struct Window {
    who: Who,
    /// The bridge's number of the last `live.open` for it.
    n: u64,
    /// What was heard with the name, asked for when it does not begin.
    text: String,
    began: bool,
    input: Sender<In>,
    output: Receiver<Said>,
    /// The pieces said, for their ids.
    pieces: u64,
    /// A reply all given to the speaker, whose hearing the model is told of.
    given: Option<u64>,
}

/// The session's live voice, on the session's thread.
pub(super) struct Talking {
    talker: Arc<dyn Talker>,
    out: Arc<Out>,
    says: Sender<Say>,
    window: Option<Window>,
    /// The last `live.open` began a conversation, so the sound before it is wanted.
    fresh: bool,
    said: u64,
}

impl Talking {
    pub(super) fn new(talker: Arc<dyn Talker>, out: Arc<Out>, says: Sender<Say>) -> Talking {
        let warm = Arc::clone(&talker);
        beside("moqui-rtc-agent-warm", move || warm.warm());
        Talking {
            talker,
            out,
            says,
            window: None,
            fresh: false,
            said: 0,
        }
    }

    /// The bridge's sound: false when no conversation is open, which it is not for then. `lead` is what was said before one.
    pub(super) fn hear(&self, pcm: &[i16], lead: bool) -> bool {
        let Some(window) = &self.window else {
            return lead;
        };
        if !lead || self.fresh {
            let sound = pcm.iter().map(|sample| f32::from(*sample) / 32_768.0).collect();
            let _ = window.input.send(In::Sound(sound));
        }
        true
    }

    /// A picture's file of what the call shows, for the conversation that is open.
    pub(super) fn see(&self, picture: &[u8]) {
        if let Some(window) = &self.window {
            let _ = window.input.send(In::Picture(picture.to_vec()));
        }
    }

    /// A `live.open` message.
    pub(super) fn open(&mut self, message: &Map<String, Json>, heard_ms: u64) {
        // one that ended just now is not gone on with
        self.turn(heard_ms);
        let text = |name: &str| message.get(name).and_then(Json::as_str).unwrap_or_default().to_string();
        let n = message.get("n").and_then(Json::as_u64).unwrap_or(0);
        let who = Who {
            leg: text("leg"),
            name: text("name"),
            speaker: text("speaker"),
        };
        if let Some(window) = self.window.as_mut().filter(|window| window.who.leg == who.leg) {
            window.n = n;
            self.fresh = false;
            return;
        }
        self.end("switched");
        let (input, hears) = channel();
        let (says, output) = channel();
        let talker = Arc::clone(&self.talker);
        let with = who.clone();
        beside("moqui-rtc-agent-talk", move || {
            let ends = says.clone();
            let says = std::sync::Mutex::new(says);
            let page: Arc<Page> = Arc::new(move |out| moqui_lib::sync::lock(&says).send(out).is_ok());
            let end = talker.talk(&with, &hears, &page);
            let _ = ends.send(Said::Message(end));
        });
        self.fresh = true;
        self.window = Some(Window {
            who,
            n,
            text: text("text"),
            began: false,
            input,
            output,
            pieces: 0,
            given: None,
        });
    }

    /// A `live.told` message.
    pub(super) fn told(&mut self, message: &Map<String, Json>) {
        let text = |name: &str| message.get(name).and_then(Json::as_str).unwrap_or_default().to_string();
        let leg = text("leg");
        if let Some(window) = self.window.as_ref().filter(|window| window.who.leg == leg) {
            let over = message.get("over").and_then(Json::as_bool).unwrap_or(false);
            let told = In::Told {
                text: text("text"),
                over,
            };
            if window.input.send(told).is_ok() {
                return;
            }
        }
        self.say("told", &text("say"));
    }

    /// Says `text` in its turn, with a caption.
    fn say(&mut self, kind: &str, text: &str) {
        if text.trim().is_empty() {
            return;
        }
        self.said += 1;
        let say = Say::own(json!(format!("live-{kind}-{}", self.said)), text, self.out.queued());
        if self.says.send(say).is_err() {
            self.out.done();
        }
    }

    /// What the conversation gave since, at `heard_ms` on the heard clock.
    pub(super) fn turn(&mut self, heard_ms: u64) {
        while let Some(window) = &mut self.window {
            let Ok(said) = window.output.try_recv() else {
                if window.given.is_some() && !self.out.talking() {
                    let heard = json!({"type": "heard", "reply": window.given.take()});
                    let _ = window.input.send(In::Message(heard));
                }
                return;
            };
            match said {
                Said::Piece { text, .. } => {
                    window.pieces += 1;
                    let id = format!("{}-{}", window.n, window.pieces);
                    self.say(&id, &text);
                }
                Said::PieceEnd(reply) => window.given = Some(reply),
                Said::Speech { .. } => {}
                Said::Message(message) => self.message(&message, heard_ms),
            }
        }
    }

    fn message(&mut self, message: &Json, heard_ms: u64) {
        let Some(window) = &mut self.window else { return };
        match message["type"].as_str().unwrap_or_default() {
            "ready" => {
                window.began = true;
                self.out.event(&json!({"type": "live.began", "leg": window.who.leg}));
            }
            "stop" => {
                window.given = None;
                if self.out.talking() {
                    self.out.interrupt(Some(heard_ms));
                }
            }
            "ask" => {
                self.out.event(&json!({"type": "live.ask", "leg": window.who.leg,
                    "kind": message["kind"], "text": message["text"]}));
            }
            "end" => {
                let reason = message["reason"].as_str().unwrap_or("failed").to_string();
                let fallback = (!window.began).then(|| (window.who.leg.clone(), std::mem::take(&mut window.text)));
                self.end(&reason);
                if let Some((leg, text)) = fallback {
                    tracing::warn!(
                        "Assist does not talk with leg {leg} ({reason}: {}), so it answers what was asked by name",
                        message["text"].as_str().unwrap_or_default()
                    );
                    if text.is_empty() {
                        self.say("name", NAME_REPLY);
                    } else {
                        self.out
                            .event(&json!({"type": "live.ask", "leg": leg, "kind": "task", "text": text}));
                    }
                }
            }
            _ => {}
        }
    }

    /// The conversation is over: its thread ends as nothing takes its words any more.
    fn end(&mut self, reason: &str) {
        if let Some(window) = self.window.take() {
            self.out
                .event(&json!({"type": "live.ended", "leg": window.who.leg, "n": window.n, "reason": reason}));
        }
    }
}

/// A thread of the session's; one that does not start is logged.
fn beside(name: &str, work: impl FnOnce() + Send + 'static) {
    let spawned = std::thread::Builder::new()
        .name(name.to_string())
        .spawn(moqui_core::context::framework_thread(work));
    if let Err(error) = spawned {
        tracing::error!("the thread {name} did not start: {error}");
    }
}

#[cfg(test)]
#[path = "talking_tests.rs"]
mod tests;
