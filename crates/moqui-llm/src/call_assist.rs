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

//! Assist in calls (plans/Machine-Learning.md §2.8, docs/ai/Assist.md "Assist in calls"): a director's spoken request
//! to their own assistant, run and answered aloud.
//!
//! - **Hearing.** While Assist listens in a call (`start#CallAssist`), the media node's captions join each leg's
//!   captions up to a pause and hand what the leg said to `hear#CallAssist` ([`hear_call_assist`]). It is a request
//!   when the leg's person directs Assist in the call ([`directs`]) and it begins with the name of that person's own
//!   assistant ([`crate::name::wake_name`], [`crate::name::addressed`]); anything else is ignored. The name alone is
//!   answered "Yes?", and that leg's next words within [`NAME_WAIT`] are the request.
//! - **Directors** (D39). With a live presenter in the call, the presenter's: the call's hosts and the directors a
//!   host named (`AgentPresenterDirector`). Without one: the call's hosts, and the members a host switched on in the
//!   people list (`CallParticipant.assistDirector`); a guest never, nor anyone not signed in.
//! - **The run** is the director's own Assist, as a chat mention is ([`crate::chat`]): the agent `assist` as the
//!   director, on the chat surface, in their conversation in the call's room, so their permissions, their quota, the
//!   Constitution and their tools' approvals hold, and an approval or a question is a card in the call's chat on their
//!   screen, never asked by voice. The answer is posted in the call's chat as the chat surface posts it.
//! - **Speaking.** The run's text is followed as it streams ([`crate::run::stream::replay_then_follow`]) and said on
//!   the call's Assist leg (`send#AgentLeg` `say`) a sentence or two at a time, plain (no Markdown), as it comes;
//!   the agent leg's worker hears only for barge-in (`hear` `barge`), and the captions show what it says.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_core::llm_hooks::RustServiceFn;
use moqui_core::rust_service;
use moqui_lib::error::Error;
use moqui_lib::object::{is_empty, to_plain_string, Value};
use moqui_lib::sync::lock;
use serde_json::{json, Value as Json};

use crate::prompt::Surface;
use crate::run::stream::{Flow, Reader};
use crate::run::{self, quietly};
use crate::{chat, name, text_of};

/// The service that sends the call's Assist leg a message.
const SEND_AGENT: &str = "org.moqui.call.CallAgentServices.send#AgentLeg";
/// How long after the name alone the same leg's next words are the request.
pub const NAME_WAIT: Duration = Duration::from_secs(10);
/// The longest a run's answer is followed for speaking: past it (an approval left waiting) the rest is in the chat only.
const SPEAK_FOR: Duration = Duration::from_secs(600);
/// A sentence is said when it ends; text with no end is said at a space once it is this long.
const LONGEST_UNENDED: usize = 300;

pub(crate) fn register(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    rust_service!(map, hear_call_assist)?;
    Ok(())
}

type Parameters = BTreeMap<String, Value>;
type Out = Result<BTreeMap<String, Value>, Error>;

fn param(parameters: &Parameters, key: &str) -> String {
    parameters
        .get(key)
        .filter(|value| !is_empty(value))
        .map(to_plain_string)
        .unwrap_or_default()
        .trim()
        .to_string()
}

fn text(row: &EntityValue, field: &str) -> String {
    text_of(row, field).unwrap_or_default()
}

fn one(facade: &EntityFacade, entity: &str, field: &str, id: &str) -> Result<Option<EntityValue>, Error> {
    if id.is_empty() {
        return Ok(None);
    }
    facade.find(entity)?.eq(field, Value::string(id)).disable_authz().one()
}

/// What `hear#CallAssist` made of what a leg said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Heard {
    /// Not a request: why (`notListening`, `notDirector`, `notAddressed`, `notAllowed`).
    Ignored(&'static str),
    /// The director's name for their assistant alone: answered "Yes?".
    Name(Request),
    /// A request.
    Request(Request),
}

