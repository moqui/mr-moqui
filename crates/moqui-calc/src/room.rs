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

//! The rooms of open CalcGrid documents (plans/archive/IronCalc-DB.md, Thin client): a workbook held in memory while
//! someone has it open, read a viewport at a time, and dropped when nobody has used it for a while.
//!
//! A saved document is open in a room shared by the people of one scope ([`crate::scope`]): its id is made from the
//! document, the access and the scope ([`document_room_id`]), so everyone who reads the same rows edits one workbook,
//! and a call finds a room only when the caller is one of its members. The rooms of a document's other scopes, and on
//! other servers, apply the same edits from the document's log ([`crate::log`]). A workbook not saved yet (a new one,
//! or a file) is a scratch room of the one person who opened it. The rooms are in this server's memory: a request
//! that reaches another server of a cluster finds none there, and the view opens the document again.
//!
//! Undo is each person's own: before an edit is applied the room takes what it will change ([`Room::inverse`]: the
//! cells as typed and their styles, the widths, the sheet), and an undo applies that. The taken edits stay with the room
//! that took them, as a formula over a data sheet is held there with that room's own rows.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use moqui_core::context::{Error, ExecutionContextFactory};
use moqui_core::entity::fence;
use moqui_core::workbook::ironcalc::base::expressions::types::Area;
use moqui_core::workbook::ironcalc::base::types::CellType;
use moqui_core::workbook::ironcalc::base::{Model, UserModel};
use moqui_core::workbook::parse_area;
use moqui_lib::sync::lock;
use serde_json::{json, Value as Json};

use crate::charts::{MAX_DOCUMENT_POINTS, MAX_RANGE_POINTS};
use crate::fill::{self, SheetRows};
use crate::log::{self, LogRow};
use crate::structured;

#[path = "room_displace.rs"]
mod displace;
#[path = "room_formats.rs"]
mod formats;
#[path = "room_places.rs"]
mod places;
#[path = "room_rules.rs"]
mod rules;
#[path = "room_takeback.rs"]
mod takeback;
#[path = "room_try.rs"]
mod trying;
pub use formats::{hex_color, MAX_SHEET_MERGES, MAX_VIEW_MERGES};
pub use rules::{range_cells, MAX_SHEET_RULES, MAX_WORKBOOK_RULES};
pub use takeback::{check_unmoved, Back};
pub use trying::Tried;

/// A room not used for this long is dropped.
pub const IDLE: Duration = Duration::from_secs(20 * 60);
/// The most rooms one user holds; opening another drops the one used longest ago.
pub const MAX_USER_ROOMS: usize = 8;
/// The most cells of one viewport request.
pub const MAX_BLOCK_CELLS: i64 = 20_000;
/// The most cells of one range read as a table ([`Room::frame`]): fifty columns of the most rows a caller asks for.
pub const MAX_FRAME_CELLS: i64 = 500_000;
/// The most rows of one paste.
const MAX_PASTE_ROWS: usize = 5_000;
/// The most cells an edit may change: what it changes is kept to undo it.
pub const MAX_EDIT_CELLS: i64 = 100_000;
/// The most cells one call's edits change in all ([`Room::apply_ops`]): each edit is held to [`MAX_EDIT_CELLS`], and a
/// call of many is held to this, with the room locked for its whole run (SEC-TLS-93).
pub const MAX_CALL_CELLS: i64 = 2 * MAX_EDIT_CELLS;
/// The most cells an agent's edit changes in all, tried on a copy first ([`Room::of_copy`]).
pub const MAX_TRIED_CELLS: i64 = 50_000;
/// A workbook whose own formulas take longer than this is told as slow when an agent's edit of it takes too long.
const SLOW_BY_ITSELF: Duration = Duration::from_secs(2);
/// How long a member's scope, found the room's, is taken as it was before it is read again (service.rs `room_of`).
pub const SCOPE_RECHECK: Duration = Duration::from_secs(60);
/// The rows and columns of a sheet, as the engine has them.
const SHEET_ROWS: i64 = 1_048_576;
const SHEET_COLUMNS: i64 = 16_384;
/// The edits over an area (`row`, `column`, `width`, `height`) that the engine walks cell by cell.
const AREA_EDITS: [&str; 6] = ["clear", "clearFormatting", "style", "fill", "border", "merge"];
/// The newest edits a scratch room keeps for undo.
const MAX_OWN_LOG: usize = 500;
/// The most changed areas an evaluation tells the views of; past it they read everything again.
const MAX_CHANGED_AREAS: usize = 200;
/// The edits that change values only: after them the views read again the cells that changed. Not `fill`: the engine's
/// changes leave out the cells its autofill writes (and it copies styles and merges too), so the views read everything.
const VALUE_EDITS: [&str; 3] = ["input", "paste", "clear"];
/// The evaluation time past which an evaluation is slow, in milliseconds, when the conf does not say.
const DEFAULT_SLOW_MS: f64 = 250.0;

/// The evaluation time past which an evaluation is slow, in milliseconds: the conf setting `calc@slow-ms`, read each
/// time, or 250 when it is not a positive number (plans/archive/IronCalc-DB2.md CG1.4). An author is shown a warning
/// past it, and the server logs the evaluation.
#[must_use]
pub fn slow_ms() -> f64 {
    let set = moqui_core::context::conf_env::setting("calc@slow-ms");
    let parsed: Option<f64> = set.parse().ok();
    parsed
        .filter(|ms| ms.is_finite() && *ms > 0.0)
        .unwrap_or(DEFAULT_SLOW_MS)
}

/// How long a calculation may take, in milliseconds, when the conf does not say.
const DEFAULT_MAX_MS: u64 = 2000;

/// How long a calculation of an open document, a save or a refresh may take: the conf setting `calc@max-ms`, read each
/// time, 2,000 ms when it is not a number, and no limit for 0. Past it the formulas not done hold `#CALC!`, "not
/// calculated in time", and the others keep their values ([`Room::late_cells`]), so a slow formula holds up the others
/// who have the sheet open no longer than that.
#[must_use]
pub fn max_ms() -> Option<Duration> {
    let set = moqui_core::context::conf_env::setting("calc@max-ms");
    let ms = set.trim().parse::<u64>().unwrap_or(DEFAULT_MAX_MS);
    (ms > 0).then(|| Duration::from_millis(ms))
}

