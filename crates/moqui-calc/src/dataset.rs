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

//! A search dataset's query as a data sheet (plans/archive/IronCalc-DB2.md CG5.5): the source `{type: "dataset",
//! datasetId, query}`, read by calling `org.moqui.report.ReportServices.run#Query` by name as the reader, so the
//! dataset's own policy decides the rows (its grant, its documents' groups, its row filter); this crate does not depend
//! on moqui-report. A dataset whose rows a service makes (`calcgrid` itself) is not a source. The scope of such a sheet
//! is the reader's effective row filter, which `get#DatasetScope` answers as a fingerprint ([`row_scope`]), so readers
//! of other rows do not share a room.
//!
//! The documents are read in pages of 1,000 (`mode: documents`, the report engine's largest page) through the search's
//! cursor, up to the sheet's row cap and one more; the columns are the first page's frame's fields (but its `_id` and
//! `_type`), or the sheet's own `columns`.

use std::collections::BTreeMap;

use moqui_core::context::ExecutionContext;
use moqui_core::service::call::{sync_checked, CallOptions};
use moqui_lib::json::{from_json, to_json};
use moqui_lib::object::{to_plain_string, Value};
use serde_json::{json, Value as Json};

use crate::fill::CellData;
use crate::room::DataSheet;
use crate::service::{Access, SheetAccess, SheetSource};

const RUN_QUERY: &str = "org.moqui.report.ReportServices.run#Query";
const DATASET_SCOPE: &str = "org.moqui.report.ReportServices.get#DatasetScope";
const LIST_DATASETS: &str = "org.moqui.report.ReportServices.list#Datasets";
const GET_DATASET: &str = "org.moqui.report.ReportServices.get#Dataset";
/// The report engine's largest page of documents.
const PAGE: usize = 1_000;

/// The dataset a data sheet's source names, when the source is a dataset's query.
#[must_use]
pub(crate) fn source_id(source: Option<&Value>) -> Option<String> {
    let Some(Value::Map(map)) = source else { return None };
    (map.get("type").map(to_plain_string).as_deref() == Some("dataset"))
        .then(|| map.get("datasetId").map(to_plain_string).unwrap_or_default())
}

/// Whether `id` is a dataset id a sheet may name: a saved or shipped dataset's, never an `index:` alias.
#[must_use]
pub(crate) fn plain_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.'))
}

/// A report service called by name as the caller, its message errors taken off the call and answered as the refusal.
fn call_quietly(name: &str, parameters: &BTreeMap<String, Value>) -> Result<BTreeMap<String, Value>, String> {
    let mark = ExecutionContext::with_current(|ec| ec.message().error_mark());
    let called = sync_checked(name, parameters, &CallOptions::default());
    let errors = ExecutionContext::with_current(|ec| match mark {
        Some(mark) => ec.message().take_errors_since(mark),
        None => Vec::new(),
    })
    .unwrap_or_default();
    match called {
        Err(err) => Err(err.message().to_string()),
        Ok(_) if !errors.is_empty() => Err(errors.join("; ")),
        Ok(out) => Ok(out),
    }
}

/// What makes a dataset sheet's rows the caller's: the fingerprint of the dataset's row filter for them, and whether
/// its policy filters them at all.
pub(crate) enum RowScope {
    Rows {
        scope: String,
        filtered: bool,
    },
    /// A dataset whose rows a service makes: not a source.
    Service,
}

/// The caller's row scope of dataset `id` (`get#DatasetScope`).
///
/// # Errors
///
/// The dataset's refusal of the caller, as text.
pub(crate) fn row_scope(id: &str) -> Result<RowScope, String> {
    let parameters = BTreeMap::from([("datasetId".to_string(), Value::string(id))]);
    let out = call_quietly(DATASET_SCOPE, &parameters)?;
    if matches!(out.get("serviceDataset"), Some(Value::Bool(true))) {
        return Ok(RowScope::Service);
    }
    match out.get("scope").map(to_plain_string).filter(|scope| !scope.is_empty()) {
        Some(scope) => Ok(RowScope::Rows {
            scope,
            filtered: matches!(out.get("rowFiltered"), Some(Value::Bool(true))),
        }),
        None => Err(format!("dataset {id} answered no scope")),
    }
}

