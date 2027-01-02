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

//! `org.moqui.calc.CalcServices`: open a CalcGrid document into a room, read its cells a viewport at a time, refresh
//! its data, save it, export it and close it (plans/archive/IronCalc-DB.md, Phase 2).
//!
//! A document is a report definition of type `calcgrid` (`org.moqui.report.ReportServices`), so its sharing, versions
//! and git sync are the definitions'. Its body is `dataSheets` (each a `name` and the data grid's spec: `source`,
//! `columns`, `sort`, `filter`), `charts`, and `overlay`, the workbook's stored form in base64: the formulas, styles
//! and sheets of the author, with no row of data ([`crate::fill::stored_form`]).
//!
//! The data sheets are read through the data grid's reader ([`moqui_tools::grid`]) as the caller, with its refusals
//! (restricted entities, password fields). A call is made one of two ways ([`Access`]). With no `profileId` it is the
//! Tools app's: it needs the Tools app, and a SQL source needs SQL, whatever calls it. With a `profileId` it is under
//! that access profile ([`crate::profile`]), which the caller must hold: only entities and views the profile offers
//! are read, with the entity filters of the profile's grant, and no SQL or file. Its authors ([`profile::may_author`])
//! make, edit and save documents, also over no data: a blank one, or a workbook file they upload. A room is read only
//! the way it was opened. A refusal is a message error and no out-parameters.

use std::collections::BTreeMap;

use base64::Engine;
use moqui_core::context::{Error, ExecutionContext};
use moqui_core::entity::{fence, EntityFacade};
use moqui_core::extension::RustServiceFn;
use moqui_core::rust_service;
use moqui_core::screen::agent_tools::{self, for_agent};
use moqui_core::service::call::{sync_checked, CallOptions};
use moqui_core::watch::names;
use moqui_core::workbook;
use moqui_lib::error::Error as LibError;
use moqui_lib::json::{from_json, to_json};
use moqui_lib::object::{is_empty, to_plain_string, Value};
use moqui_tools::audit::Actor;
use moqui_tools::grid::{self, Source};
use serde_json::{json, Value as Json};

use crate::fill::{self, CellData, SheetRows};
use crate::log;
use crate::profile::{self, Profile};
use crate::room::{DataSheet, Opening, Room, Rooms, SharedRoom, REOPEN};
use crate::together::{self, Presence};

/// The functions a formula being typed completes to, in the browser and the terminal: the engine's list is not public,
/// so these are the common ones it has.
pub const FUNCTIONS: &[&str] = &[
    "ABS",
    "AND",
    "AVERAGE",
    "AVERAGEIF",
    "AVERAGEIFS",
    "CEILING",
    "CHOOSE",
    "CONCAT",
    "CONCATENATE",
    "COUNT",
    "COUNTA",
    "COUNTBLANK",
    "COUNTIF",
    "COUNTIFS",
    "DATE",
    "DATEDIF",
    "DAY",
    "DAYS",
    "EDATE",
    "EOMONTH",
    "EXACT",
    "FILTER",
    "FIND",
    "FLOOR",
    "HLOOKUP",
    "HOUR",
    "IF",
    "IFERROR",
    "IFNA",
    "IFS",
    "INDEX",
    "INT",
    "ISBLANK",
    "ISERROR",
    "ISNUMBER",
    "ISTEXT",
    "LARGE",
    "LEFT",
    "LEN",
    "LOWER",
    "MATCH",
    "MAX",
    "MAXIFS",
    "MEDIAN",
    "MID",
    "MIN",
    "MINIFS",
    "MINUTE",
    "MOD",
    "MONTH",
    "NETWORKDAYS",
    "NOT",
    "NOW",
    "OR",
    "POWER",
    "PRODUCT",
    "PROPER",
    "RAND",
    "RANDBETWEEN",
    "RANK",
    "REPLACE",
    "RIGHT",
    "ROUND",
    "ROUNDDOWN",
    "ROUNDUP",
    "ROWS",
    "SEARCH",
    "SECOND",
    "SMALL",
    "SORT",
    "SQRT",
    "STDEV",
    "SUBSTITUTE",
    "SUBTOTAL",
    "SUM",
    "SUMIF",
    "SUMIFS",
    "SUMPRODUCT",
    "SWITCH",
    "TEXT",
    "TEXTJOIN",
    "TIME",
    "TODAY",
    "TRIM",
    "UNIQUE",
    "UPPER",
    "VALUE",
    "VLOOKUP",
    "WEEKDAY",
    "WEEKNUM",
    "XLOOKUP",
    "YEAR",
];

/// What a view gets when it opens a room: the room ([`room_out`]) and the function names it completes.
fn opened_out(facade: &EntityFacade, access: &Access, room: &Room, user_id: &str) -> BTreeMap<String, Value> {
    let mut out = room_out(facade, access, room, user_id);
    out.insert(
        "functions".to_string(),
        Value::List(FUNCTIONS.iter().map(|name| Value::string(*name)).collect()),
    );
    out
}

/// The most data rows one data sheet takes; a source with more is cut and the sheet is marked.
pub const MAX_DATA_ROWS: usize = 100_000;
/// The most edits of one `edit#CalcDocument` call.
const MAX_EDIT_OPS: usize = 2_000;
/// The most of the formulas a calculation had no time for that a room's state names; `lateCount` says how many.
const MAX_LATE_NAMED: usize = 20;
/// The largest stored overlay, in bytes.
pub const MAX_OVERLAY_BYTES: usize = 8 * 1024 * 1024;
/// The largest workbook file opened as a document.
pub(crate) const MAX_WORKBOOK_BYTES: usize = 32 * 1024 * 1024;
const DEFINITION_TYPE: &str = "calcgrid";

type Out = Result<BTreeMap<String, Value>, LibError>;

pub(crate) fn register(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    rust_service!(map, open_calc_document)?;
    rust_service!(map, get_calc_cells)?;
    rust_service!(map, refresh_calc_document)?;
    rust_service!(map, save_calc_document)?;
    rust_service!(map, export_calc_document)?;
    rust_service!(map, close_calc_document)?;
    rust_service!(map, get_calc_profiles)?;
    rust_service!(map, find_calc_entities)?;
    rust_service!(map, get_calc_frame)?;
    rust_service!(map, set_calc_profile)?;
    rust_service!(map, edit_calc_document)?;
    rust_service!(map, get_calc_cell_content)?;
    rust_service!(map, get_calc_scope)?;
    rust_service!(map, render_calc_document)?;
    rust_service!(map, revert_calc_document)?;
    rust_service!(map, get_calc_state)?;
    rust_service!(map, get_calc_ranges)?;
    rust_service!(map, get_calc_room)?;
    rust_service!(map, take_back_calc_edit)?;
    rust_service!(map, check_calc_agent_read)?;
    Ok(())
}

fn add_error(message: impl Into<String>) {
    let message = message.into();
    ExecutionContext::with_current(|ec| ec.message().add_error(message));
}

/// A caught error, recorded by its kind: a fault (a database error) unless its kind is a refusal's, so a web answer with
/// it is a 500 a client retries (MD5-5). A refusal these services decide themselves, an edit's among them, stays
/// [`add_error`].
fn add_caught(err: &(dyn std::error::Error + 'static)) {
    moqui_core::service::util::add_caught(err);
}

/// A refusal: the message as an error of the call, and no out-parameters.
fn refused(message: impl Into<String>) -> Out {
    add_error(message);
    Ok(BTreeMap::new())
}

fn text(parameters: &BTreeMap<String, Value>, key: &str) -> String {
    parameters
        .get(key)
        .filter(|value| !is_empty(value))
        .map(to_plain_string)
        .unwrap_or_default()
}

fn int(parameters: &BTreeMap<String, Value>, key: &str, default: i32) -> i32 {
    match parameters.get(key) {
        Some(Value::I32(number)) => *number,
        Some(Value::I64(number)) => i32::try_from(*number).unwrap_or(default),
        Some(value) if !is_empty(value) => to_plain_string(value).parse().unwrap_or(default),
        _ => default,
    }
}

/// Days since Excel's day zero, 1899-12-30.
fn excel_date(date: jiff::civil::Date) -> f64 {
    jiff::civil::date(1899, 12, 30)
        .until(date)
        .map_or(0.0, |span| f64::from(span.get_days()))
}

fn excel_time(time: jiff::civil::Time) -> f64 {
    (f64::from(time.hour()) * 3600.0 + f64::from(time.minute()) * 60.0 + f64::from(time.second())) / 86_400.0
}

/// A value of a grid row as a cell: typed, a time stamp in the user's time zone.
pub(crate) fn cell_data(value: &Value, zone: &jiff::tz::TimeZone) -> CellData {
    match value {
        Value::Null => CellData::Empty,
        Value::String(text) if text.is_empty() => CellData::Empty,
        Value::String(text) => CellData::Text(text.clone()),
        Value::Bool(flag) => CellData::Bool(*flag),
        Value::I32(number) => CellData::Number(f64::from(*number)),
        #[allow(clippy::cast_precision_loss)]
        Value::I64(number) => CellData::Number(*number as f64),
        Value::F64(number) => CellData::Number(*number),
        Value::Decimal(number) => {
            use moqui_lib::format::ToPrimitive;
            number
                .to_f64()
                .map_or_else(|| CellData::Text(number.to_string()), CellData::Number)
        }
        Value::Date(date) => CellData::Date(excel_date(*date)),
        Value::Time(time) => CellData::Time(excel_time(*time)),
        Value::Timestamp(stamp) => {
            let local = stamp.to_zoned_datetime(zone.clone()).datetime();
            CellData::DateTime(excel_date(local.date()) + excel_time(local.time()))
        }
        Value::Bytes(_) => CellData::Empty,
        other => CellData::Text(to_plain_string(other)),
    }
}

/// How a call reaches the data: the Tools app's own access, or an access profile the caller holds.
pub(crate) enum Access {
    Tools,
    Profile(Profile),
}

impl Access {
    /// The access of a call, from its `profileId`. None, with an error added, when the caller has neither the Tools
    /// app (no `profileId`) nor the profile named.
    pub(crate) fn of(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> Option<Self> {
        let id = text(parameters, "profileId");
        if id.is_empty() {
            return moqui_tools::service::may_view_tools().then_some(Self::Tools);
        }
        match Profile::held(facade, &id) {
            Ok(profile) => Some(Self::Profile(profile)),
            Err(err) => {
                add_caught(&err);
                None
            }
        }
    }

    pub(crate) fn profile_id(&self) -> Option<String> {
        match self {
            Self::Tools => None,
            Self::Profile(profile) => Some(profile.id.clone()),
        }
    }

    /// Whether the caller authors documents under this access ([`profile::may_author`]).
    fn authors(&self) -> bool {
        match self {
            Self::Tools => true,
            Self::Profile(profile) => profile::may_author(Some(&profile.id)),
        }
    }

    /// Whether an author ([`Access::authors`]) may change the document open in `room`, else the refusal. One who authors
    /// only under this profile changes a saved document whose data the profile offers, or one over no data that is their
    /// own: the edits of a document go to all its rooms, so a reader who authors under a profile of their own files
    /// would otherwise edit any document shared with them by opening it under that profile. A sheet that is no document
    /// yet is its one person's.
    fn may_change(&self, facade: &EntityFacade, room: &SharedRoom) -> Result<(), &'static str> {
        let (sheets, definition_id) = {
            let room = moqui_lib::sync::lock(room);
            (room.data_sheets.clone(), room.definition_id.clone())
        };
        self.may_change_document(facade, &sheets, definition_id.as_deref())
    }

    /// [`Access::may_change`] of what is open: its data sheets, and the saved document it is when it is one.
    fn may_change_document(
        &self,
        facade: &EntityFacade,
        sheets: &[DataSheet],
        definition_id: Option<&str>,
    ) -> Result<(), &'static str> {
        let Self::Profile(profile) = self else {
            return Ok(());
        };
        if profile::may_author(None) {
            return Ok(());
        }
        if !sheets.iter().all(|sheet| offers_sheet(facade, profile, sheet)) {
            return Err(OTHER_ACCESS);
        }
        match definition_id {
            Some(id) if sheets.is_empty() && !owns_definition(facade, id) => Err(OTHERS_DOCUMENT),
            _ => Ok(()),
        }
    }

    /// The access of a call that names no profile and is not a screen's: a dashboard panel, a scheduled report. It is
    /// the caller's current one ([`PROFILE_PREFERENCE`], which the CalcGrid screen sets when a profile is chosen)
    /// while they still hold it, else the Tools app's own access when they have it, else the first profile they hold.
    /// None, with nothing added, when they have none.
    pub(crate) fn current(facade: &EntityFacade) -> Option<Self> {
        let tools = || {
            moqui_core::user::permitted_own("AT_XML_SCREEN", "component://tools/screen/Tools.xml", "view")
                .unwrap_or(false)
        };
        let chosen = moqui_core::user::get_preference(PROFILE_PREFERENCE)
            .ok()
            .flatten()
            .unwrap_or_default();
        if chosen == TOOLS_ACCESS {
            if tools() {
                return Some(Self::Tools);
            }
        } else if !chosen.is_empty() {
            if let Ok(profile) = Profile::held(facade, &chosen) {
                return Some(Self::Profile(profile));
            }
        }
        if tools() {
            return Some(Self::Tools);
        }
        let first = Profile::held_ids(facade).ok()?.into_iter().next()?;
        Profile::held(facade, &first).ok().map(Self::Profile)
    }
}