/// The engine's model for a room. The room keeps its own history and log ([`Room::apply_ops`], [`crate::log`]), so the
/// engine keeps neither: they would grow for as long as the room is open.
fn user_model(model: Model<'static>) -> UserModel<'static> {
    let mut model = UserModel::from_model(model);
    model.set_keeps_history(false);
    model.set_keeps_send_queue(false);
    model
}

/// How a frame's column of numbers from row `first` down is shown (plans/archive/IronCalc-DB2.md CG7.2): when any of
/// its cells has a number format, `texts`, each row's text as the engine formats it (null for an empty cell); and when
/// every number has the same plain format (`0`, `#,##0.00`, `0.0%`), its `decimals` and for a percent the unit
/// `percentunit` (the value times 100), so a panel's totals and reductions of the column are shown as its cells are.
/// Nothing for a column in the General format.
fn number_config(
    model: &Model<'_>,
    sheet: u32,
    column: i32,
    first: i32,
    values: &[Json],
) -> serde_json::Map<String, Json> {
    let mut config = serde_json::Map::new();
    let mut formats: Vec<String> = Vec::new();
    let mut texts = Vec::with_capacity(values.len());
    for (row, value) in (first..).zip(values) {
        if value.is_null() {
            texts.push(Json::Null);
            continue;
        }
        let format = model
            .get_style_for_cell(sheet, row, column)
            .map(|style| style.num_fmt)
            .unwrap_or_default();
        if !formats.contains(&format) {
            formats.push(format);
        }
        texts.push(
            model
                .get_formatted_cell_value(sheet, row, column)
                .map_or(Json::Null, Json::String),
        );
    }
    if formats
        .iter()
        .all(|format| format.is_empty() || format.eq_ignore_ascii_case("general"))
    {
        return config;
    }
    config.insert("texts".to_string(), Json::Array(texts));
    if let [format] = formats.as_slice() {
        if let Some((decimals, percent)) = plain_format(format) {
            config.insert("decimals".to_string(), json!(decimals));
            if percent {
                config.insert("unit".to_string(), json!("percentunit"));
            }
        }
    }
    config
}

/// The decimals of a plain number format (`0`, `0.00`, `#,##0.0`, each optionally a percent), and whether it is a
/// percent; none for any other.
fn plain_format(format: &str) -> Option<(usize, bool)> {
    let (body, percent) = format.strip_suffix('%').map_or((format, false), |body| (body, true));
    let (whole, fraction) = body.split_once('.').unwrap_or((body, ""));
    (whole.ends_with('0')
        && whole.chars().all(|ch| matches!(ch, '#' | ',' | '0'))
        && fraction.chars().all(|ch| ch == '0'))
    .then_some((fraction.len(), percent))
}

/// The milliseconds since `started`.
fn elapsed_ms(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1000.0
}

fn engine(message: String) -> Error {
    Error::new(format!("Spreadsheet engine: {message}"))
}

static ROOM_SEQ: AtomicU64 = AtomicU64::new(0);

/// A data sheet of a document: its name and the data grid's spec of what fills it (`source`, `columns`, `sort`,
/// `filter`), as the document's body keeps it.
#[derive(Clone, Debug, PartialEq)]
pub struct DataSheet {
    pub name: String,
    pub spec: Json,
}

/// An open document.
pub struct Room {
    pub id: String,
    /// A saved document's room, shared by the people of one scope; else one person's scratch workbook.
    pub shared: bool,
    /// Who has the room open, with when each last used it: under a lock of its own, which the rooms map takes without
    /// the room's.
    members: Members,
    /// The access profile the room was opened under and is read under; none is the Tools app's own access.
    pub profile_id: Option<String>,
    /// The saved document this is, when it is one, and the version it was read or saved at.
    pub definition_id: Option<String>,
    pub version: Option<i64>,
    /// Opened from a file that Assist may not open: no agent is given the room (service.rs `open_room`), until its person
    /// saves it as a document.
    pub kept_from_agents: bool,
    pub title: String,
    pub data_sheets: Vec<DataSheet>,
    pub charts: Vec<Json>,
    /// Each data sheet's name and the data rows it holds now.
    pub data_rows: Vec<(String, usize)>,
    /// The data sheets whose source had more rows than were read.
    pub truncated: Vec<String>,
    /// What the document had past what one holds when the room opened (charts, a chart's series, merged cells,
    /// conditional formats), in words: its next save is without it, so an author is told as they open it. Empty once it
    /// is saved.
    pub left_out: Vec<String>,
    /// How long the last evaluation took, in milliseconds.
    pub evaluate_ms: f64,
    /// How long the last evaluation of the whole workbook took.
    full_ms: f64,
    /// How many times the workbook was evaluated since the room opened.
    evaluations: u64,
    /// The last row of the log applied here: the document's ([`crate::log`]) for a shared room, its own for a scratch
    /// one.
    pub seq: i64,
    /// What each edit applied here since the saved version took, by its row: the edits that take it back.
    inverses: BTreeMap<i64, Vec<Json>>,
    /// A scratch room's log, for its person's undo; a shared room's is the document's.
    own_log: Vec<LogRow>,
    model: UserModel<'static>,
    /// When the data sheets were last read.
    filled_at: Instant,
    /// What the last evaluation changed, when the edits before it changed values only; None when anything may have.
    changed: Option<Vec<Area>>,
    /// Whether every edit since the last evaluation changed values only ([`VALUE_EDITS`]).
    values_only: bool,
    /// An id for each rule of each sheet's conditional formats, beside the engine's list (`room_rules.rs`): what an
    /// undo of a rule finds it by.
    rule_ids: Vec<Vec<u64>>,
    next_rule_id: u64,
    /// How many steps of the last undo passed a rule by (another changed or deleted it since).
    rules_passed: usize,
    /// The rules a deletion's undo found as the deletion left them, with what they were before it, between its
    /// `ruleCheck` and `ruleRanges` steps.
    rule_restore: Vec<(u64, Json)>,
    /// How many times each rule was changed since the room opened, by its id: what the removal of an added rule
    /// compares (its formulas are rewritten by any row or column moved on its sheet, so its content does not say).
    rule_edits: HashMap<u64, u64>,
    /// The steps of the undo under way passed by, of any kind: a part of it whose steps all were is left out of its redo.
    steps_skipped: usize,
    /// For each undo applied here, by its row, the places of its edit's ops whose steps were all passed by: its redo
    /// leaves them out (an added rule another changed is not added again beside theirs).
    skipped: BTreeMap<i64, Vec<usize>>,
    /// A copy to try edits on ([`Room::of_copy`]), which nobody has open.
    tried: bool,
    /// A limit of its own in place of `calc@max-ms` ([`Room::hold_to`]).
    own_limit: Option<Duration>,
    /// When [`mend`] last began to load the workbook again, and whether it ended.
    mended: Option<(Instant, bool)>,
}

/// A room whose calculation fails again this soon after it was mended is not mended another time.
const MENDED_FOR: Duration = Duration::from_secs(60);

/// An open workbook copied ([`Room::copied`]), with what the edits of it go by.
pub struct Copied {
    pub head: Json,
    /// The workbook with its data and values, as the engine stores it.
    pub workbook: Vec<u8>,
}

/// What a room is opened with.
pub struct Opening {
    pub user_id: String,
    /// A saved document's room for a scope ([`document_room_id`]), at the log's saved edit; None for a scratch room.
    pub shared: Option<(String, i64)>,
    pub profile_id: Option<String>,
    pub definition_id: Option<String>,
    pub version: Option<i64>,
    /// [`Room::kept_from_agents`].
    pub kept_from_agents: bool,
    pub title: String,
    pub data_sheets: Vec<DataSheet>,
    pub charts: Vec<Json>,
    /// The workbook before its data: a stored form, a workbook read from a file, or a new one.
    pub base: Model<'static>,
    /// The rows of each data sheet, read as the user.
    pub rows: Vec<SheetRows>,
}

impl Room {
    pub(crate) fn build(opening: Opening) -> Result<Self, Error> {
        let id = match &opening.shared {
            Some((id, _)) => id.clone(),
            None => scratch_id(),
        };
        let data_rows: Vec<(String, usize)> = opening
            .rows
            .iter()
            .map(|sheet| (sheet.name.clone(), sheet.rows.len()))
            .collect();
        let truncated = opening
            .rows
            .iter()
            .filter(|sheet| sheet.truncated)
            .map(|sheet| sheet.name.clone())
            .collect();
        let mut model = fill::fill(opening.base, &opening.rows)?;
        // a file can hold any number of merges and rules, of any size: what an edit is held to is kept
        let document = opening.definition_id.as_deref().unwrap_or(&id);
        formats::clean_colors(&mut model, &id);
        let mut left_out = formats::trim_merges(&mut model, document, &id);
        let data_names: Vec<String> = data_rows.iter().map(|(name, _)| name.clone()).collect();
        left_out.extend(rules::trim_rules(&mut model, document, &id, &data_names));
        let (charts, charts_left_out) = crate::charts::trimmed(opening.charts, document);
        left_out.extend(charts_left_out);
        model.set_evaluation_time_limit(max_ms());
        let started = Instant::now();
        model.evaluate();
        let took = elapsed_ms(started);
        let mut room = Self {
            id,
            shared: opening.shared.is_some(),
            members: Arc::new(Mutex::new(HashMap::from([(opening.user_id, Member::now())]))),
            profile_id: opening.profile_id,
            definition_id: opening.definition_id,
            version: opening.version,
            kept_from_agents: opening.kept_from_agents,
            title: opening.title,
            data_sheets: opening.data_sheets,
            charts,
            data_rows,
            truncated,
            left_out,
            evaluate_ms: 0.0,
            full_ms: 0.0,
            evaluations: 0,
            seq: opening.shared.map_or(0, |(_, seq)| seq),
            inverses: BTreeMap::new(),
            own_log: Vec::new(),
            model: user_model(model),
            filled_at: Instant::now(),
            changed: None,
            values_only: true,
            rule_ids: Vec::new(),
            next_rule_id: 0,
            rules_passed: 0,
            rule_restore: Vec::new(),
            rule_edits: HashMap::new(),
            steps_skipped: 0,
            skipped: BTreeMap::new(),
            tried: false,
            own_limit: None,
            mended: None,
        };
        room.assign_rule_ids();
        room.timed(took, true);
        Ok(room)
    }

    /// The open workbook copied, to try an agent's edits on elsewhere ([`crate::apart`]).
    #[must_use]
    pub fn copied(&self) -> Copied {
        let sheets: Vec<Json> = self
            .data_sheets
            .iter()
            .map(|sheet| json!([sheet.name, sheet.spec]))
            .collect();
        Copied {
            head: json!({"id": self.id, "title": self.title, "dataSheets": sheets, "charts": self.charts,
                "dataRows": self.data_rows, "seq": self.seq}),
            workbook: self.model.to_bytes(),
        }
    }

    /// The copy made again, to try edits on ([`Room::edit`]): what a preview says of an edit comes from one, and the room
    /// that people have open stays as it is. Its edits are no change of an open document, and are held to the cells that
    /// an agent's may change ([`MAX_TRIED_CELLS`]).
    ///
    /// # Errors
    ///
    /// Returns the engine's error.
    pub fn of_copy(copied: Copied) -> Result<Self, Error> {
        let Copied { mut head, workbook } = copied;
        let text = |value: &Json| value.as_str().unwrap_or_default().to_string();
        let mut drawn = fill::open_stored(&workbook)?;
        // the copy is not calculated before its first edit, and its rules were bounded when the room opened
        drawn.evaluate_conditional_formatting();
        let mut copy = Self {
            id: text(&head["id"]),
            shared: false,
            members: Arc::default(),
            profile_id: None,
            definition_id: None,
            version: None,
            kept_from_agents: false,
            title: text(&head["title"]),
            data_sheets: head["dataSheets"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|sheet| DataSheet {
                    name: text(&sheet[0]),
                    spec: sheet[1].clone(),
                })
                .collect(),
            charts: head["charts"].as_array_mut().map(std::mem::take).unwrap_or_default(),
            data_rows: serde_json::from_value(head["dataRows"].take()).unwrap_or_default(),
            truncated: Vec::new(),
            left_out: Vec::new(),
            evaluate_ms: 0.0,
            full_ms: 0.0,
            evaluations: 0,
            seq: head["seq"].as_i64().unwrap_or(0),
            inverses: BTreeMap::new(),
            own_log: Vec::new(),
            model: user_model(drawn),
            filled_at: Instant::now(),
            changed: None,
            values_only: true,
            rule_ids: Vec::new(),
            next_rule_id: 0,
            rules_passed: 0,
            rule_restore: Vec::new(),
            rule_edits: HashMap::new(),
            steps_skipped: 0,
            skipped: BTreeMap::new(),
            tried: true,
            own_limit: None,
            mended: None,
        };
        copy.assign_rule_ids();
        Ok(copy)
    }

    /// Keep how long an evaluation took (`ms`), one of the whole workbook apart (`full`), and log one past [`slow_ms`]
    /// with the document it is of.
    fn timed(&mut self, ms: f64, full: bool) {
        self.evaluate_ms = ms;
        self.evaluations += 1;
        if full {
            self.full_ms = ms;
        }
        let slow = slow_ms();
        if ms > slow {
            let document = self.definition_id.as_deref().unwrap_or(&self.id);
            tracing::warn!(document, room = %self.id, ms = (ms * 10.0).round() / 10.0, slow_ms = slow,
                "A CalcGrid evaluation was slow");
        }
    }

    /// That the workbook by itself takes long to calculate, in words, for an agent whose edit of it took too long. None for
    /// one that is quick.
    #[must_use]
    pub fn slow_by_itself(&self) -> Option<String> {
        (self.full_ms > SLOW_BY_ITSELF.as_secs_f64() * 1000.0).then(|| {
            format!(
                "This sheet by itself takes {:.0} seconds to calculate, too long for Assist to edit it, whatever the edit",
                self.full_ms / 1000.0
            )
        })
    }

    /// How many times the workbook was evaluated since the room opened.
    #[must_use]
    pub fn evaluations(&self) -> u64 {
        self.evaluations
    }

    /// Whether `user_id` has the room open.
    #[must_use]
    pub fn is_member(&self, user_id: &str) -> bool {
        lock(&self.members).contains_key(user_id)
    }

    /// The people who have the room open.
    #[must_use]
    pub fn member_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = lock(&self.members).keys().cloned().collect();
        ids.sort();
        ids
    }

    /// The engine's model, to read.
    #[must_use]
    pub fn model(&self) -> &Model<'_> {
        self.model.get_model()
    }

    /// The workbook's stored form ([`fill::stored_form`]): no data, no value from it.
    ///
    /// # Errors
    ///
    /// Returns the engine's error.
    pub fn stored_form(&self) -> Result<Vec<u8>, Error> {
        fill::stored_form_within(&self.model.to_bytes(), &self.data_rows, self.limit())
    }

    /// How long a calculation of this room may take: its own limit, else `calc@max-ms`. A copy an agent's edit is tried
    /// on has none: the process it is tried in has its own bounds ([`crate::apart`]).
    fn limit(&self) -> Option<Duration> {
        if self.tried {
            None
        } else {
            self.own_limit.or_else(max_ms)
        }
    }

    /// Hold the room's calculations to `limit` in place of `calc@max-ms` (a test's).
    pub fn hold_to(&mut self, limit: Duration) {
        self.own_limit = Some(limit);
    }

    /// The formulas that hold `#CALC!` because a calculation ran out of time ([`max_ms`]), as `Sheet!A1`, in order.
    #[must_use]
    pub fn late_cells(&self) -> Vec<String> {
        let model = self.model();
        model
            .late_cells()
            .iter()
            .map(|cell| {
                let sheet = model
                    .workbook
                    .worksheets
                    .get(cell.sheet as usize)
                    .map_or("", |worksheet| worksheet.name.as_str());
                let column = moqui_core::workbook::ironcalc::base::expressions::utils::number_to_column(cell.column)
                    .unwrap_or_default();
                format!("{sheet}!{column}{}", cell.row)
            })
            .collect()
    }

    /// What the open workbook takes in memory, in bytes: the engine's estimate of its cells, texts and dependencies.
    #[must_use]
    pub fn memory_bytes(&self) -> usize {
        self.model().memory_usage().total()
    }

    /// What the last evaluation changed, when the edits before it changed values only: the areas a view reads again.
    /// None when anything may have changed.
    #[must_use]
    pub fn changed(&self) -> Option<&[Area]> {
        self.changed.as_deref()
    }

    /// Fill the data sheets again with `rows`, keeping the overlay as it is now, and evaluate. When each data sheet
    /// keeps its columns and its number of rows, the rows are replaced in the open workbook and only what reads them is
    /// evaluated; otherwise the workbook is made again from its stored form, and the formulas taken for undo are moved
    /// with the data as the workbook's are (`room_displace.rs`).
    ///
    /// # Errors
    ///
    /// Returns the engine's error; the room is then as it was. In a fenced sim the refusal of the fence: the rows are its
    /// overlay's, and others have the room open.
    pub fn refresh(&mut self, rows: Vec<SheetRows>) -> Result<(), Error> {
        if moqui_core::entity::cache::sim_entered() {
            self.check_live()?;
        }
        let same_shape = rows.len() == self.data_rows.len()
            && rows
                .iter()
                .zip(&self.data_rows)
                .all(|(sheet, (name, count))| sheet.name.eq_ignore_ascii_case(name) && sheet.rows.len() == *count);
        if same_shape {
            self.model.pause_evaluation();
            let replaced = fill::refill(&mut self.model, &rows);
            match replaced {
                Ok(true) => {
                    self.model.compact_shared_strings();
                    self.values_only = true;
                    self.evaluate();
                    self.truncated = rows
                        .iter()
                        .filter(|sheet| sheet.truncated)
                        .map(|sheet| sheet.name.clone())
                        .collect();
                    self.filled_at = Instant::now();
                    return Ok(());
                }
                Ok(false) => self.model.resume_evaluation(),
                Err(err) => {
                    self.model.resume_evaluation();
                    return Err(err);
                }
            }
        }
        // the stored form and the calculation of the new rows share one deadline
        let until = self.limit().map(|limit| Instant::now() + limit);
        let left = || until.map(|until| until.saturating_duration_since(Instant::now()));
        let base = fill::open_stored(&fill::stored_form_within(
            &self.model.to_bytes(),
            &self.data_rows,
            left(),
        )?)?;
        let data_rows: Vec<(String, usize)> = rows
            .iter()
            .map(|sheet| (sheet.name.clone(), sheet.rows.len()))
            .collect();
        let truncated = rows
            .iter()
            .filter(|sheet| sheet.truncated)
            .map(|sheet| sheet.name.clone())
            .collect();
        let mut model = fill::fill(base, &rows)?;
        model.set_evaluation_time_limit(left());
        let started = Instant::now();
        model.evaluate();
        // and the room's calculations after it have their whole time again
        model.set_evaluation_time_limit(self.limit());
        self.timed(elapsed_ms(started), true);
        self.model = user_model(model);
        // the same sheets and rules, in the same order: the ids stay
        self.sync_rule_ids();
        self.changed = None;
        self.values_only = true;
        let before = std::mem::replace(&mut self.data_rows, data_rows);
        // the formulas taken for undo over the old rows, moved as the workbook's own were (room_displace.rs)
        self.move_undo_formulas(&before);
        self.truncated = truncated;
        self.filled_at = Instant::now();
        Ok(())
    }

    /// The index of a sheet when it is a data sheet, whose cells come from the database and are not edited.
    fn data_sheet_name(&self, sheet: u32) -> Option<String> {
        let name = self.model().workbook.worksheets.get(sheet as usize)?.get_name();
        self.data_rows
            .iter()
            .any(|(data, _)| data.eq_ignore_ascii_case(&name))
            .then_some(name)
    }

    /// Whether `user_id` has an edit of their own to undo in this scratch room, and an undo to redo. A shared room's
    /// are in the document's log ([`log::undo_state`]).
    #[must_use]
    pub fn undo_state(&self, user_id: &str) -> (bool, bool) {
        log::undo_state(&self.own_log, user_id, 0)
    }

    /// What was typed into a cell: a formula with its `=`, a number or a text as entered. A range of a formula over a
    /// data sheet's table is named by the table again (`Orders[amount]`, [`crate::structured`]), as the engine keeps it
    /// as a fixed range.
    ///
    /// # Errors
    ///
    /// Returns the engine's error for a cell outside the workbook.
    pub fn cell_content(&self, sheet: u32, row: i32, column: i32) -> Result<String, Error> {
        let content = self.model.get_cell_content(sheet, row, column).map_err(engine)?;
        if !content.starts_with('=') {
            return Ok(content);
        }
        let context = self.sheet_name(sheet).unwrap_or_default();
        Ok(structured::table_references(&self.data_tables(), &context, &content).into_owned())
    }

    /// The cells of each of `references` (`Summary!B2:D20`) as they are: the `sheet` (its place) and `sheetName`, `row` and
    /// `column` of the first, and by row what was typed (`contents`, as [`Room::cell_content`]), what is shown
    /// (`texts`) and what it is kept as (`kinds`: `number`, which a date is too, `text`, `boolean` or `error`); at most [`MAX_BLOCK_CELLS`] in all.
    ///
    /// # Errors
    ///
    /// Returns an error for a text that names no range of the workbook, and for too many cells.
    pub fn ranges(&self, references: &[String]) -> Result<Json, Error> {
        let mut left = MAX_BLOCK_CELLS;
        let tables = self.data_tables();
        let mut out = Vec::with_capacity(references.len());
        for reference in references {
            let area = parse_area(self.model(), reference)?;
            left -= i64::from(area.last_row - area.row + 1) * i64::from(area.last_column - area.column + 1);
            if left < 0 {
                return Err(Error::new(format!("At most {MAX_BLOCK_CELLS} cells are read at once")));
            }
            let name = self.sheet_name(area.sheet).unwrap_or_default();
            let (mut contents, mut texts, mut kinds) = (Vec::new(), Vec::new(), Vec::new());
            for row in area.row..=area.last_row {
                let (mut typed, mut shown, mut kept) = (Vec::new(), Vec::new(), Vec::new());
                for column in area.column..=area.last_column {
                    let content = self.model.get_cell_content(area.sheet, row, column).map_err(engine)?;
                    typed.push(if content.starts_with('=') {
                        structured::table_references(&tables, &name, &content).into_owned()
                    } else {
                        content
                    });
                    shown.push(
                        self.model()
                            .get_formatted_cell_value(area.sheet, row, column)
                            .map_err(engine)?,
                    );
                    kept.push(
                        match self.model().get_cell_type(area.sheet, row, column).map_err(engine)? {
                            CellType::Number => "number",
                            CellType::Text => "text",
                            CellType::LogicalValue => "boolean",
                            CellType::ErrorValue => "error",
                            _ => "other",
                        },
                    );
                }
                contents.push(typed);
                texts.push(shown);
                kinds.push(kept);
            }
            out.push(
                json!({"sheet": area.sheet, "sheetName": name, "row": area.row, "column": area.column,
                "contents": contents, "texts": texts, "kinds": kinds}),
            );
        }
        Ok(Json::Array(out))
    }

    /// The name of the sheet at `sheet`.
    fn sheet_name(&self, sheet: u32) -> Option<String> {
        Some(self.model().workbook.worksheets.get(sheet as usize)?.get_name())
    }

    /// The tables of the data sheets, as a range over one is named ([`crate::structured`]).
    fn data_tables(&self) -> Vec<structured::DataTable> {
        structured::data_tables(self.model(), self.data_rows.iter().map(|(name, _)| name.as_str()))
    }

    /// The ops of a new edit with the formulas they type (an input's value, a paste's texts) naming a data sheet's
    /// ranges by its table ([`crate::structured`]): what [`Room::apply_ops`] is given for an edit of a person, so the
    /// edit log keeps the table, which its rooms of other scopes (other row counts) replay over their own rows. A row of
    /// the log (another's edit, a redo) is applied as it was logged, never named again over this room's rows. The ops
    /// are named against the sheets as they are before the edit, so from an op that adds, moves, renames or deletes a
    /// sheet on, the rest are left as they are: a sheet's place would no longer be the one the ops name.
    #[must_use]
    pub fn with_table_references(&self, ops: &[Json]) -> Vec<Json> {
        let tables = self.data_tables();
        let mut sheets_move = false;
        ops.iter()
            .map(|op| {
                sheets_move |= matches!(
                    op["op"].as_str(),
                    Some("addSheet" | "moveSheet" | "deleteSheet" | "renameSheet")
                );
                if sheets_move {
                    return op.clone();
                }
                self.op_with_table_references(op, &tables).unwrap_or_else(|| op.clone())
            })
            .collect()
    }

    /// `op` as [`Room::with_table_references`] names it, or None when it types no formula it changes.
    fn op_with_table_references(&self, op: &Json, tables: &[structured::DataTable]) -> Option<Json> {
        let kind = op["op"].as_str().unwrap_or_default();
        if tables.is_empty() || (kind != "input" && kind != "paste") {
            return None;
        }
        let sheet = match op["ref"].as_str() {
            Some(reference) => parse_area(self.model(), reference).ok()?.sheet,
            None => op["sheet"]
                .as_u64()
                .and_then(|sheet| u32::try_from(sheet).ok())
                .unwrap_or(0),
        };
        let context = self.sheet_name(sheet).unwrap_or_default();
        let named = |text: &Json| match text.as_str() {
            Some(formula) if formula.starts_with('=') => {
                match structured::table_references(tables, &context, formula) {
                    Cow::Owned(named) => Some(Json::String(named)),
                    Cow::Borrowed(_) => None,
                }
            }
            _ => None,
        };
        let mut changed = op.clone();
        let mut any = false;
        if kind == "input" {
            if let Some(value) = named(&op["value"]) {
                changed["value"] = value;
                any = true;
            }
        } else if let Some(rows) = changed["rows"].as_array_mut() {
            for cell in rows.iter_mut().filter_map(Json::as_array_mut).flatten() {
                if let Some(value) = named(cell) {
                    *cell = value;
                    any = true;
                }
            }
        }
        any.then_some(changed)
    }

    /// Apply edits of `user_id` in order to this scratch room, then evaluate once (plans/archive/IronCalc-DB.md, Phase
    /// 3). An edit is a map with `op`:
    ///
    /// - `input` (`sheet`, `row`, `column`, `value`): a cell set as a person typing would; an empty value clears it.
    /// - `paste` (`sheet`, `row`, `column`, `rows`: a list of rows of texts): cells set from a top-left cell.
    /// - `clear`, `clearFormatting` and `style` (`path`, `value`: `font.b`, `font.i`, `font.u`, `font.strike`,
    ///   `font.color`, `fill.color`, `num_fmt`, `alignment.horizontal`, `alignment.wrap_text`) over `sheet`, `row`,
    ///   `column`, `width`, `height`.
    /// - `restore` (`sheet`, `row`, `column`, `cells`: rows of contents as typed, `styles`: rows of the engine's
    ///   styles): a rectangle set as it was, which is how an edit is taken back.
    /// - `fill` (a source rectangle and `toRow` or `toColumn`): the engine's autofill, down or across.
    /// - `width` (`sheet`, `column`, `columnEnd`, `width`) and `height` (`sheet`, `row`, `rowEnd`, `height`), pixels.
    /// - `freeze` (`sheet`, `rows`, `columns`).
    /// - `insertRows`, `deleteRows` (`sheet`, `row`, `count`), `insertColumns`, `deleteColumns` (`sheet`, `column`,
    ///   `count`).
    /// - `addSheet`, `renameSheet` (`sheet`, `name`), `moveSheet` (`sheet`, `to`), `deleteSheet` (`sheet`).
    /// - `charts` (`charts`: the document's charts, replaced).
    /// - `border` (an area, `kind`, `style`, `color`), `merge` and `unmerge` (an area), and the conditional formats'
    ///   `addRule`, `changeRule`, `deleteRule`, `moveRule` and `rules` ([`formats`], plans/archive/IronCalc-DB2.md
    ///   CG2.4 to
    ///   CG2.6).
    /// - `undo`, `redo`, each alone: the person's own last edit taken back, or their last undo.
    ///
    /// A data sheet's cells, rows, columns, place and name are not edited, nor its borders, merges and conditional
    /// formats: its widths, heights and frozen panes are.
    ///
    /// # Errors
    ///
    /// Returns the first edit's refusal; the edits before it are applied (and are undone together). Fenced
    /// ([`Self::check_live`]) nothing is applied.
    /// With `all_or_none` the edits before a refused one are taken back too, so a refusal changes nothing.
    pub fn edit(&mut self, user_id: &str, ops: &[Json], all_or_none: bool) -> Result<(), Error> {
        self.check_live()?;
        self.rules_passed = 0;
        self.model.pause_evaluation();
        let result = self.edit_own(user_id, ops, all_or_none);
        self.evaluate();
        result
    }

    /// The names of its document for the write fence: the room's, and its saved document's.
    pub fn live_names(&self) -> Vec<(&'static str, &str)> {
        let mut names = vec![("roomId", self.id.as_str())];
        names.extend(self.definition_id.as_deref().map(|id| ("definitionId", id)));
        names
    }

    /// Refuse a change of the open document where nothing may be changed (an agent's read, a preview): the room is in
    /// memory, so no entity write would refuse it.
    ///
    /// # Errors
    ///
    /// The fence's refusal.
    pub fn check_live(&self) -> Result<(), Error> {
        if self.tried {
            return Ok(());
        }
        fence::check_live(&self.live_names()).map_err(Error::from)
    }

    fn edit_own(&mut self, user_id: &str, ops: &[Json], all_or_none: bool) -> Result<(), Error> {
        match single_kind(ops) {
            Some(log::UNDO) => {
                let target = log::undo_target(&self.own_log, user_id, 0)
                    .map(|row| row.seq)
                    .ok_or_else(|| Error::new(NOTHING_TO_UNDO))?;
                let skipped = self.undo_row(target)?;
                let seq = self.push_own(user_id, log::UNDO, Vec::new(), Some(target));
                self.record_skipped(seq, skipped);
                self.mark_own(target, seq);
                Ok(())
            }
            Some(log::REDO) => {
                let undo = log::redo_target(&self.own_log, user_id, 0)
                    .cloned()
                    .ok_or_else(|| Error::new(NOTHING_TO_REDO))?;
                let original = self
                    .own_log
                    .iter()
                    .find(|row| Some(row.seq) == undo.target)
                    .map(|row| row.ops.clone())
                    .unwrap_or_default();
                let original = self.redone_ops(undo.seq, original);
                let (applied, inverse, refused) = self.apply_ops(&original);
                let seq = self.push_own(user_id, log::REDO, applied, Some(undo.seq));
                self.inverses.insert(seq, inverse);
                self.mark_own(undo.seq, seq);
                refused.map_or(Ok(()), Err)
            }
            _ => {
                let ops = self.with_table_references(ops);
                let (applied, inverse, refused) = self.apply_edit(&ops, all_or_none);
                if !applied.is_empty() {
                    let seq = self.push_own(user_id, log::EDIT, applied, None);
                    self.inverses.insert(seq, inverse);
                }
                refused.map_or(Ok(()), Err)
            }
        }
    }

    fn push_own(&mut self, user_id: &str, kind: &str, ops: Vec<Json>, target: Option<i64>) -> i64 {
        if !self.tried {
            fence::note_live_change();
        }
        self.seq += 1;
        self.own_log.push(LogRow {
            seq: self.seq,
            user_id: user_id.to_string(),
            kind: kind.to_string(),
            ops,
            target,
            undone: None,
        });
        if self.own_log.len() > MAX_OWN_LOG {
            let dropped = self.own_log.remove(0);
            self.inverses.remove(&dropped.seq);
            self.skipped.remove(&dropped.seq);
        }
        self.seq
    }

    fn mark_own(&mut self, seq: i64, by: i64) {
        if let Some(row) = self.own_log.iter_mut().find(|row| row.seq == seq) {
            row.undone = Some(by);
        }
    }

    /// Hold evaluation while edits are applied ([`Room::apply_ops`], [`Room::apply_row`]); [`Room::evaluate`] ends it.
    pub fn pause(&mut self) {
        self.model.pause_evaluation();
    }

    /// Evaluate the workbook, and time it.
    pub fn evaluate(&mut self) {
        self.model.resume_evaluation();
        // read each time, as calc@slow-ms is: a conf reload applies at the next calculation
        self.model.set_evaluation_time_limit(self.limit());
        let started = Instant::now();
        self.model.evaluate();
        let full = self.model.last_changes().full;
        self.timed(elapsed_ms(started), full);
        let changes = self.model.last_changes();
        self.changed = (self.values_only && !changes.full && changes.areas.len() <= MAX_CHANGED_AREAS)
            .then(|| changes.areas.clone());
        self.values_only = true;
    }

    /// Apply `ops` in order, each after taking what it changes: the ops applied, the edits that take them all back (the
    /// last applied first), and the refusal that stopped them. The ops are applied as given: a new edit's are named
    /// first ([`Room::with_table_references`]).
    pub fn apply_ops(&mut self, ops: &[Json]) -> (Vec<Json>, Vec<Json>, Option<Error>) {
        let mut applied = Vec::new();
        let mut parts: Vec<Vec<Json>> = Vec::new();
        let mut refused = None;
        let mut cells: i64 = 0;
        let mut charts = false;
        for op in ops {
            let op = match self.located(op) {
                Ok(op) => op,
                Err(err) => {
                    refused = Some(err);
                    break;
                }
            };
            let op = op.as_ref();
            let more = self.op_cells(op);
            cells = cells.saturating_add(more);
            charts |= op["op"] == "charts" && more > 0;
            let most = if self.tried { MAX_TRIED_CELLS } else { MAX_CALL_CELLS };
            if cells > most {
                refused = Some(Error::new(if charts {
                    format!("The charts that one call adds or changes read at most {most} points, with the cells it changes")
                } else {
                    format!("The edits of one call change at most {most} cells")
                }));
                break;
            }
            let taken = self.inverse(op).and_then(|mut inverse| {
                self.apply(op)?;
                // what an undo of a rule's edit finds is the rule as the edit left it, and an added sheet's undo the
                // sheet by the engine's id (another may delete or add sheets before it)
                self.settle_rule(op, &mut inverse);
                if op["op"] == "addSheet" {
                    if let (Some(step), Some(worksheet)) =
                        (inverse.first_mut(), self.model().workbook.worksheets.last())
                    {
                        step["sheetId"] = json!(worksheet.sheet_id);
                    }
                }
                Ok(inverse)
            });
            match taken {
                Ok(mut inverse) => {
                    for step in &mut inverse {
                        step["part"] = json!(applied.len());
                    }
                    applied.push(op.clone());
                    parts.push(inverse);
                }
                Err(err) => {
                    refused = Some(err);
                    break;
                }
            }
        }
        (applied, parts.into_iter().rev().flatten().collect(), refused)
    }

    /// `op` with the cells its `ref` names (`Summary!B2:D20`, the sheets as they are when it is applied) as its `sheet`,
    /// `row`, `column`, `width` and `height`, which are what the log keeps; and a `chart` edit, which names one chart, as
    /// the `charts` of the document with it.
    fn located<'a>(&self, op: &'a Json) -> Result<Cow<'a, Json>, Error> {
        if op["op"] == "chart" {
            return self.with_chart(op).map(Cow::Owned);
        }
        let Some(reference) = op["ref"].as_str() else {
            return Ok(Cow::Borrowed(op));
        };
        let area = parse_area(self.model(), reference)?;
        let mut placed = op.clone();
        if let Some(fields) = placed.as_object_mut() {
            fields.remove("ref");
        }
        placed["sheet"] = json!(area.sheet);
        placed["row"] = json!(area.row);
        placed["column"] = json!(area.column);
        placed["width"] = json!(area.last_column - area.column + 1);
        placed["height"] = json!(area.last_row - area.row + 1);
        Ok(Cow::Owned(placed))
    }

    /// The `charts` edit of a `chart` one: the document's charts as they are, with its `chart` changed in what it gives (found
    /// by its `id`) or added (with none), or with `delete` left out.
    fn with_chart(&self, op: &Json) -> Result<Json, Error> {
        let chart = op["chart"].as_object().ok_or_else(|| Error::new("chart is a chart"))?;
        let mut charts = self.charts.clone();
        match chart.get("id").and_then(Json::as_str).filter(|id| !id.is_empty()) {
            None => charts.push(Json::Object(chart.clone())),
            Some(id) => {
                let at = charts
                    .iter()
                    .position(|chart| chart["id"] == id)
                    .ok_or_else(|| Error::new(format!("The document has no chart {id}")))?;
                if op["delete"] == true {
                    charts.remove(at);
                } else {
                    for (key, value) in chart {
                        charts[at][key.as_str()] = value.clone();
                    }
                }
            }
        }
        Ok(json!({"op": "charts", "charts": crate::charts::with_ids(charts)}))
    }

    /// [`Self::apply_ops`] of a new edit: with `all_or_none`, one that is refused part way is taken back whole, and
    /// answers no ops applied.
    pub fn apply_edit(&mut self, ops: &[Json], all_or_none: bool) -> (Vec<Json>, Vec<Json>, Option<Error>) {
        let (applied, inverse, refused) = self.apply_ops(ops);
        if !all_or_none || refused.is_none() || applied.is_empty() {
            return (applied, inverse, refused);
        }
        let _ = self.take_back(&inverse);
        // what an undo says it passed by is another's change, and here there is none
        self.rules_passed = 0;
        (Vec::new(), Vec::new(), refused)
    }

    /// The cells `op` reads or changes, for the budget of a call ([`MAX_CALL_CELLS`]): its area, its pasted or restored
    /// cells, and for a row, column or sheet that moves or goes, the sheet's used cells.
    fn op_cells(&self, op: &Json) -> i64 {
        let int = |key: &str, default: i64| op[key].as_i64().unwrap_or(default);
        let sheet = u32::try_from(int("sheet", 0)).unwrap_or(u32::MAX);
        let (row, column) = (int("row", 1), int("column", 1));
        let (width, height) = (int("width", 1).max(1), int("height", 1).max(1));
        let span =
            |from: i64, size: i64, to: i64| (from.saturating_add(size - 1).max(to) - from.min(to)).saturating_add(1);
        let grid = |cells: &Json| {
            let rows = cells.as_array().map(Vec::as_slice).unwrap_or_default();
            let across = rows
                .iter()
                .map(|row| row.as_array().map_or(0, Vec::len))
                .max()
                .unwrap_or(0);
            i64::try_from(rows.len())
                .unwrap_or(i64::MAX)
                .saturating_mul(i64::try_from(across).unwrap_or(i64::MAX))
        };
        let used = || {
            let (rows, columns) = self.used(sheet);
            i64::from(rows.max(1)) * i64::from(columns.max(1))
        };
        match op["op"].as_str().unwrap_or_default() {
            "input" => 1,
            "clear" | "clearFormatting" | "style" | "merge" => width.saturating_mul(height),
            // the engine only takes the merges off its list; their boxes are set again by its undo
            "unmerge" => self.unmerge_cells(op, sheet),
            // and the ring around it, whose facing sides it changes
            "border" => width.saturating_add(2).saturating_mul(height.saturating_add(2)),
            "addRule" | "changeRule" => range_cells(op["range"].as_str().unwrap_or_default()).unwrap_or(0),
            "fill" => match (op["toRow"].as_i64(), op["toColumn"].as_i64()) {
                (Some(to_row), _) => width.saturating_mul(span(row, height, to_row)),
                (None, Some(to_column)) => height.saturating_mul(span(column, width, to_column)),
                (None, None) => width.saturating_mul(height),
            },
            "paste" => grid(&op["rows"]),
            "restore" => grid(&op["cells"]),
            "width" => span(column, 1, int("columnEnd", column)),
            "height" => span(row, 1, int("rowEnd", row)),
            "insertRows" | "deleteRows" | "insertColumns" | "deleteColumns" | "deleteSheet" => used(),
            // the points that the charts it adds or changes read, for this view and every other
            "charts" => {
                let charts = op["charts"].as_array().map(Vec::as_slice).unwrap_or_default();
                crate::charts::added_points(self.model(), &self.charts, charts)
            }
            _ => 0,
        }
    }

    /// Keep what the edit of row `seq` took, for its undo.
    pub fn record(&mut self, seq: i64, inverse: Vec<Json>) {
        self.inverses.insert(seq, inverse);
    }

    /// How many steps of the last undo passed a conditional format by, another having changed or deleted it since,
    /// and none counted from then: what the edit's answer tells its person.
    pub fn take_rules_passed(&mut self) -> usize {
        std::mem::take(&mut self.rules_passed)
    }

    /// Take back the edit of row `target` with what this room took of it.
    ///
    /// # Errors
    ///
    /// An error when this room did not apply that edit, or the engine refused a step of taking it back. A step whose
    /// sheet is gone, or is now a data sheet, is passed by, as is a rule another changed: the places of the edit's ops
    /// whose steps were all passed by are answered, for its redo ([`Room::record_skipped`]).
    pub fn undo_row(&mut self, target: i64) -> Result<Vec<usize>, Error> {
        let inverse = self
            .inverses
            .get(&target)
            .cloned()
            .ok_or_else(|| Error::new("That edit is no longer undone here"))?;
        Ok(self.take_back(&inverse))
    }

    /// Apply the steps of `inverse`, which take an edit back; the places of the edit's ops passed by whole.
    fn take_back(&mut self, inverse: &[Json]) -> Vec<usize> {
        self.rules_passed = 0;
        self.rule_restore.clear();
        // for each op of the edit, its steps and how many of them were passed by
        let mut parts: BTreeMap<usize, (usize, usize)> = BTreeMap::new();
        // the sheet a step of this undo added (a deleted sheet put back), which its next steps name
        let mut added: Option<u32> = None;
        for step in inverse {
            let before = self.steps_skipped;
            match self.step_now(step, added) {
                None => {
                    self.rules_passed += 1;
                    self.steps_skipped += 1;
                    tracing::debug!(room = %self.id, step = %step["op"], "An undo passed by a step whose sheet is gone or a data sheet now");
                }
                Some(now) => match self.apply(&now) {
                    Ok(()) if now["op"] == "addSheet" => {
                        added = u32::try_from(self.model().workbook.worksheets.len().saturating_sub(1)).ok();
                    }
                    Ok(()) => {}
                    // refused as the sheet is now (a name another took, a place no longer there): passed by, the
                    // rest applied
                    Err(err) => {
                        tracing::warn!(room = %self.id, step = %now["op"], error = %err, "A step of an undo was refused; it is passed by");
                        self.rules_passed += 1;
                        self.steps_skipped += 1;
                    }
                },
            }
            if let Some(part) = step["part"].as_u64().and_then(|part| usize::try_from(part).ok()) {
                let counts = parts.entry(part).or_insert((0, 0));
                counts.0 += 1;
                counts.1 += usize::from(self.steps_skipped > before);
            }
        }
        // what the steps set back may pass the rules' bounds (rows coming back inside a rule another added since): held
        // to them as a room opened after the next save holds them
        self.enforce_rule_bounds();
        parts
            .into_iter()
            .filter(|(_, (steps, passed))| steps == passed)
            .map(|(part, _)| part)
            .collect()
    }

    /// A step of an undo as it applies now, or None to pass it by: a step that names the sheet this undo added
    /// (`added`) is given its place; one that names a sheet by the engine's id (`sheetId`) is given that sheet's place,
    /// passed by when it is gone; and one whose sheet is gone, or is a data sheet now, is passed by.
    fn step_now(&self, step: &Json, added: Option<u32>) -> Option<Json> {
        let mut now = step.clone();
        // with no sheet added (its step passed by), nothing of it to name
        if step["added"] == true {
            now["sheet"] = json!(added?);
        }
        if let Some(id) = step["sheetId"].as_u64() {
            let at = self
                .model()
                .workbook
                .worksheets
                .iter()
                .position(|worksheet| u64::from(worksheet.sheet_id) == id)?;
            now["sheet"] = json!(at);
        }
        (!self.step_sheet_gone(&now)).then_some(now)
    }

    /// Whether a step of an undo names a sheet that is no longer there, or is now a data sheet where the step would
    /// change its cells (a rule's steps find their rule by id on whichever sheet it is).
    fn step_sheet_gone(&self, step: &Json) -> bool {
        let kind = step["op"].as_str().unwrap_or_default();
        if matches!(
            kind,
            "removeRule" | "setRule" | "shiftRule" | "ruleCheck" | "ruleRanges" | "addSheet"
        ) {
            return false;
        }
        let Some(sheet) = step["sheet"].as_u64().and_then(|sheet| u32::try_from(sheet).ok()) else {
            return false;
        };
        let count = self.model().workbook.worksheets.len();
        if sheet as usize >= count {
            return true;
        }
        !matches!(kind, "width" | "height" | "freeze") && self.data_sheet_name(sheet).is_some()
    }

    /// Keep, for the undo of row `seq`, the places of its edit's ops it passed by whole ([`Room::undo_row`]).
    pub fn record_skipped(&mut self, seq: i64, parts: Vec<usize>) {
        if parts.is_empty() {
            self.skipped.remove(&seq);
        } else {
            self.skipped.insert(seq, parts);
        }
    }

    /// The log of a scratch room, its one person's and their agent's.
    #[must_use]
    pub fn own_log(&self) -> &[LogRow] {
        &self.own_log
    }

    /// Take back one edit of `editor` in this scratch room, `kept` of it ([`Room::kept_undo`]), then evaluate: what is left as
    /// it is, in words.
    ///
    /// # Errors
    ///
    /// As [`Room::steps_back`]; fenced ([`Self::check_live`]) nothing is applied.
    pub fn take_back_own(&mut self, editor: &str, kept: &Json) -> Result<Vec<String>, Error> {
        self.check_live()?;
        let seq = kept["seq"].as_i64().unwrap_or(0);
        let from = self.own_log.partition_point(|row| row.seq < seq);
        let earlier = |target: i64| self.own_log.iter().find(|row| row.seq == target).cloned();
        let back = self.steps_back(kept, editor, &self.own_log[from..], &earlier)?;
        self.model.pause_evaluation();
        let left = match back {
            Back::Whole => self.undo_row(seq).map(|_| {
                let by = self.push_own(editor, log::UNDO, Vec::new(), Some(seq));
                self.mark_own(seq, by);
                Vec::new()
            }),
            Back::Steps(steps, left) => {
                if !steps.is_empty() {
                    self.set_back(&steps);
                    let by = self.push_own(editor, log::TAKE_BACK, steps, Some(seq));
                    if left.is_empty() {
                        self.mark_own(seq, by);
                    }
                }
                Ok(left)
            }
        };
        self.evaluate();
        left
    }

    /// The ops of an edit a redo of the undo of row `undo` applies again: those the undo did not pass by whole.
    #[must_use]
    pub fn redone_ops(&self, undo: i64, ops: Vec<Json>) -> Vec<Json> {
        match self.skipped.get(&undo) {
            Some(parts) => ops
                .into_iter()
                .enumerate()
                .filter(|(at, _)| !parts.contains(at))
                .map(|(_, op)| op)
                .collect(),
            None => ops,
        }
    }

    /// Apply a row of the document's log that another room wrote, and move to it. An edit or a redo another room
    /// applied is applied here over this room's data; a step this room refuses is logged and the rest applied.
    ///
    /// # Errors
    ///
    /// An error when the room cannot follow the log (a revert, an undo of an edit it did not apply): it is to be
    /// opened anew.
    pub fn apply_row(&mut self, row: &LogRow) -> Result<(), Error> {
        match row.kind.as_str() {
            log::EDIT | log::REDO => {
                let (_, inverse, refused) = self.apply_ops(&row.ops);
                if let Some(err) = refused {
                    tracing::warn!(room = %self.id, seq = row.seq, error = %err, "A CalcGrid room refused an edit of its document's log");
                }
                self.inverses.insert(row.seq, inverse);
            }
            log::UNDO => {
                let skipped = self.undo_row(row.target.unwrap_or(0))?;
                self.record_skipped(row.seq, skipped);
                // another's undo: its rules passed by are told to its person by their own room
                self.rules_passed = 0;
            }
            log::TAKE_BACK => self.set_back(&row.ops),
            _ => return Err(Error::new(REOPEN)),
        }
        self.seq = row.seq;
        Ok(())
    }

    /// Forget what the edits at or before `seq` took: they are in the saved version and no longer undone.
    pub fn saved_through(&mut self, seq: i64) {
        self.inverses.retain(|at, _| *at > seq);
        self.skipped.retain(|at, _| *at > seq);
    }

    /// The used rows and columns of a sheet.
    fn used(&self, sheet: u32) -> (i32, i32) {
        self.model()
            .workbook
            .worksheets
            .get(sheet as usize)
            .map_or((0, 0), |worksheet| {
                let dimension = worksheet.dimension();
                (dimension.max_row, dimension.max_column)
            })
    }

    /// A rectangle as the edits that set it again: each cell's content as typed and its style, within the sheet's used
    /// area (a cell beyond it has neither). For an edit that `writes` cells, the rectangle is first cleared of contents
    /// and formatting, so what it wrote beyond the used area goes too.
    fn snapshot(
        &self,
        sheet: u32,
        row: i32,
        column: i32,
        width: i32,
        height: i32,
        writes: bool,
    ) -> Result<Vec<Json>, Error> {
        let mut edits = Vec::new();
        if writes {
            if i64::from(width.max(1)) * i64::from(height.max(1)) > MAX_EDIT_CELLS {
                return Err(Error::new(format!("An edit changes at most {MAX_EDIT_CELLS} cells")));
            }
            for op in ["clear", "clearFormatting"] {
                edits.push(json!({"op": op, "sheet": sheet, "row": row, "column": column, "width": width.max(1), "height": height.max(1)}));
            }
        }
        let (max_row, max_column) = self.used(sheet);
        let last_row = row.saturating_add(height.max(1) - 1).min(max_row);
        let last_column = column.saturating_add(width.max(1) - 1).min(max_column);
        if last_row < row || last_column < column {
            return Ok(edits);
        }
        if i64::from(last_row - row + 1) * i64::from(last_column - column + 1) > MAX_EDIT_CELLS {
            return Err(Error::new(format!(
                "An edit changes at most {MAX_EDIT_CELLS} cells that hold something"
            )));
        }
        let mut cells = Vec::new();
        let mut styles = Vec::new();
        for at_row in row..=last_row {
            let mut contents = Vec::new();
            let mut row_styles = Vec::new();
            for at_column in column..=last_column {
                contents.push(Json::String(
                    self.model.get_cell_content(sheet, at_row, at_column).map_err(engine)?,
                ));
                // the cell's own style: not the one drawn, which takes its neighbours' facing borders too
                let style = self
                    .model()
                    .get_style_for_cell(sheet, at_row, at_column)
                    .map_err(engine)?;
                row_styles.push(serde_json::to_value(style).map_err(|err| Error::new(err.to_string()))?);
            }
            cells.push(Json::Array(contents));
            styles.push(Json::Array(row_styles));
        }
        edits.push(
            json!({"op": "restore", "sheet": sheet, "row": row, "column": column, "cells": cells, "styles": styles}),
        );
        Ok(edits)
    }

    /// Every formula of the sheets that are not data sheets, as the edits that type it again: what a deletion of rows,
    /// columns or a sheet turns into `#REF!` where it read them, set back once they are back.
    fn formulas(&self) -> Result<Vec<Json>, Error> {
        let mut edits = Vec::new();
        let mut cells: i64 = 0;
        for (index, worksheet) in self.model().workbook.worksheets.iter().enumerate() {
            let sheet = u32::try_from(index).map_err(|err| Error::new(err.to_string()))?;
            if self.data_sheet_name(sheet).is_some() {
                continue;
            }
            let dimension = worksheet.dimension();
            cells += i64::from(dimension.max_row) * i64::from(dimension.max_column);
            if cells > MAX_EDIT_CELLS {
                return Err(Error::new(format!(
                    "The sheets hold more than {MAX_EDIT_CELLS} cells: a row, column or sheet is not deleted"
                )));
            }
            for row in 1..=dimension.max_row {
                for column in 1..=dimension.max_column {
                    if let Some(formula) = self.model().get_cell_formula(sheet, row, column).map_err(engine)? {
                        edits.push(
                            json!({"op": "input", "sheet": sheet, "row": row, "column": column, "value": formula}),
                        );
                    }
                }
            }
        }
        Ok(edits)
    }

    /// Widths (`width`) or heights of a run of columns or rows as the edits that set them again, a run of equal ones
    /// as one.
    fn sizes(&self, sheet: u32, first: i32, last: i32, columns: bool) -> Result<Vec<Json>, Error> {
        if i64::from(last) - i64::from(first) >= MAX_EDIT_CELLS {
            return Err(Error::new(format!(
                "An edit changes at most {MAX_EDIT_CELLS} rows or columns"
            )));
        }
        let mut edits = Vec::new();
        let mut run: Option<(i32, i32, f64)> = None;
        let flush = |run: Option<(i32, i32, f64)>, edits: &mut Vec<Json>| {
            if let Some((from, to, size)) = run {
                edits.push(if columns {
                    json!({"op": "width", "sheet": sheet, "column": from, "columnEnd": to, "width": size})
                } else {
                    json!({"op": "height", "sheet": sheet, "row": from, "rowEnd": to, "height": size})
                });
            }
        };
        for at in first..=last {
            let size = if columns {
                self.model.get_column_width(sheet, at)
            } else {
                self.model.get_row_height(sheet, at)
            }
            .map_err(engine)?;
            run = match run {
                Some((from, _, same)) if (same - size).abs() < f64::EPSILON => Some((from, at, same)),
                other => {
                    flush(other, &mut edits);
                    Some((at, at, size))
                }
            };
        }
        flush(run, &mut edits);
        Ok(edits)
    }

    /// The edits that take `op` back, taken from the workbook before it is applied: what it changes, as typed (a
    /// formula as its text, never its value), with its styles, sizes and place.
    ///
    /// # Errors
    ///
    /// An error for an edit that changes more than [`MAX_EDIT_CELLS`] used cells, or that the engine cannot read.
    pub fn inverse(&self, op: &Json) -> Result<Vec<Json>, Error> {
        check_area(op)?;
        let int = |key: &str, default: i64| op[key].as_i64().unwrap_or(default);
        let small = |key: &str, default: i64| i32::try_from(int(key, default)).unwrap_or(i32::MAX);
        let sheet = u32::try_from(int("sheet", 0)).unwrap_or(u32::MAX);
        let (row, column) = (small("row", 1), small("column", 1));
        let (width, height) = (small("width", 1).max(1), small("height", 1).max(1));
        let sheet_count = u32::try_from(self.model().workbook.worksheets.len()).unwrap_or(0);
        Ok(match op["op"].as_str().unwrap_or_default() {
            "input" => self.snapshot(sheet, row, column, 1, 1, true)?,
            "paste" => {
                let rows = op["rows"].as_array().map(Vec::as_slice).unwrap_or_default();
                let across = rows
                    .iter()
                    .map(|cells| cells.as_array().map_or(0, Vec::len))
                    .max()
                    .unwrap_or(0);
                self.snapshot(
                    sheet,
                    row,
                    column,
                    i32::try_from(across).unwrap_or(i32::MAX),
                    i32::try_from(rows.len()).unwrap_or(i32::MAX),
                    true,
                )?
            }
            // what sets cells back as they were is an undo's alone: from a call it would write any style as it is
            "restore" => return Err(Error::new("restore is an undo's edit alone")),
            "clear" | "clearFormatting" => self.snapshot(sheet, row, column, width, height, false)?,
            "style" => {
                // what is styled beyond the used area had no style of its own
                let mut edits = vec![
                    json!({"op": "clearFormatting", "sheet": sheet, "row": row, "column": column, "width": width, "height": height}),
                ];
                edits.extend(self.snapshot(sheet, row, column, width, height, false)?);
                edits
            }
            "fill" => {
                let (top, left, bottom, right) = match op["toRow"].as_i64() {
                    Some(to_row) => {
                        let to_row = i32::try_from(to_row).unwrap_or(i32::MAX);
                        (
                            row.min(to_row),
                            column,
                            (row + height - 1).max(to_row),
                            column + width - 1,
                        )
                    }
                    None => {
                        let to_column = small("toColumn", 1);
                        (
                            row,
                            column.min(to_column),
                            row + height - 1,
                            (column + width - 1).max(to_column),
                        )
                    }
                };
                let mut edits = self.snapshot(sheet, top, left, right - left + 1, bottom - top + 1, true)?;
                // the source's merged cells are tiled into the target, over the merges there
                edits.extend(self.merges_back(sheet, top, left, bottom, right)?);
                edits
            }
            "width" => self.sizes(sheet, column, small("columnEnd", i64::from(column)), true)?,
            "height" => self.sizes(sheet, row, small("rowEnd", i64::from(row)), false)?,
            "freeze" => vec![json!({
                "op": "freeze", "sheet": sheet,
                "rows": self.model.get_frozen_rows_count(sheet).map_err(engine)?,
                "columns": self.model.get_frozen_columns_count(sheet).map_err(engine)?,
            })],
            // rows or columns inserted inside a rule's range grow it: held to the rules' bounds, as an edit of a rule is
            "insertRows" => {
                self.check_insert_rules(sheet, true, row, small("count", 1))?;
                vec![json!({"op": "deleteRows", "sheet": sheet, "row": row, "count": small("count", 1)})]
            }
            "insertColumns" => {
                self.check_insert_rules(sheet, false, column, small("count", 1))?;
                vec![json!({"op": "deleteColumns", "sheet": sheet, "column": column, "count": small("count", 1)})]
            }
            "deleteRows" => {
                let count = small("count", 1).max(1);
                let (_, max_column) = self.used(sheet);
                // the rules' ranges and formulas the deletion moves: checked before the rows come back, set after
                let rules = self.rule_ranges_back(sheet)?;
                let mut edits: Vec<Json> = rules.iter().map(|(check, _)| check.clone()).collect();
                edits.push(json!({"op": "insertRows", "sheet": sheet, "row": row, "count": count}));
                edits.extend(self.sizes(sheet, row, row + count - 1, false)?);
                edits.extend(self.snapshot(sheet, row, 1, max_column, count, false)?);
                edits.extend(self.formulas()?);
                // the merges the rows cut or held, and the conditional formats whose ranges they moved
                let last_column = i32::try_from(SHEET_COLUMNS).unwrap_or(i32::MAX);
                edits.extend(self.merges_back(sheet, row, 1, row.saturating_add(count - 1), last_column)?);
                edits.extend(rules.map(|(_, ranges)| ranges));
                edits
            }
            "deleteColumns" => {
                let count = small("count", 1).max(1);
                let (max_row, _) = self.used(sheet);
                let rules = self.rule_ranges_back(sheet)?;
                let mut edits: Vec<Json> = rules.iter().map(|(check, _)| check.clone()).collect();
                edits.push(json!({"op": "insertColumns", "sheet": sheet, "column": column, "count": count}));
                edits.extend(self.sizes(sheet, column, column + count - 1, true)?);
                edits.extend(self.snapshot(sheet, 1, column, count, max_row, false)?);
                edits.extend(self.formulas()?);
                let last_row = i32::try_from(SHEET_ROWS).unwrap_or(i32::MAX);
                edits.extend(self.merges_back(sheet, 1, column, last_row, column.saturating_add(count - 1))?);
                edits.extend(rules.map(|(_, ranges)| ranges));
                edits
            }
            "addSheet" => vec![json!({"op": "deleteSheet", "sheet": sheet_count})],
            // a sheet's rename and move are taken back on that sheet, found by the engine's id wherever others' sheets
            // put it since
            "renameSheet" => {
                let worksheet = self
                    .model()
                    .workbook
                    .worksheets
                    .get(sheet as usize)
                    .ok_or_else(|| Error::new("No such sheet"))?;
                vec![
                    json!({"op": "renameSheet", "sheet": sheet, "name": worksheet.get_name(), "sheetId": worksheet.sheet_id}),
                ]
            }
            "moveSheet" => {
                let id = self
                    .model()
                    .workbook
                    .worksheets
                    .get(sheet as usize)
                    .map(|worksheet| worksheet.sheet_id);
                vec![json!({"op": "moveSheet", "sheet": small("to", 0), "to": sheet, "sheetId": id})]
            }
            "deleteSheet" => {
                let worksheet = self
                    .model()
                    .workbook
                    .worksheets
                    .get(sheet as usize)
                    .ok_or_else(|| Error::new("No such sheet"))?;
                let name = worksheet.get_name();
                let (max_row, max_column) = self.used(sheet);
                // added again at the end, named and moved back, then filled
                let last = sheet_count.saturating_sub(1);
                let mut edits = vec![
                    json!({"op": "addSheet"}),
                    // the sheet the undo adds, wherever it lands (another may have added one since)
                    json!({"op": "renameSheet", "sheet": last, "name": name, "added": true}),
                    json!({"op": "moveSheet", "sheet": last, "to": sheet, "added": true}),
                ];
                edits.extend(self.sizes(sheet, 1, max_column.max(1), true)?);
                edits.extend(self.sizes(sheet, 1, max_row.max(1), false)?);
                edits.extend(self.snapshot(sheet, 1, 1, max_column, max_row, false)?);
                edits.extend(self.formulas()?);
                edits.push(json!({
                    "op": "freeze", "sheet": sheet,
                    "rows": self.model.get_frozen_rows_count(sheet).map_err(engine)?,
                    "columns": self.model.get_frozen_columns_count(sheet).map_err(engine)?,
                }));
                if self.has_merges(sheet) {
                    let (last_row, last_column) = (
                        i32::try_from(SHEET_ROWS).unwrap_or(i32::MAX),
                        i32::try_from(SHEET_COLUMNS).unwrap_or(i32::MAX),
                    );
                    edits.extend(self.merges_back(sheet, 1, 1, last_row, last_column)?);
                }
                edits.extend(self.rules_put_back(sheet)?);
                edits
            }
            "charts" => vec![json!({"op": "charts", "charts": self.charts})],
            "border" => self.border_inverse(op, sheet)?,
            "merge" => self.merge_inverse(op, sheet)?,
            "unmerge" => self.unmerge_inverse(op, sheet)?,
            kind if rules::RULE_EDITS.contains(&kind) || rules::RULE_UNDO_EDITS.contains(&kind) => {
                self.rule_inverse(op, kind, sheet)?
            }
            // refused when it is applied
            _ => Vec::new(),
        })
    }

    fn apply(&mut self, op: &Json) -> Result<(), Error> {
        check_area(op)?;
        let int = |key: &str, default: i64| op[key].as_i64().unwrap_or(default);
        let small = |key: &str, default: i64| i32::try_from(int(key, default)).unwrap_or(i32::MAX);
        let sheet = u32::try_from(int("sheet", 0)).unwrap_or(u32::MAX);
        let text = |key: &str| match &op[key] {
            Json::String(text) => text.clone(),
            Json::Null => String::new(),
            other => other.to_string(),
        };
        let area = || moqui_core::workbook::ironcalc::base::expressions::types::Area {
            sheet,
            row: small("row", 1),
            column: small("column", 1),
            width: small("width", 1).max(1),
            height: small("height", 1).max(1),
        };
        let kind = op["op"].as_str().unwrap_or_default();
        if !VALUE_EDITS.contains(&kind) {
            self.values_only = false;
        }
        // what changes a sheet's cells, rows, columns, place or name is not done to a data sheet
        let protects = matches!(
            kind,
            "input"
                | "paste"
                | "clear"
                | "clearFormatting"
                | "restore"
                | "style"
                | "fill"
                | "border"
                | "merge"
                | "unmerge"
                | "insertRows"
                | "deleteRows"
                | "insertColumns"
                | "deleteColumns"
                | "renameSheet"
                | "moveSheet"
                | "deleteSheet"
        );
        if protects {
            if let Some(name) = self.data_sheet_name(sheet) {
                return Err(Error::new(format!(
                    "{name} is a data sheet: its rows come from the database and are not edited"
                )));
            }
        }
        // a rule's range is cells, which other scopes' rooms (other row counts) and a refresh would not follow
        // (an undo's steps but putRule find their rule by id, on whichever sheet it now is)
        if rules::RULE_EDITS.contains(&kind) || kind == "putRule" {
            if let Some(name) = self.data_sheet_name(sheet) {
                return Err(Error::new(format!(
                    "{name} is a data sheet: conditional formats go on a sheet beside it"
                )));
            }
        }
        // nor is another sheet named like one, which a reader would take for it and the next open renames (upload.rs)
        if kind == "renameSheet" {
            let wanted = text("name");
            if let Some(data) = self
                .data_sheets
                .iter()
                .find(|data| crate::upload::same(&data.name, &wanted))
            {
                return Err(Error::new(format!(
                    "{} is a data sheet's name; choose another",
                    data.name
                )));
            }
        }
        let applied = match kind {
            "input" => self
                .model
                .set_user_input(sheet, small("row", 1), small("column", 1), &text("value")),
            "paste" => {
                let (top, left) = (small("row", 1), small("column", 1));
                let rows = op["rows"].as_array().map(Vec::as_slice).unwrap_or_default();
                if rows.len() > MAX_PASTE_ROWS {
                    return Err(Error::new(format!("A paste has at most {MAX_PASTE_ROWS} rows")));
                }
                rows.iter().enumerate().try_for_each(|(r, cells)| {
                    cells
                        .as_array()
                        .map(Vec::as_slice)
                        .unwrap_or_default()
                        .iter()
                        .enumerate()
                        .try_for_each(|(c, cell)| {
                            let value = match cell {
                                Json::String(text) => text.clone(),
                                Json::Null => String::new(),
                                other => other.to_string(),
                            };
                            let (row, column) = (
                                top + i32::try_from(r).unwrap_or(i32::MAX),
                                left + i32::try_from(c).unwrap_or(i32::MAX),
                            );
                            self.model.set_user_input(sheet, row, column, &value)
                        })
                })
            }
            "restore" => self.restore(sheet, small("row", 1), small("column", 1), op),
            "clear" => self.model.range_clear_contents(&area()),
            "clearFormatting" => self.model.range_clear_formatting(&area()),
            "style" => self.model.update_range_style(&area(), &text("path"), &text("value")),
            // the source's merges are tiled into the target: held to a sheet's bound first
            "fill" => match self.check_fill_merges(op, sheet).map(|()| op["toRow"].as_i64()) {
                Err(refused) => Err(refused),
                Ok(Some(to_row)) => self
                    .model
                    .auto_fill_rows(&area(), i32::try_from(to_row).unwrap_or(i32::MAX)),
                Ok(None) => self.model.auto_fill_columns(&area(), small("toColumn", 1)),
            },
            "width" => {
                let column = small("column", 1);
                self.model.set_columns_width(
                    sheet,
                    column,
                    small("columnEnd", i64::from(column)),
                    // a data sheet's column is not hidden, nor its next ones pushed away, by its width (upload.rs)
                    self.data_size(sheet, op["width"].as_f64().unwrap_or(90.0), true),
                )
            }
            "height" => {
                let row = small("row", 1);
                self.model.set_rows_height(
                    sheet,
                    row,
                    small("rowEnd", i64::from(row)),
                    self.data_size(sheet, op["height"].as_f64().unwrap_or(25.0), false),
                )
            }
            "freeze" => self
                .model
                .set_frozen_rows_count(sheet, small("rows", 0))
                .and_then(|()| self.model.set_frozen_columns_count(sheet, small("columns", 0))),
            "insertRows" => self.model.insert_rows(sheet, small("row", 1), small("count", 1)),
            "deleteRows" => self.model.delete_rows(sheet, small("row", 1), small("count", 1)),
            "insertColumns" => self.model.insert_columns(sheet, small("column", 1), small("count", 1)),
            "deleteColumns" => self.model.delete_columns(sheet, small("column", 1), small("count", 1)),
            "addSheet" => self.model.new_sheet(),
            "renameSheet" => self.model.rename_sheet(sheet, &text("name")),
            "moveSheet" => self
                .model
                .move_sheet(sheet, u32::try_from(int("to", 0)).unwrap_or(u32::MAX)),
            "deleteSheet" => self.model.delete_sheet(sheet),
            "charts" => {
                let charts = op["charts"].as_array().cloned().unwrap_or_default();
                crate::charts::check_count(&charts).map(|()| self.charts = charts)
            }
            "border" => self.apply_border(op, sheet),
            "merge" => self.apply_merge(op, sheet, true),
            "unmerge" => self.apply_merge(op, sheet, false),
            kind if rules::RULE_EDITS.contains(&kind) || rules::RULE_UNDO_EDITS.contains(&kind) => {
                self.apply_rule(op, kind, sheet)
            }
            "undo" | "redo" => Err(format!("{kind} is an edit of its own")),
            other => Err(format!("{other:?} is not an edit")),
        }
        .map_err(engine);
        if applied.is_ok() {
            self.track_sheets(kind, op);
        }
        self.sync_rule_ids();
        applied
    }

    /// A width or height edit's pixels, held to a data sheet's bounds (upload.rs `data_size`), as they are on others.
    fn data_size(&self, sheet: u32, pixels: f64, width: bool) -> f64 {
        use crate::upload::{data_size, MAX_DATA_HEIGHT, MAX_DATA_WIDTH, MIN_DATA_HEIGHT, MIN_DATA_WIDTH};
        let (min, max, fallback) = if width {
            (MIN_DATA_WIDTH, MAX_DATA_WIDTH, 90.0)
        } else {
            (MIN_DATA_HEIGHT, MAX_DATA_HEIGHT, 25.0)
        };
        if self.data_sheet_name(sheet).is_some() {
            data_size(pixels, min, max, fallback)
        } else {
            pixels
        }
    }

    /// A `restore` edit: each cell set as typed (an empty one cleared), then each cell's style.
    fn restore(&mut self, sheet: u32, row: i32, column: i32, op: &Json) -> Result<(), String> {
        use moqui_core::workbook::ironcalc::base::expressions::types::Area;
        use moqui_core::workbook::ironcalc::base::types::Style;
        let cells = op["cells"].as_array().map(Vec::as_slice).unwrap_or_default();
        for (r, contents) in cells.iter().enumerate() {
            let at_row = row + i32::try_from(r).map_err(|err| err.to_string())?;
            for (c, content) in contents
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default()
                .iter()
                .enumerate()
            {
                let at_column = column + i32::try_from(c).map_err(|err| err.to_string())?;
                match content.as_str().unwrap_or_default() {
                    "" => self.model.range_clear_contents(&Area {
                        sheet,
                        row: at_row,
                        column: at_column,
                        width: 1,
                        height: 1,
                    })?,
                    typed => self.model.set_user_input(sheet, at_row, at_column, typed)?,
                }
            }
        }
        let styles: Vec<Vec<Style>> = serde_json::from_value(op["styles"].clone()).unwrap_or_default();
        let width = styles.first().map_or(0, Vec::len);
        if width > 0 && styles.iter().all(|row_styles| row_styles.len() == width) {
            let last_row = row + i32::try_from(styles.len()).map_err(|err| err.to_string())? - 1;
            let last_column = column + i32::try_from(width).map_err(|err| err.to_string())? - 1;
            self.model.set_selected_sheet(sheet)?;
            self.model.set_selected_cell(row, column)?;
            self.model.set_selected_range(row, column, last_row, last_column)?;
            self.model.on_paste_styles(&styles)?;
        }
        Ok(())
    }

    /// When the data sheets were last read.
    #[must_use]
    pub fn filled_at(&self) -> Instant {
        self.filled_at
    }

    /// How long ago the data sheets were last read.
    #[must_use]
    pub fn data_age(&self) -> Duration {
        self.filled_at.elapsed()
    }

    /// A range as a table for a report: its first row the columns' names, each row below a record. Every value is as
    /// the cell holds it (a number, a text, a boolean, or null), at most `max_rows` rows. Rows and columns past what the
    /// sheet uses are left out, so a range may name more than there is (`Summary!A1:Z1000`). A column of numbers shown
    /// in a number format has its texts ([`number_config`]), which a panel shows.
    ///
    /// # Errors
    ///
    /// Returns an error for a text that is not a range of the workbook, and for more than [`MAX_FRAME_CELLS`] cells.
    pub fn frame(&self, reference: &str, max_rows: usize) -> Result<Json, Error> {
        use moqui_core::workbook::ironcalc::base::cell::CellValue;
        let model = self.model();
        let area = parse_area(model, reference)?;
        let value = |row: i32, column: i32| match model.get_cell_value_by_index(area.sheet, row, column) {
            Ok(CellValue::Number(number)) => json!(number),
            Ok(CellValue::String(text)) => Json::String(text),
            Ok(CellValue::Boolean(flag)) => Json::Bool(flag),
            _ => Json::Null,
        };
        let (used_rows, used_columns) = self.used(area.sheet);
        let last_row = area
            .last_row
            .min(area.row.saturating_add(i32::try_from(max_rows).unwrap_or(i32::MAX)))
            .min(used_rows)
            .max(area.row);
        // the first column stays, so a range where nothing is yet is a table too
        let last_column = area.last_column.min(used_columns).max(area.column);
        if i64::from(last_row - area.row) * i64::from(last_column - area.column + 1) > MAX_FRAME_CELLS {
            return Err(Error::new(format!(
                "A range read as a table has at most {MAX_FRAME_CELLS} cells: name fewer columns or rows"
            )));
        }
        let mut fields = Vec::new();
        for column in area.column..=last_column {
            let name = model
                .get_formatted_cell_value(area.sheet, area.row, column)
                .ok()
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| format!("Column {}", column - area.column + 1));
            let values: Vec<Json> = ((area.row + 1)..=last_row).map(|row| value(row, column)).collect();
            let number =
                values.iter().any(Json::is_number) && values.iter().all(|value| value.is_number() || value.is_null());
            let config = if number {
                number_config(model, area.sheet, column, area.row + 1, &values)
            } else {
                serde_json::Map::new()
            };
            let mut field = json!({"name": name, "type": if number { "number" } else { "string" }, "values": values});
            if !config.is_empty() {
                field["config"] = Json::Object(config);
            }
            fields.push(field);
        }
        Ok(json!({ "fields": fields }))
    }

    /// The sheets as a view lays them out ([`fill::layout`]), each with its merged cells (`merges`, at most
    /// [`MAX_VIEW_MERGES`]) and the rules of its conditional formats (`rules`, [`Room::rules_view`]).
    #[must_use]
    pub fn layout(&self) -> Json {
        let mut layout = fill::layout(self.model(), &self.data_rows);
        if let Some(sheets) = layout.as_array_mut() {
            for (index, sheet) in sheets.iter_mut().enumerate() {
                let Ok(index) = u32::try_from(index) else { continue };
                let (last_row, last_column) = (
                    i32::try_from(SHEET_ROWS).unwrap_or(i32::MAX),
                    i32::try_from(SHEET_COLUMNS).unwrap_or(i32::MAX),
                );
                sheet["merges"] = Json::Array(self.merges_of(index, 1, 1, last_row, last_column));
                sheet["rules"] = Json::Array(self.rules_view(index));
            }
        }
        layout
    }

    /// A rectangle of cells as JSON, the engine's block: the distinct styles, a style index for each cell, the texts
    /// of the cells that have one, and the fills as runs; and the merged cells that meet it (`merges`, each its anchor's
    /// `row` and `column`, `width` and `height`), which a view draws as one box over the rows it has.
    ///
    /// # Errors
    ///
    /// Returns an error for a rectangle outside the sheet or over [`MAX_BLOCK_CELLS`].
    pub fn block(&self, sheet: u32, row: i32, column: i32, width: i32, height: i32) -> Result<String, Error> {
        if i64::from(width) * i64::from(height) > MAX_BLOCK_CELLS {
            return Err(Error::new(format!("A viewport has at most {MAX_BLOCK_CELLS} cells")));
        }
        let block = self
            .model
            .get_cells_block(sheet, row, column, width, height)
            .map_err(|message| Error::new(format!("Spreadsheet engine: {message}")))?;
        let mut block = serde_json::to_value(&block).map_err(|err| Error::new(err.to_string()))?;
        block["merges"] = Json::Array(self.merges_of(
            sheet,
            row,
            column,
            row.saturating_add(height - 1),
            column.saturating_add(width - 1),
        ));
        serde_json::to_string(&block).map_err(|err| Error::new(err.to_string()))
    }

    /// The document's charts with the values of the ranges they name, for a view to draw: each chart as it is kept
    /// (`title`, `type`, `categories`, `series` of `name` and `values`) with `labels` and each series' `data`, the first
    /// [`MAX_RANGE_POINTS`] cells of each range. A chart whose range does not read is given with its `error`, and so is
    /// one whose ranges are past what is left of the document's [`MAX_DOCUMENT_POINTS`].
    #[must_use]
    pub fn charts(&self) -> Json {
        let model = self.model();
        let cells = |reference: &str| -> Result<Vec<(u32, i32, i32)>, Error> {
            let area = parse_area(model, reference)?;
            let mut cells = Vec::new();
            for row in area.row..=area.last_row {
                for column in area.column..=area.last_column {
                    if cells.len() >= MAX_RANGE_POINTS {
                        return Ok(cells);
                    }
                    cells.push((area.sheet, row, column));
                }
            }
            Ok(cells)
        };
        let mut left = MAX_DOCUMENT_POINTS;
        let resolved: Vec<Json> = self
            .charts
            .iter()
            .map(|chart| {
                let mut out = chart.clone();
                let mut read = || -> Result<(Json, Json), Error> {
                    let points = crate::charts::points(model, chart);
                    if points > left {
                        return Err(Error::new(format!(
                            "The charts of a document draw at most {MAX_DOCUMENT_POINTS} points in all"
                        )));
                    }
                    left -= points;
                    let labels: Vec<Json> = match chart["categories"].as_str().filter(|text| !text.is_empty()) {
                        Some(reference) => cells(reference)?
                            .into_iter()
                            .map(|(sheet, row, column)| {
                                Json::String(model.get_formatted_cell_value(sheet, row, column).unwrap_or_default())
                            })
                            .collect(),
                        None => Vec::new(),
                    };
                    let mut series = Vec::new();
                    for one in chart["series"].as_array().map(Vec::as_slice).unwrap_or_default() {
                        let reference = one["values"].as_str().unwrap_or_default();
                        let data: Vec<Json> = cells(reference)?
                            .into_iter()
                            .map(
                                |(sheet, row, column)| match model.get_cell_value_by_index(sheet, row, column) {
                                    Ok(moqui_core::workbook::ironcalc::base::cell::CellValue::Number(number)) => {
                                        json!(number)
                                    }
                                    _ => Json::Null,
                                },
                            )
                            .collect();
                        series.push(json!({"name": one["name"], "values": reference, "data": data}));
                    }
                    Ok((Json::Array(labels), Json::Array(series)))
                };
                match read() {
                    Ok((labels, series)) => {
                        out["labels"] = labels;
                        out["series"] = series;
                    }
                    Err(err) => out["error"] = Json::String(err.message().to_string()),
                }
                out
            })
            .collect();
        Json::Array(resolved)
    }
}

