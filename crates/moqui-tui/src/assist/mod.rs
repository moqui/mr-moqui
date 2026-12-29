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

//! The Assist pane (plans/archive/LLM-A2A-Assist.md 4.12): the drawer of the browser shell in the terminal. [`state`] is the
//! reducer, this module the pane's own state (open, focus, the composer, follow), and `draw` (with the `ui` feature) the
//! column or overlay. The session's side (keys, the `/assist/*` calls, follow on the screen) is
//! `crate::session::assist`; docs/ui/TUI.md "Assist" says what the user sees.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::link::LinkError;

#[cfg(feature = "ui")]
pub(crate) mod draw;
mod landing;
pub mod plan;
pub mod private;
pub mod settings;
pub mod state;
pub mod tool;
pub mod workers;

pub use state::{Follow, Thread};

/// Both conversation uploads and linked sources may have citations.
pub(crate) fn document_reference(reference: &str) -> bool {
    let Some(id) = reference.strip_prefix(['D', 'F']) else {
        return false;
    };
    !id.is_empty() && id.len() <= 80 && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
}

/// The pane's columns when it docks, and the room the canvas keeps beside it: it docks while the canvas stays md.
pub const PANE_WIDTH: u16 = 48;

/// Where the focus is in the pane: Tab cycles them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Area {
    #[default]
    Composer,
    Cards,
    Transcript,
}

/// A card waiting for the user, by its index in its list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Card {
    Approval(usize),
    Question(usize),
    Handoff(usize),
    /// A worker at work, or with an answer that waits ([`workers`]).
    Worker(usize),
}

/// What an Assist menu entry does (F10 in the pane, a question's options).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    New,
    History,
    Tasks,
    Agent,
    Follow,
    /// Toggle a document in the next turn, from a search or the pending list.
    Document(BTreeMap<String, String>),
    /// The modes to choose from, and one chosen.
    Modes,
    Mode(String),
    /// Private ([`private`]): what it does and the choice, and one made.
    Privacy,
    Private(bool),
    /// Assist settings: what the user turns off for agents ([`settings`]).
    Settings,
    /// Open a conversation of the user's.
    Open(String),
    /// Stop a worker, by its run.
    StopWorker(String),
    /// Start a new conversation with this agent.
    PickAgent(String),
    /// Answer a question with one of its options.
    Answer {
        run_id: String,
        question_id: String,
        choice: String,
    },
    /// Answer a question in a line of text.
    AnswerText {
        run_id: String,
        question_id: String,
    },
}

/// The model that judges in Auto-approve, in the server's words: its name, how it did in our test in a few words
/// (`short`) and as a sentence with the numbers (`text`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Judge {
    pub id: String,
    pub text: String,
    /// `<name>: <short>`, for a line.
    pub line: String,
}

impl Judge {
    fn of(judge: &serde_json::Value) -> Self {
        let text = state::text;
        let (name, short) = (text(judge, "name"), text(judge, "short"));
        Self {
            id: text(judge, "modelId"),
            text: text(judge, "text"),
            line: if name.is_empty() {
                short
            } else {
                format!("{name}: {short}")
            },
        }
    }
}

/// Said where nobody answers a new conversation ([`Assist::has_no_agent`]), as the drawer of the browser says it.
pub const NO_AGENT: &str =
    "There is no general agent for you here. An agent that a page has a link to is asked from that page.";

/// What `GET bootstrap` said.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bootstrap {
    pub enabled: bool,
    pub reason: String,
    /// The agent of a new conversation until another is picked; empty when every agent of `agents` is unlisted.
    pub agent_id: String,
    /// Each agent the user may use: its id and name.
    pub agents: Vec<(String, String)>,
    /// Those reached by their name only (a link to a page): in no menu while another is the current one.
    pub unlisted: BTreeSet<String>,
    /// The modes of the agents that have them, by agent id.
    pub modes: BTreeMap<String, Vec<String>>,
    /// Who judges in Auto-approve, for each agent that has it.
    pub judges: BTreeMap<String, Judge>,
    /// What a private conversation with an agent would be.
    pub privates: BTreeMap<String, private::Private>,
    pub screen_follow: bool,
    pub max_chars: usize,
    pub max_attachments: Option<usize>,
}

