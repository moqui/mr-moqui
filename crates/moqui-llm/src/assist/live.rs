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

//! Talking with Assist in the drawer (docs/ai/Assist.md, "Talking"): a live model ([`crate::local::live`]) hears the
//! user all the time and speaks for the assistant, and hands what they ask for to the agent. The socket that carries it is
//! `moqui-host`'s `llm/live.rs` (`GET /assist/live`); what is said on it is here.
//!
//! - **The model** is the one bound to `live`, on the built-in engine. It speaks itself where it has a voice; else its words are
//!   said by the model bound to `speak`, a sentence at a time. One that sees is given the pictures the page sends of its user's
//!   camera or screen, about one a second, which are kept nowhere. And what its user said besides requests is captioned by the one bound to `transcribe-live` or
//!   `transcribe`, when there is one.
//! - **It does no work itself.** Its one tool ([`TOOL`], the name it was trained with) makes an `ask`, which the page sends
//!   as a turn of the drawer, marked heard. So the approvals, the modes, the quotas and what the agent may see are the
//!   drawer's, and nothing said aloud approves anything. A call with no voice since the last one is refused here: a model
//!   that small now and then asks for something nobody said, and what it reads in a picture is no request.
//! - **The answer**: the page names the run it started, which is followed here once it is its user's, and the voice is told
//!   how it went, shortened.
//! - **Bounds**: one conversation a person (a new one ends the one before), `llm-facade/assist@live-limit` on a node, an end
//!   after `live-quiet-minutes` without a voice, and the model's own length.
//!
//! **In a call** ([`prepare_call`]; docs/ai/Assist.md, "Talking in a call") the same conversation is held with one person of
//! the call at a time by the built-in speech worker (`moqui-host`'s `rtc/worker/talking.rs`), which says the pieces itself
//! ([`Out::Piece`]) and starts the requests through `hear#CallAssist` ([`crate::call_live`]). Nothing of it is kept here: the
//! call's captions have what is said.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use moqui_core::context::ExecutionContextFactory;
use moqui_core::entity::EntityFacade;
use moqui_lib::error::Error;
use moqui_lib::sync::lock;
use serde_json::{json, Value as Json};

use super::spoken::{By, Line};
use super::{Caller, DrawerError, Params};
use crate::local::live::{LiveEvent, LiveNote, LiveOptions, LiveRole, LiveSession, LiveTraits};
use crate::local::{Call, LocalError};
use crate::registry::{Registry, Target};
use crate::run::{self, now_millis, quietly, RunState};

/// The feature a live model is bound to.
pub const FEATURE: &str = "live";
/// The model's one tool, by the name and with the kinds it was trained with.
const TOOL: &str = "delegate";
/// The instructions, in the framework's `prompt/`.
const INSTRUCTIONS: &str = "live-voice.md";
const CALL_INSTRUCTIONS: &str = "live-call.md";
/// What they say more to a model that sees.
const CALL_SEES: &str = "live-call-sees.md";
/// What they say more to a model that sees.
const SEES: &str = "live-sees.md";

/// Sound comes and is heard at this rate.
pub const HEAR_RATE: u32 = crate::local::STT_RATE;
/// The voice is sent as 16-bit mono at this rate.
pub const SPEAK_RATE: u32 = crate::local::TTS_RATE;

/// A block of sound, whose loudness says whether there may be a voice in it.
const BLOCK: usize = HEAR_RATE as usize * 80 / 1000;
/// The least loudness of a voice (-46 dBFS).
const VOICE_RMS: f32 = 0.005;
/// The blocks of a voice that ask for something, and those that are worth a caption.
const ASK_BLOCKS: usize = 2;
const CAPTION_BLOCKS: usize = 5;
/// The longest sound kept for a caption.
const CAPTION_SECONDS: usize = 30;
/// How long after a reply begins its user's words are captioned, unless a request came of them by then.
const CAPTION_AFTER: Duration = Duration::from_millis(1_600);
/// Sound that waits longer than this twice in a row is more than the model keeps up with. Once is a stall, as while another
/// model loads, which it makes up for; not one longer than [`STALLED`].
const BEHIND: f64 = 12.0;
const STALLED: f64 = 30.0;
/// What was said in a call before its conversation began is heard with it, at most this much.
const EARLY_SECONDS: usize = 30;
/// The longest that sound waits for the first picture of a conversation that watches. The question it was opened with was spoken
/// before it, and would else be answered with nothing seen.
const FIRST_PICTURE: Duration = Duration::from_millis(1_200);
/// How long a request at work in a call keeps its conversation open with nobody speaking.
const WORKING: Duration = Duration::from_secs(120);
/// The model loads within this.
const OPEN_WITHIN: Duration = Duration::from_secs(180);
/// One hearing, which may write a whole tool call.
const HEAR_WITHIN: Duration = Duration::from_secs(30);
/// The longest an answer the voice is told, in characters.
const RESULT_CHARS: usize = 1_200;
/// The most words of a request that only stops the running one.
const STOP_WORDS: usize = 6;
/// The longest request, in characters.
const ASK_CHARS: usize = 4_000;
/// A first piece of a reply may end at a comma once it is this long, so that the voice starts soon.
const FIRST_PIECE: usize = 24;
/// The runs of one conversation followed at once.
const MAX_FOLLOWED: usize = 8;

/// What comes from the page.
#[derive(Clone, Debug)]
pub enum In {
    /// 16 kHz mono sound.
    Sound(Vec<f32>),
    /// A picture's file: what its user shows from now on.
    Picture(Vec<u8>),
    /// A message: `heard`, `asked`, `refused`, `done` or `unseen`.
    Message(Json),
    /// What the voice is told of a request in a call, and whether that was the last of it.
    Told { text: String, over: bool },
}

/// What goes to the page.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    Message(Json),
    /// Speech of a reply: 16-bit little-endian mono at [`SPEAK_RATE`].
    Speech {
        reply: u64,
        pcm: Vec<u8>,
    },
    /// In a call: a piece of a reply to say.
    Piece {
        reply: u64,
        text: String,
    },
    /// In a call: all of a reply was given.
    PieceEnd(u64),
}

/// Takes what goes to the page; false once it is gone.
pub type Page = dyn Fn(Out) -> bool + Send + Sync;

