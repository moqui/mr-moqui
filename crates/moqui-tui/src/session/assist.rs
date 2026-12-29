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

//! The session's side of the Assist pane (plans/archive/LLM-A2A-Assist.md 4.12): its keys, the `/assist/*` calls through the
//! JSON lane (docs/ai/Assist.md "The calls"), the stored events read after each sequence while a run works, and follow:
//! the agent's `ui.navigate`, `ui.fill`, `ui.dialog` and `ui.focus` applied to this session, and a hand-off's Save
//! focused. The reducer is [`crate::assist::state`].

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::{encode, shell, Intent, MenuAct, MenuEntry, Overlay, Prompt, PromptThen, Session, Timer};
use crate::assist::settings::Settings;
use crate::assist::state::{is_ended, Effect, Follow};
use crate::assist::{answered_error, error_text, Act, Area, Assist, Bootstrap, Card, Thread, NO_AGENT};
use crate::assist::{plan, tool, workers};
use crate::edit::{self, Edited, Limits};
use crate::forms;
use crate::keys::{Action, Key, KeyPress};
use crate::link::{LinkCall, LinkError};
use crate::model::Widget;
use crate::state::{AssistApproval, Confirm, ConfirmKind, Purpose, Then};

/// The events of a working run are read again this often.
const POLL_MILLIS: u64 = 1000;

impl Session {
    // ---- what the view reads ----

    pub fn assist(&self) -> &Assist {
        &self.assist
    }

    /// A field Assist filled that still holds what it was given: drawn with an "Assist" tag.
    pub fn assist_filled(&self, key: &str) -> bool {
        self.assist
            .filled
            .get(key)
            .is_some_and(|value| value == self.buffer(key))
    }

    /// This session's Assist client id (made on first use): the follow owner a turn's events are stamped with.
    pub fn assist_client(&mut self) -> String {
        self.assist.client_id()
    }

    /// The pane has the keys.
    pub fn assist_focused(&self) -> bool {
        self.assist.open && self.assist.focused
    }

    // ---- keys ----

    /// F2, Alt+A: show the pane and focus it; again, close it.
    pub(super) fn toggle_assist(&mut self) {
        if self.assist_focused() {
            self.assist.open = false;
            self.assist.focused = false;
            return;
        }
        self.assist.open = true;
        self.assist.focused = true;
        self.assist.area = Area::Composer;
        if self.assist.bootstrap.is_none() {
            self.assist_call("bootstrap", "bootstrap", "get", BTreeMap::new());
        }
    }

    /// Open the pane at `agent_id`, which a link to this page named: with that agent in a new conversation, or the one
    /// shown when nothing is in it and it is that agent's. What was typed stays, with the documents chosen for it, and
    /// nothing is sent. An agent the user is not offered is left alone, as is any while Assist is not available.
    fn open_assist_at(&mut self, agent_id: String) {
        let Some(boot) = &self.assist.bootstrap else {
            self.assist.waiting_agent = Some(agent_id);
            self.assist_call("bootstrap", "bootstrap", "get", BTreeMap::new());
            return;
        };
        if !boot.enabled || !boot.agents.iter().any(|(id, _)| *id == agent_id) {
            return;
        }
        let thread = &self.assist.thread;
        let is_empty = thread.conversation_id.is_empty() && thread.items.is_empty();
        if !is_empty || self.assist.agent_id != agent_id {
            let documents = if is_empty {
                std::mem::take(&mut self.assist.documents)
            } else {
                Vec::new()
            };
            self.run_assist_act(Act::PickAgent(agent_id));
            self.assist.documents = documents;
        }
        self.assist.open = true;
        self.assist.focused = true;
        self.assist.area = Area::Composer;
    }

    /// Alt+X: stop the active run; the text so far is kept.
    pub(super) fn assist_stop(&mut self) {
        let Some(run_id) = self.assist.thread.active_run.clone() else {
            self.set_message("Assist is not running.".to_string(), false);
            return;
        };
        self.assist_call(
            "cancel",
            "cancel",
            "post",
            BTreeMap::from([("runId".to_string(), run_id)]),
        );
    }

    /// A key while the pane has the focus. Esc gives the keys back to the screen.
    pub(super) fn assist_key(&mut self, press: &KeyPress) -> bool {
        if !self.assist_focused() {
            return false;
        }
        let area = self.assist.area;
        match &press.key {
            Key::Escape | Key::F(12) => {
                self.assist.focused = false;
                return true;
            }
            Key::Tab => {
                self.assist.cycle(true);
                return true;
            }
            // in the composer it is the mode's, for an agent that has modes; Tab goes on as before
            Key::BackTab if area == Area::Composer && !self.assist.modes().is_empty() => {
                self.next_mode();
                return true;
            }
            Key::BackTab => {
                self.assist.cycle(false);
                return true;
            }
            Key::F(10) => {
                self.assist_menu();
                return true;
            }
            Key::F(4) if area == Area::Composer => {
                self.overlays.push(Overlay::Prompt(Prompt {
                    title: "Message · Enter is a new line, Alt+Enter sends".to_string(),
                    text: std::mem::take(&mut self.assist.composer),
                    then: PromptThen::AssistText,
                }));
                self.assist.cursor = 0;
                return true;
            }
            // a worker's thread is there to be read: Enter goes back to where it was opened
            Key::Enter if area == Area::Composer && self.assist.thread.opened_from.is_some() => {
                self.worker_back();
                return true;
            }
            Key::Char('s') if area == Area::Cards && press.is_plain() => {
                if let Some(Card::Worker(at)) = self.assist.card() {
                    let task = &self.assist.thread.tasks[at];
                    let run_id = task.working.then(|| task.run_id.clone());
                    if let Some(run_id) = run_id {
                        self.run_assist_act(Act::StopWorker(run_id));
                    }
                }
                return true;
            }
            Key::Char('o') if matches!((area, self.assist.card()), (Area::Cards, Some(Card::Worker(_)))) => {
                if let Some(Card::Worker(at)) = self.assist.card() {
                    let id = self.assist.thread.tasks[at].conversation_id.clone();
                    self.run_assist_act(Act::Open(id));
                }
                return true;
            }
            Key::Enter if area == Area::Composer => {
                let text = std::mem::take(&mut self.assist.composer);
                self.assist.cursor = 0;
                self.assist_send(&text);
                return true;
            }
            Key::Enter if area == Area::Cards => {
                self.card_enter();
                return true;
            }
            Key::Up | Key::Down if area == Area::Cards => {
                let last = self.assist.cards().len().saturating_sub(1);
                let at = self.assist.card_at.min(last);
                self.assist.card_at = if press.key == Key::Up {
                    at.saturating_sub(1)
                } else {
                    (at + 1).min(last)
                };
                return true;
            }
            Key::Up | Key::Down | Key::PageUp | Key::PageDown if area == Area::Transcript => {
                let step = if matches!(press.key, Key::PageUp | Key::PageDown) {
                    10
                } else {
                    1
                };
                self.assist.scroll = if matches!(press.key, Key::Up | Key::PageUp) {
                    self.assist.scroll.saturating_add(step)
                } else {
                    self.assist.scroll.saturating_sub(step)
                };
                return true;
            }
            Key::Char('o') if area != Area::Composer && press.is_plain() => {
                self.open_canvas();
                return true;
            }
            _ => {}
        }
        if area == Area::Composer && self.assist.thread.opened_from.is_none() {
            let (mut text, mut cursor) = (std::mem::take(&mut self.assist.composer), self.assist.cursor);
            let edited = edit::apply(&mut text, &mut cursor, press, &Limits::default());
            self.assist.composer = text;
            self.assist.cursor = cursor;
            if edited != Edited::No {
                return true;
            }
        }
        if let Some(action) = self.keys.action(press) {
            if matches!(
                action,
                Action::Assist
                    | Action::AssistStop
                    | Action::Quit
                    | Action::Redraw
                    | Action::Help
                    | Action::Log
                    | Action::Messages
                    | Action::Mouse
            ) {
                self.act(action);
            }
        }
        true
    }

