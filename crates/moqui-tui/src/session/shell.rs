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

//! The shell around the screens (plans/archive/Screen-TUI-Impl.md 1.6): the palette and go to, quick create, the actions menu
//! (F10) and a button-menu's items, find text, the tray, the counters, the drawer's choice and saved finds, the help's
//! documents, a list's exports, saved finds and columns. Menus share one overlay: a title and entries, each with what
//! it does.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::{Duration, Instant};

use super::shortcuts::app_of;
use super::{
    drawer_rows_with_levels, encode, DrawerRow, Message, Overlay, Session, Submitted, Timer, COUNTS_SECONDS,
    PUSHED_COUNTS_SECONDS, SEARCH_MILLIS,
};
use crate::edit::{self, Limits};
use crate::forms::{Extra, FocusItem, FocusKind};
use crate::keys::{Action, Key, KeyPress, KeyScheme};
use crate::link::{LinkCall, LinkError, MenuItem, RawBody};
use crate::model::Node;
use crate::nav::Location;
use crate::state::Purpose;

/// The extra dialog of the tray, and of a quick create's form, a document and an export as text. No `#` in them: that
/// is the separator of a field's parts.
pub const TRAY: &str = "shell-tray";
pub(super) const QUICK: &str = "shell-quick";
const DOC: &str = "shell-doc";
const TEXT: &str = "shell-text";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Menu {
    pub title: String,
    pub items: Vec<MenuEntry>,
    pub at: usize,
    /// The button it opened from, which it is drawn under; empty for one of the whole screen (F10's actions).
    pub anchor: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuEntry {
    pub label: String,
    pub act: MenuAct,
}

/// What a menu entry or a palette row does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuAct {
    /// Follow a link of the screen, by id.
    Link(String),
    /// Open a screen, or an outside address in the browser.
    Url(String),
    /// Open a dialog of the screen: a row action.
    Dialog(String),
    /// Open a form of another screen in a dialog: a quick create.
    Load { title: String, url: String },
    /// An export of a list: its index in the list's exports.
    Export { list: String, at: usize },
    /// The saved finds of a list.
    SavedFinds(String),
    /// Save the list's current find under a name.
    SaveFind(String),
    /// Post to a saved finds transition: make a find the default, or delete it.
    Post {
        url: String,
        fields: BTreeMap<String, String>,
    },
    /// The columns of a list.
    Columns(String),
    /// The find dialog of a list.
    Find(String),
    /// Edit the focused row.
    EditRow,
    /// A key's action.
    Act(Action),
    /// An Assist pane's choice.
    Assist(crate::assist::Act),
    /// Use this key scheme, and keep it as the user's `TUI_KEYS`.
    KeyScheme(KeyScheme),
    /// Submit the form of a submit button, by its field id.
    Submit(String),
    /// A screen action with its key (`shortcut`): the menu shows the key beside the label, and the key picks it.
    Key(char, Box<MenuAct>),
}

impl MenuAct {
    /// The key a menu shows beside the entry, and picks it with.
    pub fn key(&self) -> Option<char> {
        match self {
            Self::Key(key, _) => Some(*key),
            _ => None,
        }
    }
}

/// The palette: what is typed, the highlighted row, and whether it is `g`'s go to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Palette {
    pub text: String,
    pub at: usize,
    pub go: bool,
}

/// One row of the palette, under its group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaletteRow {
    pub group: String,
    pub title: String,
    pub subtitle: String,
    pub act: MenuAct,
}

/// A record of the palette's Recent (`/apps/recentRecords`, the records the user last opened that they may still see, as an
/// app home's `recent-records` checks them): the record, its title, and its screen under the apps root with its parameters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RecentRecord {
    pub entity: String,
    pub id: String,
    pub title: String,
    /// The app's name under the apps root.
    pub app: String,
    /// The url to open: `/apps/<app>/<path>?<parameters>`.
    pub url: String,
}

/// How long the server's Recent is shown before the palette asks for it again (the server keeps each record's check as
/// long).
const RECENT_FRESH: Duration = Duration::from_secs(60);
/// The most rows of the palette's Recent.
const RECENT_ROWS: usize = 8;

/// A click-to-edit value being edited: the text, and for a select the option chosen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Editor {
    pub field: String,
    pub text: String,
    pub cursor: usize,
    pub at: usize,
}

/// The columns of a list being arranged: each field, shown in a column or not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Columns {
    pub list: String,
    pub entries: Vec<ColumnEntry>,
    pub at: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnEntry {
    pub name: String,
    pub title: String,
    /// The column it is in, None when it is not shown.
    pub column: Option<usize>,
}

/// A line to type, and what Enter does with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prompt {
    pub title: String,
    pub text: String,
    pub then: PromptThen,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PromptThen {
    /// Save the list's find under the typed name.
    SaveFind(String),
    /// The Assist message of several lines (F4 in the pane): Alt+Enter sends it.
    AssistText,
    /// The feedback of an approval rejected: what Assist should do instead.
    AssistReject(String),
    /// The text answer to a question.
    AssistAnswer { run_id: String, question_id: String },
    /// What a manager gets in place of its worker's answer, several lines: Alt+Enter sends it. `shown` is the mark of the
    /// answer it began from, `answer`, which is sent as it is by another choice; `cursor` is where the user types.
    WorkerAnswer {
        task_id: String,
        shown: String,
        answer: String,
        cursor: usize,
    },
    /// The password that confirms who the user is, so a decision over `moqui tui --server` counts (drawn as dots).
    AssistConfirm,
    /// The code of the user's second factor after that password (kept until it is sent with the code).
    AssistCode(crate::assist::Secret),
    /// The user's name for Assist (Settings › General): `POST settings` with `kind` `name`; empty clears it.
    AssistName,
    /// The user's Turns allowed (Settings › General): `POST settings` with `kind` `turns`; empty goes back to the agent's.
    AssistTurns,
}

/// The shared shell publishes browser links; terminal screens live under the matching apps mount.
/// Only the local Material root changes, leaving other mounts, relative links and outside addresses intact.
pub fn terminal_url(url: &str) -> String {
    match url.strip_prefix("/qapps") {
        Some(rest) if rest.is_empty() || rest.starts_with('/') || rest.starts_with('?') || rest.starts_with('#') => {
            format!("/apps{rest}")
        }
        _ => url.to_string(),
    }
}

impl Session {
    // ---- what the view reads ----

    /// The drawer's rows: the app's menu, the screen's saved finds, and Home. A row with no url is a heading.
    pub fn drawer_rows(&self) -> Vec<DrawerRow> {
        let mut rows = drawer_rows_with_levels(&self.shell.menu, &self.deep_menu);
        if !self.finds.is_empty() {
            rows.push(DrawerRow::new("Saved finds", "", 0));
            rows.extend(self.finds.iter().map(|find| DrawerRow::new(&find.title, &find.url, 1)));
        }
        let page = self.parameters();
        let actions: Vec<DrawerRow> = self
            .ext_actions
            .iter()
            .filter_map(|action| action.link(page).map(|url| DrawerRow::new(&action.title, &url, 1)))
            .collect();
        if !actions.is_empty() {
            rows.push(DrawerRow::new("Actions", "", 0));
            rows.extend(actions);
        }
        if !rows.is_empty() {
            rows.push(DrawerRow::new("Home", "/apps", 0));
        }
        rows
    }

    /// The badge counts, by name.
    pub fn counts(&self) -> &BTreeMap<String, i64> {
        &self.counts
    }

    /// The title line's chips: the `shell-indicator` providers' answer for the user (Marble's organization).
    pub fn indicators(&self) -> &[crate::link::Indicator] {
        &self.indicators
    }

    /// The screen's record: the last `context` of the levels shown, the leaf's after its parents', as (entity, id,
    /// title). Quick create sends it, and offers the kinds that need one only while there is one.
    pub fn screen_record(&self) -> Option<(String, String, String)> {
        self.screen_records().pop()
    }

