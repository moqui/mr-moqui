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

//! The client components a `tui` text names (plans/archive/Screen-TUI-Impl.md 2.9): the terminal twin of a `.qvue` screen or of
//! an inline `qvt` part. A component is registered by name with `inventory`, as native components are; an add-on crate
//! registers its own the same way, behind a `tui` feature of its crate:
//!
//! ```ignore
//! inventory::submit! { moqui_tui::Registered(&MyInbox) }
//! ```
//!
//! A component draws itself as lines of text in theme roles, so it needs no Revue import and its tests run without a
//! terminal. Its data comes from the screen's own transitions (the ones its `.qvue` twin calls), through the session's
//! link; it holds its state in a [`ComponentState`] the session keeps by node id.

mod artifact_browser;
mod board;
mod calc;
mod calendar;
mod chart;
pub(crate) mod code;
mod lanes;
mod map;
pub(crate) mod report;
mod report_editor;
mod timeline;
mod tree;
pub(crate) mod world;

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::keys::KeyPress;
use crate::theme::{Rgb, Role};

/// A run of text in one look.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub role: Role,
    pub bold: bool,
    pub reverse: bool,
    pub underline: bool,
    pub italic: bool,
    /// A document's own text color and fill (a sheet's cell), drawn in place of the role's where the theme finds them
    /// readable ([`crate::theme::Theme::readable`]).
    pub color: Option<Rgb>,
    pub fill: Option<Rgb>,
}

impl Span {
    pub fn new(text: impl Into<String>, role: Role) -> Self {
        Self {
            text: text.into(),
            role,
            bold: false,
            reverse: false,
            underline: false,
            italic: false,
            color: None,
            fill: None,
        }
    }

    pub fn italic(mut self) -> Self {
        self.italic = true;
        self
    }

    /// A document's own colors: its text color and its fill, each None for the theme's.
    pub fn colors(mut self, color: Option<Rgb>, fill: Option<Rgb>) -> Self {
        self.color = color;
        self.fill = fill;
        self
    }

    pub fn bold(mut self) -> Self {
        self.bold = true;
        self
    }

    pub fn reverse(mut self) -> Self {
        self.reverse = true;
        self
    }

    pub fn underline(mut self) -> Self {
        self.underline = true;
        self
    }
}

/// One line of a component, its spans left to right.
pub type Line = Vec<Span>;

/// The text of a line, for tests and the find.
pub fn line_text(line: &Line) -> String {
    line.iter().map(|span| span.text.as_str()).collect()
}

/// What a component keeps between frames.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ComponentState {
    /// What its transition answered, once it has.
    pub data: Option<Value>,
    /// Why the data did not load.
    pub error: String,
    /// The highlighted item.
    pub at: usize,
    /// A second choice: a board's target column while a card moves.
    pub choosing: Option<usize>,
    /// Its own request parameters: a calendar's month.
    pub parameters: BTreeMap<String, String>,
    /// The data was asked for and has not come.
    pub loading: bool,
    /// The current source changed while its earlier read was in flight.
    pub reload_pending: bool,
    /// The rows a tree has closed, by key.
    pub closed: BTreeSet<String>,
    /// Client-only structured widget state; never sent as an authorization context.
    pub local: Value,
    /// The terminal's rows (0 before it is sized), for a component that loads what fits on screen: a sheet's rows.
    pub rows: u16,
    /// It holds the focus as it is drawn: what only then applies (a report's key hint) shows.
    pub focused: bool,
    /// The session sends its frames and gives it its topics' pushes ([`Component::topics`]); else it polls.
    pub pushed: bool,
}

impl ComponentState {
    /// An item is picked up, to be put elsewhere.
    pub(crate) fn is_moving(&self) -> bool {
        self.choosing.is_some() || self.local.get("lifted").is_some()
    }
}

/// A push topic a component wants, with the frames that join and leave it: a CalcGrid room's `calc:<room>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Topic {
    pub name: String,
    pub join: Value,
    pub leave: Value,
}

/// What a key asks of the session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    /// Ask for the data again, with the state's parameters.
    Reload,
    /// Reload the current screen, including inline server-authorized component props.
    ReloadScreen,
    /// Save an authorized report response {contentBase64,contentType,filename}.
    DownloadReport(String),
    /// Read an authorized component endpoint without replacing the screen.
    Read(String),
    /// Edit an existing field in the named form, just as typing does.
    SetFormField { form: String, field: String, value: String },
    /// Post to a transition of the screen (a name under its path, or a path), then ask for the data again.
    Post {
        url: String,
        fields: BTreeMap<String, String>,
    },
    /// Post to a transition of the screen that answers JSON (a name under its path, or a path): the answer goes to
    /// [`Component::receive`], as a read's does. A sheet's edit.
    Call {
        url: String,
        parameters: BTreeMap<String, String>,
    },
    /// Open a screen.
    Follow(String),
    /// A line for the message line.
    Message(String),
    /// Put text on the terminal's clipboard (OSC 52), as a drag's selection is.
    Copy(String),
    /// A frame for the push channel, after the joins of the component's topics: a CalcGrid room's `select`. Dropped
    /// while the session sends no frames ([`ComponentState::pushed`]).
    Frame(Value),
}