/// A director's request in a call.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Request {
    pub call: String,
    /// The director's leg.
    pub leg: String,
    pub user: String,
    /// The call's chat room.
    pub room: String,
    /// The call's Assist leg.
    pub agent_leg: String,
    /// What they asked, after the name.
    pub text: String,
    /// The name they called their assistant by.
    pub name: String,
}

/// The legs whose person said only the name, and when.
fn named_alone() -> &'static Mutex<HashMap<String, Instant>> {
    static NAMED: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    NAMED.get_or_init(|| Mutex::new(HashMap::new()))
}

/// `hear#CallAssist`: what a leg of a call said, its captions joined up to a pause (the media node's captions, while
/// Assist listens). A director's request to their own assistant by its name starts their Assist's run, which is said
/// on the call's Assist leg and posted in its chat. Out: `heard` (`request`, `name`, or `ignored`), `reasonCode` when
/// ignored, and the run's `runId`.
fn hear_call_assist(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(factory) = ExecutionContext::with_current(|ec| Arc::clone(ec.factory())) else {
        return Ok(BTreeMap::new());
    };
    let call = param(parameters, "callSessionId");
    let leg = param(parameters, "callLegId");
    let said = param(parameters, "text");
    let heard = quietly(|| decide(facade, &call, &leg, &said, Instant::now()))?;
    let out = |heard: &str, reason: Option<&str>, run: Option<&str>| {
        let mut out = BTreeMap::from([("heard".to_string(), Value::string(heard))]);
        if let Some(reason) = reason {
            out.insert("reasonCode".to_string(), Value::string(reason));
        }
        if let Some(run) = run {
            out.insert("runId".to_string(), Value::string(run));
        }
        out
    };
    match heard {
        Heard::Ignored(reason) => Ok(out("ignored", Some(reason), None)),
        Heard::Name(request) => {
            say(&request.agent_leg, &format!("{}-name", run::now_millis()), "Yes?");
            Ok(out("name", None, None))
        }
        Heard::Request(request) => match start(&factory, facade, &request)? {
            Some(run_id) => Ok(out("request", None, Some(&run_id))),
            None => Ok(out("ignored", Some("notAllowed"), None)),
        },
    }
}

/// Whether what `leg` of `call` said is a request, and whose.
///
/// # Errors
///
/// The rows cannot be read, or the edge link's user asks of a call whose media is not on its edge node.
pub(crate) fn decide(facade: &EntityFacade, call: &str, leg: &str, said: &str, now: Instant) -> Result<Heard, Error> {
    let Some(leg_row) = one(facade, "moqui.call.CallLeg", "callLegId", leg)? else {
        return Ok(Heard::Ignored("notListening"));
    };
    let Some(session) = one(facade, "moqui.call.CallSession", "callSessionId", call)? else {
        return Ok(Heard::Ignored("notListening"));
    };
    if text(&leg_row, "callSessionId") != call || text(&session, "statusId") == "CssEnded" {
        return Ok(Heard::Ignored("notListening"));
    }
    // the edge link's delegate user only for a call whose media is on its edge node (as store#CallTranscript)
    if moqui_core::user::current_username()?.as_deref() == Some("_edge_") {
        let node = Some(text(&leg_row, "mediaNodeId"))
            .filter(|node| !node.is_empty())
            .unwrap_or_else(|| text(&session, "mediaNodeId"));
        let linked = one(facade, "moqui.call.CallMediaNode", "instanceId", &node)?
            .is_some_and(|row| text(&row, "edgeLinked") == "Y");
        if !linked {
            return Err(Error::new("The edge node hears only calls whose media is on it"));
        }
    }
    let captions = one(facade, "moqui.call.CallCaptions", "callSessionId", call)?;
    let agent_leg = captions
        .as_ref()
        .filter(|row| text(row, "captionsOn") == "Y" && text(row, "assistOn") == "Y")
        .map(|row| text(row, "assistLegId"))
        .unwrap_or_default();
    let room = text(&session, "chatRoomId");
    if agent_leg.is_empty() || room.is_empty() {
        return Ok(Heard::Ignored("notListening"));
    }
    let Some(participant) = one(
        facade,
        "moqui.call.CallParticipant",
        "callParticipantId",
        &text(&leg_row, "callParticipantId"),
    )?
    else {
        return Ok(Heard::Ignored("notDirector"));
    };
    let user = text(&participant, "userId");
    if !directs(facade, &session, &participant)? {
        return Ok(Heard::Ignored("notDirector"));
    }
    let wake = name::wake_name(&user);
    let request = |text: &str| Request {
        call: call.to_string(),
        leg: leg.to_string(),
        user: user.clone(),
        room: room.clone(),
        agent_leg: agent_leg.clone(),
        text: text.trim().to_string(),
        name: wake.clone(),
    };
    let mut named = lock(named_alone());
    named.retain(|_, at| now.saturating_duration_since(*at) < NAME_WAIT);
    match name::addressed(said, &wake) {
        Some("") => {
            named.insert(leg.to_string(), now);
            Ok(Heard::Name(request("")))
        }
        Some(asked) => {
            named.remove(leg);
            Ok(Heard::Request(request(asked)))
        }
        // the name alone a moment ago: these words are what they asked
        None if named.remove(leg).is_some() && !said.trim().is_empty() => Ok(Heard::Request(request(said))),
        None => Ok(Heard::Ignored("notAddressed")),
    }
}

