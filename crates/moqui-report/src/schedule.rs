//! Dashboard reports use the existing scheduling/delivery records and the authorized frame executor.
use base64::Engine;
use moqui_core::{
    context::ExecutionContext,
    native::{NativeRegistry, Parameters, ServiceInfo},
};
use moqui_lib::{error::Error, object::Value};
use serde_json::{json, Value as Json};
use std::collections::BTreeMap;
const SCHEDULE: &str = "moqui.screen.ScreenScheduled";
const LOCK: &str = "moqui.screen.ScreenScheduledLock";
fn fail(e: impl std::fmt::Display) -> Error {
    Error::new(e.to_string())
}
fn text<'a>(p: &'a Parameters, k: &str) -> &'a str {
    p.get(k).and_then(Value::as_str).unwrap_or("")
}
fn jtext<'a>(p: &'a Json, k: &str, default: &'a str) -> &'a str {
    p[k].as_str().unwrap_or(default)
}
fn viewer() -> Result<String, Error> {
    moqui_core::user::current_user_id()?
        .filter(|s| !s.is_empty())
        .ok_or_else(|| fail("an authenticated report owner is required"))
}
fn entity(ec: &ExecutionContext) -> Result<moqui_core::entity::EntityFacade, Error> {
    ec.factory().entity().ok_or_else(|| fail("entity facade unavailable"))
}
fn out(value: Json) -> Parameters {
    match moqui_lib::json::from_json(&value) {
        Value::Map(map) => map.into_iter().collect(),
        _ => Parameters::new(),
    }
}
fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
fn register_fn(
    registry: &mut NativeRegistry,
    name: &str,
    function: moqui_core::native::NativeService,
) -> Result<(), moqui_core::context::Error> {
    registry.service_function(&format!("moqui_core::report_schedule::{name}"), function)
}
pub fn register(registry: &mut NativeRegistry) -> Result<(), moqui_core::context::Error> {
    for (name, f) in [
        ("create_schedule", create_schedule as moqui_core::native::NativeService),
        ("list_schedules", list_schedules),
        ("pause_schedule", pause_schedule),
        ("preview_report", preview_report),
        ("send_report", send_report),
        ("run_scheduled", run_scheduled),
    ] {
        register_fn(registry, name, f)?;
    }
    Ok(())
}
fn create_schedule(ec: &ExecutionContext, _: &ServiceInfo<'_>, p: &Parameters) -> Result<Parameters, Error> {
    let owner = viewer()?;
    let id = text(p, "definitionId");
    let definition = crate::definitions::read(ec, id)?;
    if !schedulable_type(jtext(&definition, "type", "")) {
        return Err(fail("a schedule requires a dashboard, report or CalcGrid document"));
    }
    let cron = text(p, "cronExpression");
    moqui_lib::cron::Cron::parse(cron).map_err(fail)?;
    if text(p, "emailTemplateId").is_empty() && text(p, "saveToLocation").is_empty() {
        return Err(fail("a report schedule needs an email template or save location"));
    }
    if !text(p, "saveToLocation").is_empty() {
        require_file_delivery()?;
        check_save_location(ec, text(p, "saveToLocation"))?;
    }
    let mode = if text(p, "renderMode").is_empty() {
        default_mode(&definition)
    } else {
        text(p, "renderMode")
    };
    validate_definition_mode(&definition, mode)?;
    // another user or a group receives the owner's result: the group delivery grant, as store#Schedule asks
    // (SEC-TLS-105)
    if delivers_to_others(&owner, text(p, "userId"), text(p, "userGroupId")) {
        moqui_core::user::authorize_own("AT_SERVICE", crate::delivery::GROUP_ARTIFACT, "create").map_err(|_| {
            fail("GROUP_DELIVERY_DENIED: delivering a report to other users needs the group delivery grant")
        })?;
    }
    let facade = entity(ec)?;
    let _metadata = ec.disable_authz();
    let mut row = facade.make_value(SCHEDULE)?;
    row.set("screenPath", Value::string("/apps/dashboards/Reports"));
    row.set("reportDefinitionId", Value::string(id));
    row.set("reportOwnerUserId", Value::string(owner));
    row.set("paused", Value::string("N"));
    row.set("noResultsAbort", Value::string("Y"));
    row.set("renderMode", Value::string(mode));
    row.set("cronExpression", Value::string(cron));
    for key in [
        "emailTemplateId",
        "userId",
        "userGroupId",
        "saveToLocation",
        "emailSubject",
    ] {
        if let Some(value) = p.get(key) {
            row.set(key, value.clone());
        }
    }
    row.set_sequenced_id_primary(&facade)?;
    crate::report_schedule::save(&facade, &row, true)?;
    let mut schedule_lock = facade.make_value(LOCK)?;
    schedule_lock.set(
        "screenScheduledId",
        row.get("screenScheduledId").cloned().unwrap_or(Value::Null),
    );
    schedule_lock.create(&facade)?;
    Ok(BTreeMap::from([(
        "screenScheduledId".into(),
        row.get("screenScheduledId").cloned().unwrap_or(Value::Null),
    )]))
}
/// Whether a schedule of `owner` with the recipient `user_id` and the group `group_id` sends to anyone but its owner.
fn delivers_to_others(owner: &str, user_id: &str, group_id: &str) -> bool {
    !group_id.trim().is_empty() || !user_id.trim().is_empty() && user_id.trim() != owner
}

fn list_schedules(ec: &ExecutionContext, _: &ServiceInfo<'_>, p: &Parameters) -> Result<Parameters, Error> {
    let owner = viewer()?;
    let facade = entity(ec)?;
    let rows = {
        let _metadata = ec.disable_authz();
        let mut rows = crate::report_schedule::owned_by(&facade, &owner)?;
        if !text(p, "screenScheduledId").is_empty() {
            rows.retain(|row| {
                row.get("screenScheduledId").and_then(Value::as_str) == Some(text(p, "screenScheduledId"))
            });
        }
        rows
    };
    // each schedule with its recipients, revision and last run (delivery.rs); one that cannot be described is named
    // and the others are still listed
    let rows: Vec<Json> = rows
        .iter()
        .filter(|row| !row.get("reportDefinitionId").and_then(Value::as_str).unwrap_or("").is_empty())
        .filter_map(|row| match crate::delivery::describe(ec, &facade, row) {
            Ok(described) => Some(described),
            Err(error) => {
                tracing::error!(schedule = ?row.get("screenScheduledId"), %error, "report schedule could not be described");
                None
            }
        })
        .collect();
    Ok(out(json!({"schedules":rows})))
}
pub(crate) fn owned(ec: &ExecutionContext, id: &str) -> Result<moqui_core::entity::EntityValue, Error> {
    let owner = viewer()?;
    let _metadata = ec.disable_authz();
    crate::report_schedule::read(&entity(ec)?, id, false)?
        .filter(|row| row.get("reportOwnerUserId").and_then(Value::as_str) == Some(owner.as_str()))
        .ok_or_else(|| fail("report schedule not found for this owner"))
}
fn pause_schedule(ec: &ExecutionContext, _: &ServiceInfo<'_>, p: &Parameters) -> Result<Parameters, Error> {
    let mut row = owned(ec, text(p, "screenScheduledId"))?;
    let paused = p
        .get("paused")
        .is_some_and(|v| matches!(v, Value::Bool(true)) || v.as_str() == Some("true") || v.as_str() == Some("Y"));
    if !paused {
        // a schedule waiting for a new owner, or a group schedule, resumes only once every recipient may be sent the
        // owner's result (delivery.rs)
        crate::delivery::check_resume(ec, &row)?;
        row.set("pausedReason", Value::Null);
    }
    row.set("paused", Value::string(if paused { "Y" } else { "N" }));
    row.set(
        "versionNumber",
        Value::I64(
            row.get("versionNumber")
                .map(moqui_lib::object::to_plain_string)
                .and_then(|version| version.parse::<i64>().ok())
                .unwrap_or(0)
                + 1,
        ),
    );
    let _metadata = ec.disable_authz();
    crate::report_schedule::save(&entity(ec)?, &row, false)?;
    Ok(Parameters::new())
}
/// A report file only under the conf's `report` `save-roots` (`moqui_core::context::report_save_location_problem`,
/// plans/archive/Security-Review-Medium.md SEC-TLS-06).
fn check_save_location(ec: &ExecutionContext, location: &str) -> Result<(), Error> {
    let roots = moqui_core::context::report_save_roots(ec.factory());
    match moqui_core::context::report_save_location_problem(location, &roots) {
        Some(problem) => Err(fail(problem)),
        None => Ok(()),
    }
}
fn require_file_delivery() -> Result<(), Error> {
    if moqui_core::user::has_permission("REPORT_SAVE_LOCATION")? {
        Ok(())
    } else {
        Err(fail("REPORT_SAVE_LOCATION permission is required for report files"))
    }
}
pub(crate) fn validate_mode(mode: &str) -> Result<(), Error> {
    if matches!(mode, "pdf" | "png" | "csv" | "xlsx" | "html") {
        Ok(())
    } else {
        Err(fail("report format must be pdf, png, csv, xlsx or html"))
    }
}