/// A room as its callers hold it.
pub type SharedRoom = Arc<Mutex<Room>>;
/// When a member last used a room, and when their scope was last found the room's.
#[derive(Clone, Copy)]
struct Member {
    used: Instant,
    scope_checked: Instant,
}

impl Member {
    fn now() -> Self {
        Self {
            used: Instant::now(),
            scope_checked: Instant::now(),
        }
    }
}

/// Who has a room open, kept beside the room under a lock of its own.
type Members = Arc<Mutex<HashMap<String, Member>>>;
/// An open room in the map, with what the map reads of it: its members and what it is. The map's calls take these and
/// never the room's own lock, so a room's work (an edit, a fill) holds up only its own callers (SEC-TLS-93).
struct Held {
    room: SharedRoom,
    members: Members,
    shared: bool,
    definition_id: Option<String>,
    profile_id: Option<String>,
}

impl Held {
    fn of(room: Room) -> Self {
        Self {
            members: Arc::clone(&room.members),
            shared: room.shared,
            definition_id: room.definition_id.clone(),
            profile_id: room.profile_id.clone(),
            room: Arc::new(Mutex::new(room)),
        }
    }
}

/// The rooms by id.
type RoomMap = HashMap<String, Held>;

/// An answer of [`Room::apply_row`] that means the room cannot follow its document's log and is opened anew.
pub const REOPEN: &str = "The document was reverted or changed elsewhere; open it again";
const NOTHING_TO_UNDO: &str = "Nothing of yours to undo";
const NOTHING_TO_REDO: &str = "Nothing of yours to redo";