/// Whether `profile` offers what `sheet` reads: the entity or view, or the search dataset. Nothing is read.
fn offers_sheet(facade: &EntityFacade, profile: &Profile, sheet: &DataSheet) -> bool {
    let source = from_json(&sheet.spec["source"]);
    if let Some(id) = crate::dataset::source_id(Some(&source)) {
        return profile.offers_dataset(&id);
    }
    match Source::parse(Some(&source), facade) {
        Ok(Source::Entity { entity_name, .. }) => moqui_core::entity::info::entity_full_name(facade, &entity_name)
            .is_some_and(|full| profile.offers(facade, &full)),
        _ => false,
    }
}

/// The user preference that keeps the access a person chose in CalcGrid: a profile's id, or [`TOOLS_ACCESS`].
pub const PROFILE_PREFERENCE: &str = "calc.profile";
/// The value of [`PROFILE_PREFERENCE`] for the Tools app's own access.
pub const TOOLS_ACCESS: &str = "tools";
/// How old a room's data may be for a report to read it without reading the sources again.
const FRAME_DATA_AGE: std::time::Duration = std::time::Duration::from_secs(60);

/// Whether a report's frame of a room with data of `age` reads the sources again. In a sim the room as it is answers: the
/// rows read there are the sim's, which do not come into a room others have open ([`Room::refresh`]).
fn frame_reads_again(age: std::time::Duration, in_sim: bool) -> bool {
    age > FRAME_DATA_AGE && !in_sim
}
/// The most rows of a range a report takes (the report engine's own limit for a service's rows).
const MAX_FRAME_ROWS: usize = 10_000;

/// What a data sheet reads: one of the data grid's sources with its sort and filter, or a search dataset's query
/// ([`crate::dataset`]).
pub(crate) enum SheetSource {
    Grid {
        source: Source,
        sort: Vec<grid::Sort>,
        filter: Vec<grid::Filter>,
    },
    Dataset {
        id: String,
        query: Json,
    },
}

/// What a data sheet reads, checked as the caller ([`sheet_access`]): the source, the columns shown (for a dataset the
/// ones the sheet names, or none: its first page's), the entity's full name when the source is an entity or view, a
/// dataset's row scope for the caller, and the profile entered while it is read.
pub(crate) struct SheetAccess {
    pub(crate) source: SheetSource,
    pub(crate) columns: Vec<String>,
    pub(crate) entity: Option<String>,
    /// The fingerprint of a dataset's row filter for the caller ([`crate::dataset::row_scope`]).
    pub(crate) row_scope: Option<String>,
    pub(crate) _entered: Option<profile::Entered>,
}