impl Bootstrap {
    pub fn of(value: &serde_json::Value) -> Self {
        let text = |value: &serde_json::Value, name: &str| {
            value
                .get(name)
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let features = value.get("features").cloned().unwrap_or_default();
        let flag = |name: &str| features.get(name).and_then(serde_json::Value::as_bool);
        let agents: Vec<(String, String)> = value
            .get("agents")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .map(|agent| (text(agent, "agentId"), text(agent, "name")))
            .filter(|(id, _)| !id.is_empty())
            .collect();
        let unlisted: BTreeSet<String> = state::list(value, "agents")
            .filter(|agent| agent.get("listed").and_then(serde_json::Value::as_bool) == Some(false))
            .map(|agent| text(agent, "agentId"))
            .collect();
        let modes = state::list(value, "agents")
            .map(|agent| {
                let modes = state::list(agent, "modes").filter_map(serde_json::Value::as_str);
                (text(agent, "agentId"), modes.map(str::to_string).collect::<Vec<_>>())
            })
            .filter(|(_, modes)| !modes.is_empty())
            .collect();
        let judges = state::list(value, "agents")
            .filter_map(|agent| {
                let judge = agent.get("judge").filter(|judge| judge.is_object())?;
                Some((text(agent, "agentId"), Judge::of(judge)))
            })
            .collect();
        let privates = state::list(value, "agents")
            .filter_map(|agent| {
                let private = agent.get("private").filter(|private| private.is_object())?;
                Some((text(agent, "agentId"), private::Private::of(private)))
            })
            .collect();
        let agent_id = Some(text(value, "defaultAgentId"))
            .filter(|id| !id.is_empty())
            .or_else(|| {
                agents
                    .iter()
                    .map(|(id, _)| id)
                    .find(|id| !unlisted.contains(*id))
                    .cloned()
            })
            .unwrap_or_else(|| if agents.is_empty() { "assist" } else { "" }.to_string());
        let max_chars = value
            .get("limits")
            .and_then(|limits| limits.get("maxMessageChars"))
            .and_then(serde_json::Value::as_u64)
            .and_then(|n| usize::try_from(n).ok())
            .unwrap_or(64000);
        let enabled = flag("enabled").unwrap_or(true) && !agents.is_empty();
        Self {
            enabled,
            reason: if enabled {
                String::new()
            } else {
                "Assist is not available: no agent serves this user.".to_string()
            },
            agent_id,
            unlisted,
            agents,
            modes,
            judges,
            privates,
            screen_follow: flag("screenFollow").unwrap_or(true),
            max_chars,
            max_attachments: value["limits"]["maxAttachments"]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok()),
        }
    }
}

/// When a call was made: in which conversation ([`Assist::serial`]), after which choice ([`Assist::mode_clock`]), and for
/// a turn that carries a mode what the server had been told before.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Asked {
    pub serial: u64,
    pub clock: u64,
    pub told: Option<String>,
}

/// The pane's state in the session.
#[derive(Clone, Debug, Default)]
pub struct Assist {
    /// The pane shows; with `focused` the keys go to it.
    pub open: bool,
    pub focused: bool,
    pub area: Area,
    pub composer: String,
    pub cursor: usize,
    /// The card the Cards area is on, and the option of a question card.
    pub card_at: usize,
    pub option_at: usize,
    /// Counts the conversations the pane has shown, so an answer for one before is known.
    pub serial: u64,
    /// Counts the choices of a mode and the server's answers to them: a read asked for before the last one is older.
    pub mode_clock: u64,
    /// What each call that says a mode was made with, by its lane.
    pub asked: BTreeMap<String, Asked>,
    /// What was pasted into the message being written.
    pub pasted: Vec<String>,
    /// Only typed source keys for documents explicitly selected for the next turn.
    pub documents: Vec<BTreeMap<String, String>>,
    /// What was pasted into the answer or the rejection being written.
    pub card_pasted: Vec<String>,
    /// The user was told what Auto-approve is, in this session.
    /// For which judges.
    pub auto_explained: Vec<String>,
    /// Another client chose a mode while this one's choice was on its way: the conversation is read after it.
    pub mode_heard: bool,
    /// Rows the transcript is scrolled up from its end.
    pub scroll: usize,
    pub thread: Thread,
    pub bootstrap: Option<Bootstrap>,
    /// The agent of the next new conversation.
    pub agent_id: String,
    client_id: String,
    sent: u64,
    /// The screen follows the agent (F10 › Follow turns it off).
    pub follow_off: bool,
    /// What follow still has to do once the screen asked for has come.
    pub queue: VecDeque<Follow>,
    /// A hand-off's form, whose Save takes the focus once the queue is done.
    pub handoff: Option<String>,
    /// A screen asked for by follow: its answer is not the user's navigation.
    pub follow_nav: bool,
    /// The agent a link asked for (`assistAgent`), opened once its page has come; and one that waits for the bootstrap,
    /// which says whether the user is offered it.
    pub link_agent: Option<String>,
    pub waiting_agent: Option<String>,
    /// Fields Assist filled and the value each was given: tagged "Assist" while they hold it.
    pub filled: BTreeMap<String, String>,
    /// The run whose events were asked for last.
    pub polling: String,
    /// The decider ticket the server gave after the user confirmed who they are (over `moqui tui --server`, where every
    /// request signs in by the key): the decisions carry it while it holds. Memory only.
    pub decider_ticket: Option<String>,
    /// The decision the server refused for want of that ticket, sent again once the user confirmed: its lane, call and
    /// parameters.
    pub decider_pending: Option<(String, String, BTreeMap<String, String>)>,
    /// The password of a confirmation in flight, sent again with the code when the account needs one.
    pub confirming: Option<Secret>,
}