    /// The records of the levels shown, as [`Self::screen_record`] has the last of them.
    pub(super) fn screen_records(&self) -> Vec<(String, String, String)> {
        let mut found = Vec::new();
        for model in self.nav.models() {
            crate::model::walk(&model.c, &mut |node| {
                if let Node::Context {
                    entity, record, title, ..
                } = node
                {
                    if !entity.is_empty() && !record.is_empty() {
                        found.push((entity.clone(), record.clone(), title.clone()));
                    }
                }
            });
        }
        found
    }

    /// What the screen shows, by name: the state of each `context` of the levels shown, the leaf's over its parents'.
    pub(super) fn screen_state(&self) -> BTreeMap<String, String> {
        let mut found = BTreeMap::new();
        for model in self.nav.models() {
            crate::model::walk(&model.c, &mut |node| {
                if let Node::Context { state, .. } = node {
                    found.extend(state.clone());
                }
            });
        }
        found
    }

    /// The record of the screen shown is posted once for each record and screen (`/apps/recentRecord`, which keeps it for an
    /// app home's `recent-records`, as the browser's shell posts it): the screen's path under the apps root and its
    /// parameters, the client's own state left out.
    pub(super) fn note_recent_record(&mut self) {
        let Some((entity, id, title)) = self.screen_record() else {
            return;
        };
        let path = self.path().trim_start_matches('/');
        let under = path.strip_prefix("apps/").unwrap_or(path).to_string();
        let key = format!("{entity}\u{1}{id}\u{1}{under}");
        if under.is_empty() || key == self.recent_key {
            return;
        }
        self.recent_key = key;
        let parameters: serde_json::Map<String, serde_json::Value> = self
            .parameters()
            .iter()
            .filter(|(name, _)| !["peekId", "treeLevel", "_openDialog", "pageIndex"].contains(&name.as_str()))
            .map(|(name, value)| (name.clone(), serde_json::Value::String(value.clone())))
            .collect();
        // first in the palette's Recent at once (the server lists it from its next ask); none answered yet stays none
        if let Some(records) = self.recent_records.as_mut() {
            let (app, _) = under.split_once('/').unwrap_or((under.as_str(), ""));
            let query: Vec<String> = parameters
                .iter()
                .map(|(name, value)| format!("{}={}", encode(name), encode(value.as_str().unwrap_or_default())))
                .collect();
            let url = if query.is_empty() {
                format!("/apps/{under}")
            } else {
                format!("/apps/{under}?{}", query.join("&"))
            };
            records.retain(|one| !(one.entity == entity && one.id == id));
            records.insert(
                0,
                RecentRecord {
                    entity: entity.clone(),
                    id: id.clone(),
                    title: if title.is_empty() { id.clone() } else { title.clone() },
                    app: app.to_string(),
                    url,
                },
            );
        }
        self.lanes.push(
            Purpose::RecentRecord,
            LinkCall::Json {
                url: "/apps/recentRecord".to_string(),
                method: "post".to_string(),
                parameters: BTreeMap::from([
                    ("recordEntity".to_string(), entity),
                    ("recordId".to_string(), id),
                    ("recordTitle".to_string(), title),
                    ("screenPath".to_string(), under),
                    (
                        "screenParameters".to_string(),
                        serde_json::Value::Object(parameters).to_string(),
                    ),
                ]),
            },
        );
    }

    /// The quick create kinds on now: every app's, but one that needs a record while the screen has none.
    pub(super) fn quick_create_items(&self) -> Vec<crate::link::ShellAction> {
        let record = self.screen_record().is_some();
        self.shell
            .quick_create
            .iter()
            .filter(|action| record || !action.requires_record)
            .cloned()
            .collect()
    }

    /// A quick create kind's url with the screen's record as the browser's + menu sends it (`recordEntity`, `recordId`,
    /// `recordTitle`), so its form starts from the record.
    pub(super) fn quick_create_url(&self, url: &str) -> String {
        let Some((entity, id, title)) = self.screen_record() else {
            return url.to_string();
        };
        let mut query = vec![
            format!("recordEntity={}", encode(&entity)),
            format!("recordId={}", encode(&id)),
        ];
        if !title.is_empty() {
            query.push(format!("recordTitle={}", encode(&title)));
        }
        let (path, fragment) = url
            .split_once('#')
            .map_or((url, ""), |(path, fragment)| (path, fragment));
        let joined = format!(
            "{path}{}{}",
            if path.contains('?') { "&" } else { "?" },
            query.join("&")
        );
        if fragment.is_empty() {
            joined
        } else {
            format!("{joined}#{fragment}")
        }
    }

    /// The last messages, oldest first.
    pub fn history(&self) -> &VecDeque<Message> {
        &self.history
    }

    /// The documents of the screen and the screens above it: title, index and the path of the screen that sends it.
    pub fn docs(&self) -> &[(String, String, String)] {
        &self.docs
    }

    /// The dialogs that are not in a screen.
    pub fn extras(&self) -> &[Extra] {
        &self.extras
    }

    pub fn tray_tab(&self) -> usize {
        self.tray_tab
    }

    /// The text `/` looks for.
    pub fn search(&self) -> &str {
        &self.search
    }

    /// Files the server sent, for the loop to save; each is handed out once.
    pub fn take_downloads(&mut self) -> Vec<RawBody> {
        std::mem::take(&mut self.downloads)
    }

    /// The loop saved a download, or could not.
    pub fn saved(&mut self, result: Result<String, String>) {
        match result {
            Ok(path) => self.set_message(format!("Saved {path}"), false),
            Err(err) => self.set_message(format!("Could not save the file: {err}"), true),
        }
    }

    /// The palette's rows for what is typed: the shell's own (apps, recent screens, actions; the menu in go to) first,
    /// then what the server's search found for the same text.
    pub fn palette_rows(&self) -> Vec<PaletteRow> {
        let Some(Overlay::Palette(palette)) = self.overlays.last() else {
            return Vec::new();
        };
        let needle = palette.text.trim().to_lowercase();
        let hit = |text: &str| needle.is_empty() || text.to_lowercase().contains(&needle);
        let row = |group: &str, title: &str, subtitle: &str, act: MenuAct| PaletteRow {
            group: group.to_string(),
            title: title.to_string(),
            subtitle: subtitle.to_string(),
            act,
        };
        let mut rows = Vec::new();
        // A path typed or pasted whole over the prompt's own `/` (`//apps/system`) is the one path, not a
        // protocol-relative address; the palette takes a path too, as its key line's Go to says.
        let typed = palette.text.trim();
        if typed.starts_with('/') {
            let path = format!("/{}", typed.trim_start_matches('/'));
            rows.push(row("Go to", &path, "", MenuAct::Url(path.clone())));
        }
        if palette.go {
            let links = self.drawer_rows().into_iter().filter(|link| !link.url.is_empty());
            for DrawerRow { title, url, .. } in links {
                if hit(&title) {
                    rows.push(row("Menu", &title, &url, MenuAct::Url(url.clone())));
                }
            }
            return rows;
        }
        for app in &self.shell.apps {
            if hit(&app.title) {
                let url = terminal_url(&app.url);
                rows.push(row("Apps", &app.title, &url, MenuAct::Url(url.clone())));
            }
        }
        // Recent: the records the server lists (as an app home's recent-records) but the screen's own, else the screens this
        // session went to
        let elsewhere = |app: &str| self.shell.other_apps.iter().any(|other| other == app);
        // the server leaves out another suite's; those of an answer from before the suite changed go here
        let here: Vec<&RecentRecord> = self
            .recent_records
            .iter()
            .flatten()
            .filter(|record| !elsewhere(&record.app))
            .collect();
        if here.is_empty() {
            let mut seen = BTreeSet::new();
            for location in self.nav.history().rev() {
                if elsewhere(app_of(&location.path)) {
                    continue;
                }
                let url = location_text(location);
                if hit(&url) && seen.insert(url.clone()) && seen.len() <= RECENT_ROWS {
                    rows.push(row("Recent", &location.path, &url, MenuAct::Url(url.clone())));
                }
            }
        } else {
            let shown = self.screen_record();
            let others = here.into_iter().filter(|record| {
                shown
                    .as_ref()
                    .is_none_or(|(entity, id, _)| !(*entity == record.entity && *id == record.id))
            });
            for record in others {
                let app = self.app_title(&record.app);
                if hit(&record.title) || hit(&app) {
                    rows.push(row("Recent", &record.title, &app, MenuAct::Url(record.url.clone())));
                }
                if rows.iter().filter(|row| row.group == "Recent").count() >= RECENT_ROWS {
                    break;
                }
            }
        }
        let creates = self.quick_create_items();
        for (action, create) in self
            .shell
            .actions
            .iter()
            .map(|action| (action, false))
            .chain(creates.iter().map(|action| (action, true)))
        {
            if hit(&action.label) {
                rows.push(row(
                    "Actions",
                    &action.label,
                    &action.app,
                    MenuAct::Load {
                        title: action.label.clone(),
                        url: if create {
                            self.quick_create_url(&action.url)
                        } else {
                            action.url.clone()
                        },
                    },
                ));
            }
        }
        // the title line's chips, each to its screen
        for chip in &self.indicators {
            let text = if chip.title.is_empty() {
                &chip.label
            } else {
                &chip.title
            };
            if !chip.url.is_empty() && hit(text) {
                let url = terminal_url(&chip.url);
                rows.push(row("Actions", text, &chip.label, MenuAct::Url(url)));
            }
        }
        // The client's own action, after the apps': the other key scheme.
        let other = self.key_scheme().other();
        let keys = format!("Keys: switch to {}", other.title());
        if hit(&keys) || hit("key bindings") {
            rows.push(row("Actions", &keys, "Key bindings", MenuAct::KeyScheme(other)));
        }
        if self.palette_found.0 == palette.text {
            rows.extend(self.palette_found.1.iter().cloned());
        }
        rows
    }