/// The datasets the caller reads whose rows are documents (no service dataset, no `index:` alias), each its id and
/// title, as `list#Datasets` answers them.
///
/// # Errors
///
/// The listing's refusal, as text.
pub(crate) fn readable() -> Result<Vec<(String, String)>, String> {
    let out = call_quietly(LIST_DATASETS, &BTreeMap::new())?;
    let listed = out.get("datasets").map(to_json).unwrap_or(Json::Null);
    Ok(listed
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter(|dataset| dataset["service"] != true)
        .filter_map(|dataset| {
            let id = dataset["id"].as_str().filter(|id| plain_id(id))?;
            let title = dataset["title"]
                .as_str()
                .filter(|title| !title.is_empty())
                .unwrap_or(id);
            Some((id.to_string(), title.to_string()))
        })
        .collect())
}

/// The fields dataset `id` declares, as `get#Dataset` answers them for the caller (its documents' mapping and its field
/// defaults), in order, but those of the search's own (`_id`, `_type`, `_timestamp`); none when it does not answer.
fn declared_columns(id: &str) -> Vec<String> {
    let parameters = BTreeMap::from([("datasetId".to_string(), Value::string(id))]);
    let out = match call_quietly(GET_DATASET, &parameters) {
        Ok(out) => out,
        Err(reason) => {
            tracing::info!(dataset = id, reason = %reason, "A dataset's fields could not be read; its first page's are a sheet's columns");
            return Vec::new();
        }
    };
    let dataset = out.get("dataset").map(to_json).unwrap_or(Json::Null);
    dataset["fields"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(|field| field["name"].as_str())
        .filter(|name| !name.starts_with('_'))
        .map(str::to_string)
        .collect()
}

/// A dataset sheet's rows as read: its columns, its rows, and whether a page after the first did not read (the rows
/// before it are kept and the sheet is marked as cut).
pub(crate) struct DatasetRows {
    pub(crate) columns: Vec<String>,
    pub(crate) rows: Vec<Vec<CellData>>,
    pub(crate) cut: bool,
}

/// A frame's value as a cell: a time field's text a time stamp in the reader's zone, a number, a flag, a text; a map or
/// a list as its JSON text.
fn cell(value: &Json, time: bool, zone: &jiff::tz::TimeZone) -> CellData {
    match value {
        Json::Null => CellData::Empty,
        Json::String(text) if time => match text.parse::<jiff::Timestamp>() {
            Ok(stamp) => crate::service::cell_data(&Value::Timestamp(stamp), zone),
            Err(_) => crate::service::cell_data(&Value::string(text), zone),
        },
        Json::Object(_) | Json::Array(_) => CellData::Text(value.to_string()),
        other => crate::service::cell_data(&from_json(other), zone),
    }
}

/// The rows of dataset `id`'s `query` as a data sheet's: the columns and at most `max` rows, read a page at a time
/// through the search's cursor by `run#Query` as the caller. The columns are the sheet's own (`requested`, which a
/// document keeps once it opened: see `service.rs` `keep_dataset_columns`), else the fields the dataset declares, else
/// its first page's, so a window with no document is a sheet of its header and a field no document of the first page
/// holds is a column still. A page after the first that does not read ends the rows there, kept, and marks them cut.
///
/// # Errors
///
/// The report engine's refusal of the first page, as text.
pub(crate) fn read(id: &str, query: &Json, requested: &[String], max: usize) -> Result<DatasetRows, String> {
    let zone = moqui_core::l10n::time_zone();
    let mut options = match query {
        Json::Object(_) => query.clone(),
        _ => json!({}),
    };
    if let Some(map) = options.as_object_mut() {
        // what decides the rows is the sheet's reading: no other query, comparison, transformation or page
        for key in [
            "queries",
            "comparePrevious",
            "transformations",
            "inspect",
            "pageIndex",
            "cursor",
        ] {
            map.remove(key);
        }
    }
    options["datasetId"] = json!(id);
    options["mode"] = json!("documents");
    options["pageSize"] = json!(PAGE);
    let mut columns: Vec<String> = requested.to_vec();
    if columns.is_empty() {
        columns = declared_columns(id);
    }
    let mut rows: Vec<Vec<CellData>> = Vec::new();
    let mut cut = false;
    loop {
        let parameters = BTreeMap::from([("query".to_string(), from_json(&options))]);
        let out = match call_quietly(RUN_QUERY, &parameters) {
            Ok(out) => out,
            Err(reason) if rows.is_empty() => return Err(reason),
            // the rows read so far are the sheet's, marked as cut (AGENTS.md failure tolerance)
            Err(reason) => {
                tracing::warn!(dataset = id, rows = rows.len(), reason = %reason, "A page of a CalcGrid dataset sheet did not read; the rows before it are kept");
                cut = true;
                break;
            }
        };
        let frames = out.get("frames").map(to_json).unwrap_or(Json::Null);
        let fields = frames[0]["fields"].as_array().cloned().unwrap_or_default();
        if columns.is_empty() {
            columns = fields
                .iter()
                .filter_map(|field| field["name"].as_str())
                .filter(|name| !name.starts_with('_'))
                .map(str::to_string)
                .collect();
        }
        let by_name: BTreeMap<&str, &Json> = fields
            .iter()
            .filter_map(|field| field["name"].as_str().map(|name| (name, field)))
            .collect();
        let count = fields
            .first()
            .and_then(|field| field["values"].as_array())
            .map_or(0, Vec::len);
        for at in 0..count {
            if rows.len() >= max {
                break;
            }
            rows.push(
                columns
                    .iter()
                    .map(|name| match by_name.get(name.as_str()) {
                        Some(field) => cell(&field["values"][at], field["type"] == "time", &zone),
                        None => CellData::Empty,
                    })
                    .collect(),
            );
        }
        let next = out.get("nextCursor").map(to_json).filter(Json::is_object);
        match next {
            Some(cursor) if count == PAGE && rows.len() < max => options["cursor"] = cursor,
            _ => break,
        }
    }
    Ok(DatasetRows { columns, rows, cut })
}

/// [`crate::service::sheet_access`] for a dataset's query: the Tools app's own access, or a profile that offers the dataset
/// (`org.moqui.calc.dataset.<id>`). The profile is not entered: the dataset's own policy decides its rows, read as the
/// caller, and its row scope is the sheet's. A dataset whose rows a service makes is refused, and under a profile whose
/// grant has filter sets one whose policy filters no row, as an offered entity no filter applies to is
/// ([`crate::profile::Profile::check_scoped`]): a scoped profile reads nothing whole.
pub(crate) fn sheet_access(
    facade: &moqui_core::entity::EntityFacade,
    sheet: &DataSheet,
    access: &Access,
    id: &str,
    spec: &Value,
) -> Result<SheetAccess, String> {
    let not_available = || format!("{}: Not available", sheet.name);
    if !crate::dataset::plain_id(id) {
        return Err(not_available());
    }
    match access {
        Access::Tools if !moqui_tools::service::may_view_tools() => {
            return Err(format!("The source of {} is not available", sheet.name));
        }
        Access::Tools => {}
        Access::Profile(profile) => {
            if !profile.offers_dataset(id) {
                tracing::info!(profile = %profile.id, dataset = id, "Refused a dataset a CalcGrid profile does not offer");
                return Err(not_available());
            }
        }
    }
    let row_scope = match crate::dataset::row_scope(id) {
        Ok(crate::dataset::RowScope::Rows { scope, filtered }) => {
            if let Access::Profile(profile) = access {
                if !filtered && profile.scoped(facade).unwrap_or(true) {
                    tracing::warn!(profile = %profile.id, dataset = id, "A scoped CalcGrid profile offers a dataset whose policy filters no row; refused");
                    return Err(not_available());
                }
            }
            scope
        }
        Ok(crate::dataset::RowScope::Service) => {
            return Err(format!(
                "{}: a dataset made by a service is not a data sheet's source",
                sheet.name
            ));
        }
        Err(reason) => {
            tracing::info!(sheet = %sheet.name, dataset = id, reason = %reason, "A CalcGrid dataset sheet is not available to its reader");
            return Err(not_available());
        }
    };
    let part = |key: &str| match spec {
        Value::Map(map) => map.get(key).cloned(),
        _ => None,
    };
    let query = match part("source") {
        Some(Value::Map(source)) => source.get("query").map(to_json).unwrap_or(Json::Null),
        _ => Json::Null,
    };
    Ok(SheetAccess {
        source: SheetSource::Dataset {
            id: id.to_string(),
            query,
        },
        columns: crate::service::requested_columns(part("columns")),
        entity: None,
        row_scope: Some(row_scope),
        _entered: None,
    })
}
