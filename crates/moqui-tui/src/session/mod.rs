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

//! The interpreter's state and its key dispatch (D5). It does no I/O: a key queues [`LinkCall`]s, the loop takes them
//! with [`Session::take_requests`], runs them off the UI thread and hands each answer back to [`Session::on_reply`].
//! [`Session::run_now`] does both on this thread, for tests and the headless snapshot.
//!
//! Keys go through the layers of section 3.3, the first that takes one stops it: the confirmation, the login, the help
//! and info boxes, an open drop-down or date picker, the drawer, link numbering, the focused field's editing keys, a
//! list's rows, the keymap, and last a screen action's key (`shortcut`). The go-to chord's second key (`g` then a key)
//! comes before them all.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::{Duration, Instant};

use crate::components::ComponentState;
use crate::edit::{self, Edited, FieldEdit, FieldKeys, Limits};
use crate::forms::{self, Extra, FocusItem, FocusKind, Index, Scope};
use crate::keys::{scheme_keys, Action, Key, KeyMap, KeyPress, KeyScheme, MergeSkip};
use crate::layout::PAGE_ROWS;
use crate::link::{row_link_target, LinkCall, LinkError, MenuItem, RawBody, Reply, ScreenLink, ShellInfo};
use crate::model::{clean_text, Cell, Choice, FormList, Node, ScreenModel, Widget};
use crate::nav::{level_path, Kept, Location, Nav};
use crate::state::{Confirm, Edits, Finished, Lanes, Purpose, Request, Then};
use crate::watch::Window;

mod assist;
mod assist_auto;
mod assist_documents;
mod assist_modes;
mod assist_private;
mod dynamic;
mod lists;
mod mouse;
mod overlays;
mod rows;
mod shell;
mod shortcuts;
mod structure;
mod submit;
mod together;
mod walk;
mod watch;

use walk::RecordWalk;

pub use lists::page_count_of;
use overlays::filtered;
pub use shell::{
    terminal_url, ColumnEntry, Columns, Editor, Menu, MenuAct, MenuEntry, Palette, PaletteRow, Prompt, PromptThen,
};
pub use structure::{TreeNode, TreeState};
pub use watch::Notice;

/// Messages kept for Alt+M (section 1.2).
const HISTORY: usize = 25;

/// The messages of a reply on one line, each once, in order: a transition's message can come again with the screen it
/// redirects to, and the line repeated the summary and its details (ACC-UI-028).
pub(crate) fn distinct_join(messages: &[String]) -> String {
    let mut seen: Vec<&str> = Vec::new();
    for message in messages {
        let text = message.trim();
        if !text.is_empty() && !seen.contains(&text) {
            seen.push(text);
        }
    }
    seen.join("; ")
}
/// The counters are read again this often while nothing pushes them (section 1.6).
const COUNTS_SECONDS: u64 = 60;
/// While the link pushes, the counters are still read this often, in case a push was missed.
const PUSHED_COUNTS_SECONDS: u64 = 600;
/// Typing in a server-search drop-down or the palette waits this long before it asks.
const SEARCH_MILLIS: u64 = 300;

/// How long a success message stays on the message line (section 1.7).
/// The most text a copy carries: OSC 52 is limited by terminals, 64 KiB is safe for xterm, kitty and tmux.
const COPY_MAX: usize = 64 * 1024;
const MESSAGE_SECONDS: u64 = 3;
/// The parameter of a link that opens Assist at an agent beside the page it leads to.
const ASSIST_AGENT: &str = "assistAgent";

/// An open drop-down list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DropDown {
    pub field: String,
    /// The highlighted entry, among the filtered ones.
    pub at: usize,
    /// Typed text that narrows the list.
    pub filter: String,
}

/// The date picker of a date field (F4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picker {
    pub key: String,
    pub date: jiff::civil::Date,
}

/// The login dialog after a 401 (section 1.7). While the server has no accounts yet it is in setup, and creates the
/// first administrator before it logs in (docs/ui/TUI.md, "The login dialog").
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Login {
    pub username: String,
    pub password: String,
    pub code: String,
    /// The field: 0 username, 1 password, 2 code; in setup 0 username, 1 password, 2 password again, 3 full name,
    /// 4 email, 5 the setup secret when the setup asks for it, and last the ADMIN_ADV toggle.
    pub at: usize,
    pub error: String,
    /// The password was right and a code is wanted: the password is kept for the next try, and these factors take a
    /// sent code (Alt+S sends to the first).
    pub code_wanted: bool,
    pub sendable: Vec<crate::link::Sendable>,
    /// The server has no accounts: the dialog creates the first administrator, under these password rules.
    pub setup: Option<crate::link::AdminSetup>,
    /// The setup's other fields: the password again, the full name and the email.
    pub verify: String,
    pub full_name: String,
    pub email: String,
    pub setup_secret: String,
    /// The setup's toggle: the first administrator joins ADMIN_ADV too (`joinAdvanced`), off unless chosen.
    pub join_advanced: bool,
}

/// The label of the setup's last field, the ADMIN_ADV toggle.
pub const JOIN_ADVANCED: &str = "Also join ADMIN_ADV";
/// The setup's field labels, by field.
pub const SETUP_FIELDS: [&str; 6] = [
    "Username",
    "Password",
    "Password again",
    "Full name",
    "Email",
    JOIN_ADVANCED,
];
/// The setup's field labels when it takes the setup secret of the server's startup log (from another machine).
pub const SETUP_SECRET_FIELDS: [&str; 7] = [
    "Username",
    "Password",
    "Password again",
    "Full name",
    "Email",
    "Setup secret",
    JOIN_ADVANCED,
];
/// The login's field labels, by field.
pub const LOGIN_FIELDS: [&str; 3] = ["Username", "Password", "Code"];