    // ---- the palette ----

    pub(super) fn open_palette(&mut self, go: bool) {
        self.overlays.push(Overlay::Palette(Palette {
            go,
            text: if go { "/".to_string() } else { String::new() },
            at: 0,
        }));
        if !go {
            // an answer that came while the palette was open is shown from this opening
            if let Some(records) = self.recent_pending.take() {
                self.recent_records = Some(records);
            }
            self.ask_recent_records();
        }
    }

    /// The palette's Recent is asked as the palette opens, once the answer is a minute old (or none came): in the
    /// background, so the palette shows what it has (else the screens gone to) and never waits, and an open renders no
    /// screen on the server while the answer is fresh. An answer that comes while the palette is open waits for its next
    /// opening, so no row moves under the user. A failure keeps what was there until the next minute.
    fn ask_recent_records(&mut self) {
        let now = Instant::now();
        if self.recent_at.is_some_and(|at| now.duration_since(at) < RECENT_FRESH) {
            return;
        }
        self.recent_at = Some(now);
        self.lanes.push(
            Purpose::RecentRecords,
            LinkCall::Json {
                url: "/apps/recentRecords".to_string(),
                method: "get".to_string(),
                parameters: BTreeMap::new(),
            },
        );
    }

    /// The records come: each a row to its screen under the apps root, with its parameters.
    pub(super) fn recent_records_reply(&mut self, result: Result<serde_json::Value, LinkError>) {
        let Ok(value) = result else {
            return;
        };
        let Some(list) = value.get("records").and_then(serde_json::Value::as_array) else {
            return;
        };
        let records = list
            .iter()
            .filter_map(|record| {
                let app = json_text(record, "app");
                let title = json_text(record, "title");
                if app.is_empty() || title.is_empty() {
                    return None;
                }
                let path = json_text(record, "path");
                let query: Vec<String> = record
                    .get("parameters")
                    .and_then(serde_json::Value::as_object)
                    .into_iter()
                    .flatten()
                    .map(|(name, value)| {
                        let value = value.as_str().map_or_else(|| value.to_string(), str::to_string);
                        format!("{}={}", encode(name), encode(&value))
                    })
                    .collect();
                let mut url = format!("/apps/{app}");
                if !path.is_empty() {
                    url = format!("{url}/{path}");
                }
                if !query.is_empty() {
                    url = format!("{url}?{}", query.join("&"));
                }
                Some(RecentRecord {
                    entity: json_text(record, "recordEntity"),
                    id: json_text(record, "recordId"),
                    title,
                    app,
                    url,
                })
            })
            .collect();
        if self
            .overlays
            .iter()
            .any(|overlay| matches!(overlay, Overlay::Palette(_)))
        {
            self.recent_pending = Some(records);
        } else {
            self.recent_records = Some(records);
        }
    }

    /// The title of the app of that name under the apps root, else the name.
    fn app_title(&self, name: &str) -> String {
        let url = format!("/apps/{name}");
        self.shell
            .apps
            .iter()
            .find(|app| terminal_url(&app.url).split(['?', '#']).next() == Some(url.as_str()))
            .map_or_else(|| name.to_string(), |app| app.title.clone())
    }

    pub(super) fn palette_key(&mut self, mut palette: Palette, press: &KeyPress) {
        self.overlays.pop();
        let rows = {
            self.overlays.push(Overlay::Palette(palette.clone()));
            let rows = self.palette_rows();
            self.overlays.pop();
            rows
        };
        let last = rows.len().saturating_sub(1);
        match &press.key {
            Key::Escape | Key::F(12) => return,
            Key::Up => palette.at = palette.at.saturating_sub(1),
            Key::Down | Key::Tab => palette.at = (palette.at + 1).min(last),
            // emacs and fzf: Ctrl+P and Ctrl+N up and down
            Key::Char('p') if press.ctrl => palette.at = palette.at.saturating_sub(1),
            Key::Char('n') if press.ctrl => palette.at = (palette.at + 1).min(last),
            Key::Enter => {
                if let Some(row) = rows.get(palette.at) {
                    let act = row.act.clone();
                    self.run_menu(act);
                } else if palette.go && !palette.text.trim().is_empty() {
                    self.follow_url(palette.text.trim());
                }
                return;
            }
            Key::Backspace => {
                palette.text.pop();
                palette.at = 0;
                self.palette_typed(&palette);
            }
            Key::Char(ch) if press.is_plain() => {
                palette.text.push(*ch);
                palette.at = 0;
                self.palette_typed(&palette);
            }
            _ => {}
        }
        self.overlays.push(Overlay::Palette(palette));
    }

    /// The server's search waits until the typing stops; go to searches nothing.
    fn palette_typed(&mut self, palette: &Palette) {
        if palette.go || palette.text.trim().chars().count() < 2 {
            self.timers.remove(&Timer::Palette);
            return;
        }
        self.set_timer(Timer::Palette, Instant::now() + Duration::from_millis(SEARCH_MILLIS));
    }

    pub(super) fn request_palette(&mut self) {
        let Some(Overlay::Palette(palette)) = self.overlays.last() else {
            return;
        };
        let text = palette.text.trim().to_string();
        self.palette_found.0 = String::new();
        self.lanes.push(
            Purpose::Palette,
            LinkCall::Json {
                url: "/shellSearch".to_string(),
                method: "get".to_string(),
                parameters: BTreeMap::from([("text".to_string(), text), ("limit".to_string(), "5".to_string())]),
            },
        );
    }