/// A client component.
pub trait Component: Sync {
    fn name(&self) -> &'static str;

    /// Where the data comes from: a transition (a name under the screen's path, or a path) and its parameters. None when
    /// the props hold everything.
    fn source(&self, props: &Value, state: &ComponentState) -> Option<(String, BTreeMap<String, String>)>;

    /// The lines at `width` columns; `wide` is the lg width class and up, where a board shows its columns side by side.
    fn lines(&self, props: &Value, state: &ComponentState, width: u16, wide: bool) -> Vec<Line>;

    /// A key while the component has focus. None when it is not the component's key, so it goes on to the screen's.
    fn key(&self, props: &Value, state: &mut ComponentState, press: &KeyPress, wide: bool) -> Option<Vec<Act>>;

    /// Whether its items are the rows of a list, which it is a view of.
    fn shows_rows(&self) -> bool {
        false
    }

    /// What tells each item [`ComponentState::at`] can be at from the others, in the order it counts them, so that the
    /// highlight stays on its item when the data comes again. Empty for a component whose items have no such.
    fn items(&self, _props: &Value, _state: &ComponentState) -> Vec<String> {
        Vec::new()
    }

    /// Accept a successful authorized JSON read. Components may merge bounded live data.
    fn receive(&self, _props: &Value, state: &mut ComponentState, value: Value) {
        state.data = Some(value);
    }

    /// Pasted text while the component has focus. None when it takes no paste.
    fn paste(&self, _props: &Value, _state: &mut ComponentState, _text: &str) -> Option<Vec<Act>> {
        None
    }

    /// The lines of its own text that hold `needle` (lower case), in order, for the screen's text search: an editor,
    /// whose text is more than the screen shows. None for a component whose text the search does not reach.
    fn text_lines(&self, _props: &Value, _state: &ComponentState, _needle: &str) -> Vec<usize> {
        Vec::new()
    }

    /// The line of [`Self::text_lines`] its cursor is on.
    fn text_line(&self, _props: &Value, _state: &ComponentState) -> usize {
        0
    }

    /// Move to `needle` on the line `line`, one of [`Self::text_lines`].
    fn go_to_text(&self, _props: &Value, _state: &mut ComponentState, _line: usize, _needle: &str) {}

    /// Whether Enter writes in its text (an editor's line break), so pressing the component by name only focuses it.
    fn enter_writes(&self) -> bool {
        false
    }

    /// Poll only while the component has explicitly enabled it.
    fn poll_millis(&self, _props: &Value, _state: &ComponentState) -> Option<u64> {
        None
    }

    /// Whether the scheduled tick waits for typing to stop (a check of the text) rather than polling: the agent mode
    /// fires such a wait at once, as it does a server search's.
    fn tick_is_wait(&self, _props: &Value, _state: &ComponentState) -> bool {
        false
    }

    /// Whether the component asks for the whole terminal, without the app's chrome: a dashboard's kiosk mode.
    fn kiosk(&self, _props: &Value, _state: &ComponentState) -> bool {
        false
    }

    /// The push topics it wants while it is on screen, when its state is `pushed`: the session sends each one's join
    /// once it is wanted and its leave once it is not (the component gone, or the topic changed), and gives the
    /// component the frames pushed on it ([`Self::push`]).
    fn topics(&self, _props: &Value, _state: &ComponentState) -> Vec<Topic> {
        Vec::new()
    }

    /// A frame pushed on one of its topics, as the server sent it.
    fn push(&self, _props: &Value, _state: &mut ComponentState, _frame: &Value) -> Vec<Act> {
        Vec::new()
    }

    /// A scheduled component tick. Most polling widgets simply read their source again.
    fn tick(&self, _props: &Value, _state: &mut ComponentState) -> Vec<Act> {
        vec![Act::Reload]
    }

    /// The component's keys for the help: key, then what it does.
    fn help(&self) -> &'static [(&'static str, &'static str)];
}

/// A component as `inventory` collects it.
pub struct Registered(pub &'static dyn Component);

inventory::collect!(Registered);

inventory::submit! { Registered(&artifact_browser::ArtifactBrowser) }
inventory::submit! { Registered(&board::Board) }
inventory::submit! { Registered(&calc::CalcGrid) }
inventory::submit! { Registered(&calendar::Calendar) }
inventory::submit! { Registered(&chart::Chart) }
inventory::submit! { Registered(&code::Code) }
inventory::submit! { Registered(&map::Map) }
inventory::submit! { Registered(&report::ReportPanel) }
inventory::submit! { Registered(&report::ReportDashboard) }
inventory::submit! { Registered(&report::TraceWaterfall) }
inventory::submit! { Registered(&report::LogTail) }
inventory::submit! { Registered(&lanes::Lanes) }
inventory::submit! { Registered(&report::ReportPlaylist) }
inventory::submit! { Registered(&report_editor::ReportDefinitionEditor) }
inventory::submit! { Registered(&report_editor::ReportQueryEditor) }
inventory::submit! { Registered(&timeline::Timeline) }
inventory::submit! { Registered(&tree::Tree) }

/// The component registered under `name`.
pub fn find(name: &str) -> Option<&'static dyn Component> {
    inventory::iter::<Registered>
        .into_iter()
        .map(|registered| registered.0)
        .find(|component| component.name() == name)
}