/// A secret held a moment (a password between its prompt and the code's): its `Debug` never shows it.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Secret(pub String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(..)")
    }
}

static MADE: AtomicU64 = AtomicU64::new(0);

impl Assist {
    /// This client's id, made once per session: letters, digits and `-`.
    pub fn client_id(&mut self) -> String {
        if self.client_id.is_empty() {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| since.as_nanos());
            let n = MADE.fetch_add(1, Ordering::Relaxed);
            self.client_id = format!("tui-{:x}-{:x}-{n}", nanos & 0xffff_ffff_ffff, std::process::id());
        }
        self.client_id.clone()
    }

    /// The agent's name as the user knows it, from the bootstrap: for `assist` their own name for it (docs/ai/Assist.md
    /// "The assistant's name"); "Assist" before the bootstrap.
    pub fn agent_name(&self) -> String {
        self.agent_name_ref().to_string()
    }

    fn agent_name_ref(&self) -> &str {
        self.bootstrap
            .as_ref()
            .and_then(|boot| boot.agents.iter().find(|(id, _)| *id == self.agent_id))
            .map(|(_, name)| name.as_str())
            .filter(|name| !name.is_empty())
            .unwrap_or("Assist")
    }

    /// What the server says of this conversation, or of one to come with the agent picked, with the choice made for it.
    pub fn private(&self) -> private::Private {
        if !self.thread.conversation_id.is_empty() {
            return self.thread.private.clone().unwrap_or_default();
        }
        let to_come = self
            .bootstrap
            .as_ref()
            .and_then(|boot| boot.privates.get(&self.agent_id));
        let mut state = to_come.cloned().unwrap_or_default();
        state.on = self.thread.private_new && state.offered;
        state
    }

    /// Who judges in Auto-approve here.
    pub fn judge(&self) -> Option<&Judge> {
        let agent = if self.thread.agent_id.is_empty() {
            &self.agent_id
        } else {
            &self.thread.agent_id
        };
        self.bootstrap.as_ref()?.judges.get(agent)
    }

    /// Auto-approve was explained, with the model that judges here.
    pub fn explained(&mut self) {
        let judge = self.judge().map_or_else(String::new, |judge| judge.id.clone());
        self.auto_explained.push(judge);
    }

    pub fn is_explained(&self) -> bool {
        let judge = self.judge().map_or("", |judge| judge.id.as_str());
        self.auto_explained.iter().any(|id| id == judge)
    }

    /// The modes the user may choose: the conversation's, else the next one's agent's; empty when there is no choice.
    pub fn modes(&self) -> &[String] {
        let of_agent = || {
            let boot = self.bootstrap.as_ref()?;
            boot.modes.get(&self.agent_id).map(Vec::as_slice)
        };
        let modes = self.thread.modes.as_deref().or_else(of_agent).unwrap_or_default();
        if modes.len() > 1 {
            modes
        } else {
            &[]
        }
    }

    /// Nobody answers a new conversation: the agents the user is offered are opened by a link only, and none is.
    pub fn has_no_agent(&self) -> bool {
        self.agent_id.is_empty()
            && self.thread.conversation_id.is_empty()
            && self
                .bootstrap
                .as_ref()
                .is_some_and(|boot| boot.enabled && boot.agent_id.is_empty())
    }

    /// The conversation is with Assist, whose Plan is in plainer words.
    pub fn for_assist(&self) -> bool {
        let agent = if self.thread.agent_id.is_empty() {
            &self.agent_id
        } else {
            &self.thread.agent_id
        };
        agent.is_empty() || agent == "assist"
    }

    pub fn client_id_now(&self) -> &str {
        &self.client_id
    }

    /// A new message's id, unique with the client.
    pub fn message_id(&mut self) -> String {
        self.sent += 1;
        format!("{}-m{}", self.client_id(), self.sent)
    }

    pub fn follow_ctx(&self) -> state::Ctx<'_> {
        state::Ctx {
            client_id: &self.client_id,
            follow_on: !self.follow_off,
            agent_name: self.agent_name_ref(),
        }
    }

    /// The cards waiting: the run's approvals, then questions, then hand-offs, then each worker with its own.
    pub fn cards(&self) -> Vec<Card> {
        let thread = &self.thread;
        // of one worker, or of no worker that has a card
        let of = |worker: Option<&workers::Task>| -> Vec<Card> {
            let own = |run_id: &str| match worker {
                Some(task) => task.run_id == run_id,
                None => !thread.worker_of(run_id).is_some_and(workers::Task::is_open),
            };
            let approvals = thread.approvals.iter().enumerate();
            let approvals = approvals.filter(|(_, card)| own(&card.run_id));
            let questions = thread.questions.iter().enumerate();
            let questions = questions.filter(|(_, card)| own(&card.run_id));
            let approvals = approvals.map(|(at, _)| Card::Approval(at));
            approvals.chain(questions.map(|(at, _)| Card::Question(at))).collect()
        };
        let mut cards: Vec<Card> = of(None);
        cards.extend((0..thread.handoffs.len()).map(Card::Handoff));
        for (at, task) in thread.tasks.iter().enumerate().filter(|(_, task)| task.is_open()) {
            cards.push(Card::Worker(at));
            cards.extend(of(Some(task)));
        }
        cards
    }

    pub fn card(&self) -> Option<Card> {
        let cards = self.cards();
        cards.get(self.card_at.min(cards.len().saturating_sub(1))).copied()
    }

    /// Tab: the composer, the cards (when there are any), the transcript.
    pub fn cycle(&mut self, forward: bool) {
        let mut areas = vec![Area::Composer];
        if !self.cards().is_empty() {
            areas.push(Area::Cards);
        }
        areas.push(Area::Transcript);
        let at = areas.iter().position(|area| *area == self.area).unwrap_or(0);
        let len = areas.len();
        self.area = areas[if forward { (at + 1) % len } else { (at + len - 1) % len }];
        self.option_at = 0;
    }
}

