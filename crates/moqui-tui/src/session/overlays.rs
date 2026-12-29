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

//! The overlays' keys: the confirmation, the login (and its setup of the first administrator), a drop-down, the date
//! picker and the drawer; and opening them.

use std::time::{Duration, Instant};

use super::{DropDown, Intent, Login, Overlay, Picker, Session};
use crate::assist::workers;
use crate::edit::{self, Limits};
use crate::forms::{self, FocusKind};
use crate::keys::{Action, Key, KeyPress, KeyScheme};
use crate::link::{AdminAccount, AdminSetup, LinkCall, LinkError};
use crate::model::{Choice, Widget};
use crate::state::{Confirm, ConfirmKind, Purpose, Then};

impl Session {
    pub(super) fn confirm_key(&mut self, mut confirm: Confirm, press: &KeyPress) {
        // An approval has no letter keys and Esc leaves it pending: only Enter on a choice decides (plan 4.11).
        let approval = matches!(confirm.kind, ConfirmKind::Approval(_) | ConfirmKind::Answer(_));
        let lets_through =
            confirm.choice().starts_with("Approve") || matches!(confirm.choice(), workers::SEND | workers::EDIT);
        let held = approval && press.key == Key::Enter && self.enter_is_held();
        if approval && press.key != Key::Enter {
            self.decision_enter = None;
        }
        if let ConfirmKind::Answer(answer) = &confirm.kind {
            if held || (press.key == Key::Enter && lets_through && !answer.known) {
                let says = if held {
                    "Choose with Left and Right, then Enter."
                } else {
                    "Where it would go could not be read, so it cannot be sent now."
                };
                self.set_message(says.to_string(), !held);
                return;
            }
        }
        // what its box had no room for is scrolled to, and nothing is approved before all of it was shown
        let (room, lines) = self.confirm_room.get();
        let more = if approval { lines.saturating_sub(room) } else { 0 };
        confirm.seen = confirm.seen.max(confirm.from + room);
        let page = room.saturating_sub(1).max(1);
        let to = match &press.key {
            Key::PageDown => Some(confirm.from + page),
            Key::PageUp => Some(confirm.from.saturating_sub(page)),
            Key::Down => Some(confirm.from + 1),
            Key::Up => Some(confirm.from.saturating_sub(1)),
            Key::Enter if confirm.seen < lines && lets_through => {
                self.set_message(
                    "Read all of it before you decide: PgDn shows the rest.".to_string(),
                    true,
                );
                Some(confirm.from + page)
            }
            _ => None,
        };
        if let Some(to) = to.filter(|_| more > 0) {
            confirm.from = to.min(more);
            confirm.seen = confirm.seen.max(confirm.from + room);
            self.pop_confirm();
            self.overlays.push(Overlay::Confirm(confirm));
            return;
        }
        if held {
            self.set_message(
                "An Enter that is held decides nothing: press it again once you have read this.".to_string(),
                false,
            );
            return;
        }
        let chosen = match &press.key {
            Key::Escape | Key::F(12) | Key::Char(_) if approval => {
                if !matches!(press.key, Key::Char(_)) {
                    self.pop_confirm();
                }
                return;
            }
            Key::Left | Key::Up | Key::BackTab => {
                confirm.move_by(-1);
                None
            }
            Key::Right | Key::Down | Key::Tab => {
                confirm.move_by(1);
                None
            }
            Key::Enter => Some(confirm.choice()),
            Key::Escape | Key::F(12) => Some(confirm.choices()[0]),
            // it comes with a screen, maybe while its user types on: a letter is not an answer
            Key::Char(_) if matches!(confirm.kind, ConfirmKind::Changed(_)) => None,
            Key::Char(ch) => confirm
                .choices()
                .iter()
                .find(|choice| {
                    choice
                        .chars()
                        .next()
                        .is_some_and(|first| first.eq_ignore_ascii_case(ch))
                })
                .copied(),
            _ => None,
        };
        self.pop_confirm();
        match chosen {
            None => self.overlays.push(Overlay::Confirm(confirm)),
            Some(choice) => self.finish_confirm(&confirm, choice),
        }
    }