/// Refuse an edit over an area ([`AREA_EDITS`]) of more than [`MAX_EDIT_CELLS`] cells, or one outside the sheet: the
/// engine walks each cell of it (a `clear` keeps each old value, a `style` makes a style for each), with the room
/// locked, so an area past the used cells is held to the same bound as one that writes them (SEC-TLS-93).
fn check_area(op: &Json) -> Result<(), Error> {
    if !op["op"].as_str().is_some_and(|kind| AREA_EDITS.contains(&kind)) {
        return Ok(());
    }
    check_area_of(op)
}

/// Refuse an area (`row`, `column`, `width`, `height`, and a fill's `toRow` or `toColumn`) of more than
/// [`MAX_EDIT_CELLS`] cells, or one outside the sheet.
fn check_area_of(op: &Json) -> Result<(), Error> {
    let int = |key: &str, default: i64| op[key].as_i64().unwrap_or(default);
    let (row, column) = (int("row", 1), int("column", 1));
    let (width, height) = (int("width", 1).max(1), int("height", 1).max(1));
    if width.saturating_mul(height) > MAX_EDIT_CELLS {
        return Err(Error::new(format!("An edit changes at most {MAX_EDIT_CELLS} cells")));
    }
    let to_row = op["toRow"].as_i64().unwrap_or(row);
    let to_column = op["toColumn"].as_i64().unwrap_or(column);
    let rows = |at: i64| (1..=SHEET_ROWS).contains(&at);
    let columns = |at: i64| (1..=SHEET_COLUMNS).contains(&at);
    let inside = rows(row)
        && rows(row.saturating_add(height - 1))
        && rows(to_row)
        && columns(column)
        && columns(column.saturating_add(width - 1))
        && columns(to_column);
    if !inside {
        return Err(Error::new("An edit's area is outside the sheet"));
    }
    Ok(())
}