impl Login {
    /// The labels of the fields the dialog has now.
    pub fn labels(&self) -> &'static [&'static str] {
        match &self.setup {
            Some(setup) if setup.secret_required => &SETUP_SECRET_FIELDS,
            Some(_) => &SETUP_FIELDS,
            None => &LOGIN_FIELDS,
        }
    }

    /// Whether field `at` is masked.
    pub fn masked(&self, at: usize) -> bool {
        at == 1 || (self.setup.is_some() && !self.is_toggle(at) && (at == 2 || at == 5))
    }

    /// Whether field `at` is the setup's ADMIN_ADV toggle, its last field.
    pub fn is_toggle(&self, at: usize) -> bool {
        self.setup.is_some() && at + 1 == self.labels().len()
    }

    /// The text of field `at` (the last field past the end); the toggle's is `yes` or `no`.
    pub fn field(&self, at: usize) -> &str {
        if self.is_toggle(at) {
            return if self.join_advanced { "yes" } else { "no" };
        }
        match (self.setup.is_some(), at) {
            (_, 0) => &self.username,
            (_, 1) => &self.password,
            (false, _) => &self.code,
            (true, 2) => &self.verify,
            (true, 3) => &self.full_name,
            (true, 4) => &self.email,
            (true, _) => &self.setup_secret,
        }
    }

    pub fn field_mut(&mut self, at: usize) -> &mut String {
        match (self.setup.is_some(), at) {
            (_, 0) => &mut self.username,
            (_, 1) => &mut self.password,
            (false, _) => &mut self.code,
            (true, 2) => &mut self.verify,
            (true, 3) => &mut self.full_name,
            (true, 4) => &mut self.email,
            (true, _) => &mut self.setup_secret,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Overlay {
    Dialog(String),
    /// The find dialog of a list: its header fields.
    Find(String),
    DropDown(DropDown),
    Picker(Picker),
    Confirm(Confirm),
    Help,
    Info,
    Login(Login),
    /// The drawer has focus, at this row.
    Drawer(usize),
    /// A list of choices: a button-menu, F10's actions, quick create, saved finds, exports.
    Menu(Menu),
    /// Ctrl+K: screens, records, actions and apps by what is typed; `g` goes to a path.
    Palette(Palette),
    /// `/`: the text to find on the screen, as it is typed.
    Search(String),
    /// Alt+M: the last messages.
    Messages,
    /// The editor of a click-to-edit value.
    Editor(Editor),
    /// The fields of row `n` of a list.
    Row(String, usize),
    /// The columns of a list, to show, hide and order.
    Columns(Columns),
    /// A line to type, as a new saved find's name.
    Prompt(Prompt),
    /// Assist settings: what the user turns off for agents (F10 › Settings in the pane).
    AssistSettings(Box<crate::assist::settings::Settings>),
}

/// Something the session does at a time rather than on a key (section 3.5): the loop asks [`Session::next_deadline`]
/// when to wake, and calls [`Session::on_time`] then.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Timer {
    /// Read the title line's counters again.
    Counts,
    /// Ask for a server-search drop-down's options, once the typing has stopped.
    Suggest(String),
    /// Ask the palette's search, once the typing has stopped.
    Palette,
    /// Read the Assist run's events again.
    Assist,
    /// An explicitly active live component.
    Component(String),
    /// Look again at a part that changed, or keep it registered.
    Watch,
    /// Ask who else has the screen's records open.
    WatchPeople,
    /// Send what was typed in a form filled in together, or join it again.
    Together,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Message {
    pub text: String,
    pub error: bool,
    until: Option<Instant>,
}

/// What a level request was for, so its answer is applied the right way.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Intent {
    /// A new screen: the edits go, and with `history` the screen left is remembered.
    Navigate { history: bool },
    /// The same screen again (paging, sort, refresh, after a save): edits that are still dirty stay.
    Reload,
    /// The same screen again, which the user did not ask for: as a reload, but one that fails is not told.
    Quiet,
}

/// The form a transition was posted from, to apply its answer.
#[derive(Clone, Debug)]
struct Submitted {
    form: String,
    keys: Vec<String>,
    submit_message: String,
    /// For a form with `background-submit`, what its fields were submitted with, by edit key: the screen stays when the
    /// answer is this screen again, or none.
    stays_with: Option<Vec<(String, String)>>,
    background_hide_id: String,
    background_reload_id: String,
    then: Option<Then>,
    /// The focus it was sent from, with the text there: a refusal selects the text to be corrected where the user is
    /// still there.
    sent_from: (String, String),
}

/// A push topic the session joined: the component that wants it, and the frames that joined it and leave it.
#[derive(Clone, Debug)]
struct Joined {
    id: String,
    join: serde_json::Value,
    leave: serde_json::Value,
}

/// What the painter, which only reads the session, tells it of an approval's box: the lines it had room for and those it
/// has. All fit until one is drawn.
#[derive(Debug, Default)]
pub struct ConfirmRoom(std::sync::Mutex<(usize, usize)>);

impl ConfirmRoom {
    #[cfg(feature = "ui")]
    pub(crate) fn set(&self, room: usize, lines: usize) {
        *self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = (room, lines);
    }

    fn get(&self) -> (usize, usize) {
        *self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Clone for ConfirmRoom {
    fn clone(&self) -> Self {
        Self(std::sync::Mutex::new(self.get()))
    }
}

#[derive(Clone, Debug)]
pub struct Session {
    nav: Nav,
    index: Index,
    edits: Edits,
    cursors: BTreeMap<String, usize>,
    /// A text field's selection and undo log, by field key.
    field_edits: BTreeMap<String, FieldEdit>,
    focus: Vec<FocusItem>,
    focus_at: usize,
    /// The focus key kept over a rebuild that had nothing to focus (a screen whose content comes in a later level),
    /// so the next rebuild comes back to it.
    focus_kept: String,
    /// The scope the focus is in, and where it was in each scope below it, for when what is above it closes.
    focus_scope: Scope,
    focus_below: Vec<(Scope, String)>,
    overlays: Vec<Overlay>,
    rows: BTreeMap<String, usize>,
    selected: BTreeMap<String, BTreeSet<String>>,
    hscroll: BTreeMap<String, usize>,
    message: Message,
    lanes: Lanes,
    intents: BTreeMap<u64, (Intent, BTreeMap<String, String>)>,
    submitted: Option<Submitted>,
    /// A save's message, shown when the screen asked for after it arrives.
    after_level: Option<String>,
    /// The screen path and the field a form's submit answered with this screen asks the cursor back to (its
    /// `focus-field`), taken when that screen arrives; another reload keeps the focus where it is.
    focus_after: Option<(String, String)>,
    /// The screen path and the dialog (`_openDialog`) the answer of a save drawn in place asks for, opened when that screen
    /// arrives.
    dialog_after: Option<(String, String)>,
    /// The screen is being drawn again in place and its containers still have the bodies from before, which are asked for again.
    bodies_before: bool,
    /// Another page, order or find of the lists comes: a list's cursor does not go with its record.
    other_rows: bool,
    /// The text field a form-single's `focus-field` put the cursor in as the screen came (not after its own submit,
    /// not in a dialog): while it is empty and untouched (no key since), the screen's keys act there, as the browser's
    /// `formFocus.placed`. Any key takes it.
    placed: Option<String>,
    /// The remote drop-downs that asked for their options as the screen came ([`Self::load_start_choices`]), with what
    /// came: asked once a screen gone to, and put back in the index on each reload, so a reload neither asks again
    /// nor loses their labels.
    start_loads: BTreeMap<String, Vec<Choice>>,
    keys: KeyMap,
    key_skips: Vec<MergeSkip>,
    /// The key scheme in use, and the one `--keys` (or an agent) asked for, which wins over the shell's.
    scheme: KeyScheme,
    scheme_override: Option<KeyScheme>,
    shell: ShellInfo,
    numbering: bool,
    /// `g` was pressed with go-to chords for the app, and the next key is the chord's (F4).
    go_wait: Option<shortcuts::GoWait>,
    /// The list the record shown was opened from, for `[` and `]` (F5).
    walk: Option<RecordWalk>,
    /// The record last posted as one the user opened (entity, id and screen path), so each is posted once.
    recent_key: String,
    /// The palette's Recent from the server (`/apps/recentRecords`), and when it was last asked: None until answered.
    recent_records: Option<Vec<shell::RecentRecord>>,
    recent_at: Option<Instant>,
    /// An answer that came while the palette was open, shown from its next opening.
    recent_pending: Option<Vec<shell::RecentRecord>>,
    /// A `[` or `]` past the walk's page, while the list's next page is asked for.
    walk_turn: Option<walk::WalkTurn>,
    /// The link pushes notifications, so the counters are read on a push rather than each minute.
    pushed: bool,
    /// The loop sends the components' frames on the push channel ([`Self::take_frames`]), so they push rather than
    /// poll; the topics joined, each with the component that wants it and its join and leave frames; and the frames
    /// the components asked to send since the loop last took them.
    frames: bool,
    joined: BTreeMap<String, Joined>,
    frames_out: Vec<serde_json::Value>,
    /// The view each list with views shows (`v`), by list id, once the user chose one.
    views: BTreeMap<String, String>,
    /// A list put aside while its board or calendar shows, by list id.
    view_lists: BTreeMap<String, Node>,
    /// The `row-selection` actions of those lists, by their ids: put aside with them.
    view_actions: BTreeMap<String, Node>,
    typed_number: String,
    drawer: Option<bool>,
    /// The mouse (Alt+P, `TUI_MOUSE`): None until chosen or read from the shell, and on then. `mouse_told` is the
    /// state the loop last wrote to the terminal.
    mouse: Option<bool>,
    mouse_told: Option<bool>,
    /// Text a drag selected, for the loop to put on the clipboard (OSC 52); and whether a copy was made before, for
    /// the fallback hint the first one gives.
    copy: Option<String>,
    copied_before: bool,
    /// What Ctrl+C or Ctrl+X took last, in a field, a list or the code editor, for Ctrl+V in a text field. The
    /// terminal's own paste (bracketed) brings the system clipboard in.
    clip: String,
    /// The screen asked for last, asked for again after a login.
    last_location: Option<Location>,
    quit: bool,
    open: Option<String>,
    redraw: bool,
    log_open: bool,
    /// The log pane is offered: always in local mode, over SSH to a user who may view the System app.
    log_offered: bool,
    /// A link with `assistAgent` opens Assist at that agent.
    assist_links: bool,
    /// The username the login dialog starts with when the shell has no user yet.
    login_name: Option<String>,
    page_rows: Option<usize>,
    mobile: bool,
    timers: BTreeMap<Timer, Instant>,
    /// The terminal's columns, for a component's wide layout.
    columns: u16,
    /// The terminal's rows, for a component that loads what fits on screen ([`ComponentState::rows`]).
    terminal_rows: u16,
    /// The lines an approval's box had room for when it was drawn last, and those it has.
    pub(crate) confirm_room: ConfirmRoom,
    /// The pages that PgDn (PgUp, less than 0) asked the open dialog to move by, which the view takes: it knows its rows.
    dialog_pages: isize,
    /// When Enter was last pressed on an approval or a worker's answer, or to open one, with no other key since: one that
    /// is held decides nothing.
    decision_enter: Option<Instant>,
    /// Dialogs that are not in a screen: a quick create's form, the tray, a document, an export as text.
    extras: Vec<Extra>,
    /// The tray's tab while the tray shows.
    tray_tab: usize,
    /// Boxes the user opened or closed.
    collapsed: BTreeMap<String, bool>,
    /// How the user left each box, by the screen's path and the box's id (`path#id`), for the session: a screen come
    /// again shows its boxes so (MR-Upgrade §5.4), as the browser keeps them.
    box_memory: BTreeMap<String, bool>,
    trees: BTreeMap<String, TreeState>,
    components: BTreeMap<String, ComponentState>,
    /// What the screen Back asked for held when it was left, by the id of Back's request: put back when that reply
    /// brings that screen, and dropped with any other answer to it (an error, a login, a superseded request) ([`Kept`]).
    back_kept: Option<(u64, Location, Kept)>,
    /// The dialog a screen was asked with (`_openDialog`) that is in none of its levels yet: a record's header, which holds
    /// it, comes after the page. It opens as that level comes, and is dropped with the next screen.
    awaited_dialog: Option<String>,
    /// The component states of that screen, taken by `load_parts` as its components load; and those of the code editors of
    /// a screen that came again, which are in a container whose body has not come yet.
    restoring: BTreeMap<String, (String, ComponentState)>,
    /// A display's text from its value url, by field id.
    shown_text: BTreeMap<String, String>,
    /// The text a text area's default gave it, by field.
    given_text: BTreeMap<String, String>,
    /// The bodies of dynamic dialogs and containers by node id, kept so a reload of the screen does not blank them.
    fragments: BTreeMap<String, Vec<Node>>,
    /// The open dialogs whose body was asked for again, by their ids: the focus stays where it is in it.
    rereading: BTreeSet<String>,
    /// The last messages, newest last.
    history: VecDeque<Message>,
    /// The text `/` looks for and `n` and `N` go on with.
    search: String,
    /// The palette search's answer: the text it was for, and its rows.
    palette_found: (String, Vec<PaletteRow>),
    /// The documents of the screen and the screens above it, for the help: title, index, and the path of the screen
    /// that sends it.
    docs: Vec<(String, String, String)>,
    /// The screen's saved finds, for the drawer.
    finds: Vec<MenuItem>,
    /// The levels of the screen's path below its app's top-level screens, from its menu data: each screen on the path
    /// (by its path) with its subscreens, nested under it in the drawer as the browser's drawer does.
    deep_menu: Vec<MenuLevel>,
    /// The screen's declared actions that open a screen (`extActions` of its menu data, screen/ext.rs), for the drawer.
    ext_actions: Vec<ExtAction>,
    counts: BTreeMap<String, i64>,
    /// The title line's chips (the `shell-indicator` providers' answer), and the topic prefixes of the pushes on which
    /// they are asked again.
    indicators: Vec<crate::link::Indicator>,
    indicator_topics: Vec<String>,
    /// Files the server sent (exports), for the loop to save.
    downloads: Vec<RawBody>,
    /// Markdown text areas showing their preview (F4).
    previews: BTreeSet<String>,
    /// The first line a text area shows, by field, kept so the cursor stays in its rows; and a preview's first row.
    area_tops: BTreeMap<String, usize>,
    preview_tops: BTreeMap<String, usize>,
    /// The Assist pane (F2).
    assist: crate::assist::Assist,
    /// What the server tells of changes to the screen (Entity Watch).
    watch: watch::Watch,
    /// The forms of the screen filled in together with others.
    together: together::Together,
    /// What was typed in rows of lists that are not shown now, by the keys of the edits.
    rows_apart: BTreeMap<String, rows::Apart>,
    /// The dates and times that came as the present time, by field: a form that starts with "now".
    present: BTreeMap<String, String>,
    /// Whether the user can see it, which the others at a record are told.
    window: Window,
}

impl Session {
    pub fn new(model: ScreenModel) -> Self {
        let mut session = Self {
            nav: Nav::new(model),
            index: Index::default(),
            edits: Edits::default(),
            cursors: BTreeMap::new(),
            field_edits: BTreeMap::new(),
            focus: Vec::new(),
            focus_at: 0,
            focus_kept: String::new(),
            focus_scope: Scope::Main,
            focus_below: Vec::new(),
            overlays: Vec::new(),
            rows: BTreeMap::new(),
            selected: BTreeMap::new(),
            hscroll: BTreeMap::new(),
            message: Message::default(),
            lanes: Lanes::default(),
            intents: BTreeMap::new(),
            submitted: None,
            after_level: None,
            keys: KeyMap::for_scheme(KeyScheme::default()),
            key_skips: Vec::new(),
            scheme: KeyScheme::default(),
            scheme_override: None,
            shell: ShellInfo::default(),
            numbering: false,
            go_wait: None,
            focus_after: None,
            dialog_after: None,
            bodies_before: false,
            other_rows: false,
            placed: None,
            start_loads: BTreeMap::new(),
            walk: None,
            walk_turn: None,
            recent_key: String::new(),
            recent_records: None,
            recent_at: None,
            recent_pending: None,
            pushed: false,
            frames: false,
            joined: BTreeMap::new(),
            frames_out: Vec::new(),
            views: BTreeMap::new(),
            view_lists: BTreeMap::new(),
            view_actions: BTreeMap::new(),
            typed_number: String::new(),
            drawer: None,
            mouse: None,
            mouse_told: None,
            copy: None,
            copied_before: false,
            clip: String::new(),
            last_location: None,
            quit: false,
            open: None,
            redraw: false,
            log_open: false,
            log_offered: true,
            assist_links: true,
            login_name: None,
            page_rows: None,
            mobile: false,
            timers: BTreeMap::new(),
            columns: 0,
            terminal_rows: 0,
            confirm_room: ConfirmRoom::default(),
            dialog_pages: 0,
            decision_enter: None,
            extras: Vec::new(),
            tray_tab: 0,
            collapsed: BTreeMap::new(),
            box_memory: BTreeMap::new(),
            trees: BTreeMap::new(),
            components: BTreeMap::new(),
            back_kept: None,
            awaited_dialog: None,
            restoring: BTreeMap::new(),
            shown_text: BTreeMap::new(),
            given_text: BTreeMap::new(),
            fragments: BTreeMap::new(),
            rereading: BTreeSet::new(),
            history: VecDeque::new(),
            search: String::new(),
            palette_found: (String::new(), Vec::new()),
            docs: Vec::new(),
            finds: Vec::new(),
            deep_menu: Vec::new(),
            ext_actions: Vec::new(),
            counts: BTreeMap::new(),
            indicators: Vec::new(),
            indicator_topics: Vec::new(),
            downloads: Vec::new(),
            previews: BTreeSet::new(),
            area_tops: BTreeMap::new(),
            preview_tops: BTreeMap::new(),
            assist: crate::assist::Assist::default(),
            watch: watch::Watch::default(),
            together: together::Together::default(),
            rows_apart: BTreeMap::new(),
            present: BTreeMap::new(),
            window: Window::default(),
        };
        session.reindex(false);
        session.show_model_messages();
        session
    }

    /// A session that starts by asking for the shell data and the screen at `path`.
    pub fn start(path: &str) -> Self {
        let mut session = Self::new(ScreenModel {
            v: crate::model::MODEL_VERSION,
            ..ScreenModel::default()
        });
        session.request_shell(path);
        session.navigate(path, false);
        session
    }

    // ---- the loop's side ----

    /// The calls to run now.
    pub fn take_requests(&mut self) -> Vec<Request> {
        let mut requests = self.lanes.take();
        self.watch_requests(&mut requests);
        requests
    }

    /// The answer to request `id`.
    pub fn on_reply(&mut self, id: u64, mut reply: Reply) {
        let landed = self.watch_landed(id, &mut reply);
        // what Back's screen held goes with any answer to Back's request, and is put back only by a screen it brings
        let back = match &self.back_kept {
            Some((back_id, ..)) if *back_id == id => self.back_kept.take().map(|(_, location, kept)| (location, kept)),
            _ => None,
        };
        let purpose = match self.lanes.finish(id) {
            Finished::Apply(purpose) => purpose,
            Finished::Superseded | Finished::Unknown => {
                self.intents.remove(&id);
                return;
            }
        };
        // asked by nobody: no dialog and no message says that one failed
        match (&purpose, reply) {
            (Purpose::Watch, Reply::Looked(result)) => return self.watch_looked(landed, result),
            (Purpose::Watch, Reply::Fragment(result)) => return self.watch_followed(landed, result),
            (Purpose::WatchPeople, Reply::Json(result)) => return self.watch_people_reply(result),
            (Purpose::WatchName, Reply::Json(result)) => return self.watch_name_reply(result),
            (Purpose::Watch | Purpose::WatchPeople | Purpose::WatchName, _) => return,
            (_, other) => reply = other,
        }
        if let Some(LinkError::Auth(_)) = reply.error() {
            self.intents.remove(&id);
            if !matches!(purpose, Purpose::Login | Purpose::AdminSetup) {
                self.ask_login();
            }
            return;
        }
        match (purpose, reply) {
            (Purpose::Level, Reply::Level(result)) => self.level_reply(id, result, back),
            (Purpose::Level, Reply::Raw(result)) => {
                self.intents.remove(&id);
                self.follow_editors();
                match result {
                    Ok(body) => self.downloads.push(body),
                    Err(err) => self.set_message(format!("The download failed: {err}"), true),
                }
            }
            (Purpose::Parent(_), Reply::Level(result)) => {
                let parameters = self.intents.remove(&id).map(|(_, params)| params).unwrap_or_default();
                // A parent that does not load leaves the leaf as it is: the header is extra.
                if let Ok(model) = result {
                    self.nav.set_parent(model, parameters);
                    self.put_fragments();
                    self.reindex(true);
                    self.note_recent_record();
                    // not over what the user opened meanwhile
                    if self.overlays.is_empty() {
                        if let Some(id) = self
                            .awaited_dialog
                            .take_if(|id| self.index.dialogs.contains_key(id.as_str()))
                        {
                            self.open_dialog(&id);
                        }
                    }
                }
            }
            (Purpose::Transition, Reply::Transition(result)) => self.transition_reply(result),
            // A form whose transition sent a file: the loop saves it, and the screen and its edits stay.
            (Purpose::Transition, Reply::Raw(result)) => {
                self.submitted = None;
                match result {
                    Ok(body) => self.downloads.push(body),
                    Err(err) => self.set_message(format!("The download failed: {err}"), true),
                }
            }
            (Purpose::Options(field), Reply::Options(result)) => match result {
                Ok(choices) => self.apply_choices(&field, choices),
                Err(err) => self.set_message(format!("Could not load the choices: {err}"), true),
            },
            (Purpose::Shell, Reply::Shell(result)) => match result {
                Ok(shell) => self.apply_shell(shell),
                // The screens work without the drawer.
                Err(err) => self.set_message(format!("Could not load the menu: {err}"), true),
            },
            (Purpose::Login, Reply::Login(result)) => self.login_reply(result),
            (Purpose::Login, Reply::SendCode(result)) => self.code_sent(result),
            (Purpose::Login, Reply::CreateInitialAdmin(result)) => self.admin_created(result),
            (Purpose::AdminSetup, Reply::InitialAdmin(result)) => self.admin_setup_reply(result),
            (Purpose::Fragment(id), Reply::Fragment(result)) => self.fragment_reply(&id, result),
            (Purpose::ValueUrl(field), Reply::Json(result)) => self.value_reply(&field, result),
            (Purpose::Palette, Reply::Json(result)) => self.palette_reply(result),
            (Purpose::Counts, Reply::Json(result)) => self.counts_reply(result),
            (Purpose::Indicators, Reply::Json(result)) => self.indicators_reply(result),
            (Purpose::RecentRecords, Reply::Json(result)) => self.recent_records_reply(result),
            (Purpose::WalkPage, Reply::Level(result)) => self.walk_page_reply(result),
            (Purpose::Tree(key), Reply::Json(result)) => self.tree_reply(&key, result),
            (Purpose::Component(id), Reply::Json(result)) => self.component_reply(&id, result),
            (Purpose::Menu, Reply::Json(result)) => self.menu_reply(result),
            (Purpose::Help, Reply::Json(result)) => self.doc_reply(result),
            (Purpose::Export, Reply::Raw(result)) => self.export_reply(result),
            (Purpose::ReportExport, Reply::Json(result)) => self.report_export_reply(result),
            (Purpose::Assist(lane), Reply::Json(result)) => self.assist_reply(&lane, result),
            (Purpose::Preference, Reply::Json(Err(err))) => {
                self.set_message(format!("Could not keep the choice: {err}"), true);
            }
            _ => {}
        }
        if let Some(landed) = landed {
            self.watch_shown(landed);
        }
    }

    /// Run every queued call on this thread until none is left.
    pub fn run_now(&mut self, link: &dyn ScreenLink) {
        for _ in 0..64 {
            let requests = self.take_requests();
            if requests.is_empty() {
                return;
            }
            for request in requests {
                let reply = link.answer(&request);
                self.on_reply(request.id, reply);
            }
        }
    }

    /// One key, then the calls it queued, on this thread. Returns true when the session should end.
    pub fn press(&mut self, press: &KeyPress, link: &dyn ScreenLink) -> bool {
        let quit = self.on_key(press);
        self.run_now(link);
        quit
    }

    /// The terminal size changed. The page size of a list follows the rows (10 to 100), and below 80 columns the
    /// mobile column set is asked for (section 1.3). A change reloads the screen.
    pub fn resize(&mut self, columns: u16, rows: u16) {
        self.columns = columns;
        self.terminal_rows = rows;
        // the lines of an open approval are cut anew
        if let Some(Overlay::Confirm(confirm)) = self.overlays.last_mut() {
            (confirm.from, confirm.seen) = (0, 0);
        }
        for state in self.components.values_mut() {
            state.rows = rows;
        }
        let page_rows = usize::from(rows).saturating_sub(14).clamp(PAGE_ROWS, 100);
        let mobile = columns < 80;
        let changed = self.page_rows != Some(page_rows) || self.mobile != mobile;
        let first = self.page_rows.is_none();
        self.page_rows = Some(page_rows);
        self.mobile = mobile;
        if changed && !first && self.has_paged_list() {
            self.reload();
        }
    }

    // ---- what the view reads ----

    pub fn nav(&self) -> &Nav {
        &self.nav
    }

    /// The leaf level.
    pub fn model(&self) -> &ScreenModel {
        self.nav.leaf()
    }

    pub fn index(&self) -> &Index {
        &self.index
    }

    pub fn path(&self) -> &str {
        &self.model().screen.path
    }

    pub fn paths(&self) -> Vec<&str> {
        self.nav.paths()
    }

    pub fn parameters(&self) -> &BTreeMap<String, String> {
        self.nav.leaf_parameters()
    }

    pub fn order_by(&self) -> &str {
        self.parameters().get("orderByField").map(String::as_str).unwrap_or("")
    }

    pub fn focus(&self) -> Option<&FocusItem> {
        self.focus.get(self.focus_at)
    }

    /// The focused item's key: a node id, or `field#part`.
    pub fn focus_id(&self) -> &str {
        self.focus().map(|item| item.key.as_str()).unwrap_or("")
    }

    pub fn focus_kind(&self) -> Option<FocusKind> {
        self.focus().map(|item| item.kind)
    }

    pub fn focus_order(&self) -> &[FocusItem] {
        &self.focus
    }

    /// Move the focus to the item with this key, in the current scope. False when it is not there.
    pub fn focus_key(&mut self, key: &str) -> bool {
        match self.focus.iter().position(|item| item.key == key) {
            Some(at) => {
                if at != self.focus_at {
                    self.placed = None;
                }
                self.focus_at = at;
                true
            }
            None => false,
        }
    }

    /// The screen's place, `Gallery ▸ Detail`, each level by its menu title (`Bills of Materials ▸ Find BOM`, not
    /// `BillsOfMaterials ▸ FindBom`): the title line's breadcrumb before it is cut to the width. A server that sends no
    /// titles gives the names, with the leaf's title in place of its name. A level named as the one after it (a
    /// screen whose default subscreen is its own list, `Suppliers ▸ Suppliers`) is one crumb, as in the browser.
    pub fn crumbs(&self) -> Vec<String> {
        let mut crumbs = self.level_names();
        crumbs.dedup();
        crumbs
    }

    fn level_names(&self) -> Vec<String> {
        let screen = &self.model().screen;
        if !screen.path_titles.is_empty() && screen.path_titles.len() == screen.path_list.len() {
            return screen.path_titles.iter().skip(1).cloned().collect();
        }
        let mut names: Vec<String> = screen.path_list.iter().skip(1).cloned().collect();
        if names.is_empty() {
            names = self
                .path()
                .split('/')
                .filter(|name| !name.is_empty())
                .map(str::to_string)
                .collect();
        }
        let title = &self.model().screen.title;
        if !title.is_empty() {
            names.pop();
            names.push(title.clone());
        }
        names
    }

    pub fn focused_is_text(&self) -> bool {
        self.focus_kind() == Some(FocusKind::Text)
    }

    pub fn buffer(&self, key: &str) -> &str {
        self.edits.get(key)
    }

    /// A text field's selection (Shift with the arrows, Ctrl+A): its start and end, for drawing.
    pub fn selection(&self, key: &str) -> Option<(usize, usize)> {
        self.field_edits.get(key)?.selection(self.cursor(key))
    }

    pub fn cursor(&self, key: &str) -> usize {
        self.cursors
            .get(key)
            .copied()
            .unwrap_or_else(|| self.buffer(key).chars().count())
    }

    /// Set a field's value as if typed.
    pub fn set_buffer(&mut self, key: &str, value: String) {
        let count = value.chars().count();
        self.edits.set(key, value);
        self.cursors.insert(key.to_string(), count);
        if let Some(state) = self.field_edits.get_mut(key) {
            state.anchor = None;
        }
        self.after_edit(key);
    }

    pub fn is_dirty(&self, key: &str) -> bool {
        self.edits.is_dirty(key)
    }

    /// The value the screen came with for a key, before any edit.
    pub fn original(&self, key: &str) -> &str {
        self.edits.original(key)
    }

    /// A form has an edit that is not saved: its primary button is drawn strong.
    pub fn form_dirty(&self, form_id: &str) -> bool {
        self.index.forms.get(form_id).is_some_and(|form| {
            form.fields.iter().any(|id| {
                self.index
                    .fields
                    .get(id)
                    .is_some_and(|field| forms::field_keys(field).iter().any(|key| self.edits.is_dirty(key)))
            })
        })
    }

    pub fn any_dirty(&self) -> bool {
        self.edits.any_dirty()
    }

    pub fn mark(&self, key: &str) -> Option<&str> {
        self.edits.mark(key)
    }

    pub fn marks(&self) -> &BTreeMap<String, String> {
        self.edits.marks()
    }

    /// The message line, empty once a success message has had its 3 seconds.
    pub fn message(&self) -> &str {
        if self.message_expired() {
            ""
        } else {
            &self.message.text
        }
    }

    pub fn message_is_error(&self) -> bool {
        self.message.error && !self.message.text.is_empty()
    }

    fn message_expired(&self) -> bool {
        self.message.until.is_some_and(|until| Instant::now() >= until)
    }

    /// When the loop has something timed to do: the success message's expiry, the counters' next read, a field's
    /// suggestions.
    pub fn next_deadline(&self) -> Option<Instant> {
        let message = self.message.until.filter(|_| !self.message_expired());
        message.into_iter().chain(self.timers.values().copied()).min()
    }

    /// The time is `now`: run the timers that are due. Returns true when the screen changed.
    pub fn on_time(&mut self, now: Instant) -> bool {
        let mut changed = false;
        if self.go_wait_over(now) {
            self.drop_go_wait();
            changed = true;
        }
        if self.message.until.is_some_and(|until| now >= until) && !self.message.text.is_empty() {
            self.clear_message();
            changed = true;
        }
        let due: Vec<Timer> = self
            .timers
            .iter()
            .filter(|(_, at)| **at <= now)
            .map(|(timer, _)| timer.clone())
            .collect();
        for timer in due {
            self.timers.remove(&timer);
            self.fire(timer, now);
            changed = true;
        }
        changed
    }

    /// Fire the waits for typing to stop (a server search's options, the palette's search, a code editor's check) now
    /// rather than when they are due: the agent mode answers once the screen has settled. The counters and the
    /// components' polls are left to their time. Returns true when one fired.
    pub fn fire_waits(&mut self) -> bool {
        let waits: Vec<Timer> = self
            .timers
            .keys()
            .filter(|timer| match timer {
                Timer::Counts | Timer::Assist | Timer::Watch | Timer::WatchPeople => false,
                Timer::Component(id) => self.component_tick_is_wait(id),
                _ => true,
            })
            .cloned()
            .collect();
        for timer in &waits {
            self.timers.remove(timer);
            self.fire(timer.clone(), Instant::now());
        }
        !waits.is_empty()
    }

    fn fire(&mut self, timer: Timer, now: Instant) {
        match timer {
            Timer::Counts => self.read_counts(),
            Timer::Suggest(field) => self.request_suggestions(&field),
            Timer::Palette => self.request_palette(),
            Timer::Assist => self.assist_poll(false),
            Timer::Watch => self.watch_turn(now),
            Timer::Together => self.together_step(now),
            Timer::WatchPeople => self.watch_people_turn(),
            Timer::Component(id) => {
                if self.component_poll_enabled(&id) {
                    self.component_tick(&id);
                }
            }
        }
    }

    /// Run `timer` at `at`, in place of an earlier setting of it.
    fn set_timer(&mut self, timer: Timer, at: Instant) {
        self.timers.insert(timer, at);
    }

    pub fn timer(&self, timer: &Timer) -> Option<Instant> {
        self.timers.get(timer).copied()
    }

    pub fn is_busy(&self) -> bool {
        self.lanes.any_busy() || self.together_is_waiting()
    }

    /// Requests in flight and waiting.
    pub fn request_counts(&self) -> (usize, usize) {
        self.lanes.counts()
    }

    pub fn overlays(&self) -> &[Overlay] {
        &self.overlays
    }

    /// Whether something that is not of the screen at [`Self::path`] is open over it: the palette, whose rows are of
    /// all the user's apps, the messages of the screens before, the tray, or a form of the Create menu.
    pub fn shows_other_screens(&self) -> bool {
        self.overlays.iter().any(|overlay| match overlay {
            Overlay::Palette(_) | Overlay::Messages => true,
            Overlay::Dialog(id) => id == shell::TRAY || id == shell::QUICK,
            _ => false,
        })
    }

    pub fn top_overlay(&self) -> Option<&Overlay> {
        self.overlays.last()
    }

    /// Write field `at` of the login dialog on top ([`Login::labels`]) and move to it, as typing there does; false with
    /// no login dialog on top.
    pub fn set_login_field(&mut self, at: usize, value: &str) -> bool {
        let Some(Overlay::Login(login)) = self.overlays.last_mut() else {
            return false;
        };
        let at = at.min(login.labels().len() - 1);
        if login.is_toggle(at) {
            login.join_advanced = matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "yes" | "y" | "true" | "on" | "x" | "1"
            );
        } else {
            *login.field_mut(at) = value.to_string();
        }
        login.at = at;
        true
    }

    pub fn dialogs_open(&self) -> Vec<&str> {
        self.overlays
            .iter()
            .filter_map(|overlay| match overlay {
                Overlay::Dialog(id) => Some(id.as_str()),
                _ => None,
            })
            .collect()
    }

    pub fn find_open(&self) -> Option<&str> {
        self.overlays.iter().rev().find_map(|overlay| match overlay {
            Overlay::Find(id) => Some(id.as_str()),
            _ => None,
        })
    }

    pub fn dropdown(&self) -> Option<&DropDown> {
        match self.top_overlay() {
            Some(Overlay::DropDown(drop)) => Some(drop),
            _ => None,
        }
    }

    pub fn confirm(&self) -> Option<&Confirm> {
        self.overlays.iter().rev().find_map(|overlay| match overlay {
            Overlay::Confirm(confirm) => Some(confirm),
            _ => None,
        })
    }

    pub fn confirm_choice(&self) -> Option<&str> {
        self.confirm().map(Confirm::choice)
    }

    /// The open drop-down searches the server and has fewer characters typed than it needs to ask: an empty list there
    /// is waiting for text, not without matches.
    pub fn dropdown_waits_for_text(&self) -> bool {
        self.dropdown().is_some_and(|drop| {
            self.is_search(&drop.field) && drop.filter.chars().count() < self.search_min_length(&drop.field)
        })
    }

    /// The choices of the open drop-down, narrowed by what was typed.
    pub fn dropdown_choices(&self) -> Vec<Choice> {
        let Some(drop) = self.dropdown() else {
            return Vec::new();
        };
        self.drop_choices(&drop.field, &drop.filter)
    }

    /// A drop-down's choices for what is typed: narrowed here, or as the server's search answered.
    fn drop_choices(&self, field: &str, filter: &str) -> Vec<Choice> {
        if self.is_search(field) {
            self.index.choices(field).to_vec()
        } else {
            filtered(self.index.choices(field), filter)
        }
    }

    pub fn row_at(&self, list_id: &str) -> usize {
        self.rows.get(list_id).copied().unwrap_or(0)
    }

    pub fn selected(&self, list_id: &str) -> Option<&BTreeSet<String>> {
        self.selected.get(list_id)
    }

    pub fn hscroll(&self, list_id: &str) -> usize {
        self.hscroll.get(list_id).copied().unwrap_or(0)
    }

    pub fn list(&self, list_id: &str) -> Option<&FormList> {
        self.index.lists.get(list_id)
    }

    pub fn page_index(&self, list_id: &str) -> usize {
        self.list(list_id)
            .map_or(0, |list| usize::try_from(list.paging.index).unwrap_or(0))
    }

    pub fn page_count(&self, list_id: &str) -> usize {
        self.list(list_id).map_or(1, page_count_of)
    }

    pub fn shell(&self) -> &ShellInfo {
        &self.shell
    }

    pub fn menu(&self) -> &[MenuItem] {
        &self.shell.menu
    }

    pub fn set_menu(&mut self, menu: Vec<MenuItem>) {
        self.shell.menu = menu;
    }

    pub fn keys(&self) -> &KeyMap {
        &self.keys
    }

    /// The key scheme in use.
    pub fn key_scheme(&self) -> KeyScheme {
        self.scheme
    }

    /// Use `scheme` whatever the user's `TUI_KEYS` says (`--keys`, an agent's Classic); None goes back to the
    /// user's. Nothing is saved.
    pub fn set_key_scheme_override(&mut self, scheme: Option<KeyScheme>) {
        self.scheme_override = scheme;
        self.rebuild_keys();
    }

    /// Modern's `j` and `k` are Down and Up in a list's or a tree's rows, as in vi; past the ends the keymap moves the
    /// focus on, as for the arrows.
    pub(super) fn vi_rows(&self, press: &KeyPress) -> KeyPress {
        match press.key {
            Key::Char('j') if press.is_plain() && self.scheme == KeyScheme::Modern => KeyPress::plain(Key::Down),
            Key::Char('k') if press.is_plain() && self.scheme == KeyScheme::Modern => KeyPress::plain(Key::Up),
            _ => press.clone(),
        }
    }

    /// The keymap of the scheme in effect, `--keys`'s, else the user's, else Modern, with the theme's rows over it.
    fn rebuild_keys(&mut self) {
        self.scheme = self.scheme_override.or(self.shell.key_scheme).unwrap_or_default();
        let overrides: Vec<(&str, &str)> = self.shell.keys.iter().map(|(a, c)| (a.as_str(), c.as_str())).collect();
        let (keys, skips) = scheme_keys(self.scheme, &overrides);
        self.keys = keys;
        self.key_skips = skips;
    }

    /// The palette's Keys row: use `scheme` from now on, and keep it as the user's `TUI_KEYS`.
    pub(super) fn choose_key_scheme(&mut self, scheme: KeyScheme) {
        self.shell.key_scheme = Some(scheme);
        self.scheme_override = None;
        self.rebuild_keys();
        self.keep_preference("TUI_KEYS", scheme.name());
        let palette = self
            .keys
            .chords(Action::Palette)
            .first()
            .map_or_else(|| "Ctrl+K".to_string(), |press| press.label());
        self.set_message(
            format!("Keys: {}. {palette}, then Keys, to change.", scheme.title()),
            false,
        );
    }

    /// Theme key rows that were not applied, for the log.
    pub fn key_skips(&self) -> &[MergeSkip] {
        &self.key_skips
    }

    pub fn numbering(&self) -> bool {
        self.numbering
    }

    /// The number `#` shows before a link, from 1.
    pub fn link_number(&self, link_id: &str) -> Option<usize> {
        self.numbering
            .then(|| {
                self.index
                    .link_order
                    .iter()
                    .position(|id| id == link_id)
                    .map(|at| at + 1)
            })
            .flatten()
    }

    pub fn typed_number(&self) -> &str {
        &self.typed_number
    }

    /// Whether the user asked for the drawer shown (F9); None follows the width.
    pub fn drawer_choice(&self) -> Option<bool> {
        self.drawer
    }

    pub fn drawer_focus(&self) -> Option<usize> {
        self.overlays.iter().find_map(|overlay| match overlay {
            Overlay::Drawer(at) => Some(*at),
            _ => None,
        })
    }

    /// A url the user asked to open in the browser (`o`), once.
    pub fn take_open(&mut self) -> Option<String> {
        self.open.take()
    }

    /// Ctrl+L asked for a full redraw, once.
    pub fn take_redraw(&mut self) -> bool {
        std::mem::take(&mut self.redraw)
    }

    /// Alt+L showed the log pane.
    /// Whether Alt+L opens the log pane here; a session loop without a log says no.
    pub fn set_log_offered(&mut self, offered: bool) {
        self.log_offered = offered;
        self.log_open &= offered;
    }

    /// Whether a link with [`ASSIST_AGENT`] opens Assist here: not for a session an agent works, which would find
    /// another agent's pane over its screen.
    pub fn set_assist_links(&mut self, on: bool) {
        self.assist_links = on;
    }

    /// The username the login dialog starts with while no one is logged in.
    pub fn set_login_name(&mut self, name: Option<String>) {
        self.login_name = name.filter(|name| !name.is_empty());
    }

    pub fn log_open(&self) -> bool {
        self.log_open
    }

    pub fn quitting(&self) -> bool {
        self.quit
    }

    /// The focused field's widget.
    pub fn field_widget(&self, id: &str) -> Option<&Widget> {
        let node = id.split('#').next().unwrap_or(id);
        self.index.fields.get(node).map(|field| &field.widget)
    }

    /// Whether a choice field holds several values: a check group (more than one option) or a multiple drop-down. Its picker
    /// toggles with Space and closes with Enter, and its buffer is the values separated by commas.
    pub fn is_multi_choice(&self, id: &str) -> bool {
        match self.field_widget(id) {
            Some(Widget::Check { options, .. }) => options.len() > 1,
            Some(Widget::DropDown { multiple, .. }) => *multiple,
            _ => false,
        }
    }

    /// A text area of one line that grows (`rows="1" autogrow="true"`) in the row editor: a text line that shows all of
    /// its words, so Enter saves the row as in one, and as in the browser; Shift+Enter breaks the line, where the
    /// terminal tells it from Enter.
    pub fn row_line(&self, id: &str) -> bool {
        self.row_editing().is_some()
            && matches!(
                self.field_widget(id),
                Some(Widget::TextArea {
                    rows: 1,
                    autogrow: true,
                    read_only: false,
                    ..
                })
            )
    }

    /// Whether Enter breaks a line where the focus is: in a text area, but for one of [`Session::row_line`].
    pub fn enter_breaks_line(&self) -> bool {
        let id = self.focus_id();
        matches!(self.field_widget(id), Some(Widget::TextArea { .. })) && !self.row_line(id)
    }

    /// An `editor-type="md"` text area: its source is drawn styled, and Alt+B, Alt+I and Alt+K wrap the word at the cursor.
    pub fn markdown_field(&self, id: &str) -> bool {
        matches!(self.field_widget(id), Some(Widget::TextArea { editor_type, .. }) if editor_type == "md")
    }

    /// Whether the client takes the mouse: on unless the user turned it off (Alt+P, `TUI_MOUSE`).
    pub fn mouse_on(&self) -> bool {
        self.mouse.unwrap_or(true)
    }

    /// The mouse mode to write to the terminal, once each time it changes: the loops turn the reports on or off.
    pub fn take_mouse_mode(&mut self) -> Option<bool> {
        let on = self.mouse_on();
        (self.mouse_told != Some(on)).then(|| {
            self.mouse_told = Some(on);
            on
        })
    }

    /// The text a drag selected, for the loop to put on the clipboard.
    pub fn take_copy(&mut self) -> Option<String> {
        self.copy.take()
    }

    /// Put `text` on the clipboard through the loop, and say so: the count, a cut when it was longer than OSC 52
    /// carries, and the first time, how to fall back where the terminal does not take OSC 52.
    pub fn copy_text(&mut self, text: String) {
        // The clipboard gets no control character: an `ESC [ 201 ~` in copied text would end a shell's bracketed paste
        // early when the user pastes it (SEC-CLI-94). The painter already drops them from the cells a selection reads;
        // this also covers a field's value and a component's copy. Tab and newline stay.
        let text = clean_text(&text);
        if text.is_empty() {
            return;
        }
        let total = text.chars().count();
        let mut kept = text;
        if kept.len() > COPY_MAX {
            let mut end = COPY_MAX;
            while !kept.is_char_boundary(end) {
                end -= 1;
            }
            kept.truncate(end);
        }
        let shown = kept.chars().count();
        let mut message = if shown < total {
            format!("Copied {shown} of {total} characters (the clipboard takes 64 KiB).")
        } else if total == 1 {
            "Copied 1 character.".to_string()
        } else {
            format!("Copied {total} characters.")
        };
        if !self.copied_before {
            message.push_str(
                " No clipboard? Shift+drag (Option+drag on macOS) selects in the terminal; Alt+P turns the mouse off.",
            );
            self.copied_before = true;
        }
        self.clip.clone_from(&kept);
        self.copy = Some(kept);
        self.set_message(message, false);
    }

    /// Ctrl+C outside a text field: the focused field's value, the current row's cells (tab between them), a link's
    /// text. It never quits; with nothing to copy it says what does.
    fn copy_focused(&mut self) {
        let text = self.focus().cloned().map_or_else(String::new, |item| match item.kind {
            FocusKind::List => {
                let at = self.row_at(&item.key);
                self.list_page(&item.key)
                    .get(at)
                    .map(|row| row.cells.iter().map(Cell::plain).collect::<Vec<_>>().join("\t"))
                    .unwrap_or_default()
            }
            FocusKind::Link => self
                .index
                .links
                .get(&item.key)
                .map(|link| {
                    if link.text.is_empty() {
                        link.url.clone()
                    } else {
                        link.text.clone()
                    }
                })
                .unwrap_or_default(),
            FocusKind::Text | FocusKind::Check | FocusKind::Radio | FocusKind::DropDown => {
                self.buffer(&item.key).to_string()
            }
            _ => String::new(),
        });
        if text.trim().is_empty() {
            let quit = self
                .keys
                .chords(Action::Quit)
                .first()
                .map_or_else(|| "Ctrl+Q".to_string(), |press| press.label());
            self.set_message(format!("Nothing to copy here. {quit} quits."), false);
        } else {
            self.copy_text(text);
        }
    }

    /// A Markdown text area shows its preview rather than its source.
    pub fn previewing(&self, field: &str) -> bool {
        self.previews.contains(field)
    }

    /// The first line of a text area's source on screen: where it was last, moved so the cursor's row shows. The
    /// drawing clamps it to the text.
    pub fn area_top(&self, field: &str) -> usize {
        let top = self.area_tops.get(field).copied().unwrap_or(0);
        let Some(widget @ Widget::TextArea { .. }) = self.field_widget(field) else {
            return top;
        };
        let shown = crate::layout::text_area_rows(widget);
        let (row, _) = edit::row_col(self.buffer(field), self.cursor(field));
        if row < top {
            row
        } else if row >= top + shown {
            row + 1 - shown
        } else {
            top
        }
    }

    /// The first row of a Markdown preview on screen.
    pub fn preview_top(&self, field: &str) -> usize {
        self.preview_tops.get(field).copied().unwrap_or(0)
    }

    /// Scroll a text area by `rows` (up when negative): its preview when it shows one, else its source, the cursor kept
    /// in view. The wheel and PgUp/PgDn.
    pub fn scroll_area(&mut self, field: &str, rows: isize) {
        let shown = self.field_widget(field).map_or(1, crate::layout::text_area_rows);
        if self.previewing(field) {
            let top = self.preview_top(field).saturating_add_signed(rows);
            self.preview_tops.insert(field.to_string(), top);
            return;
        }
        let top = self.area_top(field).saturating_add_signed(rows);
        let lines = self.buffer(field).split('\n').count();
        let top = top.min(lines.saturating_sub(shown));
        self.area_tops.insert(field.to_string(), top);
        // The cursor moves into the rows shown, as a terminal pager moves its point.
        let text = self.buffer(field).to_string();
        let (row, col) = edit::row_col(&text, self.cursor(field));
        let row = row.clamp(top, top + shown - 1);
        self.cursors.insert(field.to_string(), edit::offset_of(&text, row, col));
    }

    /// Keep where a text area shows from, after its cursor moved, so it scrolls only as far as the cursor needs.
    fn follow_area_cursor(&mut self, field: &str) {
        if matches!(self.field_widget(field), Some(Widget::TextArea { .. })) {
            let top = self.area_top(field);
            self.area_tops.insert(field.to_string(), top);
        }
    }

    /// Whether a field shows now, by its `visible-when`.
    pub fn visible(&self, field_id: &str) -> bool {
        self.index.visible(field_id, &|key| self.edits.get(key).to_string())
    }

    /// The rows of a list's page, as the model has them.
    pub fn list_page(&self, list_id: &str) -> Vec<crate::model::ListRow> {
        self.list(list_id).map(|list| list.rows.clone()).unwrap_or_default()
    }

    // ---- keys ----

    /// The field a focus-field placed no longer takes the screen's keys: a click, a paste, typed text or a move of the
    /// focus, as the browser's mousedown, input and blur.
    pub fn forget_placed(&mut self) {
        self.placed = None;
        self.watch_used();
    }

    /// One key. Returns true when the session should end.
    pub fn on_key(&mut self, press: &KeyPress) -> bool {
        self.watch_used();
        if self.message_expired() {
            self.clear_message();
        }
        // Kiosk mode hides the rest of the screen, so its keys (Esc to leave) reach the kiosk component.
        if let Some(id) = self.kiosk_component() {
            if self.focus_id() != id {
                self.focus_key(&id);
            }
        }
        // A screen key in the untouched, empty field a focus-field put the cursor in (round 2 terminal fixes); any key
        // takes the mark.
        let placed = self.placed.take().filter(|key| {
            key == self.focus_id()
                && self.buffer(key).is_empty()
                && self.focus().is_some_and(|item| item.kind == FocusKind::Text)
        });
        if placed.is_some() && self.overlays.is_empty() && self.placed_shortcut(press) {
            return self.quit;
        }
        // Caps Lock (round 2): a terminal sends the capital for Caps Lock with a letter as it does for Shift with it, and says
        // nothing of which, so a capital letter typed alone that nothing takes (no layer, no key of the scheme, no screen key)
        // acts as its letter for the layers and the scheme's keys (a list's j, a g chord), as the browser's Caps Lock does;
        // never as a screen action's key, since it may be Shift (Shift+d is no `d` Delete). A capital that something takes (a
        // screen's `B`, the scheme's `N`) keeps it, and a text field types the capital.
        if !self.dispatch_key(press, true) {
            if let Some(letter) = press.capital_alone() {
                self.dispatch_key(&letter, false);
            }
        }
        self.quit
    }

    /// A key through the layers, then the keymap, then (with `screen_keys`) the screen's keys: whether one took it. The
    /// Caps Lock fallback has no screen keys: Shift with a letter is that, and must never press the small letter's action
    /// (Shift+d a `d` Delete).
    fn dispatch_key(&mut self, press: &KeyPress, screen_keys: bool) -> bool {
        let handled = self.go_key(press)
            || self.overlay_key(press)
            || self.assist_key(press)
            || self.number_key(press)
            || self.field_key(press)
            || self.list_key(press)
            || self.tree_key(press)
            || self.component_key(press);
        if handled {
            return true;
        }
        match self.keys.action(press) {
            Some(Action::GoTo) => {
                self.start_go(press);
                true
            }
            Some(action) => {
                self.act(action);
                true
            }
            // a screen action's key, which no layer and no key of the scheme took
            None => screen_keys && self.shortcut_key(press),
        }
    }

    /// Pasted text, as one event: into the focused text field through its limits. A newline in a one-line field is a
    /// space, so a paste never submits a form.
    pub fn paste(&mut self, text: &str) {
        if self.assist_paste(text) {
            return;
        }
        self.forget_placed();
        if self.component_paste(text) {
            return;
        }
        let Some(item) = self.focus().cloned().filter(|item| item.kind == FocusKind::Text) else {
            return;
        };
        let limits = self.limits(&item.key);
        let old = self.buffer(&item.key).to_string();
        let mut value = old.clone();
        let mut cursor = self.cursor(&item.key);
        let mut state = self.field_edits.remove(&item.key).unwrap_or_default();
        let before = (cursor, state.anchor);
        // A paste takes the place of the selection, and is one step to undo.
        if let Some((start, end)) = state.selection(cursor) {
            value = format!(
                "{}{}",
                edit::slice(&old, 0, start),
                edit::slice(&old, end, edit::chars_in(&old))
            );
            cursor = start;
        }
        state.anchor = None;
        edit::put_text(&mut value, &mut cursor, text, &limits);
        if let Some(op) = edit::diff_op(&old, &value, before.0, before.1, cursor, false) {
            state.history.record(op);
        }
        self.field_edits.insert(item.key.clone(), state);
        self.edits.set(&item.key, value);
        self.cursors.insert(item.key.clone(), cursor);
        self.after_edit(&item.key);
    }

    fn overlay_key(&mut self, press: &KeyPress) -> bool {
        match self.overlays.last().cloned() {
            Some(Overlay::Confirm(confirm)) => {
                self.confirm_key(confirm, press);
                true
            }
            Some(Overlay::Login(login)) => {
                self.login_key(login, press);
                true
            }
            Some(Overlay::Help) => {
                // A document's number opens it; any other key closes the help. Ctrl+Q still quits.
                self.overlays.pop();
                match &press.key {
                    Key::Char(ch) if press.is_plain() && ch.is_ascii_digit() => self.open_doc(*ch),
                    _ if self.keys.action(press) == Some(Action::Quit) => self.act(Action::Quit),
                    _ => {}
                }
                true
            }
            Some(Overlay::Info | Overlay::Messages) => {
                // Any key closes them; Ctrl+Q still quits.
                self.overlays.pop();
                if self.keys.action(press) == Some(Action::Quit) {
                    self.act(Action::Quit);
                }
                true
            }
            Some(Overlay::Menu(menu)) => {
                self.menu_key(menu, press);
                true
            }
            Some(Overlay::Palette(palette)) => {
                self.palette_key(palette, press);
                true
            }
            Some(Overlay::Search(text)) => {
                self.search_key(text, press);
                true
            }
            Some(Overlay::Editor(editor)) => {
                self.editor_key(editor, press);
                true
            }
            Some(Overlay::Columns(columns)) => {
                self.columns_key(columns, press);
                true
            }
            Some(Overlay::AssistSettings(settings)) => {
                self.assist_settings_key(*settings, press);
                true
            }
            Some(Overlay::Prompt(prompt)) => {
                self.prompt_key(prompt, press);
                true
            }
            // the tray's Left and Right go between its tabs, also from an empty text field (Today opens on its quick
            // add, where the advertised key did nothing, ACC-UI-008); in a field with text they move the cursor
            Some(Overlay::Dialog(id))
                if id == shell::TRAY
                    && press.is_plain()
                    && (!self.focused_is_text() || self.buffer(self.focus_id()).is_empty()) =>
            {
                self.tray_key(press)
            }
            Some(Overlay::DropDown(drop)) => {
                self.dropdown_key(drop, press);
                true
            }
            Some(Overlay::Picker(picker)) => {
                self.picker_key(picker, press);
                true
            }
            Some(Overlay::Drawer(at)) => self.drawer_key(at, press),
            Some(Overlay::Dialog(_) | Overlay::Find(_) | Overlay::Row(..)) | None => false,
        }
    }

    /// With `#` on, digits name a link and Enter follows it.
    fn number_key(&mut self, press: &KeyPress) -> bool {
        if !self.numbering || self.focused_is_text() || !press.is_plain() {
            return false;
        }
        match &press.key {
            Key::Char(ch) if ch.is_ascii_digit() => {
                self.typed_number.push(*ch);
                self.set_message(format!("Follow link {}", self.typed_number), false);
                true
            }
            Key::Enter if !self.typed_number.is_empty() => {
                let number = std::mem::take(&mut self.typed_number);
                self.clear_message();
                let link = number
                    .parse::<usize>()
                    .ok()
                    .and_then(|n| n.checked_sub(1))
                    .and_then(|at| self.index.link_order.get(at))
                    .cloned();
                match link {
                    Some(id) => self.follow_link(&id),
                    None => self.set_message(format!("There is no link {number}"), true),
                }
                true
            }
            Key::Backspace if !self.typed_number.is_empty() => {
                self.typed_number.pop();
                true
            }
            Key::Escape if !self.typed_number.is_empty() => {
                self.typed_number.clear();
                self.clear_message();
                true
            }
            _ => false,
        }
    }

    /// The focused field's own keys: typing in a text field, Space on a check, Left and Right on a radio.
    fn field_key(&mut self, press: &KeyPress) -> bool {
        let Some(item) = self.focus().cloned() else {
            return false;
        };
        match item.kind {
            FocusKind::Text
                if press.alt
                    && !press.ctrl
                    && matches!(press.key, Key::Char('b' | 'i' | 'k'))
                    && self.markdown_field(&item.key)
                    && !self.previewing(&item.key) =>
            {
                let Key::Char(kind) = press.key else {
                    return false;
                };
                let (text, cursor) = crate::markdown::wrap_word(self.buffer(&item.key), self.cursor(&item.key), kind);
                self.edits.set(&item.key, text);
                self.cursors.insert(item.key.clone(), cursor);
                self.after_edit(&item.key);
                self.follow_area_cursor(&item.key);
                true
            }
            FocusKind::Text
                if press.is_plain()
                    && matches!(press.key, Key::PageUp | Key::PageDown)
                    && matches!(self.field_widget(&item.key), Some(Widget::TextArea { .. })) =>
            {
                let shown = self.field_widget(&item.key).map_or(1, crate::layout::text_area_rows);
                let step = isize::try_from(shown).unwrap_or(1);
                self.scroll_area(&item.key, if press.key == Key::PageUp { -step } else { step });
                true
            }
            FocusKind::Text if *press == KeyPress::plain(Key::Enter) && self.row_line(&item.key) => false,
            FocusKind::Text => {
                let line_break = KeyPress::plain(Key::Enter);
                let breaks = press.key == Key::Enter && press.shift && press.is_plain();
                let press = if breaks && self.row_line(&item.key) {
                    &line_break
                } else {
                    press
                };
                let limits = self.limits(&item.key);
                let mut text = self.buffer(&item.key).to_string();
                let mut cursor = self.cursor(&item.key);
                let mut state = self.field_edits.remove(&item.key).unwrap_or_default();
                let clip = self.clip.clone();
                let keys = FieldKeys {
                    clip: &clip,
                    select_all: self.scheme == KeyScheme::Modern,
                };
                let outcome = edit::apply_field(&mut text, &mut cursor, &mut state, press, &limits, keys);
                self.field_edits.insert(item.key.clone(), state);
                if let Some(copied) = outcome.copy.clone() {
                    self.copy_text(copied);
                }
                if let Some(message) = outcome.message {
                    self.set_message(message.to_string(), false);
                }
                match outcome.edited {
                    None | Some(Edited::No) => false,
                    Some(Edited::Moved) => {
                        self.cursors.insert(item.key.clone(), cursor);
                        self.follow_area_cursor(&item.key);
                        true
                    }
                    Some(Edited::Changed) => {
                        self.edits.set(&item.key, text);
                        self.cursors.insert(item.key.clone(), cursor);
                        self.after_edit(&item.key);
                        self.follow_area_cursor(&item.key);
                        true
                    }
                }
            }
            FocusKind::Check if press.is_plain() && press.key == Key::Char(' ') => {
                let choices = self.index.choices(&item.key).to_vec();
                match choices.as_slice() {
                    [one] => {
                        let value = if self.buffer(&item.key) == one.value {
                            String::new()
                        } else {
                            one.value.clone()
                        };
                        self.set_buffer(&item.key, value);
                    }
                    _ => self.open_dropdown(&item.key),
                }
                true
            }
            FocusKind::Radio if press.is_plain() && matches!(press.key, Key::Left | Key::Right) => {
                let choices = self.index.choices(&item.key).to_vec();
                if choices.is_empty() {
                    return true;
                }
                let at = choices.iter().position(|choice| choice.value == self.buffer(&item.key));
                let next = match (at, press.key == Key::Right) {
                    (None, _) => 0,
                    (Some(at), true) => (at + 1) % choices.len(),
                    (Some(at), false) => (at + choices.len() - 1) % choices.len(),
                };
                self.set_buffer(&item.key, choices[next].value.clone());
                true
            }
            FocusKind::DropDown if press.is_plain() && press.key == Key::Char(' ') => {
                self.open_dropdown(&item.key);
                true
            }
            _ => false,
        }
    }

    fn limits(&self, key: &str) -> Limits {
        let node = key.split('#').next().unwrap_or(key);
        let Some(field) = self.index.fields.get(node) else {
            return Limits::default();
        };
        let mask = match &field.widget {
            Widget::TextLine { mask, .. } => mask.clone(),
            _ => String::new(),
        };
        Limits {
            maxlength: usize::try_from(field.maxlength).unwrap_or(0),
            mask,
            multiline: matches!(field.widget, Widget::TextArea { .. }),
        }
    }

    /// Open the screen's text search (`/`), whatever has the focus: the agent's `find`, which must not type into a
    /// focused text field.
    pub fn open_text_search(&mut self) {
        self.overlays.push(Overlay::Search(String::new()));
    }

    fn act(&mut self, action: Action) {
        match action {
            Action::Next => self.move_focus(1),
            Action::Prev => self.move_focus(-1),
            Action::Activate => self.activate(),
            Action::Back => self.back(),
            Action::Cancel => self.cancel(),
            Action::Help => self.overlays.push(Overlay::Help),
            Action::RecordPrev => self.step_record(-1),
            Action::RecordNext => self.step_record(1),
            Action::Palette => self.open_palette(false),
            Action::GoTo => self.open_palette(true),
            Action::QuickCreate => self.open_quick_create(),
            Action::Actions => self.open_actions(),
            Action::FindText => self.overlays.push(Overlay::Search(String::new())),
            Action::FindNext => self.find_next(true),
            Action::FindPrev => self.find_next(false),
            Action::Messages => self.overlays.push(Overlay::Messages),
            Action::Tray => self.open_tray(0),
            Action::Together => self.toggle_together(),
            Action::EditRow => self.edit_row(),
            Action::Info => self.overlays.push(Overlay::Info),
            Action::Prompt => self.prompt(),
            Action::Refresh => self.refresh(),
            Action::PagePrev if self.pages_dialog() => self.dialog_pages -= 1,
            Action::PageNext if self.pages_dialog() => self.dialog_pages += 1,
            Action::PagePrev => self.turn_page(-1),
            Action::PageNext => {
                // A wizard with no list to page: PgDn is Next.
                if self.target_list().is_none() && self.index.wizard.is_some() {
                    self.wizard_next();
                } else {
                    self.turn_page(1);
                }
            }
            Action::Drawer => self.toggle_drawer(),
            Action::Assist => self.toggle_assist(),
            Action::AssistStop => self.assist_stop(),
            Action::Submit => {
                let id = self.focus_id().to_string();
                if let Some(list) = self.find_open().map(str::to_string) {
                    self.submit_find(&list);
                } else {
                    self.submit_form_of(&id, None, false);
                }
            }
            Action::Select => self.toggle_row(),
            Action::SelectAll => self.select_all(),
            Action::Find => self.open_find(),
            Action::Sort => self.cycle_sort(),
            Action::View => self.cycle_view(),
            Action::NumberLinks => {
                self.numbering = !self.numbering;
                self.typed_number.clear();
            }
            Action::OpenBrowser => {
                let url = self.focused_url().unwrap_or_else(|| self.location_url());
                self.set_message(format!("Open in browser: {url}"), false);
                self.open = Some(url);
            }
            Action::Redraw => self.redraw = true,
            Action::Mouse => {
                let on = !self.mouse_on();
                self.mouse = Some(on);
                self.keep_preference("TUI_MOUSE", if on { "true" } else { "false" });
                let text = if on {
                    "Mouse on: click, scroll, drag to copy. Alt+P gives the terminal its own selection."
                } else {
                    "Mouse off: the terminal selects and copies. Alt+P turns the mouse on."
                };
                self.set_message(text.to_string(), false);
            }
            Action::Log if self.log_offered => self.log_open = !self.log_open,
            Action::Log => self.set_message("The log is not offered in this session.".to_string(), false),
            Action::Quit => {
                if self.has_own_edits() {
                    self.overlays.push(Overlay::Confirm(Confirm::leave(Then::Quit)));
                } else {
                    self.quit = true;
                }
            }
            Action::Tab(n) => {
                let url = self
                    .index
                    .tabs
                    .get(usize::from(n).saturating_sub(1))
                    .map(|tab| tab.url.clone());
                if let Some(url) = url {
                    self.follow_url(&url);
                }
            }
            Action::TabNext | Action::TabPrev => self.step_tab(action == Action::TabNext),
            Action::First | Action::Last => self.focus_end(action == Action::Last),
            Action::Copy => self.copy_focused(),
        }
    }

    /// Ctrl+PgDn and Ctrl+PgUp: the subscreen tab after or before the current one, round the end.
    fn step_tab(&mut self, forward: bool) {
        let tabs = &self.index.tabs;
        if tabs.is_empty() {
            return;
        }
        let count = tabs.len();
        let at = tabs.iter().position(|tab| tab.active).unwrap_or(0);
        let next = if forward {
            (at + 1) % count
        } else {
            (at + count - 1) % count
        };
        let url = tabs[next].url.clone();
        self.follow_url(&url);
    }

    /// Home and End: a list's first and last row of the page, else the first and last thing to focus.
    fn focus_end(&mut self, last: bool) {
        if let Some(item) = self.focus().cloned().filter(|item| item.kind == FocusKind::List) {
            let rows = self.list(&item.key).map_or(0, |list| list.rows.len());
            if rows > 0 {
                self.rows.insert(item.key, if last { rows - 1 } else { 0 });
                return;
            }
        }
        if !self.focus.is_empty() {
            self.focus_at = if last { self.focus.len() - 1 } else { 0 };
        }
    }

    fn activate(&mut self) {
        let Some(item) = self.focus().cloned() else {
            return;
        };
        match item.kind {
            FocusKind::DropDown => self.open_dropdown(&item.key),
            FocusKind::Link => self.follow_link(&item.key),
            FocusKind::List => {
                let at = self.row_at(&item.key);
                let row = self.index.rows.get(&(item.key.clone(), at));
                let editable = row.is_some();
                let has_form = row.is_some_and(|row| row.form.is_some());
                // Modern: Enter follows the row's first link, else edits the row (`e` always edits). Classic: a row
                // that has a form opens its editor, else its first link (Right follows); a row with click-to-edit
                // values alone opens its record, as a click on the row's link does, else its editor.
                if self.scheme == KeyScheme::Modern {
                    if !self.follow_row_link(&item.key, at) {
                        if editable {
                            self.edit_row();
                        } else {
                            self.nothing_to_open(&item.key, at);
                        }
                    }
                    return;
                }
                if has_form {
                    self.edit_row();
                    return;
                }
                if !self.follow_row_link(&item.key, at) {
                    if editable {
                        self.edit_row();
                    } else {
                        self.nothing_to_open(&item.key, at);
                    }
                }
            }
            FocusKind::Dialog => self.open_dialog(&item.key),
            FocusKind::Menu => self.open_button_menu(&item.key),
            FocusKind::Tree => self.tree_enter(&item.key),
            FocusKind::Toggle => self.toggle_box(&item.key),
            FocusKind::Edit => self.open_editor(&item.key),
            FocusKind::Component => {}
            FocusKind::Button => {
                if let Scope::Find(list) = &item.scope {
                    // the find dialog's own button (a header-field submit) finds, as Enter in its fields does
                    let list = list.clone();
                    self.submit_find(&list);
                } else if matches!(self.field_widget(&item.key), Some(Widget::Reset { .. })) {
                    self.reset_form(&item.key);
                } else {
                    self.submit_form_of(&item.key, None, false);
                }
            }
            FocusKind::Text | FocusKind::Check | FocusKind::Radio => {
                if let Scope::Find(list) = &item.scope {
                    let list = list.clone();
                    self.submit_find(&list);
                } else {
                    self.submit_form_of(&item.key, None, false);
                }
            }
        }
    }

    fn back(&mut self) {
        if self.has_own_edits() {
            self.overlays.push(Overlay::Confirm(Confirm::leave(Then::Back)));
            return;
        }
        self.go_back_now();
    }

    fn go_back_now(&mut self) {
        let Some((location, kept)) = self.nav.pop_history() else {
            self.set_message("This is the first screen.".to_string(), false);
            return;
        };
        self.overlays.clear();
        let id = self.request_level(
            &location.path,
            location.parameters.clone(),
            Intent::Navigate { history: false },
        );
        self.back_kept = id.zip(kept).map(|(id, kept)| (id, location, kept));
    }

    /// Esc: close the top dialog, find or row editor. Then, in Modern, open the palette; in Classic, clear the message,
    /// else leave the edits after asking.
    fn cancel(&mut self) {
        if let Some(top) = self.overlays.last() {
            if matches!(top, Overlay::Dialog(_) | Overlay::Find(_) | Overlay::Row(..)) {
                self.overlays.pop();
                self.drop_closed_extras();
                self.rebuild_focus();
            }
            return;
        }
        if self.scheme == KeyScheme::Modern {
            self.clear_message();
            self.open_palette(false);
            return;
        }
        if !self.message().is_empty() {
            self.clear_message();
            return;
        }
        if self.has_own_edits() {
            self.overlays.push(Overlay::Confirm(Confirm::leave(Then::Nothing)));
        }
    }

    fn prompt(&mut self) {
        let Some(item) = self.focus().cloned() else {
            return;
        };
        match self.field_widget(&item.key).cloned() {
            Some(Widget::DropDown { .. } | Widget::Check { .. }) => self.open_dropdown(&item.key),
            Some(Widget::DateTime { format, date_type, .. }) if date_type != "time" => {
                let date = forms::date_of(self.buffer(&item.key), &format, &date_type);
                self.overlays.push(Overlay::Picker(Picker { key: item.key, date }));
            }
            Some(Widget::DateFind { format, date_type, .. }) => {
                let date = forms::date_of(self.buffer(&item.key), &format, &date_type);
                self.overlays.push(Overlay::Picker(Picker { key: item.key, date }));
            }
            // F4 on any part of a time range lists its quick ranges
            Some(Widget::TimeRange { .. }) => {
                let field = item.key.split('#').next().unwrap_or(&item.key).to_string();
                self.open_dropdown(&format!("{field}#range"));
            }
            // F4 on a date period's period part lists the periods; on its from or thru, the calendar
            Some(Widget::DatePeriod { .. }) if item.key.ends_with("#period") => self.open_dropdown(&item.key),
            Some(Widget::DatePeriod { time, .. }) => {
                let date_type = if time { "date-time" } else { "date" };
                let date = forms::date_of(self.buffer(&item.key), "", date_type);
                self.overlays.push(Overlay::Picker(Picker { key: item.key, date }));
            }
            Some(Widget::TextArea { editor_type, .. }) if editor_type == "md" => {
                // F4 on a Markdown text area shows its preview, and again its source (D12).
                if !self.previews.remove(&item.key) {
                    self.previews.insert(item.key.clone());
                }
            }
            Some(Widget::TextFind { .. }) => {
                // F4 on a text find cycles its operator.
                let field = item.key.split('#').next().unwrap_or(&item.key).to_string();
                let key = format!("{field}#op");
                let ops = ["contains", "equals", "begins", "empty"];
                let at = ops
                    .iter()
                    .position(|op| *op == self.buffer(&key))
                    .map_or(0, |at| (at + 1) % ops.len());
                self.set_buffer(&key, ops[at].to_string());
                self.set_message(format!("Find by: {}", ops[at]), false);
            }
            _ => {}
        }
    }

    /// F9: show the drawer and focus it; again, hide it. The choice is the user's `TUI_DRAWER_OPEN` preference.
    fn toggle_drawer(&mut self) {
        if self.drawer_focus().is_some() {
            self.overlays.retain(|overlay| !matches!(overlay, Overlay::Drawer(_)));
            self.drawer = Some(false);
            self.keep_drawer(false);
            return;
        }
        self.drawer = Some(true);
        self.keep_drawer(true);
        if !self.drawer_rows().is_empty() {
            self.overlays.push(Overlay::Drawer(0));
        }
    }

    // ---- navigation ----

    fn follow_link(&mut self, id: &str) {
        let Some(link) = self.index.links.get(id).cloned() else {
            return;
        };
        if link.disabled {
            let text = if link.reason.is_empty() {
                "This action is not available.".to_string()
            } else {
                link.reason.clone()
            };
            self.set_message(text, true);
            return;
        }
        if !link.confirm.is_empty() {
            self.overlays.push(Overlay::Confirm(Confirm::ask(
                link.confirm.clone(),
                Then::FollowLink(link.id.clone()),
            )));
            return;
        }
        self.follow_link_now(id);
    }

    fn follow_link_now(&mut self, id: &str) {
        let Some(link) = self.index.links.get(id).cloned() else {
            return;
        };
        if link.kind == "image" || (link.browser && !link.posts() && !link.writes) {
            self.set_message(format!("Open in browser: {}", link.url), false);
            self.open = Some(link.url);
            return;
        }
        if self
            .index
            .wizard
            .as_ref()
            .is_some_and(|wizard| id == crate::layout::wizard_next(&wizard.id))
        {
            self.wizard_next();
            return;
        }
        if link.posts() {
            let location = Location::of_url(&link.url);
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
                    url: location.path,
                    method: "post".to_string(),
                    fields: location.parameters,
                },
            );
            return;
        }
        self.follow_url(&link.url);
    }

    /// Open a row by its link ([`row_link_target`]: another screen first), if any: a known link goes through
    /// `follow_link`, which asks its confirmation as a click on it does; else the url is followed.
    fn follow_row_link(&mut self, list: &str, at: usize) -> bool {
        let here = self.nav.location().path;
        let Some((id, url)) = self
            .list_page(list)
            .get(at)
            .and_then(|row| row_link_target(row, &here))
            .map(|(id, url)| (id.to_string(), url.to_string()))
        else {
            return false;
        };
        self.keep_walk(list, at);
        if self.index.links.contains_key(&id) {
            self.follow_link(&id);
        } else {
            self.follow_url(&url);
        }
        true
    }

    /// Right or Enter on a row with no link to open: say so, and where its other links are.
    pub(super) fn nothing_to_open(&mut self, list: &str, at: usize) {
        let others = self.list_page(list).get(at).is_some_and(|row| {
            row.cells
                .iter()
                .flat_map(Cell::nodes)
                .any(|node| matches!(node, Node::Link { .. }))
        });
        let text = if others {
            "Nothing to open on this row; F10 lists its actions."
        } else {
            "Nothing to open on this row."
        };
        self.set_message(text.to_string(), false);
    }

    /// Open a url: a screen in the client; an outside address or an explicit print view is the browser's.
    fn follow_url(&mut self, url: &str) {
        if url.is_empty() {
            return;
        }
        if url.contains("://")
            || url.starts_with("mailto:")
            || Location::of_url(url).parameters.get("renderMode").map(String::as_str) == Some("html-print")
        {
            self.set_message(format!("Open in browser: {url}"), false);
            self.open = Some(url.to_string());
            return;
        }
        if self.has_own_edits() {
            self.overlays
                .push(Overlay::Confirm(Confirm::leave(Then::Navigate(url.to_string()))));
            return;
        }
        self.navigate(url, true);
    }

    /// Ask for a screen. With `history` the screen left is remembered for F3.
    pub fn navigate(&mut self, url: &str, history: bool) {
        let location = Location::of_url(url);
        self.request_level(&location.path, location.parameters, Intent::Navigate { history });
    }

    /// The current screen again, with its parameters. Record headers keep their cache; see [`Self::refresh`].
    pub fn reload(&mut self) {
        let location = self.nav.location();
        self.request_level(&location.path, location.parameters, Intent::Reload);
    }

    /// The current screen again, which nobody asked for.
    fn reload_quietly(&mut self) {
        let location = self.nav.location();
        self.request_level(&location.path, location.parameters, Intent::Quiet);
    }

    /// The current screen and its record headers again: F5, or a component's answer that reloads the screen.
    pub fn refresh(&mut self) {
        self.reload();
        self.reload_parents();
        self.reload_changed_bodies();
    }

    /// A record's header is a separate level. Refresh it after a write or explicit reload, while normal tab
    /// navigation can keep the cached header.
    fn reload_parents(&mut self) {
        let parents: Vec<(String, BTreeMap<String, String>)> = self
            .nav
            .parents()
            .iter()
            .map(|level| (level.model.screen.path.clone(), level.parameters.clone()))
            .collect();
        for (path, parameters) in parents {
            self.reload_parent(path, parameters);
        }
    }

    fn reload_parent(&mut self, path: String, parameters: BTreeMap<String, String>) {
        let call = LinkCall::Parent {
            path: level_path(&path),
            page: self.path().to_string(),
            parameters: parameters.clone(),
        };
        if let Some(id) = self.lanes.push(Purpose::Parent(path), call) {
            self.intents.insert(id, (Intent::Reload, parameters));
        }
    }

    fn reload_with(&mut self, parameters: BTreeMap<String, String>) {
        let path = self.path().to_string();
        self.request_level(&path, parameters, Intent::Reload);
    }

    /// Ask for a screen; the request's id, unless its lane already holds the same request.
    fn request_level(&mut self, path: &str, mut parameters: BTreeMap<String, String>, intent: Intent) -> Option<u64> {
        if matches!(intent, Intent::Navigate { .. }) {
            self.together_go_now();
            // said once, by the link: not the page's, so Back and a refresh do not open Assist again
            let asked = parameters.remove(ASSIST_AGENT).filter(|id| !id.is_empty());
            // the agent's own navigation, which the screen follows, is no link the user took
            self.assist.link_agent = asked.filter(|_| self.assist_links && !self.assist.follow_nav);
            self.assist.waiting_agent = None;
        }
        self.last_location = Some(Location {
            path: path.to_string(),
            parameters: parameters.clone(),
        });
        let call = self.level_call(path, &parameters);
        let id = self.lanes.push(Purpose::Level, call);
        if let Some(id) = id {
            self.intents.insert(id, (intent, parameters));
        }
        id
    }

    /// The call that asks for the screen at `path`, with what the terminal's size adds.
    fn level_call(&self, path: &str, parameters: &BTreeMap<String, String>) -> LinkCall {
        let mut parameters = parameters.clone();
        if let Some(rows) = self.page_rows {
            parameters
                .entry("pageSize".to_string())
                .or_insert_with(|| rows.to_string());
        }
        if self.mobile {
            parameters.insert("_uiType".to_string(), "mobile".to_string());
        }
        LinkCall::Level {
            path: shell::terminal_url(path),
            parameters,
        }
    }

    fn request_shell(&mut self, path: &str) {
        self.lanes
            .push(Purpose::Shell, LinkCall::Shell { path: path.to_string() });
    }

    /// A screen came. `back`: what it held when it was left, when this is the reply to Back.
    fn level_reply(&mut self, id: u64, result: Result<ScreenModel, LinkError>, back: Option<(Location, Kept)>) {
        self.drop_go_wait();
        let (intent, parameters) = self
            .intents
            .remove(&id)
            .unwrap_or((Intent::Reload, self.nav.leaf_parameters().clone()));
        let model = match result {
            Ok(model) => model,
            Err(_) if intent == Intent::Quiet => {
                self.watch_not_redrawn();
                return;
            }
            Err(err) => {
                self.set_message(err.to_string(), true);
                self.follow_editors();
                self.assist_after_level(false);
                return;
            }
        };
        let navigate = matches!(intent, Intent::Navigate { .. });
        let typed = (intent == Intent::Quiet).then(|| self.typed_in());
        if let Intent::Navigate { history: true } = intent {
            if !self.model().screen.path.is_empty() {
                let kept = self.kept_here();
                self.nav.push_history(kept);
            }
        }
        // Back to a screen left with its state (MAP-UI-001): its components and focus are put back as it comes
        let mut back = back
            .filter(|(location, _)| location.path == model.screen.path && location.parameters == parameters)
            .map(|(_, kept)| kept);
        let app_changed = app_root(&model.screen.path) != app_root(self.path());
        let shell_changed = app_changed || model.shell_again;
        let path_changed = model.screen.path != self.path();
        // a code editor of the same screen keeps its cursor, scroll and undo; it starts over when its text is not its own
        // (another file), as Editor::of decides. Lanes whose step was just moved keep the highlight on it
        let kept_states: Vec<(String, String, ComponentState)> = if navigate && !path_changed {
            self.components
                .iter()
                .filter_map(|(id, state)| {
                    let name = &self.index.components.get(id)?.name;
                    let is_kept = name == "code" || (name == "lanes" && state.local.get("moved").is_some());
                    is_kept.then(|| (id.clone(), name.clone(), state.clone()))
                })
                .collect()
        } else {
            Vec::new()
        };
        self.awaited_dialog = None;
        self.other_rows = !navigate && parameters != *self.nav.leaf_parameters();
        let missing = self.nav.set_leaf(model, parameters.clone());
        let parents_come = !missing.is_empty();
        self.edits.forget_saved();
        self.check_walk();
        self.note_recent_record();
        // each parent names the page it is loaded for, so one the user may not open alone answers as the page's frame
        let page = self.path().to_string();
        for path in missing {
            let call = LinkCall::Parent {
                path: level_path(&path),
                page: page.clone(),
                parameters: parameters.clone(),
            };
            if let Some(id) = self.lanes.push(Purpose::Parent(path), call) {
                self.intents.insert(id, (Intent::Reload, parameters.clone()));
            }
        }
        if navigate {
            self.overlays.clear();
            self.focus_scope = Scope::Main;
            self.focus_below.clear();
            self.rows.clear();
            self.selected.clear();
            self.hscroll.clear();
            self.cursors.clear();
            self.field_edits.clear();
            self.extras.clear();
            self.fragments.clear();
            self.trees.clear();
            self.components.clear();
            self.restoring = back
                .as_mut()
                .map(|kept| std::mem::take(&mut kept.components))
                .unwrap_or_default();
            self.timers.retain(|timer, _| !matches!(timer, Timer::Component(_)));
            self.shown_text.clear();
            self.given_text.clear();
            self.collapsed.clear();
            if shell_changed && !self.path().is_empty() {
                let path = self.path().to_string();
                self.request_shell(&path);
            }
        } else {
            // A find submit closes its dialog; paging keeps a list's row in range. A list's selection is kept by id.
            self.overlays
                .retain(|overlay| !matches!(overlay, Overlay::Find(_) | Overlay::DropDown(_)));
            self.put_fragments();
            self.bodies_before = true;
        }
        self.reindex(!navigate);
        self.after_screen(navigate, path_changed);
        self.bodies_before = false;
        self.other_rows = false;
        if let Some(typed) = typed {
            self.close_gone();
            self.tell_kept(typed);
        }
        if navigate {
            self.restoring.clear();
        }
        if let Some(kept) = back {
            self.focus_back(kept.focus);
        }
        // a dialog the screen was asked with (`_openDialog`: a transition's answer, a link), opened as the browser
        // opens it; only when the screen is gone to, not on its reloads, which keep the parameter
        if navigate {
            if let Some(id) = parameters.get("_openDialog").cloned() {
                if self.index.dialogs.contains_key(&id) {
                    self.open_dialog(&id);
                } else if parents_come {
                    self.awaited_dialog = Some(id);
                }
            }
        }
        if let Some((_, id)) = self.dialog_after.take().filter(|(path, _)| path == self.path()) {
            if self.index.dialogs.contains_key(&id) {
                self.open_dialog(&id);
            }
        }
        // the field the screen's focus-field put the cursor in, which takes the screen's keys while empty and untouched:
        // on a screen gone to, not after a submit's answer, not in a dialog, and a form-single's (in a list's add row
        // "apple" would press `a`)
        self.placed = None;
        if navigate && self.focus_after.is_none() && matches!(self.scope(), Scope::Main) {
            let model_focus = self.model().focus.clone();
            self.placed = self
                .focus()
                .filter(|item| item.kind == FocusKind::Text && !model_focus.is_empty() && item.key == model_focus)
                .filter(|item| self.index.form_of(&item.node).is_some_and(|form| !form.list_row))
                .map(|item| item.key.clone());
        }
        // the entry row: the submitted form's focus-field, when its answer was this screen
        if let Some((path, field)) = self.focus_after.take() {
            // not behind a dialog the answer opened (`_openDialog`): the cursor is the dialog's
            if path == self.path() && matches!(self.scope(), Scope::Main) {
                if let Some(at) = self.focus.iter().position(|item| item.node == field) {
                    self.focus_at = at;
                }
            }
        }
        for (id, name, state) in kept_states {
            match self.index.components.get(&id) {
                Some(info) if matches!(info.name.as_str(), "code" | "lanes") => {
                    self.components.insert(id, state);
                }
                // in a container, whose body is still to come
                None if name == "code" => {
                    self.restoring.insert(id, (name, state));
                }
                _ => {}
            }
        }
        // an editor that kept a text which was not saved after all goes by its field
        self.follow_editors();
        let keep_message = !self.message.text.is_empty() && !self.message_expired() && !navigate;
        if !keep_message {
            self.clear_message();
        }
        self.show_model_messages();
        // A save's message, unless the screen brought its own.
        if let Some(text) = self.after_level.take() {
            if self.message().is_empty() {
                self.set_message(text, false);
            }
        }
        self.assist_after_level(navigate);
    }

    /// What this screen holds that Back should put back: each component's state with its name, without the data it
    /// read (the load after Back reads it again), and the focus key.
    fn kept_here(&self) -> Kept {
        let components = self
            .components
            .iter()
            .filter_map(|(id, state)| {
                let info = self.index.components.get(id)?;
                let state = ComponentState {
                    data: None,
                    ..state.clone()
                };
                Some((id.clone(), (info.name.clone(), state)))
            })
            .collect();
        Kept {
            components,
            focus: self.focus_id().to_string(),
        }
    }

    /// The focus a screen had when it was left, once Back has brought it again; a key its levels have not brought yet
    /// is kept for the rebuild that brings them, as a key with nothing to focus is.
    fn focus_back(&mut self, key: String) {
        if key.is_empty() {
            return;
        }
        match self.focus.iter().position(|item| item.key == key) {
            Some(at) => self.focus_at = at,
            None if self.focus.is_empty() => self.focus_kept = key,
            None => {}
        }
    }

    /// The flash messages a transition left for this screen, and the errors its render added: a validation error (a
    /// find value that is not a date) is on the line too, as no submitted form is there to mark.
    fn show_model_messages(&mut self) {
        let messages = self.model().messages.clone();
        let mut errors = messages.errors.clone();
        errors.extend(
            messages
                .validation_errors
                .iter()
                .map(|err| err.message.clone())
                .filter(|text| !text.is_empty() && !messages.errors.contains(text)),
        );
        if !errors.is_empty() {
            self.set_message(distinct_join(&errors), true);
        } else if !messages.info.is_empty() {
            self.set_message(distinct_join(&messages.info), false);
        }
    }

    fn apply_shell(&mut self, shell: ShellInfo) {
        self.shell.keys.clone_from(&shell.keys);
        self.shell.key_scheme = shell.key_scheme;
        self.rebuild_keys();
        if self.mouse.is_none() {
            self.mouse = shell.mouse;
        }
        if self.drawer.is_none() {
            self.drawer = shell.drawer_open;
        }
        // another suite's shell has its own counts, none too; none for the same one is a count that failed
        if !shell.counts.is_empty() || shell.suite != self.shell.suite {
            self.counts.clone_from(&shell.counts);
        }
        if !shell.counts.is_empty() {
            self.set_timer(Timer::Counts, Instant::now() + self.counts_every());
        }
        self.shell = shell;
        self.watch_channel(self.frames);
        self.read_indicators();
        // the shell data comes for each sign-in: the palette's Recent is asked anew for this user
        self.recent_records = None;
        self.recent_pending = None;
        self.recent_at = None;
    }

    // ---- focus ----

    fn move_focus(&mut self, delta: isize) {
        if self.focus.is_empty() {
            return;
        }
        let len = self.focus.len() as isize;
        let from = if self.focus().is_some() {
            self.focus_at as isize
        } else {
            // on a text: its first link is next, and what is before that link is before it
            let first = crate::layout::ref_id(&self.focus_kept, 1);
            let first = self.focus.iter().position(|item| item.key == first).unwrap_or(0) as isize;
            first - delta.max(0)
        };
        self.focus_at = (from + delta).rem_euclid(len) as usize;
    }

    /// The focus on the text `node`, on none of its links: nothing has it that Enter would follow.
    fn focus_text(&mut self, node: &str) {
        self.focus_at = self.focus.len();
        self.focus_kept = node.to_string();
    }

    /// Where a dialog starts: the `focus-field` of its first form that has one there, else its first item.
    fn focus_first_in_scope(&mut self) {
        self.focus_at = self.focus_field_in_scope(None).unwrap_or(0);
    }

    /// Where the `focus-field` of `form` is in the scope, else that of the first form there that has one. The rows of a list
    /// are none: theirs is for the next row.
    fn focus_field_in_scope(&self, form: Option<&str>) -> Option<usize> {
        let at = |info: &forms::FormInfo| {
            let field = &info.focus_field;
            self.focus
                .iter()
                .position(|item| !field.is_empty() && item.node == *field)
        };
        let own = form.and_then(|form| self.index.forms.get(form)).and_then(at);
        own.or_else(|| {
            self.index
                .forms
                .values()
                .filter(|info| !info.list_row)
                .filter_map(at)
                .min()
        })
    }

    /// A keep-open dialog's next entry: the focus on the form's `focus-field`, or the screen's, when it is in the scope, else on
    /// the first field of the scope (a field of `form` first), else on the scope's first item.
    fn focus_first_field_in_scope(&mut self, form: Option<&str>) {
        let fields = form
            .and_then(|form| self.index.forms.get(form))
            .map(|form| form.fields.clone())
            .unwrap_or_default();
        let model_focus = self.model().focus.clone();
        let is_field = |item: &crate::forms::FocusItem| {
            matches!(
                item.kind,
                FocusKind::Text | FocusKind::DropDown | FocusKind::Check | FocusKind::Radio
            )
        };
        self.focus_at = self
            .focus_field_in_scope(form)
            .or_else(|| {
                self.focus
                    .iter()
                    .position(|item| !model_focus.is_empty() && item.key == model_focus)
            })
            .or_else(|| {
                self.focus
                    .iter()
                    .position(|item| is_field(item) && fields.contains(&item.node))
            })
            .or_else(|| self.focus.iter().position(is_field))
            .unwrap_or(0);
    }

    fn scope(&self) -> Scope {
        self.overlays
            .iter()
            .rev()
            .find_map(|overlay| match overlay {
                Overlay::Dialog(id) => Some(Scope::Dialog(id.clone())),
                Overlay::Find(id) => Some(Scope::Find(id.clone())),
                Overlay::Row(list, row) => Some(Scope::Row(list.clone(), *row)),
                _ => None,
            })
            .unwrap_or(Scope::Main)
    }

    /// The focus order of the current scope: what a dialog or the find dialog holds while it is open, else the
    /// screen, without fields their `visible-when` hides.
    /// Whether a part is a date period's from or thru while a period is chosen: then they are not drawn, nor focused.
    fn period_hides(&self, key: &str) -> bool {
        let Some(id) = key.strip_suffix("#from").or_else(|| key.strip_suffix("#thru")) else {
            return false;
        };
        matches!(self.field_widget(key), Some(Widget::DatePeriod { .. }))
            && !self.edits.get(&format!("{id}#period")).is_empty()
    }

    fn rebuild_focus(&mut self) {
        let mut previous = self.focus_id().to_string();
        if previous.is_empty() {
            previous = std::mem::take(&mut self.focus_kept);
        }
        let scope = self.scope();
        if scope != self.focus_scope {
            let left = std::mem::replace(&mut self.focus_scope, scope.clone());
            match self.focus_below.iter().position(|(below, _)| *below == scope) {
                Some(at) => {
                    previous = self.focus_below.swap_remove(at).1;
                    self.focus_below.truncate(at);
                }
                None => self.focus_below.push((left, previous.clone())),
            }
        }
        let values = |key: &str| self.edits.get(key).to_string();
        self.focus = self
            .index
            .order
            .iter()
            .filter(|item| {
                item.scope == scope
                    && self.index.visible(&item.node, &values)
                    && item.boxes.iter().all(|id| !self.is_collapsed(id))
                    && !self.period_hides(&item.key)
            })
            .cloned()
            .collect();
        let model_focus = self.model().focus.clone();
        self.focus_at = self
            .focus
            .iter()
            .position(|item| item.key == previous)
            .or_else(|| {
                self.focus
                    .iter()
                    .position(|item| item.key == model_focus && !model_focus.is_empty())
            })
            .unwrap_or(0);
        // nothing to focus yet: the next rebuild comes back to the key
        self.focus_kept = if self.focus.is_empty() { previous } else { String::new() };
    }

    /// The model changed: index it, take the values it sends, and rebuild the focus. With `keep`, edits that are still
    /// dirty stay, and one whose value changed underneath is asked about.
    fn reindex(&mut self, keep: bool) {
        self.apply_views();
        self.together_before(keep);
        self.index_screen(keep);
        let mut fresh = self.index.initial_values();
        if keep {
            let merged = self.index.fields.values().filter(|field| forms::is_merged(field));
            let merged: Vec<String> = merged.map(|field| field.id.clone()).collect();
            self.edits.go_on_from(merged, &mut fresh);
            self.ask_typed_over(&fresh);
        }
        self.note_present(&fresh);
        let places = self
            .cursors
            .keys()
            .map(|key| (key.clone(), self.buffer(key).to_string()));
        let places: Vec<(String, String)> = places.collect();
        self.edits.load(fresh, keep);
        self.keep_places(places);
        if keep {
            self.together_reread_values();
        } else {
            self.together_remade();
            self.start_loads.clear();
        }
        for (field, choices) in &self.start_loads {
            if !choices.is_empty() && self.index.fields.contains_key(field) {
                self.index.set_choices(field, choices.clone());
            }
        }
        self.load_start_choices();
        let lists: Vec<(String, usize)> = self
            .index
            .lists
            .iter()
            .map(|(id, list)| (id.clone(), list.rows.len()))
            .collect();
        for (id, rows) in lists {
            if let Some(at) = self.rows.get_mut(&id) {
                *at = (*at).min(rows.saturating_sub(1));
            }
        }
        self.follow_editors();
        self.rebuild_focus();
    }

    /// The cursor of a field that has another text now is at the same place of that: at its end when it was there.
    fn keep_places(&mut self, before: Vec<(String, String)>) {
        for (key, old) in before {
            let new = self.buffer(&key).to_string();
            if new == old {
                continue;
            }
            let at = self.cursor(&key);
            if at >= old.chars().count() {
                self.cursors.remove(&key);
            } else {
                self.cursors
                    .insert(key.clone(), moqui_lib::text_edit::moved(&old, &new, at));
            }
            // a selection and an undo name places in the text as it was
            if let Some(state) = self.field_edits.get_mut(&key) {
                (state.anchor, state.history) = (None, crate::edit::History::default());
            }
        }
    }

    /// Index the levels on screen. With `keep` what was typed in a list goes with its rows, and so does its cursor.
    fn index_screen(&mut self, keep: bool) {
        let index = Index::with_extras(self.nav.models(), &self.extras);
        let before = std::mem::replace(&mut self.index, index);
        if keep {
            self.follow_rows(&before);
        } else {
            self.rows_apart.clear();
        }
    }

    // ---- messages ----

    fn set_message(&mut self, text: String, error: bool) {
        // A message is often the server's text (a transition's messages, an error): cleaned as the model's text is,
        // for the agent's answer and the history as well as the painter, which drops the same characters (SEC-CLI-93).
        let text = clean_text(&text);
        self.message = Message {
            text,
            error,
            until: (!error).then(|| Instant::now() + Duration::from_secs(MESSAGE_SECONDS)),
        };
        // The history keeps what was said, not the prompts of typing a link number.
        if !self.message.text.starts_with("Follow link")
            && self.history.back().is_none_or(|last| last.text != self.message.text)
        {
            if self.history.len() == HISTORY {
                self.history.pop_front();
            }
            self.history.push_back(Message {
                until: None,
                ..self.message.clone()
            });
        }
    }

    fn clear_message(&mut self) {
        self.message = Message::default();
    }

    fn focused_url(&self) -> Option<String> {
        let item = self.focus()?;
        match item.kind {
            FocusKind::Link => self.index.links.get(&item.key).map(|link| link.url.clone()),
            FocusKind::List => {
                let here = self.nav.location().path;
                self.list_page(&item.key)
                    .get(self.row_at(&item.key))
                    .and_then(|row| row_link_target(row, &here))
                    .map(|(_, url)| url.to_string())
            }
            _ => None,
        }
    }

    /// The screen's address with its parameters.
    pub fn location_url(&self) -> String {
        let location = self.nav.location();
        if location.parameters.is_empty() {
            return location.path;
        }
        let query: Vec<String> = location
            .parameters
            .iter()
            .map(|(name, value)| format!("{}={}", encode(name), encode(value)))
            .collect();
        format!("{}?{}", location.path, query.join("&"))
    }
}