    /// Whether this Enter follows another with no other key between and too soon to be meant: a key that is held comes
    /// again within a second, its first time too.
    pub(super) fn enter_is_held(&mut self) -> bool {
        let now = Instant::now();
        let last = self.decision_enter.replace(now);
        last.is_some_and(|last| now.duration_since(last) < Duration::from_secs(1))
    }

    pub(super) fn pop_confirm(&mut self) {
        if let Some(at) = self
            .overlays
            .iter()
            .rposition(|overlay| matches!(overlay, Overlay::Confirm(_)))
        {
            self.overlays.remove(at);
        }
    }

    pub(super) fn finish_confirm(&mut self, confirm: &Confirm, choice: &str) {
        match (&confirm.kind, choice) {
            (ConfirmKind::Leave, "Discard") => {
                if self.give_up_edits() && confirm.then == Then::Nothing {
                    self.set_message(
                        "The form is as it was read, and you edit it alone now".to_string(),
                        false,
                    );
                }
                self.run_then(confirm.then.clone());
            }
            (ConfirmKind::Leave, "Save") => {
                if let Some(form) = self.first_dirty_form() {
                    self.submit_form(&form, Some(confirm.then.clone()));
                } else {
                    self.set_message("These edits are not in a form that can be saved.".to_string(), true);
                }
            }
            (ConfirmKind::Ask(_), "Yes") | (ConfirmKind::Stale, "Save anyway") => self.run_then(confirm.then.clone()),
            (ConfirmKind::Changed(field), "Keep mine") => {
                if let Some(mine) = field.draft.clone() {
                    self.set_buffer(&field.key, mine);
                }
                self.together_kept(&field.key);
            }
            // the draft has it already, or what became of it since
            (ConfirmKind::Changed(field), "Take theirs") if field.draft.is_some() => {
                self.together_chose(&field.key, false);
            }
            (ConfirmKind::Changed(field), "Take theirs") => {
                let theirs = self.edits.original(&field.key).to_string();
                self.set_buffer(&field.key, theirs);
                self.field_edits.remove(&field.key);
                self.together_chose(&field.key, true);
            }
            (ConfirmKind::Stale, "Read it first") => self.refresh(),
            (ConfirmKind::Approval(card), "Details") => {
                let mut card = card.clone();
                card.lines.push("Details:".to_string());
                card.lines.append(&mut card.details);
                let mut opened = Confirm {
                    kind: ConfirmKind::Approval(card),
                    at: 0,
                    ..confirm.clone()
                };
                // on the choice that runs nothing: the Enter that opened this may come again
                let reject = opened.choices().iter().position(|choice| *choice == "Reject");
                opened.at = reject.unwrap_or(0);
                self.overlays.push(Overlay::Confirm(opened));
            }
            (ConfirmKind::Approval(card), choice) => {
                let id = card.approval_id.clone();
                self.assist_decide(&id, choice);
            }
            (ConfirmKind::Answer(answer), choice) => {
                let answer = answer.clone();
                self.worker_decide(&answer, choice);
            }
            _ => {}
        }
        // the text of a field that was kept, taken or given up is the editor's too
        self.follow_editors();
    }

    pub(super) fn run_then(&mut self, then: Then) {
        match then {
            Then::Navigate(url) => self.navigate(&url, true),
            Then::Back => self.go_back_now(),
            Then::Quit => self.quit = true,
            Then::Submit(id) => self.submit_form_of(&id, None, true),
            Then::Save(save) => self.save_anyway(*save),
            Then::FollowLink(id) => self.follow_link_now(&id),
            Then::AssistAuto => {
                self.assist.explained();
                self.choose_mode(crate::assist::plan::AUTO);
            }
            Then::AssistPlanAuto(id) => {
                self.assist.explained();
                self.assist_decide(&id, crate::assist::plan::APPROVE_AUTO);
            }
            Then::AssistAllow(id) => self.allow_once(&id),
            Then::AssistBack(id) => self.take_back(&id),
            Then::AssistGrants => self.end_grants(),
            Then::Nothing => {}
        }
    }