    /// Enter on a card: an approval opens its confirmation, a question its options, a hand-off goes to its form.
    fn card_enter(&mut self) {
        match self.assist.card() {
            Some(Card::Approval(at)) => {
                let card = self.assist.thread.approvals[at].clone();
                let mut lines = vec![card.summary.clone()];
                if !card.hidden.is_empty() {
                    lines.push(format!("! {}", card.hidden));
                }
                if !card.auto.is_empty() {
                    lines.extend(crate::layout::wrap(
                        &format!("Auto-approve asks you: {}", card.auto),
                        72,
                    ));
                }
                let plan = card.plan.as_ref().map(|plan| {
                    lines.push(plan.count());
                    plan::choices(
                        self.assist.for_assist(),
                        plan.next.iter().any(|mode| mode == plan::AUTO),
                    )
                });
                let changes = if plan.is_some() { &[][..] } else { &card.changes[..] };
                let shown = (self.path(), self.parameters());
                let agent = self.assist.agent_name();
                // the box wraps them
                let (told, details) = tool::card_lines(card.tool.as_ref(), changes, &agent, shown);
                lines.extend(told);
                self.enter_is_held();
                self.overlays.push(Overlay::Confirm(Confirm {
                    kind: ConfirmKind::Approval(AssistApproval {
                        approval_id: card.approval_id,
                        lines,
                        can_edit: card.can_edit,
                        plan,
                        details,
                    }),
                    then: Then::Nothing,
                    at: 0,
                    from: 0,
                    seen: 0,
                }));
            }
            Some(Card::Question(at)) => {
                let card = self.assist.thread.questions[at].clone();
                let mut items: Vec<MenuEntry> = card
                    .options
                    .iter()
                    .map(|(label, recommended)| MenuEntry {
                        label: if *recommended {
                            format!("{label} (recommended)")
                        } else {
                            label.clone()
                        },
                        act: MenuAct::Assist(Act::Answer {
                            run_id: card.run_id.clone(),
                            question_id: card.question_id.clone(),
                            choice: label.clone(),
                        }),
                    })
                    .collect();
                if card.free_text || items.is_empty() {
                    items.push(MenuEntry {
                        label: "Other: type an answer".to_string(),
                        act: MenuAct::Assist(Act::AnswerText {
                            run_id: card.run_id,
                            question_id: card.question_id,
                        }),
                    });
                }
                self.open_menu(&card.text, items);
            }
            Some(Card::Worker(at)) => {
                let task = self.assist.thread.tasks[at].clone();
                if let Some(answer) = task.answer {
                    // it opens on the choice that sends nothing
                    let done = workers::CHOICES.iter().position(|choice| *choice == workers::DONE);
                    self.enter_is_held();
                    self.overlays.push(Overlay::Confirm(Confirm {
                        kind: ConfirmKind::Answer(answer),
                        then: Then::Nothing,
                        at: done.unwrap_or(0),
                        from: 0,
                        seen: 0,
                    }));
                    return;
                }
                let items = [
                    ("Open its thread", Act::Open(task.conversation_id)),
                    ("Stop", Act::StopWorker(task.run_id)),
                ];
                let items = items.into_iter().map(|(label, act)| MenuEntry {
                    label: label.to_string(),
                    act: MenuAct::Assist(act),
                });
                self.open_menu(&task.title, items.collect());
            }
            Some(Card::Handoff(at)) => {
                let card = self.assist.thread.handoffs[at].clone();
                let path = crate::assist::state::safe_path(&card.path).unwrap_or_default();
                if path.is_empty() || path == self.path() {
                    self.focus_save(&card.form);
                } else {
                    self.assist.handoff = Some(card.form);
                    self.follow_url(&path);
                }
            }
            None => {}
        }
    }

    /// `o` in the pane: the conversation's canvas in the browser (`?assist=`).
    fn open_canvas(&mut self) {
        let id = self.assist.thread.conversation_id.clone();
        if self.assist.thread.canvas.is_none() || id.is_empty() {
            self.set_message("This conversation has no canvas.".to_string(), false);
            return;
        }
        let url = self.location_url();
        let url = format!(
            "{url}{}assist={}",
            if url.contains('?') { '&' } else { '?' },
            encode(&id)
        );
        self.set_message(format!("Open in browser: {url}"), false);
        self.open = Some(url);
    }

    /// F10 in the pane: New, History, Tasks, Agent, Follow and Settings.
    fn assist_menu(&mut self) {
        let follow = if self.assist.follow_off {
            "Follow: off (turn on)"
        } else {
            "Follow: on (turn off)"
        };
        let items = [
            ("New conversation", Act::New),
            ("History", Act::History),
            ("Tasks", Act::Tasks),
            ("Agent", Act::Agent),
            (follow, Act::Follow),
            ("Mode", Act::Modes),
            ("Private", Act::Privacy),
            ("Settings", Act::Settings),
        ]
        .into_iter()
        .filter(|(_, act)| match act {
            Act::Modes => !self.assist.modes().is_empty(),
            Act::Privacy => self.assist.private().offered,
            _ => true,
        })
        .map(|(label, act)| MenuEntry {
            label: label.to_string(),
            act: MenuAct::Assist(act),
        })
        .collect();
        self.open_menu("Assist", items);
    }