/// The columns a sheet's spec names, in order.
pub(crate) fn requested_columns(columns: Option<Value>) -> Vec<String> {
    match columns {
        Some(Value::List(names)) => names
            .iter()
            .map(to_plain_string)
            .filter(|name| !name.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

/// Whether the caller may read `sheet` under `access`, and what it reads: every check [`read_sheet`] makes before it
/// reads a row. Under a profile the source is an entity or view the profile offers, and the profile stays entered
/// while the answer is held, so finds made meanwhile get the entity filters of the profile's grant.
pub(crate) fn sheet_access(facade: &EntityFacade, sheet: &DataSheet, access: &Access) -> Result<SheetAccess, String> {
    let spec = from_json(&sheet.spec);
    let part = |key: &str| match &spec {
        Value::Map(map) => map.get(key).cloned(),
        _ => None,
    };
    if let Some(id) = crate::dataset::source_id(part("source").as_ref()) {
        return crate::dataset::sheet_access(facade, sheet, access, &id, &spec);
    }
    let source = Source::parse(part("source").as_ref(), facade).map_err(|refusal| refusal.0)?;
    let entity = match &source {
        Source::Entity { entity_name, .. } => moqui_core::entity::info::entity_full_name(facade, entity_name),
        _ => None,
    };
    let entered = match access {
        Access::Tools => {
            let allowed = if source.is_sql() {
                moqui_tools::sql_service::may_run_sql()
            } else {
                moqui_tools::service::may_view_tools()
            };
            if !allowed {
                return Err(format!("The source of {} is not available", sheet.name));
            }
            None
        }
        Access::Profile(profile) => {
            let not_available = || format!("{}: Not available", sheet.name);
            let full = entity.clone().ok_or_else(not_available)?;
            if !profile.offers(facade, &full) {
                tracing::info!(profile = %profile.id, entity = %full, "Refused an entity a CalcGrid profile does not offer");
                return Err(not_available());
            }
            let entered = profile.enter().map_err(|_| not_available())?;
            profile.check_scoped(facade, &full).map_err(|_| not_available())?;
            Some(entered)
        }
    };
    let requested = requested_columns(part("columns"));
    let sort = grid::parse_sort(part("sort").as_ref());
    let filter = grid::parse_filter(part("filter").as_ref());
    let actor = Actor::current();
    let columns: Vec<String> = grid::columns(facade, &source, &requested, &actor)
        .map_err(|refusal| refusal.0)?
        .columns
        .into_iter()
        .filter(|column| !column.encrypted && column.kind != "binary")
        .map(|column| column.name)
        .collect();
    if columns.is_empty() {
        return Err(format!("The source of {} has no column to show", sheet.name));
    }
    Ok(SheetAccess {
        source: SheetSource::Grid { source, sort, filter },
        columns,
        entity,
        row_scope: None,
        _entered: entered,
    })
}

/// The rows of a data sheet, read through the data grid's reader as the caller in one pass ([`grid::each_row`]: an
/// entity through the find's cursor, SQL as one capped query), up to [`MAX_DATA_ROWS`], after the checks of
/// [`sheet_access`]. One row more is asked for, to tell a source that has more (the sheet is then marked).
fn read_sheet(facade: &EntityFacade, sheet: &DataSheet, access: &Access) -> Result<SheetRows, String> {
    let checked = sheet_access(facade, sheet, access)?;
    let (source, sort, filter) = match &checked.source {
        SheetSource::Grid { source, sort, filter } => (source, sort, filter),
        SheetSource::Dataset { id, query } => {
            let read = crate::dataset::read(id, query, &checked.columns, MAX_DATA_ROWS + 1)?;
            let (columns, mut rows) = (read.columns, read.rows);
            if columns.is_empty() {
                return Err(format!("The source of {} has no column to show", sheet.name));
            }
            if read.cut {
                let message = format!(
                    "{}: only the first {} rows could be read; read it again later",
                    sheet.name,
                    rows.len()
                );
                ExecutionContext::with_current(|ec| ec.message().add_message_typed(message, "warning"));
            }
            let truncated = read.cut || rows.len() > MAX_DATA_ROWS;
            rows.truncate(MAX_DATA_ROWS);
            return Ok(SheetRows {
                name: sheet.name.clone(),
                columns,
                rows,
                truncated,
            });
        }
    };
    let columns = &checked.columns;
    let actor = Actor::current();
    let zone = moqui_core::l10n::time_zone();
    let mut rows: Vec<Vec<CellData>> = Vec::new();
    grid::each_row(
        facade,
        source,
        columns,
        sort,
        filter,
        MAX_DATA_ROWS + 1,
        &actor,
        |map| {
            rows.push(
                columns
                    .iter()
                    .map(|name| map.get(name).map_or(CellData::Empty, |value| cell_data(value, &zone)))
                    .collect(),
            );
        },
    )
    .map_err(|refusal| refusal.0)?;
    let truncated = rows.len() > MAX_DATA_ROWS;
    rows.truncate(MAX_DATA_ROWS);
    Ok(SheetRows {
        name: sheet.name.clone(),
        columns: checked.columns.clone(),
        rows,
        truncated,
    })
}

/// A new document's data sheets with a dataset sheet's columns kept in its spec, as its first read found them (the
/// dataset's declared fields, or its first page's) when it named none: its later reads, the saved document and every
/// room of it then have the same columns, whatever documents a window holds, so the overlay's formulas over them hold. A
/// sheet that did not read (its one "Not available" column) keeps none.
fn keep_dataset_columns(sheets: Vec<DataSheet>, rows: &[SheetRows]) -> Vec<DataSheet> {
    sheets
        .into_iter()
        .zip(rows)
        .map(|(mut sheet, read)| {
            let dataset = sheet.spec["source"]["type"] == "dataset";
            let named = sheet.spec["columns"]
                .as_array()
                .is_some_and(|columns| !columns.is_empty());
            let unavailable = read.rows.is_empty() && read.columns == ["Not available"];
            if dataset && !named && !unavailable && !read.columns.is_empty() {
                sheet.spec["columns"] = json!(read.columns);
            }
            sheet
        })
        .collect()
}

/// The rows of each data sheet. With `lenient` (a saved document, whose reader may hold less than its author) a sheet
/// that does not read is given as one cell saying so, and the others are read; otherwise the first refusal is the
/// answer.
fn read_sheets(
    facade: &EntityFacade,
    sheets: &[DataSheet],
    access: &Access,
    lenient: bool,
) -> Result<Vec<SheetRows>, String> {
    let mut all = Vec::with_capacity(sheets.len());
    for sheet in sheets {
        match read_sheet(facade, sheet, access) {
            Ok(rows) => all.push(rows),
            Err(message) if lenient => {
                tracing::info!(sheet = %sheet.name, reason = %message, "A CalcGrid data sheet is not available to its reader");
                all.push(SheetRows {
                    name: sheet.name.clone(),
                    columns: vec!["Not available".to_string()],
                    rows: Vec::new(),
                    truncated: false,
                });
            }
            Err(message) => return Err(message),
        }
    }
    Ok(all)
}

/// A name a sheet takes, from a source's: no `[]:*?/\`, at most 31 characters.
pub(crate) fn sheet_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|ch| if "[]:*?/\\'".contains(ch) { '_' } else { ch })
        .take(31)
        .collect();
    if cleaned.trim().is_empty() {
        "Data".to_string()
    } else {
        cleaned.trim().to_string()
    }
}

/// The name of the data sheet of a new document over `spec`: an entity's short name, a file's, or Data.
fn source_sheet_name(spec: &Json) -> String {
    let source = &spec["source"];
    let name = match source["type"].as_str() {
        Some("sql") => "Data",
        Some("dataset") => source["datasetId"].as_str().unwrap_or("Data"),
        Some("file") => source["sheet"]
            .as_str()
            .filter(|sheet| !sheet.is_empty())
            .or_else(|| {
                source["location"]
                    .as_str()
                    .and_then(|location| location.rsplit('/').next())
            })
            .unwrap_or("Data"),
        _ => source["entityName"]
            .as_str()
            .and_then(|name| name.rsplit('.').next())
            .unwrap_or("Data"),
    };
    sheet_name(name)
}

fn call(name: &str, parameters: BTreeMap<String, Value>) -> Result<BTreeMap<String, Value>, Error> {
    sync_checked(name, &parameters, &CallOptions::default())
}

/// The saved document `definition_id`, as its definition: `id`, `title`, `version`, `body`.
fn read_definition(definition_id: &str) -> Result<Json, Error> {
    let mut parameters = BTreeMap::new();
    parameters.insert("definitionId".to_string(), Value::string(definition_id));
    let out = call("org.moqui.report.ReportServices.get#Definition", parameters)?;
    let definition = out.get("definition").map(to_json).unwrap_or(Json::Null);
    if definition["type"] != DEFINITION_TYPE {
        return Err(Error::new(format!("{definition_id} is not a CalcGrid document")));
    }
    Ok(definition)
}

/// Whether the saved document `definition_id` is the caller's own. One that cannot be read is not.
fn owns_definition(facade: &EntityFacade, definition_id: &str) -> bool {
    let row = facade.find("moqui.report.ReportDefinition").and_then(|find| {
        find.eq("definitionId", Value::string(definition_id))
            .disable_authz()
            .one()
    });
    match row {
        Ok(row) => {
            let owner = row.as_ref().and_then(|row| row.get("ownerUserId")).map(to_plain_string);
            owner.is_some_and(|owner| !owner.is_empty() && owner == user_id())
        }
        Err(err) => {
            tracing::error!(document = %definition_id, error = %err, "The owner of a CalcGrid document could not be read");
            false
        }
    }
}

fn data_sheets(body: &Json) -> Vec<DataSheet> {
    body["dataSheets"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(|sheet| {
            let name = sheet["name"].as_str().filter(|name| !name.is_empty())?;
            Some(DataSheet {
                name: name.to_string(),
                spec: sheet.clone(),
            })
        })
        .collect()
}

/// The refusals of a change by one who may not make it under the access the document is open under ([`Access::may_change`]).
const OTHER_ACCESS: &str = "This document is over data that this access does not offer: only its authors change it";
const OTHERS_DOCUMENT: &str = "This document belongs to someone else: under this access you change only your own";

/// The refusal to an agent of a sheet opened from a file that Assist may not open.
const KEPT_FILE: &str = "This sheet is not shared with AI: it was opened from a file that Assist may not open";

/// Whether an agent makes this call: with a tool, in a screen open for it (`agent-apps` too), or in its run.
fn agent_asks() -> bool {
    moqui_core::screen::agent_render() || moqui_core::user::withhold::agent_at_work().is_some()
}

/// The room `id` that `user_id` has open, None when they have none: how every service here finds a room by its id. To an
/// agent one that is kept from them ([`Room::kept_from_agents`]) is refused, whatever tool, transition or service asks.
fn open_room(rooms: &Rooms, user_id: &str, id: &str) -> Result<Option<SharedRoom>, &'static str> {
    match rooms.get(user_id, id) {
        Some(room) if agent_asks() && moqui_lib::sync::lock(&room).kept_from_agents => Err(KEPT_FILE),
        found => Ok(found),
    }
}

const ROOM_GONE: &str = "ROOM_GONE: this document is no longer open on the server; open it again";

/// The room of the call's `roomId`: one the caller has open, opened the way the call is made (the same profile, or
/// none), and brought up to its document's edit log ([`together::catch_up`]). A room that cannot follow its log is
/// dropped, and the view opens the document again. A saved document's room is the caller's only while it is of their
/// scope: that is read again about once a minute and after the room's rows were read again ([`Rooms::scope_due`]),
/// and a caller whose scope is no longer the room's leaves it and opens the document in theirs (SEC-TLS-94).
fn room_of(parameters: &BTreeMap<String, Value>, access: &Access, facade: &EntityFacade) -> Option<SharedRoom> {
    let user_id = moqui_core::user::current_user_id().ok().flatten()?;
    let for_agent = for_agent();
    let rooms = ExecutionContext::with_current(|ec| Rooms::of(ec.factory()))?;
    let id = text(parameters, "roomId");
    let found = match open_room(&rooms, &user_id, &id) {
        Ok(found) => found,
        Err(reason) => {
            add_error(reason);
            return None;
        }
    };
    let room = found.and_then(|room| {
        if let Err(err) = crate::room::mend(&room) {
            tracing::error!(room = %id, error = %err, "A CalcGrid room is closed: its workbook does not load");
            rooms.drop_room(&id);
            return None;
        }
        let filled_at = {
            let held = moqui_lib::sync::lock(&room);
            (held.profile_id == access.profile_id()).then(|| held.filled_at())?
        };
        Some((room, filled_at))
    });
    let Some((room, filled_at)) = room else {
        // the view opens the document again on this error
        add_error(ROOM_GONE);
        return None;
    };
    if for_agent {
        // what is turned off for agents, or holds no value there, is no reason to close the sheet its user has open
        if !in_callers_scope(facade, &room, access) || may_still_read(&room).is_err() {
            add_error(ROOM_GONE);
            return None;
        }
        let sheets = moqui_lib::sync::lock(&room).data_sheets.clone();
        if let Some(reason) = kept_from_agents(facade, &sheets) {
            add_error(reason);
            return None;
        }
    } else {
        if rooms.scope_due(&user_id, &id, filled_at) && !in_callers_scope(facade, &room, access) {
            rooms.close(&user_id, &id);
            add_error(ROOM_GONE);
            return None;
        }
        if let Err(reason) = may_still_read(&room) {
            leave_revoked(facade, &rooms, &room, &user_id, &reason);
            add_error(ROOM_GONE);
            return None;
        }
    }
    let caught = together::catch_up(facade, &mut moqui_lib::sync::lock(&room));
    if let Err(err) = caught {
        tracing::info!(room = %id, error = %err, "A CalcGrid room is opened anew");
        rooms.drop_room(&id);
        add_error(ROOM_GONE);
        return None;
    }
    Some(room)
}

/// Whether the caller may still read the saved document `room` was opened from, asked again on each call: a room is
/// opened only by one who may read its document ([`read_definition`]), and the owner's taking a share away, or a
/// member's leaving the group it was shared with, ends their editing, reading and frames of it at their next call,
/// not when they open it again (DASH-UI-008). The answer reads only the definition's owner, group and read-only flag
/// (`check#DefinitionRead`); one that cannot be had refuses. A scratch room is its one person's.
fn may_still_read(room: &SharedRoom) -> Result<(), String> {
    let Some(definition_id) = moqui_lib::sync::lock(room).definition_id.clone() else {
        return Ok(());
    };
    may_read_definition(&definition_id)
}

fn may_read_definition(definition_id: &str) -> Result<(), String> {
    let mut parameters = BTreeMap::new();
    parameters.insert("definitionId".to_string(), Value::string(definition_id));
    let out = call("org.moqui.report.ReportServices.check#DefinitionRead", parameters)
        .map_err(|err| err.message().to_string())?;
    if matches!(out.get("readable"), Some(Value::Bool(true))) {
        return Ok(());
    }
    Err(out
        .get("reason")
        .map(to_plain_string)
        .filter(|reason| !reason.is_empty())
        .unwrap_or_else(|| format!("viewer may not read definition {definition_id}")))
}

/// The caller may no longer read `room`'s document: they leave it, and the room stays open for its other members (an
/// owner of the same scope shares it). Their views are no longer told of its edits or its viewers: every server's
/// sockets of the document hear it ([`crate::log::announce`], kind `left`), and a view whose person left its room is
/// told to open the document again, which is refused.
fn leave_revoked(facade: &EntityFacade, rooms: &Rooms, room: &SharedRoom, user_id: &str, reason: &str) {
    let (id, definition_id, seq) = {
        let held = moqui_lib::sync::lock(room);
        (
            held.id.clone(),
            held.definition_id.clone().unwrap_or_default(),
            held.seq,
        )
    };
    tracing::info!(room = %id, document = %definition_id, user = user_id, reason, "A CalcGrid room is left: its document may no longer be read");
    rooms.close(user_id, &id);
    if let Some(presence) = ExecutionContext::with_current(|ec| Presence::of(ec.factory())) {
        presence.leave_user(&definition_id, user_id);
    }
    crate::log::announce(facade, &definition_id, seq, user_id, "left");
}

/// Whether `room` holds the rows of the caller's scope under `access` now: a saved document's shared room is the room of
/// one scope ([`crate::room::document_room_id`]), and its rows are read again only by a member of that scope. A
/// member whose scope changed since they joined (an active organization chosen, a time zone) reads the room's rows
/// as they were and leaves it before reading any of their own into it (SEC-TLS-94). A scratch room is its one
/// person's.
fn in_callers_scope(facade: &EntityFacade, room: &SharedRoom, access: &Access) -> bool {
    let (definition_id, room_id, sheets) = {
        let room = moqui_lib::sync::lock(room);
        match room.definition_id.clone().filter(|_| room.shared) {
            Some(definition_id) => (definition_id, room.id.clone(), room.data_sheets.clone()),
            None => return true,
        }
    };
    // the scope is read with the room unlocked: a viewport of it is answered meanwhile
    let scope = crate::scope::fingerprint(facade, &sheets, access);
    crate::room::document_room_id(&definition_id, access.profile_id().as_deref(), &scope) == room_id
}

/// Why a document over `sheets` is not an agent's to read, or None: a sheet with a field kept from AI (`ai-opt-out`), or one
/// over SQL, whose columns do not say which field they are. A formula beside such a sheet may hold its values, so the
/// whole document is kept.
fn kept_from_agents(facade: &EntityFacade, sheets: &[DataSheet]) -> Option<String> {
    sheets.iter().find_map(|sheet| {
        let spec = from_json(&sheet.spec);
        let part = |key: &str| match &spec {
            Value::Map(map) => map.get(key).cloned(),
            _ => None,
        };
        if crate::dataset::source_id(part("source").as_ref()).is_some() {
            return None;
        }
        match Source::parse(part("source").as_ref(), facade) {
            Ok(Source::Entity { entity_name, .. }) => {
                let kept = grid::kept_from_ai(facade, &entity_name, &requested_columns(part("columns")));
                (!kept.is_empty()).then(|| {
                    format!(
                        "This sheet is not shared with AI: {} has fields that are kept from it ({})",
                        sheet.name,
                        kept.join(", ")
                    )
                })
            }
            Ok(source) if source.is_sql() => Some(format!(
                "This sheet is not shared with AI: {} is read by SQL, which may hold fields that are kept from it",
                sheet.name
            )),
            _ => None,
        }
    })
}

/// Whether agents may have the saved document of `definitionId` at all ([`kept_from_agents`]): `keptReason` when not. That the
/// caller may read it is another question (`check#DefinitionRead`).
fn check_calc_agent_read(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> Out {
    let row = facade
        .find("moqui.report.ReportDefinition")?
        .eq("definitionId", Value::string(text(parameters, "definitionId")))
        .disable_authz()
        .one()?;
    let of = |field: &str| {
        let value = row.as_ref().and_then(|row| row.get(field));
        value.map(to_plain_string).unwrap_or_default()
    };
    let reason = if of("definitionType") == DEFINITION_TYPE {
        let body: Json = serde_json::from_str(&of("bodyJson")).map_err(|err| LibError::new(err.to_string()))?;
        kept_from_agents(facade, &data_sheets(&body))
    } else {
        Some("It is not a saved CalcGrid document".to_string())
    };
    let reason = reason.map(|reason| ("keptReason".to_string(), Value::string(reason)));
    Ok(reason.into_iter().collect())
}

/// The caller's user id, for the rooms and the log.
fn user_id() -> String {
    moqui_core::user::current_user_id().ok().flatten().unwrap_or_default()
}

/// What a view gets of an open room, for `user_id` under `access`: its sheets and charts, their own undo and redo, and
/// whether they may change it (`canChange`), with why not when they author here and still may not change this one
/// (`whyReadOnly`, [`Access::may_change`]).
fn room_out(facade: &EntityFacade, access: &Access, room: &Room, user_id: &str) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    let authors = access.authors();
    let changes = access.may_change_document(facade, &room.data_sheets, room.definition_id.as_deref());
    out.insert("canChange".to_string(), Value::Bool(authors && changes.is_ok()));
    if let (true, Err(refusal)) = (authors, changes) {
        let told = moqui_core::l10n::localize(refusal).unwrap_or_else(|_| refusal.to_string());
        out.insert("whyReadOnly".to_string(), Value::String(told));
    }
    out.insert("roomId".to_string(), Value::string(&room.id));
    out.insert("shared".to_string(), Value::Bool(room.shared));
    out.insert("seq".to_string(), Value::I64(room.seq));
    out.insert("unsaved".to_string(), Value::I64(together::unsaved(facade, room)));
    out.insert(
        "members".to_string(),
        Value::I64(i64::try_from(room.member_ids().len()).unwrap_or(0)),
    );
    // the page then tells Assist nothing of the sheet
    out.insert("keptFromAgents".to_string(), Value::Bool(room.kept_from_agents));
    out.insert("title".to_string(), Value::string(&room.title));
    out.insert(
        "definitionId".to_string(),
        room.definition_id.as_ref().map_or(Value::Null, Value::string),
    );
    out.insert("version".to_string(), room.version.map_or(Value::Null, Value::I64));
    out.insert("sheets".to_string(), from_json(&room.layout()));
    out.insert("charts".to_string(), from_json(&room.charts()));
    out.insert(
        "evaluateMs".to_string(),
        Value::F64((room.evaluate_ms * 10.0).round() / 10.0),
    );
    // past it an author is shown the time as a warning (calc@slow-ms)
    out.insert("slowMs".to_string(), Value::F64(crate::room::slow_ms()));
    // the formulas the last calculation had no time for (calc@max-ms): #CALC!, said in the views
    let late = room.late_cells();
    out.insert(
        "lateCount".to_string(),
        Value::I64(i64::try_from(late.len()).unwrap_or(i64::MAX)),
    );
    out.insert(
        "lateCells".to_string(),
        Value::List(late.iter().take(MAX_LATE_NAMED).map(Value::string).collect()),
    );
    out.insert(
        "maxMs".to_string(),
        crate::room::max_ms().map_or(Value::Null, |limit| {
            Value::I64(i64::try_from(limit.as_millis()).unwrap_or(i64::MAX))
        }),
    );
    out.insert(
        "memoryBytes".to_string(),
        Value::I64(i64::try_from(room.memory_bytes()).unwrap_or(i64::MAX)),
    );
    out.insert(
        "truncated".to_string(),
        Value::List(room.truncated.iter().map(Value::string).collect()),
    );
    let (can_undo, can_redo) = together::undo_state(facade, room, user_id);
    out.insert("canUndo".to_string(), Value::Bool(can_undo));
    out.insert("canRedo".to_string(), Value::Bool(can_redo));
    out.insert(
        "maxDataRows".to_string(),
        Value::I64(i64::try_from(MAX_DATA_ROWS).unwrap_or(i64::MAX)),
    );
    out
}

/// `open#CalcDocument`: a saved document (`definitionId`), a new one over a data grid source (`source`, with its
/// `columns`, `sort` and `filter`), or a workbook file (`workbookLocation`), opened into a room of the caller's.
fn open_calc_document(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> Out {
    let Some(access) = Access::of(parameters, facade) else {
        return Ok(BTreeMap::new());
    };
    let out = open_document_with(parameters, facade, access)?;
    tell_trimmed(&out);
    Ok(out)
}

/// The most things left out of a document that its author is told of by name.
const MAX_TOLD: usize = 10;

/// Tell one who may change the document that `opened` answers, as a warning, what the room has not of it
/// ([`Room::left_out`]): the document is without it once it is saved.
fn tell_trimmed(opened: &BTreeMap<String, Value>) {
    let changes = matches!(opened.get("canChange"), Some(Value::Bool(true)));
    let Some(room_id) = opened.get("roomId").and_then(Value::as_str).filter(|_| changes) else {
        return;
    };
    ExecutionContext::with_current(|ec| {
        let Some(room) = open_room(&Rooms::of(ec.factory()), &user_id(), room_id).ok().flatten() else {
            return;
        };
        let mut left_out = moqui_lib::sync::lock(&room).left_out.clone();
        if left_out.is_empty() {
            return;
        }
        if left_out.len() > MAX_TOLD {
            let more = left_out.len() - MAX_TOLD;
            left_out.truncate(MAX_TOLD);
            left_out.push(format!("{more} more"));
        }
        let message = format!(
            "Left out, past what a spreadsheet holds: {}. Saving it saves it without them.",
            left_out.join(", ")
        );
        ec.message().add_message_typed(message, "warning");
    });
}

/// The data sheet of a new document over the call's `source`, with its `columns`, `sort` and `filter`, named for the
/// source; None without a source.
fn new_data_sheet(parameters: &BTreeMap<String, Value>) -> Option<DataSheet> {
    if !parameters.get("source").is_some_and(|source| !is_empty(source)) {
        return None;
    }
    let mut spec = json!({});
    for key in ["source", "columns", "sort", "filter"] {
        if let Some(value) = parameters.get(key).filter(|value| !is_empty(value)) {
            spec[key] = to_json(value);
        }
    }
    let name = source_sheet_name(&spec);
    spec["name"] = Json::String(name.clone());
    Some(DataSheet { name, spec })
}

/// A saved document's workbook without its data, as its body stores it (`overlay`), as a room or a render opens it:
/// held to what a data sheet may be, whatever wrote the definition ([`crate::upload::saved_overlay`]).
fn saved_base(body: &Json) -> Result<moqui_core::workbook::ironcalc::base::Model<'static>, Error> {
    let base = match body["overlay"].as_str().filter(|overlay| !overlay.is_empty()) {
        Some(overlay) => {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(overlay)
                .map_err(|_| Error::new("The document's workbook is not readable"))?;
            fill::open_stored(&bytes)?
        }
        None => return fill::new_model("Sheet1"),
    };
    let names: Vec<String> = data_sheets(body).into_iter().map(|sheet| sheet.name).collect();
    crate::upload::saved_overlay(base, &names)
}

/// [`open_calc_document`] under an access already decided.
fn open_document_with(parameters: &BTreeMap<String, Value>, facade: &EntityFacade, access: Access) -> Out {
    let Some(user_id) = moqui_core::user::current_user_id().ok().flatten() else {
        return refused("Not signed in");
    };
    // a workbook uploaded with a source, prepared over its data sheet once the sheet's columns are read
    let mut uploaded = false;
    // of a workbook file, what is not in the room it opens as
    let mut file_out = BTreeMap::new();
    let definition_id = text(parameters, "definitionId");
    let workbook_location = text(parameters, "workbookLocation");
    let workbook_bytes = match parameters.get("workbookBytes") {
        Some(Value::Bytes(bytes)) if !bytes.is_empty() => Some(bytes.as_slice()),
        _ => None,
    };
    let (base, sheets, charts, title, version) = if !definition_id.is_empty() {
        let definition = match read_definition(&definition_id) {
            Ok(definition) => definition,
            Err(err) => return refused(err.message()),
        };
        let body = &definition["body"];
        let base = saved_base(body);
        // a chart saved before charts had ids is given one by its place, the same in every room of the document
        let charts = crate::charts::saved_ids(body["charts"].as_array().cloned().unwrap_or_default());
        let title = definition["title"].as_str().unwrap_or(&definition_id).to_string();
        (base, data_sheets(body), charts, title, definition["version"].as_i64())
    } else if let Some(bytes) = workbook_bytes {
        // an author's uploaded workbook: alone it is the document, over no data; with a source, the overlay of a new
        // document whose data sheet is the source, read as the caller (plans/archive/IronCalc-DB2.md CG4.4)
        let sheet = new_data_sheet(parameters);
        if !access.authors() {
            return refused("Not available");
        }
        let names: Vec<String> = sheet.iter().map(|sheet| sheet.name.clone()).collect();
        let (opened, title) = match crate::upload::open(
            bytes,
            &text(parameters, "workbookName"),
            &text(parameters, "title"),
            &names,
        ) {
            Ok(opened) => opened,
            Err(err) => return refused(err.message()),
        };
        // over a source it is prepared over the data sheet once its columns are read; alone it opens as a file does
        uploaded = sheet.is_some();
        let model = from_file(opened, &mut file_out);
        (Ok(model), sheet.into_iter().collect(), Vec::new(), title, None)
    } else if matches!(access, Access::Profile(_)) && (!workbook_location.is_empty() || !access.authors()) {
        // under a profile a new document is its author's to make, and no file is read by its location
        return refused("Not available");
    } else if !workbook_location.is_empty() {
        // from the places a file source may be read (the user's uploads, the import places), one vague refusal otherwise
        let bytes = match moqui_tools::etl::access::read_bytes(&workbook_location) {
            Ok(bytes) => bytes,
            Err(err) => return refused(err.to_string()),
        };
        if bytes.len() > MAX_WORKBOOK_BYTES {
            return refused(format!(
                "A workbook to open has at most {} MB",
                MAX_WORKBOOK_BYTES / 1024 / 1024
            ));
        }
        let name = workbook_location.rsplit('/').next().unwrap_or("Workbook").to_string();
        let model = crate::book::workbook_model(&bytes, &name).map(|opened| {
            crate::upload::tell_left_out(&opened);
            from_file(opened, &mut file_out)
        });
        (model, Vec::new(), Vec::new(), name, None)
    } else if let Some(sheet) = new_data_sheet(parameters) {
        let name = sheet.name.clone();
        let title = text(parameters, "title");
        // the data sheet is the workbook's first, with a sheet to type in beside it; the author adds more
        (
            fill::new_document(&name),
            vec![sheet],
            Vec::new(),
            if title.is_empty() { name } else { title },
            None,
        )
    } else if text(parameters, "blank") == "true" {
        // a spreadsheet over no data: one empty sheet
        let title = text(parameters, "title");
        let title = if title.is_empty() {
            "Spreadsheet".to_string()
        } else {
            title
        };
        (fill::new_model("Sheet1"), Vec::new(), Vec::new(), title, None)
    } else {
        return refused("A document needs a definitionId, a source, a workbookLocation or blank");
    };
    let base = match base {
        Ok(base) => base,
        Err(err) => return refused(err.message()),
    };
    if for_agent() {
        if let Some(reason) = kept_from_agents(facade, &sheets) {
            return refused(reason);
        }
    }
    let Some(rooms) = ExecutionContext::with_current(|ec| Rooms::of(ec.factory())) else {
        return refused("no execution context is entered");
    };
    // a saved document is open in a room for the readers of one scope: joined when someone of the scope has it open
    let shared = if definition_id.is_empty() {
        None
    } else {
        let scope = crate::scope::fingerprint(facade, &sheets, &access);
        let id = crate::room::document_room_id(&definition_id, access.profile_id().as_deref(), &scope);
        if let Some(room) = rooms.join(&user_id, &id) {
            let caught = together::catch_up(facade, &mut moqui_lib::sync::lock(&room));
            if caught.is_ok() {
                return Ok(opened_out(facade, &access, &moqui_lib::sync::lock(&room), &user_id));
            }
            rooms.drop_room(&id);
        }
        // the rows of a sim's overlay would be in the room the document's other readers join
        if facade.sim_active() {
            fence::check_live(&[("roomId", &id), ("definitionId", &definition_id)])?;
        }
        match together::opening_seq(facade, &definition_id, &user_id, version) {
            Ok(seq) => Some((id, seq)),
            Err(err) => return refused(err.message()),
        }
    };
    let rows = match read_sheets(facade, &sheets, &access, !definition_id.is_empty()) {
        Ok(rows) => rows,
        Err(message) => return refused(message),
    };
    // a new document's dataset sheets keep the columns read; a saved one's spec is as saved, which its scope and room
    // id are made of
    let sheets = if definition_id.is_empty() {
        keep_dataset_columns(sheets, &rows)
    } else {
        sheets
    };
    // an uploaded workbook over a source takes its data sheet's stub, its formulas over the data typed again, and is
    // held to what a document stores
    let base = if uploaded {
        match crate::upload::prepare_for_room(base, &rows) {
            Ok(prepared) => prepared,
            Err(err) => return refused(err.message()),
        }
    } else {
        base
    };
    let opening = Opening {
        user_id: user_id.clone(),
        shared,
        profile_id: access.profile_id(),
        // a saved document is under its own readers
        kept_from_agents: definition_id.is_empty() && text(parameters, "keptFromAgents") == "true",
        definition_id: Some(definition_id).filter(|id| !id.is_empty()),
        version,
        title,
        data_sheets: sheets,
        charts,
        base,
        rows,
    };
    let room = match rooms.open(opening) {
        Ok(room) => room,
        Err(err) => return refused(err.message()),
    };
    let mut held = moqui_lib::sync::lock(&room);
    if let Err(err) = together::catch_up(facade, &mut held) {
        let id = held.id.clone();
        drop(held);
        rooms.drop_room(&id);
        return refused(err.message());
    }
    let mut out = opened_out(facade, &access, &held, &user_id);
    out.append(&mut file_out);
    Ok(out)
}

/// The model of a workbook file, with what the file has that the model does not put in `out`: `asValues`, `leftOut` and
/// `lost` ([`Opened`](crate::book::Opened)), the texts of `lost` in the caller's language where they are translated.
fn from_file(
    opened: crate::book::Opened,
    out: &mut BTreeMap<String, Value>,
) -> moqui_core::workbook::ironcalc::base::Model<'static> {
    let lost = opened.lost.into_iter();
    let lost = lost.map(|what| Value::String(moqui_core::l10n::localize(&what).unwrap_or(what)));
    out.insert("asValues".to_string(), Value::Bool(opened.as_values));
    out.insert(
        "leftOut".to_string(),
        Value::List(opened.left_out.into_iter().map(Value::String).collect()),
    );
    out.insert("lost".to_string(), Value::List(lost.collect()));
    opened.model
}