    pub(super) fn login_key(&mut self, mut login: Login, press: &KeyPress) {
        let fields = login.labels().len();
        // Setup sends on Enter in its last field, or Ctrl+S or Alt+Enter in any; Enter elsewhere is the next field.
        let send_setup = login.setup.is_some()
            && match &press.key {
                Key::Enter => press.alt || login.at + 1 == fields,
                Key::Char('s') => press.ctrl,
                _ => false,
            };
        if send_setup {
            self.overlays.pop();
            self.send_setup(login);
            return;
        }
        match &press.key {
            Key::Tab | Key::Down => login.at = (login.at + 1) % fields,
            Key::BackTab | Key::Up => login.at = (login.at + fields - 1) % fields,
            Key::Enter if login.setup.is_some() => login.at += 1,
            Key::Enter => {
                self.overlays.pop();
                // The password stays until the answer: a right one that wants a code is kept for the try with the
                // code, and any other answer clears it (`login_reply`).
                self.lanes.push(
                    Purpose::Login,
                    LinkCall::Login {
                        username: login.username.clone(),
                        password: login.password.clone(),
                        code: std::mem::take(&mut login.code),
                    },
                );
                login.error.clear();
                self.overlays.push(Overlay::Login(login));
                return;
            }
            Key::Char('s') if press.alt && login.code_wanted => {
                if let Some(factor) = login.sendable.first() {
                    self.lanes.push(
                        Purpose::Login,
                        LinkCall::SendCode {
                            username: login.username.clone(),
                            password: login.password.clone(),
                            factor: factor.id.clone(),
                        },
                    );
                    login.error = format!("Sending a code to {}…", factor.label);
                }
            }
            Key::Escape | Key::F(12) => {
                self.overlays.pop();
                self.set_message("Not logged in.".to_string(), true);
                return;
            }
            // the ADMIN_ADV toggle: Space flips it, y and n set it, other typing is ignored
            Key::Char(ch) if login.is_toggle(login.at) && !press.ctrl && !press.alt => match ch.to_ascii_lowercase() {
                ' ' => login.join_advanced = !login.join_advanced,
                'y' => login.join_advanced = true,
                'n' => login.join_advanced = false,
                _ => {}
            },
            _ if login.is_toggle(login.at) => {}
            // once the password was right and a code is wanted, the username and password it holds stay as they are:
            // the try with the code, and Alt+S's code, are for that sign-in, never another typed in its place
            _ if login.code_wanted && login.at < 2 => {}
            _ => {
                let text = login.field_mut(login.at);
                let mut cursor = text.chars().count();
                edit::apply(text, &mut cursor, press, &Limits::default());
            }
        }
        self.overlays.pop();
        self.overlays.push(Overlay::Login(login));
    }

    /// Send the setup's account, once its fields are filled and its passwords match; else say what is missing in the
    /// dialog and send nothing. The passwords stay until the answer: a created account logs in with them.
    fn send_setup(&mut self, mut login: Login) {
        let labels = login.labels();
        let missing = (0..labels.len()).find(|at| !login.is_toggle(*at) && login.field(*at).trim().is_empty());
        if let Some(at) = missing {
            login.error = format!("{} is required", labels[at]);
            login.at = at;
        } else if login.password != login.verify {
            login.error = "The passwords do not match".to_string();
            login.password.clear();
            login.verify.clear();
            login.at = 1;
        } else {
            let account = AdminAccount {
                username: login.username.trim().to_string(),
                password: login.password.clone(),
                verify: login.verify.clone(),
                full_name: login.full_name.trim().to_string(),
                email: login.email.trim().to_string(),
                setup_secret: login.setup_secret.trim().to_string(),
                join_advanced: login.join_advanced,
            };
            if self
                .lanes
                .push(Purpose::Login, LinkCall::CreateInitialAdmin(account))
                .is_some()
            {
                login.error = "Creating the account…".to_string();
            }
        }
        self.overlays.push(Overlay::Login(login));
    }

    /// The answer to the setup: a created account logs in with its password, and the login's answer takes over; a
    /// refusal shows in the dialog with the passwords cleared, and setup is asked for again, since an account someone
    /// else made since ends it.
    pub(super) fn admin_created(&mut self, result: Result<(), LinkError>) {
        let Some(login) = self.login_mut() else {
            return;
        };
        match result {
            Ok(()) => {
                let call = LinkCall::Login {
                    username: login.username.trim().to_string(),
                    password: login.password.clone(),
                    code: String::new(),
                };
                login.setup = None;
                login.verify.clear();
                login.at = 1;
                login.error = "The account is created; logging in…".to_string();
                self.lanes.push(Purpose::Login, call);
            }
            Err(err) => {
                login.error = err.to_string();
                login.password.clear();
                login.verify.clear();
                login.at = 1;
                self.lanes.push(Purpose::AdminSetup, LinkCall::InitialAdmin);
            }
        }
    }