    /// `shellSearch`'s groups of rows, each a screen to open.
    pub(super) fn palette_reply(&mut self, result: Result<serde_json::Value, LinkError>) {
        let value = match result {
            Ok(value) => value,
            Err(err) => {
                self.set_message(format!("The search failed: {err}"), true);
                return;
            }
        };
        let Some(Overlay::Palette(palette)) = self.overlays.last() else {
            return;
        };
        let text = palette.text.clone();
        let mut rows = Vec::new();
        for group in value
            .get("groups")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
        {
            let label = json_text(group, "label");
            for found in group
                .get("rows")
                .and_then(serde_json::Value::as_array)
                .into_iter()
                .flatten()
            {
                let url = json_text(found, "url");
                if url.is_empty() {
                    continue;
                }
                rows.push(PaletteRow {
                    group: label.clone(),
                    title: json_text(found, "title"),
                    subtitle: json_text(found, "subtitle"),
                    act: MenuAct::Url(terminal_url(&url)),
                });
            }
        }
        self.palette_found = (text, rows);
    }

    // ---- menus ----

    pub(super) fn open_menu(&mut self, title: &str, items: Vec<MenuEntry>) {
        self.open_menu_at(title, items, "");
    }

    /// A menu drawn under the button `anchor` (the key it is drawn at).
    pub(super) fn open_menu_at(&mut self, title: &str, items: Vec<MenuEntry>, anchor: &str) {
        if items.is_empty() {
            self.set_message(format!("{title}: nothing to choose."), false);
            return;
        }
        self.overlays.push(Overlay::Menu(Menu {
            title: title.to_string(),
            items,
            at: 0,
            anchor: anchor.to_string(),
        }));
    }

    pub(super) fn menu_key(&mut self, mut menu: Menu, press: &KeyPress) {
        self.overlays.pop();
        let last = menu.items.len().saturating_sub(1);
        match &press.key {
            Key::Escape | Key::F(12) | Key::F(10) => return,
            Key::Up => menu.at = menu.at.saturating_sub(1),
            Key::Down | Key::Tab => menu.at = (menu.at + 1).min(last),
            // Modern: Left and Right move as Up and Down do (Enter alone picks); Ctrl+P and Ctrl+N as in emacs.
            Key::Left if self.scheme == KeyScheme::Modern => menu.at = menu.at.saturating_sub(1),
            Key::Right if self.scheme == KeyScheme::Modern => menu.at = (menu.at + 1).min(last),
            Key::Char('p') if press.ctrl => menu.at = menu.at.saturating_sub(1),
            Key::Char('n') if press.ctrl => menu.at = (menu.at + 1).min(last),
            Key::Home => menu.at = 0,
            Key::End => menu.at = last,
            Key::Enter | Key::Right => {
                if let Some(entry) = menu.items.get(menu.at) {
                    let act = entry.act.clone();
                    self.run_menu(act);
                }
                return;
            }
            // An entry's key (`shortcut`) picks it; else the first letter of an entry.
            Key::Char(ch) if press.is_plain() => {
                let keyed = menu.items.iter().position(|entry| entry.act.key() == Some(*ch));
                let found = keyed.or_else(|| {
                    menu.items.iter().position(|entry| {
                        entry
                            .label
                            .chars()
                            .next()
                            .is_some_and(|first| first.eq_ignore_ascii_case(ch))
                    })
                });
                if let Some(at) = found {
                    let act = menu.items[at].act.clone();
                    self.run_menu(act);
                    return;
                }
            }
            _ => {}
        }
        self.overlays.push(Overlay::Menu(menu));
    }

    pub(super) fn run_menu(&mut self, act: MenuAct) {
        match act {
            MenuAct::Link(id) => self.follow_link(&id),
            MenuAct::Submit(id) => self.submit_form_of(&id, None, false),
            MenuAct::Key(_, act) => self.run_menu(*act),
            MenuAct::Url(url) => self.follow_url(&terminal_url(&url)),
            MenuAct::Dialog(id) => self.open_dialog(&id),
            MenuAct::Load { title, url } => self.open_extra(QUICK, &title, &url),
            MenuAct::Export { list, at } => self.export(&list, at),
            MenuAct::SavedFinds(list) => self.open_saved_finds(&list),
            MenuAct::SaveFind(list) => self.overlays.push(Overlay::Prompt(Prompt {
                title: "Name of the new find".to_string(),
                text: String::new(),
                then: PromptThen::SaveFind(list),
            })),
            MenuAct::Post { url, fields } => self.post_simple(&url, fields),
            MenuAct::Columns(list) => self.open_columns(&list),
            MenuAct::Find(list) => {
                if let Some(at) = self.focus.iter().position(|item| item.key == list) {
                    self.focus_at = at;
                }
                self.open_find();
            }
            MenuAct::EditRow => self.edit_row(),
            MenuAct::Act(action) => self.act(action),
            MenuAct::KeyScheme(scheme) => self.choose_key_scheme(scheme),
            MenuAct::Assist(act) => self.run_assist_act(act),
        }
    }

    /// A transition with no form: its answer is shown and the screen asked for again.
    pub(super) fn post_simple(&mut self, url: &str, fields: BTreeMap<String, String>) {
        self.submitted = Some(Submitted {
            form: String::new(),
            keys: Vec::new(),
            submit_message: String::new(),
            stays_with: None,
            background_hide_id: String::new(),
            background_reload_id: String::new(),
            then: None,
            sent_from: Default::default(),
        });
        self.lanes.push(
            Purpose::Transition,
            LinkCall::Transition {
                url: url.to_string(),
                method: "post".to_string(),
                fields,
            },
        );
    }

    /// A button-menu's items.
    pub(super) fn open_button_menu(&mut self, id: &str) {
        let Some(menu) = self.index.menus.get(id).cloned() else {
            return;
        };
        let items = menu
            .links
            .iter()
            .filter_map(|link| self.index.links.get(link))
            .filter(|link| !link.disabled)
            .map(|link| MenuEntry {
                label: link.text.clone(),
                act: self.keyed(MenuAct::Link(link.id.clone()), &link.id),
            })
            .chain(menu.dialogs.iter().map(|(dialog, label)| MenuEntry {
                label: label.clone(),
                act: self.keyed(MenuAct::Dialog(dialog.clone()), dialog),
            }))
            .collect();
        self.open_menu_at(if menu.text.is_empty() { "More" } else { &menu.text }, items, id);
    }

    /// F10: the screen's actions with a key, its button menus, then the focused list's row actions and tools.
    pub(super) fn open_actions(&mut self) {
        let mut items: Vec<MenuEntry> = self
            .shortcuts()
            .into_iter()
            .map(|shortcut| MenuEntry {
                label: shortcut.label.clone(),
                act: Self::shortcut_act(shortcut),
            })
            .collect();
        for menu in self.index.menus.values() {
            for link in menu.links.iter().filter_map(|link| self.index.links.get(link)) {
                if !link.disabled {
                    items.push(MenuEntry {
                        label: if menu.text.is_empty() {
                            link.text.clone()
                        } else {
                            format!("{} ▸ {}", menu.text, link.text)
                        },
                        act: self.keyed(MenuAct::Link(link.id.clone()), &link.id),
                    });
                }
            }
            for (id, label) in &menu.dialogs {
                items.push(MenuEntry {
                    label: if menu.text.is_empty() {
                        label.clone()
                    } else {
                        format!("{} ▸ {}", menu.text, label)
                    },
                    act: self.keyed(MenuAct::Dialog(id.clone()), id),
                });
            }
        }
        if let Some(list_id) = self.target_list() {
            items.extend(self.list_actions(&list_id));
        }
        self.open_menu("Actions", items);
    }