/// The kind of `ops` when it is a lone undo or redo.
#[must_use]
pub fn single_kind(ops: &[Json]) -> Option<&str> {
    match ops {
        [op] => op["op"]
            .as_str()
            .filter(|kind| *kind == log::UNDO || *kind == log::REDO),
        _ => None,
    }
}

/// A scratch room's id: unique on this server.
fn scratch_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    format!("r{nanos:x}{:x}", ROOM_SEQ.fetch_add(1, Ordering::Relaxed))
}

/// The id of a saved document's room for the readers of one scope under one access: the same on every server.
#[must_use]
pub fn document_room_id(definition_id: &str, profile_id: Option<&str>, scope: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(format!("{definition_id}\u{1f}{}\u{1f}{scope}", profile_id.unwrap_or("")).as_bytes());
    let hex: String = digest.iter().take(16).map(|byte| format!("{byte:02x}")).collect();
    format!("d{hex}")
}

/// Goes on with a scratch room that a panic left in the middle of an edit or a calculation: its workbook is taken as
/// the edits left it, in an engine of its own, and calculated whole. Once: a room that fails in that, or again within a
/// minute of it, is one whose calculation fails each time.
///
/// # Errors
///
/// Returns the engine's error for a workbook that does not load, and one for a room that failed again; the room is then
/// as it was, and its caller closes it.
pub fn mend(room: &SharedRoom) -> Result<(), Error> {
    if !room.is_poisoned() {
        return Ok(());
    }
    let mut held = lock(room);
    if held
        .mended
        .is_some_and(|(at, whole)| !whole || at.elapsed() < MENDED_FOR)
    {
        return Err(Error::new("its calculation failed again"));
    }
    held.mended = Some((Instant::now(), false));
    tracing::error!(room = %held.id, "The calculation of a CalcGrid room failed; its workbook is loaded again");
    let workbook = held.model().workbook.clone();
    held.model = user_model(Model::from_workbook(workbook, "en").map_err(engine)?);
    held.sync_rule_ids();
    held.evaluate();
    held.changed = None;
    held.mended = Some((Instant::now(), true));
    room.clear_poison();
    Ok(())
}

