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

//! The agent mode (plans/archive/Screen-TUI-Impl.md Phase 3c, docs/ui/TUI.md "For agents"): the same session, driven one command
//! line at a time by a program rather than a person. Each command runs its keys and requests on this thread, fires the
//! waits for typing to stop, and answers once the screen has settled: no timing to guess, no escape sequences to read.
//! The answer names the place, the focus, any overlay and the message, then gives the screen as text with the focused
//! element in `[[ ]]`; `--json` gives the same as one object, with the focusable elements. Elements are found by id,
//! by number, or by their label, so an agent never counts Tab presses.

use std::collections::BTreeMap;

use moqui_lib::string::url_encode;
use revue::layout::Rect;
use revue::render::{Buffer, Modifier};
use revue::widget::{RenderContext, View};
use serde_json::{json, Value};

use crate::forms::{parameter_keys, FocusItem, FocusKind, Scope};
use crate::keys::{Key, KeyPress, KeyScheme, ACTIONS};
use crate::layout::{TreeMark, TreeRow};
use crate::link::{RawBody, ScreenLink};
use crate::model::{walk, Widget};
use crate::session::{Overlay, Session, TreeState};
use crate::state::{Confirm, ConfirmKind};
use crate::theme::Theme;

use super::AppView;

/// The login dialog's elements while it is on top: its three fields and its button.
const LOGIN_ELEMENTS: [(&str, &str); 4] = [
    ("login.username", "Username"),
    ("login.password", "Password"),
    ("login.code", "Code"),
    ("login.submit", "Log in"),
];

/// The setup's elements, while the dialog creates the first administrator: its five fields, the ADMIN_ADV check and
/// its button.
const SETUP_ELEMENTS: [(&str, &str); 7] = [
    ("login.username", "Username"),
    ("login.password", "Password"),
    ("login.verify", "Password again"),
    ("login.fullName", "Full name"),
    ("login.email", "Email"),
    ("login.joinAdvanced", crate::session::JOIN_ADVANCED),
    ("login.submit", "Create and log in"),
];

/// The setup's elements from another machine: the setup secret of the server's startup log too.
const SETUP_SECRET_ELEMENTS: [(&str, &str); 8] = [
    ("login.username", "Username"),
    ("login.password", "Password"),
    ("login.verify", "Password again"),
    ("login.fullName", "Full name"),
    ("login.email", "Email"),
    ("login.setupSecret", "Setup secret"),
    ("login.joinAdvanced", crate::session::JOIN_ADVANCED),
    ("login.submit", "Create and log in"),
];

/// The elements of the login dialog as it is now.
fn login_elements(login: &crate::session::Login) -> &'static [(&'static str, &'static str)] {
    match &login.setup {
        Some(setup) if setup.secret_required => &SETUP_SECRET_ELEMENTS,
        Some(_) => &SETUP_ELEMENTS,
        None => &LOGIN_ELEMENTS,
    }
}

/// The commands, for `help` and for an unknown command's answer.
pub const AGENT_HELP: &str =
    "Commands (an element is its id, its number from `elements`, as #3, or whole words of its label):
  look                     the screen again
  key <chord>...           keys: F10 Enter Esc Tab Shift+Tab Up Down PgDn Space Ctrl+K Alt+M F4 ...; a screen key (key h, key H)
  key [ | key ]            the record before or after this one in the list it was opened from (n of m: `help`)
  type <text>              characters as typed; \\r is Enter, \\t is Tab
  go <path[?query]>        go to a screen
  focus <element>          move the focus to an element
  set <element> <value>    replace a field's value; a drop-down or radio takes a choice's value or label
  do <element>             focus an element and press Enter: a button, link, list row, menu (a check or radio is set)
  do <path>                open a tree's row by its path or text (a folder opens or closes)
  do Find [list]           open a list's find fields (set them, then do Find again to filter)
  find <text>              move to the text on the screen, a list row's or an editor's included (as /)
  elements                 the focusable elements: number, kind, id, label, value, its screen key
  size <cols>x<rows>       the drawing size (a tall one shows long lists whole)
  format text|json         how answers are written; --json on one command for that one
  help                     this list, the keys of the scheme and the screen's own
  close                    end the session";

/// Where a session stands, for [`Agent::follow`]: the path and parameters, every field's value by buffer key, the open
/// dialogs and the focus.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub path: String,
    pub parameters: BTreeMap<String, String>,
    pub values: BTreeMap<String, String>,
    pub dialogs: Vec<String>,
    pub focus: String,
}

/// A field whose value differs from what the screen came with ([`Agent::changed_fields`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChangedField {
    pub dom_id: String,
    /// The request name the browser posts it by.
    pub name: String,
    pub label: String,
    pub key: String,
    pub original: String,
    pub proposed: String,
}

/// One command's answer: whether it did what was asked, and the text to write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentAnswer {
    pub ok: bool,
    pub text: String,
}

pub struct Agent<L: ScreenLink> {
    view: AppView<L>,
    columns: u16,
    rows: u16,
    json: bool,
    closed: bool,
    /// Mark the elements that write with `[needs approval]`: an agent whose writes the server holds.
    marks_writes: bool,
    /// Notifications the link pushed since the last command, applied before the next answer.
    pushes: std::sync::mpsc::Receiver<crate::link::Push>,
    _subscription: Option<crate::link::Subscription>,
}

impl<L: ScreenLink> Agent<L> {
    /// A session on `path`, drawn at `columns` by `rows`, settled.
    pub fn open(link: L, path: &str, columns: u16, rows: u16) -> Self {
        let (push_tx, pushes) = std::sync::mpsc::channel();
        let subscription = link.subscribe(std::sync::Arc::new(move |push| {
            let _ = push_tx.send(push);
        }));
        let mut view = AppView::with_session(Session::start(path), link);
        // Plain text is all an agent reads; the theme only has to keep the focus in reverse video.
        view.set_theme(Theme::default());
        view.session_mut().resize(columns, rows);
        view.session_mut().set_pushed(subscription.is_some());
        view.session_mut().set_assist_links(false);
        // Classic keys whatever the user chose, so an agent's `key Right` and the documented steps mean one thing.
        view.session_mut().set_key_scheme_override(Some(KeyScheme::Classic));
        let mut agent = Self {
            view,
            columns,
            rows,
            json: false,
            closed: false,
            marks_writes: false,
            pushes,
            _subscription: subscription,
        };
        agent.settle();
        agent
    }

    /// Use `scheme`'s keys (`moqui tui --agent --keys`); an agent starts with Classic.
    pub fn set_key_scheme(&mut self, scheme: KeyScheme) {
        self.view.session_mut().set_key_scheme_override(Some(scheme));
    }

    /// Answer in JSON from now on.
    pub fn set_json(&mut self, json: bool) {
        self.json = json;
    }

    /// Mark the buttons and links that write with `[needs approval]` in the text answers: for an agent whose renders
    /// hold every write for the user's approval (plans/archive/LLM-A2A-Assist.md 4.7). JSON answers always say `writes`.
    pub fn set_marks_writes(&mut self, marks: bool) {
        self.marks_writes = marks;
    }

    /// The drawing size.
    pub fn drawing_size(&self) -> (u16, u16) {
        (self.columns, self.rows)
    }

    /// The user quit (Ctrl+Q) or sent `close`.
    pub fn closed(&self) -> bool {
        self.closed
    }

    pub fn session(&self) -> &Session {
        self.view.session()
    }

    /// Hand pending files to the caller's download policy and report its result on the message line. The CLI saves
    /// on the user's machine; a server-hosted agent can refuse file writes instead.
    pub fn finish_downloads(&mut self, mut save: impl FnMut(&RawBody) -> Result<String, String>) -> bool {
        let downloads = self.view.session_mut().take_downloads();
        let any = !downloads.is_empty();
        for body in downloads {
            self.view.session_mut().saved(save(&body));
        }
        any
    }

    /// [`Self::run`], then the downloads the command started are saved with `save`. With any saved, the answer is the
    /// screen after them, in the command's format, so it carries the saved-file message.
    pub fn run_saving(&mut self, line: &str, save: impl FnMut(&RawBody) -> Result<String, String>) -> AgentAnswer {
        let answer = self.run(line);
        if !self.finish_downloads(save) {
            return answer;
        }
        self.answer(Ok(()), self.wants_json(line))
    }

    /// Whether a command line is answered as JSON: `--json` on the line, or `format json`.
    fn wants_json(&self, line: &str) -> bool {
        self.json || line.split_whitespace().any(|word| word == "--json")
    }

    /// The answer for the screen as it is: `look`.
    pub fn look(&self) -> AgentAnswer {
        self.answer(Ok(()), self.json)
    }