/// The names of the components this client knows, for `=` (a remote client knows only those built into it).
pub fn names() -> Vec<&'static str> {
    let mut names: Vec<&'static str> = inventory::iter::<Registered>
        .into_iter()
        .map(|registered| registered.0.name())
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}

// ---- helpers the components share ----

/// A string prop, or the default.
fn prop<'a>(props: &'a Value, name: &str, default: &'a str) -> &'a str {
    props.get(name).and_then(Value::as_str).unwrap_or(default)
}

/// A value as display text: a string as it is, a number as JSON writes it.
fn text_of(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        Some(Value::Bool(flag)) => flag.to_string(),
        _ => String::new(),
    }
}

/// `value` percent-encoded as one value of an address.
fn encoded(value: &str) -> String {
    value
        .bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
                char::from(byte).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

/// The address `open` with each `{name}` replaced by the row's value of that name, encoded as one value of the address. An
/// `open` that is one `{name}` alone is the whole address the row gives (a step's `{_open}`), as it is.
fn row_address(open: &str, row: &Value) -> String {
    let mut url = open.to_string();
    for (name, value) in row.as_object().into_iter().flatten() {
        let (slot, value) = (format!("{{{name}}}"), text_of(Some(value)));
        if open == slot {
            return value;
        }
        url = url.replace(&slot, &encoded(&value));
    }
    url
}

/// The list under `key` of the data, else of the props, else the data itself when it is a list.
fn list<'a>(props: &'a Value, state: &'a ComponentState, key: &str) -> Vec<&'a Value> {
    let from = |value: &'a Value| value.get(key).and_then(Value::as_array);
    state
        .data
        .as_ref()
        .and_then(from)
        .or_else(|| from(props))
        .or_else(|| state.data.as_ref().and_then(Value::as_array))
        .map(|items| items.iter().collect())
        .unwrap_or_default()
}

/// The highlight of a component whose data came again: `before` is what [`Component::items`] had then. It is on its item
/// where that is now, else where it was; the move of an item that is gone is given up.
pub(crate) fn follow_item(component: &dyn Component, before: &[String], props: &Value, state: &mut ComponentState) {
    let now = component.items(props, state);
    let Some(item) = before.get(state.at).filter(|_| *before != now[..]) else {
        return;
    };
    let mut there = (0..now.len()).filter(|at| now[*at] == *item && !item.is_empty());
    match (there.next(), there.next()) {
        (Some(at), None) => state.at = at,
        // more than one that cannot be told apart
        (Some(_), Some(_)) => {}
        (None, _) => {
            state.at = state.at.min(now.len().saturating_sub(1));
            state.choosing = None;
        }
    }
}

/// The data source: the `source` prop and the state's parameters.
fn source_of(props: &Value, state: &ComponentState) -> Option<(String, BTreeMap<String, String>)> {
    let source = prop(props, "source", "");
    (!source.is_empty()).then(|| (source.to_string(), state.parameters.clone()))
}

/// A Quasar color name as a theme role.
fn role_of_color(color: &str) -> Role {
    let base = color.split('-').next().unwrap_or(color);
    match base {
        "primary" | "blue" | "indigo" => Role::Primary,
        "positive" | "green" | "teal" => Role::Positive,
        "negative" | "red" => Role::Negative,
        "warning" | "orange" | "amber" | "yellow" => Role::Warning,
        "info" | "cyan" | "light" => Role::Info,
        "secondary" | "purple" => Role::Secondary,
        _ => Role::Muted,
    }
}

/// `text` cut or padded to `width` columns.
fn fit(text: &str, width: usize) -> String {
    let shown = crate::layout::truncate_width(text, width);
    let pad = width.saturating_sub(crate::layout::display_width(&shown));
    format!("{shown}{}", " ".repeat(pad))
}

/// The state's message when the data has not come: loading, or why not.
fn waiting(state: &ComponentState) -> Option<Line> {
    if !state.error.is_empty() {
        return Some(vec![Span::new(format!("! {}", state.error), Role::Negative)]);
    }
    (state.data.is_none() && state.loading).then(|| vec![Span::new("Loading…", Role::Muted)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_framework_set_is_registered() {
        assert_eq!(
            names(),
            [
                "artifact-browser",
                "board",
                "calcgrid",
                "calendar",
                "chart",
                "code",
                "lanes",
                "log-tail",
                "map",
                "report-dashboard",
                "report-definition-editor",
                "report-panel",
                "report-playlist",
                "report-query-editor",
                "timeline",
                "trace-waterfall",
                "tree"
            ]
        );
        assert!(find("board").is_some());
        assert!(find("inbox").is_none());
    }
}