    pub(super) fn run_assist_act(&mut self, act: Act) {
        match act {
            Act::New => {
                let version = self.assist.thread.context_version;
                self.assist.thread = Thread::default();
                self.assist.thread.context_version = version;
                self.assist.serial += 1;
                self.assist.queue.clear();
                self.assist.documents.clear();
                self.timers.remove(&Timer::Assist);
                self.assist.focused = true;
                self.assist.area = Area::Composer;
            }
            Act::Document(source) => self.toggle_document(source),
            Act::History => self.assist_call(
                "conversations",
                "conversations",
                "get",
                BTreeMap::from([("pageSize".to_string(), "15".to_string())]),
            ),
            Act::Tasks => self.assist_call("tasks", "tasks", "get", BTreeMap::new()),
            Act::Agent => {
                let current = if self.assist.thread.agent_id.is_empty() {
                    &self.assist.agent_id
                } else {
                    &self.assist.thread.agent_id
                };
                let agents: Vec<(String, String)> = self
                    .assist
                    .bootstrap
                    .iter()
                    .flat_map(|boot| {
                        boot.agents
                            .iter()
                            .filter(move |(id, _)| id == current || !boot.unlisted.contains(id))
                    })
                    .cloned()
                    .collect();
                let items = agents
                    .into_iter()
                    .map(|(id, name)| MenuEntry {
                        label: if name.is_empty() { id.clone() } else { name },
                        act: MenuAct::Assist(Act::PickAgent(id)),
                    })
                    .collect();
                self.open_menu("Agent", items);
            }
            Act::PickAgent(id) => {
                self.assist.agent_id = id;
                self.run_assist_act(Act::New);
            }
            Act::Follow => {
                self.assist.follow_off = !self.assist.follow_off;
                let id = self.assist.thread.conversation_id.clone();
                if !id.is_empty() {
                    let mut params = self.assist_ids();
                    params.insert("conversationId".to_string(), id);
                    if self.assist.follow_off {
                        params.insert("release".to_string(), "true".to_string());
                    }
                    self.assist_call("follow", "follow", "post", params);
                }
                let name = self.assist.agent_name();
                let text = if self.assist.follow_off {
                    format!("Follow off: {name}'s screens show as notes.")
                } else {
                    format!("Follow on: the screen follows {name}.")
                };
                self.set_message(text, false);
            }
            Act::Modes => self.modes_menu(),
            Act::Mode(mode) => self.choose_mode(&mode),
            Act::Privacy => self.private_menu(),
            Act::Private(on) => self.choose_private(on),
            Act::Settings => {
                self.overlays
                    .push(Overlay::AssistSettings(Box::new(Settings::loading())));
                self.read_settings();
            }
            Act::Open(id) => self.read_conversation(&id),
            Act::StopWorker(run_id) => {
                let params = BTreeMap::from([("runId".to_string(), run_id.clone())]);
                self.assist_call(&format!("stopWorker:{run_id}"), "cancel", "post", params);
            }
            Act::Answer {
                run_id,
                question_id,
                choice,
            } => {
                let params = BTreeMap::from([
                    ("runId".to_string(), run_id),
                    ("questionId".to_string(), question_id),
                    ("choice".to_string(), choice),
                ]);
                self.assist_call("answer", "answer", "post", params);
            }
            Act::AnswerText { run_id, question_id } => self.overlays.push(Overlay::Prompt(Prompt {
                title: "Your answer".to_string(),
                text: String::new(),
                then: PromptThen::AssistAnswer { run_id, question_id },
            })),
        }
    }

    /// The pane's prompts: a message of several lines, a rejection's feedback, a question's answer.
    pub(super) fn assist_prompt_key(&mut self, mut prompt: Prompt, press: &KeyPress) {
        let multiline = matches!(prompt.then, PromptThen::AssistText | PromptThen::WorkerAnswer { .. });
        let send = match &press.key {
            Key::Escape | Key::F(12) => {
                if prompt.then == PromptThen::AssistText {
                    self.assist.cursor = prompt.text.chars().count();
                    self.assist.composer = prompt.text;
                }
                self.assist.card_pasted.clear();
                return;
            }
            Key::Enter => !multiline || press.alt || press.ctrl,
            Key::Char('s') => press.ctrl,
            _ => false,
        };
        if !send {
            let end = prompt.text.chars().count();
            let mut cursor = match prompt.then {
                PromptThen::WorkerAnswer { cursor, .. } => cursor,
                _ => end,
            };
            let limits = Limits {
                multiline,
                ..Limits::default()
            };
            let (line, times) = match &press.key {
                Key::PageUp => (Some(Key::Up), 10),
                Key::PageDown => (Some(Key::Down), 10),
                _ => (None, 1),
            };
            let press = line.map_or_else(|| press.clone(), KeyPress::plain);
            for _ in 0..times {
                edit::apply(&mut prompt.text, &mut cursor, &press, &limits);
            }
            if let PromptThen::WorkerAnswer { cursor: at, .. } = &mut prompt.then {
                *at = cursor;
            }
            self.overlays.push(Overlay::Prompt(prompt));
            return;
        }
        if let PromptThen::WorkerAnswer { answer, .. } = &prompt.then {
            let text = prompt.text.trim();
            if text.is_empty() || text == answer.trim() {
                self.set_message(
                    "Change the text first; Send it sends the answer as it is.".to_string(),
                    true,
                );
                self.overlays.push(Overlay::Prompt(prompt));
                return;
            }
        }
        // a password is sent as it was typed
        if prompt.then == PromptThen::AssistConfirm {
            let password = prompt.text;
            let params = BTreeMap::from([("password".to_string(), password.clone())]);
            self.assist_call("deciderTicket", "deciderTicket", "post", params);
            self.assist.confirming = Some(crate::assist::Secret(password));
            return;
        }
        let text = prompt.text.trim().to_string();
        match prompt.then {
            PromptThen::AssistText => self.assist_send(&text),
            PromptThen::WorkerAnswer { task_id, shown, .. } => self.send_answer(&task_id, "edit", &shown, Some(text)),
            PromptThen::AssistReject(approval_id) => {
                let mut params = self.assist_ids();
                params.extend([
                    ("approvalId".to_string(), approval_id.clone()),
                    ("decision".to_string(), "reject".to_string()),
                    ("feedback".to_string(), text),
                ]);
                params.extend(self.pasted_in_card());
                self.assist_call(&format!("decide:{approval_id}"), "decide", "post", params);
            }
            PromptThen::AssistAnswer { run_id, question_id } => {
                let mut params = BTreeMap::from([
                    ("runId".to_string(), run_id),
                    ("questionId".to_string(), question_id),
                    ("text".to_string(), text),
                ]);
                params.extend(self.pasted_in_card());
                self.assist_call("answer", "answer", "post", params);
            }
            PromptThen::AssistCode(password) => {
                let params = BTreeMap::from([("password".to_string(), password.0.clone()), ("code".to_string(), text)]);
                self.assist_call("deciderTicket", "deciderTicket", "post", params);
                self.assist.confirming = Some(password);
            }
            PromptThen::AssistName => {
                let mut params = BTreeMap::from([
                    ("kind".to_string(), "name".to_string()),
                    ("value".to_string(), text),
                    ("surface".to_string(), "tui".to_string()),
                ]);
                if let Some(agent_id) = self.settings_overlay().map(|settings| settings.agent_id.clone()) {
                    if !agent_id.is_empty() {
                        params.insert("agentId".to_string(), agent_id);
                    }
                }
                self.assist_call("settings:post:name:", "settings", "post", params);
            }
            PromptThen::AssistTurns => {
                let mut params = BTreeMap::from([
                    ("kind".to_string(), "turns".to_string()),
                    ("value".to_string(), text.trim().to_string()),
                    ("surface".to_string(), "tui".to_string()),
                ]);
                if let Some(agent_id) = self.settings_overlay().map(|settings| settings.agent_id.clone()) {
                    if !agent_id.is_empty() {
                        params.insert("agentId".to_string(), agent_id);
                    }
                }
                self.assist_call("settings:post:turns:", "settings", "post", params);
            }
            PromptThen::AssistConfirm | PromptThen::SaveFind(_) => {}
        }
    }