    /// Run one command line and answer it. A command that fails leaves the session as it was, as far as it got.
    pub fn run(&mut self, line: &str) -> AgentAnswer {
        let json = self.wants_json(line);
        let mut words: Vec<&str> = line.split_whitespace().collect();
        words.retain(|word| *word != "--json");
        let command = words.first().copied().unwrap_or("look");
        // The rest of the line after the command word, spaces kept: `type` and `set` values may hold them.
        let rest = line
            .trim_start()
            .strip_prefix(command)
            .unwrap_or("")
            .replace("--json", "")
            .trim()
            .to_string();
        if self.closed {
            return self.answer(Err("the session is closed".to_string()), json);
        }
        while let Ok(push) = self.pushes.try_recv() {
            self.view.session_mut().on_push(&push);
        }
        let result = match command {
            "look" => Ok(()),
            "key" | "keys" => self.keys(&words[1..]),
            "type" => {
                self.type_text(&unescape(&rest));
                Ok(())
            }
            "go" => self.go(&rest),
            "focus" => self.target(&rest).map(|key| {
                self.view.session_mut().focus_key(&key);
            }),
            "set" if self.login().is_some() => self.set_login(&rest),
            "set" => self.set(&rest),
            "do" if self.login().is_some() => self.do_login(&rest),
            "do" => match self.session().confirm().map(Confirm::choices) {
                // A confirm's choices are not elements: `do Yes` moves to the choice, then Enter.
                Some(choices) => self.confirm(choices, &rest),
                None => self.press_named(&rest),
            },
            "find" => {
                // As `/`, but `/` in a focused text field is a character of its value.
                self.view.session_mut().open_text_search();
                self.type_text(&rest);
                self.press(KeyPress::plain(Key::Enter));
                let message = self.session().message().to_string();
                if message.starts_with("Found") {
                    Ok(())
                } else {
                    Err(message)
                }
            }
            "elements" => {
                let text = self.elements_text();
                return if json {
                    self.answer(Ok(()), true)
                } else {
                    AgentAnswer {
                        ok: true,
                        text: format!("{text}\n--- ok"),
                    }
                };
            }
            "size" => self.size(&rest),
            "format" => match rest.as_str() {
                "json" => {
                    self.json = true;
                    Ok(())
                }
                "text" => {
                    self.json = false;
                    Ok(())
                }
                _ => Err("format is text or json".to_string()),
            },
            "help" => {
                let map = self.session().keys();
                let keys = ACTIONS
                    .into_iter()
                    .filter_map(|action| {
                        let chords: Vec<String> = map.chords(action).iter().map(|press| press.label()).collect();
                        (!chords.is_empty()).then(|| format!("  {:<16} {}", action.title(), chords.join(", ")))
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                // the screen's own keys (a link's, a dialog's, a submit's `shortcut`) as they act now, and [ ] while the
                // record is one of the list it was opened from
                let session = self.session();
                let mut own: Vec<String> = session
                    .shortcuts()
                    .into_iter()
                    .map(|shortcut| format!("  {:<16} {}", shortcut.label, shortcut.key))
                    .collect();
                if let Some((_, place)) = session.walk_place() {
                    own.push(format!("  {:<16} [ ]  ({place})", "Previous / next record"));
                }
                let own = if own.is_empty() {
                    String::new()
                } else {
                    format!("\n\nThis screen's own keys:\n{}", own.join("\n"))
                };
                return AgentAnswer {
                    ok: true,
                    text: format!("{AGENT_HELP}\n\nKeys on this screen:\n{keys}{own}\n--- ok"),
                };
            }
            "close" | "quit" => {
                self.closed = true;
                return AgentAnswer {
                    ok: true,
                    text: "closed\n--- ok".to_string(),
                };
            }
            other => Err(format!("unknown command {other}; try help")),
        };
        self.settle();
        self.answer(result, json)
    }

    /// Choose `wanted` in the open confirm dialog, by its text, and press Enter.
    fn confirm(&mut self, choices: &[&str], wanted: &str) -> Result<(), String> {
        let lower = wanted.to_lowercase();
        let Some(at) = choices.iter().position(|choice| choice.to_lowercase() == lower) else {
            return Err(format!("the confirm's choices are {}", choices.join(", ")));
        };
        for _ in 0..choices.len() {
            if self.session().confirm_choice() == Some(choices[at]) {
                break;
            }
            self.press(KeyPress::plain(Key::Right));
        }
        self.press(KeyPress::plain(Key::Enter));
        Ok(())
    }

    fn press(&mut self, press: KeyPress) {
        if self.view.on_key(&press) {
            self.closed = true;
        }
        self.settle();
    }

    fn keys(&mut self, chords: &[&str]) -> Result<(), String> {
        if chords.is_empty() {
            return Err("key needs at least one key".to_string());
        }
        let presses: Vec<KeyPress> = chords
            .iter()
            .map(|chord| KeyPress::parse(chord).ok_or_else(|| format!("no key {chord}")))
            .collect::<Result<_, _>>()?;
        for press in presses {
            self.press(press);
            if self.closed {
                break;
            }
        }
        Ok(())
    }

    fn type_text(&mut self, text: &str) {
        // characters as typed: never a screen key, even in a field a focus-field placed
        self.view.session_mut().forget_placed();
        for ch in text.chars() {
            let key = match ch {
                '\r' | '\n' => Key::Enter,
                '\t' => Key::Tab,
                other => Key::Char(other),
            };
            self.press(KeyPress::plain(key));
        }
    }

    fn go(&mut self, path: &str) -> Result<(), String> {
        if !path.starts_with('/') {
            return Err("go takes a path from the root, as /apps/...".to_string());
        }
        self.view.session_mut().navigate(path, true);
        Ok(())
    }

    fn size(&mut self, text: &str) -> Result<(), String> {
        let (columns, rows) = text
            .split_once('x')
            .and_then(|(columns, rows)| Some((columns.parse::<u16>().ok()?, rows.parse::<u16>().ok()?)))
            .filter(|(columns, rows)| (40..=500).contains(columns) && (10..=500).contains(rows))
            .ok_or_else(|| "size is <cols>x<rows>, 40 to 500 by 10 to 500".to_string())?;
        self.columns = columns;
        self.rows = rows;
        self.view.session_mut().resize(columns, rows);
        Ok(())
    }

    /// `set <element> <value>`: the element is the longest leading run of words that names one, so a label with spaces
    /// works without quotes. When no run names one, the error is about the first word or words that name an element
    /// out of reach (a closed dialog's field, a list's find field), else about the whole line.
    ///
    /// `set <element>` with no value, or with `""` (or `''`) as its value, empties the element.
    fn set(&mut self, rest: &str) -> Result<(), String> {
        let mut words: Vec<&str> = rest.split_whitespace().collect();
        let emptied = matches!(words.last(), Some(&("\"\"" | "''")));
        if emptied {
            words.pop();
        }
        if words.is_empty() {
            return Err("set takes an element and a value".to_string());
        }
        if emptied || words.len() == 1 {
            let name = words.join(" ");
            return match self.resolve(&name) {
                Some(key) => self.set_key(&key, String::new()),
                None => Err(self.hidden_place(&name).unwrap_or_else(|| self.not_named(&name))),
            };
        }
        let found = (1..words.len()).rev().find_map(|split| {
            let key = self.resolve(&words[..split].join(" "))?;
            Some((key, words[split..].join(" ")))
        });
        let Some((key, value)) = found else {
            let hidden = (1..words.len())
                .rev()
                .find_map(|split| self.hidden_place(&words[..split].join(" ")));
            // else the shortest leading words that are near a label, as the name meant
            let near = || {
                (1..words.len()).find_map(|split| {
                    let name = words[..split].join(" ");
                    (!self.suggest(&name).is_empty()).then(|| self.not_named(&name))
                })
            };
            return Err(hidden.or_else(near).unwrap_or_else(|| {
                format!("no element is named by the start of {rest:?}; write set <element> <value> with a label from elements")
            }));
        };
        self.set_key(&key, value)
    }

    /// Set one element, named whole (its label, id or #n), to `value`: the structured `set` of a caller that has the
    /// name and the value apart, so neither is guessed from the words.
    pub fn set_field(&mut self, element: &str, value: &str) -> AgentAnswer {
        if self.closed {
            return self.answer(Err("the session is closed".to_string()), self.json);
        }
        while let Ok(push) = self.pushes.try_recv() {
            self.view.session_mut().on_push(&push);
        }
        let result = if self.login().is_some() {
            self.set_login(&format!("{element} {value}"))
        } else {
            // a find field of a list whose find is closed: open it first, as a person does before typing in it
            if let Some(list) = self.closed_find_of(element.trim(), value) {
                let _ = self.open_find(&list);
            }
            self.resolve_one(element.trim())
                .and_then(|key| self.set_key(&key, value.to_string()))
        };
        self.settle();
        self.answer(result, self.json)
    }

    /// The list whose find holds the field `name` names (its label or id), when that find is closed. A closed dialog's
    /// field of the same name is as likely meant, unless `value` is a find's pattern (`john%`, `%acme%`).
    fn closed_find_of(&self, name: &str, value: &str) -> Option<String> {
        let wanted = name.trim().to_lowercase();
        if wanted.is_empty() || !matches!(self.named(name), Named::None) {
            return None;
        }
        let open = match self.session().top_overlay() {
            Some(Overlay::Find(list)) => Some(list.clone()),
            _ => None,
        };
        let index = self.session().index();
        let named = |item: &&FocusItem| {
            self.label(item).trim_end_matches('…').trim().to_lowercase() == wanted || item.key.to_lowercase() == wanted
        };
        // a closed dialog's field of the same name is as likely meant (its form is what "fill in" opens): no guess, but
        // for a value only a find takes
        let dialogs = self.session().dialogs_open();
        let pattern = value.trim().ends_with('%');
        if !pattern
            && index
                .order
                .iter()
                .filter(named)
                .any(|item| matches!(&item.scope, Scope::Dialog(id) if !dialogs.contains(&id.as_str())))
        {
            return None;
        }
        index.order.iter().filter(named).find_map(|item| match &item.scope {
            Scope::Find(list) if open.as_deref() != Some(list.as_str()) => Some(list.clone()),
            _ => None,
        })
    }

    /// A text find field's value written as `data` takes it: `john%` begins with john, `%acme%` contains acme. The
    /// field's operator is set to match and the `%` taken off; any other value, or another field, is left as it is.
    fn find_pattern(&mut self, key: &str, value: String) -> String {
        let text_find = self.item(key).is_some_and(|item| {
            matches!(
                self.session().index().fields.get(&item.node).map(|field| &field.widget),
                Some(Widget::TextFind { .. })
            )
        });
        let inner = value.trim_matches('%');
        if !text_find || inner.is_empty() || inner.contains('%') || !value.ends_with('%') {
            return value;
        }
        let op = if value.starts_with('%') { "contains" } else { "begins" };
        let field = key.split('#').next().unwrap_or(key);
        self.view
            .session_mut()
            .set_buffer(&format!("{field}#op"), op.to_string());
        inner.to_string()
    }

    fn set_key(&mut self, key: &str, value: String) -> Result<(), String> {
        let key = key.to_string();
        let kind = self.item(&key).map(|item| item.kind);
        self.view.session_mut().focus_key(&key);
        match kind {
            Some(FocusKind::Text) => {
                let value = self.find_pattern(&key, value);
                self.view.session_mut().set_buffer(&key, value);
                Ok(())
            }
            Some(FocusKind::DropDown) => self.choose(&key, &value),
            Some(FocusKind::Check) => {
                if self.session().buffer(&key) != value {
                    self.press(KeyPress::plain(Key::Char(' ')));
                }
                Ok(())
            }
            Some(FocusKind::Radio) => self.choose_radio(&key, &value),
            _ => Err(format!("{key} is not a field to set; use do or key")),
        }
    }

    /// A drop-down's choice, as a person makes it: F4, the text to narrow the list, Enter. Then the value it took is
    /// checked against what was asked.
    fn choose(&mut self, key: &str, wanted: &str) -> Result<(), String> {
        let before = self.session().overlays().len();
        self.press(KeyPress::plain(Key::F(4)));
        if !matches!(self.session().top_overlay(), Some(Overlay::DropDown(_))) {
            // whatever F4 opened instead is closed again, so no list is left open
            if self.session().overlays().len() > before {
                self.press(KeyPress::plain(Key::Escape));
            }
            return Err(format!("{key} did not open its choices"));
        }
        if self.session().is_multi_choice(key) {
            return self.choose_many(key, wanted);
        }
        self.type_text(wanted);
        let choices = self.session().dropdown_choices();
        let lower = wanted.to_lowercase();
        let Some(first) = choices.first().cloned() else {
            self.press(KeyPress::plain(Key::Escape));
            return Err(format!("no choice of {key} matches {wanted:?}"));
        };
        let exact = choices
            .iter()
            .position(|choice| choice.value == wanted || choice.label.to_lowercase() == lower);
        for _ in 0..exact.unwrap_or(0) {
            self.press(KeyPress::plain(Key::Down));
        }
        self.press(KeyPress::plain(Key::Enter));
        let took = self.session().buffer(key).to_string();
        let chosen = exact.and_then(|at| choices.get(at)).unwrap_or(&first);
        if took == chosen.value {
            Ok(())
        } else {
            Err(format!("{key} took {took:?}, not {wanted:?}"))
        }
    }

    /// A multiple drop-down's choices, with its list open: `wanted` is values or labels separated by commas (empty for
    /// none), each found among its choices, then the list is closed and they are its value. Enter in its list toggles
    /// nothing, so the one-choice way would choose nothing (or the wrong one) and leave it as it was.
    fn choose_many(&mut self, key: &str, wanted: &str) -> Result<(), String> {
        let choices = self.session().dropdown_choices();
        let mut values = Vec::new();
        for part in wanted.split(',').map(str::trim).filter(|part| !part.is_empty()) {
            let lower = part.to_lowercase();
            let found = choices.iter().find(|choice| choice.value == part).or_else(|| {
                choices
                    .iter()
                    .find(|choice| choice.label.trim().to_lowercase() == lower)
            });
            match found {
                Some(choice) => values.push(choice.value.clone()),
                None => {
                    self.press(KeyPress::plain(Key::Escape));
                    return Err(format!("no choice of {key} is {part:?}"));
                }
            }
        }
        self.press(KeyPress::plain(Key::Escape));
        self.view.session_mut().set_buffer(key, values.join(","));
        self.settle();
        Ok(())
    }

    /// A radio's option, by its value or its label (ignoring case), chosen as a person does: Right until it is on.
    fn choose_radio(&mut self, key: &str, wanted: &str) -> Result<(), String> {
        let choices = self.session().index().choices(key).to_vec();
        let lower = wanted.trim().to_lowercase();
        let Some(choice) = choices.iter().find(|choice| choice.value == wanted).or_else(|| {
            choices
                .iter()
                .find(|choice| choice.label.trim().to_lowercase() == lower)
        }) else {
            let options: Vec<&str> = choices.iter().map(|choice| choice.label.as_str()).collect();
            return Err(format!(
                "no option of {key} is {wanted:?}; its options are {}",
                options.join(", ")
            ));
        };
        for _ in 0..=choices.len() {
            if self.session().buffer(key) == choice.value {
                return Ok(());
            }
            self.press(KeyPress::plain(Key::Right));
        }
        Err(format!("{key} took {:?}, not {wanted:?}", self.session().buffer(key)))
    }

    fn item(&self, key: &str) -> Option<&FocusItem> {
        self.session().focus_order().iter().find(|item| item.key == key)
    }

    fn target(&self, text: &str) -> Result<String, String> {
        if text.is_empty() {
            return Err("name an element: its id, #n from elements, or its label".to_string());
        }
        self.resolve_one(text)
    }

    /// The element `text` names, or why none: not here (see [`Self::not_here`]), or more than one holds its words.
    fn resolve_one(&self, text: &str) -> Result<String, String> {
        match self.named(text) {
            Named::One(key) => Ok(key),
            Named::Many(labels) => Err(format!(
                "{text:?} names more than one element: {}; write the whole label, the id or #n",
                labels.join(", ")
            )),
            Named::None => Err(self.not_here(text)),
        }
    }

    /// `do <element>`: focus it and press Enter. `do Find` (or `do Find <list>`) where no element is named so opens a
    /// list's find fields, and in the open find it finds.
    fn press_named(&mut self, text: &str) -> Result<(), String> {
        let lower = text.trim().to_lowercase();
        let finding = matches!(self.session().top_overlay(), Some(Overlay::Find(_)));
        if finding && lower == "find" {
            return self.submit_find();
        }
        match self.named(text) {
            Named::One(key) => {
                let kind = self.item(&key).map(|item| item.kind);
                if let Some(kind @ (FocusKind::Check | FocusKind::Radio)) = kind {
                    // Enter on a check or a radio submits its form: never what `do` on a choice means.
                    let label = self
                        .item(&key)
                        .map(|item| self.label(item))
                        .unwrap_or_else(|| key.clone());
                    return Err(format!(
                        "{label} ({}) is a choice, not something to press; use set {key} <value>",
                        Self::kind_name(kind)
                    ));
                }
                self.view.session_mut().focus_key(&key);
                // Enter in an editor is a line break in its text, never what `do` means: the focus is enough
                if !(kind == Some(FocusKind::Component) && self.session().enter_writes_in(&key)) {
                    self.press(KeyPress::plain(Key::Enter));
                }
                Ok(())
            }
            Named::None if lower == "find" || lower.starts_with("find ") => {
                let list = text.trim().get("find".len()..).unwrap_or_default();
                self.open_find(list.trim())
            }
            // a subscreen tab is no element: its title opens it, as Alt+N does (a tab past the ninth has no key)
            Named::None if self.open_tab(text) => Ok(()),
            // a tree's row by its path or its whole text, before a list's row that only holds the text
            Named::None if self.open_tree_row(text, TreeMatch::Whole)? => Ok(()),
            // a row's text (its id, say) names the row: move to it as `find` does, then open it with Enter
            Named::None if self.open_row(text) => Ok(()),
            Named::None if self.open_tree_row(text, TreeMatch::Part)? => Ok(()),
            _ => self.resolve_one(text).map(|_| ()),
        }
    }

    /// The subscreen tab `text` names (its title, or the one title holding it), opened. False when none is named.
    fn open_tab(&mut self, text: &str) -> bool {
        let Some(at) = self.session().tab_named(undecorated(text)) else {
            return false;
        };
        let opened = self.view.session_mut().open_tab(at);
        if opened {
            self.settle();
        }
        opened
    }

    /// A list row whose text holds `text`: moved to as `find` moves, and opened with Enter when the move lands on a list.
    /// False, with nothing pressed, when no list row holds it (the search is closed again).
    fn open_row(&mut self, text: &str) -> bool {
        let text = undecorated(text);
        let lists = self
            .session()
            .focus_order()
            .iter()
            .any(|item| item.kind == FocusKind::List);
        if text.is_empty() || !lists {
            return false;
        }
        self.view.session_mut().open_text_search();
        self.type_text(text);
        self.press(KeyPress::plain(Key::Enter));
        let found = self.session().message().starts_with("Found");
        let on_list = self.session().focus_kind() == Some(FocusKind::List);
        if !(found && on_list) {
            return false;
        }
        self.press(KeyPress::plain(Key::Enter));
        true
    }

    /// The tree rows `text` names: the tree's id, the row's place and its key.
    fn tree_rows_named(&self, text: &str, by: TreeMatch) -> Vec<(String, usize, String)> {
        let wanted = tree_name(text);
        let mut found = Vec::new();
        if wanted.is_empty() {
            return found;
        }
        let order = self.session().focus_order();
        for item in order.iter().filter(|item| item.kind == FocusKind::Tree) {
            let rows = self.session().tree(&item.key).map(TreeState::rows).unwrap_or_default();
            let named = |test: &dyn Fn(&TreeRow) -> bool| -> Vec<(String, usize, String)> {
                rows.iter()
                    .enumerate()
                    .filter(|(_, row)| test(row))
                    .map(|(at, row)| (item.key.clone(), at, row.key.clone()))
                    .collect()
            };
            match by {
                // a path is one row; the same text may be in several folders
                TreeMatch::Whole => {
                    let mut whole = named(&|row| tree_name(&row.key) == wanted);
                    if whole.is_empty() {
                        whole = named(&|row| tree_name(&row.text) == wanted);
                    }
                    found.extend(whole);
                }
                TreeMatch::Part => found.extend(named(&|row| holds_words(&row.text.to_lowercase(), &wanted))),
            }
        }
        found
    }

    /// A tree's row that `text` names, moved to and pressed: a leaf is followed, a folder opens or closes. A path whose
    /// folders are closed opens them on the way. False when none is named, an error when several are.
    fn open_tree_row(&mut self, text: &str, by: TreeMatch) -> Result<bool, String> {
        if matches!(by, TreeMatch::Whole) && self.tree_rows_named(text, by).is_empty() {
            self.open_folders_to(&tree_name(text));
        }
        let found = self.tree_rows_named(text, by);
        let [(tree, at, _)] = found.as_slice() else {
            if found.is_empty() {
                return Ok(false);
            }
            let more = found.len().saturating_sub(5);
            let keys: Vec<&str> = found.iter().take(5).map(|(_, _, key)| key.as_str()).collect();
            let tail = if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            };
            return Err(format!(
                "{text:?} names more than one row of a tree: {}{tail}; write the row's path",
                keys.join(", ")
            ));
        };
        if !self.view.session_mut().focus_tree_row(tree, *at) {
            return Ok(false);
        }
        self.press(KeyPress::plain(Key::Enter));
        Ok(true)
    }

    /// Open the closed folders on the way to the path `wanted` in a tree whose rows' keys are paths, as far as they go.
    fn open_folders_to(&mut self, wanted: &str) {
        for _ in 0..TREE_DEPTH {
            let next = self
                .session()
                .focus_order()
                .iter()
                .filter(|item| item.kind == FocusKind::Tree)
                .find_map(|item| {
                    let rows = self.session().tree(&item.key)?.rows();
                    let at = rows.iter().position(|row| {
                        row.mark == TreeMark::Closed
                            && wanted
                                .strip_prefix(&tree_name(&row.key))
                                .is_some_and(|rest| rest.starts_with('/'))
                    })?;
                    Some((item.key.clone(), at))
                });
            let Some((tree, at)) = next else {
                return;
            };
            if !self.view.session_mut().focus_tree_row(&tree, at) {
                return;
            }
            self.press(KeyPress::plain(Key::Right));
        }
    }

    /// Open the find fields of the list `which` (its id or label), else of the first list that has them, as `f` on the
    /// list does.
    fn open_find(&mut self, which: &str) -> Result<(), String> {
        let index = self.session().index();
        let lists: Vec<(String, String)> = self
            .session()
            .focus_order()
            .iter()
            .filter(|item| item.kind == FocusKind::List)
            .filter(|item| {
                index
                    .lists
                    .get(&item.key)
                    .is_some_and(|list| !list.header_fields.is_empty())
            })
            .map(|item| (item.key.clone(), self.label(item).to_lowercase()))
            .collect();
        let wanted = which.to_lowercase();
        let Some((list, _)) = lists
            .iter()
            .find(|(id, label)| wanted.is_empty() || id.to_lowercase() == wanted || label.contains(&wanted))
            .cloned()
        else {
            return Err(if lists.is_empty() {
                "no list here has find fields".to_string()
            } else {
                format!(
                    "no list {which:?} has find fields; the lists with find fields are {}",
                    lists.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>().join(", ")
                )
            });
        };
        self.view.session_mut().focus_key(&list);
        self.press(KeyPress::plain(Key::Char('f')));
        if matches!(self.session().top_overlay(), Some(Overlay::Find(_))) {
            Ok(())
        } else {
            Err(format!("the find of {list} did not open"))
        }
    }

    /// In the open find, find: Enter in its first field (or its button), which reloads the list with the fields.
    fn submit_find(&mut self) -> Result<(), String> {
        let key = self
            .session()
            .focus_order()
            .iter()
            .find(|item| matches!(item.kind, FocusKind::Text | FocusKind::Button | FocusKind::Check))
            .map(|item| item.key.clone())
            .ok_or_else(|| "the find has no field to find from".to_string())?;
        self.view.session_mut().focus_key(&key);
        self.press(KeyPress::plain(Key::Enter));
        Ok(())
    }

    /// The error for a name that finds no element here: where it is when it is out of reach, else the nearest.
    fn not_here(&self, text: &str) -> String {
        self.hidden_place(text).unwrap_or_else(|| self.not_named(text))
    }

    /// Where an element named `text` is when it is not in reach now: a field of a closed dialog (open it with the
    /// dialog's button), or a find field of a list (open the find first).
    fn hidden_place(&self, text: &str) -> Option<String> {
        let wanted = text.trim().to_lowercase();
        if wanted.is_empty() {
            return None;
        }
        let session = self.session();
        let index = session.index();
        let open = session.dialogs_open();
        let finding = match session.top_overlay() {
            Some(Overlay::Find(list)) => Some(list.as_str()),
            _ => None,
        };
        let tidy = |label: String| label.trim_end_matches('…').trim().to_lowercase();
        let named: Vec<_> = index
            .order
            .iter()
            .filter(|item| tidy(self.label(item)) == wanted || item.key.to_lowercase() == wanted)
            .collect();
        let find = named.iter().find_map(|item| match &item.scope {
            Scope::Find(list) if finding != Some(list.as_str()) => Some(list.clone()),
            _ => None,
        });
        let dialog = named.iter().find_map(|item| match &item.scope {
            Scope::Dialog(id) if !open.contains(&id.as_str()) => {
                let title = index.dialogs.get(id).cloned().unwrap_or_else(|| id.clone());
                let button = index
                    .order
                    .iter()
                    .find(|candidate| candidate.kind == FocusKind::Dialog && candidate.key == *id)
                    .map(|candidate| self.label(candidate).trim_end_matches('…').trim().to_string())
                    .filter(|label| !label.is_empty())
                    .unwrap_or_else(|| title.clone());
                Some((title, button))
            }
            _ => None,
        });
        // a name both have is not guessed, but both are named: filtering the list is a read, while the dialog is most
        // often a create nobody asked for (a user list's Username find and its Create User Account dialog)
        match (find, dialog) {
            (Some(list), Some((title, button))) => Some(format!(
                "{text} is a find field of the list {list} (to filter: do Find, set it, then do Find) and a field of \
                 the dialog \"{title}\", which is closed (to fill it: open it first with do \"{button}\", then set it)"
            )),
            (Some(list), None) => Some(format!(
                "{text} is a find field of the list {list}; do Find to open its find, set it, then do Find to filter"
            )),
            (None, Some((title, button))) => Some(format!(
                "{text} is a field of the dialog \"{title}\", which is closed; open it first with do \"{button}\", then set it"
            )),
            (None, None) => None,
        }
    }

    /// The error for a name that finds no element, with the nearest labels when some are near.
    fn not_named(&self, text: &str) -> String {
        let near = self.suggest(text);
        if near.is_empty() {
            format!("no element named {text:?}; see elements")
        } else {
            format!("no element named {text:?}; did you mean: {}?", near.join(", "))
        }
    }

    /// Up to three elements whose labels are nearest to `text`, as `Label (kind)`: by edit distance over the lowercase
    /// labels, a shared start counting as nearer, none further than about half the text.
    pub fn suggest(&self, text: &str) -> Vec<String> {
        let wanted = text.trim().to_lowercase();
        if wanted.is_empty() {
            return Vec::new();
        }
        let limit = (wanted.chars().count() / 2).max(2);
        let mut scored: Vec<(usize, String)> = Vec::new();
        for item in self.session().focus_order() {
            let label = self.label(item);
            let lower = label.trim_end_matches('…').trim().to_lowercase();
            if lower.is_empty() {
                continue;
            }
            let distance = edit_distance(&wanted, &lower);
            let prefix = lower.starts_with(&wanted) || wanted.starts_with(&lower);
            let shared = lower
                .split_whitespace()
                .any(|word| wanted.split_whitespace().any(|w| w == word));
            if distance > limit && !prefix && !shared {
                continue;
            }
            let score = distance
                .saturating_sub(if prefix { limit } else { 0 })
                .saturating_sub(usize::from(shared));
            let shown = format!("{label} ({})", Self::kind_name(item.kind));
            if !scored.iter().any(|(_, seen)| *seen == shown) {
                scored.push((score, shown));
            }
        }
        scored.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1)));
        scored.into_iter().take(3).map(|(_, shown)| shown).collect()
    }

    /// An element by `#n`, by its key, or by its label, when exactly one is meant.
    fn resolve(&self, text: &str) -> Option<String> {
        match self.named(text) {
            Named::One(key) => Some(key),
            _ => None,
        }
    }

    /// The element `text` names: by `#n`, by its key, by the same label (the first, as rows repeat their links), then
    /// by a label that holds the text as whole words. A label holding it in part of a word (`No` in `Notify`) names
    /// nothing, and the text held by more than one label is [`Named::Many`]: a guess there pressed the wrong control.
    fn named(&self, text: &str) -> Named {
        let order = self.session().focus_order();
        if let Some(n) = text.strip_prefix('#').and_then(|n| n.parse::<usize>().ok()) {
            return n
                .checked_sub(1)
                .and_then(|n| order.get(n))
                .map_or(Named::None, |item| Named::One(item.key.clone()));
        }
        if let Some(item) = order.iter().find(|item| item.key == text) {
            return Named::One(item.key.clone());
        }
        // a button as the screen draws it, `< Find >` or `[Find]`, names the button
        let lower = undecorated(text).to_lowercase();
        if lower.is_empty() {
            return Named::None;
        }
        let labelled: Vec<(&FocusItem, String)> = order
            .iter()
            .map(|item| (item, self.label(item).to_lowercase()))
            .collect();
        let tidy = |label: &str| label.trim_end_matches('…').trim().to_string();
        if let Some((item, _)) = labelled
            .iter()
            .find(|(_, label)| tidy(label) == lower)
            .or_else(|| labelled.iter().find(|(item, _)| item.key.to_lowercase() == lower))
        {
            return Named::One(item.key.clone());
        }
        let holding: Vec<&(&FocusItem, String)> = labelled
            .iter()
            .filter(|(_, label)| holds_words(label, &lower))
            .collect();
        match holding.as_slice() {
            [] => Named::None,
            [(item, _)] => Named::One(item.key.clone()),
            many => {
                let mut shown: Vec<String> = Vec::new();
                for (item, _) in many {
                    let one = format!("{} ({})", self.label(item), Self::kind_name(item.kind));
                    if !shown.contains(&one) {
                        shown.push(one);
                    }
                }
                // The same link on every row is one name, not a choice to make: the first, as an exact label.
                if shown.len() == 1 {
                    return Named::One(many[0].0.key.clone());
                }
                Named::Many(shown)
            }
        }
    }

    /// What an element says: a field's title, a link's or button's text, a dialog's title, a menu's text, else the text
    /// of its node. A check or radio with a blank title (`title=" "`) and one option says that option's text, as it is
    /// drawn.
    fn label(&self, item: &FocusItem) -> String {
        let index = self.session().index();
        let part = item.key.split_once('#').map(|(_, part)| part);
        let found = match item.kind {
            FocusKind::Text | FocusKind::DropDown | FocusKind::Check | FocusKind::Radio => {
                index.fields.get(&item.node).map(|field| {
                    let title = match (field.title.trim(), &field.widget) {
                        ("", Widget::Check { options, .. } | Widget::Radio { options, .. }) if options.len() == 1 => {
                            options[0].label.trim()
                        }
                        (title, _) => title,
                    };
                    match part {
                        Some(part) if title.is_empty() => part.to_string(),
                        Some(part) => format!("{title} ({part})"),
                        None => title.to_string(),
                    }
                })
            }
            FocusKind::Link | FocusKind::Button => {
                index.links.get(&item.key).map(|link| link.text.clone()).or_else(|| {
                    // A submit or reset field says its button's text, as it is drawn, not its title (often its name).
                    index.fields.get(&item.node).and_then(|field| match &field.widget {
                        Widget::Submit { text, .. } | Widget::Reset { text } => Some(text.clone()),
                        _ => None,
                    })
                })
            }
            FocusKind::Dialog => index.dialogs.get(&item.key).cloned(),
            FocusKind::Menu => index.menus.get(&item.key).map(|menu| menu.text.clone()),
            _ => None,
        };
        found
            .filter(|label| !label.trim().is_empty())
            .or_else(|| self.node_text(&item.node))
            .unwrap_or_else(|| item.key.clone())
    }

    fn node_text(&self, id: &str) -> Option<String> {
        let mut found = None;
        for model in self.session().nav().models() {
            walk(&model.c, &mut |node| {
                if found.is_none() && node.id() == id {
                    found = serde_json::to_value(node).ok();
                }
            });
        }
        let node = found?;
        ["text", "button", "title", "name"]
            .into_iter()
            .find_map(|name| node.get(name).and_then(Value::as_str).filter(|text| !text.is_empty()))
            .map(str::to_string)
    }

    fn kind_name(kind: FocusKind) -> &'static str {
        match kind {
            FocusKind::Text => "text",
            FocusKind::DropDown => "drop-down",
            FocusKind::Check => "check",
            FocusKind::Radio => "radio",
            FocusKind::Button => "button",
            FocusKind::Link => "link",
            FocusKind::List => "list",
            FocusKind::Dialog => "dialog",
            FocusKind::Menu => "menu",
            FocusKind::Tree => "tree",
            FocusKind::Toggle => "toggle",
            FocusKind::Edit => "edit",
            FocusKind::Component => "component",
        }
    }

    fn element(&self, n: usize, item: &FocusItem) -> Value {
        let session = self.session();
        let value = match item.kind {
            FocusKind::Text | FocusKind::DropDown | FocusKind::Check | FocusKind::Radio => {
                let shown = session.buffer(&item.key);
                let field = session.index().fields.get(&item.node);
                // a password is never in an answer: its length, as it is drawn
                Some(match field.map(|field| &field.widget) {
                    Some(Widget::Password {}) => "•".repeat(shown.chars().count()),
                    _ => shown.to_string(),
                })
            }
            _ => None,
        };
        let mut element = json!({
            "n": n,
            "kind": Self::kind_name(item.kind),
            "id": item.key,
            "label": self.label(item),
            "focused": item.key == session.focus_id(),
        });
        // the screen's key that presses it, while it acts
        if let Some(shortcut) = session
            .shortcuts()
            .into_iter()
            .find(|shortcut| shortcut.target == item.key || shortcut.target == item.node)
        {
            element["key"] = json!(shortcut.key.to_string());
        }
        if let Some(value) = value {
            element["value"] = json!(value);
            if session.is_dirty(&item.key) {
                element["changed"] = json!(true);
            }
            if let Some(mark) = session.mark(&item.key) {
                element["error"] = json!(mark);
            }
            if let Some(field) = session.index().fields.get(&item.node) {
                if field.required {
                    element["required"] = json!(true);
                }
            }
        }
        if item.kind == FocusKind::List {
            if let Some(list) = session.list(&item.key) {
                element["rows"] = json!(list.rows.len());
                if !list.header_fields.is_empty() {
                    element["find"] = json!(true);
                }
            }
        }
        if let Some(tree) = session.tree(&item.key).filter(|_| item.kind == FocusKind::Tree) {
            let rows = tree.rows();
            // around the tree's cursor when there are more than a list of elements should hold
            let from = tree
                .at
                .saturating_sub(TREE_ROWS_SHOWN / 2)
                .min(rows.len().saturating_sub(TREE_ROWS_SHOWN));
            element["rows"] = json!(rows.len());
            element["treeRows"] = rows
                .iter()
                .skip(from)
                .take(TREE_ROWS_SHOWN)
                .map(|row| {
                    let mark = match row.mark {
                        TreeMark::Open => "▾",
                        TreeMark::Closed | TreeMark::Loading => "▸",
                        TreeMark::Leaf => "·",
                    };
                    json!({"path": row.key, "text": row.text, "depth": row.depth, "mark": mark})
                })
                .collect();
            if rows.len() > TREE_ROWS_SHOWN {
                element["moreTreeRows"] = json!(rows.len() - TREE_ROWS_SHOWN);
            }
        }
        if self.writes(item) {
            element["writes"] = json!(true);
        }
        element
    }

    /// Whether pressing the element runs a transition that writes: a link to one, or a form's submit button whose
    /// form posts to one.
    pub fn writes(&self, item: &FocusItem) -> bool {
        let index = self.session().index();
        match item.kind {
            FocusKind::Link => index.links.get(&item.key).is_some_and(|link| link.writes),
            FocusKind::Button => {
                if let Some(link) = index.links.get(&item.key) {
                    return link.writes;
                }
                let submits = index
                    .fields
                    .get(&item.node)
                    .is_some_and(|field| matches!(field.widget, Widget::Submit { .. }));
                submits && index.form_of(&item.node).is_some_and(|form| form.writes)
            }
            _ => false,
        }
    }

    fn elements(&self) -> Vec<Value> {
        if let Some(login) = self.login() {
            let elements = login_elements(login);
            let fields = elements.len() - 1;
            return elements
                .iter()
                .enumerate()
                .map(|(at, (id, label))| {
                    let mut element = json!({
                        "n": at + 1,
                        "kind": if login.is_toggle(at) { "check" } else if at < fields { "text" } else { "button" },
                        "id": id,
                        "label": label,
                        "focused": login.at == at,
                    });
                    if at < fields {
                        // A password is never in an answer: its length, as the dialog draws it.
                        element["value"] = if login.masked(at) {
                            json!("•".repeat(login.field(at).chars().count()))
                        } else {
                            json!(login.field(at))
                        };
                    }
                    element
                })
                .collect();
        }
        self.session()
            .focus_order()
            .iter()
            .enumerate()
            .map(|(at, item)| self.element(at + 1, item))
            .collect()
    }

    fn elements_text(&self) -> String {
        self.elements()
            .iter()
            .map(|element| {
                let mut line = format!(
                    "{}#{:<3} {:<9} {:<28} {}",
                    if element["focused"] == json!(true) { ">" } else { " " },
                    element["n"],
                    element["kind"].as_str().unwrap_or(""),
                    element["id"].as_str().unwrap_or(""),
                    element["label"].as_str().unwrap_or("")
                );
                if let Some(value) = element.get("value").and_then(Value::as_str) {
                    line.push_str(&format!(" = {value:?}"));
                }
                if let Some(key) = element.get("key").and_then(Value::as_str) {
                    line.push_str(&format!(" [key {key}]"));
                }
                for flag in ["required", "changed"] {
                    if element.get(flag).is_some() {
                        line.push_str(&format!(" [{flag}]"));
                    }
                }
                if self.marks_writes && element.get("writes").is_some() {
                    line.push_str(" [needs approval]");
                }
                if let Some(error) = element.get("error").and_then(Value::as_str) {
                    line.push_str(&format!(" [error: {error}]"));
                }
                if let Some(rows) = element.get("rows") {
                    line.push_str(&format!(" ({rows} rows)"));
                }
                if element.get("find").is_some() {
                    line.push_str(" [find: do Find]");
                }
                for row in element["treeRows"].as_array().into_iter().flatten() {
                    line.push_str(&format!(
                        "\n       {}{} {}",
                        "  ".repeat(
                            row["depth"]
                                .as_u64()
                                .and_then(|depth| usize::try_from(depth).ok())
                                .unwrap_or(0)
                        ),
                        row["mark"].as_str().unwrap_or(""),
                        row["text"].as_str().unwrap_or("")
                    ));
                    if row["path"] != row["text"] {
                        line.push_str(&format!(" ({})", row["path"].as_str().unwrap_or("")));
                    }
                }
                if let Some(more) = element.get("moreTreeRows") {
                    line.push_str(&format!("\n       ({more} more rows; do a row by its path)"));
                }
                line
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn login(&self) -> Option<&crate::session::Login> {
        match self.session().top_overlay() {
            Some(Overlay::Login(login)) => Some(login),
            _ => None,
        }
    }

    /// One of the dialog's elements ([`login_elements`]) by `#n`, its id or its label (the same label, then one that
    /// holds the text), with the number of its fields: the element past them is the button.
    fn login_element(&self, text: &str) -> Option<(usize, usize)> {
        let elements = login_elements(self.login()?);
        let fields = elements.len() - 1;
        if let Some(n) = text.strip_prefix('#').and_then(|n| n.parse::<usize>().ok()) {
            return n
                .checked_sub(1)
                .filter(|at| *at < elements.len())
                .map(|at| (at, fields));
        }
        let lower = text.trim().to_lowercase();
        elements
            .iter()
            .position(|(id, label)| id.to_lowercase() == lower || label.to_lowercase() == lower)
            .or_else(|| {
                elements
                    .iter()
                    .position(|(_, label)| !lower.is_empty() && label.to_lowercase().contains(&lower))
            })
            .map(|at| (at, fields))
    }

    /// `set` in the login dialog: `set Password secret`. A label of more than one word is quoted, or named by its id
    /// or number: `set login.fullName Jane Doe`.
    fn set_login(&mut self, rest: &str) -> Result<(), String> {
        let rest = rest.trim();
        // the longest label the words start with, so `set Password again secret` names the second password field
        let named = self.login().map(login_elements).and_then(|elements| {
            elements
                .iter()
                .map(|(_, label)| *label)
                .filter_map(|label| {
                    let head = rest.get(..label.len())?;
                    let value = rest.get(label.len()..)?;
                    (head.eq_ignore_ascii_case(label) && value.starts_with(char::is_whitespace))
                        .then(|| (label.to_string(), value.to_string()))
                })
                .max_by_key(|(label, _)| label.len())
        });
        let (name, value) = match named {
            Some(pair) => pair,
            None => rest
                .split_once(char::is_whitespace)
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .ok_or_else(|| "set takes an element and a value".to_string())?,
        };
        match self.login_element(name.trim_matches('"')) {
            Some((at, fields)) if at < fields => {
                self.view.session_mut().set_login_field(at, value.trim());
                Ok(())
            }
            _ => Err(format!("no login field named {name:?}; see elements")),
        }
    }

    /// `do Log in` (in setup `do Create and log in`) sends the dialog; `do` on a field moves to it.
    fn do_login(&mut self, rest: &str) -> Result<(), String> {
        let (at, fields) = self
            .login_element(rest)
            .ok_or_else(|| format!("no login element named {rest:?}; see elements"))?;
        if at == fields {
            let setup = self.login().is_some_and(|login| login.setup.is_some());
            // setup sends from any field, as Ctrl+S does; the login on Enter
            self.press(if setup {
                KeyPress::with_ctrl(Key::Char('s'))
            } else {
                KeyPress::plain(Key::Enter)
            });
            self.settle();
            return match self.login() {
                Some(login) if !login.error.is_empty() => Err(login.error.clone()),
                _ => Ok(()),
            };
        }
        // a check is set by do, as on a screen; a text field keeps its value
        let value = self
            .login()
            .map(|login| {
                if login.is_toggle(at) {
                    "yes".to_string()
                } else {
                    login.field(at).to_string()
                }
            })
            .unwrap_or_default();
        self.view.session_mut().set_login_field(at, &value);
        Ok(())
    }

    /// Put values the user typed in the browser into the form the browser names `dom_id` (its qvt id: a form's
    /// `domId`, a list row's `<list>_<row>`, a list's find `<list>_header`), by the request names the browser posts;
    /// dependent fields follow, and the session settles. The names no field of that form takes are given back.
    ///
    /// # Errors
    ///
    /// No form on the screen has that id.
    pub fn set_values(&mut self, dom_id: &str, values: &BTreeMap<String, String>) -> Result<Vec<String>, String> {
        let keys = self
            .form_keys(dom_id)
            .ok_or_else(|| format!("no form {dom_id:?} on this screen"))?;
        let mut ignored = Vec::new();
        for (name, value) in values {
            match keys.get(name) {
                Some(key) if self.session().buffer(key) != value => {
                    self.view.session_mut().set_buffer(key, value.clone());
                }
                Some(_) => {}
                None => ignored.push(name.clone()),
            }
        }
        self.settle();
        Ok(ignored)
    }

    /// The request names of a form's fields with their buffer keys, by the form's qvt id.
    fn form_keys(&self, dom_id: &str) -> Option<BTreeMap<String, String>> {
        let index = self.session().index();
        let fields: Vec<&crate::forms::FieldInfo> =
            if let Some(form) = index.forms.values().find(|form| form.dom_id == dom_id) {
                form.fields.iter().filter_map(|id| index.fields.get(id)).collect()
            } else {
                let list = dom_id.strip_suffix("_header").and_then(|list| {
                    index
                        .lists
                        .values()
                        .find(|item| !item.dom_id.is_empty() && item.dom_id == list)
                })?;
                index
                    .fields
                    .values()
                    .filter(|field| field.list.as_deref() == Some(list.id.as_str()))
                    .collect()
            };
        Some(
            fields
                .into_iter()
                .filter(|field| !matches!(field.widget, Widget::Password {} | Widget::File { .. }))
                .flat_map(parameter_keys)
                .collect(),
        )
    }

    /// The values of the forms that differ from what the screen came with, by form `dom_id` and request name: what a
    /// later session needs to stand where this one stands. A password and a file are left out.
    pub fn unsaved(&self) -> BTreeMap<String, BTreeMap<String, String>> {
        let mut out: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        for change in self.changed_fields() {
            out.entry(change.dom_id)
                .or_default()
                .insert(change.name, change.proposed);
        }
        out
    }

    /// Each field value that differs from what the screen came with: its form's `dom_id`, request name, label, buffer
    /// key, the original and the value now. A password and a file are left out, and so is a form with no `dom_id`.
    pub fn changed_fields(&self) -> Vec<ChangedField> {
        let session = self.session();
        let index = session.index();
        let mut out = Vec::new();
        for field in index.fields.values() {
            if matches!(field.widget, Widget::Password {} | Widget::File { .. }) {
                continue;
            }
            let Some(dom_id) = self.dom_id_of(field) else {
                continue;
            };
            for (name, key) in parameter_keys(field) {
                if session.is_dirty(&key) {
                    out.push(ChangedField {
                        dom_id: dom_id.clone(),
                        name,
                        label: field.title.clone(),
                        original: session.original(&key).to_string(),
                        proposed: session.buffer(&key).to_string(),
                        key,
                    });
                }
            }
        }
        out
    }

    /// The value the screen came with for the request name `name` of the form `dom_id`.
    pub fn original_value(&self, dom_id: &str, name: &str) -> Option<String> {
        let keys = self.form_keys(dom_id)?;
        let key = keys.get(name)?;
        Some(self.session().original(key).to_string())
    }

    /// The qvt id of the form a field posts with, or of its list's find form.
    fn dom_id_of(&self, field: &crate::forms::FieldInfo) -> Option<String> {
        let index = self.session().index();
        if let Some(form) = field.form.as_ref().and_then(|form| index.forms.get(form)) {
            return (!form.dom_id.is_empty()).then(|| form.dom_id.clone());
        }
        let list = field.list.as_ref().and_then(|list| index.lists.get(list))?;
        (!list.dom_id.is_empty()).then(|| format!("{}_header", list.dom_id))
    }

    /// Where the session stands, to compare after a command ([`Self::follow`]).
    pub fn snapshot(&self) -> Snapshot {
        let session = self.session();
        let index = session.index();
        let values = index
            .fields
            .values()
            .flat_map(crate::forms::field_keys)
            .map(|key| {
                let value = session.buffer(&key).to_string();
                (key, value)
            })
            .collect();
        Snapshot {
            path: session.path().to_string(),
            parameters: session.parameters().clone(),
            values,
            dialogs: session.dialogs_open().into_iter().map(str::to_string).collect(),
            focus: session.focus_id().to_string(),
        }
    }

    /// What the user's page does to follow this session since `before` (plans/archive/LLM-A2A-Assist.md 4.7), as
    /// `(event type, payload)`: `ui.navigate` when the path or its parameters changed, `ui.fill` for each value that
    /// changed (after a navigation, each one not as the screen came), `ui.dialog` for each dialog opened or closed,
    /// and `ui.focus` when the focus moved to another element. A list row's field follows only through the navigation
    /// after its save; a password, a file and a hidden field never follow.
    pub fn follow(&self, before: &Snapshot) -> Vec<(String, Value)> {
        let session = self.session();
        let index = session.index();
        let mut events = Vec::new();
        let navigated = session.path() != before.path || session.parameters() != &before.parameters;
        if navigated {
            events.push((
                "ui.navigate".to_string(),
                json!({"path": session.path(), "parameters": session.parameters(), "title": session.crumbs().join(" ▸ ")}),
            ));
        }
        let forms = self.form_order();
        for field in index.fields.values() {
            if matches!(
                field.widget,
                Widget::Password {} | Widget::File { .. } | Widget::Hidden { .. } | Widget::Display { .. }
            ) {
                continue;
            }
            let scope = index
                .order
                .iter()
                .find(|item| item.node == field.id)
                .map(|item| item.scope.clone())
                .unwrap_or_default();
            if matches!(scope, Scope::Row(..)) {
                continue;
            }
            for (name, key) in parameter_keys(field) {
                let value = session.buffer(&key);
                let changed = if navigated {
                    session.is_dirty(&key)
                } else {
                    before.values.get(&key).map(String::as_str) != Some(value)
                };
                if !changed {
                    continue;
                }
                let mut fill = self.field_place(field, &scope, &forms);
                fill["field"] = json!(name);
                fill["part"] = json!(key.split_once('#').map(|(_, part)| part));
                fill["value"] = json!(value);
                fill["label"] = json!(field.title);
                fill["tuiId"] = json!(key);
                events.push(("ui.fill".to_string(), fill));
            }
        }
        let open = session.dialogs_open();
        for id in &before.dialogs {
            if !open.contains(&id.as_str()) {
                events.push(("ui.dialog".to_string(), self.dialog_event(id, false)));
            }
        }
        for id in open {
            if !before.dialogs.iter().any(|seen| seen == id) {
                events.push(("ui.dialog".to_string(), self.dialog_event(id, true)));
            }
        }
        if !navigated && session.focus_id() != before.focus && !session.focus_id().is_empty() {
            if let Some(target) = self.focus_target() {
                events.push(("ui.focus".to_string(), target));
            }
        }
        events
    }

    fn dialog_event(&self, id: &str, open: bool) -> Value {
        json!({"id": id, "title": self.session().index().dialogs.get(id).cloned().unwrap_or_default(), "open": open})
    }

    /// The focused element as a follow event names it: its tui id, kind and label, and for a field its form and
    /// request name.
    pub fn focus_target(&self) -> Option<Value> {
        let session = self.session();
        let item = session.focus()?;
        let mut target = json!({"tuiId": item.key, "kind": Self::kind_name(item.kind), "label": self.label(item)});
        if let Some(field) = session.index().fields.get(&item.node) {
            let place = self.field_place(field, &item.scope, &self.form_order());
            for name in ["scope", "form", "domId", "occurrence", "row"] {
                target[name] = place[name].clone();
            }
            target["field"] = json!(parameter_keys(field)
                .into_iter()
                .find(|(_, key)| *key == item.key)
                .map(|(name, _)| name)
                .unwrap_or_else(|| field.name.clone()));
        }
        Some(target)
    }

    /// The forms in reading order, by id.
    fn form_order(&self) -> Vec<String> {
        let index = self.session().index();
        let mut order: Vec<String> = Vec::new();
        for item in &index.order {
            let form = index.fields.get(&item.node).and_then(|field| field.form.clone());
            if let Some(form) = form {
                if !order.contains(&form) {
                    order.push(form);
                }
            }
        }
        order
    }

    /// Where a field is, as a fill names it: the scope (`page`, `dialog`, `find`), the form's name, its qvt id and its
    /// occurrence among the forms of that name in reading order, and a list row.
    fn field_place(&self, field: &crate::forms::FieldInfo, scope: &Scope, forms: &[String]) -> Value {
        let index = self.session().index();
        let (scope_name, dialog, row) = match scope {
            Scope::Main => ("page", None, None),
            Scope::Dialog(id) => ("dialog", Some(id.clone()), None),
            Scope::Find(_) => ("find", None, None),
            Scope::Row(_, row) => ("row", None, Some(*row)),
        };
        let mut place = json!({"scope": scope_name, "row": row});
        if let Some(dialog) = dialog {
            place["dialog"] = json!(dialog);
        }
        if let Some(form) = field.form.as_ref().and_then(|form| index.forms.get(form)) {
            let occurrence = forms
                .iter()
                .filter_map(|id| index.forms.get(id))
                .take_while(|other| other.id != form.id)
                .filter(|other| other.name == form.name)
                .count();
            place["form"] = json!(form.name);
            place["domId"] = json!(form.dom_id);
            place["occurrence"] = json!(occurrence);
        } else if let Some(list) = field.list.as_ref().and_then(|list| index.lists.get(list)) {
            place["form"] = json!(format!("{}_header", list.name));
            place["domId"] = json!(if list.dom_id.is_empty() {
                String::new()
            } else {
                format!("{}_header", list.dom_id)
            });
            place["occurrence"] = json!(0);
        }
        place
    }

    /// Run what the keys queued, and the waits for typing to stop, until nothing is left to do.
    fn settle(&mut self) {
        for _ in 0..16 {
            self.view.run_requests();
            if !self.view.session_mut().fire_waits() {
                break;
            }
        }
    }

    fn overlay(&self) -> Option<String> {
        let session = self.session();
        let overlay = session.top_overlay()?;
        Some(match overlay {
            Overlay::Dialog(id) => format!(
                "dialog {:?}",
                session.index().dialogs.get(id).cloned().unwrap_or_else(|| id.clone())
            ),
            Overlay::Find(list) => format!("find {list:?}"),
            Overlay::DropDown(drop) => format!("drop-down {:?} filter {:?}", drop.field, drop.filter),
            Overlay::Picker(picker) => format!("date picker {:?}", picker.key),
            Overlay::Confirm(confirm) => format!(
                "confirm {:?}, choices {}, at {:?}",
                match &confirm.kind {
                    ConfirmKind::Ask(text) => text.clone(),
                    ConfirmKind::Leave => "leave with unsaved changes?".to_string(),
                    ConfirmKind::Changed(field) => format!(
                        "{} was changed by others to {:?}, you typed {:?}",
                        field.label, field.theirs, field.mine
                    ),
                    ConfirmKind::Stale => "save though this changed since it was read?".to_string(),
                    ConfirmKind::Approval(card) =>
                        card.lines.first().cloned().unwrap_or_else(|| "approve?".to_string()),
                    ConfirmKind::Answer(_) => "what of a worker's answer goes on?".to_string(),
                },
                confirm.choices().join("|"),
                confirm.choice()
            ),
            Overlay::Help => "help".to_string(),
            Overlay::Info => "info".to_string(),
            Overlay::Login(login) if login.setup.is_some() => "initial admin".to_string(),
            Overlay::Login(_) => "login".to_string(),
            Overlay::Drawer(_) => "drawer".to_string(),
            Overlay::Menu(menu) => format!(
                "menu, at {:?}",
                menu.items.get(menu.at).map(|item| item.label.as_str()).unwrap_or("")
            ),
            Overlay::Palette(palette) => format!("palette {:?}", palette.text),
            Overlay::Search(text) => format!("find text {text:?}"),
            Overlay::Messages => "messages".to_string(),
            Overlay::Editor(_) => "editor".to_string(),
            Overlay::Row(list, row) => format!("row editor {list:?} row {}", row + 1),
            Overlay::Columns(_) => "columns".to_string(),
            Overlay::Prompt(_) => "prompt".to_string(),
            Overlay::AssistSettings(settings) => format!("assist settings, {}", settings.tab().title),
        })
    }

    /// The screen as text, with the cells drawn in reverse video (the focus) between `[[` and `]]`.
    fn screen_lines(&self) -> Vec<String> {
        let (columns, rows) = (self.columns, self.rows);
        let mut buffer = Buffer::new(columns, rows);
        {
            let mut ctx = RenderContext::new(&mut buffer, Rect::new(0, 0, columns, rows));
            self.view.render(&mut ctx);
        }
        let mut lines: Vec<String> = (0..rows)
            .map(|y| {
                let cells: Vec<_> = (0..columns)
                    .filter_map(|x| buffer.get(x, y))
                    .filter(|cell| !cell.is_continuation())
                    .collect();
                let reverse_at = |i: usize| cells[i].modifier.contains(Modifier::REVERSE);
                let mut line = String::new();
                let mut reversed = false;
                for (i, cell) in cells.iter().enumerate() {
                    // A focused field draws its cursor cell un-reversed inside the reversed field: one field still,
                    // not two boxes either side of a gap.
                    let cursor = i > 0 && i + 1 < cells.len() && reverse_at(i - 1) && reverse_at(i + 1);
                    let reverse = reverse_at(i) || cursor;
                    if reverse != reversed {
                        line.push_str(if reverse { "[[" } else { "]]" });
                        reversed = reverse;
                    }
                    line.push(cell.symbol);
                }
                if reversed {
                    line.push_str("]]");
                }
                line.trim_end().to_string()
            })
            .collect();
        while lines.last().is_some_and(String::is_empty) {
            lines.pop();
        }
        lines
    }

    fn answer(&self, result: Result<(), String>, json: bool) -> AgentAnswer {
        let session = self.session();
        let focus = session
            .focus()
            .map(|item| (Self::kind_name(item.kind), item.key.clone(), self.label(item)));
        let message = session.message().to_string();
        let message_error = session.message_is_error();
        let ok = result.is_ok();
        if json {
            let value = json!({
                "ok": ok,
                "reason": result.as_ref().err(),
                "path": session.path(),
                "parameters": session.parameters(),
                "title": session.crumbs().join(" ▸ "),
                "focus": focus.as_ref().map(|(kind, id, label)| json!({"kind": kind, "id": id, "label": label})),
                "overlay": self.overlay(),
                "message": message,
                "messageError": message_error,
                "screen": self.screen_lines(),
                "elements": self.elements(),
            });
            return AgentAnswer {
                ok,
                text: value.to_string(),
            };
        }
        let mut out = Vec::new();
        out.push(format!(
            "path {}",
            path_with_query(session.path(), session.parameters())
        ));
        out.push(format!("title {}", session.crumbs().join(" ▸ ")));
        let focus_writes = self.marks_writes && session.focus().is_some_and(|item| self.writes(item));
        out.push(match &focus {
            Some((kind, id, label)) if focus_writes => format!("focus {kind} {id} {label:?} [needs approval]"),
            Some((kind, id, label)) => format!("focus {kind} {id} {label:?}"),
            None => "focus none".to_string(),
        });
        out.push(format!(
            "overlay {}",
            self.overlay().unwrap_or_else(|| "none".to_string())
        ));
        if !message.is_empty() {
            out.push(format!("{} {message}", if message_error { "error" } else { "message" }));
        }
        if self.marks_writes {
            let mut writing: Vec<String> = Vec::new();
            for item in session.focus_order().iter().filter(|item| self.writes(item)) {
                let label = self.label(item);
                if !writing.contains(&label) {
                    writing.push(label);
                }
            }
            if !writing.is_empty() {
                let more = writing.len().saturating_sub(WRITES_SHOWN);
                writing.truncate(WRITES_SHOWN);
                let tail = if more > 0 {
                    format!(" and {more} more")
                } else {
                    String::new()
                };
                out.push(format!("[needs approval] {}{tail}", writing.join(", ")));
            }
        }
        out.extend(collapse_blank(self.screen_lines()));
        out.push(match result {
            Ok(()) => "--- ok".to_string(),
            Err(reason) => format!("--- error {reason}"),
        });
        AgentAnswer {
            ok,
            text: out.join("\n"),
        }
    }
}

/// How a name names a tree's row.
#[derive(Clone, Copy)]
enum TreeMatch {
    /// By its key (a file's path) or its whole text.
    Whole,
    /// By words its text holds.
    Part,
}

/// The most folders opened on the way to a path named.
const TREE_DEPTH: usize = 32;

/// The rows of a tree the element list shows.
const TREE_ROWS_SHOWN: usize = 50;

/// A tree row's name as it is compared: lower case, without the mark it is drawn with and a folder's last `/`.
fn tree_name(text: &str) -> String {
    undecorated(text)
        .trim_start_matches(['▸', '▾', '•', '·'])
        .trim()
        .trim_end_matches('/')
        .to_lowercase()
}

/// The writing elements a text answer names on its `[needs approval]` line.
const WRITES_SHOWN: usize = 8;

/// The Levenshtein distance of two texts, by characters.
fn edit_distance(left: &str, right: &str) -> usize {
    let right: Vec<char> = right.chars().collect();
    let mut row: Vec<usize> = (0..=right.len()).collect();
    for (i, a) in left.chars().enumerate() {
        let mut previous = row[0];
        row[0] = i + 1;
        for (j, b) in right.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = if a == *b {
                previous
            } else {
                1 + previous.min(above).min(row[j])
            };
            previous = above;
        }
    }
    row[right.len()]
}

/// Runs of three or more empty rows as one line that counts them: they say nothing and cost an agent tokens. JSON
/// keeps every row, so a program can index them.
fn collapse_blank(lines: Vec<String>) -> Vec<String> {
    let mut out = Vec::with_capacity(lines.len());
    let mut blank = 0;
    let flush = |out: &mut Vec<String>, blank: usize| match blank {
        0 => {}
        1 | 2 => out.extend(std::iter::repeat_n(String::new(), blank)),
        n => out.push(format!("  ({n} empty rows)")),
    };
    for line in lines {
        if line.is_empty() {
            blank += 1;
            continue;
        }
        flush(&mut out, blank);
        blank = 0;
        out.push(line);
    }
    flush(&mut out, blank);
    out
}

/// The page's address as a link to it is written. Each value is encoded: a space or a `&` in one would end it for whoever
/// reads the line, and an answer that links the page would name an address that was never told.
fn path_with_query(path: &str, parameters: &BTreeMap<String, String>) -> String {
    if parameters.is_empty() {
        return path.to_string();
    }
    let query: Vec<String> = parameters
        .iter()
        .map(|(name, value)| format!("{}={}", url_encode(name), url_encode(value)))
        .collect();
    format!("{path}?{}", query.join("&"))
}

/// `\r`, `\n`, `\t` and `\\` in a `type` line.
fn unescape(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('r') => out.push('\r'),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            // a space the trimmed command line would lose at either end
            Some('s') => out.push(' '),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

/// What a name in a command finds ([`Agent::named`]).
enum Named {
    One(String),
    /// More than one element holds the words, as `Label (kind)`.
    Many(Vec<String>),
    None,
}

/// Whether `label` holds `words` starting and ending at word boundaries: `save` is in `save changes`, `no` is not in
/// `notify`.
fn holds_words(label: &str, words: &str) -> bool {
    let is_word = |c: char| c.is_alphanumeric();
    label.match_indices(words).any(|(at, found)| {
        let before = label[..at].chars().next_back();
        let after = label[at + found.len()..].chars().next();
        let starts = before.is_none_or(|c| !is_word(c)) || !found.chars().next().is_some_and(is_word);
        let ends = after.is_none_or(|c| !is_word(c)) || !found.chars().next_back().is_some_and(is_word);
        starts && ends
    })
}

/// `text` without the brackets the screen draws around a button (`< Find >`, `[Find]`) or a trailing `…` (a button
/// that opens a dialog), trimmed.
fn undecorated(text: &str) -> &str {
    let text = text.trim().trim_end_matches('…').trim_end();
    for (open, close) in [('<', '>'), ('[', ']')] {
        if let Some(inner) = text.strip_prefix(open).and_then(|rest| rest.strip_suffix(close)) {
            if !inner.trim().is_empty() {
                return inner.trim();
            }
        }
    }
    text
}