/// A declared action of a screen (an `ext-action` that opens a screen) as the terminal lists it: its parameters come from
/// the page's own parameters, and its condition is tested on them.
#[derive(Clone, Debug, Default)]
pub(crate) struct ExtAction {
    pub title: String,
    pub url: String,
    /// `(target parameter, page parameter)`.
    pub parameters: Vec<(String, String)>,
    /// `(target parameter, fixed value)`.
    pub values: Vec<(String, String)>,
    /// `(field, op, value)` of its condition, if it has one.
    pub condition: Option<(String, String, String)>,
}

impl ExtAction {
    /// The url with its parameters from the page's, or None when the page lacks one or its condition fails.
    pub(crate) fn link(&self, page: &BTreeMap<String, String>) -> Option<String> {
        if let Some((field, op, value)) = &self.condition {
            let found = page.get(field).map(String::as_str).unwrap_or("");
            let truthy = !found.is_empty() && found != "false" && found != "N";
            let pass = match op.as_str() {
                "truthy" => truthy,
                "falsy" => !truthy,
                "equals" => found == value,
                "not-equals" => found != value,
                _ => false,
            };
            if !pass {
                return None;
            }
        }
        let mut query = Vec::new();
        for (name, from) in &self.parameters {
            let value = page.get(from).filter(|value| !value.is_empty())?;
            query.push(format!("{}={}", encode(name), encode(value)));
        }
        for (name, value) in &self.values {
            query.push(format!("{}={}", encode(name), encode(value)));
        }
        Some(if query.is_empty() {
            self.url.clone()
        } else {
            format!("{}?{}", self.url, query.join("&"))
        })
    }
}