    /// The approval's confirmation answered: Approve, Edit in screen (a hand-off to this screen), or Reject, which asks
    /// for what Assist should do instead.
    pub(super) fn assist_decide(&mut self, approval_id: &str, choice: &str) {
        let decision = match choice {
            "Approve" => "approve",
            _ if plan::approves_with(choice).is_some() => "approve",
            "Edit in screen" => "edit",
            "Reject" | plan::KEEP_PLANNING => {
                self.overlays.push(Overlay::Prompt(Prompt {
                    title: if choice == plan::KEEP_PLANNING {
                        "Keep planning: what should change in the plan?".to_string()
                    } else {
                        format!("Reject: what should {} do instead?", self.assist.agent_name())
                    },
                    text: String::new(),
                    then: PromptThen::AssistReject(approval_id.to_string()),
                }));
                return;
            }
            _ => return,
        };
        if choice == plan::APPROVE_AUTO && !self.explained(plan::AUTO, Then::AssistPlanAuto(approval_id.to_string())) {
            return;
        }
        let mut params = self.assist_ids();
        params.insert("approvalId".to_string(), approval_id.to_string());
        params.insert("decision".to_string(), decision.to_string());
        if let Some(mode) = plan::approves_with(choice) {
            params.insert("mode".to_string(), mode.to_string());
        }
        self.assist_call(&format!("decide:{approval_id}"), "decide", "post", params);
    }

    /// The user's choice for a worker's answer: all of it, a text of theirs begun from it, or that it is done; or its thread.
    pub(super) fn worker_decide(&mut self, answer: &workers::Answer, choice: &str) {
        match choice {
            workers::SEND => self.send_answer(&answer.task_id, "send", &answer.shown, None),
            workers::DONE => self.send_answer(&answer.task_id, "done", &answer.shown, None),
            workers::EDIT => self.overlays.push(Overlay::Prompt(Prompt {
                title: format!("What {} gets in its place", answer.manager),
                text: answer.draft.clone(),
                then: PromptThen::WorkerAnswer {
                    task_id: answer.task_id.clone(),
                    shown: answer.shown.clone(),
                    answer: answer.text.clone(),
                    cursor: answer.draft.chars().count(),
                },
            })),
            workers::OPEN => {
                let task = self
                    .assist
                    .thread
                    .tasks
                    .iter()
                    .find(|task| task.task_id == answer.task_id);
                if let Some(id) = task.map(|task| task.conversation_id.clone()) {
                    self.run_assist_act(Act::Open(id));
                }
            }
            _ => {}
        }
    }

    fn send_answer(&mut self, task_id: &str, sent: &str, shown: &str, text: Option<String>) {
        let mut params = self.assist_ids();
        params.extend([
            ("taskId".to_string(), task_id.to_string()),
            ("as".to_string(), sent.to_string()),
            ("shown".to_string(), shown.to_string()),
        ]);
        params.extend(text.map(|text| ("text".to_string(), text)));
        self.assist_call(&format!("taskAnswer:{task_id}"), "taskAnswer", "post", params);
    }

    /// From a worker's thread to the conversation it was opened from.
    fn worker_back(&mut self) {
        if let Some((id, _)) = self.assist.thread.opened_from.clone() {
            self.run_assist_act(Act::Open(id));
        }
    }

    /// A key in Assist settings: Space turns the row at on or off (posted at once), Tab and Shift+Tab (or Right and
    /// Left) go between the lists, Up and Down between the rows, what is typed filters the list, Esc closes.
    pub(super) fn assist_settings_key(&mut self, mut settings: Settings, press: &KeyPress) {
        self.overlays.pop();
        // General's name row: Enter or Space edits it in a prompt over the overlay
        if matches!(press.key, Key::Enter | Key::Char(' ')) {
            if let Some(turns) = settings.turns_at() {
                let default = settings.turns.map_or(0, |(_, default)| default);
                self.overlays.push(Overlay::AssistSettings(Box::new(settings)));
                self.overlays.push(Overlay::Prompt(Prompt {
                    title: format!("Turns allowed (empty: the default, {default})"),
                    text: turns,
                    then: PromptThen::AssistTurns,
                }));
                return;
            }
            if let Some(name) = settings.name_at() {
                let default = settings
                    .name
                    .as_ref()
                    .map_or("Assist", |(_, default)| default.as_str())
                    .to_string();
                self.overlays.push(Overlay::AssistSettings(Box::new(settings)));
                self.overlays.push(Overlay::Prompt(Prompt {
                    title: format!("Your assistant's name (empty: {default})"),
                    text: name,
                    then: PromptThen::AssistName,
                }));
                return;
            }
        }
        match &press.key {
            Key::Escape | Key::F(12) => return,
            Key::Tab | Key::Right => settings.next_tab(true),
            Key::BackTab | Key::Left => settings.next_tab(false),
            Key::Up => settings.move_by(-1),
            Key::Down => settings.move_by(1),
            Key::PageUp => settings.move_by(-10),
            Key::PageDown => settings.move_by(10),
            Key::Backspace => settings.type_filter(None),
            // each row's change on a lane of its own, so quick toggles of several rows all go; the lists are read again
            // once none is in flight
            Key::Char(' ') => match settings.toggle() {
                Some(("memory", params)) => self.assist_call("memory:settings", "memory", "post", params),
                Some((call, params)) => {
                    let lane = format!(
                        "settings:post:{}:{}",
                        params.get("kind").map_or("", String::as_str),
                        params.get("id").map_or("", String::as_str)
                    );
                    self.assist_call(&lane, call, "post", params);
                }
                None => self.set_message("This one cannot be turned off.".to_string(), false),
            },
            Key::Char(ch) if press.is_plain() && !settings.tab().kind.is_empty() => settings.type_filter(Some(*ch)),
            _ => {}
        }
        self.overlays.push(Overlay::AssistSettings(Box::new(settings)));
    }