/// The definition types a schedule may name: a dashboard, a report of dashboards, and a CalcGrid document, whose
/// export is the whole workbook (crates/moqui-calc, `render#CalcDocument`).
pub(crate) fn schedulable_type(kind: &str) -> bool {
    matches!(kind, "report" | "dashboard" | CALCGRID)
}
/// The definition type of a CalcGrid document.
pub(crate) const CALCGRID: &str = "calcgrid";
/// The format a schedule of `definition` has when none is given: a CalcGrid document is a workbook.
pub(crate) fn default_mode(definition: &Json) -> &'static str {
    if definition["type"] == CALCGRID {
        "xlsx"
    } else {
        "pdf"
    }
}
/// [`validate_mode`] for a schedule of `definition`: a CalcGrid document is sent as its workbook only.
pub(crate) fn validate_definition_mode(definition: &Json, mode: &str) -> Result<(), Error> {
    validate_mode(mode)?;
    if definition["type"] == CALCGRID && mode != "xlsx" {
        return Err(fail("a CalcGrid document is sent as xlsx"));
    }
    Ok(())
}

pub(crate) struct Rendered {
    /// The output files, named: one per table panel for CSV, otherwise one.
    pub(crate) files: Vec<(String, Vec<u8>)>,
    pub(crate) mime: &'static str,
    pub(crate) extension: &'static str,
    pub(crate) empty: bool,
    pub(crate) html: String,
    pub(crate) title: String,
    pub(crate) link: String,
    /// Data rows across all frames, for the export audit.
    pub(crate) rows: usize,
}

/// A render in a context of its own signed in as `username`, in `locale` when one is given: a schedule's owner in a
/// recipient's language, or a recipient's own report.
pub(crate) fn render_as(
    ec: &ExecutionContext,
    username: &str,
    locale: Option<&str>,
    definition_id: &str,
    mode: &str,
    skip_empty: bool,
) -> Result<Rendered, Error> {
    let context = ec.factory().new_context();
    let _entered = context.enter();
    moqui_core::user::internal_login_user(username)?;
    if locale.is_some() {
        moqui_core::user::session::set_locale(locale);
    }
    render(&context, definition_id, mode, skip_empty, None)
}

/// A render as one download: its file, or several CSV tables as one zip.
pub(crate) fn download(result: &Rendered) -> Result<(Vec<u8>, &'static str, String), Error> {
    Ok(match result.files.as_slice() {
        [(name, bytes)] => (bytes.clone(), result.mime, name.clone()),
        [] => (Vec::new(), result.mime, format!("report.{}", result.extension)),
        files => (zip_files(files)?, "application/zip", "report.zip".to_owned()),
    })
}
fn render(
    ec: &ExecutionContext,
    id: &str,
    mode: &str,
    skip_empty: bool,
    selection: Option<&Parameters>,
) -> Result<Rendered, Error> {
    validate_mode(mode)?;
    let definition = crate::definitions::read(ec, id)?;
    if definition["type"] == CALCGRID {
        validate_definition_mode(&definition, mode)?;
        return render_calcgrid(id, &definition, skip_empty);
    }
    let panel_id = selection.map(|parameters| text(parameters, "panelId")).unwrap_or("");
    if !panel_id.is_empty() && definition["type"] == "report" {
        return Err(fail("panel export requires a dashboard definition"));
    }
    let specs = if definition["type"] == "report" {
        definition["body"]["dashboards"]
            .as_array()
            .cloned()
            .ok_or_else(|| fail("report needs dashboards"))?
    } else {
        vec![json!({"dashboardRef":id})]
    };
    let mut dashboards = Vec::new();
    let mut link = String::new();
    for spec in specs {
        let mut dashboard =
            crate::definitions::read(ec, jtext(&spec, "dashboardRef", jtext(&spec, "definitionId", "")))?;
        if !dashboard["body"].is_object() {
            return Err(fail("dashboard body must be an object"));
        }
        if let Some(layout) = spec.get("layout").filter(|value| !value.is_null()) {
            if !layout.is_array() && !layout.is_object() {
                return Err(fail("report selection layout must be an object or list"));
            }
            dashboard["body"]["layout"] = layout.clone();
        }
        if !panel_id.is_empty() {
            crate::select_panel(&mut dashboard, panel_id)?;
        }
        let from = selection
            .map(|parameters| text(parameters, "from"))
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| jtext(&spec, "from", "now-7d"));
        let thru = selection
            .map(|parameters| text(parameters, "thru"))
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| jtext(&spec, "thru", "now"));
        let variables = selection
            .and_then(|parameters| parameters.get("variables"))
            .map(moqui_lib::json::to_json)
            .filter(Json::is_object)
            .unwrap_or_else(|| spec["variables"].clone());
        let mut filters = match spec.get("filters") {
            None | Some(Json::Null) => Vec::new(),
            Some(Json::Array(filters)) => filters.clone(),
            _ => return Err(fail("report selection filters must be a list")),
        };
        if let Some(selected) = selection.and_then(|parameters| parameters.get("filters")) {
            let selected = moqui_lib::json::to_json(selected);
            if !selected.is_null() {
                filters.extend(
                    selected
                        .as_array()
                        .ok_or_else(|| fail("report filters must be a list"))?
                        .iter()
                        .cloned(),
                );
            }
        }
        let rendered = crate::dashboard_frames_filtered(ec, &dashboard, &variables, from, thru, &Json::Array(filters))?;
        if link.is_empty() {
            link = live_link(jtext(&dashboard, "id", id), &rendered);
        }
        dashboards.push(rendered);
    }
    if dashboards.iter().any(|dashboard| {
        dashboard["panels"].as_object().is_some_and(|panels| {
            panels.values().any(|panel| {
                panel["notices"].as_array().is_some_and(|notices| {
                    notices
                        .iter()
                        .any(|notice| notice["complete"] == false || notice["level"] == "error")
                })
            })
        })
    }) {
        return Err(fail("report has incomplete or unavailable panel data"));
    }
    let frames: Vec<Json> = dashboards
        .iter()
        .flat_map(|d| {
            d["panels"]
                .as_object()
                .into_iter()
                .flat_map(|p| p.values())
                .flat_map(|p| p["frames"].as_array().into_iter().flatten().cloned())
        })
        .collect();
    for frame in &frames {
        let fields = frame["fields"]
            .as_array()
            .ok_or_else(|| fail("report frame fields are unavailable"))?;
        let mut length = None;
        for field in fields {
            let values = field["values"]
                .as_array()
                .ok_or_else(|| fail("report frame values are unavailable"))?;
            if length.is_some_and(|length| length != values.len()) {
                return Err(fail("report frame columns have inconsistent lengths"));
            }
            length = Some(values.len());
        }
    }
    let empty = frames_empty(&frames);
    let rows = frames
        .iter()
        .map(|frame| {
            frame["fields"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|field| field["values"].as_array().map_or(0, Vec::len))
                .max()
                .unwrap_or(0)
        })
        .sum();
    if empty && skip_empty {
        return Ok(Rendered {
            files: Vec::new(),
            mime: "application/octet-stream",
            extension: "",
            empty: true,
            html: String::new(),
            title: jtext(&definition, "title", "Report").to_string(),
            link,
            rows,
        });
    }
    let title = jtext(&definition, "title", "Report");
    let html = print_document(ec, title, &dashboards, &definition["body"])?;
    let tables = export_tables(&dashboards);
    let (bytes, mime, extension) = match mode {
        "csv" => {
            let files = tables
                .iter()
                .map(|table| (format!("{}.csv", table.file), csv_frames(&table.frames).into_bytes()))
                .collect::<Vec<_>>();
            return Ok(Rendered {
                files: if files.is_empty() {
                    vec![("report.csv".into(), Vec::new())]
                } else {
                    files
                },
                mime: "text/csv",
                extension: "csv",
                empty,
                html,
                title: title.to_string(),
                link,
                rows,
            });
        }
        "xlsx" => (
            xlsx_tables(&tables)?,
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            "xlsx",
        ),
        "png" => (
            moqui_core::screen::PdfRenderer::render_png(&html).map_err(fail)?,
            "image/png",
            "png",
        ),
        "html" => (html.clone().into_bytes(), "text/html", "html"),
        _ => (
            moqui_core::screen::PdfRenderer::render(&html).map_err(fail)?,
            "application/pdf",
            "pdf",
        ),
    };
    Ok(Rendered {
        files: vec![(format!("report.{extension}"), bytes)],
        mime,
        extension,
        empty,
        html,
        title: title.to_string(),
        link,
        rows,
    })
}
/// A CalcGrid document as its workbook, from moqui-calc's `render#CalcDocument` (called by name: this crate does not
/// depend on it, and a host without it reports that it is not built in). Its data is read as the context's user under
/// their current access; a data sheet not available or cut refuses the run.
fn render_calcgrid(id: &str, definition: &Json, skip_empty: bool) -> Result<Rendered, Error> {
    let out = moqui_core::service::call::sync_checked(
        "org.moqui.calc.CalcServices.render#CalcDocument",
        &BTreeMap::from([("definitionId".into(), Value::string(id))]),
        &moqui_core::service::call::CallOptions::default(),
    )?;
    let bytes = match out.get("contentBytes") {
        Some(Value::Bytes(bytes)) => bytes.clone(),
        _ => return Err(fail("the CalcGrid document was not exported")),
    };
    let rows = out
        .get("rowCount")
        .map(moqui_lib::object::to_plain_string)
        .and_then(|count| count.parse::<usize>().ok())
        .unwrap_or(0);
    let title = jtext(definition, "title", "CalcGrid").to_string();
    let link = format!("/apps/dashboards/CalcGrid?definitionId={}", url_component(id));
    if rows == 0 && skip_empty {
        return Ok(Rendered {
            files: Vec::new(),
            mime: "application/octet-stream",
            extension: "",
            empty: true,
            html: String::new(),
            title,
            link,
            rows,
        });
    }
    let name = out
        .get("filename")
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
        .unwrap_or("CalcGrid.xlsx")
        .to_string();
    Ok(Rendered {
        files: vec![(name, bytes)],
        mime: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        extension: "xlsx",
        empty: rows == 0,
        html: String::new(),
        title,
        link,
        rows,
    })
}
/// A value as one component of a URL: unreserved characters as they are, every other byte percent-encoded.
fn url_component(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            use std::fmt::Write;
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}
fn live_link(id: &str, dashboard: &Json) -> String {
    let component = url_component;
    let mut link = format!("/apps/dashboards/Dashboard?definitionId={}", component(id));
    for key in ["from", "thru"] {
        if let Some(value) = dashboard["range"][key].as_str() {
            link.push_str(&format!("&{key}={}", component(value)));
        }
    }
    if let Some(variables) = dashboard["variableValues"].as_object() {
        for (name, value) in variables {
            for value in value
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_else(|| std::slice::from_ref(value))
            {
                if value.is_null() {
                    continue;
                }
                link.push_str(&format!(
                    "&{}={}",
                    component(&format!("var-{name}")),
                    component(&value.as_str().map(str::to_string).unwrap_or_else(|| value.to_string()))
                ));
            }
        }
    }
    if let Some(filters) = dashboard["filters"].as_array().filter(|filters| !filters.is_empty()) {
        link.push_str(&format!(
            "&filtersJson={}",
            component(&Json::Array(filters.clone()).to_string())
        ));
    }
    let root = moqui_core::web::webapp_root_url("webroot", true, None);
    format!("{}{link}", root.trim_end_matches('/'))
}
fn frames_empty(frames: &[Json]) -> bool {
    frames.iter().all(|frame| {
        frame["fields"].as_array().is_none_or(|fields| {
            fields.iter().all(|field| {
                field["values"]
                    .as_array()
                    .is_none_or(|values| values.iter().all(Json::is_null))
            })
        })
    })
}
fn csv_cell(v: &Json) -> String {
    let text = if let Some(s) = v.as_str() {
        s.to_owned()
    } else if v.is_null() {
        String::new()
    } else {
        v.to_string()
    };
    // a text cell by the one rule of CSV made for a person (SEC-SCR-89); a number is a number
    let text = if v.is_string() {
        moqui_lib::string::csv_formula_guarded(&text).into_owned()
    } else {
        text
    };
    format!("\"{}\"", text.replace('"', "\"\""))
}
fn csv_frames(frames: &[Json]) -> String {
    let mut out = String::new();
    for frame in frames {
        let Some(fields) = frame["fields"].as_array() else {
            continue;
        };
        out.push_str(
            &fields
                .iter()
                .map(|f| csv_cell(&f["name"]))
                .collect::<Vec<_>>()
                .join(","),
        );
        out.push_str("\r\n");
        let len = fields
            .iter()
            .map(|f| f["values"].as_array().map_or(0, Vec::len))
            .max()
            .unwrap_or(0);
        for row in 0..len {
            out.push_str(
                &fields
                    .iter()
                    .map(|f| csv_cell(&f["values"][row]))
                    .collect::<Vec<_>>()
                    .join(","),
            );
            out.push_str("\r\n");
        }
        out.push_str("\r\n");
    }
    out
}
/// One table of a data export: a table panel's frames, with a file name and a sheet name unique in the export.
struct ExportTable {
    file: String,
    #[cfg_attr(not(feature = "xlsx"), allow(dead_code))]
    sheet: String,
    frames: Vec<Json>,
}