/// How this user can talk here: a local model is bound to `live`, it speaks itself or one is bound to `speak`, and the conf
/// allows it.
pub(super) fn offered(registry: &Registry, limit: u32) -> Option<LiveTraits> {
    let traits = traits_of(&live_model(registry).filter(|_| limit > 0)?);
    (traits.speaks || bound(registry, crate::speak::FEATURE).is_some()).then_some(traits)
}

/// What the model has; nothing said of it is nothing it has.
pub(crate) fn traits_of(model: &Target) -> LiveTraits {
    crate::local::engine_for(&model.model)
        .ok()
        .and_then(|engine| engine.live(&model.model))
        .unwrap_or_default()
}

fn bound(registry: &Registry, feature: &str) -> Option<Target> {
    registry
        .bindings
        .contains_key(feature)
        .then(|| registry.resolve_feature(feature).ok())
        .flatten()
}

fn live_model(registry: &Registry) -> Option<Target> {
    bound(registry, FEATURE).filter(crate::local::is_local)
}

/// What says the model's words.
enum Voice {
    /// The model itself.
    Own,
    /// The one bound to `speak`.
    Speak(Box<Target>),
    /// The call's worker, given them in pieces.
    Call,
}

/// A conversation that may begin, checked for its user ([`prepare`]).
pub struct Ready {
    /// Whom its calls count against; none for a call of a paired node.
    user_id: Option<String>,
    /// Whose place it takes: its user's, or its call's.
    place: String,
    /// The client its calls are kept under.
    client: String,
    conversation_id: Option<String>,
    model: Target,
    voice: Voice,
    sees: bool,
    /// Whether pictures come from its beginning on, so that what was said before it is heard with the first of them.
    watches: bool,
    captions: bool,
    language: Option<String>,
    instructions: String,
    quiet: Duration,
    limit: u32,
}

/// Check that the current user may talk now, by what the page says first: `conversationId`, or `private` and
/// `privateTold` for one to come.
///
/// # Errors
///
/// The refusal, as a call of the drawer's.
pub fn prepare(start: &Json) -> Result<Ready, DrawerError> {
    let caller = Caller::current()?;
    let params = Params::of_json(start);
    let llm = crate::facade(&caller.factory);
    if !llm.enabled() {
        return Err(DrawerError::new(
            503,
            "disabled",
            "the agents are turned off on this server",
        ));
    }
    let registry = quietly(|| llm.registry(&caller.facade));
    let conf = &llm.conf().assist;
    let not_available = || {
        DrawerError::not_available(
            "live",
            "a model bound to the live feature, and to speak where it has no voice",
        )
    };
    if conf.live_limit == 0 {
        return Err(not_available());
    }
    let model = live_model(&registry).ok_or_else(not_available)?;
    let traits = traits_of(&model);
    let voice = if traits.speaks {
        Voice::Own
    } else {
        Voice::Speak(Box::new(
            bound(&registry, crate::speak::FEATURE).ok_or_else(not_available)?,
        ))
    };
    let conversation_id = params.text("conversationId");
    let privacy = super::private::beside(&caller, &params)?;
    if matches!((&privacy, &voice), (Some(privacy), Voice::Speak(speak)) if !privacy.may_go(speak)) {
        return Err(DrawerError::new(409, PRIVATE.0, PRIVATE.1));
    }
    let captions = crate::speech::bound_feature(crate::speech::LIVE_FEATURE, |feature| {
        registry.bindings.contains_key(feature)
    })
    .and_then(|feature| bound(&registry, feature))
    // what is said is heard on this server, whatever dictation is bound to
    .is_some_and(|target| crate::local::is_local(&target));
    if let Some(reason) = crate::speech::quota_exceeded(&caller.factory, &caller.user_id)
        .map_err(|error| DrawerError::new(500, "failed", error.message))?
    {
        return Err(DrawerError::new(429, "quota", reason));
    }
    super::extras::count_hit(FEATURE)?;
    let locale = moqui_core::l10n::locale();
    let language = locale.split(['_', '-']).next().unwrap_or_default().to_ascii_lowercase();
    Ok(Ready {
        instructions: instructions(
            caller.factory.framework_dir(),
            &crate::name::wake_name(&caller.user_id),
            traits.sees,
        ),
        place: caller.user_id.clone(),
        user_id: Some(caller.user_id),
        client: "assist:live".to_string(),
        conversation_id,
        model,
        voice,
        sees: traits.sees,
        watches: false,
        captions,
        language: Some(language).filter(|language| crate::speech::plain_language(language)),
        quiet: Duration::from_secs(u64::from(conf.live_quiet_minutes.max(1)) * 60),
        limit: conf.live_limit,
    })
}

impl Ready {
    pub fn user_id(&self) -> &str {
        self.user_id.as_deref().unwrap_or_default()
    }

    /// Whether it is held in a call.
    fn in_call(&self) -> bool {
        matches!(self.voice, Voice::Call)
    }

    fn open(&self, options: &LiveOptions) -> Result<Box<dyn LiveSession>, LocalError> {
        crate::local::engine_for(&self.model.model)
            .and_then(|engine| engine.open_live(&self.model.model, options, &Call::within(OPEN_WITHIN)))
    }

    /// Load the model, so that the first conversation of a call begins soon. Logged when it does not.
    pub fn warm(&self) {
        let silent = LiveOptions {
            silent: self.in_call(),
            ..LiveOptions::default()
        };
        if let Err(error) = self.open(&silent) {
            tracing::warn!(
                "the live model {} did not load: {}",
                self.model.model.id,
                error.message()
            );
        }
    }
}

/// Who a conversation in a call is held with.
#[derive(Clone, Debug, Default)]
pub struct InCall<'a> {
    pub call: &'a str,
    /// Whom its calls count against.
    pub user_id: Option<&'a str>,
    /// What the person calls their assistant, and what the call calls the person.
    pub name: &'a str,
    pub speaker: &'a str,
    pub language: Option<&'a str>,
    /// Whether it is given pictures of the call now ([`Ready::sees`] says whether the model can take them).
    pub watches: bool,
    /// It ends after this long with nothing said.
    pub quiet: Duration,
}