    /// `GET settings` for the agent of the pane's conversation.
    fn read_settings(&mut self) {
        let agent = if self.assist.agent_id.is_empty() {
            self.assist
                .bootstrap
                .as_ref()
                .map(|boot| boot.agent_id.clone())
                .unwrap_or_default()
        } else {
            self.assist.agent_id.clone()
        };
        let mut params = BTreeMap::from([("surface".to_string(), "tui".to_string())]);
        if !agent.is_empty() {
            params.insert("agentId".to_string(), agent);
        }
        self.assist_call("settings", "settings", "get", params);
    }

    /// The settings overlay, when it is open.
    fn settings_overlay(&mut self) -> Option<&mut Settings> {
        self.overlays.iter_mut().rev().find_map(|overlay| match overlay {
            Overlay::AssistSettings(settings) => Some(settings.as_mut()),
            _ => None,
        })
    }

    /// Whether a change of the settings is in flight or waits to be sent: on its row's lane, or the memory row's. Read
    /// from the lanes, so an answer a newer change of the same row superseded leaves nothing counted.
    fn settings_posting(&self) -> bool {
        self.lanes.any_waiting(|purpose| {
            matches!(purpose, Purpose::Assist(lane) if lane.starts_with("settings:post") || lane == "memory:settings")
        })
    }

    /// The lists `GET settings` answered: into the overlay, unless a change is still in flight (its read follows).
    fn take_settings(&mut self, value: &Value) {
        if self.settings_posting() {
            return;
        }
        if let Some(settings) = self.settings_overlay() {
            settings.take(value);
        }
    }

    /// The user's name for Assist a settings answer gives (`general.name`), as the `assist` agent's in the bootstrap, so
    /// the pane shows it at once.
    fn take_assist_name(&mut self, value: &Value) {
        let Some(name) = value.get("general").and_then(|general| general.get("name")) else {
            return;
        };
        let shown = [name.get("value"), name.get("default")]
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .find(|text| !text.is_empty())
            .unwrap_or("Assist")
            .to_string();
        if let Some(boot) = self.assist.bootstrap.as_mut() {
            for (id, agent_name) in &mut boot.agents {
                if id == "assist" {
                    agent_name.clone_from(&shown);
                }
            }
        }
    }

    /// A change answered (or refused): once none is in flight, the lists are read again, as the server has them after
    /// all of them.
    fn settings_posted(&mut self) {
        if self.settings_overlay().is_some() && !self.settings_posting() {
            self.read_settings();
        }
    }

    // ---- the calls ----

    pub(super) fn assist_call(
        &mut self,
        lane: &str,
        call: &str,
        method: &str,
        mut parameters: BTreeMap<String, String>,
    ) {
        // a decision carries the decider ticket while one holds, and is kept to send again should it be refused for
        // want of one (over `moqui tui --server`, plans/archive/LLM-A2A-Assist2.md AS18)
        // likewise what turns on Auto-approve, and with a ticket a message and an answer are the user's own words there
        let decides = matches!(
            call,
            "decide" | "taskAnswer" | "allowOnce" | "takeBack" | "submitted" | "returnHandoff"
        ) || (matches!(call, "mode" | "turn")
            && parameters.get("mode").is_some_and(|mode| mode == plan::AUTO));
        if decides || matches!(call, "turn" | "answer") {
            if let Some(ticket) = &self.assist.decider_ticket {
                parameters.insert("deciderTicket".to_string(), ticket.clone());
            }
        }
        if decides {
            self.assist.decider_pending = Some((lane.to_string(), call.to_string(), parameters.clone()));
        }
        self.lanes.push(
            Purpose::Assist(lane.to_string()),
            LinkCall::Json {
                url: format!("/assist/{call}"),
                method: method.to_string(),
                parameters,
            },
        );
    }

    /// `deciderTicket` answered: the code's prompt when the account needs one, else the ticket kept and the refused
    /// decision sent again.
    fn decider_confirmed(&mut self, value: &Value) {
        let password = self.assist.confirming.take();
        if value.get("codeNeeded").and_then(Value::as_bool) == Some(true) {
            let title = value
                .get("codeText")
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
                .unwrap_or("The code of your second factor")
                .to_string();
            self.overlays.push(Overlay::Prompt(Prompt {
                title,
                text: String::new(),
                then: PromptThen::AssistCode(password.unwrap_or_default()),
            }));
            return;
        }
        let ticket = value
            .get("ticket")
            .and_then(Value::as_str)
            .filter(|ticket| !ticket.is_empty());
        // a terminal's own session keeps the sign-in itself, with no ticket
        if ticket.is_none() && value.get("confirmed").and_then(Value::as_bool) != Some(true) {
            self.assist.decider_pending = None;
            self.set_message("The server gave no confirmation".to_string(), true);
            return;
        }
        self.assist.decider_ticket = ticket.map(str::to_string);
        if let Some((lane, call, mut parameters)) = self.assist.decider_pending.take() {
            parameters.remove("deciderTicket");
            self.assist_call(&lane, &call, "post", parameters);
        }
    }

    /// The client's id and page version, which every turn, follow, context and decision carries.
    pub(super) fn assist_ids(&mut self) -> BTreeMap<String, String> {
        BTreeMap::from([
            ("clientId".to_string(), self.assist.client_id()),
            (
                "contextVersion".to_string(),
                self.assist.thread.context_version.to_string(),
            ),
        ])
    }