/// `get#CalcCells`: a rectangle of a sheet's cells, as the engine's block in JSON text (`blockJson`) with the merged
/// cells that meet it (`merges`, [`Room::block`]), with the room's last edit (`seq`). With `since` at that edit the block is left out (`unchanged`): a view that polls asks so. With a
/// `client`, the view's place (`selection`: `row`, `column`, `width`, `height`) is kept for the others, and the others
/// are answered (`peers`).
fn get_calc_cells(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> Out {
    let Some(access) = Access::of(parameters, facade) else {
        return Ok(BTreeMap::new());
    };
    let Some(room) = room_of(parameters, &access, facade) else {
        return Ok(BTreeMap::new());
    };
    let room = moqui_lib::sync::lock(&room);
    let sheet = u32::try_from(int(parameters, "sheet", 0)).unwrap_or(0);
    let mut out = BTreeMap::new();
    out.insert("seq".to_string(), Value::I64(room.seq));
    let client = text(parameters, "client");
    if !client.is_empty() {
        if let Some(presence) = ExecutionContext::with_current(|ec| Presence::of(ec.factory())) {
            let key = together::presence_key(&room);
            let user = user_id();
            let selection = parameters
                .get("selection")
                .map_or(Json::Null, |selection| together::place_of(&to_json(selection)));
            // a client id that another person's view has keeps that one's place, and this view has none
            let view = together::View {
                client: &client,
                user_id: &user,
                name: &names::public(&user),
                membership: "",
            };
            let _ = presence.set(&key, &view, Some(sheet), selection);
            let peers = presence.peers(&key, &client);
            names::ask(&user, peers.iter().filter_map(|peer| peer["userId"].as_str()));
            let peers = json!({ "peers": peers });
            let peers = names::told(&user, &peers).unwrap_or(peers);
            out.insert("peers".to_string(), from_json(&peers["peers"]));
            // the view's own user, to tell its user's other clients among the peers
            out.insert("userId".to_string(), Value::String(user));
        }
    }
    let since = text(parameters, "since");
    if !since.is_empty() && since.parse::<i64>().ok() == Some(room.seq) {
        out.insert("unchanged".to_string(), Value::Bool(true));
        return Ok(out);
    }
    match room.block(
        sheet,
        int(parameters, "row", 1),
        int(parameters, "column", 1),
        int(parameters, "width", 1),
        int(parameters, "height", 1),
    ) {
        Ok(block) => {
            out.insert("blockJson".to_string(), Value::String(block));
            Ok(out)
        }
        Err(err) => refused(err.message()),
    }
}

/// `refresh#CalcDocument`: the data sheets read again as the caller, the workbook evaluated. The room's other people
/// are told: their data is the same rows, read again.
fn refresh_calc_document(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> Out {
    let Some(access) = Access::of(parameters, facade) else {
        return Ok(BTreeMap::new());
    };
    let Some(room) = room_of(parameters, &access, facade) else {
        return Ok(BTreeMap::new());
    };
    let user = user_id();
    if !in_callers_scope(facade, &room, &access) {
        // the view opens the document again, in the room of the caller's scope
        let id = moqui_lib::sync::lock(&room).id.clone();
        if let Some(rooms) = ExecutionContext::with_current(|ec| Rooms::of(ec.factory())) {
            rooms.close(&user, &id);
        }
        return refused(ROOM_GONE);
    }
    let sheets = {
        let held = moqui_lib::sync::lock(&room);
        held.check_live()?;
        held.data_sheets.clone()
    };
    // read with the room unlocked: a viewport of it is still answered meanwhile
    let rows = match read_sheets(facade, &sheets, &access, true) {
        Ok(rows) => rows,
        Err(message) => return refused(message),
    };
    let mut room = moqui_lib::sync::lock(&room);
    match room.refresh(rows) {
        Ok(()) => {
            if let Some(definition_id) = room.definition_id.as_deref().filter(|_| room.shared) {
                crate::log::announce(facade, definition_id, room.seq, &user, "refresh");
            }
            Ok(room_out(facade, &access, &room, &user))
        }
        Err(err) => refused(err.message()),
    }
}

/// The room's workbook without its data, as a document stores it, within [`MAX_OVERLAY_BYTES`].
pub(crate) fn overlay_of(room: &Room) -> Result<Vec<u8>, Error> {
    let overlay = room.stored_form()?;
    if overlay.len() > MAX_OVERLAY_BYTES {
        return Err(Error::new(format!(
            "The workbook without its data is {} MB; a document stores at most {} MB",
            overlay.len() / 1024 / 1024,
            MAX_OVERLAY_BYTES / 1024 / 1024
        )));
    }
    Ok(overlay)
}

/// Who reads a document once it is saved.
enum Share {
    /// Those who read it: the group it is shared with, if any.
    AsItIs,
    With(String),
    NoOne,
}

/// Write the room's document as the definition `id` with `save#Definition`, as a new version of `stored` when it is one
/// already: the version saved. What the room does not hold stays as it is stored (the folder, the group).
fn write_document(
    room: &Room,
    id: &str,
    title: &str,
    stored: Option<(Json, Option<i64>)>,
    share: &Share,
    note: &str,
) -> Result<Option<i64>, Error> {
    let overlay = overlay_of(room)?;
    let (mut definition, version) = stored.unwrap_or_else(|| (json!({"body": {}}), None));
    definition["id"] = json!(id);
    definition["type"] = json!(DEFINITION_TYPE);
    definition["title"] = json!(title);
    let sheets = room.data_sheets.iter().map(|sheet| sheet.spec.clone());
    definition["body"]["dataSheets"] = sheets.collect();
    definition["body"]["charts"] = json!(room.charts);
    definition["body"]["overlay"] = json!(base64::engine::general_purpose::STANDARD.encode(&overlay));
    if let Some(version) = version {
        definition["version"] = json!(version);
    }
    match share {
        Share::AsItIs => {}
        Share::With(group) => definition["userGroupId"] = json!(group),
        Share::NoOne => definition["userGroupId"] = Json::Null,
    }
    let mut call_parameters = BTreeMap::new();
    call_parameters.insert("definition".to_string(), from_json(&definition));
    call_parameters.insert("note".to_string(), Value::string(note));
    let saved = call("org.moqui.report.ReportServices.save#Definition", call_parameters)?
        .get("definition")
        .map(to_json)
        .unwrap_or(Json::Null);
    Ok(saved["version"].as_i64())
}

/// `save#CalcDocument`: the room's document saved as a report definition of type `calcgrid`. A saved document's room
/// saves that document, under its edit log's lock, at the version the log last saved. A scratch room saves a new one
/// under `definitionId` (or an id made from the title), and becomes the new document's room for the saver's scope
/// (`roomId` is its new id, `seq` the edit of the document's log it is at, which does not go on from the scratch room's
/// own: a view that kept that number would pass over the others' first edits). It is shared as it is stored, unless a
/// `userGroupId` or `makePrivate` says otherwise.
fn save_calc_document(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> Out {
    let Some(access) = Access::of(parameters, facade) else {
        return Ok(BTreeMap::new());
    };
    if !access.authors() {
        return refused("Not available");
    }
    let Some(shared_room) = room_of(parameters, &access, facade) else {
        return Ok(BTreeMap::new());
    };
    if let Err(refusal) = access.may_change(facade, &shared_room) {
        return refused(refusal);
    }
    let Some(rooms) = ExecutionContext::with_current(|ec| Rooms::of(ec.factory())) else {
        return refused("no execution context is entered");
    };
    let user = user_id();
    let given = text(parameters, "definitionId");
    let share = match text(parameters, "userGroupId") {
        group if !group.is_empty() => Share::With(group),
        _ if text(parameters, "makePrivate") == "true" => Share::NoOne,
        _ => Share::AsItIs,
    };
    let note = text(parameters, "note");
    let mut room = moqui_lib::sync::lock(&shared_room);
    // the room is marked saved, so a sim, which keeps no version, would leave it wrong
    room.check_live()?;
    let title = Some(text(parameters, "title"))
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| room.title.clone());
    let out = |id: &str, version: Option<i64>, title: &str, room_id: &str, seq: i64| {
        let mut out = BTreeMap::new();
        out.insert("definitionId".to_string(), Value::string(id));
        out.insert("version".to_string(), version.map_or(Value::Null, Value::I64));
        out.insert("title".to_string(), Value::string(title));
        out.insert("roomId".to_string(), Value::string(room_id));
        out.insert("seq".to_string(), Value::I64(seq));
        out
    };
    if room.shared {
        let id = room.definition_id.clone().unwrap_or_default();
        if !given.is_empty() && given != id {
            return refused("A document open with others is saved as itself; copy it from the list of documents");
        }
        let saved = together::save(facade, &mut room, &user, |room, version| {
            let stored = read_definition(&id)?;
            write_document(room, &id, &title, Some((stored, version)), &share, &note)
        });
        return match saved {
            Ok(version) => {
                room.title = title.clone();
                Ok(out(&id, version, &title, &room.id, room.seq))
            }
            Err(err) => {
                if err.message().contains(REOPEN) {
                    let room_id = room.id.clone();
                    drop(room);
                    rooms.drop_room(&room_id);
                    return refused(ROOM_GONE);
                }
                refused(err.message())
            }
        };
    }
    let id = if given.is_empty() {
        let slug: String = title
            .chars()
            .map(|ch| {
                if ch.is_ascii_alphanumeric() {
                    ch.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect();
        format!("calc-{}-{}", slug.trim_matches('-'), &room.id[1..room.id.len().min(9)])
    } else {
        given
    };
    let version = match write_document(&room, &id, &title, None, &share, &note) {
        Ok(version) => version,
        Err(err) => return refused(err.message()),
    };
    room.definition_id = Some(id.clone());
    room.version = version;
    room.left_out.clear();
    // what its person put in the document is its readers' from now on, as a file written from the sheet is
    room.kept_from_agents = false;
    room.title = title.clone();
    let (scratch_id, scratch_seq, sheets) = (room.id.clone(), room.seq, room.data_sheets.clone());
    drop(room);
    rooms.set_document(&scratch_id, &id);
    // the room is now the document's for the saver's scope, at the start of its log (one of a document saved over
    // begins again, and its rooms are opened anew)
    let seq = match together::begin_again(facade, &id, &user, version) {
        Ok(seq) => seq,
        Err(err) => {
            tracing::warn!(document = %id, error = %err, "A saved CalcGrid document's log did not begin; its room stays its saver's");
            return Ok(out(&id, version, &title, &scratch_id, scratch_seq));
        }
    };
    // its rows, read when it was opened, are read again in that scope first, so the readers of the scope who join it
    // find their rows (SEC-TLS-94); a room whose rows are not read again stays its saver's
    let refreshed = read_sheets(facade, &sheets, &access, true)
        .map_err(Error::new)
        .and_then(|rows| moqui_lib::sync::lock(&shared_room).refresh(rows));
    if let Err(err) = refreshed {
        tracing::warn!(document = %id, error = %err, "A saved CalcGrid document's rows were not read again; its room stays its saver's");
        return Ok(out(&id, version, &title, &scratch_id, scratch_seq));
    }
    let scope = crate::scope::fingerprint(facade, &sheets, &access);
    let shared_id = crate::room::document_room_id(&id, access.profile_id().as_deref(), &scope);
    rooms.make_shared(&scratch_id, &shared_id, seq);
    Ok(out(&id, version, &title, &shared_id, seq))
}

/// `get#CalcState`: the room's state as `open#CalcDocument` answers it, brought up to its document's log: what a view
/// reads when it is told of another's edit.
fn get_calc_state(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> Out {
    let Some(access) = Access::of(parameters, facade) else {
        return Ok(BTreeMap::new());
    };
    let Some(room) = room_of(parameters, &access, facade) else {
        return Ok(BTreeMap::new());
    };
    let held = moqui_lib::sync::lock(&room);
    Ok(room_out(facade, &access, &held, &user_id()))
}

/// `revert#CalcDocument`: discard the edits of a saved document since it was saved, everyone's: its log begins again
/// from the saved version, every room of it is opened anew, and the caller's room is answered as `open#CalcDocument`
/// answers. An author's to do.
fn revert_calc_document(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> Out {
    let Some(access) = Access::of(parameters, facade) else {
        return Ok(BTreeMap::new());
    };
    if !access.authors() {
        return refused("Not available");
    }
    let Some(room) = room_of(parameters, &access, facade) else {
        return Ok(BTreeMap::new());
    };
    if let Err(refusal) = access.may_change(facade, &room) {
        return refused(refusal);
    }
    let Some(rooms) = ExecutionContext::with_current(|ec| Rooms::of(ec.factory())) else {
        return refused("no execution context is entered");
    };
    let (definition_id, version) = {
        let held = moqui_lib::sync::lock(&room);
        held.check_live()?;
        match held.definition_id.clone().filter(|_| held.shared) {
            Some(id) => (id, held.version),
            None => return refused("Only a saved document has changes to discard"),
        }
    };
    if let Err(err) = together::begin_again(facade, &definition_id, &user_id(), version) {
        return refused(err.message());
    }
    for open in rooms.document_rooms(&definition_id) {
        let id = moqui_lib::sync::lock(&open).id.clone();
        rooms.drop_room(&id);
    }
    let mut again = BTreeMap::new();
    again.insert("definitionId".to_string(), Value::string(&definition_id));
    if let Some(profile_id) = access.profile_id() {
        again.insert("profileId".to_string(), Value::String(profile_id));
    }
    open_document_with(&again, facade, access)
}

/// `export#CalcDocument`: the workbook as it is in the room, data and calculated values, as an `.xlsx`. With the Tools
/// app's access its data sheets are any entity's, so it asks what the data grid's export does: a recent sign-in.
/// `maxBytes` refuses a larger file here, before a script is given its bytes (a script's heap holds one of 32 MB).
fn export_calc_document(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> Out {
    let Some(access) = Access::of(parameters, facade) else {
        return Ok(BTreeMap::new());
    };
    let Some(room) = room_of(parameters, &access, facade) else {
        return Ok(BTreeMap::new());
    };
    if matches!(access, Access::Tools) && !moqui_core::service::require_recent_auth() {
        return Ok(BTreeMap::new());
    }
    let room = moqui_lib::sync::lock(&room);
    let written = if room.charts.is_empty() {
        workbook::model_xlsx(room.model())
    } else {
        // the document's charts go into a copy of the workbook, on a sheet of their own
        with_charts(room.model(), &room.charts).and_then(|model| workbook::model_xlsx(&model))
    };
    let most = match parameters.get("maxBytes") {
        Some(value) if !is_empty(value) => to_plain_string(value).parse::<usize>().ok(),
        _ => None,
    };
    match written {
        Ok(bytes) if most.is_some_and(|most| bytes.len() > most) => refused(format!(
            "The spreadsheet is {} MB as a file, and at most {} MB can be saved here: download it as XLSX instead",
            bytes.len().div_ceil(1024 * 1024),
            most.unwrap_or_default() / 1024 / 1024
        )),
        Ok(bytes) => {
            let mut out = BTreeMap::new();
            out.insert("contentBytes".to_string(), Value::Bytes(bytes));
            out.insert("filename".to_string(), Value::String(file_name(&room.title, "xlsx")));
            Ok(out)
        }
        Err(err) => refused(err.message()),
    }
}

/// A copy of `model` with the document's `charts` on a sheet of their own ([`crate::charts`]).
fn with_charts(
    model: &moqui_core::workbook::ironcalc::base::Model<'_>,
    charts: &[Json],
) -> Result<moqui_core::workbook::ironcalc::base::Model<'static>, Error> {
    let mut copy = fill::open_stored(&model.to_bytes())?;
    add_charts(&mut copy, charts)?;
    Ok(copy)
}

/// Puts the document's `charts` in `model`; a chart whose ranges are not in the workbook is left out, and logged.
fn add_charts(model: &mut moqui_core::workbook::ironcalc::base::Model<'static>, charts: &[Json]) -> Result<(), Error> {
    for left_out in crate::charts::add_to_model(model, charts)? {
        tracing::info!("CalcGrid export: {left_out}");
    }
    Ok(())
}

/// `close#CalcDocument`: drop the caller's room.
fn close_calc_document(parameters: &BTreeMap<String, Value>, _facade: &EntityFacade) -> Out {
    let user_id = moqui_core::user::current_user_id().ok().flatten().unwrap_or_default();
    let room_id = text(parameters, "roomId");
    // a scratch room's edits are lost with it, so a tool that changes the document does not close it either
    fence::check_effect(fence::Effect::Live, &format!("roomId {room_id}"))?;
    if let Some(rooms) = ExecutionContext::with_current(|ec| Rooms::of(ec.factory())) {
        if let Err(reason) = open_room(&rooms, &user_id, &room_id) {
            return refused(reason);
        }
        rooms.close(&user_id, &room_id);
    }
    Ok(BTreeMap::new())
}

/// `get#CalcProfiles`: how the caller may use CalcGrid: `tools` (the Tools app's own access: every source of the data
/// grid, no filter), the access `profiles` they hold (`profileId`, `description`, and whether they author under it,
/// `canAuthor`), and `canAuthor`: whether they author under the Tools app's access, or under every profile they hold.
fn get_calc_profiles(_parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> Out {
    let tools =
        moqui_core::user::permitted_own("AT_XML_SCREEN", "component://tools/screen/Tools.xml", "view").unwrap_or(false);
    let mut profiles = Vec::new();
    for id in Profile::held_ids(facade).map_err(|err| LibError::new(err.message()))? {
        if let Ok(held) = Profile::held(facade, &id) {
            profiles.push(from_json(
                &json!({"profileId": held.id, "description": held.description, "canAuthor": profile::may_author(Some(&held.id))}),
            ));
        }
    }
    let mut out = BTreeMap::new();
    out.insert("tools".to_string(), Value::Bool(tools));
    out.insert("profiles".to_string(), Value::List(profiles));
    out.insert("canAuthor".to_string(), Value::Bool(tools || profile::may_author(None)));
    Ok(out)
}

/// `find#CalcEntities`: the entities and views a new document may be over, whose name holds `term`, fifty at most:
/// the ones the profile offers, or with no profile every entity of the model; and `datasets` (each `datasetId` and
/// `title`), the search datasets the caller reads whose id or title holds `term`, the ones the profile offers
/// (`org.moqui.calc.dataset.<id>`) or with no profile each one the caller reads, but those a service makes.
fn find_calc_entities(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> Out {
    let Some(access) = Access::of(parameters, facade) else {
        return Ok(BTreeMap::new());
    };
    let term = text(parameters, "term");
    let names = match &access {
        Access::Profile(held) => held.offered_entities(facade, &term, 50),
        Access::Tools => {
            let term = term.to_lowercase();
            moqui_core::entity::info::all_entity_names(facade, "")
                .into_iter()
                .filter(|name| !term.is_empty() && name.to_lowercase().contains(&term))
                .take(50)
                .collect()
        }
    };
    let term = term.to_lowercase();
    // a listing that does not read is no dataset offered, and the entities are still answered
    let readable = crate::dataset::readable().unwrap_or_else(|reason| {
        tracing::info!(reason = %reason, "The search datasets of a CalcGrid reader could not be listed");
        Vec::new()
    });
    let datasets: Vec<Value> = readable
        .into_iter()
        .filter(|(id, _)| match &access {
            Access::Profile(held) => held.offers_dataset(id),
            Access::Tools => true,
        })
        .filter(|(id, title)| {
            term.is_empty() || id.to_lowercase().contains(&term) || title.to_lowercase().contains(&term)
        })
        .take(50)
        .map(|(id, title)| from_json(&json!({"datasetId": id, "title": title})))
        .collect();
    let mut out = BTreeMap::new();
    out.insert(
        "entityNames".to_string(),
        Value::List(names.into_iter().map(Value::String).collect()),
    );
    out.insert("datasets".to_string(), Value::List(datasets));
    Ok(out)
}

/// `edit#CalcDocument`: apply edits to the room's workbook in order and evaluate once ([`Room::edit`]). Under a profile
/// only an author edits. The room's sheets, charts and undo state are answered whether or not an edit was refused, with
/// the refusal as an error: the edits before it stay, or with `allOrNone` are taken back too.
fn edit_calc_document(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> Out {
    let Some(access) = Access::of(parameters, facade) else {
        return Ok(BTreeMap::new());
    };
    if !access.authors() {
        return refused("Not available");
    }
    let Some(room) = room_of(parameters, &access, facade) else {
        return Ok(BTreeMap::new());
    };
    if let Err(refusal) = access.may_change(facade, &room) {
        return refused(refusal);
    }
    let mut ops: Vec<Json> = match parameters.get("ops").map(to_json) {
        Some(Json::Array(ops)) => ops,
        _ => return refused("ops is a list of edits"),
    };
    if ops.len() > MAX_EDIT_OPS {
        return refused(format!("At most {MAX_EDIT_OPS} edits in one call"));
    }
    // each chart of a charts edit keeps the id the view read, and a new one is given one, before the edit is in the
    // log, so every room of the document names it alike (plans/archive/IronCalc-DB2.md CG4.2)
    for op in ops.iter_mut().filter(|op| op["op"] == "charts") {
        if let Some(charts) = op["charts"].as_array_mut() {
            *charts = crate::charts::with_ids(std::mem::take(charts));
        }
    }
    let user = user_id();
    // an agent's edits are its own in the log, so neither its user's undo nor theirs takes back the other's
    let editor = agent_tools::editor_key(&user);
    let flag = |key: &str| {
        parameters
            .get(key)
            .is_some_and(|value| to_plain_string(value) == "true")
    };
    let mut how = together::How {
        all_or_none: flag("allOrNone"),
        read_at: text(parameters, "readSeq").parse().ok(),
        keeps_undo: flag("keepUndo"),
        tried: Vec::new(),
    };
    let ranges = requested_columns(parameters.get("readRanges").cloned());
    if flag("tryOnly") {
        return match try_edits(facade, &room, &editor, &ops, &how, &ranges) {
            Ok((_, out)) => Ok(out),
            Err(err) => refused(err.message()),
        };
    }
    // an agent's edit is made on a copy first, whatever it may take, so the people who have the sheet open do not wait
    // on one that is not to be made
    let mut broken = None;
    if editor != user && crate::room::single_kind(&ops).is_none() {
        match try_edits(facade, &room, &editor, &ops, &how, &[]) {
            Ok((ops, mut told)) => {
                how.tried = ops;
                broken = told.remove("broken");
            }
            Err(err) => return refused(err.message()),
        }
    }
    let mut undo = None;
    let mut held = moqui_lib::sync::lock(&room);
    if held.shared {
        match together::edit(facade, &mut held, &editor, &ops, how) {
            Ok(edited) => {
                undo = edited.undo;
                if let Some(err) = edited.refused {
                    add_error(err.message());
                }
            }
            Err(err) if err.message().contains(REOPEN) => {
                let id = held.id.clone();
                drop(held);
                if let Some(rooms) = ExecutionContext::with_current(|ec| Rooms::of(ec.factory())) {
                    rooms.drop_room(&id);
                }
                return refused(ROOM_GONE);
            }
            Err(err) => add_caught(&err),
        }
    } else {
        match edit_scratch(&mut held, &editor, &ops, &how) {
            Ok(kept) => undo = kept,
            Err(err) => add_error(err.message()),
        }
        // its person's view is told of what an agent did there: their own edits are answered to the view
        if editor != user {
            log::announce(facade, &held.id, held.seq, &editor, log::EDIT);
        }
    }
    // an undo passes by what another changed or deleted since (a conditional format, a sheet), and says so
    let passed = held.take_rules_passed();
    if passed > 0 {
        let message = format!(
            "{passed} {} changed by others since and not undone",
            if passed == 1 { "change was" } else { "changes were" }
        );
        ExecutionContext::with_current(|ec| ec.message().add_message(message));
    }
    let mut out = room_out(facade, &access, &held, &user);
    out.insert(
        "rulesPassed".to_string(),
        Value::I64(i64::try_from(passed).unwrap_or(0)),
    );
    if let Some(changed) = held.changed() {
        out.insert("changed".to_string(), from_json(&together::areas_json(changed)));
    }
    if let Some(undo) = undo {
        out.insert("undo".to_string(), from_json(&undo));
    }
    if let Some(broken) = broken {
        out.insert("broken".to_string(), broken);
    }
    if !ranges.is_empty() {
        // the edit is made: cells that do not read are no failure of it
        if let Ok(read) = held.ranges(&ranges) {
            out.insert("ranges".to_string(), from_json(&read));
        }
    }
    Ok(out)
}

/// A new edit of a scratch room, as [`together::edit`] makes one of a shared room; what takes it back when asked for.
fn edit_scratch(room: &mut Room, editor: &str, ops: &[Json], how: &together::How) -> Result<Option<Json>, Error> {
    if let Some(read) = how.read_at {
        let since = since_read(room, read)?;
        room.check_unchanged(since, &how.tried)?;
    }
    let (before, charts) = (room.seq, room.charts.clone());
    room.edit(editor, ops, how.all_or_none)?;
    let applied = room
        .own_log()
        .last()
        .filter(|row| row.seq > before)
        .map(|row| row.ops.clone());
    Ok(applied
        .filter(|_| how.keeps_undo)
        .and_then(|applied| room.kept_undo(room.seq, &applied, &charts)))
}

/// The edits of a scratch room since the edit `read`, when no row, column or sheet moved in them.
fn since_read(room: &Room, read: i64) -> Result<&[log::LogRow], Error> {
    let from = room.own_log().partition_point(|row| row.seq <= read);
    let since = &room.own_log()[from..];
    crate::room::check_unmoved(since, room.seq, read)?;
    Ok(since)
}

/// What `ops` would do, tried on a copy of the room that nobody sees, in a process of its own ([`crate::apart`]): the
/// cells of `ranges` after them (`ranges`), and before them (`rangesBefore`) those that are there then, and the cells
/// they make an error, wherever they are (`broken`). The room is locked while it is copied, not while the copy is
/// calculated.
fn try_edits(
    facade: &EntityFacade,
    room: &SharedRoom,
    editor: &str,
    ops: &[Json],
    how: &together::How,
    ranges: &[String],
) -> Result<(Vec<Json>, BTreeMap<String, Value>), Error> {
    let request = {
        let held = moqui_lib::sync::lock(room);
        let since = match (how.read_at, held.definition_id.as_deref()) {
            (Some(read), Some(id)) if held.shared => {
                let since = log::rows_after(facade, id, read)?;
                // the rows the room has not followed yet count as well
                let last = since.last().map_or(held.seq, |row| row.seq.max(held.seq));
                crate::room::check_unmoved(&since, last, read)?;
                since
            }
            (Some(read), _) => since_read(&held, read)?.to_vec(),
            _ => Vec::new(),
        };
        crate::apart::Request {
            copied: held.copied(),
            editor: editor.to_string(),
            ops: ops.to_vec(),
            since,
            ranges: ranges.to_vec(),
        }
    };
    let answer = crate::apart::run(request).map_err(|err| {
        let slow = (err.message() == crate::apart::TOO_MUCH).then(|| moqui_lib::sync::lock(room).slow_by_itself());
        slow.flatten().map_or(err, Error::new)
    })?;
    let Json::Object(mut told) = answer else {
        return Err(Error::new("The edit was not tried"));
    };
    let ops = match told.remove("ops") {
        Some(Json::Array(ops)) => ops,
        _ => Vec::new(),
    };
    Ok((
        ops,
        told.iter()
            .map(|(name, value)| (name.clone(), from_json(value)))
            .collect(),
    ))
}

/// `takeBack#CalcEdit`: one edit of an agent taken back on its own ([`Room::steps_back`]), by what `edit#CalcDocument`
/// answered as its `undo`. Only for the taking back of an agent's tool, whose edits have an editor of their own: what is
/// set back is written as it was kept, with no check of who kept it.
fn take_back_calc_edit(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> Out {
    let editor = agent_tools::editor_key(&user_id());
    if !for_agent() {
        return refused("Only a change that an agent made is taken back so");
    }
    let Some(access) = Access::of(parameters, facade) else {
        return Ok(BTreeMap::new());
    };
    if !access.authors() {
        return refused("Not available");
    }
    let Some(room) = room_of(parameters, &access, facade) else {
        return Ok(BTreeMap::new());
    };
    if let Err(refusal) = access.may_change(facade, &room) {
        return refused(refusal);
    }
    let kept = parameters.get("undo").map_or(Json::Null, to_json);
    let mut held = moqui_lib::sync::lock(&room);
    let taken = if held.shared {
        together::take_back(facade, &mut held, &editor, &kept)
    } else {
        let taken = held.take_back_own(&editor, &kept);
        log::announce(facade, &held.id, held.seq, &editor, log::TAKE_BACK);
        taken
    };
    match taken {
        Ok(left) => {
            let mut out = BTreeMap::new();
            out.insert("seq".to_string(), Value::I64(held.seq));
            out.insert(
                "left".to_string(),
                Value::List(left.into_iter().map(Value::String).collect()),
            );
            Ok(out)
        }
        Err(err) if err.message().contains(REOPEN) => {
            let id = held.id.clone();
            drop(held);
            if let Some(rooms) = ExecutionContext::with_current(|ec| Rooms::of(ec.factory())) {
                rooms.drop_room(&id);
            }
            refused(ROOM_GONE)
        }
        Err(err) => refused(err.message()),
    }
}

/// `get#CalcRoom`: whether the caller has a room open (`isOpen`), and then which document it is, what it is called and
/// the access it is read under. It reads no cell, so it asks neither the access nor the scope, which a caller outside the
/// sheet's screen does not have. A room that is not open is an answer and no error, for a caller that then opens one.
fn get_calc_room(parameters: &BTreeMap<String, Value>, _facade: &EntityFacade) -> Out {
    let room_id = text(parameters, "roomId");
    let found = ExecutionContext::with_current(|ec| Rooms::of(ec.factory()))
        .filter(|rooms| rooms.has_member(&user_id(), &room_id))
        .map_or(Ok(None), |rooms| open_room(&rooms, &user_id(), &room_id));
    let found = match found {
        Ok(found) => found,
        Err(reason) => return refused(reason),
    };
    let mut out = BTreeMap::new();
    out.insert("isOpen".to_string(), Value::Bool(false));
    let Some(room) = found else {
        return Ok(out);
    };
    if let Err(reason) = may_still_read(&room) {
        tracing::info!(room = %room_id, reason, "A CalcGrid room's document is not told: it may no longer be read");
        return Ok(out);
    }
    let room = moqui_lib::sync::lock(&room);
    out.insert("isOpen".to_string(), Value::Bool(true));
    out.insert(
        "profileId".to_string(),
        room.profile_id.as_ref().map_or(Value::Null, Value::string),
    );
    out.insert("title".to_string(), Value::string(&room.title));
    out.insert(
        "definitionId".to_string(),
        room.definition_id.as_ref().map_or(Value::Null, Value::string),
    );
    Ok(out)
}

/// `get#CalcRanges`: the cells of several ranges, what was typed and what is shown ([`Room::ranges`]).
fn get_calc_ranges(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> Out {
    let Some(access) = Access::of(parameters, facade) else {
        return Ok(BTreeMap::new());
    };
    let Some(room) = room_of(parameters, &access, facade) else {
        return Ok(BTreeMap::new());
    };
    let room = moqui_lib::sync::lock(&room);
    match room.ranges(&requested_columns(parameters.get("ranges").cloned())) {
        Ok(read) => {
            let mut out = BTreeMap::new();
            out.insert("ranges".to_string(), from_json(&read));
            out.insert("seq".to_string(), Value::I64(room.seq));
            Ok(out)
        }
        Err(err) => refused(err.message()),
    }
}

/// `get#CalcCellContent`: what was typed into a cell (a formula with its `=`), for the formula bar and a cell's editor.
fn get_calc_cell_content(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> Out {
    let Some(access) = Access::of(parameters, facade) else {
        return Ok(BTreeMap::new());
    };
    let Some(room) = room_of(parameters, &access, facade) else {
        return Ok(BTreeMap::new());
    };
    let room = moqui_lib::sync::lock(&room);
    let sheet = u32::try_from(int(parameters, "sheet", 0)).unwrap_or(0);
    match room.cell_content(sheet, int(parameters, "row", 1), int(parameters, "column", 1)) {
        Ok(content) => {
            let mut out = BTreeMap::new();
            out.insert("content".to_string(), Value::String(content));
            Ok(out)
        }
        Err(err) => refused(err.message()),
    }
}

/// `get#CalcFrame`: a range of a saved document as a table for the report engine (a dataset with this service as its
/// `serviceName`): the first row of `range` names the columns, each row below is a record. The document is opened as
/// the caller under `profileId`, or with none under their current access ([`Access::current`]), its data read as
/// they may read it; a room the caller already has for the document is read again, its data read anew when it is
/// over a minute old. With `chart` (a chart's id, or its index for one saved before charts had ids) in place of a
/// range, the document's chart as a table ([`crate::charts::frame_of`]: a label column and a column for each series)
/// with its `chartType` and `chartTitle` (plans/archive/IronCalc-DB2.md CG4.2).
fn get_calc_frame(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> Out {
    let Some(access) = access_or_current(parameters, facade) else {
        return Ok(BTreeMap::new());
    };
    let definition_id = text(parameters, "definitionId");
    let range = text(parameters, "range");
    let chart = text(parameters, "chart");
    if definition_id.is_empty() || (range.is_empty() && chart.is_empty()) {
        return refused("A CalcGrid frame needs a definitionId and a range or a chart");
    }
    let Some(user_id) = moqui_core::user::current_user_id().ok().flatten() else {
        return refused("Not signed in");
    };
    let Some(rooms) = ExecutionContext::with_current(|ec| Rooms::of(ec.factory())) else {
        return refused("no execution context is entered");
    };
    let profile_id = access.profile_id();
    // a room the caller has of the document is read only while they may read the document now: a share taken away
    // ends a mounted range's reads at once, and the room is left (DASH-UI-008)
    if let Err(reason) = may_read_definition(&definition_id) {
        if let Some(room) = rooms.find_document(&user_id, &definition_id, profile_id.as_deref()) {
            leave_revoked(facade, &rooms, &room, &user_id, &reason);
        }
        return refused(reason);
    }
    // a room of the document the caller is in is read only while it is of their scope now; one of another scope is
    // left, and the document opened in theirs (SEC-TLS-94)
    let found = match rooms.find_document(&user_id, &definition_id, profile_id.as_deref()) {
        Some(room) if in_callers_scope(facade, &room, &access) => Some(room),
        Some(room) => {
            let id = moqui_lib::sync::lock(&room).id.clone();
            rooms.close(&user_id, &id);
            None
        }
        None => None,
    };
    let room = match found {
        Some(room) => {
            let (stale, sheets) = {
                let room = moqui_lib::sync::lock(&room);
                (
                    frame_reads_again(room.data_age(), facade.sim_active()),
                    room.data_sheets.clone(),
                )
            };
            if stale {
                let rows = match read_sheets(facade, &sheets, &access, true) {
                    Ok(rows) => rows,
                    Err(message) => return refused(message),
                };
                if let Err(err) = moqui_lib::sync::lock(&room).refresh(rows) {
                    return refused(err.message());
                }
            }
            room
        }
        None => {
            let mut open = BTreeMap::new();
            open.insert("definitionId".to_string(), Value::string(&definition_id));
            if let Some(profile) = &profile_id {
                open.insert("profileId".to_string(), Value::string(profile));
            }
            // opened as any other room, with its checks; an empty answer is a refusal whose error is added
            let opened = open_document_with(&open, facade, access)?;
            let Some(room) = opened
                .get("roomId")
                .and_then(Value::as_str)
                .and_then(|id| open_room(&rooms, &user_id, id).ok().flatten())
            else {
                return Ok(BTreeMap::new());
            };
            room
        }
    };
    let room = moqui_lib::sync::lock(&room);
    if for_agent() {
        if let Some(reason) = kept_from_agents(facade, &room.data_sheets) {
            return refused(reason);
        }
    }
    let mut out = BTreeMap::new();
    let framed = if chart.is_empty() {
        room.frame(&range, MAX_FRAME_ROWS)
    } else {
        crate::charts::chart_frame(&room.charts(), &chart).map(|(frame, kind, title)| {
            out.insert("chartType".to_string(), Value::String(kind));
            out.insert("chartTitle".to_string(), Value::String(title));
            frame
        })
    };
    match framed {
        Ok(frame) => {
            out.insert("frame".to_string(), from_json(&frame));
            // the room the frame was read from: a dashboard watches its topic and reads the frame again when the
            // document changes, or when a share taken away leaves the viewer out of it (DASH-UI-008)
            out.insert("live".to_string(), from_json(&json!({"kind": "calc", "room": room.id})));
            Ok(out)
        }
        Err(err) => refused(err.message()),
    }
}

/// The access of a call that may name a profile and otherwise reads under the caller's current one: a dashboard
/// panel's, a scheduled report's. None, with an error added, when the caller has none.
fn access_or_current(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> Option<Access> {
    if text(parameters, "profileId").is_empty() {
        let access = Access::current(facade);
        if access.is_none() {
            add_error("Not available");
        }
        access
    } else {
        Access::of(parameters, facade)
    }
}

/// `get#CalcScope`: the fingerprint of the caller's scope for a saved document ([`crate::scope::fingerprint`]) under
/// `profileId`, or under their current access: equal for two people only when their data sheets hold the same rows.
fn get_calc_scope(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> Out {
    let Some(access) = access_or_current(parameters, facade) else {
        return Ok(BTreeMap::new());
    };
    let definition = match read_definition(&text(parameters, "definitionId")) {
        Ok(definition) => definition,
        Err(err) => return refused(err.message()),
    };
    let sheets = data_sheets(&definition["body"]);
    let mut out = BTreeMap::new();
    out.insert(
        "scope".to_string(),
        Value::String(crate::scope::fingerprint(facade, &sheets, &access)),
    );
    out.insert(
        "access".to_string(),
        Value::String(access.profile_id().unwrap_or_else(|| TOOLS_ACCESS.to_string())),
    );
    Ok(out)
}

/// A file name from a title: letters, digits, space, `-`, `_` and `.`.
fn file_name(title: &str, extension: &str) -> String {
    let name: String = title
        .chars()
        .map(|ch| {
            if ch.is_alphanumeric() || " -_.".contains(ch) {
                ch
            } else {
                '_'
            }
        })
        .collect();
    let name = name.trim();
    format!("{}.{extension}", if name.is_empty() { "CalcGrid" } else { name })
}

/// How long the formulas of an export may calculate: much longer than an open document's `calc@max-ms`, since a slow report
/// still arrives, and no request or job thread is held for good.
const EXPORT_CALCULATION: std::time::Duration = std::time::Duration::from_secs(120);

/// `render#CalcDocument`: a saved document as an `.xlsx` with its data and calculated values, with no room: what a
/// scheduled report of the document sends. The saved version is read, the data sheets as the caller under `profileId`
/// or their current access, and every data sheet must read whole: one not available, or with more rows than a sheet
/// takes, refuses the run, as a report with an incomplete panel is refused; and so do formulas not calculated within
/// [`EXPORT_CALCULATION`].
fn render_calc_document(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> Out {
    let Some(access) = access_or_current(parameters, facade) else {
        return Ok(BTreeMap::new());
    };
    let definition = match read_definition(&text(parameters, "definitionId")) {
        Ok(definition) => definition,
        Err(err) => return refused(err.message()),
    };
    let body = &definition["body"];
    let sheets = data_sheets(body);
    if for_agent() {
        if let Some(reason) = kept_from_agents(facade, &sheets) {
            return refused(reason);
        }
    }
    let base = match saved_base(body) {
        Ok(base) => base,
        Err(err) => return refused(err.message()),
    };
    let rows = match read_sheets(facade, &sheets, &access, false) {
        Ok(rows) => rows,
        Err(message) => return refused(message),
    };
    if let Some(cut) = rows.iter().find(|sheet| sheet.truncated) {
        return refused(format!(
            "{} has more than {MAX_DATA_ROWS} rows; a document's export holds every row",
            cut.name
        ));
    }
    let row_count: usize = rows.iter().map(|sheet| sheet.rows.len()).sum();
    let mut model = match fill::fill(base, &rows) {
        Ok(model) => model,
        Err(err) => return refused(err.message()),
    };
    // an export holds no room up, so it has far longer than an open document; one not calculated whole is not sent
    model.set_evaluation_time_limit(Some(EXPORT_CALCULATION));
    model.evaluate();
    let late = model.late_cells().len();
    if late > 0 {
        let text = "The formulas of this document take longer than ${minutes} minutes to calculate, so it was not exported: ${count} were not calculated in time";
        return refused(
            moqui_core::l10n::localize(text)
                .unwrap_or_else(|_| text.to_string())
                .replace("${minutes}", &(EXPORT_CALCULATION.as_secs() / 60).to_string())
                .replace("${count}", &late.to_string()),
        );
    }
    let title = definition["title"].as_str().unwrap_or("CalcGrid");
    let saved = body["charts"].as_array().cloned().unwrap_or_default();
    let (charts, _) = crate::charts::trimmed(saved, &text(parameters, "definitionId"));
    if let Err(err) = add_charts(&mut model, &charts) {
        return refused(err.message());
    }
    match workbook::model_xlsx(&model) {
        Ok(bytes) => {
            let mut out = BTreeMap::new();
            out.insert("contentBytes".to_string(), Value::Bytes(bytes));
            out.insert("filename".to_string(), Value::String(file_name(title, "xlsx")));
            out.insert("title".to_string(), Value::string(title));
            out.insert(
                "rowCount".to_string(),
                Value::I64(i64::try_from(row_count).unwrap_or(i64::MAX)),
            );
            Ok(out)
        }
        Err(err) => refused(err.message()),
    }
}

/// `set#CalcProfile`: keep the access the caller chose, a profile they hold or `tools`, as their current one: what a
/// dashboard panel and a scheduled report over a CalcGrid document read under when they name none.
fn set_calc_profile(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> Out {
    let chosen = text(parameters, "profileId");
    if chosen != TOOLS_ACCESS && Profile::held(facade, &chosen).is_err() {
        return refused("Not available");
    }
    moqui_core::user::set_preference(PROFILE_PREFERENCE, Some(&chosen)).map_err(|err| LibError::new(err.message()))?;
    Ok(BTreeMap::new())
}

#[cfg(test)]
#[path = "service_tests.rs"]
mod tests;
