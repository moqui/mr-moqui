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

//! The mode of the Assist pane's conversation (docs/ai/Assist.md "Modes"): chosen by Shift+Tab in the composer, `/plan`,
//! `/mode` or the F10 menu, and told to the server, at once in a conversation and with the first message before there is
//! one. The words and the plan are [`crate::assist::plan`].

use std::collections::BTreeMap;

use serde_json::Value;

use super::{shell, MenuAct, MenuEntry, Session};
use crate::assist::plan::{self, Command};
use crate::assist::{Act, Asked, Thread};
use crate::state::{Purpose, Then};

impl Session {
    /// Shift+Tab in the composer.
    pub(super) fn next_mode(&mut self) {
        let modes = self.assist.modes();
        let at = modes.iter().position(|mode| mode == self.assist.thread.mode());
        let next = at.map_or(0, |at| (at + 1) % modes.len().max(1));
        if let Some(mode) = modes.get(next).cloned() {
            self.choose_mode(&mode);
        }
    }

    /// F10 › Mode.
    pub(super) fn modes_menu(&mut self) {
        let for_assist = self.assist.for_assist();
        let items = self
            .assist
            .modes()
            .iter()
            .map(|mode| MenuEntry {
                label: format!("{}: {}", plan::label(mode, for_assist), self.mode_note(mode)),
                act: MenuAct::Assist(Act::Mode(mode.clone())),
            })
            .collect();
        self.open_menu("Mode", items);
    }

    pub(super) fn choose_mode(&mut self, mode: &str) {
        let offered = self.assist.modes().iter().any(|one| one == mode);
        if offered && !self.explained(mode, Then::AssistAuto) {
            return;
        }
        self.set_mode(mode);
        self.tell_mode();
    }

    /// The mode chosen and said on the message line, with when a run at work takes it.
    fn set_mode(&mut self, mode: &str) {
        if !self.assist.modes().iter().any(|one| one == mode) {
            return;
        }
        self.assist.thread.mode = mode.to_string();
        self.assist.mode_clock += 1;
        self.say_mode();
    }

    /// The mode on the message line: what it does, and when a run at work takes a choice up.
    fn say_mode(&mut self) {
        let mode = self.assist.thread.mode();
        let name = plan::label(mode, self.assist.for_assist());
        let when = if self.assist.thread.active_run.is_some() && self.assist.thread.mode_untold() {
            " (from the next step)"
        } else {
            ""
        };
        let note = self.mode_note(mode);
        self.set_message(format!("{name}: {note}{when}"), false);
    }

    /// What a mode does, and for Auto-approve who judges and how that did in our test.
    fn mode_note(&self, mode: &str) -> String {
        match self.assist.judge().filter(|_| mode == plan::AUTO) {
            Some(judge) => format!("{} ({})", plan::note(mode), judge.line),
            None => plan::note(mode).to_string(),
        }
    }

    /// The server hears of a choice it does not have. One lane for each conversation: while a choice is on its way only the
    /// latest follows it.
    pub(super) fn tell_mode(&mut self) {
        let id = self.assist.thread.conversation_id.clone();
        if id.is_empty() || !(self.assist.thread.mode_untold() || self.mode_on_its_way()) {
            return;
        }
        let mode = self.assist.thread.mode().to_string();
        let params = BTreeMap::from([("conversationId".to_string(), id), ("mode".to_string(), mode)]);
        let lane = self.mode_lane();
        self.asked(&lane, None);
        self.assist_call(&lane, "mode", "post", params);
    }

    fn mode_lane(&self) -> String {
        format!("mode:{}", self.assist.serial)
    }

    /// The server is being told of this conversation's mode: what is read meanwhile is older.
    pub(super) fn mode_on_its_way(&self) -> bool {
        let own = self.mode_lane();
        self.lanes
            .any_waiting(|purpose| matches!(purpose, Purpose::Assist(lane) if *lane == own))
    }

    /// A call whose answer says a mode is made now.
    pub(super) fn asked(&mut self, lane: &str, told: Option<String>) {
        let asked = Asked {
            serial: self.assist.serial,
            clock: self.assist.mode_clock,
            told,
        };
        self.assist.asked.insert(lane.to_string(), asked);
    }

    /// When the call of `lane` was made, if the pane still shows the conversation it was made in.
    pub(super) fn asked_here(&mut self, lane: &str) -> Option<Asked> {
        let asked = self.assist.asked.remove(lane)?;
        (asked.serial == self.assist.serial).then_some(asked)
    }