/// The open rooms of a factory, by id, each with its members.
#[derive(Default)]
pub struct Rooms {
    rooms: Mutex<RoomMap>,
}

impl Rooms {
    /// The rooms of `factory`.
    #[must_use]
    pub fn of(factory: &ExecutionContextFactory) -> Arc<Self> {
        factory.extension(|_| Self::default())
    }

    /// Open a room for `opening`'s user: fill the data sheets, evaluate, and keep it. A saved document's room for a
    /// scope that someone opened meanwhile is joined in place of the one built.
    ///
    /// # Errors
    ///
    /// Returns the engine's error.
    pub fn open(&self, opening: Opening) -> Result<SharedRoom, Error> {
        let user_id = opening.user_id.clone();
        // built outside the lock: a fill and an evaluation take a while
        let built = Room::build(opening)?;
        let id = built.id.clone();
        let mut rooms = lock(&self.rooms);
        Self::sweep(&mut rooms);
        let room = match rooms.get(&id) {
            Some(existing) => {
                lock(&existing.members).insert(user_id.clone(), Member::now());
                Arc::clone(&existing.room)
            }
            None => {
                let held = Held::of(built);
                let room = Arc::clone(&held.room);
                rooms.insert(id.clone(), held);
                room
            }
        };
        Self::limit(&mut rooms, &user_id, &id);
        Ok(room)
    }