    /// Whether the dialog creates the first administrator. Needed turns the open dialog to setup, keeping its username;
    /// not needed turns it back to the login, keeping its message. An answer that failed leaves it as it is.
    pub(super) fn admin_setup_reply(&mut self, result: Result<Option<AdminSetup>, LinkError>) {
        let Ok(setup) = result else {
            return;
        };
        let Some(login) = self.login_mut() else {
            return;
        };
        if login.setup.is_some() == setup.is_some() {
            login.setup = setup;
            return;
        }
        login.setup = setup;
        login.password.clear();
        login.verify.clear();
        login.code.clear();
        login.code_wanted = false;
        login.sendable.clear();
        login.at = usize::from(!login.username.is_empty());
    }

    pub(super) fn dropdown_key(&mut self, mut drop: DropDown, press: &KeyPress) {
        let choices = self.drop_choices(&drop.field, &drop.filter);
        let multiple = self.is_multi_choice(&drop.field);
        let combo = matches!(
            self.field_widget(&drop.field),
            Some(Widget::DropDown { combo: true, .. })
        );
        let last = choices.len().saturating_sub(1);
        match &press.key {
            Key::Up => drop.at = drop.at.saturating_sub(1),
            Key::Down => drop.at = (drop.at + 1).min(last),
            // emacs and fzf: Ctrl+P and Ctrl+N up and down
            Key::Char('p') if press.ctrl => drop.at = drop.at.saturating_sub(1),
            Key::Char('n') if press.ctrl => drop.at = (drop.at + 1).min(last),
            Key::PageUp => drop.at = drop.at.saturating_sub(10),
            Key::PageDown => drop.at = (drop.at + 10).min(last),
            Key::Home => drop.at = 0,
            Key::End => drop.at = last,
            Key::Char(' ') if multiple => {
                if let Some(choice) = choices.get(drop.at) {
                    self.toggle_value(&drop.field, &choice.value);
                }
            }
            Key::Enter => {
                self.overlays.pop();
                if !multiple {
                    let field = drop.field.clone();
                    match choices.get(drop.at) {
                        Some(choice) => self.set_buffer(&field, choice.value.clone()),
                        None if combo && !drop.filter.is_empty() => self.set_buffer(&field, drop.filter.clone()),
                        None => {}
                    }
                    self.submit_on_select(&field);
                }
                return;
            }
            Key::Escape | Key::F(4) | Key::F(12) => {
                self.overlays.pop();
                return;
            }
            Key::Backspace => {
                drop.filter.pop();
                drop.at = 0;
                if self.is_search(&drop.field) {
                    self.typed_search(&drop.field);
                }
            }
            Key::Char(ch) if press.is_plain() => {
                drop.filter.push(*ch);
                drop.at = 0;
                if self.is_search(&drop.field) {
                    self.typed_search(&drop.field);
                }
            }
            _ => {}
        }
        self.overlays.pop();
        self.overlays.push(Overlay::DropDown(drop));
    }

    /// A drop-down whose options the server filters by what is typed.
    pub(super) fn is_search(&self, field: &str) -> bool {
        matches!(
            self.field_widget(field),
            Some(Widget::DropDown {
                server_search: true,
                ..
            })
        )
    }

    pub(super) fn submit_on_select(&mut self, field: &str) {
        // a date period's from and thru are shown and focused only with no period chosen
        if field.ends_with("#period") && matches!(self.field_widget(field), Some(Widget::DatePeriod { .. })) {
            self.rebuild_focus();
            return;
        }
        // a time range's quick range (`from|thru`) fills its two texts
        if let Some(id) = field.strip_suffix("#range") {
            if matches!(self.field_widget(field), Some(Widget::TimeRange { .. })) {
                let chosen = self.buffer(field).to_string();
                if let Some((from, thru)) = chosen.split_once('|') {
                    self.set_buffer(&format!("{id}#from"), from.to_string());
                    self.set_buffer(&format!("{id}#thru"), thru.to_string());
                }
                return;
            }
        }
        if matches!(
            self.field_widget(field),
            Some(Widget::DropDown {
                submit_on_select: true,
                ..
            })
        ) {
            self.submit_form_of(field, None, false);
        }
    }