    /// The conversation's mode as an answer says it: shown, unless the user chose another since the call was made.
    pub(super) fn server_mode(&mut self, asked: &Asked, mode: &str) {
        if mode.is_empty() {
            return;
        }
        if asked.clock != self.assist.mode_clock {
            self.assist.thread.mode_told = mode.to_string();
            return;
        }
        self.assist.mode_clock += 1;
        let changed = self.assist.thread.mode() != mode;
        self.assist.thread.mode_is(mode);
        if changed {
            self.say_mode();
        }
    }

    pub(super) fn mode_answered(&mut self, lane: &str, value: &Value) {
        let Some(asked) = self.asked_here(lane) else {
            return;
        };
        self.server_mode(&asked, &shell::json_text(value, "mode"));
        self.tell_mode();
        if std::mem::take(&mut self.assist.mode_heard) {
            let id = self.assist.thread.conversation_id.clone();
            self.read_conversation(&id);
        }
    }

    /// The choice was refused, or its call was lost on the way: what the server has is shown, and read.
    pub(super) fn mode_refused(&mut self, lane: &str) {
        if self.asked_here(lane).is_none() {
            return;
        }
        self.assist.mode_clock += 1;
        self.assist.thread.mode = self.assist.thread.mode_told.clone();
        self.assist.mode_heard = false;
        let id = self.assist.thread.conversation_id.clone();
        self.read_conversation(&id);
    }

    /// A turn was not taken: the mode it carried is the server's no more than before. In a conversation it is told by
    /// itself; before there is one the next first message carries it.
    pub(super) fn turn_not_taken(&mut self, lane: &str) {
        if let Some(told) = self.asked_here(lane).and_then(|asked| asked.told) {
            self.assist.thread.mode_told = told;
            self.tell_mode();
        }
    }

    /// A plan approved: the conversation goes on in the mode it was approved with.
    pub(super) fn plan_decided(
        &mut self,
        lane: &str,
        decided: Option<(String, String, BTreeMap<String, String>)>,
        value: &Value,
    ) {
        let mode = decided
            .filter(|(own, ..)| own == lane)
            .and_then(|(_, _, mut parameters)| parameters.remove("mode"));
        if let Some(mode) = mode.filter(|_| shell::json_text(value, "status") != "pending") {
            self.assist.mode_clock += 1;
            self.assist.thread.mode_is(&mode);
            self.say_mode();
        }
    }

    /// The conversation as it was read: another than the one shown takes its place, with nothing of that one, the mode
    /// picked for a new one above all. A read older than the last choice does not undo it.
    pub(super) fn take_conversation(&mut self, value: &Value, client: &str) {
        // asked for before the user went on to a new conversation
        let Some(asked) = self.asked_here("conversation") else {
            return;
        };
        let id = shell::json_text(&value["conversation"], "conversationId");
        if id != self.assist.thread.conversation_id {
            let version = self.assist.thread.context_version;
            self.assist.thread = Thread::default();
            self.assist.thread.context_version = version;
            self.assist.serial += 1;
            self.assist.documents.clear();
            self.assist.thread.snapshot(value, client);
            self.assist.card_at = 0;
            self.assist.scroll = 0;
            return;
        }
        let shown = self.assist.thread.mode().to_string();
        let told = self.assist.thread.mode_told.clone();
        self.assist.thread.snapshot(value, client);
        if asked.clock != self.assist.mode_clock || self.mode_on_its_way() {
            self.assist.thread.mode = shown;
            self.assist.thread.mode_told = told;
        } else if shown != self.assist.thread.mode() {
            self.say_mode();
        }
    }

    /// A `/` command of the composer.
    pub(super) fn run_command(&mut self, command: Command) {
        let modes = self.assist.modes().to_vec();
        match command {
            Command::New => self.run_assist_act(Act::New),
            Command::Allow => self.ask_to_allow(),
            Command::Back => self.ask_to_take_back(),
            Command::Grants => self.read_grants(),
            Command::Document(argument) => self.attach_document(&argument),
            Command::File(argument) => self.attach_path(&argument),
            Command::Files(search) => self.pick_document(&search),
            Command::Cite(reference) => self.show_citation(&reference),
            Command::Help => self.assist.thread.note(plan::help(&modes)),
            Command::Plan(_) | Command::Mode(_) if modes.is_empty() => {
                self.set_message(format!("{} has no modes to choose.", self.assist.agent_name()), true);
            }
            Command::Mode(mode) if modes.contains(&mode) => self.choose_mode(&mode),
            Command::Mode(_) => self.set_message(format!("/mode takes {}", modes.join(" or ")), true),
            Command::Plan(text) => {
                self.set_mode(plan::PLAN);
                // one turn with its mode
                self.assist_send(&text);
                self.tell_mode();
            }
        }
    }
}