    /// Join the room `id` when it is open: a saved document's room for the caller's scope that another reader opened.
    #[must_use]
    pub fn join(&self, user_id: &str, id: &str) -> Option<SharedRoom> {
        let mut rooms = lock(&self.rooms);
        Self::sweep(&mut rooms);
        let held = rooms.get(id)?;
        lock(&held.members).insert(user_id.to_string(), Member::now());
        let room = Arc::clone(&held.room);
        Self::limit(&mut rooms, user_id, id);
        Some(room)
    }

    /// Drop the memberships of `user_id` beyond [`MAX_USER_ROOMS`], the one used longest ago first, never `keep`; a
    /// room with no member left is dropped. A scratch room, whose edits are nowhere else, goes after every saved document's.
    fn limit(rooms: &mut RoomMap, user_id: &str, keep: &str) {
        loop {
            let held: Vec<(String, (bool, Instant))> = rooms
                .iter()
                .filter_map(|(id, held)| {
                    lock(&held.members)
                        .get(user_id)
                        .map(|member| (id.clone(), (!held.shared, member.used)))
                })
                .collect();
            if held.len() <= MAX_USER_ROOMS {
                return;
            }
            let Some((oldest, _)) = held
                .into_iter()
                .filter(|(id, _)| id != keep)
                .min_by_key(|(_, used)| *used)
            else {
                return;
            };
            Self::leave(rooms, user_id, &oldest);
        }
    }

