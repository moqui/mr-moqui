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

//! The Assist pane's private conversations (docs/ai/Assist.md "Private conversations"): F10 › Private makes the
//! conversation private or takes that back, at once in a conversation and with the first message before there is one. The
//! words are [`crate::assist::private`].

use std::collections::BTreeMap;

use serde_json::Value;

use super::{MenuAct, MenuEntry, Session};
use crate::assist::private::Private;
use crate::assist::Act;

impl Session {
    /// F10 › Private: what it does, and the choice.
    pub(super) fn private_menu(&mut self) {
        let state = self.assist.private();
        self.open_menu(
            "Private",
            vec![MenuEntry {
                label: state.choice(),
                act: MenuAct::Assist(Act::Private(!state.on)),
            }],
        );
    }

    pub(super) fn choose_private(&mut self, on: bool) {
        let id = self.assist.thread.conversation_id.clone();
        if id.is_empty() {
            self.assist.thread.private_new = on;
            self.set_message(self.assist.private().says(), false);
            return;
        }
        let params = BTreeMap::from([
            ("conversationId".to_string(), id),
            ("private".to_string(), on.to_string()),
        ]);
        self.assist_call(&format!("private:{}", self.assist.serial), "private", "post", params);
    }

    /// The server's answer, unless the pane went on to another conversation.
    pub(super) fn private_answered(&mut self, lane: &str, value: &Value) {
        if lane != format!("private:{}", self.assist.serial) {
            return;
        }
        let state = Private::of(value.get("private").unwrap_or(&Value::Null));
        self.set_message(state.says(), false);
        self.assist.thread.private = Some(state);
    }

    /// The first message carries the choice, and the place its user was told of.
    pub(super) fn private_goes_with(&self, params: &mut BTreeMap<String, String>) {
        let state = self.assist.private();
        if state.on {
            params.insert("private".to_string(), "true".to_string());
            if let Some((_, _, told)) = state.goes_to {
                params.insert("privateTold".to_string(), told);
            }
        }
    }
}