/// The text of a failed `/assist/*` call: the server's `errors` from its `{errorCode, errors, code}` answer, else the
/// link's own words.
pub fn error_text(err: &LinkError) -> String {
    let said = err.to_string();
    let body = said.split_once(": ").map_or(said.as_str(), |(_, rest)| rest);
    serde_json::from_str::<serde_json::Value>(body.trim())
        .ok()
        .and_then(|json| {
            json.get("errors")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or(said)
}

/// The `code` of the server's refusal (`decider_ticket`, `conflict`), when the error carries one.
pub fn error_code(err: &LinkError) -> Option<String> {
    let said = err.to_string();
    let body = said.split_once(": ").map_or(said.as_str(), |(_, rest)| rest);
    serde_json::from_str::<serde_json::Value>(body.trim())
        .ok()?
        .get("code")?
        .as_str()
        .map(str::to_string)
}

/// A 200 answer that is an error all the same.
pub fn answered_error(value: &serde_json::Value) -> Option<String> {
    value.get("errorCode")?;
    Some(
        value
            .get("errors")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("Assist refused the call")
            .to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_for_want_of_a_decider_ticket_is_known_by_its_code() {
        let err = LinkError::Remote(
            r#"HTTP 403: {"errorCode": 403, "errors": "confirm your password", "code": "decider_ticket"}"#.into(),
        );
        assert_eq!(error_code(&err).as_deref(), Some("decider_ticket"));
        assert_eq!(error_code(&LinkError::Remote("HTTP 500: not json".into())), None);
    }

    #[test]
    fn the_servers_error_text_shows() {
        let err = LinkError::Remote(
            r#"HTTP 409: {"errorCode": 409, "errors": "The approval was decided already", "code": "conflict"}"#.into(),
        );
        assert_eq!(error_text(&err), "The approval was decided already");
        assert_eq!(
            error_text(&LinkError::Missing("/assist/x".into())),
            "no screen at /assist/x"
        );
        let mut assist = Assist::default();
        let first = assist.message_id();
        assert!(first.starts_with("tui-") && first.len() <= 100, "{first}");
        assert_ne!(first, assist.message_id());
        assert!(first.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-'));
    }
}