/// A conversation with one person of a call, by the models bound on this node. Their right to ask was checked by who opened
/// it, and is again for each request.
///
/// # Errors
///
/// `notAvailable` when no local model is bound to `live`, or `live-limit` is 0; `quota` when the quota is used up.
pub fn prepare_call(factory: &Arc<ExecutionContextFactory>, who: &InCall<'_>) -> Result<Ready, DrawerError> {
    let not_available = || DrawerError::not_available("live", "a model on this server bound to the live feature");
    let facade = factory.entity().ok_or_else(not_available)?;
    let llm = crate::facade(factory);
    let limit = llm.conf().assist.live_limit;
    if !llm.enabled() || limit == 0 {
        return Err(not_available());
    }
    let model = live_model(&quietly(|| llm.registry(&facade))).ok_or_else(not_available)?;
    let sees = traits_of(&model).sees;
    if let Some(user_id) = who.user_id {
        if let Some(reason) = crate::speech::quota_exceeded(factory, user_id)
            .map_err(|error| DrawerError::new(500, "failed", error.message))?
        {
            return Err(DrawerError::new(429, "quota", reason));
        }
    }
    Ok(Ready {
        user_id: who.user_id.map(str::to_string),
        place: format!("call:{}", who.call),
        client: format!("call-agent:{}", who.call),
        conversation_id: None,
        model,
        // the call has its own voice, whose words are captioned as they are played
        voice: Voice::Call,
        // the pictures of a call that a host lets it watch (moqui-host rtc/watch.rs)
        sees,
        watches: sees && who.watches,
        captions: false,
        language: who.language.map(str::to_string),
        instructions: call_instructions(factory.framework_dir(), who, sees && who.watches),
        quiet: who.quiet,
        limit,
    })
}

/// Who talks on this node now: each user's conversation and the flag that ends it.
static TALKING: Mutex<Option<HashMap<String, Taken>>> = Mutex::new(None);

/// A conversation's number, and the flag that ends it.
type Taken = (u64, Arc<AtomicBool>);

/// A user's place among those who talk; dropping it gives it back.
struct Place {
    user_id: String,
    id: u64,
    /// Another conversation of the user's took over.
    over: Arc<AtomicBool>,
}

impl Place {
    /// None when `limit` others talk.
    fn take(user_id: &str, limit: u32) -> Option<Place> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let mut talking = lock(&TALKING);
        let talking = talking.get_or_insert_with(HashMap::new);
        let others = talking.keys().filter(|user| *user != user_id).count();
        if others >= limit as usize {
            return None;
        }
        let place = Place {
            user_id: user_id.to_string(),
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            over: Arc::new(AtomicBool::new(false)),
        };
        if let Some((_, before)) = talking.insert(user_id.to_string(), (place.id, Arc::clone(&place.over))) {
            before.store(true, Ordering::SeqCst);
        }
        Some(place)
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        if let Some(talking) = lock(&TALKING).as_mut() {
            if talking.get(&self.user_id).is_some_and(|(id, _)| *id == self.id) {
                talking.remove(&self.user_id);
            }
        }
    }
}

/// Hold the conversation until it ends, on a thread of its own: `input` is what comes from the page (its end is the
/// page's going), `out` what goes to it. Out: why it ended, as `{type: "end", reason, text}`.
pub fn talk(factory: &Arc<ExecutionContextFactory>, ready: Ready, input: &Receiver<In>, out: &Arc<Page>) -> Json {
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    let end = |reason: &str, text: &str| json!({"type": "end", "reason": reason, "text": text});
    let Some(facade) = factory.entity() else {
        return end("failed", "The database is not available");
    };
    let Some(place) = Place::take(&ready.place, ready.limit) else {
        return end(
            "busy",
            "Others are talking with Assist now, and this server has no room for more",
        );
    };
    out(Out::Message(json!({"type": "loading"})));
    let options = LiveOptions {
        instructions: ready.instructions.clone(),
        tools: vec![tool()],
        silent: !matches!(ready.voice, Voice::Own),
    };
    let gone = Arc::new(AtomicBool::new(false));
    let session = match ready.open(&options) {
        Ok(session) => session,
        // it holds as many as it can
        Err(LocalError::Invalid(why)) => return end("busy", &format!("Talking is not possible now: {why}")),
        Err(error) => {
            tracing::error!(
                "the live model {} did not open: {}",
                ready.model.model.id,
                error.message()
            );
            return end("failed", "The model that talks could not be loaded");
        }
    };
    // sound that came while it loaded is old, but in a call it is what the person asked
    let early: Vec<In> = input
        .try_iter()
        .filter(|input| ready.in_call() || !matches!(input, In::Sound(_)))
        .collect();
    out(Out::Message(json!({"type": "ready", "captions": ready.captions})));
    let (told, telling) = channel();
    let stopped = Arc::new(AtomicU64::new(0));
    let mut talk = Talk {
        voice: match &ready.voice {
            Voice::Speak(speak) => Some(speaker(factory, &ready, speak, out, &stopped, &gone)),
            Voice::Own | Voice::Call => None,
        },
        captioner: ready.captions.then(|| captioner(factory, &ready, told.clone())),
        factory,
        facade: &facade,
        conversation_id: ready.conversation_id.clone(),
        ready: &ready,
        session,
        out,
        told,
        gone: Arc::clone(&gone),
        stopped,
        notes: Vec::new(),
        saying: None,
        picture: None,
        reply: None,
        ear: Ear::default(),
        caption: None,
        calls: 0,
        waiting: HashSet::new(),
        active: Instant::now(),
        followed: HashSet::new(),
        lines: Vec::new(),
        said: None,
        said_reply: None,
        chars: 0,
        end: None,
    };
    let mut sound = Vec::new();
    for input in early {
        talk.take(input, &mut sound);
    }
    let over = sound.len().saturating_sub(EARLY_SECONDS * HEAR_RATE as usize);
    sound.drain(..over);
    let (code, text) = talk.run(sound, input, &telling, &place.over);
    gone.store(true, Ordering::SeqCst);
    talk.close();
    end(code, text)
}

/// The voice's instructions in the drawer, for an assistant called `name`, whose model may see.
pub(crate) fn instructions(framework: &std::path::Path, name: &str, sees: bool) -> String {
    with_sight(framework, INSTRUCTIONS, SEES, name, sees)
}

/// The voice's instructions in a call. One that watches looks at a shared screen itself, and any other asks the agent, which has
/// its own way to look ([`crate::call_look`]): told of both, it did both.
fn call_instructions(framework: &std::path::Path, who: &InCall<'_>, watches: bool) -> String {
    with_sight(framework, CALL_INSTRUCTIONS, CALL_SEES, who.name, watches)
        .replace("{screen}", if watches { "" } else { ", or a shared screen" })
        .replace("{speaker}", &crate::prompt::one_line(who.speaker, 60))
}