/// The panel ids of a layout, in the order the layout lists them.
fn layout_order(layout: &Json, out: &mut Vec<String>) {
    match layout {
        Json::Object(map) => {
            if let Some(id) = map.get("panelId").and_then(Json::as_str) {
                if !out.iter().any(|seen| seen == id) {
                    out.push(id.to_owned());
                }
            }
            for value in map.values() {
                layout_order(value, out);
            }
        }
        Json::Array(items) => {
            for item in items {
                layout_order(item, out);
            }
        }
        _ => {}
    }
}

/// The tables a CSV or xlsx export writes, in layout order: each table panel, or, for dashboards with no table
/// panel, each panel with data, so a chart-only dashboard still exports its numbers.
fn export_tables(dashboards: &[Json]) -> Vec<ExportTable> {
    let kind = |panel: &Json| jtext(panel, "visualization", jtext(panel, "type", "")).to_owned();
    let has_frames = |panel: &Json| panel["frames"].as_array().is_some_and(|frames| !frames.is_empty());
    let mut panels = Vec::new();
    for dashboard in dashboards {
        let Some(map) = dashboard["panels"].as_object() else {
            continue;
        };
        let mut order = Vec::new();
        layout_order(&dashboard["layout"], &mut order);
        order.retain(|id| map.contains_key(id));
        for id in map.keys() {
            if !order.contains(id) {
                order.push(id.clone());
            }
        }
        let any_table = map.values().any(|panel| kind(panel) == "table");
        for id in order {
            let panel = &map[&id];
            let wanted = if any_table {
                kind(panel) == "table"
            } else {
                has_frames(panel)
            };
            if wanted {
                panels.push((id, panel));
            }
        }
    }
    let mut files = std::collections::BTreeSet::new();
    let mut sheets = std::collections::BTreeSet::new();
    let mut tables = Vec::new();
    for (id, panel) in panels {
        let title = jtext(panel, "title", &id).trim().to_owned();
        let title = if title.is_empty() { id.clone() } else { title };
        let stem = title
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '-'
                }
            })
            .collect::<String>()
            .split('-')
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("-")
            .chars()
            .take(60)
            .collect::<String>();
        let file = unique(if stem.is_empty() { "table" } else { &stem }, &mut files, 64);
        // Excel sheet names are at most 31 characters, without : \ / ? * [ or ].
        let sheet = title
            .chars()
            .map(|c| if ":\\/?*[]".contains(c) { ' ' } else { c })
            .collect::<String>()
            .trim()
            .chars()
            .take(31)
            .collect::<String>();
        let sheet = unique(if sheet.is_empty() { "Table" } else { &sheet }, &mut sheets, 31);
        tables.push(ExportTable {
            file,
            sheet,
            frames: panel["frames"].as_array().cloned().unwrap_or_default(),
        });
    }
    tables
}

/// `name`, or `name` with a number added, not yet in `taken` (compared without case) and at most `limit` characters.
fn unique(name: &str, taken: &mut std::collections::BTreeSet<String>, limit: usize) -> String {
    let mut candidate = name.chars().take(limit).collect::<String>();
    let mut number = 1;
    while taken.contains(&candidate.to_lowercase()) {
        number += 1;
        let suffix = format!("-{number}");
        let keep = limit.saturating_sub(suffix.chars().count());
        candidate = format!("{}{suffix}", name.chars().take(keep).collect::<String>());
    }
    taken.insert(candidate.to_lowercase());
    candidate
}

/// Where one file of a multi-file export is saved: the location's name with the table's file name added.
fn file_location(location: &str, file: &str, count: usize) -> String {
    if count <= 1 {
        return location.to_owned();
    }
    let name = file.rsplit_once('.').map_or(file, |(name, _)| name);
    match location.rsplit_once('.') {
        Some((stem, extension)) if !extension.contains('/') && !stem.is_empty() && !stem.ends_with('/') => {
            format!("{stem}-{name}.{extension}")
        }
        _ => format!("{location}-{file}"),
    }
}

/// Several export files as one zip, for a single download.
fn zip_files(files: &[(String, Vec<u8>)]) -> Result<Vec<u8>, Error> {
    use std::io::Write;
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in files {
        zip.start_file(
            name.as_str(),
            zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
        )
        .map_err(fail)?;
        zip.write_all(bytes).map_err(fail)?;
    }
    Ok(zip.finish().map_err(fail)?.into_inner())
}

