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

//! Auto-approve in the Assist pane (docs/ai/Assist.md "Auto-approve"): what it is and which model judges, asked once before its first use
//! with that model, and `/allow`, which lets the call it denied last through once. Its words are in [`crate::assist::plan`].
//! And what the user may do of a screen's tools: `/back` and `/grants` ([`crate::assist::tool`]).

use super::{Overlay, Session};
use crate::assist::{plan, Area};
use crate::state::{Confirm, Then};

impl Session {
    /// Whether `mode` may be turned on now: Auto-approve says what it is first, and `then` follows the user's Yes.
    pub(super) fn explained(&mut self, mode: &str, then: Then) -> bool {
        if mode != plan::AUTO || self.assist.is_explained() {
            return true;
        }
        let text = plan::auto_intro(
            &self.assist.agent_name(),
            self.assist.judge().map(|judge| judge.text.as_str()),
        );
        self.overlays.push(Overlay::Confirm(Confirm::ask(text, then)));
        false
    }

    /// Text pasted while the composer has the keys goes in it, at the cursor, and is told as pasted with the message.
    pub(super) fn assist_paste(&mut self, text: &str) -> bool {
        let text: String = text.replace("\r\n", "\n").replace('\r', "\n");
        let composing = self.assist_focused() && self.assist.area == Area::Composer;
        match self.overlays.last_mut() {
            Some(Overlay::Prompt(prompt)) if prompt.then == super::PromptThen::AssistText => {
                prompt.text.push_str(&text)
            }
            Some(Overlay::Prompt(prompt))
                if matches!(
                    prompt.then,
                    super::PromptThen::AssistReject(_) | super::PromptThen::AssistAnswer { .. }
                ) =>
            {
                // the prompt is one line
                let text = text.split('\n').map(str::trim).collect::<Vec<_>>().join(" ");
                prompt.text.push_str(&text);
                if !text.trim().is_empty() {
                    self.assist.card_pasted.push(text);
                }
                return true;
            }
            Some(_) => return false,
            None if composing => {
                let at = self.assist.cursor.min(self.assist.composer.chars().count());
                let mut put: String = self.assist.composer.chars().take(at).collect();
                put.push_str(&text);
                put.extend(self.assist.composer.chars().skip(at));
                self.assist.composer = put;
                self.assist.cursor = at + text.chars().count();
            }
            None => return false,
        }
        if !text.trim().is_empty() {
            self.assist.pasted.push(text);
        }
        true
    }

    /// What was pasted into an answer or a rejection, to tell with it.
    pub(super) fn pasted_in_card(&mut self) -> Option<(String, String)> {
        let pasted = std::mem::take(&mut self.assist.card_pasted);
        (!pasted.is_empty()).then(|| ("pasted".to_string(), serde_json::json!(pasted).to_string()))
    }

    /// `/allow`: the denied call and why, to let through once on a Yes.
    pub(super) fn ask_to_allow(&mut self) {
        match &self.assist.thread.denied {
            Some((id, reason)) => {
                let text = format!("Auto-approve denied {reason} Let exactly that call through, once?");
                let then = Then::AssistAllow(id.clone());
                self.overlays.push(Overlay::Confirm(Confirm::ask(text, then)));
            }
            None => self.set_message("No call was denied here.".to_string(), true),
        }
    }

    pub(super) fn allow_once(&mut self, approval_id: &str) {
        let message_id = self.assist.message_id();
        let mut params = self.assist_ids();
        params.extend([
            ("approvalId".to_string(), approval_id.to_string()),
            ("clientMessageId".to_string(), message_id),
            ("surface".to_string(), "tui".to_string()),
            ("state".to_string(), self.page_state()),
            ("shownMode".to_string(), self.assist.thread.mode().to_string()),
        ]);
        self.assist_call(&format!("allowOnce:{approval_id}"), "allowOnce", "post", params);
    }

    /// The denied call is let through: the agent was told, in the run at work or a new one.
    pub(super) fn allowed_once(&mut self) {
        self.assist.thread.denied = None;
        self.set_message(
            "Allowed once. The agent was told to make that call again.".to_string(),
            false,
        );
        let id = self.assist.thread.conversation_id.clone();
        self.read_conversation(&id);
    }

    /// `/back`: the last call of a screen's tool that can be undone, on a Yes.
    pub(super) fn ask_to_take_back(&mut self) {
        match &self.assist.thread.undo {
            Some((id, line)) => {
                let text = format!("Take back {line}? What someone changed since stays.");
                let then = Then::AssistBack(id.clone());
                self.overlays.push(Overlay::Confirm(Confirm::ask(text, then)));
            }
            None => self.set_message("There is nothing to take back here.".to_string(), true),
        }
    }

    pub(super) fn take_back(&mut self, tool_call_id: &str) {
        let params = [("toolCallId".to_string(), tool_call_id.to_string())].into();
        self.assist_call(&format!("takeBack:{tool_call_id}"), "takeBack", "post", params);
    }

    /// The call was undone; what its tool left is said.
    pub(super) fn taken_back(&mut self, value: &serde_json::Value) {
        let left: Vec<&str> = value["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(serde_json::Value::as_str)
            .collect();
        self.set_message(format!("Taken back. {}", left.join(" ")).trim().to_string(), false);
        let id = self.assist.thread.conversation_id.clone();
        self.read_conversation(&id);
    }

    /// `/grants`: the documents the agent may change here without asking.
    pub(super) fn read_grants(&mut self) {
        self.call_grants("grants:read", "get", None);
    }

    pub(super) fn end_grants(&mut self) {
        self.call_grants("grants:end", "post", Some("all"));
    }

    fn call_grants(&mut self, lane: &str, method: &str, end: Option<&str>) {
        let id = self.assist.thread.conversation_id.clone();
        if id.is_empty() {
            self.set_message("This conversation has not begun.".to_string(), true);
            return;
        }
        let mut params = std::collections::BTreeMap::from([("conversationId".to_string(), id)]);
        params.extend(end.map(|end| ("end".to_string(), end.to_string())));
        self.assist_call(lane, "grants", method, params);
    }

    pub(super) fn grants_read(&mut self, lane: &str, value: &serde_json::Value) {
        let titles: Vec<String> = value["grants"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|grant| super::shell::json_text(grant, "title"))
            .collect();
        let agent = self.assist.agent_name();
        if lane == "grants:end" {
            self.set_message(format!("{agent} asks again before it changes a document."), false);
        } else if titles.is_empty() {
            self.set_message(format!("{agent} asks before it changes a document here."), false);
        } else {
            let text = crate::assist::tool::grants_text(&agent, &titles);
            self.overlays
                .push(Overlay::Confirm(Confirm::ask(text, Then::AssistGrants)));
        }
    }
}