/// The prompt `file`, its `{sees}` the text of `more` for a model that sees.
fn with_sight(framework: &std::path::Path, file: &str, more: &str, name: &str, sees: bool) -> String {
    let more = if sees {
        format!("{}\n", prompt_of(framework, more, name).trim())
    } else {
        String::new()
    };
    prompt_of(framework, file, name).replace("{sees}\n", &more)
}

fn prompt_of(framework: &std::path::Path, file: &str, name: &str) -> String {
    let path = framework.join("prompt").join(file);
    let text = moqui_lib::vfs::read_to_string(&path).unwrap_or_else(|error| {
        tracing::error!(
            "the live voice's instructions at {} could not be read: {error}",
            path.display()
        );
        String::new()
    });
    crate::prompt::prompt_text(&text).replace("{name}", name)
}

pub(crate) fn tool() -> Json {
    json!({"type": "function", "function": {
        "name": TOOL,
        "description": "Hand the user's request to the assistant, which works in the user's applications, knows their data \
            and can look things up. kind is task for a request or a follow-up, interrupt to correct or replace the \
            request, cancel to stop the running task. text is the user's own words. A tool call does not require a spoken \
            acknowledgement; stay silent unless a reply is useful.",
        "parameters": {"type": "object", "additionalProperties": false, "required": ["text", "kind"], "properties": {
            "text": {"type": "string", "minLength": 1},
            "kind": {"type": "string", "enum": ["task", "interrupt", "cancel"]},
        }},
    }})
}

/// What the threads beside the conversation tell it.
#[derive(Debug)]
enum Told {
    /// To the model, as the tool's.
    Tool(String),
    /// What its user was heard to say, and when.
    Caption(String, i64),
}

/// The reply being written.
struct Reply {
    id: u64,
    text: String,
    /// What of it is not said yet.
    pending: String,
    at: i64,
    began: Instant,
}

/// Whether there is a voice, by loudness alone: it guards against requests out of nothing and cuts what is captioned. The
/// model's own detector is what tells a voice from noise.
#[derive(Default)]
struct Ear {
    part: Vec<f32>,
    /// The blocks with a voice since the last request, and since the last caption.
    since_ask: usize,
    since_caption: usize,
    /// The sound since the last caption, from a little before its first voice.
    sound: Vec<f32>,
    last: Option<Instant>,
}

impl Ear {
    fn hear(&mut self, pcm: &[f32]) {
        self.part.extend_from_slice(pcm);
        let whole = self.part.len() / BLOCK * BLOCK;
        for block in self.part.drain(..whole).collect::<Vec<f32>>().chunks(BLOCK) {
            let rms = (block.iter().map(|x| x * x).sum::<f32>() / BLOCK as f32).sqrt();
            if rms >= VOICE_RMS {
                self.since_ask += 1;
                self.since_caption += 1;
                self.last = Some(Instant::now());
            } else if self.since_caption == 0 {
                // quiet: only what is just before a voice
                let keep = BLOCK * 4;
                let over = (self.sound.len() + BLOCK).saturating_sub(keep);
                self.sound.drain(..over.min(self.sound.len()));
            }
            self.sound.extend_from_slice(block);
            let over = self.sound.len().saturating_sub(CAPTION_SECONDS * HEAR_RATE as usize);
            self.sound.drain(..over);
        }
    }

    /// Whether anyone spoke since the last request, which this is.
    fn asks(&mut self) -> bool {
        std::mem::take(&mut self.since_ask) >= ASK_BLOCKS
    }

    /// The sound with a voice since the last caption, when there is enough of one.
    fn take(&mut self) -> Option<Vec<f32>> {
        let voice = std::mem::take(&mut self.since_caption);
        let sound = std::mem::take(&mut self.sound);
        (voice >= CAPTION_BLOCKS).then_some(sound)
    }
}

/// What was said that is to be captioned unless a request comes of it.
struct Caption {
    sound: Vec<f32>,
    due: Instant,
    at: i64,
}

struct Talk<'a> {
    factory: &'a Arc<ExecutionContextFactory>,
    facade: &'a EntityFacade,
    ready: &'a Ready,
    session: Box<dyn LiveSession>,
    out: &'a Arc<Page>,
    /// Says the replies, for a model with no voice; none in a call, whose worker does.
    voice: Option<Sender<Say>>,
    captioner: Option<Sender<(Vec<f32>, i64)>>,
    told: Sender<Told>,
    gone: Arc<AtomicBool>,
    /// The replies up to this one are not said any more.
    stopped: Arc<AtomicU64>,
    conversation_id: Option<String>,
    notes: Vec<LiveNote>,
    /// In a call: the reply being said, until it was heard. It is not quiet while its voice speaks.
    saying: Option<u64>,
    /// The newest picture, not seen yet.
    picture: Option<Vec<u8>>,
    reply: Option<Reply>,
    ear: Ear,
    caption: Option<Caption>,
    calls: u64,
    /// The calls the page has not answered; in a call, those with no result.
    waiting: HashSet<u64>,
    /// When something was last said to the model or by it.
    active: Instant,
    followed: HashSet<String>,
    /// What was said that is not kept yet.
    lines: Vec<Line>,
    /// The voice's last words, whose place in the conversation a request may still change, and which reply they were.
    said: Option<Line>,
    said_reply: Option<(u64, Instant)>,
    chars: usize,
    end: Option<(&'static str, &'static str)>,
}

type End = (&'static str, &'static str);

const PRIVATE: End = (
    "private",
    "This conversation is private, and the model that speaks is not on this server",
);