/// One sheet per table, named for its panel. A panel with several frames stacks them, a blank row between.
#[cfg(feature = "xlsx")]
fn xlsx_tables(tables: &[ExportTable]) -> Result<Vec<u8>, Error> {
    let mut book = moqui_core::workbook::WorkbookWriter::new()?;
    let plain = book.style(&moqui_core::workbook::CellStyle::default());
    for table in tables {
        let sheet = book.add_sheet(&table.sheet)?;
        let mut top = 1i32;
        for frame in &table.frames {
            let Some(fields) = frame["fields"].as_array() else {
                continue;
            };
            let mut height = 0;
            for (col, field) in fields.iter().enumerate() {
                let col = i32::try_from(col + 1).map_err(fail)?;
                book.text(sheet, top, col, jtext(field, "name", ""), plain)?;
                if let Some(values) = field["values"].as_array() {
                    height = height.max(values.len());
                    for (row, value) in values.iter().enumerate() {
                        let row = top + i32::try_from(row + 1).map_err(fail)?;
                        if let Some(number) = value.as_f64() {
                            book.number(sheet, row, col, number, plain)?;
                        } else {
                            book.text(sheet, row, col, value.as_str().unwrap_or(""), plain)?;
                        }
                    }
                }
            }
            top += i32::try_from(height + 2).map_err(fail)?;
        }
    }
    if tables.is_empty() {
        book.add_sheet("Sheet1")?;
    }
    Ok(book.to_xlsx()?)
}
#[cfg(not(feature = "xlsx"))]
fn xlsx_tables(_: &[ExportTable]) -> Result<Vec<u8>, Error> {
    Err(fail("xlsx is not built into this host"))
}
/// The bundled country outline of geomap panels (Natural Earth 110m, from world-atlas).
const OUTLINE: &str = "component://webroot/screen/webroot/libs/naturalearth/countries-110m.json";
fn print_document(ec: &ExecutionContext, title: &str, dashboards: &[Json], options: &Json) -> Result<String, Error> {
    let resource = ec.factory().resource();
    let mut scripts = String::new();
    for path in [
        "component://webroot/screen/webroot/libs/vue/vue.runtime.global.prod.js",
        "component://webroot/screen/webroot/libs/chartjs/chart.umd.min.js",
        "component://webroot/screen/webroot/libs/marked/marked.umd.min.js",
        "component://webroot/screen/webroot/libs/dompurify/purify.min.js",
        "component://webroot/screen/webroot/js/WebrootReport.js",
    ] {
        let bytes = resource
            .location_bytes(path)?
            .ok_or_else(|| fail(format!("missing report renderer {path}")))?;
        let source = String::from_utf8(bytes)
            .map_err(fail)?
            .replace("</script", "<\\/script");
        scripts.push_str(&format!("<script>{source}</script>"));
    }
    // A geomap's outline goes in only when a panel needs it; without it the map draws its points alone.
    let geomap = dashboards.iter().any(|dashboard| {
        dashboard["panels"]
            .as_object()
            .is_some_and(|panels| panels.values().any(|panel| panel["visualization"] == "geomap"))
    });
    if geomap {
        match resource.location_bytes(OUTLINE) {
            Ok(Some(bytes)) => scripts.push_str(&format!(
                "<script>window.moquiReportGeo={};</script>",
                String::from_utf8_lossy(&bytes).replace('<', "\\u003c")
            )),
            Ok(None) => tracing::error!(path = OUTLINE, "report map outline is missing; drawing maps without it"),
            Err(error) => {
                tracing::error!(path = OUTLINE, %error, "report map outline failed to load; drawing maps without it")
            }
        }
    }
    let renderer = resource
        .location_bytes("component://framework/template/report/PrintReport.js")?
        .ok_or_else(|| fail("missing offline print renderer"))?;
    let renderer = String::from_utf8(renderer)
        .map_err(fail)?
        .replace("</script", "<\\/script");
    let data = serde_json::to_string(&json!({"title":title,"dashboards":dashboards,
        "rows":options["layout"] == "rows" || options["layout"] == "onePanelPerRow",
        "appendix":options["appendix"] == true || options["tableAppendix"] == true}))
    .map_err(fail)?
    .replace('<', "\\u003c");
    let orientation = if options["orientation"] == "landscape" {
        "landscape"
    } else {
        "portrait"
    };
    let paper = if options["paper"] == "a4" { "A4" } else { "letter" };
    // a report's own commentary (a digest's few words), as written: text, never markup
    let commentary = options["commentary"]
        .as_str()
        .map(str::trim)
        .filter(|commentary| !commentary.is_empty())
        .map(|commentary| {
            format!(
                r#"<p class="commentary">{}</p>"#,
                escape(commentary).replace('\n', "<br>")
            )
        })
        .unwrap_or_default();
    Ok(format!(
        r#"<!doctype html><html><head><meta charset="UTF-8"><meta name="moqui-report" content="1"><title>{}</title>
<style>@page{{size:{paper} {orientation};margin:12mm}}:root{{--q-primary:#1976d2;--q-positive:#218838;--q-warning:#b8860b;--q-info:#008c9e;--q-negative:#c62828;--q-secondary:#687580;--q-accent:#8e44ad}}
body{{font:13px sans-serif;color:#222;background:white;color-scheme:light}}section,article{{break-inside:avoid;min-width:0}}.print-dashboard{{break-before:page}}.print-dashboard:first-child{{break-before:auto}}.print-auto{{display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:12px}}.print-grid{{display:grid;grid-template-columns:repeat(24,minmax(0,1fr));gap:12px}}.print-chart{{height:260px;overflow:hidden}}canvas{{max-width:100%;height:260px!important}}.m-report-panel{{padding:8px;border:1px solid #ddd;margin-bottom:12px}}.m-report-panel>div:first-child{{font-weight:bold;margin-bottom:8px}}.m-report-panel>div:first-child button,.m-report-panel>div:first-child a{{display:none}}.text-h4{{font-size:28px}}table{{border-collapse:collapse;width:100%;font-size:11px}}th,td{{border:1px solid #ddd;padding:4px;text-align:left;overflow-wrap:anywhere}}pre{{white-space:pre-wrap}}.range,.notice{{color:#555}}.appendix{{break-before:page}}</style>
<script>window.moquiReportRendered=false;window.moqui={{}};window.moquiPrintData={data};window.addEventListener('error',event=>{{window.moquiReportError=String(event.message)}});</script>{scripts}</head><body><h1>{}</h1>{commentary}<div id="report"></div><script>{renderer}</script></body></html>"#,
        escape(title),
        escape(title)
    ))
}

fn preview_report(ec: &ExecutionContext, _: &ServiceInfo<'_>, p: &Parameters) -> Result<Parameters, Error> {
    let mode = if text(p, "renderMode").is_empty() {
        "pdf"
    } else {
        text(p, "renderMode")
    };
    let result = render(ec, text(p, "definitionId"), mode, false, Some(p))?;
    crate::audit_export(
        if text(p, "panelId").is_empty() {
            "report"
        } else {
            "panel"
        },
        result.extension,
        text(p, "definitionId"),
        result.rows,
        &[],
    );
    let names: Vec<_> = result.files.iter().map(|(name, _)| name.clone()).collect();
    // Several CSV tables download together as one zip; one file downloads as itself.
    let (bytes, mime, filename) = download(&result)?;
    Ok(out(
        json!({"contentBase64":base64::engine::general_purpose::STANDARD.encode(&bytes),"contentType":mime,"filename":filename,"files":names,"empty":result.empty}),
    ))
}
fn send_report(ec: &ExecutionContext, _: &ServiceInfo<'_>, p: &Parameters) -> Result<Parameters, Error> {
    let schedule = owned(ec, text(p, "screenScheduledId"))?;
    deliver(ec, &schedule, false, None)
}
fn run_scheduled(ec: &ExecutionContext, _: &ServiceInfo<'_>, p: &Parameters) -> Result<Parameters, Error> {
    // The internal ScreenScheduled runner is the caller; this service is never exposed remotely.
    let _authz = ec.disable_authz();
    let row = crate::report_schedule::read(&entity(ec)?, text(p, "screenScheduledId"), false)?
        .ok_or_else(|| fail("schedule not found"))?;
    drop(_authz);
    deliver(ec, &row, true, None)
}

struct SuspendedGroups(Vec<moqui_core::transaction::TransactionManager>);
impl SuspendedGroups {
    fn resume_all(&mut self) -> Result<(), Error> {
        let mut first = None;
        while let Some(tx) = self.0.pop() {
            if let Err(error) = tx.resume() {
                tracing::error!(%error,"could not resume a report caller transaction");
                if first.is_none() {
                    first = Some(error);
                }
            }
        }
        first.map_or(Ok(()), Err)
    }
}
impl Drop for SuspendedGroups {
    fn drop(&mut self) {
        let _ = self.resume_all();
    }
}
fn with_suspended_groups<T>(
    facade: &moqui_core::entity::EntityFacade,
    body: impl FnOnce() -> Result<T, Error>,
) -> Result<T, Error> {
    let mut suspended = SuspendedGroups(Vec::new());
    for (_, _, transactions) in facade.groups() {
        if transactions.suspend()? {
            suspended.0.push(transactions.clone());
        }
    }
    if let Some(tx) = facade.sim_transactions() {
        if tx.suspend()? {
            suspended.0.push(tx);
        }
    }
    let result = body();
    let resumed = suspended.resume_all();
    match (result, resumed) {
        (Err(error), _) | (_, Err(error)) => Err(error),
        (Ok(result), Ok(())) => Ok(result),
    }
}

fn database_now(tx: &moqui_core::transaction::TransactionManager) -> Result<i64, Error> {
    tx.with_connection(|connection| {
        let rows = connection.query("SELECT CURRENT_TIMESTAMP AS report_now", &[])?;
        let value = rows
            .first()
            .and_then(|row| row.get("report_now"))
            .ok_or_else(|| fail("report lease database clock is unavailable"))?;
        moqui_core::user::value_millis(value)
            .or_else(|| moqui_core::user::value_millis(&moqui_lib::object::basic_convert(value, "Timestamp").value))
            .ok_or_else(|| fail("report lease database clock could not be read"))
    })
}

fn owns_lease(row: &moqui_core::entity::EntityValue, token: &str, now: i64) -> bool {
    same_run(row, token)
        && row
            .get("leaseExpireDate")
            .and_then(moqui_core::user::value_millis)
            .is_some_and(|until| until > now)
}

fn same_run(row: &moqui_core::entity::EntityValue, token: &str) -> bool {
    row.get("leaseToken")
        .and_then(Value::as_str)
        .is_some_and(|held| moqui_lib::codec::constant_time_eq(held.as_bytes(), token.as_bytes()))
}

struct ReportLease {
    factory: std::sync::Weak<moqui_core::context::ExecutionContextFactory>,
    id: String,
    token: String,
    owner: String,
    definition: String,
    scheduled: bool,
    stop: std::sync::mpsc::Sender<()>,
    worker: Option<std::thread::JoinHandle<()>>,
    lost: std::sync::Arc<std::sync::atomic::AtomicBool>,
}
impl ReportLease {
    fn start(
        factory: &std::sync::Arc<moqui_core::context::ExecutionContextFactory>,
        id: &str,
        token: &str,
        owner: &str,
        definition: &str,
        scheduled: bool,
    ) -> Self {
        let (stop, receiver) = std::sync::mpsc::channel();
        let lost = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let weak = std::sync::Arc::downgrade(factory);
        let run_id = token.to_string();
        let schedule_id = id.to_string();
        let expected_owner = owner.to_string();
        let expected_definition = definition.to_string();
        let failed = std::sync::Arc::clone(&lost);
        let worker=std::thread::Builder::new().name("report-lease".into()).spawn(moqui_core::context::framework_thread(move||{
            let _suppressed=moqui_core::telemetry::suppress();
            while matches!(receiver.recv_timeout(std::time::Duration::from_secs(30)),Err(std::sync::mpsc::RecvTimeoutError::Timeout)){
                let result=weak.upgrade().ok_or_else(||fail("report factory stopped")).and_then(|factory|renew_lease(&factory,&schedule_id,&run_id,&expected_owner,&expected_definition,scheduled));
                if let Err(error)=result{failed.store(true,std::sync::atomic::Ordering::Release);tracing::error!(schedule=%schedule_id,%error,"report lease renewal failed; further delivery is blocked");break;}
            }
        }));
        let worker = match worker {
            Ok(worker) => Some(worker),
            Err(error) => {
                lost.store(true, std::sync::atomic::Ordering::Release);
                tracing::error!(schedule=id,%error,"report lease worker could not start");
                None
            }
        };
        Self {
            factory: std::sync::Arc::downgrade(factory),
            id: id.into(),
            token: token.into(),
            owner: owner.into(),
            definition: definition.into(),
            scheduled,
            stop,
            worker,
            lost,
        }
    }
    fn check(&self) -> Result<(), Error> {
        if self.lost.load(std::sync::atomic::Ordering::Acquire) {
            return Err(fail("report lease was lost; delivery is blocked"));
        }
        let factory = self.factory.upgrade().ok_or_else(|| fail("report factory stopped"))?;
        renew_lease(
            &factory,
            &self.id,
            &self.token,
            &self.owner,
            &self.definition,
            self.scheduled,
        )
    }
}
impl Drop for ReportLease {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(worker) = self.worker.take() {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while !worker.is_finished() && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            if worker.is_finished() {
                let _ = worker.join();
            }
        }
    }
}
fn renew_lease(
    factory: &std::sync::Arc<moqui_core::context::ExecutionContextFactory>,
    id: &str,
    token: &str,
    owner: &str,
    definition: &str,
    scheduled: bool,
) -> Result<(), Error> {
    let context = factory.new_context();
    let _entered = context.enter();
    let facade = entity(&context)?;
    // Rendering may be long: reauthenticate in a fresh context before every renewal/effect
    // rather than carrying the initial owner's authorization cache through the delivery.
    let account = {
        let _metadata = context.disable_authz();
        facade
            .find("moqui.security.UserAccount")?
            .use_cache(false)
            .eq("userId", Value::string(owner))
            .one()?
            .ok_or_else(|| fail("report owner no longer exists"))?
    };
    moqui_core::user::internal_login_user(account.get("username").and_then(Value::as_str).unwrap_or(""))?;
    crate::definitions::read(&context, definition)?;
    let _metadata = context.disable_authz();
    let tx = facade.transactions_for(LOCK)?;
    tx.run(
        moqui_core::transaction::TransactionAttribute::ForceNew,
        Some(std::time::Duration::from_secs(5)),
        || {
            let now = database_now(&tx)?;
            let schedule =
                crate::report_schedule::read(&facade, id, true)?.ok_or_else(|| fail("report schedule disappeared"))?;
            if schedule.get("reportOwnerUserId").and_then(Value::as_str) != Some(owner)
                || schedule.get("reportDefinitionId").and_then(Value::as_str) != Some(definition)
                || scheduled && schedule.get("paused").and_then(Value::as_str) == Some("Y")
            {
                return Err(fail("report schedule changed while rendering; delivery is blocked"));
            }
            let mut lease = facade
                .find(LOCK)?
                .eq("screenScheduledId", Value::string(id))
                .for_update(true)
                .one()?
                .ok_or_else(|| fail("report lease disappeared"))?;
            if !owns_lease(&lease, token, now) {
                return Err(fail("report lease was replaced or expired; delivery is blocked"));
            }
            lease.set("leaseExpireDate", moqui_core::user::stamp_value(now + 600_000));
            lease.update(&facade)
        },
    )
}
/// One message of a report: the rendered files attached, to the address line given (one recipient's own address for a
/// business schedule), with the dashboard's picture inline when there is one.
fn mail(
    template: &str,
    to: &str,
    rendered: &Rendered,
    schedule: &moqui_core::entity::EntityValue,
    image: Option<Vec<u8>>,
    checked: bool,
) -> Result<Parameters, Error> {
    let image_id = "report-image@moqui";
    let inline: Vec<Value> = image
        .into_iter()
        .map(|image| {
            Value::Map(indexmap::IndexMap::from_iter([
                ("contentId".into(), Value::string(image_id)),
                ("fileName".into(), Value::string("dashboard.png")),
                ("contentType".into(), Value::string("image/png")),
                ("contentBytes".into(), Value::Bytes(image)),
            ]))
        })
        .collect();
    let attachments = rendered
        .files
        .iter()
        .map(|(name, bytes)| {
            Value::Map(indexmap::IndexMap::from_iter([
                ("fileName".into(), Value::string(name)),
                ("contentType".into(), Value::string(rendered.mime)),
                ("contentBytes".into(), Value::Bytes(bytes.clone())),
            ]))
        })
        .collect();
    let mut body = indexmap::IndexMap::from_iter([
        ("reportLink".into(), Value::string(&rendered.link)),
        (
            "title".into(),
            Value::string(
                schedule
                    .get("emailSubject")
                    .and_then(Value::as_str)
                    .filter(|subject| !subject.is_empty())
                    .unwrap_or(&rendered.title),
            ),
        ),
        (
            "emailSubject".into(),
            schedule
                .get("emailSubject")
                .cloned()
                .unwrap_or_else(|| Value::string(&rendered.title)),
        ),
    ]);
    if !inline.is_empty() {
        body.insert("reportImageCid".into(), Value::string(image_id));
    }
    let parameters = BTreeMap::from([
        ("emailTemplateId".into(), Value::string(template)),
        ("toAddresses".into(), Value::string(to)),
        ("attachments".into(), Value::List(attachments)),
        ("inlineAttachments".into(), Value::List(inline)),
        ("createEmailMessage".into(), Value::Bool(false)),
        ("bodyParameters".into(), Value::Map(body)),
    ]);
    let options = moqui_core::service::call::CallOptions {
        ignore_transaction: Some(true),
        require_new_transaction: Some(true),
        no_remember_parameters: true,
        // an error an earlier recipient's call left on the context does not stop this one, as an alert's mail call
        ignore_previous_error: true,
        ..Default::default()
    };
    // unchecked, the answer stands with the errors the call added left on the context, for the caller to read its
    // deliveryOutcome and take them off (delivery.rs send_each)
    Ok(if checked {
        moqui_core::service::call::sync_checked(
            "org.moqui.mail.EmailServices.send#EmailTemplate",
            &parameters,
            &options,
        )?
    } else {
        moqui_core::service::call::sync_with("org.moqui.mail.EmailServices.send#EmailTemplate", &parameters, &options)?
    })
}

/// Run a schedule: a cron occurrence (`scheduled`), the owner's Send now, or a retry of an occurrence's failed
/// recipients. A business schedule (delivery.rs) sends each recipient their own message after checking each one, under
/// an occurrence that records every outcome; a technical one sends as before.
pub(crate) fn deliver(
    ec: &ExecutionContext,
    schedule: &moqui_core::entity::EntityValue,
    scheduled: bool,
    retry: Option<&crate::delivery::Retry>,
) -> Result<Parameters, Error> {
    let facade = entity(ec)?;
    let id = schedule
        .get("screenScheduledId")
        .and_then(Value::as_str)
        .ok_or_else(|| fail("schedule id missing"))?;
    // a workbook's SQL was asked about when it was saved, and the schedule has nobody to ask; who sends it now is asked, here,
    // as the renders are in sign-ins the server makes
    if !scheduled {
        let definition_id = schedule.get("reportDefinitionId").and_then(Value::as_str);
        crate::definitions::ask_for_sql(ec, definition_id.unwrap_or(""))?;
    }
    let _sql = moqui_core::service::SavedSql::enter();
    let tx = facade.transactions_for(LOCK)?;
    let token = moqui_core::entity::uuid_v4()?;
    let expected_owner = if scheduled { None } else { Some(viewer()?) };
    let claimed = tx.run(moqui_core::transaction::TransactionAttribute::ForceNew, None, || {
        let _authz = ec.disable_authz();
        // The cron instant this run is the occurrence of, which keys a business schedule's occurrence.
        let mut instant = None;
        // Lock the existing parent even on the first run, when no lock row has been loaded yet.
        let current =
            crate::report_schedule::read(&facade, id, true)?.ok_or_else(|| fail("report schedule disappeared"))?;
        if expected_owner
            .as_deref()
            .is_some_and(|owner| current.get("reportOwnerUserId").and_then(Value::as_str) != Some(owner))
        {
            return Err(fail("report schedule not found for this owner"));
        }
        if scheduled && current.get("paused").and_then(Value::as_str) == Some("Y") {
            return Ok(None);
        }
        // paused for its owner's sake (the owner disabled, or a transfer not yet taken up): nothing is sent, by Send
        // now or a retry either, until the new owner resumes it, which checks the recipients again
        if current
            .get("pausedReason")
            .and_then(Value::as_str)
            .is_some_and(|reason| !reason.is_empty())
            && current.get("paused").and_then(Value::as_str) == Some("Y")
        {
            return Err(fail(
                "SCHEDULE_PAUSED: the report schedule is paused until its new owner resumes it",
            ));
        }
        let now = database_now(&tx)?;
        if scheduled
            && (current
                .get("fromDate")
                .and_then(moqui_core::user::value_millis)
                .is_some_and(|from| from > now)
                || current
                    .get("thruDate")
                    .and_then(moqui_core::user::value_millis)
                    .is_some_and(|thru| thru <= now))
        {
            return Ok(None);
        }
        let mut lock = facade
            .find(LOCK)?
            .eq("screenScheduledId", Value::string(id))
            .for_update(true)
            .one()?
            .ok_or_else(|| fail("report schedule has no lease record"))?;
        if scheduled {
            let cron =
                moqui_lib::cron::Cron::parse(current.get("cronExpression").and_then(Value::as_str).unwrap_or(""))
                    .map_err(fail)?;
            let zoned = jiff::Timestamp::from_millisecond(now)
                .map_err(fail)?
                .to_zoned_datetime(moqui_core::service::job_time_zone());
            let Some(previous) = cron.last_at_or_before(&zoned) else {
                return Ok(None);
            };
            if lock
                .get("lastRunTime")
                .and_then(moqui_core::user::value_millis)
                .is_some_and(|last| last >= previous.timestamp().as_millisecond())
            {
                return Ok(None);
            }
            instant = Some(previous.timestamp().as_millisecond());
        }
        if lock
            .get("leaseExpireDate")
            .and_then(moqui_core::user::value_millis)
            .is_some_and(|until| until > now)
        {
            return Ok(None);
        }
        lock.set("screenScheduledId", Value::string(id));
        lock.set("leaseExpireDate", moqui_core::user::stamp_value(now + 600_000));
        lock.set("leaseToken", Value::string(&token));
        lock.update(&facade)?;
        Ok(Some((current, now, instant)))
    })?;
    let Some((schedule, now, instant)) = claimed else {
        return Ok(out(json!({"skipped":true,"reason":"report already running"})));
    };
    // A business schedule is held to owner equivalence and keeps an occurrence with each recipient's outcome.
    let business = crate::delivery::business(ec, &schedule);
    let occurrence: Result<Option<String>, Error> = if !business {
        Ok(None)
    } else if let Some(retry) = retry {
        crate::delivery::reopen_occurrence(ec, &facade, &retry.occurrence_id)
            .map(|()| Some(retry.occurrence_id.clone()))
    } else {
        crate::delivery::open_occurrence(ec, &facade, &schedule, instant, now).map(Some)
    };
    let occurrence_id = occurrence.as_ref().ok().cloned().flatten();
    let mut renders = 0_i64;
    let lease = ReportLease::start(
        ec.factory(),
        id,
        &token,
        schedule.get("reportOwnerUserId").and_then(Value::as_str).unwrap_or(""),
        schedule.get("reportDefinitionId").and_then(Value::as_str).unwrap_or(""),
        scheduled,
    );
    let mut attempted = false;
    let result = with_suspended_groups(&facade, || -> Result<Parameters, Error> {
        if let Err(error) = &occurrence {
            return Err(fail(format!("report occurrence could not be recorded: {error}")));
        }
        // Its owner disabled or gone, a business schedule pauses until a transfer hands it to a new owner.
        if business && crate::delivery::owner_inactive(ec, &facade, &schedule, now) {
            crate::delivery::pause_for_owner(ec, &facade, id);
            return Ok(out(json!({"skipped":true,"reason":"owner-inactive"})));
        }
        lease.check()?;
        let owner = schedule
            .get("reportOwnerUserId")
            .and_then(Value::as_str)
            .ok_or_else(|| fail("report owner missing"))?;
        let account = {
            let _authz = ec.disable_authz();
            facade
                .find("moqui.security.UserAccount")?
                .eq("userId", Value::string(owner))
                .one()?
                .ok_or_else(|| fail("report owner no longer exists"))?
        };
        let context = ec.factory().new_context();
        let _entered = context.enter();
        moqui_core::user::internal_login_user(account.get("username").and_then(Value::as_str).unwrap_or(""))?;
        let definition_id = schedule
            .get("reportDefinitionId")
            .and_then(Value::as_str)
            .ok_or_else(|| fail("report definition missing"))?;
        // an owner-mode schedule reaches anyone but its owner only while the owner holds the group delivery grant, as
        // send_each asks; refused before anything is rendered or sent (SEC-TLS-105)
        let owner_name = account.get("username").and_then(Value::as_str).unwrap_or("");
        if !business
            && delivers_to_others(
                owner,
                schedule.get("userId").and_then(Value::as_str).unwrap_or(""),
                schedule.get("userGroupId").and_then(Value::as_str).unwrap_or(""),
            )
            && !crate::delivery::holds_as(ec, owner_name, crate::delivery::GROUP_ARTIFACT, "create")
        {
            return Err(fail(
                "GROUP_DELIVERY_DENIED: the schedule's owner may not deliver a report to other users",
            ));
        }
        let rendered = render(
            &context,
            definition_id,
            schedule.get("renderMode").and_then(Value::as_str).unwrap_or("pdf"),
            schedule.get("noResultsAbort").and_then(Value::as_str) == Some("Y"),
            None,
        )?;
        if business {
            renders += 1;
        }
        if rendered.empty && schedule.get("noResultsAbort").and_then(Value::as_str) == Some("Y") {
            return Ok(out(json!({"skipped":true,"reason":"empty report"})));
        }
        let mut destination_errors = Vec::new();
        let mut destinations = 0;
        let mut delivered = Vec::new();
        if let Some(location) = schedule
            .get("saveToLocation")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            destinations += 1;
            lease.check()?;
            let written = (|| {
                let permissions = ec.factory().new_context();
                let _entered = permissions.enter();
                moqui_core::user::internal_login_user(account.get("username").and_then(Value::as_str).unwrap_or(""))?;
                require_file_delivery()?;
                attempted = true;
                // Each file is its own write: one that fails is reported and the others are still saved.
                let mut written = Vec::new();
                let mut failed = Vec::new();
                for (name, bytes) in &rendered.files {
                    let target = file_location(location, name, rendered.files.len());
                    let roots = moqui_core::context::report_save_roots(context.factory());
                    let checked = match moqui_core::context::report_save_location_problem(&target, &roots) {
                        Some(problem) => Err(moqui_core::context::Error::new(problem)),
                        None => context.factory().resource().write_bytes(&target, bytes),
                    };
                    match checked {
                        Ok(()) => written.push(format!("file:{target}")),
                        Err(error) => {
                            tracing::error!(schedule=id,location=%target,%error,"report file delivery failed; other files and destinations continue");
                            failed.push(format!("{target}: {error}"));
                        }
                    }
                }
                Ok::<_, Error>((written, failed))
            })();
            match written {
                Ok((written, failed)) => {
                    delivered.extend(written);
                    if !failed.is_empty() {
                        destination_errors.push(format!("file delivery: {}", failed.join("; ")));
                    }
                }
                Err(error) => {
                    tracing::error!(schedule=id,%error,"report file delivery failed; other destinations continue");
                    destination_errors.push(format!("file delivery: {error}"));
                }
            }
        }
        if let Some(template) = schedule
            .get("emailTemplateId")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            destinations += 1;
            lease.check()?;
            let emailed = if business {
                let owner_name = account.get("username").and_then(Value::as_str).unwrap_or("");
                let mode = schedule.get("renderMode").and_then(Value::as_str).unwrap_or("pdf");
                crate::delivery::send_each(
                    &crate::delivery::Sending {
                        ec: &context,
                        facade: &facade,
                        schedule: &schedule,
                        occurrence_id: occurrence_id.as_deref().unwrap_or(""),
                        now,
                        only: retry.map(|retry| &retry.users),
                        first: &rendered,
                        render: &|locale| render_as(ec, owner_name, Some(locale), definition_id, mode, false),
                        check: &|| lease.check(),
                        // a picture or a document carries the dashboard's picture inline; a data export carries its files
                        mail: &|address, rendered| {
                            let image = match rendered.extension {
                                "png" => rendered.files.first().map(|(_, bytes)| bytes.clone()),
                                "pdf" => match moqui_core::screen::PdfRenderer::render_png(&rendered.html) {
                                    Ok(image) => Some(image),
                                    // the picture could not be made, so no message was: not sent
                                    Err(error) => {
                                        return Ok(out(json!({"deliveryOutcome": "not-sent",
                                            "notSentReason": format!("the report's picture could not be made: {error}")})))
                                    }
                                },
                                _ => None,
                            };
                            mail(template, address, rendered, &schedule, image, false)
                        },
                    },
                    &mut attempted,
                    &mut renders,
                )
            } else {
                (|| -> Result<Vec<String>, Error> {
                    let mut recipients = Vec::new();
                    let _authz = context.disable_authz();
                    if let Some(user) = schedule.get("userId").and_then(Value::as_str) {
                        if let Some(account) = facade
                            .find("moqui.security.UserAccount")?
                            .use_cache(false)
                            .eq("userId", Value::string(user))
                            .one()?
                        {
                            if account.get("disabled").and_then(Value::as_str) != Some("Y")
                                && !account
                                    .get("terminateDate")
                                    .and_then(moqui_core::user::value_millis)
                                    .is_some_and(|date| date <= now)
                            {
                                if let Some(address) = account
                                    .get("emailAddress")
                                    .and_then(Value::as_str)
                                    .filter(|s| !s.is_empty())
                                {
                                    recipients.push(address.to_owned());
                                }
                            }
                        }
                    }
                    if let Some(group) = schedule.get("userGroupId").and_then(Value::as_str) {
                        for account in facade
                            .find("moqui.security.UserGroupMemberUser")?
                            .use_cache(false)
                            .eq("userGroupId", Value::string(group))
                            .list()?
                            .iter()
                        {
                            if account
                                .get("fromDate")
                                .and_then(moqui_core::user::value_millis)
                                .is_some_and(|date| date > now)
                                || account
                                    .get("thruDate")
                                    .and_then(moqui_core::user::value_millis)
                                    .is_some_and(|date| date <= now)
                            {
                                continue;
                            }
                            if account.get("disabled").and_then(Value::as_str) != Some("Y")
                                && !account
                                    .get("terminateDate")
                                    .and_then(moqui_core::user::value_millis)
                                    .is_some_and(|date| date <= now)
                            {
                                if let Some(address) = account
                                    .get("emailAddress")
                                    .and_then(Value::as_str)
                                    .filter(|s| !s.is_empty())
                                {
                                    recipients.push(address.to_owned());
                                }
                            }
                        }
                    }
                    drop(_authz);
                    recipients.sort();
                    recipients.dedup();
                    if recipients.is_empty() {
                        return Err(fail("report has no deliverable email recipients"));
                    }
                    // the dashboard's picture inline; a CalcGrid workbook has none, only its file
                    let image = if let Some((_, bytes)) = rendered.files.first().filter(|_| rendered.extension == "png")
                    {
                        Some(bytes.clone())
                    } else if rendered.html.is_empty() {
                        None
                    } else {
                        Some(moqui_core::screen::PdfRenderer::render_png(&rendered.html).map_err(fail)?)
                    };
                    lease.check()?;
                    attempted = true;
                    let mail = mail(template, &recipients.join(","), &rendered, &schedule, image, true)?;
                    if mail
                        .get("sendError")
                        .and_then(Value::as_str)
                        .is_some_and(|message| !message.is_empty())
                    {
                        return Err(fail("report email delivery failed"));
                    }
                    if mail.get("messageId").and_then(Value::as_str).is_none_or(str::is_empty) {
                        return Err(fail("report email did not produce a delivery message id"));
                    }
                    Ok(recipients)
                })()
            };
            match emailed {
                Ok(recipients) => delivered.extend(recipients),
                Err(error) => {
                    tracing::error!(schedule=id,template,%error,"report email delivery failed; other destinations continue");
                    destination_errors.push(format!("email delivery: {error}"));
                }
            }
        }
        if !delivered.is_empty() {
            crate::audit_export(
                "scheduled",
                rendered.extension,
                definition_id,
                rendered.rows,
                &delivered,
            );
        }
        if destinations == 0 {
            return Err(fail("report schedule has no delivery destination"));
        }
        if !destination_errors.is_empty() {
            return Err(fail(destination_errors.join("; ")));
        }
        Ok(out(json!({"sent":true})))
    });
    drop(lease);
    let released = tx.run(moqui_core::transaction::TransactionAttribute::ForceNew, None, || {
        let _authz = ec.disable_authz();
        if let Some(mut lock) = facade
            .find(LOCK)?
            .eq("screenScheduledId", Value::string(id))
            .for_update(true)
            .one()?
        {
            if !same_run(&lock, &token) {
                return Ok(());
            }
            lock.set("leaseExpireDate", Value::Null);
            lock.set("leaseToken", Value::Null);
            // Once an external effect was attempted, do not automatically duplicate it in the
            // same cron period. Failed destinations remain visible in the service job outcome.
            if result.is_ok() || attempted {
                lock.set("lastRunTime", Value::I64(now));
            }
            lock.update(&facade)?;
        }
        Ok(())
    });
    if let Err(error) = released {
        tracing::error!(schedule=id,%error,"could not release report schedule lease");
    }
    if let Some(occurrence_id) = &occurrence_id {
        crate::delivery::close_occurrence(ec, &facade, occurrence_id, &result, renders);
    }
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exports_keep_rows_and_guard_formulas() {
        let frames =
            vec![json!({"fields":[{"name":"name","values":["=BAD","<name>"]},{"name":"value","values":[3,null]}]})];
        let csv = csv_frames(&frames);
        assert!(csv.contains("\"'=BAD\",\"3\""));
        assert!(csv.contains("\"<name>\",\"\""));
        assert_eq!(escape("<script>"), "&lt;script&gt;");
        assert_eq!(csv_cell(&json!(-3)), "\"-3\"");
        assert_eq!(csv_cell(&json!("-3x")), "\"'-3x\"");
        assert_eq!(csv_cell(&json!(" =1")), "\"' =1\"");
        assert!(frames_empty(&[json!({"fields":[{"name":"value","values":[null]}]})]));
        assert!(!frames_empty(&[json!({"fields":[{"name":"value","values":[0]}]})]));
    }

    #[test]
    fn panel_exports_select_before_querying_and_links_keep_frozen_context() {
        let mut dashboard = json!({"body":{"panels":{"selected":{"queries":[{"datasetId":"public"}]},"other":{"queries":[{"datasetId":"private"}]}},
            "layout":{"type":"grid","items":[{"panelId":"other","x":0,"y":0,"w":12,"h":1},{"panelId":"selected","x":12,"y":0,"w":12,"h":1}]}}});
        crate::select_panel(&mut dashboard, "selected").unwrap();
        assert_eq!(dashboard["body"]["panels"].as_object().unwrap().len(), 1);
        assert!(dashboard["body"]["panels"].get("other").is_none());
        assert_eq!(
            dashboard["body"]["layout"],
            json!({"type":"autoGrid","items":[{"panelId":"selected"}]}),
            "the single-panel layout names no other panel"
        );
        assert!(crate::select_panel(&mut dashboard, "missing").is_err());
        assert!(crate::select_panel(&mut json!({"body":5}), "selected").is_err());
        let link = live_link(
            "id with%value",
            &json!({"range":{"from":"2026-10-26T00:00:00Z","thru":"2026-10-27T00:00:00Z"},"variableValues":{"status":["Approved","Held"],"literal":"%26"},"filters":[{"datasetId":"visible","query":{"field":{"name":"status","op":"eq","value":"Approved"}}}]}),
        );
        assert!(link.contains("definitionId=id%20with%25value"));
        assert!(link.contains("from=2026-10-26T00%3A00%3A00Z"));
        assert!(link.contains("var-literal=%2526"));
        assert!(link.contains("var-status=Approved"));
        assert!(link.contains("var-status=Held"));
        assert!(link.contains("filtersJson=%5B%7B"));
        assert!(link.contains("%22datasetId%22%3A%22visible%22"));
    }

    #[test]
    fn lease_ownership_does_not_clear_a_newer_runner() {
        let facade = moqui_core::testing::open();
        let mut row = facade.make_value(LOCK).unwrap();
        row.set("leaseToken", Value::string("new"));
        row.set("leaseExpireDate", moqui_core::user::stamp_value(200));
        assert!(!same_run(&row, "old"));
        assert!(same_run(&row, "new"));
        assert!(owns_lease(&row, "new", 100));
        assert!(!owns_lease(&row, "new", 200));
    }

    #[test]
    fn a_paused_schedule_is_reread_after_the_discovery_snapshot() {
        // Test workers are reused: isolate transaction/cache TLS and model discovery and
        // the later pause as separate committed operations, as separate callers do.
        std::thread::spawn(|| {
            let context = moqui_core::context::ExecutionContextFactory::test_context();
            let _entered = context.enter();
            let tape = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let facade = moqui_core::testing::open_with(
                &moqui_core::testing::framework_dir(),
                moqui_core::testing::Options {
                    tape: Some(tape.clone()),
                    ..Default::default()
                },
            );
            context.factory().set_entity(facade.clone());
            let tx = facade.transactions_for(SCHEDULE).unwrap();
            let snapshot = {
                let _authz = context.disable_authz();
                tx.run(moqui_core::transaction::TransactionAttribute::ForceNew, None, || {
                    let mut row = facade.make_value(SCHEDULE)?;
                    row.set("screenScheduledId", Value::string("paused-snapshot"));
                    row.set("paused", Value::string("N"));
                    row.create(&facade)
                })
                .unwrap();
                let snapshot = tx
                    .run(moqui_core::transaction::TransactionAttribute::ForceNew, None, || {
                        facade
                            .find(SCHEDULE)?
                            .use_cache(false)
                            .eq("screenScheduledId", Value::string("paused-snapshot"))
                            .one()
                    })
                    .unwrap()
                    .unwrap();
                assert_eq!(snapshot.get("paused").and_then(Value::as_str), Some("N"));
                let changed = tx
                    .run(moqui_core::transaction::TransactionAttribute::ForceNew, None, || {
                        facade
                            .find(SCHEDULE)?
                            .eq("screenScheduledId", Value::string("paused-snapshot"))
                            .update_all([("paused".into(), Value::string("Y"))])
                    })
                    .unwrap();
                assert_eq!(changed, 1);
                let current = tx
                    .run(moqui_core::transaction::TransactionAttribute::ForceNew, None, || {
                        facade
                            .find(SCHEDULE)?
                            .for_update(true)
                            .eq("screenScheduledId", Value::string("paused-snapshot"))
                            .one()
                    })
                    .unwrap()
                    .unwrap();
                assert_eq!(
                    current.get("paused").and_then(Value::as_str),
                    Some("Y"),
                    "pause must be committed before the stale snapshot is delivered"
                );
                snapshot
            };
            tape.lock().unwrap().clear();
            let result = deliver(&context, &snapshot, true, None).unwrap();
            assert_eq!(result.get("skipped"), Some(&Value::Bool(true)));
            let statements = tape.lock().unwrap();
            assert!(
                statements
                    .iter()
                    .any(|sql| sql.contains("screen_scheduled") && sql.contains("FOR UPDATE")),
                "{statements:?}"
            );
            assert!(
                !statements.iter().any(|sql| sql.contains("CURRENT_TIMESTAMP")),
                "paused discovery must stop before lease clock/claim: {statements:?}"
            );
        })
        .join()
        .unwrap();
    }

    #[test]
    fn a_report_schedule_keeps_its_report_facts_on_its_own_row() {
        std::thread::spawn(|| {
            let context = moqui_core::context::ExecutionContextFactory::test_context();
            let _entered = context.enter();
            let facade = moqui_core::testing::open_with(
                &moqui_core::testing::framework_dir(),
                moqui_core::testing::Options::default(),
            );
            context.factory().set_entity(facade.clone());
            let _authz = context.disable_authz();
            let id = "split-schedule";
            let tx = facade.transactions_for(SCHEDULE).unwrap();
            tx.run(moqui_core::transaction::TransactionAttribute::ForceNew, None, || {
                let mut row = facade.make_value(SCHEDULE)?;
                row.set("screenScheduledId", Value::string(id));
                row.set("cronExpression", Value::string("0 0 0 * * ?"));
                row.set("paused", Value::string("N"));
                row.set("reportDefinitionId", Value::string("split-dashboard"));
                row.set("reportOwnerUserId", Value::string("SPLIT_OWNER"));
                row.set("deliveryMode", Value::string("personal"));
                row.set("versionNumber", Value::I64(1));
                crate::report_schedule::save(&facade, &row, true)?;
                let screen = facade
                    .find(SCHEDULE)?
                    .use_cache(false)
                    .eq("screenScheduledId", Value::string(id))
                    .one()?
                    .expect("the screen schedule");
                assert!(screen.get("reportOwnerUserId").is_none());
                assert_eq!(
                    screen.get("cronExpression").and_then(Value::as_str),
                    Some("0 0 0 * * ?")
                );
                let mut read = crate::report_schedule::read(&facade, id, false)?.expect("the schedule");
                assert_eq!(
                    read.get("reportOwnerUserId").and_then(Value::as_str),
                    Some("SPLIT_OWNER")
                );
                assert_eq!(read.get("deliveryMode").and_then(Value::as_str), Some("personal"));
                read.set("paused", Value::string("Y"));
                read.set("pausedReason", Value::string("owner-disabled"));
                read.set("versionNumber", Value::I64(2));
                crate::report_schedule::save(&facade, &read, false)?;
                let report = facade
                    .find(crate::report_schedule::REPORT)?
                    .use_cache(false)
                    .eq("screenScheduledId", Value::string(id))
                    .one()?
                    .expect("the report schedule");
                assert_eq!(
                    report.get("pausedReason").and_then(Value::as_str),
                    Some("owner-disabled")
                );
                assert_eq!(crate::delivery::number(report.get("versionNumber")), Some(2));
                let again = crate::report_schedule::read(&facade, id, false)?.expect("the schedule");
                assert_eq!(again.get("paused").and_then(Value::as_str), Some("Y"));
                let owned = crate::report_schedule::owned_by(&facade, "SPLIT_OWNER")?;
                assert_eq!(owned.len(), 1);
                assert!(crate::report_schedule::owned_by(&facade, "SOMEONE_ELSE")?.is_empty());
                Ok(())
            })
            .unwrap();
        })
        .join()
        .unwrap();
    }

    fn table_dashboards() -> Vec<Json> {
        let frame = |name: &str, value: i64| json!({"fields":[{"name":name,"values":["a","b"]},{"name":"total","values":[value,2]}]});
        vec![
            json!({"layout":{"type":"grid","items":[{"panelId":"z-orders"},{"panelId":"chart"},{"panelId":"a-items"}]},"panels":{
                "a-items":{"title":"Items / day","visualization":"table","frames":[frame("item",1),frame("store",9)]},
                "chart":{"title":"Trend","visualization":"timeseries","frames":[frame("time",3)]},
                "z-orders":{"title":"Orders","visualization":"table","frames":[frame("order",5)]}}}),
            json!({"panels":{"again":{"title":"Orders","visualization":"table","frames":[frame("order",7)]}}}),
        ]
    }

    #[test]
    fn exports_write_one_table_per_table_panel_in_layout_order() {
        let tables = export_tables(&table_dashboards());
        let files: Vec<_> = tables.iter().map(|table| table.file.as_str()).collect();
        assert_eq!(files, ["Orders", "Items-day", "Orders-2"]);
        let sheets: Vec<_> = tables.iter().map(|table| table.sheet.as_str()).collect();
        assert_eq!(sheets, ["Orders", "Items   day", "Orders-2"]);
        assert_eq!(tables[1].frames.len(), 2, "a panel keeps all of its frames");
        // Without a table panel every panel with data is exported, so a chart dashboard still has numbers.
        let charts = export_tables(&[
            json!({"panels":{"chart":{"visualization":"bar","frames":[{"fields":[]}]},"note":{"visualization":"text","frames":[]}}}),
        ]);
        assert_eq!(charts.len(), 1);
        assert_eq!(charts[0].file, "chart");
        // The rule is per dashboard: a chart dashboard next to one with a table still exports its numbers.
        let mixed = export_tables(&[
            json!({"panels":{"chart":{"visualization":"bar","frames":[{"fields":[]}]}}}),
            json!({"panels":{"rows":{"visualization":"table","frames":[{"fields":[]}]},"line":{"visualization":"timeseries","frames":[{"fields":[]}]}}}),
        ]);
        let files: Vec<_> = mixed.iter().map(|table| table.file.as_str()).collect();
        assert_eq!(files, ["chart", "rows"]);
        let long = unique(
            &"x".repeat(40),
            &mut std::collections::BTreeSet::from(["x".repeat(31)]),
            31,
        );
        assert_eq!(long.chars().count(), 31);
        assert!(long.ends_with("-2"));
    }

    #[test]
    fn multi_file_exports_save_beside_the_location_and_zip_for_download() {
        assert_eq!(
            file_location("dbresource://r/sales.csv", "Orders.csv", 1),
            "dbresource://r/sales.csv"
        );
        assert_eq!(
            file_location("dbresource://r/sales.csv", "Orders.csv", 2),
            "dbresource://r/sales-Orders.csv"
        );
        assert_eq!(
            file_location("dbresource://r.d/sales", "Orders.csv", 2),
            "dbresource://r.d/sales-Orders.csv"
        );
        let zipped = zip_files(&[("a.csv".into(), b"1".to_vec()), ("b.csv".into(), b"2".to_vec())]).unwrap();
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zipped)).unwrap();
        assert_eq!(archive.len(), 2);
        let mut text = String::new();
        std::io::Read::read_to_string(&mut archive.by_name("b.csv").unwrap(), &mut text).unwrap();
        assert_eq!(text, "2");
    }

    #[test]
    fn a_calcgrid_document_is_scheduled_as_its_workbook_only() {
        let calcgrid = json!({"type": "calcgrid"});
        let dashboard = json!({"type": "dashboard"});
        assert!(schedulable_type("calcgrid") && schedulable_type("dashboard") && schedulable_type("report"));
        assert!(!schedulable_type("dataset") && !schedulable_type("alert"));
        assert_eq!(default_mode(&calcgrid), "xlsx");
        assert_eq!(default_mode(&dashboard), "pdf");
        assert!(validate_definition_mode(&calcgrid, "xlsx").is_ok());
        assert!(validate_definition_mode(&calcgrid, "pdf").is_err());
        assert!(validate_definition_mode(&dashboard, "pdf").is_ok());
        assert!(validate_definition_mode(&dashboard, "doc").is_err());
        assert_eq!(url_component("a b/c"), "a%20b%2Fc");
    }

    #[cfg(feature = "xlsx")]
    #[test]
    fn xlsx_has_one_named_sheet_per_table_panel() {
        use calamine::Reader;
        let bytes = xlsx_tables(&export_tables(&table_dashboards())).unwrap();
        let mut book = calamine::open_workbook_auto_from_rs(std::io::Cursor::new(bytes)).unwrap();
        assert_eq!(book.sheet_names(), ["Orders", "Items   day", "Orders-2"]);
        let items = book.worksheet_range("Items   day").unwrap();
        assert_eq!(items.get_value((0, 0)).unwrap().to_string(), "item");
        assert_eq!(items.get_value((1, 1)).unwrap().to_string(), "1");
        // The second frame starts after the first frame's two rows and a blank row.
        assert_eq!(items.get_value((4, 0)).unwrap().to_string(), "store");
        assert_eq!(items.get_value((5, 1)).unwrap().to_string(), "9");
    }
}