    pub(super) fn toggle_value(&mut self, field: &str, value: &str) {
        let mut values: Vec<String> = self
            .buffer(field)
            .split(',')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(str::to_string)
            .collect();
        if let Some(at) = values.iter().position(|item| item == value) {
            values.remove(at);
        } else {
            values.push(value.to_string());
        }
        self.set_buffer(field, values.join(","));
    }

    pub(super) fn picker_key(&mut self, mut picker: Picker, press: &KeyPress) {
        let days = |n: i64| jiff::Span::new().days(n);
        let moved = match &press.key {
            Key::Left => picker.date.checked_add(days(-1)).ok(),
            Key::Right => picker.date.checked_add(days(1)).ok(),
            Key::Up => picker.date.checked_add(days(-7)).ok(),
            Key::Down => picker.date.checked_add(days(7)).ok(),
            Key::PageUp => picker.date.checked_add(jiff::Span::new().months(-1)).ok(),
            Key::PageDown => picker.date.checked_add(jiff::Span::new().months(1)).ok(),
            Key::Home | Key::Char('t') => Some(jiff::ZonedDateTime::now().date()),
            Key::Enter => {
                self.overlays.pop();
                if let Some((format, date_type)) = self.date_format(&picker.key) {
                    let text = forms::date_text(picker.date, self.buffer(&picker.key), &format, &date_type);
                    self.set_buffer(&picker.key, text);
                }
                return;
            }
            Key::Escape | Key::F(4) | Key::F(12) => {
                self.overlays.pop();
                return;
            }
            _ => None,
        };
        if let Some(date) = moved {
            picker.date = date;
        }
        self.overlays.pop();
        self.overlays.push(Overlay::Picker(picker));
    }

    pub(super) fn date_format(&self, key: &str) -> Option<(String, String)> {
        match self.field_widget(key)? {
            Widget::DateTime { format, date_type, .. } => Some((format.clone(), date_type.clone())),
            Widget::DateFind { format, date_type, .. } => Some((format.clone(), date_type.clone())),
            Widget::DatePeriod { time, .. } => {
                Some((String::new(), if *time { "date-time" } else { "date" }.to_string()))
            }
            _ => None,
        }
    }

    pub(super) fn drawer_key(&mut self, at: usize, press: &KeyPress) -> bool {
        let rows = self.drawer_rows();
        let last = rows.len().saturating_sub(1);
        let next = match &press.key {
            Key::Up => at.saturating_sub(1),
            Key::Down => (at + 1).min(last),
            // Modern: Left and Right move as Up and Down do; Enter alone follows.
            Key::Left if self.scheme == KeyScheme::Modern => at.saturating_sub(1),
            Key::Right if self.scheme == KeyScheme::Modern => (at + 1).min(last),
            // a disabled item is no link: the drawer stays open on it
            Key::Enter | Key::Right if rows.get(at).is_some_and(|row| row.disabled) => return true,
            Key::Enter | Key::Right => {
                self.overlays.pop();
                if let Some(url) = rows.get(at).map(|row| row.url.clone()) {
                    self.follow_url(&url);
                }
                return true;
            }
            Key::F(9) => {
                self.overlays.pop();
                self.drawer = Some(false);
                self.keep_drawer(false);
                return true;
            }
            Key::Escape | Key::F(12) | Key::Tab => {
                self.overlays.pop();
                return true;
            }
            _ => return self.keys.action(press) != Some(Action::Quit),
        };
        self.overlays.pop();
        self.overlays.push(Overlay::Drawer(next));
        true
    }

    pub(super) fn open_dropdown(&mut self, key: &str) {
        let current = self.buffer(key).to_string();
        // A search asks as the user types (one of min-length 0 at once, with no text); other remote options load as
        // the list opens.
        let search = self.is_search(key);
        let query = self
            .index
            .option_query(key, &|k| self.edits.get(k).to_string())
            .filter(|_| !search || self.search_min_length(key) == 0);
        if let Some((url, mut params)) = query {
            if search {
                params.insert("term".to_string(), String::new());
                params.insert("pageIndex".to_string(), "0".to_string());
            }
            self.lanes.push(
                Purpose::Options(key.to_string()),
                LinkCall::Options {
                    url,
                    parameters: params,
                },
            );
        }
        let at = self
            .index
            .choices(key)
            .iter()
            .position(|choice| choice.value == current)
            .unwrap_or(0);
        self.overlays.push(Overlay::DropDown(DropDown {
            field: key.to_string(),
            at,
            filter: String::new(),
        }));
    }