/// Whether the person of `participant` directs Assist in the call of `session` (D39): signed in, admitted and no
/// guest; then with a live presenter a host or a director a host named, else a host or a member a host switched on.
///
/// # Errors
///
/// The rows cannot be read.
pub(crate) fn directs(facade: &EntityFacade, session: &EntityValue, participant: &EntityValue) -> Result<bool, Error> {
    let user = text(participant, "userId");
    let role = text(participant, "roleEnumId");
    if user.is_empty()
        || text(participant, "admissionStatusId") != "CasAdmitted"
        || text(participant, "identityKindEnumId") == "CikGuest"
        || role == "CprGuest"
    {
        return Ok(false);
    }
    if role == "CprHost" {
        return Ok(true);
    }
    let presenters = facade
        .find("moqui.agent.AgentPresenterSession")?
        .eq("callSessionId", Value::string(text(session, "callSessionId")))
        .condition(moqui_db::sql::Condition::not_equals(
            "statusId",
            Value::string("AgpnEnded"),
        ))
        .disable_authz()
        .list()?;
    if presenters.values().is_empty() {
        return Ok(role == "CprMember" && text(participant, "assistDirector") == "Y");
    }
    for presenter in presenters.values() {
        let named = facade
            .find("moqui.agent.AgentPresenterDirector")?
            .eq(
                "presenterSessionId",
                Value::string(text(presenter, "presenterSessionId")),
            )
            .eq("userId", Value::string(&user))
            .condition(moqui_db::sql::Condition::is_null("thruDate"))
            .disable_authz()
            .count()?;
        if named > 0 {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The volatile context of a request's run: it is answered aloud in a call.
fn context_of(request: &Request, speaker: &str) -> String {
    format!(
        "{speaker} asked you this aloud in a call, calling you {}. Your answer is spoken to everyone in the call and \
         posted in its chat: answer in a few short plain sentences, with no lists, tables, links or formatting.",
        crate::prompt::one_line(&request.name, 40)
    )
}

/// Starts the director's Assist run for `request` and has its answer said on the Assist leg: the run's id, or `None`
/// when the director may not use the agents or the room has members from outside (said so in the room).
///
/// # Errors
///
/// The run cannot start: the agent is disabled or does not serve chat, the rows cannot be written.
pub(crate) fn start(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    request: &Request,
) -> Result<Option<String>, Error> {
    let agent_user = quietly(|| one(facade, "moqui.agent.AgentDefinition", "agentId", name::AGENT_ID))?
        .map(|row| text(&row, "chatUserId"))
        .unwrap_or_default();
    let speaker = quietly(|| chat::display_name(facade, &request.user));
    // the run is the director's: they must be allowed to use the agents
    if !moqui_core::user::user_has_permission(&request.user, "AgentUse").unwrap_or(false) {
        if !agent_user.is_empty() {
            chat::post_line(
                &request.room,
                &agent_user,
                None,
                &format!("{speaker} may not use the agents here (the AgentUse permission), so I did not act."),
            );
        }
        return Ok(None);
    }
    // nor does Assist act where its words and the data its tools read would reach someone outside (as in chat)
    if quietly(|| chat::external_members(facade, &request.room))? {
        if !agent_user.is_empty() {
            chat::post_line(
                &request.room,
                &agent_user,
                None,
                "This call's room has members from outside the organization, so I do not act here.",
            );
        }
        return Ok(None);
    }
    let conversation_id =
        quietly(|| chat::conversation_of(facade, &request.room, None, &request.user, name::AGENT_ID))?;
    let client_id = format!("call:{}:{}:{}", request.call, request.leg, run::now_millis());
    let start = run::StartRequest {
        user_id: request.user.clone(),
        agent_id: name::AGENT_ID.to_string(),
        conversation_id: conversation_id.clone(),
        surface: Surface::Chat,
        text: request.text.clone(),
        tail: Some(context_of(request, &speaker)),
        client_request_id: Some(client_id.clone()),
        client_message_id: Some(client_id),
        defer_submit: true,
        ..run::StartRequest::default()
    };
    let started = run::start_run(factory, &start)?;
    if conversation_id.is_none() && !started.existing && !started.queued {
        chat::tie_conversation(facade, &started, &request.room, None, &request.text);
    }
    // a message given to a run already going is answered there: only what comes after it is said
    let after = if started.queued {
        quietly(|| last_seq(facade, &started.run_id)).unwrap_or(0)
    } else {
        0
    };
    speak_run(factory, &started.run_id, after, &request.agent_leg);
    run::submit_started(factory, &started)?;
    Ok(Some(started.run_id))
}

/// The last stored event of a run.
fn last_seq(facade: &EntityFacade, run_id: &str) -> Result<i64, Error> {
    Ok(facade
        .find("moqui.agent.AgentRunEvent")?
        .eq("runId", Value::string(run_id))
        .order_by("eventSeq", false)
        .limit(1)
        .disable_authz()
        .list()?
        .values()
        .first()
        .and_then(|row| crate::int_of(row, "eventSeq"))
        .unwrap_or(0))
}

/// The runs whose answer is being said, so a request given to a run already said is not said twice.
fn speaking() -> &'static Mutex<HashSet<String>> {
    static SPEAKING: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    SPEAKING.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Follows run `run_id` from event `after` on a thread of its own and says its text on `agent_leg` as it streams.
fn speak_run(factory: &Arc<ExecutionContextFactory>, run_id: &str, after: i64, agent_leg: &str) {
    if !lock(speaking()).insert(run_id.to_string()) {
        return;
    }
    let factory = Arc::clone(factory);
    let run_id = run_id.to_string();
    let agent_leg = agent_leg.to_string();
    let spawned = std::thread::Builder::new()
        .name("moqui-call-assist-voice".to_string())
        .spawn(moqui_core::context::framework_thread({
            let run_id = run_id.clone();
            move || {
                let context = factory.new_context();
                let _entered = context.enter();
                let _authz = context.disable_authz();
                let mut reader = VoiceReader {
                    voice: Voice::new(&run_id),
                    factory: Arc::clone(&factory),
                    agent_leg,
                    until: Instant::now() + SPEAK_FOR,
                };
                if let Err(error) = run::stream::replay_then_follow(&factory, &run_id, after, &mut reader) {
                    tracing::error!("Assist in a call: the answer of run {run_id} could not be followed: {error}");
                }
                lock(speaking()).remove(&run_id);
            }
        }));
    if let Err(error) = spawned {
        tracing::error!("Assist in a call: the answer of run {run_id} is not said, the thread did not start: {error}");
        lock(speaking()).remove(&run_id);
    }
}

/// Says `text` on the call's Assist leg (`send#AgentLeg` `say`); failure tolerant: logged.
fn say(agent_leg: &str, id: &str, text: &str) {
    #[cfg(test)]
    if said_in_test(agent_leg, id, text) {
        return;
    }
    let parameters = BTreeMap::from([
        ("callLegId".to_string(), Value::string(agent_leg)),
        (
            "message".to_string(),
            moqui_lib::json::from_json(&json!({"type": "say", "id": id, "text": text})),
        ),
    ]);
    let mark = ExecutionContext::with_current(|ec| ec.message().error_mark());
    let sent = moqui_core::service::sync(SEND_AGENT, &parameters);
    let errors = mark
        .and_then(|mark| ExecutionContext::with_current(|ec| ec.message().take_errors_since(mark)))
        .unwrap_or_default();
    match sent {
        Err(error) => tracing::warn!("Assist in a call: a say on leg {agent_leg} was not sent: {error}"),
        Ok(_) if !errors.is_empty() => {
            tracing::warn!(
                "Assist in a call: a say on leg {agent_leg} was refused: {}",
                errors.join("; ")
            );
        }
        Ok(_) => {}
    }
}

/// What the tests' runs said: `(agent leg, say id, text)`.
#[cfg(test)]
pub(crate) static TEST_SAID: Mutex<Vec<(String, String, String)>> = Mutex::new(Vec::new());

/// A test's say is kept in [`TEST_SAID`], not sent (no media node runs).
#[cfg(test)]
fn said_in_test(agent_leg: &str, id: &str, text: &str) -> bool {
    lock(&TEST_SAID).push((agent_leg.to_string(), id.to_string(), text.to_string()));
    true
}

/// A run's streamed text cut into what is said: each message part's text once (a live delta and the stored chunk of
/// the same text are told apart by their offsets), whole sentences as they end, the rest when the part is done; a
/// step that starts again drops what it had not said.
#[derive(Debug, Default)]
pub struct Voice {
    run_id: String,
    /// The characters of each `(message, part)` taken so far.
    taken: HashMap<(String, u64), usize>,
    pending: String,
    said: usize,
}

impl Voice {
    #[must_use]
    pub fn new(run_id: &str) -> Self {
        Voice {
            run_id: run_id.to_string(),
            ..Voice::default()
        }
    }

    /// One event of the run: the says it makes now, `(id, text)`.
    pub fn event(&mut self, event_type: &str, payload: &Json) -> Vec<(String, String)> {
        match event_type {
            "text.delta" | "text.chunk" => {
                let message = payload["messageId"].as_str().unwrap_or_default().to_string();
                let part = payload["part"].as_u64().unwrap_or(0);
                let offset = payload["offset"].as_u64().map_or(0, |offset| offset as usize);
                let chunk = payload["text"].as_str().unwrap_or_default();
                let taken = self.taken.entry((message, part)).or_insert(0);
                let length = chunk.chars().count();
                if offset + length <= *taken {
                    return Vec::new();
                }
                let skip = taken.saturating_sub(offset);
                self.pending.extend(chunk.chars().skip(skip));
                *taken = offset + length;
                self.sentences(false)
            }
            "part.done" => self.sentences(true),
            "step.restart" => {
                let message = payload["messageId"].as_str().unwrap_or_default();
                self.taken.retain(|(id, _), _| id != message);
                self.pending.clear();
                Vec::new()
            }
            "approval.requested" | "question.asked" => {
                let mut says = self.sentences(true);
                says.extend(self.line("I have put it on your screen for you to decide."));
                says
            }
            "run.done" => self.sentences(true),
            _ => Vec::new(),
        }
    }

    /// The whole sentences pending (with `all`, everything pending), as says.
    fn sentences(&mut self, all: bool) -> Vec<(String, String)> {
        let end = if all {
            self.pending.len()
        } else {
            let ended = sentence_end(&self.pending);
            match ended {
                Some(end) => end,
                None if self.pending.chars().count() > LONGEST_UNENDED => {
                    self.pending.rfind(char::is_whitespace).unwrap_or(self.pending.len())
                }
                None => return Vec::new(),
            }
        };
        let head: String = self.pending.drain(..end).collect();
        self.line(&head)
    }

    /// `text` made plain to say, as one say when anything is left.
    fn line(&mut self, text: &str) -> Vec<(String, String)> {
        let plain = spoken(text);
        if plain.is_empty() {
            return Vec::new();
        }
        self.said += 1;
        vec![(format!("{}-{}", self.run_id, self.said), plain)]
    }
}

/// The byte index after the last sentence end in `text`: a `.`, `!`, `?` or `:` before white space, or a line break.
fn sentence_end(text: &str) -> Option<usize> {
    let mut end = None;
    let mut chars = text.char_indices().peekable();
    while let Some((at, ch)) = chars.next() {
        let next_space = chars.peek().is_some_and(|(_, next)| next.is_whitespace());
        if ch == '\n' || (matches!(ch, '.' | '!' | '?' | ':' | '。' | '！' | '？') && next_space) {
            end = Some(at + ch.len_utf8());
        }
    }
    end
}

/// `text` as it is said: Markdown's marks taken off (emphasis, code, headings, list marks, a link's address, a table's
/// bars), lines joined, spaces collapsed.
#[must_use]
pub fn spoken(text: &str) -> String {
    let mut lines = Vec::new();
    for line in text.lines() {
        let mut line = line.trim();
        line = line.trim_start_matches('#').trim_start();
        line = line.trim_start_matches('>').trim_start();
        for mark in ["- ", "* ", "+ "] {
            if let Some(rest) = line.strip_prefix(mark) {
                line = rest;
            }
        }
        let numbered = line
            .split_once(". ")
            .filter(|(number, _)| !number.is_empty() && number.chars().all(|ch| ch.is_ascii_digit()));
        if let Some((_, rest)) = numbered {
            line = rest;
        }
        if line.chars().all(|ch| matches!(ch, '|' | '-' | ':' | ' ')) {
            continue;
        }
        lines.push(unlinked(line));
    }
    let joined = lines.join(" ");
    let cleaned: String = joined
        .chars()
        .filter(|ch| !matches!(ch, '*' | '`'))
        .map(|ch| if matches!(ch, '_' | '|') { ' ' } else { ch })
        .collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `[text](address)` as its text, and a bare address as "a link".
fn unlinked(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(open) = rest.find('[') {
        let Some(close) = rest[open..].find("](").map(|at| open + at) else {
            break;
        };
        let Some(end) = rest[close..].find(')').map(|at| close + at) else {
            break;
        };
        out.push_str(&rest[..open]);
        out.push_str(&rest[open + 1..close]);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out.split(' ')
        .map(|word| {
            if word.starts_with("http://") || word.starts_with("https://") {
                "a link"
            } else {
                word
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The reader that says a run's text on the Assist leg until the run is done or [`SPEAK_FOR`] passes. A pause for an
/// approval does not end it: the run goes on once the director decides on their screen.
struct VoiceReader {
    voice: Voice,
    factory: Arc<ExecutionContextFactory>,
    agent_leg: String,
    until: Instant,
}

impl Reader for VoiceReader {
    fn event(
        &mut self,
        _facade: &EntityFacade,
        seq: Option<i64>,
        event_type: &str,
        payload: &Json,
    ) -> Result<Flow, Error> {
        for (id, line) in self.voice.event(event_type, payload) {
            say(&self.agent_leg, &id, &line);
        }
        Ok(if seq.is_some() && event_type == "run.done" {
            Flow::End
        } else {
            Flow::Next
        })
    }

    fn stopped(&mut self) -> bool {
        Instant::now() >= self.until || self.factory.is_shutting_down()
    }

    fn settled(&mut self, facade: &EntityFacade, run_id: &str) -> Result<bool, Error> {
        Ok(run::load_run(facade, run_id)?.is_none_or(|run| run.state.is_terminal()))
    }
}

#[cfg(test)]
#[path = "call_assist_tests.rs"]
mod tests;
