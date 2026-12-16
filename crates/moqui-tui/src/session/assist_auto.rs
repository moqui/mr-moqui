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

//! Auto-approve in the Assist pane (docs/ai/Assist.md "Auto-approve"): what it is, asked once before its first use, and
//! `/allow`, which lets the call it denied last through once. Its words are in [`crate::assist::plan`].

use super::{Overlay, Session};
use crate::assist::plan;
use crate::state::{Confirm, Then};

impl Session {
    /// Whether `mode` may be turned on now: Auto-approve says what it is first, and `then` follows the user's Yes.
    pub(super) fn explained(&mut self, mode: &str, then: Then) -> bool {
        if mode != plan::AUTO || self.assist.auto_explained {
            return true;
        }
        let text = plan::auto_intro(&self.assist.agent_name());
        self.overlays.push(Overlay::Confirm(Confirm::ask(text, then)));
        false
    }

    /// `/allow`: the denied call and why, to let through once on a Yes.
    pub(super) fn ask_to_allow(&mut self) {
        match &self.assist.thread.denied {
            Some((id, reason)) => {
                let text = format!("Auto-approve denied this: {reason} Let exactly that call through, once?");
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
}