    /// What can be done with a list: its row actions, the row editor, the find, saved finds, columns and exports.
    pub(super) fn list_actions(&self, list_id: &str) -> Vec<MenuEntry> {
        let mut items = Vec::new();
        let Some(list) = self.list(list_id) else {
            return items;
        };
        for (dialog, owner) in &self.index.dialog_lists {
            if owner == list_id {
                let title = self.index.dialogs.get(dialog).cloned().unwrap_or_default();
                items.push(MenuEntry {
                    label: format!("{title}…"),
                    act: MenuAct::Dialog(dialog.clone()),
                });
            }
        }
        let row = (list_id.to_string(), self.row_at(list_id));
        for dialog in self.index.row_dialogs.get(&row).into_iter().flatten() {
            let title = self.index.dialogs.get(dialog).cloned().unwrap_or_default();
            items.push(MenuEntry {
                label: format!("{title}…"),
                act: MenuAct::Dialog(dialog.clone()),
            });
        }
        if let Some(current) = list.rows.get(self.row_at(list_id)) {
            let nodes = current.cells.iter().flat_map(crate::model::Cell::nodes);
            for node in nodes {
                if let Some(link) = self.index.links.get(node.id()) {
                    if !link.disabled && (link.posts() || link.writes) {
                        items.push(MenuEntry {
                            label: link.text.clone(),
                            act: MenuAct::Link(link.id.clone()),
                        });
                    }
                }
            }
            // The row's links that go somewhere, as `column ▸ text`: Right and Enter open only one of them.
            for (at, cell) in current.cells.iter().enumerate() {
                let column = list.columns.get(at).map_or("", |column| column.title.as_str());
                for node in cell.nodes() {
                    let Some(link) = self.index.links.get(node.id()) else {
                        continue;
                    };
                    if !crate::link::navigates(node) || link.text.is_empty() {
                        continue;
                    }
                    items.push(MenuEntry {
                        label: if column.is_empty() || column == link.text {
                            link.text.clone()
                        } else {
                            format!("{column} ▸ {}", link.text)
                        },
                        act: MenuAct::Link(link.id.clone()),
                    });
                }
            }
        }
        if self.index.rows.contains_key(&row) {
            items.push(MenuEntry {
                label: "Edit row".to_string(),
                act: MenuAct::EditRow,
            });
        }
        if !list.header_fields.is_empty() {
            items.push(MenuEntry {
                label: "Find…".to_string(),
                act: MenuAct::Find(list_id.to_string()),
            });
        }
        if list.saved_finds.is_some() {
            items.push(MenuEntry {
                label: "Saved finds…".to_string(),
                act: MenuAct::SavedFinds(list_id.to_string()),
            });
        }
        if list.select_columns.is_some() {
            items.push(MenuEntry {
                label: "Columns…".to_string(),
                act: MenuAct::Columns(list_id.to_string()),
            });
        }
        for (at, export) in list.exports.iter().enumerate() {
            let label = if export.label.is_empty() {
                export.kind.to_uppercase()
            } else {
                export.label.clone()
            };
            items.push(MenuEntry {
                label: format!("Export {label}"),
                act: MenuAct::Export {
                    list: list_id.to_string(),
                    at,
                },
            });
        }
        items
    }

    /// F6: the apps' quick create items, each a form in a dialog.
    pub(super) fn open_quick_create(&mut self) {
        let items = self
            .quick_create_items()
            .iter()
            .map(|action| MenuEntry {
                label: action.label.clone(),
                act: MenuAct::Load {
                    title: action.label.clone(),
                    url: self.quick_create_url(&action.url),
                },
            })
            .collect();
        self.open_menu("Create", items);
    }

    // ---- extra dialogs: a quick create, the tray, a document, an export as text ----

    /// A dialog of another screen's render: it opens at once, and its body comes when the server answers.
    pub(super) fn open_extra(&mut self, id: &str, title: &str, url: &str) {
        self.set_extra(id, title, Vec::new());
        let url = terminal_url(url);
        if let Some(extra) = self.extras.last_mut() {
            extra.url.clone_from(&url);
        }
        self.request_fragment(id, &url);
        self.show_extra(id);
    }

    pub(super) fn set_extra(&mut self, id: &str, title: &str, c: Vec<Node>) {
        let shown = self.extras.iter().position(|extra| extra.id == id);
        let url = shown.map(|at| self.extras.remove(at).url).unwrap_or_default();
        self.extras.push(Extra {
            id: id.to_string(),
            title: title.to_string(),
            url,
            c,
        });
        self.reindex(true);
    }

    fn show_extra(&mut self, id: &str) {
        self.overlays
            .retain(|overlay| overlay != &Overlay::Dialog(id.to_string()));
        self.overlays.push(Overlay::Dialog(id.to_string()));
        self.rebuild_focus();
        self.focus_first_in_scope();
    }

    /// An extra dialog no longer open goes, with its fields.
    pub(super) fn drop_closed_extras(&mut self) {
        let open: Vec<String> = self.dialogs_open().into_iter().map(str::to_string).collect();
        let before = self.extras.len();
        self.extras.retain(|extra| open.contains(&extra.id));
        if self.extras.len() != before {
            self.reindex(true);
        }
    }

    // ---- the tray ----

    /// Alt+T: the tray's screen of tab `tab`, in a dialog; Left and Right go to the other tabs.
    pub(super) fn open_tray(&mut self, tab: usize) {
        let tray = self.shell.tray.clone();
        let Some((label, url)) = tray.get(tab) else {
            self.set_message("This theme has no tray.".to_string(), false);
            return;
        };
        self.tray_tab = tab;
        let tabs: Vec<String> = tray
            .iter()
            .enumerate()
            .map(|(at, (name, _))| if at == tab { format!("[{name}]") } else { name.clone() })
            .collect();
        let title = format!("{} · {}", label, tabs.join(" "));
        self.open_extra(TRAY, &title, url);
    }

    pub(super) fn tray_key(&mut self, press: &KeyPress) -> bool {
        let count = self.shell.tray.len().max(1);
        match press.key {
            Key::Right => self.open_tray((self.tray_tab + 1) % count),
            Key::Left => self.open_tray((self.tray_tab + count - 1) % count),
            _ => return false,
        }
        true
    }

    // ---- the counters and the drawer's choice ----

    pub(super) fn read_counts(&mut self) {
        self.lanes.push(
            Purpose::Counts,
            LinkCall::Json {
                url: "/shellCounts".to_string(),
                method: "get".to_string(),
                parameters: BTreeMap::new(),
            },
        );
    }

    /// The counts come back; with a count service, they are read again in a minute.
    pub(super) fn counts_reply(&mut self, result: Result<serde_json::Value, LinkError>) {
        if let Ok(value) = result {
            let counts = crate::link::counts_for(&value, &self.shell.suite);
            if !counts.is_empty() {
                self.counts = counts;
                self.set_timer(Timer::Counts, Instant::now() + self.counts_every());
            }
        }
    }

    /// The title line's chips are asked: when the shell data comes, and on a push one of them names.
    pub(super) fn read_indicators(&mut self) {
        self.lanes.push(
            Purpose::Indicators,
            LinkCall::Json {
                url: "/shellIndicators".to_string(),
                method: "get".to_string(),
                parameters: BTreeMap::new(),
            },
        );
    }

    /// The chips come back; a failure keeps the ones shown (the browser asks again later; here the next push or shell).
    pub(super) fn indicators_reply(&mut self, result: Result<serde_json::Value, LinkError>) {
        if let Ok(value) = result {
            let (chips, topics) = crate::link::indicators_of(&value);
            self.indicators = chips;
            self.indicator_topics = topics;
        }
    }

    /// How long until the counters are read again: a minute, or ten while the link pushes.
    pub(super) fn counts_every(&self) -> Duration {
        Duration::from_secs(if self.pushed {
            PUSHED_COUNTS_SECONDS
        } else {
            COUNTS_SECONDS
        })
    }

    /// Whether the link pushes notifications (the loop subscribed), so the minute's read of the counters can wait.
    pub fn set_pushed(&mut self, pushed: bool) {
        self.pushed = pushed;
    }