/// A row of the drawer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DrawerRow {
    pub title: String,
    /// Where it goes; empty for a heading.
    pub url: String,
    /// 0 for an app or a heading, 1 for an item under it.
    pub depth: usize,
    /// A menu item whose link is disabled: drawn dimmed, with no `url`, so it is neither followed nor offered.
    pub disabled: bool,
}

impl DrawerRow {
    fn new(title: &str, url: &str, depth: usize) -> Self {
        Self {
            title: title.to_string(),
            url: url.to_string(),
            depth,
            disabled: false,
        }
    }

    fn of_item(item: &MenuItem, depth: usize) -> Self {
        if item.disabled {
            Self {
                disabled: true,
                ..Self::new(&item.title, "", depth)
            }
        } else {
            Self::new(&item.title, &item.url, depth)
        }
    }
}

/// The drawer's rows: each app menu item and the items under it. An item whose group is not that of the item before
/// it, at its level, has the group as a heading above it.
pub fn drawer_rows(menu: &[MenuItem]) -> Vec<DrawerRow> {
    let mut rows = Vec::new();
    menu_level(menu, 0, true, &mut rows);
    rows
}

fn menu_level(items: &[MenuItem], depth: usize, children: bool, rows: &mut Vec<DrawerRow>) {
    let mut group = "";
    for item in items {
        if !item.group.is_empty() && item.group != group {
            rows.push(DrawerRow::new(&item.group, "", depth));
        }
        group = &item.group;
        rows.push(DrawerRow::of_item(item, depth));
        if children && depth == 0 {
            menu_level(&item.children, 1, false, rows);
        }
    }
}

