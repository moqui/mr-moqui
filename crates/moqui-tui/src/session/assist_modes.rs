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

use super::{MenuAct, MenuEntry, Session};
use crate::assist::plan::{self, Command};
use crate::assist::Act;
use crate::state::Purpose;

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
                label: format!("{}: {}", plan::label(mode, for_assist), plan::note(mode)),
                act: MenuAct::Assist(Act::Mode(mode.clone())),
            })
            .collect();
        self.open_menu("Mode", items);
    }

    pub(super) fn choose_mode(&mut self, mode: &str) {
        self.set_mode(mode);
        self.tell_mode();
    }

    /// The mode chosen and said on the message line, with when a run at work takes it.
    fn set_mode(&mut self, mode: &str) {
        if !self.assist.modes().iter().any(|one| one == mode) {
            return;
        }
        self.assist.thread.mode = mode.to_string();
        let when = if self.assist.thread.active_run.is_some() {
            " (from the next step)"
        } else {
            ""
        };
        let name = plan::label(mode, self.assist.for_assist());
        self.set_message(format!("{name}: {}{when}", plan::note(mode)), false);
    }

    /// The server hears of a choice it does not have. One lane: while a choice is on its way only the latest follows it.
    pub(super) fn tell_mode(&mut self) {
        let id = self.assist.thread.conversation_id.clone();
        if id.is_empty() || (!self.assist.thread.mode_untold() && self.mode_on_its_way().is_none()) {
            return;
        }
        let mode = self.assist.thread.mode().to_string();
        let params = BTreeMap::from([("conversationId".to_string(), id), ("mode".to_string(), mode)]);
        self.assist_call("mode", "mode", "post", params);
    }

    /// The mode chosen, while the server is being told: what is read meanwhile is older.
    pub(super) fn mode_on_its_way(&self) -> Option<String> {
        self.lanes
            .any_waiting(|purpose| matches!(purpose, Purpose::Assist(lane) if lane == "mode"))
            .then(|| self.assist.thread.mode().to_string())
    }

    /// The choice was refused: the server's mode stands.
    pub(super) fn mode_refused(&mut self) {
        self.assist.thread.mode = self.assist.thread.mode_told.clone();
    }

    /// A `/` command of the composer.
    pub(super) fn run_command(&mut self, command: Command) {
        let modes = self.assist.modes().to_vec();
        match command {
            Command::New => self.run_assist_act(Act::New),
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