    /// A notification came: the counters are read now, and its title goes on the message line unless an error holds it.
    /// A room's frame goes to the component that joined its topic instead, and one of Entity Watch to the watch; neither
    /// reads a counter.
    pub fn on_push(&mut self, push: &crate::link::Push) {
        if push.frame {
            if push.message.get("form").is_some() {
                self.together_push(&push.message);
            } else if push.topic == crate::link::WATCH_TOPIC {
                self.watch_push(&push.message);
            } else {
                self.component_push(push);
            }
            return;
        }
        self.read_counts();
        if self
            .indicator_topics
            .iter()
            .any(|prefix| push.topic.starts_with(prefix.as_str()))
        {
            self.read_indicators();
        }
        if !push.title.is_empty() && !self.message_is_error() {
            self.set_message(push.title.clone(), false);
        }
        if push.topic == "AgentRun" {
            self.assist_push(push);
        }
    }

    /// The drawer's choice is kept as the user's preference, as qvt keeps `QUASAR_LEFT_OPEN`.
    pub(super) fn keep_drawer(&mut self, open: bool) {
        self.keep_preference("TUI_DRAWER_OPEN", if open { "true" } else { "false" });
    }

    /// A choice of the user's kept on the server: the drawer, the mouse, the key scheme.
    pub(super) fn keep_preference(&mut self, key: &str, value: &str) {
        self.lanes.push(
            Purpose::Preference,
            LinkCall::Json {
                url: "/apps/setPreference".to_string(),
                method: "post".to_string(),
                parameters: BTreeMap::from([
                    ("preferenceKey".to_string(), key.to_string()),
                    ("preferenceValue".to_string(), value.to_string()),
                ]),
            },
        );
    }

    // ---- the screen's menu data: its documents and saved finds ----

    pub(super) fn request_menu(&mut self) {
        let path = self.path().to_string();
        if path.is_empty() {
            return;
        }
        let url = format!(
            "/menuData{}",
            if path.starts_with('/') {
                path.clone()
            } else {
                format!("/{path}")
            }
        );
        self.lanes.push(
            Purpose::Menu,
            LinkCall::Json {
                url,
                method: "get".to_string(),
                parameters: self.parameters().clone(),
            },
        );
    }