/// A screen on the path below the app's top-level screens and its subscreens, from the menu data: what the drawer lists
/// under it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MenuLevel {
    /// The screen's path, with no query.
    pub path: String,
    /// The screen's title, which its drawer row has.
    pub title: String,
    pub items: Vec<MenuItem>,
    /// The title of the subscreen on the path, empty when none is.
    pub active_title: String,
}

/// The drawer's rows with the deeper levels of the path nested in them, as the browser's drawer (`moqui.drawerRows`)
/// opens the current path: each level's subscreens under the row of its screen, a level more indented. A screen whose
/// subscreen on the path has its own title (its own list) gives way to it: its row is left out and its subscreens take
/// its place, so the drawer never reads `Suppliers › Suppliers`. A level whose screen has no row (another app, or a
/// screen the menu does not list) adds nothing.
pub fn drawer_rows_with_levels(menu: &[MenuItem], levels: &[MenuLevel]) -> Vec<DrawerRow> {
    let mut rows = drawer_rows(menu);
    let path_of = |url: &str| {
        url.split(['?', '#'])
            .next()
            .unwrap_or(url)
            .trim_end_matches('/')
            .to_string()
    };
    for level in levels {
        let path = level.path.trim_end_matches('/');
        // the level's row: its url is the level's path, or goes on to a default subscreen under it (the server's
        // pathWithParams, /apps/People/Payroll/PayRuns for the level /apps/People/Payroll) and it has the level's title
        let candidate = |row: &DrawerRow| row.depth >= 1 && !row.url.is_empty();
        let under = format!("{path}/");
        let Some(at) = rows
            .iter()
            .rposition(|row| candidate(row) && path_of(&row.url) == path)
            .or_else(|| {
                rows.iter().rposition(|row| {
                    candidate(row) && row.title == level.title && path_of(&row.url).starts_with(&under)
                })
            })
        else {
            continue;
        };
        let depth = rows[at].depth;
        // the screen's own rows already there (none, unless two levels share a path) are replaced
        let end = (at + 1..rows.len())
            .find(|&next| rows[next].depth <= depth)
            .unwrap_or(rows.len());
        let mut nested = Vec::new();
        menu_level(&level.items, depth + 1, false, &mut nested);
        let gives_way = !level.active_title.is_empty() && level.active_title == rows[at].title;
        if gives_way {
            for row in &mut nested {
                row.depth = depth;
            }
            rows.splice(at..end, nested);
        } else {
            rows.splice(at + 1..end, nested);
        }
    }
    rows
}