    pub(super) fn open_dialog(&mut self, id: &str) {
        self.open_dynamic(id);
        if !self.dialogs_open().contains(&id) {
            self.overlays.push(Overlay::Dialog(id.to_string()));
        }
        self.rebuild_focus();
        self.focus_first_in_scope();
    }

    pub(super) fn open_find(&mut self) {
        let list = self
            .focus()
            .filter(|item| item.kind == FocusKind::List)
            .map(|item| item.key.clone())
            .or_else(|| self.first_list(true));
        let Some(list) = list else {
            return;
        };
        if self.list(&list).is_none_or(|list| list.header_fields.is_empty()) {
            self.set_message("This list has no find fields.".to_string(), false);
            return;
        }
        self.overlays.push(Overlay::Find(list));
        self.rebuild_focus();
        self.focus_first_in_scope();
    }

    pub(super) fn ask_login(&mut self) {
        // whoever signs in starts without the list walked before ([ and ], F5); the walk is never kept past the process
        self.walk = None;
        if !self.overlays.iter().any(|overlay| matches!(overlay, Overlay::Login(_))) {
            // The SSH login name starts the dialog at the password, as an `ssh user@host` prompt would.
            let (username, at) = match (&self.shell.user, &self.login_name) {
                (user, Some(name)) if user.is_empty() => (name.clone(), 1),
                (user, _) => (user.clone(), 0),
            };
            self.overlays.push(Overlay::Login(Login {
                username,
                at,
                ..Login::default()
            }));
            // A server with no accounts yet turns the dialog to setup when it answers; until then it is the login.
            self.lanes.push(Purpose::AdminSetup, LinkCall::InitialAdmin);
        }
    }

    pub(super) fn login_reply(&mut self, result: Result<(), LinkError>) {
        match result {
            Ok(()) => {
                self.overlays.retain(|overlay| !matches!(overlay, Overlay::Login(_)));
                // The screen asked for when the server wanted the login, and the shell for it. A save that was refused
                // is not sent again: its edits stay, and the user saves again.
                let location = self.last_location.clone().unwrap_or_else(|| self.nav.location());
                self.request_shell(if location.path.is_empty() { "/" } else { &location.path });
                self.request_level(&location.path, location.parameters, Intent::Navigate { history: false });
            }
            Err(err) => {
                if let Some(login) = self.login_mut() {
                    login.error = err.to_string();
                    if let LinkError::Code(ask) = err {
                        // The password was right: keep it, and ask for the code.
                        login.code_wanted = true;
                        login.sendable = ask.sendable;
                        login.at = 2;
                    } else {
                        login.password.clear();
                        login.code_wanted = false;
                        login.sendable.clear();
                        login.at = 1;
                    }
                }
            }
        }
    }

    /// The answer to Alt+S in the login dialog: where the code went, or why not.
    pub(super) fn code_sent(&mut self, result: Result<String, LinkError>) {
        if let Some(login) = self.login_mut() {
            // The factor's label is the client's; the server's answer may hold only its id.
            let to = login
                .sendable
                .first()
                .map_or_else(String::new, |factor| factor.label.clone());
            login.error = match result {
                Ok(_) => format!("A code was sent to {to}"),
                Err(err) => format!("No code sent: {err}"),
            };
            login.at = 2;
        }
    }

    fn login_mut(&mut self) -> Option<&mut Login> {
        self.overlays.iter_mut().rev().find_map(|overlay| match overlay {
            Overlay::Login(login) => Some(login),
            _ => None,
        })
    }
}

pub(super) fn filtered(choices: &[Choice], filter: &str) -> Vec<Choice> {
    if filter.is_empty() {
        return choices.to_vec();
    }
    let needle = filter.to_lowercase();
    choices
        .iter()
        .filter(|choice| choice.label.to_lowercase().contains(&needle) || choice.value.to_lowercase().contains(&needle))
        .cloned()
        .collect()
}