impl Talk<'_> {
    /// The conversation to its end; `early` is heard first.
    fn run(&mut self, early: Vec<f32>, input: &Receiver<In>, telling: &Receiver<Told>, over: &AtomicBool) -> End {
        let mut quota = Instant::now();
        let mut early = early;
        let mut unseen = self.ready.watches.then(|| Instant::now() + FIRST_PICTURE);
        let mut lag = Lag::default();
        loop {
            let mut sound = std::mem::take(&mut early);
            let mut late = sound.len();
            match input.recv_timeout(Duration::from_millis(200)) {
                Ok(first) => {
                    self.take(first, &mut sound);
                    while let Ok(more) = input.try_recv() {
                        self.take(more, &mut sound);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return ("left", ""),
            }
            while let Ok(told) = telling.try_recv() {
                self.told(told);
            }
            if over.load(Ordering::SeqCst) {
                return ("elsewhere", "You talk with Assist in another window now");
            }
            if self.factory.is_shutting_down() {
                return ("stopping", "The server is stopping");
            }
            late = sound.len() - late;
            if lag.is_over(late as f64 / f64::from(HEAR_RATE)) {
                return ("behind", "This server is too busy to keep up with a conversation now");
            }
            if unseen.is_some_and(|until| self.picture.is_none() && Instant::now() < until) {
                early = sound;
                continue;
            }
            unseen = None;
            self.ear.hear(&sound);
            if self.is_quiet() {
                return ("quiet", "Nothing was said for a while");
            }
            if quota.elapsed() > Duration::from_secs(60) {
                quota = Instant::now();
                let spent = self.ready.user_id.as_deref();
                if spent
                    .is_some_and(|user_id| matches!(crate::speech::quota_exceeded(self.factory, user_id), Ok(Some(_))))
                {
                    return ("quota", "Your quota for the models is used up");
                }
            }
            if !sound.is_empty() {
                self.see();
                let notes = std::mem::take(&mut self.notes);
                match self.session.hear(&sound, &notes, &Call::within(HEAR_WITHIN)) {
                    Ok(events) => events.into_iter().for_each(|event| self.event(event)),
                    Err(error) => {
                        tracing::error!(
                            "a live conversation of {} failed: {}",
                            self.ready.place,
                            error.message()
                        );
                        return ("failed", "The model that talks failed");
                    }
                }
            }
            self.caption_due();
            if let Some(end) = self.end {
                return end;
            }
        }
    }

    /// Shows the model the newest picture. One it cannot read is left out.
    fn see(&mut self) {
        let Some(picture) = self.picture.take() else { return };
        if let Err(error) = self.session.see(&picture, &Call::within(HEAR_WITHIN)) {
            tracing::warn!(
                "a picture of a live conversation of {} was not seen: {}",
                self.ready.place,
                error.message()
            );
        }
    }

    /// Whether nothing was said for so long that it is over.
    fn is_quiet(&self) -> bool {
        let limit = match (self.waiting.is_empty() && self.saying.is_none(), self.ready.in_call()) {
            (true, _) => self.ready.quiet,
            (false, true) => self.ready.quiet.max(WORKING),
            (false, false) => return false,
        };
        self.ear
            .last
            .map_or(self.active, |last| last.max(self.active))
            .elapsed()
            > limit
    }

    fn send(&mut self, message: Json) {
        if !(self.out)(Out::Message(message)) {
            self.end = Some(("left", ""));
        }
    }

    fn tool_says(&mut self, text: String) {
        self.notes.push(LiveNote::Message {
            from: LiveRole::Tool,
            text,
        });
    }

    fn take(&mut self, input: In, sound: &mut Vec<f32>) {
        let message = match input {
            In::Sound(pcm) => return sound.extend(pcm),
            In::Picture(file) => {
                if self.ready.sees {
                    self.notes.retain(|note| !matches!(note, LiveNote::See { .. }));
                    self.picture = Some(file);
                }
                return;
            }
            In::Told { text, over } => {
                if over {
                    self.waiting.clear();
                }
                self.active = Instant::now();
                return self.tool_says(text);
            }
            In::Message(message) => message,
        };
        let call = message["call"].as_u64().unwrap_or(0);
        let text = || crate::prompt::one_line(message["text"].as_str().unwrap_or_default(), 500);
        match message["type"].as_str().unwrap_or_default() {
            "heard" => {
                if let Some(heard) = message["reply"].as_u64() {
                    self.active = Instant::now();
                    self.saying = self.saying.filter(|reply| *reply > heard);
                    self.notes.push(LiveNote::Heard { heard });
                }
            }
            "unseen" => {
                self.picture = None;
                self.notes.push(LiveNote::See { see: false });
            }
            "asked" if self.waiting.remove(&call) => self.asked(message["runId"].as_str().unwrap_or_default()),
            "refused" if self.waiting.remove(&call) => self.tool_says(format!("result failed\n{}", text())),
            "done" if self.waiting.remove(&call) => self.tool_says(format!("result done\n{}", text())),
            _ => {}
        }
    }

    /// The page started run `run_id` for a request: its answer is said, when it is its user's.
    fn asked(&mut self, run_id: &str) {
        let run = match run::load_run(self.facade, run_id) {
            Ok(run) => run.filter(|run| Some(run.user_id.as_str()) == self.ready.user_id.as_deref()),
            Err(error) => {
                tracing::error!("the run {run_id} of a live conversation could not be read: {error}");
                None
            }
        };
        let Some(run) = run else {
            return self.tool_says("result failed\nThe request could not be started.".to_string());
        };
        self.conversation_id = Some(run.conversation_id.clone());
        // what the voice said to the request comes after it
        let after = self.after();
        if let Some(line) = &mut self.said {
            line.after = after;
        }
        self.keep_all();
        if self.followed.len() < MAX_FOLLOWED && self.followed.insert(run_id.to_string()) {
            follow(self.factory, run_id, self.told.clone(), Arc::clone(&self.gone));
        }
    }

    fn told(&mut self, told: Told) {
        match told {
            Told::Tool(text) => self.tool_says(text),
            Told::Caption(text, at) => {
                self.send(json!({"type": "said", "text": text}));
                let after = self.after();
                self.lines.push(Line {
                    by: By::User,
                    text,
                    at,
                    after,
                });
                self.keep();
            }
        }
    }

    fn event(&mut self, event: LiveEvent) {
        match event {
            LiveEvent::Reply { reply } => {
                if let Some(sound) = self.ear.take() {
                    let (due, at) = (Instant::now() + CAPTION_AFTER, now_millis());
                    self.caption = Some(Caption { sound, due, at });
                }
                self.finish(false);
                self.reply = Some(Reply {
                    id: reply,
                    text: String::new(),
                    pending: String::new(),
                    at: now_millis(),
                    began: Instant::now(),
                });
                self.send(json!({"type": "reply", "reply": reply}));
            }
            LiveEvent::Text { reply, delta } => {
                let Some(now) = self.reply.as_mut().filter(|now| now.id == reply) else {
                    return;
                };
                let first = now.text.len() == now.pending.len();
                now.text.push_str(&delta);
                now.pending.push_str(&delta);
                let piece = piece_end(&now.pending, first).map(|end| now.pending.drain(..end).collect::<String>());
                self.say(reply, piece);
                self.send(json!({"type": "text", "reply": reply, "delta": delta}));
            }
            LiveEvent::Speech { reply, pcm, .. } => {
                if !(self.out)(Out::Speech {
                    reply,
                    pcm: pcm16(&pcm),
                }) {
                    self.end = Some(("left", ""));
                }
            }
            LiveEvent::Written { reply } => {
                self.active = Instant::now();
                if self.reply.as_ref().is_some_and(|now| now.id == reply) {
                    self.finish(true);
                }
                self.send(json!({"type": "written", "reply": reply}));
            }
            LiveEvent::Stop { reply } => {
                self.stopped.fetch_max(reply, Ordering::SeqCst);
                self.saying = self.saying.filter(|saying| *saying > reply);
                if self.reply.as_ref().is_some_and(|now| now.id == reply) {
                    self.finish(false);
                }
                self.send(json!({"type": "stop", "reply": reply}));
            }
            LiveEvent::ToolCall { name, arguments } => self.call(&name, &arguments),
            LiveEvent::BadToolCall { reason } => {
                tracing::warn!("the live model made a call that does not read: {reason}")
            }
            LiveEvent::Full => {
                self.end = Some((
                    "full",
                    "This conversation has become as long as it can be. Start another to go on",
                ))
            }
            LiveEvent::Other => {}
        }
    }

    /// Gives a piece of a reply to what says it; a model with a voice has said it.
    fn say(&mut self, reply: u64, piece: Option<String>) {
        if matches!(self.ready.voice, Voice::Own) {
            return;
        }
        let Some(text) = piece
            .map(|piece| crate::call_assist::spoken(&piece))
            .filter(|text| !text.is_empty())
        else {
            return;
        };
        if self.kept_here() {
            self.end = Some(PRIVATE);
        } else {
            if self.ready.in_call() {
                self.saying = Some(reply);
            }
            self.give(Say::Text(reply, text));
        }
    }

    fn give(&mut self, say: Say) {
        let gone = match &self.voice {
            Some(voice) => {
                let _ = voice.send(say);
                false
            }
            None => !(self.out)(match say {
                Say::End(reply) if matches!(self.ready.voice, Voice::Own) => {
                    Out::Message(json!({"type": "spoken", "reply": reply}))
                }
                Say::Text(reply, text) => Out::Piece { reply, text },
                Say::End(reply) => Out::PieceEnd(reply),
            }),
        };
        if gone {
            self.end = Some(("left", ""));
        }
    }

    /// Whether the conversation was made private since, and the model that speaks is elsewhere.
    fn kept_here(&self) -> bool {
        let speak = match &self.ready.voice {
            Voice::Speak(speak) if !speak.endpoint.local => speak,
            _ => return false,
        };
        let Some(conversation_id) = &self.conversation_id else {
            return false;
        };
        match crate::private::of(self.facade, conversation_id) {
            Ok(privacy) => privacy.is_some_and(|privacy| !privacy.may_go(speak)),
            Err(error) => {
                tracing::error!("whether conversation {conversation_id} is private could not be read: {error}");
                true
            }
        }
    }

    /// The reply is written, whole or (cut off, or another begins) as far as it is.
    fn finish(&mut self, whole: bool) {
        let Some(mut reply) = self.reply.take() else {
            return;
        };
        if whole {
            self.say(reply.id, Some(std::mem::take(&mut reply.pending)));
        }
        self.give(Say::End(reply.id));
        self.chars += reply.text.chars().count();
        let text = reply.text.trim();
        if !text.is_empty() {
            let text = if whole {
                text.to_string()
            } else {
                format!("{text}\u{2026}")
            };
            self.keep_all();
            self.said = Some(Line {
                by: By::Voice,
                text,
                at: reply.at,
                after: self.after(),
            });
            self.said_reply = Some((reply.id, reply.began));
        }
    }

    /// The message that what is said now comes after.
    fn after(&self) -> i64 {
        let Some(conversation_id) = &self.conversation_id else {
            return 0;
        };
        super::spoken::last_seq(self.facade, conversation_id).unwrap_or_else(|error| {
            tracing::error!("conversation {conversation_id} could not be read: {error}");
            0
        })
    }

    fn call(&mut self, name: &str, arguments: &Json) {
        let text: String = arguments["text"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .chars()
            .take(ASK_CHARS)
            .collect();
        let kind = kind_of(arguments["kind"].as_str().unwrap_or_default(), &text);
        if name != TOOL {
            return self.tool_says(format!(
                "result failed\nThere is no tool {}.",
                crate::prompt::one_line(name, 60)
            ));
        }
        let spoke = self.ear.asks();
        if text.is_empty() || !spoke {
            tracing::info!("the live model asked for something with no voice to ask for it, which is not done");
            return self.tool_says("result failed\nThe user did not ask for this.".to_string());
        }
        // the request is a message: no caption of it
        self.caption = None;
        let _ = self.ear.take();
        // the voice may have answered already that it looks: that belongs to this request, when nobody spoke since
        let with = self
            .said_reply
            .filter(|(_, began)| self.said.is_some() && self.ear.last.is_none_or(|last| last < *began))
            .map(|(reply, _)| reply);
        if with.is_none() {
            self.keep_all();
        }
        self.calls += 1;
        self.waiting.insert(self.calls);
        let call = self.calls;
        self.send(json!({"type": "ask", "call": call, "kind": kind, "text": text, "with": with}));
    }

    fn caption_due(&mut self) {
        if self
            .caption
            .as_ref()
            .is_some_and(|caption| Instant::now() >= caption.due)
        {
            if let (Some(caption), Some(captioner)) = (self.caption.take(), &self.captioner) {
                let _ = captioner.send((caption.sound, caption.at));
            }
        }
    }

    /// Keep what was said, once there is a conversation to keep it in.
    fn keep(&mut self) {
        let Some(conversation_id) = &self.conversation_id else {
            return;
        };
        let lines = std::mem::take(&mut self.lines);
        if let Err(error) = super::spoken::keep(self.facade, conversation_id, &lines) {
            tracing::error!("what was said aloud in conversation {conversation_id} was not kept: {error}");
        }
    }

    /// [`Self::keep`], the voice's last words too.
    fn keep_all(&mut self) {
        self.lines.extend(self.said.take());
        self.keep();
    }

    /// Its last words and its use.
    fn close(&mut self) {
        self.finish(false);
        self.keep_all();
        let pace = self.session.pace();
        crate::speech::record_speech_call(
            self.factory,
            &crate::speech::SpeechCall {
                target: &self.ready.model,
                user_id: self.ready.user_id.as_deref(),
                client_id: &self.ready.client,
                used: crate::speech::SpeechUse::Heard {
                    audio_ms: u64::try_from(pace.heard.as_millis()).unwrap_or(u64::MAX),
                    chars: self.chars,
                },
                took: pace.worked,
                outcome: Ok(()),
            },
        );
        tracing::info!("a live conversation of {} ended: {}", self.ready.place, pace.text());
    }
}

/// Whether the model keeps up, by the seconds of sound that waited each time it was done with the last.
#[derive(Default)]
struct Lag {
    before: bool,
}

impl Lag {
    fn is_over(&mut self, seconds: f64) -> bool {
        let late = seconds > BEHIND;
        let twice = std::mem::replace(&mut self.before, late) && late;
        twice || seconds > STALLED
    }
}

/// Sound as the page plays it: 16-bit little-endian.
fn pcm16(pcm: &[f32]) -> Vec<u8> {
    pcm.iter()
        .flat_map(|x| ((x.clamp(-1.0, 1.0) * 32_767.0) as i16).to_le_bytes())
        .collect()
}

/// Whether it begins with "stop" and goes on to nothing else, but for a "please".
fn only_stops(text: &str) -> bool {
    let text = text.to_lowercase();
    let mut clauses = text
        .split([',', ';', '.', '!', '?'])
        .map(str::trim)
        .filter(|clause| !matches!(*clause, "" | "please"));
    let first = clauses.next().unwrap_or_default();
    first.split_whitespace().next() == Some("stop") && !first.contains(" and ") && clauses.next().is_none()
}

/// What a request is. A stop with more said than a stop takes ("stop please, how many legs has a spider?") is a new request in
/// the place of the one that runs, and a correction that says nothing but to stop ("Stop the story.") is none.
fn kind_of(kind: &str, text: &str) -> &'static str {
    let short = text.split_whitespace().count() <= STOP_WORDS;
    match kind {
        "cancel" if short => "cancel",
        "interrupt" if short && only_stops(text) => "cancel",
        "cancel" | "interrupt" => "interrupt",
        _ => "task",
    }
}

/// Where the first piece of `text` to say ends: a sentence's end, or for the `first` piece of a reply a comma once it is
/// long enough.
fn piece_end(text: &str, first: bool) -> Option<usize> {
    crate::call_assist::sentence_end(text).or_else(|| {
        let mut chars = text.char_indices().peekable();
        while let Some((at, ch)) = chars.next() {
            let space = chars.peek().is_some_and(|(_, next)| next.is_whitespace());
            if first && at >= FIRST_PIECE && matches!(ch, ',' | ';') && space {
                return Some(at + ch.len_utf8());
            }
        }
        None
    })
}

/// To the thread that speaks.
enum Say {
    Text(u64, String),
    /// All of the reply was given.
    End(u64),
}

/// The thread that says the replies' pieces in order, dropping those of a reply that was stopped. It ends with its sender.
fn speaker(
    factory: &Arc<ExecutionContextFactory>,
    ready: &Ready,
    speak: &Target,
    out: &Arc<Page>,
    stopped: &Arc<AtomicU64>,
    gone: &Arc<AtomicBool>,
) -> Sender<Say> {
    let (sender, says) = channel();
    let (factory, out) = (Arc::clone(factory), Arc::clone(out));
    let (stopped, gone) = (Arc::clone(stopped), Arc::clone(gone));
    let (user_id, language, model) = (ready.user_id.clone(), ready.language.clone(), speak.model.id.clone());
    beside("moqui-live-voice", move || {
        let context = factory.new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        let mut failed = false;
        while let Ok(say) = says.recv() {
            let goes_on = |reply: u64| reply > stopped.load(Ordering::SeqCst) && !gone.load(Ordering::SeqCst);
            match say {
                Say::Text(reply, text) if goes_on(reply) => {
                    let request = moqui_core::llm_hooks::SpeakRequest {
                        text: &text,
                        language: language.as_deref(),
                        format: moqui_core::llm_hooks::SpeechFormat::Pcm,
                        rate: Some(SPEAK_RATE),
                        streaming: true,
                        user_id: user_id.as_deref(),
                        purpose: "assist:live",
                        feature: crate::speak::FEATURE,
                        timeout: Some(Duration::from_secs(60)),
                        ..moqui_core::llm_hooks::SpeakRequest::default()
                    };
                    let spoken = crate::speak::speak(&factory, &request, &mut |pcm| {
                        goes_on(reply)
                            && out(Out::Speech {
                                reply,
                                pcm: pcm.to_vec(),
                            })
                    });
                    if let Err(error) = spoken {
                        tracing::error!("the model {model} did not say a live reply: {}", error.message);
                        if !std::mem::replace(&mut failed, true) {
                            out(Out::Message(json!({"type": "mute", "text": error.message})));
                        }
                    }
                }
                Say::Text(..) => {}
                Say::End(reply) => {
                    out(Out::Message(json!({"type": "spoken", "reply": reply})));
                }
            }
        }
    });
    sender
}

/// The thread that hears what its user said besides requests. It ends with its sender.
fn captioner(factory: &Arc<ExecutionContextFactory>, ready: &Ready, told: Sender<Told>) -> Sender<(Vec<f32>, i64)> {
    let (sender, sounds) = channel::<(Vec<f32>, i64)>();
    let factory = Arc::clone(factory);
    let (user_id, language) = (ready.user_id.clone(), ready.language.clone());
    beside("moqui-live-captions", move || {
        let context = factory.new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        while let Ok((sound, at)) = sounds.recv() {
            let pcm: Vec<i16> = sound.iter().map(|x| (x.clamp(-1.0, 1.0) * 32_767.0) as i16).collect();
            let request = moqui_core::llm_hooks::SpeechRequest {
                audio: &moqui_audio::wav::write(&pcm, HEAR_RATE),
                media_type: "audio/wav",
                language: language.as_deref(),
                user_id: user_id.as_deref(),
                purpose: "assist:live",
                feature: crate::speech::LIVE_FEATURE,
                timeout: Some(Duration::from_secs(60)),
                ..moqui_core::llm_hooks::SpeechRequest::default()
            };
            match crate::speech::transcribe(&factory, &request) {
                Ok(text) if !text.trim().is_empty() => {
                    let _ = told.send(Told::Caption(text.trim().to_string(), at));
                }
                Ok(_) => {}
                Err(error) => tracing::error!(
                    "what was said in a live conversation was not captioned: {}",
                    error.message
                ),
            }
        }
    });
    sender
}

/// Follow run `run_id` to its end on a thread, telling the voice how it goes.
fn follow(factory: &Arc<ExecutionContextFactory>, run_id: &str, told: Sender<Told>, gone: Arc<AtomicBool>) {
    let factory = Arc::clone(factory);
    let run_id = run_id.to_string();
    beside("moqui-live-answer", move || {
        let context = factory.new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        let mut reader = Follower {
            factory: Arc::clone(&factory),
            told,
            gone,
            answer: Answer::default(),
        };
        if let Err(error) = run::stream::replay_then_follow(&factory, &run_id, 0, &mut reader) {
            tracing::error!("the answer of run {run_id} could not be followed for a live conversation: {error}");
        }
    });
}

/// A thread of the conversation's. One that does not start is logged: its part is then missing.
fn beside(name: &str, work: impl FnOnce() + Send + 'static) {
    let spawned = std::thread::Builder::new()
        .name(name.to_string())
        .spawn(moqui_core::context::framework_thread(work));
    if let Err(error) = spawned {
        tracing::error!("the thread {name} did not start: {error}");
    }
}

/// What a run comes to for the voice: the text of its answers (a request asked while it worked has one of its own), and
/// where it waits for its user.
#[derive(Default)]
pub(crate) struct Answer {
    /// The answers before the message now.
    answers: Vec<String>,
    message: String,
    parts: std::collections::BTreeMap<u64, String>,
}

impl Answer {
    fn take(&mut self, payload: &Json) {
        let message = payload["messageId"].as_str().unwrap_or_default();
        if message != self.message {
            self.message = message.to_string();
            self.answered();
        }
        let text = self.parts.entry(payload["part"].as_u64().unwrap_or(0)).or_default();
        let offset = usize::try_from(payload["offset"].as_u64().unwrap_or(0)).unwrap_or(0);
        let have = text.chars().count();
        // a piece past what is here waits for the stored one that has all of it
        if offset <= have {
            let new = payload["text"].as_str().unwrap_or_default().chars().skip(have - offset);
            text.extend(new);
        }
    }

    /// The message's text is an answer.
    fn answered(&mut self) {
        let text = std::mem::take(&mut self.parts)
            .into_values()
            .collect::<Vec<_>>()
            .join("\n");
        self.answers.extend(Some(text).filter(|text| !text.trim().is_empty()));
    }

    /// What the voice is told of an event; `true` when the run is over.
    pub(crate) fn hear(&mut self, event_type: &str, payload: &Json) -> (Option<String>, bool) {
        match event_type {
            "text.delta" | "text.chunk" => self.take(payload),
            // written again, or only words before a tool
            "step.restart" | "tool.call" => self.parts.clear(),
            "approval.requested" => {
                let text = "progress\nThe assistant asks the user to approve a change. The card is on their screen. It cannot be \
                    approved by voice.";
                return (Some(text.to_string()), false);
            }
            "question.asked" => {
                let asked = crate::prompt::one_line(payload["text"].as_str().unwrap_or_default(), 400);
                return (
                    Some(format!(
                        "progress\nThe assistant asks the user, on their screen: {asked}"
                    )),
                    false,
                );
            }
            "run.done" => {
                let state = payload["state"].as_str().and_then(RunState::from_wire);
                self.answered();
                let answer = shortened(&crate::call_assist::spoken(&self.answers.join("\n")));
                let told = match state {
                    Some(RunState::Completed) if answer.is_empty() => "result done\nIt is done.".to_string(),
                    Some(RunState::Completed) => format!("result done\n{answer}"),
                    Some(RunState::Canceled) => "result stopped\nThe user stopped it.".to_string(),
                    _ => "result failed\nIt did not work. What went wrong is on the screen.".to_string(),
                };
                return (Some(told), true);
            }
            _ => {}
        }
        (None, false)
    }
}

/// An answer for the voice to tell: at most [`RESULT_CHARS`], cut at a sentence.
fn shortened(text: &str) -> String {
    if text.chars().count() <= RESULT_CHARS {
        return text.to_string();
    }
    let head: String = text.chars().take(RESULT_CHARS).collect();
    let end = crate::call_assist::sentence_end(&head)
        .or_else(|| head.rfind(char::is_whitespace))
        .unwrap_or(head.len());
    format!("{} The rest is on the screen.", head[..end].trim_end())
}

/// The reader of a run that tells the voice of the drawer's conversation.
struct Follower {
    factory: Arc<ExecutionContextFactory>,
    told: Sender<Told>,
    gone: Arc<AtomicBool>,
    answer: Answer,
}

impl run::stream::Reader for Follower {
    fn event(
        &mut self,
        _facade: &EntityFacade,
        seq: Option<i64>,
        event_type: &str,
        payload: &Json,
    ) -> Result<run::stream::Flow, Error> {
        let (told, over) = self.answer.hear(event_type, payload);
        if let Some(told) = told {
            let _ = self.told.send(Told::Tool(told));
        }
        Ok(if over && seq.is_some() {
            run::stream::Flow::End
        } else {
            run::stream::Flow::Next
        })
    }

    fn stopped(&mut self) -> bool {
        self.gone.load(Ordering::SeqCst) || self.factory.is_shutting_down()
    }

    fn settled(&mut self, facade: &EntityFacade, run_id: &str) -> Result<bool, Error> {
        Ok(run::load_run(facade, run_id)?.is_none_or(|run| run.state.is_terminal()))
    }
}

#[cfg(test)]
#[path = "live_tests.rs"]
mod tests;