    /// The last entry of `menuData` is the screen: its `savedFinds` for the drawer. Each entry is a level of the path with
    /// its subscreens: those below the app's top-level screens are nested in the drawer (`drawer_rows_with_levels`), and
    /// its `screenDocList` in the help, as a screen's documents show on its subscreens (a title once).
    pub(super) fn menu_reply(&mut self, result: Result<serde_json::Value, LinkError>) {
        let Ok(value) = result else {
            // The help and drawer work without them.
            return;
        };
        let Some(entries) = value.as_array() else {
            return;
        };
        self.deep_menu = entries.iter().filter_map(menu_level).collect();
        let mut docs: Vec<(String, String, String)> = Vec::new();
        for doc in entries
            .iter()
            .filter_map(|entry| entry.get("screenDocList").and_then(serde_json::Value::as_array))
            .flatten()
        {
            let title = json_text(doc, "title");
            if !docs.iter().any(|(seen, _, _)| *seen == title) {
                docs.push((title, json_text(doc, "index"), json_text(doc, "path")));
            }
        }
        self.docs = docs;
        let Some(screen) = entries.last() else {
            return;
        };
        self.ext_actions = screen
            .get("extActions")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .filter(|action| json_text(action, "kind") == "screen")
            .map(|action| super::ExtAction {
                title: json_text(action, "label"),
                url: json_text(action, "url"),
                parameters: action
                    .get("parameters")
                    .and_then(serde_json::Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter(|parameter| parameter.get("value").is_none())
                    .map(|parameter| (json_text(parameter, "name"), json_text(parameter, "from")))
                    .collect(),
                values: action
                    .get("parameters")
                    .and_then(serde_json::Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter(|parameter| parameter.get("value").is_some())
                    .map(|parameter| (json_text(parameter, "name"), json_text(parameter, "value")))
                    .collect(),
                condition: action.get("condition").filter(|test| test.is_object()).map(|test| {
                    (
                        json_text(test, "field"),
                        json_text(test, "op"),
                        json_text(test, "value"),
                    )
                }),
            })
            .collect();
        self.finds = screen
            .get("savedFinds")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .map(|find| {
                let title = json_text(find, "title");
                MenuItem {
                    title: if title.is_empty() {
                        json_text(find, "name")
                    } else {
                        title
                    },
                    url: json_text(find, "pathWithParams"),
                    ..MenuItem::default()
                }
            })
            .collect();
    }

    /// A document's number in the help: its text, converted on the server, in a dialog.
    pub(super) fn open_doc(&mut self, digit: char) {
        let Some((title, index, path)) = digit
            .to_digit(10)
            .and_then(|n| usize::try_from(n).ok())
            .and_then(|n| n.checked_sub(1))
            .and_then(|at| self.docs.get(at))
            .cloned()
        else {
            return;
        };
        self.set_extra(DOC, &title, Vec::new());
        self.show_extra(DOC);
        // the screen that has the document; a server that names none has only the screen's own
        let url = format!("{}/screenDoc", if path.is_empty() { self.path() } else { &path });
        self.lanes.push(
            Purpose::Help,
            LinkCall::Json {
                url,
                method: "get".to_string(),
                parameters: BTreeMap::from([
                    ("docIndex".to_string(), index),
                    ("renderMode".to_string(), "tui".to_string()),
                ]),
            },
        );
    }

    pub(super) fn doc_reply(&mut self, result: Result<serde_json::Value, LinkError>) {
        let title = self
            .extras
            .iter()
            .find(|extra| extra.id == DOC)
            .map(|extra| extra.title.clone())
            .unwrap_or_default();
        let node = match result.map(crate::model::node_of) {
            Ok(Ok(node)) => node,
            Ok(Err(err)) => Node::Error {
                id: "doc".to_string(),
                text: format!("The document did not read: {err}"),
            },
            Err(err) => Node::Error {
                id: "doc".to_string(),
                text: format!("The document did not load: {err}"),
            },
        };
        let mut nodes = vec![node];
        crate::model::prefix_ids(&mut nodes, "doc/");
        self.set_extra(DOC, &title, nodes);
    }

    // ---- find text ----

    pub(super) fn search_key(&mut self, mut text: String, press: &KeyPress) {
        self.overlays.pop();
        match &press.key {
            Key::Escape | Key::F(12) => {}
            Key::Enter => {
                if !text.is_empty() {
                    self.search = text;
                }
                self.find_next(true);
            }
            Key::Backspace => {
                text.pop();
                self.overlays.push(Overlay::Search(text));
            }
            Key::Char(ch) if press.is_plain() => {
                text.push(*ch);
                self.overlays.push(Overlay::Search(text));
            }
            _ => self.overlays.push(Overlay::Search(text)),
        }
    }

    /// The next (or previous) item of the focus order whose text holds the search: a link, a field's title or value,
    /// a list row, a tree row, a button menu by its items. A list's or tree's matching row becomes its current row.
    pub(super) fn find_next(&mut self, forward: bool) {
        if self.search.is_empty() {
            self.overlays.push(Overlay::Search(String::new()));
            return;
        }
        let needle = self.search.to_lowercase();
        let mut stops: Vec<(usize, Option<usize>)> = Vec::new();
        for (at, item) in self.focus.iter().enumerate() {
            match item.kind {
                FocusKind::List => {
                    for (row, cells) in self.list_page(&item.key).iter().enumerate() {
                        let text: String = cells
                            .cells
                            .iter()
                            .flat_map(crate::model::Cell::parts)
                            .map(|part| format!("{} ", part.text()))
                            .collect();
                        if text.to_lowercase().contains(&needle) {
                            stops.push((at, Some(row)));
                        }
                    }
                }
                FocusKind::Tree => {
                    let rows = self
                        .trees
                        .get(&item.key)
                        .map(super::structure::TreeState::rows)
                        .unwrap_or_default();
                    for (row, tree_row) in rows.iter().enumerate() {
                        if tree_row.text.to_lowercase().contains(&needle) {
                            stops.push((at, Some(row)));
                        }
                    }
                }
                FocusKind::Component => {
                    stops.extend(
                        self.component_text_lines(&item.key, &needle)
                            .into_iter()
                            .map(|line| (at, Some(line))),
                    );
                }
                _ => {
                    if self.item_text(item).to_lowercase().contains(&needle) {
                        stops.push((at, None));
                    }
                }
            }
        }
        let here = (
            self.focus_at,
            self.focus().and_then(|item| match item.kind {
                FocusKind::List => Some(self.row_at(&item.key)),
                FocusKind::Tree => self.trees.get(&item.key).map(|state| state.at),
                FocusKind::Component => self.component_text_line(&item.key),
                _ => None,
            }),
        );
        let found = if forward {
            stops
                .iter()
                .find(|stop| stop.0 > here.0 || (stop.0 == here.0 && stop.1 > here.1))
                .or(stops.first())
        } else {
            stops
                .iter()
                .rev()
                .find(|stop| stop.0 < here.0 || (stop.0 == here.0 && stop.1 < here.1))
                .or(stops.last())
        }
        .copied();
        match found {
            Some((at, row)) => {
                self.focus_at = at;
                if let (Some(row), Some(item)) = (row, self.focus.get(at).cloned()) {
                    match item.kind {
                        FocusKind::Tree => self.set_tree_at(&item.key, row),
                        FocusKind::Component => self.component_go_to_text(&item.key, row, &needle),
                        _ => {
                            self.rows.insert(item.key, row);
                        }
                    }
                }
                self.set_message(format!("Found \"{}\"", self.search), false);
            }
            // a subscreen tab is no stop: say how it opens (past the ninth, tabs have no number key)
            None => match self.tab_named(&self.search) {
                Some(at) => {
                    let title = self.index.tabs[at].title.clone();
                    let how = if at < 9 {
                        format!("Alt+{} opens it", at + 1)
                    } else {
                        "Ctrl+PgDn reaches it".to_string()
                    };
                    self.set_message(format!("Found the tab \"{title}\": {how}"), false);
                }
                None => self.set_message(format!("\"{}\" is not on this screen", self.search), true),
            },
        }
    }

    /// The subscreen tab `text` names: the one titled so (ignoring case), else the one tab whose title holds it.
    pub fn tab_named(&self, text: &str) -> Option<usize> {
        let wanted = text.trim().to_lowercase();
        if wanted.is_empty() {
            return None;
        }
        let titles: Vec<String> = self.index.tabs.iter().map(|tab| tab.title.to_lowercase()).collect();
        if let Some(at) = titles.iter().position(|title| title.trim() == wanted) {
            return Some(at);
        }
        let holding: Vec<usize> = (0..titles.len()).filter(|at| titles[*at].contains(&wanted)).collect();
        match holding.as_slice() {
            [at] => Some(*at),
            _ => None,
        }
    }

    /// Open the subscreen tab at `at` (from 0), as Alt+N does for the first nine. False when there is none, or it is
    /// not a link.
    pub fn open_tab(&mut self, at: usize) -> bool {
        match self.index.tabs.get(at).map(|tab| tab.url.clone()) {
            Some(url) if !url.is_empty() => {
                self.follow_url(&url);
                true
            }
            _ => false,
        }
    }

    fn item_text(&self, item: &FocusItem) -> String {
        if let Some(link) = self.index.links.get(&item.key) {
            return link.text.clone();
        }
        if let Some(field) = self.index.fields.get(&item.node) {
            return format!("{} {}", field.title, self.buffer(&item.key));
        }
        if let Some(title) = self.index.dialogs.get(&item.key) {
            return title.clone();
        }
        if let Some(menu) = self.index.menus.get(&item.key) {
            // a button menu is found by its items too, which show only while it is open
            let mut text = menu.text.clone();
            for link in &menu.links {
                if let Some(info) = self.index.links.get(link) {
                    text.push(' ');
                    text.push_str(&info.text);
                }
            }
            for (_, label) in &menu.dialogs {
                text.push(' ');
                text.push_str(label);
            }
            return text;
        }
        item.key.clone()
    }

    // ---- exports ----

    /// An export of a list: a file the loop saves (csv, xlsx, pdf), or the text render shown in a dialog.
    pub(super) fn export(&mut self, list_id: &str, at: usize) {
        let Some(export) = self.list(list_id).and_then(|list| list.exports.get(at)).cloned() else {
            return;
        };
        let location = Location::of_url(&export.url);
        self.lanes.push(
            Purpose::Export,
            LinkCall::Raw {
                url: location.path,
                parameters: location.parameters,
            },
        );
        self.set_message(format!("Exporting {}…", export.kind), false);
    }

    pub(super) fn export_reply(&mut self, result: Result<RawBody, LinkError>) {
        let body = match result {
            Ok(body) => body,
            Err(err) => {
                self.set_message(format!("The export failed: {err}"), true);
                return;
            }
        };
        if body.content_type.starts_with("text/plain") {
            let text = String::from_utf8_lossy(&body.bytes).into_owned();
            let node = Node::Text {
                id: "text/body".to_string(),
                text: crate::model::clean_text(&text),
                style: "pre".to_string(),
                tone: String::new(),
            };
            self.set_extra(TEXT, "Export as text", vec![node]);
            self.show_extra(TEXT);
            return;
        }
        self.downloads.push(body);
    }

    // ---- saved finds ----

    pub(super) fn open_saved_finds(&mut self, list_id: &str) {
        let Some(saved) = self.list(list_id).and_then(|list| list.saved_finds.clone()) else {
            return;
        };
        let mut items = Vec::new();
        if !saved.clear_url.is_empty() {
            items.push(MenuEntry {
                label: "Clear the current find".to_string(),
                act: MenuAct::Url(saved.clear_url.clone()),
            });
        }
        for find in &saved.finds {
            let mut label = find.name.clone();
            if find.default {
                label.push_str(" (default)");
            }
            if find.active {
                label = format!("• {label}");
            }
            items.push(MenuEntry {
                label,
                act: MenuAct::Url(find.url.clone()),
            });
        }
        if !saved.parameters.is_empty() {
            items.push(MenuEntry {
                label: "Save the current find…".to_string(),
                act: MenuAct::SaveFind(list_id.to_string()),
            });
        }
        let base = |id: &str| {
            let mut fields = saved.parameters.clone();
            fields.insert("formLocation".to_string(), saved.form_location.clone());
            fields.insert("formListFindId".to_string(), id.to_string());
            fields
        };
        for find in &saved.finds {
            let (button, label) = if find.default {
                ("ClearDefault", format!("Clear default: {}", find.name))
            } else {
                ("MakeDefault", format!("Make default: {}", find.name))
            };
            let mut fields = base(&find.id);
            fields.insert(button.to_string(), "Y".to_string());
            items.push(MenuEntry {
                label,
                act: MenuAct::Post {
                    url: saved.save_url.clone(),
                    fields,
                },
            });
            if find.mine {
                let mut fields = base(&find.id);
                fields.insert("DeleteFind".to_string(), "Y".to_string());
                items.push(MenuEntry {
                    label: format!("Delete: {}", find.name),
                    act: MenuAct::Post {
                        url: saved.save_url.clone(),
                        fields,
                    },
                });
            }
        }
        self.open_menu("Saved finds", items);
    }

    pub(super) fn prompt_key(&mut self, mut prompt: Prompt, press: &KeyPress) {
        self.overlays.pop();
        let PromptThen::SaveFind(list_id) = prompt.then.clone() else {
            self.assist_prompt_key(prompt, press);
            return;
        };
        match &press.key {
            Key::Escape | Key::F(12) => {}
            Key::Enter => {
                let Some(saved) = self.list(&list_id).and_then(|list| list.saved_finds.clone()) else {
                    return;
                };
                if prompt.text.trim().is_empty() {
                    self.set_message("A find needs a name.".to_string(), true);
                    self.overlays.push(Overlay::Prompt(prompt));
                    return;
                }
                let mut fields = saved.parameters.clone();
                fields.insert("formLocation".to_string(), saved.form_location.clone());
                fields.insert("_findDescription".to_string(), prompt.text.trim().to_string());
                self.post_simple(&saved.save_url, fields);
            }
            _ => {
                let mut cursor = prompt.text.chars().count();
                edit::apply(&mut prompt.text, &mut cursor, press, &Limits::default());
                self.overlays.push(Overlay::Prompt(prompt));
            }
        }
    }

    // ---- columns ----

    pub(super) fn open_columns(&mut self, list_id: &str) {
        let Some(select) = self.list(list_id).and_then(|list| list.select_columns.clone()) else {
            return;
        };
        let mut entries = Vec::new();
        for (column, fields) in select.shown.iter().enumerate() {
            for field in fields {
                entries.push(ColumnEntry {
                    name: field.name.clone(),
                    title: field.title.clone(),
                    column: Some(column),
                });
            }
        }
        entries.extend(select.hidden.iter().map(|field| ColumnEntry {
            name: field.name.clone(),
            title: field.title.clone(),
            column: None,
        }));
        self.overlays.push(Overlay::Columns(Columns {
            list: list_id.to_string(),
            entries,
            at: 0,
        }));
    }

    /// Space shows or hides a field; Alt+Up and Alt+Down move it among the columns; Enter saves; `r` puts back the
    /// list's own columns.
    pub(super) fn columns_key(&mut self, mut columns: Columns, press: &KeyPress) {
        self.overlays.pop();
        let last = columns.entries.len().saturating_sub(1);
        match (&press.key, press.alt) {
            (Key::Escape | Key::F(12), _) => return,
            (Key::Up, true) => columns.move_by(-1),
            (Key::Down, true) => columns.move_by(1),
            (Key::Up, false) => columns.at = columns.at.saturating_sub(1),
            (Key::Down | Key::Tab, false) => columns.at = (columns.at + 1).min(last),
            (Key::Char(' '), _) => columns.toggle(),
            (Key::Enter, _) => {
                self.save_columns(&columns, false);
                return;
            }
            (Key::Char('r'), false) => {
                self.save_columns(&columns, true);
                return;
            }
            _ => {}
        }
        self.overlays.push(Overlay::Columns(columns));
    }

    /// The arrangement as qvt's `columnsTree`: the hidden fields, then a column a group.
    fn save_columns(&mut self, columns: &Columns, reset: bool) {
        let Some(select) = self.list(&columns.list).and_then(|list| list.select_columns.clone()) else {
            return;
        };
        let mut fields = select.parameters.clone();
        fields.insert("formLocation".to_string(), select.form_location.clone());
        if reset {
            fields.insert("ResetColumns".to_string(), "ResetColumns".to_string());
        } else {
            fields.insert("SaveColumns".to_string(), "SaveColumns".to_string());
            fields.insert("columnsTree".to_string(), columns.tree().to_string());
        }
        self.post_simple(&select.url, fields);
    }
}

impl Columns {
    /// Show a hidden field in a new last column; hide a shown one.
    fn toggle(&mut self) {
        let next = self
            .entries
            .iter()
            .filter_map(|entry| entry.column)
            .max()
            .map_or(0, |n| n + 1);
        if let Some(entry) = self.entries.get_mut(self.at) {
            entry.column = match entry.column {
                Some(_) => None,
                None => Some(next),
            };
        }
        self.renumber();
    }

    /// Move the highlighted field's column before or after its neighbour's.
    fn move_by(&mut self, delta: isize) {
        let Some(column) = self.entries.get(self.at).and_then(|entry| entry.column) else {
            return;
        };
        let count = self
            .entries
            .iter()
            .filter_map(|entry| entry.column)
            .max()
            .map_or(0, |n| n + 1);
        let Some(other) = column.checked_add_signed(delta).filter(|other| *other < count) else {
            return;
        };
        for entry in &mut self.entries {
            entry.column = match entry.column {
                Some(n) if n == column => Some(other),
                Some(n) if n == other => Some(column),
                kept => kept,
            };
        }
        let name = self.entries[self.at].name.clone();
        self.renumber();
        self.at = self.entries.iter().position(|entry| entry.name == name).unwrap_or(0);
    }

    /// Shown fields first in column order, the columns numbered from 0 with no gaps, then the hidden ones.
    fn renumber(&mut self) {
        let name = self.entries.get(self.at).map(|entry| entry.name.clone());
        self.entries.sort_by_key(|entry| entry.column.unwrap_or(usize::MAX));
        let mut map = BTreeMap::new();
        for entry in &mut self.entries {
            if let Some(column) = entry.column {
                let next = map.len();
                entry.column = Some(*map.entry(column).or_insert(next));
            }
        }
        if let Some(name) = name {
            self.at = self.entries.iter().position(|entry| entry.name == name).unwrap_or(0);
        }
    }

    /// `[{id: "hidden", children}, {id: "column_0", children}, …]`, each child `{id: field name}`.
    pub fn tree(&self) -> serde_json::Value {
        let child = |entry: &ColumnEntry| serde_json::json!({"id": entry.name, "label": entry.title});
        let hidden: Vec<serde_json::Value> = self.entries.iter().filter(|e| e.column.is_none()).map(child).collect();
        let mut tree = vec![serde_json::json!({"id": "hidden", "children": hidden})];
        let count = self
            .entries
            .iter()
            .filter_map(|entry| entry.column)
            .max()
            .map_or(0, |n| n + 1);
        for column in 0..count {
            let children: Vec<serde_json::Value> = self
                .entries
                .iter()
                .filter(|entry| entry.column == Some(column))
                .map(child)
                .collect();
            tree.push(serde_json::json!({"id": format!("column_{column}"), "children": children}));
        }
        serde_json::Value::Array(tree)
    }
}

/// A url of a location, with its parameters.
fn location_text(location: &Location) -> String {
    if location.parameters.is_empty() {
        return location.path.clone();
    }
    let query: Vec<String> = location
        .parameters
        .iter()
        .map(|(name, value)| format!("{}={}", encode(name), encode(value)))
        .collect();
    format!("{}?{}", location.path, query.join("&"))
}

/// A level of the menu data with subscreens: its path and its subscreens as drawer items (`pathWithParams`, else
/// `path`; `disableLink` dimmed), the one on the path named. None for a level with none.
fn menu_level(entry: &serde_json::Value) -> Option<super::MenuLevel> {
    let subscreens = entry.get("subscreens")?.as_array().filter(|list| !list.is_empty())?;
    let path = terminal_url(&json_text(entry, "path"));
    if path.is_empty() {
        return None;
    }
    let mut active_title = String::new();
    let items = subscreens
        .iter()
        .filter_map(|item| {
            let title = json_text(item, "title");
            let url = match json_text(item, "pathWithParams") {
                with_params if with_params.is_empty() => json_text(item, "path"),
                with_params => with_params,
            };
            if title.is_empty() && url.is_empty() {
                return None;
            }
            if item.get("active").and_then(serde_json::Value::as_bool) == Some(true) {
                active_title.clone_from(&title);
            }
            Some(MenuItem {
                title: if title.is_empty() {
                    json_text(item, "name")
                } else {
                    title
                },
                url: terminal_url(&url),
                disabled: item.get("disableLink").and_then(serde_json::Value::as_bool) == Some(true),
                group: json_text(item, "group"),
                ..MenuItem::default()
            })
        })
        .collect();
    Some(super::MenuLevel {
        path: path.split(['?', '#']).next().unwrap_or(&path).to_string(),
        title: json_text(entry, "title"),
        items,
        active_title,
    })
}

pub(super) fn json_text(value: &serde_json::Value, name: &str) -> String {
    match value.get(name) {
        Some(serde_json::Value::String(text)) => text.clone(),
        Some(serde_json::Value::Number(number)) => number.to_string(),
        Some(serde_json::Value::Bool(flag)) => flag.to_string(),
        _ => String::new(),
    }
}