/// Which drawer rows are the screen shown (`•`): a row whose path is a level shown (`paths`), or above one. Where rows
/// share a path, a saved find (`?formListFindId=`) beside its Find screen, the query decides too: a row whose query the
/// shown screen's `parameters` hold is the one shown, and the rows without one are when none does. Home is never shown.
pub fn drawer_active(rows: &[DrawerRow], paths: &[&str], parameters: &BTreeMap<String, String>) -> Vec<bool> {
    let split = |url: &str| -> (String, String) {
        let (path, query) = url.split_once('?').unwrap_or((url, ""));
        (path.to_string(), query.to_string())
    };
    let parts: Vec<(String, String)> = rows.iter().map(|row| split(&row.url)).collect();
    let holds = |query: &str| {
        crate::nav::query_parameters(query)
            .iter()
            .all(|(name, value)| parameters.get(name) == Some(value))
    };
    rows.iter()
        .zip(&parts)
        .map(|(row, (path, query))| {
            if row.url.is_empty() || (row.depth == 0 && path == "/apps") {
                return false;
            }
            let on_path = paths
                .iter()
                .any(|shown| shown == path || shown.starts_with(&format!("{path}/")));
            let mut sharing = parts.iter().filter(|(other, _)| other == path);
            if !on_path || sharing.clone().count() < 2 {
                return on_path;
            }
            if !query.is_empty() {
                return holds(query);
            }
            !sharing.any(|(_, other)| !other.is_empty() && holds(other))
        })
        .collect()
}

fn app_root(path: &str) -> String {
    path.split('/')
        .filter(|name| !name.is_empty())
        .take(2)
        .collect::<Vec<_>>()
        .join("/")
}

fn encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(char::from(byte)),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}