    /// The screen as the turn's `state`, as JSON text: its path, parameters and title, its record and what it shows (the
    /// `context` element). The terminal draws no component of its own, so it has no live state of one.
    pub(super) fn page_state(&self) -> String {
        let mut state = serde_json::json!({"path": self.path(), "parameters": self.parameters(), "title": self.model().screen.title});
        if let Some((entity, id, label)) = self.screen_record() {
            state["record"] = serde_json::json!({"entityName": entity, "id": id, "label": label});
        }
        let shown = self.screen_state();
        if !shown.is_empty() {
            state["state"] = serde_json::json!(shown);
        }
        state.to_string()
    }

    pub(super) fn read_conversation(&mut self, id: &str) {
        let mut params = BTreeMap::from([("conversationId".to_string(), id.to_string())]);
        params.insert("clientId".to_string(), self.assist.client_id());
        self.asked("conversation", None);
        self.assist_call("conversation", "conversation", "get", params);
    }

    /// Send a message: a new conversation's first, or the next of this one (queued while its run works).
    pub(super) fn assist_send(&mut self, text: &str) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        if let Some(command) = plan::Command::of(text) {
            self.run_command(command);
            return;
        }
        let max = self.assist.bootstrap.as_ref().map_or(64000, |boot| boot.max_chars);
        if text.chars().count() > max {
            self.assist.composer = text.to_string();
            self.set_message(format!("A message holds at most {max} characters."), true);
            return;
        }
        if self.assist.has_no_agent() {
            self.assist.composer = text.to_string();
            self.assist.cursor = text.chars().count();
            self.set_message(NO_AGENT.to_string(), true);
            return;
        }
        let message_id = self.assist.message_id();
        self.assist.thread.outgoing(&message_id, text);
        self.assist.scroll = 0;
        let mut params = self.assist_ids();
        params.extend([
            ("text".to_string(), text.to_string()),
            ("clientMessageId".to_string(), message_id.clone()),
            ("surface".to_string(), "tui".to_string()),
            ("state".to_string(), self.page_state()),
            // written in the composer here, but for what was pasted into it
            ("typed".to_string(), "true".to_string()),
        ]);
        let documents = std::mem::take(&mut self.assist.documents);
        if !documents.is_empty() {
            params.insert("documents".to_string(), serde_json::json!(documents).to_string());
        }
        let pasted: Vec<String> = std::mem::take(&mut self.assist.pasted);
        if !pasted.is_empty() {
            params.insert("pasted".to_string(), serde_json::json!(pasted).to_string());
        }
        // a mode chosen before the first message goes with it, and /plan's with its text
        let carried = self
            .assist
            .thread
            .mode_untold()
            .then(|| self.assist.thread.mode().to_string());
        let told = carried.map(|mode| {
            params.insert("mode".to_string(), mode.clone());
            std::mem::replace(&mut self.assist.thread.mode_told, mode)
        });
        self.asked(&format!("turn:{message_id}"), told);
        let conversation = self.assist.thread.conversation_id.clone();
        if conversation.is_empty() {
            let agent = if self.assist.agent_id.is_empty() {
                self.assist
                    .bootstrap
                    .as_ref()
                    .map_or_else(|| "assist".to_string(), |boot| boot.agent_id.clone())
            } else {
                self.assist.agent_id.clone()
            };
            params.insert("agentId".to_string(), agent);
            self.private_goes_with(&mut params);
        } else {
            params.insert("conversationId".to_string(), conversation);
            // refused when the conversation is in another mode than the one shown here
            if !params.contains_key("mode") {
                params.insert("shownMode".to_string(), self.assist.thread.mode().to_string());
            }
        }
        self.assist_call(&format!("turn:{message_id}"), "turn", "post", params);
    }

    /// Read the active run's stored events after the last one applied: on the timer while it works, at once after a
    /// decision, an answer or a push (`force`, even while it waits).
    pub(super) fn assist_poll(&mut self, force: bool) {
        self.timers.remove(&Timer::Assist);
        let Some(run) = self.assist.thread.active().cloned() else {
            return;
        };
        if run.waits_for_user() && !force {
            return;
        }
        let after = self.assist.thread.seq.get(&run.run_id).copied().unwrap_or(0);
        self.assist.polling = run.run_id.clone();
        self.assist_call(
            "events",
            "events",
            "get",
            BTreeMap::from([
                ("runId".to_string(), run.run_id),
                ("after".to_string(), after.to_string()),
            ]),
        );
    }

    fn poll_later(&mut self) {
        let waits = self
            .assist
            .thread
            .active()
            .is_some_and(|run| !run.waits_for_user() && !is_ended(&run.state));
        if waits && !self.lanes.busy(&Purpose::Assist("events".to_string())) {
            self.set_timer(Timer::Assist, Instant::now() + Duration::from_millis(POLL_MILLIS));
        }
    }

    pub(super) fn assist_reply(&mut self, lane: &str, result: Result<Value, LinkError>) {
        let result_code = result.as_ref().err().and_then(crate::assist::error_code);
        let value = match result
            .map_err(|err| error_text(&err))
            .and_then(|value| match answered_error(&value) {
                Some(error) => Err(error),
                None => Ok(value),
            }) {
            Ok(value) => value,
            Err(error) => {
                let call = lane.split(':').next().unwrap_or(lane);
                if matches!(
                    call,
                    "decide"
                        | "taskAnswer"
                        | "allowOnce"
                        | "takeBack"
                        | "submitted"
                        | "returnHandoff"
                        | "mode"
                        | "turn"
                ) && result_code.as_deref() == Some("decider_ticket")
                {
                    // the key this terminal signs in by is a program's: the user confirms who they are once; and what
                    // asks for a recent sign-in asks any terminal
                    self.assist.decider_ticket = None;
                    self.overlays.push(Overlay::Prompt(Prompt {
                        title: "Confirm your password to decide here".to_string(),
                        text: String::new(),
                        then: PromptThen::AssistConfirm,
                    }));
                    return;
                }
                if call == "deciderTicket" {
                    self.assist.confirming = None;
                    self.assist.decider_pending = None;
                }
                if let Some(message_id) = lane.strip_prefix("turn:") {
                    self.assist.thread.turn_failed(message_id, &error);
                    self.turn_not_taken(lane);
                }
                if result_code.as_deref() == Some("mode_changed") {
                    let id = self.assist.thread.conversation_id.clone();
                    self.read_conversation(&id);
                }
                if call == "mode" {
                    self.mode_refused(lane);
                }
                // decided elsewhere meanwhile, or out of time: the card says which
                if matches!(call, "taskAnswer" | "stopWorker") {
                    let id = self.assist.thread.conversation_id.clone();
                    self.read_conversation(&id);
                }
                if lane == "bootstrap" {
                    self.assist.waiting_agent = None;
                    self.assist.bootstrap = Some(Bootstrap {
                        reason: format!("Assist is not available: {error}"),
                        ..Bootstrap::default()
                    });
                    self.set_message(format!("Assist is not available: {error}"), true);
                } else if lane == "events" {
                    // The poll goes on: one failed read is not the end of the run.
                    self.poll_later();
                } else if lane.starts_with("settings:post") || lane == "memory:settings" {
                    // the change shown at once goes back as the server has it
                    self.set_message(format!("Not changed: {error}"), true);
                    self.settings_posted();
                } else {
                    self.set_message(error, true);
                }
                return;
            }
        };
        let client = self.assist.client_id();
        let call = lane.split(':').next().unwrap_or(lane);
        if call == "deciderTicket" {
            self.decider_confirmed(&value);
            return;
        }
        if matches!(
            call,
            "decide" | "taskAnswer" | "allowOnce" | "takeBack" | "submitted" | "returnHandoff" | "mode" | "turn"
        ) {
            let own = self.assist.decider_pending.as_ref().is_some_and(|(of, ..)| of == lane);
            let decided = if own { self.assist.decider_pending.take() } else { None };
            if call == "decide" {
                self.plan_decided(lane, decided, &value);
            }
        }
        match call {
            "bootstrap" => {
                let boot = Bootstrap::of(&value);
                if !boot.enabled {
                    self.set_message(boot.reason.clone(), true);
                }
                if self.assist.agent_id.is_empty() {
                    self.assist.agent_id.clone_from(&boot.agent_id);
                }
                self.assist.bootstrap = Some(boot);
                if let Some(agent_id) = self.assist.waiting_agent.take() {
                    self.open_assist_at(agent_id);
                }
            }
            "turn" => {
                let message_id = lane.strip_prefix("turn:").unwrap_or_default();
                // the user went on to another conversation: this one is in History
                let Some(asked) = self.asked_here(lane) else {
                    return;
                };
                self.assist.thread.turn_answered(message_id, &value, &client);
                self.server_mode(&asked, &shell::json_text(&value, "mode"));
                self.tell_mode();
                if std::mem::take(&mut self.assist.thread.private_new) {
                    // the server has it now, with its date
                    let id = self.assist.thread.conversation_id.clone();
                    self.read_conversation(&id);
                }
                self.assist_poll(true);
            }
            "conversation" => {
                self.take_conversation(&value, &client);
                self.assist_poll(false);
            }
            "events" => {
                let run_id = self.assist.polling.clone();
                let events: Vec<Value> = value
                    .get("events")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                self.assist_apply(&run_id, &events);
                self.assist.thread.take_tasks(&value);
                let state = value.get("state").and_then(Value::as_str).unwrap_or("");
                let stale = self.assist.thread.active_run.as_deref() == Some(run_id.as_str()) && is_ended(state);
                if stale && events.is_empty() {
                    // The run ended and its events say nothing more: the conversation has its outcome.
                    let id = self.assist.thread.conversation_id.clone();
                    self.read_conversation(&id);
                } else {
                    self.poll_later();
                }
            }
            "decide" | "answer" | "cancel" => {
                if let Some(follow) = value.get("follow").filter(|follow| follow.is_object()) {
                    self.assist.thread.take_follow(follow, &client);
                }
                if call == "cancel" {
                    self.set_message("Stopped.".to_string(), false);
                }
                self.assist_poll(true);
            }
            "mode" => {
                self.mode_answered(lane, &value);
            }
            "private" => self.private_answered(lane, &value),
            // its card as it stands now, and the manager that may go on
            "taskAnswer" | "stopWorker" => {
                let said = if call == "stopWorker" { "Stopped." } else { "Decided." };
                self.set_message(said.to_string(), false);
                let id = self.assist.thread.conversation_id.clone();
                self.read_conversation(&id);
            }
            "allowOnce" => self.allowed_once(),
            "takeBack" => self.taken_back(&value),
            "grants" => self.grants_read(lane, &value),
            "follow" | "context" => {
                if let Some(follow) = value.get("follow").filter(|follow| follow.is_object()) {
                    self.assist.thread.take_follow(follow, &client);
                }
            }
            "documentFiles" | "document" => self.document_reply(lane, &value),
            "conversations" => {
                let items = value
                    .get("conversations")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .map(|row| {
                        let title = shell::json_text(row, "title");
                        let mark = if row.get("waiting").and_then(Value::as_bool).unwrap_or(false) {
                            " · waiting"
                        } else if !shell::json_text(row, "activeRunId").is_empty() {
                            " · running"
                        } else {
                            ""
                        };
                        let private = if row.get("private").and_then(Value::as_bool).unwrap_or(false) {
                            " · private"
                        } else {
                            ""
                        };
                        MenuEntry {
                            label: format!(
                                "{}{private}{mark}",
                                if title.is_empty() { "(untitled)" } else { &title }
                            ),
                            act: MenuAct::Assist(Act::Open(shell::json_text(row, "conversationId"))),
                        }
                    })
                    .collect();
                self.open_menu("Conversations", items);
            }
            "settings" if lane.starts_with("settings:post") => {
                self.take_assist_name(&value);
                self.settings_posted();
            }
            "settings" => {
                self.take_assist_name(&value);
                self.take_settings(&value);
            }
            "memory" if lane == "memory:settings" => self.settings_posted(),
            "tasks" => {
                let items = value
                    .get("waiting")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .map(|row| {
                        let kind = shell::json_text(row, "kind");
                        let summary = shell::json_text(row, "summary");
                        MenuEntry {
                            label: format!("{kind}: {summary} · {}", shell::json_text(row, "conversationTitle")),
                            act: MenuAct::Assist(Act::Open(shell::json_text(row, "conversationId"))),
                        }
                    })
                    .collect();
                self.open_menu("Waiting for you", items);
            }
            _ => {}
        }
    }

    /// Stored events of `run_id`, in order, through the reducer; the follow they ask for is done once the screen is
    /// not loading.
    fn assist_apply(&mut self, run_id: &str, events: &[Value]) {
        if run_id.is_empty() {
            return;
        }
        let mut refresh = false;
        for event in events {
            let ctx_client = self.assist.client_id();
            let agent_name = self.assist.agent_name();
            let ctx = crate::assist::state::Ctx {
                client_id: &ctx_client,
                follow_on: !self.assist.follow_off,
                agent_name: &agent_name,
            };
            for effect in self.assist.thread.apply(run_id, event, ctx) {
                match effect {
                    Effect::Gap { .. } => {
                        // The next read starts after the last event applied.
                        self.assist_poll(true);
                        self.assist_drain();
                        return;
                    }
                    Effect::Follow(follow) => self.assist.queue.push_back(follow),
                    Effect::Refresh => refresh = true,
                    Effect::Paused | Effect::Ended => {}
                }
            }
        }
        if refresh {
            let id = self.assist.thread.conversation_id.clone();
            self.read_conversation(&id);
        }
        self.assist_drain();
    }

    /// A notification of topic `AgentRun` (a run started, waits, was decided or ended): this conversation's run is
    /// read now.
    pub(super) fn assist_push(&mut self, push: &crate::link::Push) {
        let id = self.assist.thread.conversation_id.clone();
        if id.is_empty() {
            return;
        }
        let conversation = shell::json_text(&push.message, "conversationId");
        let run = shell::json_text(&push.message, "runId");
        let known = !run.is_empty() && self.assist.thread.runs.contains_key(&run);
        if conversation != id && !known {
            return;
        }
        if shell::json_text(&push.message, "event") == "mode.chosen" {
            if self.mode_on_its_way() {
                self.assist.mode_heard = true;
            } else if shell::json_text(&push.message, "mode") != self.assist.thread.mode() {
                self.read_conversation(&id);
            }
            return;
        }
        if self.assist.thread.active_run.is_some() && (known || run.is_empty()) {
            self.assist_poll(true);
        } else {
            self.read_conversation(&id);
        }
    }

    /// A screen came: after the user's own navigation the server hears of the new page (`context`, a higher page
    /// version, so the agent's older page events are dropped); then follow goes on.
    pub(super) fn assist_after_level(&mut self, navigate: bool) {
        if navigate {
            self.assist.filled.clear();
        }
        let link_agent = self.assist.link_agent.take().filter(|_| navigate);
        if std::mem::take(&mut self.assist.follow_nav) {
            self.assist_drain();
            return;
        }
        let id = self.assist.thread.conversation_id.clone();
        if navigate && !id.is_empty() {
            self.assist.thread.context_version += 1;
            let mut params = self.assist_ids();
            params.insert("conversationId".to_string(), id);
            params.insert("state".to_string(), self.page_state());
            self.assist_call("context", "context", "post", params);
        }
        if let Some(agent_id) = link_agent {
            self.open_assist_at(agent_id);
        }
        self.assist_drain();
    }

    /// Do what follow asks, in order, while no screen is loading; a navigation waits for its screen.
    fn assist_drain(&mut self) {
        while !self.lanes.busy(&Purpose::Level) {
            let Some(follow) = self.assist.queue.pop_front() else {
                break;
            };
            match follow {
                Follow::Navigate {
                    path,
                    parameters,
                    title,
                } => {
                    if path == self.path() && &parameters == self.parameters() {
                        continue;
                    }
                    if self.edits.any_dirty() {
                        self.set_message(
                            format!(
                                "{} opened {title}; not followed while this screen has unsaved edits.",
                                self.assist.agent_name()
                            ),
                            false,
                        );
                        self.assist.queue.clear();
                        break;
                    }
                    self.assist.follow_nav = true;
                    self.request_level(&path, parameters, Intent::Navigate { history: true });
                }
                Follow::Fill {
                    tui_id,
                    form,
                    field,
                    value,
                    label,
                } => {
                    let key = if self.index.fields.contains_key(tui_id.split('#').next().unwrap_or("")) {
                        Some(tui_id)
                    } else {
                        self.fill_key(&form, &field)
                    };
                    let outcome = match key {
                        Some(key) => self.fill(&key, &value),
                        None => Err(format!("no field {field} here")),
                    };
                    match outcome {
                        Ok(filled) => self.set_message(format!("{} filled {filled}", self.assist.agent_name()), false),
                        Err(why) => self.set_message(
                            format!("{} could not fill {label}: {why}", self.assist.agent_name()),
                            true,
                        ),
                    }
                }
                Follow::Focus { tui_id } => {
                    self.focus_key(&tui_id);
                }
                Follow::Dialog { id, open } => {
                    if open && self.index.dialogs.contains_key(&id) {
                        self.open_dialog(&id);
                    } else if !open {
                        self.overlays.retain(|overlay| overlay != &Overlay::Dialog(id.clone()));
                        self.rebuild_focus();
                    }
                }
                Follow::Handoff { form } => self.assist.handoff = Some(form),
            }
        }
        if self.assist.queue.is_empty() && !self.lanes.busy(&Purpose::Level) {
            if let Some(form) = self.assist.handoff.take() {
                self.focus_save(&form);
            }
        }
    }

    /// Fill a field as Assist: the key is a buffer key (a field's id, or `id#part`). A password, file, hidden or
    /// display field is never filled. Answers the field's title.
    pub fn fill(&mut self, key: &str, value: &str) -> Result<String, String> {
        let node = key.split('#').next().unwrap_or(key);
        let Some(field) = self.index.fields.get(node) else {
            return Err("it is not on this screen".to_string());
        };
        if matches!(
            field.widget,
            Widget::Password {} | Widget::File { .. } | Widget::Hidden { .. } | Widget::Display { .. }
        ) || !forms::field_keys(field).iter().any(|own| own == key)
        {
            return Err("Assist does not fill this field".to_string());
        }
        let title = field.title.clone();
        self.set_buffer(key, value.to_string());
        self.assist.filled.insert(key.to_string(), value.to_string());
        Ok(title)
    }

    /// The buffer key of a form's field by its request name; the form by its id, qvt id or name.
    fn fill_key(&self, form: &str, field: &str) -> Option<String> {
        self.index
            .forms
            .values()
            .filter(|info| info.id == form || info.dom_id == form || info.name == form)
            .flat_map(|info| info.fields.iter())
            .filter_map(|id| self.index.fields.get(id))
            .flat_map(forms::parameter_keys)
            .find(|(name, _)| name == field)
            .map(|(_, key)| key)
    }

    /// A hand-off: the form's Save takes the focus, the keys go to the screen, and the message line says what to do.
    fn focus_save(&mut self, form: &str) {
        let save = self
            .index
            .forms
            .values()
            .filter(|info| info.id == form || info.dom_id == form || info.name == form)
            .flat_map(|info| info.fields.iter())
            .find(|id| {
                matches!(
                    self.index.fields.get(*id).map(|field| &field.widget),
                    Some(Widget::Submit { .. })
                )
            })
            .cloned();
        let title = Some(self.model().screen.title.clone())
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| form.to_string());
        if let Some(save) = save {
            self.rebuild_focus();
            self.focus_key(&save);
        }
        self.assist.focused = false;
        let name = self.assist.agent_name();
        self.set_message(format!("{name} filled {title} — review, then Enter on Save"), false);
    }
}