    fn leave(rooms: &mut RoomMap, user_id: &str, id: &str) {
        let empty = rooms.get(id).is_some_and(|held| {
            let mut members = lock(&held.members);
            members.remove(user_id);
            members.is_empty()
        });
        if empty {
            rooms.remove(id);
        }
    }

    /// Drop the members not seen for [`IDLE`], and the rooms with none left; and a saved document's room that a panic
    /// left in the middle of an edit or a calculation, which is opened anew from the document and its log. A scratch
    /// room, whose edits are nowhere else, stays and is mended ([`mend`]).
    fn sweep(rooms: &mut RoomMap) {
        rooms.retain(|id, held| {
            if held.shared && held.room.is_poisoned() {
                tracing::error!(room = %id, "A CalcGrid room whose calculation failed is closed; its document is opened anew");
                return false;
            }
            let mut members = lock(&held.members);
            members.retain(|_, member| member.used.elapsed() < IDLE);
            !members.is_empty()
        });
    }

    /// The room `id` when `user_id` has it open, marked used now. None when they do not: it was never theirs, or they
    /// left it, or it was dropped.
    #[must_use]
    pub fn get(&self, user_id: &str, id: &str) -> Option<SharedRoom> {
        let mut rooms = lock(&self.rooms);
        Self::sweep(&mut rooms);
        let held = rooms.get(id)?;
        lock(&held.members).get_mut(user_id)?.used = Instant::now();
        Some(Arc::clone(&held.room))
    }

    /// Whether `user_id` has the room `id` open, without marking it used: whether a socket's view of it is still theirs.
    #[must_use]
    pub fn has_member(&self, user_id: &str, id: &str) -> bool {
        lock(&self.rooms)
            .get(id)
            .is_some_and(|held| lock(&held.members).contains_key(user_id))
    }

    /// Whether `user_id`'s scope is to be read again for the room `id` (service.rs `room_of`): when it was last found the
    /// room's over [`SCOPE_RECHECK`] ago, or before the room's rows were last read (`filled_at`). A check that is due is
    /// marked done now; the caller leaves the room when their scope is not its.
    #[must_use]
    pub fn scope_due(&self, user_id: &str, id: &str, filled_at: Instant) -> bool {
        let rooms = lock(&self.rooms);
        let Some(held) = rooms.get(id) else {
            return false;
        };
        let mut members = lock(&held.members);
        let Some(member) = members.get_mut(user_id) else {
            return false;
        };
        let due = member.scope_checked.elapsed() >= SCOPE_RECHECK || member.scope_checked < filled_at;
        if due {
            member.scope_checked = Instant::now();
        }
        due
    }

    /// A room `user_id` has open that is the saved document `definition_id` opened under `profile_id`, marked used now:
    /// one a report reads again in place of opening the document for each panel.
    #[must_use]
    pub fn find_document(&self, user_id: &str, definition_id: &str, profile_id: Option<&str>) -> Option<SharedRoom> {
        let mut rooms = lock(&self.rooms);
        Self::sweep(&mut rooms);
        rooms
            .values()
            .filter(|held| {
                held.definition_id.as_deref() == Some(definition_id) && held.profile_id.as_deref() == profile_id
            })
            .find_map(|held| {
                let mut members = lock(&held.members);
                let member = members.get_mut(user_id)?;
                member.used = Instant::now();
                Some(Arc::clone(&held.room))
            })
    }

    /// The open rooms of the saved document `definition_id`, of every scope.
    #[must_use]
    pub fn document_rooms(&self, definition_id: &str) -> Vec<SharedRoom> {
        lock(&self.rooms)
            .values()
            .filter(|held| held.shared && held.definition_id.as_deref() == Some(definition_id))
            .map(|held| Arc::clone(&held.room))
            .collect()
    }

    /// Note that the scratch room `id` is now the saved document `definition_id`, which a report finds it by.
    pub fn set_document(&self, id: &str, definition_id: &str) {
        if let Some(held) = lock(&self.rooms).get_mut(id) {
            held.definition_id = Some(definition_id.to_string());
        }
    }

    /// Give the scratch room `id` the id of a saved document's room once it is saved: its people go on in it, as the
    /// room the document's other readers of the scope join. A room of that id already open is dropped: its document
    /// was saved over. The room's own lock is taken with the map's let go.
    pub fn make_shared(&self, id: &str, shared_id: &str, seq: i64) {
        let Some(room) = lock(&self.rooms).get(id).map(|held| Arc::clone(&held.room)) else {
            return;
        };
        let definition_id = {
            let mut held = lock(&room);
            held.id = shared_id.to_string();
            held.shared = true;
            held.seq = seq;
            held.own_log.clear();
            held.inverses.clear();
            held.skipped.clear();
            held.definition_id.clone()
        };
        let mut rooms = lock(&self.rooms);
        let Some(mut held) = rooms.remove(id) else { return };
        held.shared = true;
        held.definition_id = definition_id;
        rooms.insert(shared_id.to_string(), held);
    }

    /// Drop the room `id`, whoever has it open: it cannot follow its document's log, and is opened anew.
    pub fn drop_room(&self, id: &str) {
        lock(&self.rooms).remove(id);
    }

    /// `user_id` leaves the room `id`; it is dropped when nobody has it open.
    pub fn close(&self, user_id: &str, id: &str) {
        Self::leave(&mut lock(&self.rooms), user_id, id);
    }

    /// How many rooms are open.
    #[must_use]
    pub fn count(&self) -> usize {
        lock(&self.rooms).len()
    }
}

#[cfg(test)]
#[path = "room_tests.rs"]
mod tests;
