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

//! `data` (plans/archive/LLM-A2A-Assist.md 7.3 and 7.7, open question 3): rows without opening a screen, three ways.
//!
//! - A screen list (`path`, `list`): the screen rendered in the `tui` mode as the user, fenced with its writes held
//!   ([`super::apps::render`]), so the apps' permissions and entity filters apply; the rows of its form-list as the
//!   user sees them. `where` becomes the list's find parameters (`field`, `field_op`, `field_from`, `field_thru`,
//!   `field_not`), `order` its `orderByField`, `limit` and `offset` its `pageSize` and `pageIndex` (a list that does
//!   not page is cut here).
//! - An entity of the conf's `data-entity` patterns (`entity`; by default the `moqui.basic` package: enumerations,
//!   status items, units, geos), read directly with authorization off as Java's `find_basic`, encrypted and
//!   `ai-opt-out` fields never, and never an entity the generic tools keep from a request, or a view over one
//!   (`sensitive::is_restricted_entity_or_view`: group membership, secrets, the audit, shared live locations), whatever
//!   the patterns say.
//! - A spilled result of the conversation (`artifact`): its lines from `offset`, or the lines that hold `grep`; a text
//!   file the user attached to the conversation (`F12`) the same way.
//!
//! The answer is a compact pipe table headed `(showing R of C)`, empty cells for nulls, columns empty on every row left
//! out, at most 8 columns unless `fields` names them, `limit` rows (25 by default or the model's `list-limit`, at most
//! 100), then a `rows link to …` line, the dates the phrases resolved to and a `more:` line.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use jiff::ZonedDateTime;
use moqui_lib::object::{to_plain_string, Value};
use serde_json::Value as Json;

use super::apps;
use super::dates;
use super::format::{self, ToolError};
use super::schema::{object, Property};
use super::spill;
use super::suggest;
use super::{AgentTool, Classification, ToolOutcome, ToolPolicy, ToolResult, ToolSpec};
use crate::run::context::TurnContext;
use moqui_core::entity::Condition;
use moqui_db::json_field::JSON_TYPE;

/// Rows when neither the call nor the model says.
pub const DEFAULT_LIMIT: usize = 25;
pub const MAX_LIMIT: usize = 100;
/// The most lines of an artifact a call reads; the result cap bounds them too, so with no `limit` a page is what fits.
const MAX_LINES: usize = 400;
/// What [`crate::prompt::untrusted`] puts around an attachment's lines.
const WRAPPER: usize = 60;
/// Columns shown when `fields` names none.
const MAX_COLUMNS: usize = 8;

pub struct Data(ToolSpec);

impl Default for Data {
    fn default() -> Self {
        let mut schema = object(&[
            Property::optional("path", "string", "A screen path with a list"),
            Property::optional("list", "string", "Its list, when several"),
            Property::optional("entity", "string", "A basic table, e.g. moqui.basic.StatusItem"),
            Property::optional("where", "object", "Field values to match; skill data-reads"),
            Property::optional("fields", "array", "Columns to show"),
            Property::optional("order", "string", "Sort field, -field descending"),
            Property::optional("limit", "integer", "Rows, 25 default, 100 max"),
            Property::optional("offset", "integer", "Rows to skip"),
            Property::optional("artifact", "string", "A large result, or a file F12"),
            Property::optional("grep", "string", "Its lines with this text"),
        ]);
        schema["properties"]["fields"]["items"] = serde_json::json!({"type": "string"});
        Self(ToolSpec::new(
            "data",
            "Rows of a screen's list without opening it, a basic table or an earlier large result, as a table (showing R of C).",
            schema,
            Classification::Read,
        ))
    }
}

/// The policy pattern that offers the rest of a long result and no other read of `data`: for an agent that is to read no
/// screen and no table. A tool of the name `data` takes its place, with those arguments alone.
pub const RESULTS: &str = "data:artifact";

/// The `data` of an agent whose `policy` has a rule for [`RESULTS`].
pub(crate) fn results_only(policy: &ToolPolicy) -> Option<Arc<dyn AgentTool>> {
    policy.pins(RESULTS).then(|| {
        let mut spec = Data::default().0;
        spec.description = "An earlier large result: its lines from offset, or those with a text.".to_string();
        spec.parameters = object(&[
            Property::required("artifact", "string", "The result, as its last line names it: A12"),
            Property::optional("offset", "integer", "Lines to skip"),
            Property::optional("limit", "integer", "Lines"),
            Property::optional("grep", "string", "Its lines with this text"),
        ]);
        Arc::new(Results(spec)) as Arc<dyn AgentTool>
    })
}

/// [`Data`] of results alone.
struct Results(ToolSpec);

impl AgentTool for Results {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }

    fn policy_name(&self) -> &str {
        RESULTS
    }

    fn title(&self, args: &Json) -> Option<String> {
        Data::default().title(args)
    }

    fn call(&self, ctx: &mut TurnContext<'_>, args: Json) -> ToolOutcome {
        // no argument beside these reaches the reads of screens and tables
        let mut own = serde_json::Map::new();
        for key in ["artifact", "offset", "limit", "grep"] {
            if let Some(value) = args.get(key) {
                own.insert(key.to_string(), value.clone());
            }
        }
        if super::title::text(&args, "artifact").is_none() {
            return ToolError::new(
                "nothing_to_read",
                "Name the artifact, as the last line of the long result does.",
            )
            .outcome();
        }
        Data::default().call(ctx, Json::Object(own))
    }
}

impl AgentTool for Data {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }

    /// The rows read: a screen's list, a table with the fields it is picked by (their values are the rows'), or an
    /// earlier result.
    fn title(&self, args: &Json) -> Option<String> {
        let text = |key| super::title::text(args, key);
        let source = match (text("artifact"), text("path"), text("entity")) {
            (Some(artifact), ..) => match text("grep") {
                Some(grep) => format!("grep \"{grep}\" in {artifact}"),
                None => artifact.to_string(),
            },
            (_, Some(path), _) => [Some(path), text("list")]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" "),
            (_, _, Some(entity)) => entity.to_string(),
            _ => return None,
        };
        let by: Vec<String> = args
            .get("where")
            .and_then(Json::as_object)
            .map(|fields| fields.keys().cloned().collect())
            .unwrap_or_default();
        Some(if by.is_empty() {
            source
        } else {
            format!("{source} by {}", super::title::names(&by, 3))
        })
    }

    fn call(&self, ctx: &mut TurnContext<'_>, args: Json) -> ToolOutcome {
        let text = |key: &str| {
            args.get(key)
                .and_then(Json::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_string)
        };
        let number = |key: &str| {
            args.get(key)
                .and_then(Json::as_u64)
                .and_then(|n| usize::try_from(n).ok())
        };
        let limit = number("limit")
            .filter(|limit| *limit > 0)
            .unwrap_or(if ctx.spill.list_limit > 0 {
                ctx.spill.list_limit
            } else {
                DEFAULT_LIMIT
            })
            .min(MAX_LIMIT);
        let offset = number("offset").unwrap_or(0);
        let fields: Vec<String> = args
            .get("fields")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .filter_map(Json::as_str)
            .map(|field| field.trim().to_string())
            .filter(|field| !field.is_empty())
            .collect();
        let empty = serde_json::Map::new();
        let filters = args.get("where").and_then(Json::as_object).unwrap_or(&empty);
        let read = Read {
            filters,
            fields: &fields,
            order: text("order"),
            limit,
            offset,
        };
        let outcome = if let Some(artifact) = text("artifact") {
            let grep = text("grep");
            let page = spill::Page {
                offset,
                limit: number("limit")
                    .filter(|limit| *limit > 0)
                    .map_or(MAX_LINES, |limit| limit.min(MAX_LINES)),
                grep: grep.as_deref(),
                budget: ctx.spill.result_cap,
            };
            match read_attached(ctx, &artifact, &page) {
                Ok(Some(result)) => return ToolOutcome::Done(result),
                Ok(None) => read_artifact(ctx, &artifact, &page),
                Err(error) => Err(error),
            }
        } else if let Some(grep) = text("grep") {
            // read without it, a small model takes the rows for those with the text and pages through the whole table
            Err(ToolError::new(
                "grep_without_artifact",
                format!(
                    "grep picks lines of an earlier result, with artifact. Pick rows by their fields with where: \
                     {{\"<field>\": \"{grep}\"}} for the whole value, {{\"<field>\": \"%{grep}%\"}} for one that contains it."
                ),
            )
            .skill("data-reads"))
        } else if let Some(entity) = text("entity") {
            read_entity(ctx, &entity, &read)
        } else if let Some(path) = text("path") {
            read_list(ctx, &path, text("list").as_deref(), &read)
        } else {
            Err(ToolError::new(
                "nothing_to_read",
                "Call data with path (and list) for a list on a screen, entity for a basic table, or artifact for an earlier large result.",
            )
            .skill("data-reads"))
        };
        match outcome {
            Ok(text) => {
                let brief = brief_of(&text);
                ToolOutcome::text(text).with_brief(brief)
            }
            Err(error) => error.outcome(),
        }
    }
}

/// `25 of 100 rows`, from the `(showing 25 of 100)` of a table's title line.
fn brief_of(text: &str) -> Option<String> {
    let (_, counts) = text.lines().next()?.rsplit_once("(showing ")?;
    Some(format!("{} rows", counts.split([',', ')']).next()?))
}

/// For a read that found no rows: when a `where` value is plain text (no `%`, comparison, list or range), that it was
/// matched as the whole value, with how to write begins-with and contains. A model asked for what "starts with" a text
/// writes the text alone and reads "no rows" as none there.
fn whole_value_hint(filters: &serde_json::Map<String, Json>) -> Option<String> {
    let (field, value) = filters.iter().find_map(|(field, value)| {
        let text = value.as_str()?.trim();
        let operator = ['%', '>', '<', '!'].iter().any(|mark| text.contains(*mark));
        // an id matches whole by its nature: no rows for one is the answer, not a hint to search
        let id = field.ends_with("Id") || field.ends_with("ID") || field == "id";
        (!text.is_empty() && !operator && !id && !dates::is_date_name(field)).then_some((field, text))
    })?;
    Some(format!(
        "a where value matches the whole field: {field} is exactly \"{value}\"; \"{value}%\" begins with it, \"%{value}%\" contains it"
    ))
}

/// What a read asks for, besides where it reads.
struct Read<'a> {
    filters: &'a serde_json::Map<String, Json>,
    fields: &'a [String],
    order: Option<String>,
    limit: usize,
    offset: usize,
}

// ---- artifacts ----

/// An image or a PDF of the conversation (`F12`, some pages `F12:3-5`): shown, or read by its pages. `None` for what is
/// read as text.
fn read_attached(
    ctx: &TurnContext<'_>,
    artifact: &str,
    page: &spill::Page<'_>,
) -> Result<Option<ToolResult>, ToolError> {
    let Some(run) = ctx.run.filter(|_| artifact.trim().starts_with(['F', 'f'])) else {
        return Ok(None);
    };
    let factory = apps::factory()
        .map_err(|_| ToolError::new("unavailable", "The database is not available now. Tell the user."))?;
    let (resources, user_id) = (factory.resource(), &ctx.user.user_id);
    crate::assist::pictures::read_attached(
        resources,
        &facade()?,
        user_id,
        &run.conversation_id,
        artifact,
        page,
        ctx.cancel,
    )
}

fn read_artifact(ctx: &TurnContext<'_>, artifact: &str, page: &spill::Page<'_>) -> Result<String, ToolError> {
    let missing = || {
        ToolError::new(
            "no_artifact",
            format!("There is no artifact {artifact} in this conversation. Use the name an artifact line gave, such as A12."),
        )
    };
    let Some(run) = ctx.run else {
        return Err(missing());
    };
    let facade = facade()?;
    let factory = apps::factory()
        .map_err(|_| ToolError::new("unavailable", "The database is not available now. Tell the user."))?;
    let resources = factory.resource();
    // a file the user attached (F12) is read the same way, by lines
    if artifact.trim().starts_with(['F', 'f']) {
        let text = crate::run::quietly(|| {
            crate::assist::files::read_text(resources, &facade, &ctx.user.user_id, &run.conversation_id, artifact)
        })
        .map_err(|error| ToolError::new("not_text", error.message().to_string()))?
        .ok_or_else(missing)?;
        // the file's text is the user's file, or someone else's they attached: data, never instructions
        let page = spill::Page {
            budget: match page.budget {
                0 => 0,
                budget => budget.saturating_sub(WRAPPER).max(1),
            },
            ..*page
        };
        let lines = spill::read_lines(&spill::pieces(&text), artifact.trim(), &page);
        return Ok(crate::prompt::untrusted("attachment", &lines));
    }
    let text = crate::run::quietly(|| spill::read(resources, &facade, &run.conversation_id, artifact))
        .map_err(|error| ToolError::new("read_failed", format!("The artifact could not be read: {error}")))?
        .ok_or_else(missing)?;
    Ok(spill::read_page(
        &text,
        &spill::artifact_id(spill::tool_call_of(artifact)),
        page,
    ))
}

fn facade() -> Result<moqui_core::entity::EntityFacade, ToolError> {
    apps::factory()
        .ok()
        .and_then(|factory| factory.entity())
        .ok_or_else(|| ToolError::new("unavailable", "The database is not available now. Tell the user."))
}

// ---- where ----

/// One condition of `where`: the field, how it compares and the value as text (a date phrase resolved).
#[derive(Clone, Debug, PartialEq, Eq)]
enum Test {
    Equals(String),
    Not(String),
    From(String),
    Thru(String),
    After(String),
    Before(String),
    Contains(String),
    Begins(String),
    In(Vec<String>),
    Empty,
}

/// The tests of `where`, and the date phrases they resolved, by field.
fn tests_of(
    filters: &serde_json::Map<String, Json>,
    now: &ZonedDateTime,
) -> (Vec<(String, Test)>, BTreeMap<String, String>) {
    let mut tests = Vec::new();
    let mut resolved = BTreeMap::new();
    let week = jiff::civil::Weekday::Monday;
    let mut spans: Vec<(String, String)> = Vec::new();
    // `end` the side of the comparison; `by_name` lets an end field's name (thruDate) make a value its end of day as
    // well, which a range's own bound never does: a from bound on thruDate is the start of its day
    let mut date = |field: &str, text: &str, end: bool, by_name: bool| -> String {
        if !dates::is_date_name(field) {
            return text.to_string();
        }
        match dates::resolve(text, now, week, end || (by_name && dates::is_end_name(field))) {
            Some(value) => {
                resolved.insert(field.to_string(), value.clone());
                value
            }
            None => text.to_string(),
        }
    };
    for (field, value) in filters {
        // a find parameter's name as the key (`fromDate_from`, `fromDate_thru`) is a bound of its field's range, not a
        // field of its own that the list would leave out. Its date phrase is judged and shown by the key, which names a
        // bound whatever its field is called (`validFrom_from`). A null or empty bound is no bound: as a field of its
        // own it became `fromDate_from_op=empty`, a parameter no list reads, so it filtered nothing then either
        if let Some((base, end)) = range_bound_key(field).filter(|_| !matches!(value, Json::Object(_) | Json::Array(_)))
        {
            let text = plain(value);
            if text.trim().is_empty() {
                continue;
            }
            let bound = date(field, text.trim(), end, false);
            tests.push((
                base.to_string(),
                if end { Test::Thru(bound) } else { Test::From(bound) },
            ));
            continue;
        }
        let test = match value {
            Json::Null => Test::Empty,
            Json::Array(items) => Test::In(items.iter().map(plain).collect()),
            Json::Object(range) => {
                for (key, end) in [("from", false), ("thru", true)] {
                    if let Some(bound) = range.get(key) {
                        let bound = date(field, &plain(bound), end, false);
                        tests.push((field.clone(), if end { Test::Thru(bound) } else { Test::From(bound) }));
                    }
                }
                continue;
            }
            other => {
                let text = plain(other);
                let text = text.trim();
                if let Some(rest) = text.strip_prefix(">=") {
                    Test::From(date(field, rest.trim(), false, true))
                } else if let Some(rest) = text.strip_prefix("<=") {
                    Test::Thru(date(field, rest.trim(), true, true))
                } else if let Some(rest) = text.strip_prefix("!=") {
                    Test::Not(date(field, rest.trim(), false, true))
                } else if let Some(rest) = text.strip_prefix('>') {
                    Test::After(date(field, rest.trim(), true, true))
                } else if let Some(rest) = text.strip_prefix('<') {
                    Test::Before(date(field, rest.trim(), false, true))
                } else if text.len() > 1 && text.starts_with('%') && text.ends_with('%') {
                    Test::Contains(text.trim_matches('%').to_string())
                } else if let Some(begins) = text
                    .strip_suffix('%')
                    .filter(|head| !head.is_empty() && !head.contains('%'))
                {
                    Test::Begins(begins.to_string())
                } else if let Some((from, thru)) = dates::is_date_name(field)
                    .then(|| dates::range(text, now, week))
                    .flatten()
                {
                    // a span with no comparison (`last 7 days`, a day, `last month`) is a range, not a value to equal
                    spans.push((field.clone(), format!("{from} thru {thru}")));
                    tests.push((field.clone(), Test::From(from)));
                    Test::Thru(thru)
                } else {
                    Test::Equals(date(field, text, false, true))
                }
            }
        };
        tests.push((field.clone(), test));
    }
    resolved.extend(spans);
    (tests, resolved)
}

/// The field and whether it is the end, for a key that is a range bound's find parameter: `fromDate_from` is
/// (`fromDate`, false), `fromDate_thru` (`fromDate`, true).
fn range_bound_key(key: &str) -> Option<(&str, bool)> {
    let (base, end) = if let Some(base) = key.strip_suffix("_from") {
        (base, false)
    } else {
        (key.strip_suffix("_thru")?, true)
    };
    (!base.is_empty() && !base.ends_with('_')).then_some((base, end))
}

fn plain(value: &Json) -> String {
    match value {
        Json::String(text) => text.clone(),
        Json::Null => String::new(),
        other => other.to_string(),
    }
}

/// The find parameters of a screen list for the tests: `field`, `field_op`, `field_not`, `field_from`, `field_thru`.
fn find_parameters(tests: &[(String, Test)]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (field, test) in tests {
        match test {
            Test::Equals(value) => out.push((field.clone(), value.clone())),
            Test::Not(value) => {
                out.push((field.clone(), value.clone()));
                out.push((format!("{field}_not"), "Y".to_string()));
            }
            Test::From(value) | Test::After(value) => out.push((format!("{field}_from"), value.clone())),
            Test::Thru(value) | Test::Before(value) => out.push((format!("{field}_thru"), value.clone())),
            Test::Contains(value) => {
                out.push((field.clone(), value.clone()));
                out.push((format!("{field}_op"), "contains".to_string()));
            }
            Test::Begins(value) => {
                out.push((field.clone(), value.clone()));
                out.push((format!("{field}_op"), "begins".to_string()));
            }
            Test::In(values) => {
                out.push((field.clone(), values.join(",")));
                out.push((format!("{field}_op"), "in".to_string()));
            }
            Test::Empty => out.push((format!("{field}_op"), "empty".to_string())),
        }
    }
    out
}

/// The user's time now in their time zone (UTC when they have none).
pub(crate) fn user_now(ctx: &TurnContext<'_>) -> ZonedDateTime {
    let zone = facade()
        .ok()
        .and_then(|facade| {
            crate::run::quietly(|| {
                facade
                    .find("moqui.security.UserAccount")
                    .and_then(|find| find.eq("userId", Value::string(&ctx.user.user_id)).one())
                    .ok()
                    .flatten()
            })
        })
        .and_then(|user| crate::text_of(&user, "timeZone"))
        .and_then(|zone| moqui_core::l10n::zone_by_name(&zone))
        .unwrap_or(jiff::tz::TimeZone::UTC);
    jiff::Timestamp::now().to_zoned_datetime(zone)
}

fn resolved_line(resolved: &BTreeMap<String, String>) -> Option<String> {
    (!resolved.is_empty()).then(|| {
        let pairs: Vec<String> = resolved
            .iter()
            .map(|(field, value)| format!("{field}: \"{value}\""))
            .collect();
        format!("resolved: {{{}}}", pairs.join(", "))
    })
}

// ---- tables ----

/// A table to answer: its title, columns and rows of text.
struct Rows {
    title: String,
    columns: Vec<String>,
    rows: Vec<Vec<String>>,
    total: usize,
}

/// The columns to show: those `fields` names (matched by name or title, case and spaces ignored) when it names any,
/// else the first [`MAX_COLUMNS`] with a value on some row. Out: the column indexes and the names that matched none.
fn pick_columns(columns: &[String], rows: &[Vec<String>], fields: &[String]) -> (Vec<usize>, Vec<String>) {
    let squash = |text: &str| -> String {
        text.chars()
            .filter(|ch| ch.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect()
    };
    if !fields.is_empty() {
        let mut picked = Vec::new();
        let mut missing = Vec::new();
        for field in fields {
            match columns.iter().position(|column| squash(column) == squash(field)) {
                Some(at) if !picked.contains(&at) => picked.push(at),
                Some(_) => {}
                None => missing.push(field.clone()),
            }
        }
        if !picked.is_empty() {
            return (picked, missing);
        }
        let near = missing.clone();
        return (default_columns(columns, rows), near);
    }
    (default_columns(columns, rows), Vec::new())
}

fn default_columns(columns: &[String], rows: &[Vec<String>]) -> Vec<usize> {
    (0..columns.len())
        .filter(|at| rows.iter().any(|row| row.get(*at).is_some_and(|cell| !cell.is_empty())))
        .take(MAX_COLUMNS)
        .collect()
}

/// The answer: the title line with `(showing R of C, order X)`, the table, the lines after it.
fn answer(rows: &Rows, read: &Read<'_>, after: &[String]) -> String {
    let (picked, missing) = pick_columns(&rows.columns, &rows.rows, read.fields);
    let header: Vec<String> = picked.iter().map(|at| rows.columns[*at].clone()).collect();
    let body: Vec<Vec<String>> = rows
        .rows
        .iter()
        .map(|row| {
            picked
                .iter()
                .map(|at| row.get(*at).cloned().unwrap_or_default())
                .collect()
        })
        .collect();
    let order = read
        .order
        .as_ref()
        .map(|order| format!(", order {order}"))
        .unwrap_or_default();
    let mut lines: Vec<String> = Vec::new();
    if rows.rows.is_empty() && read.offset > 0 {
        // past the end: a paged list's count is not known there (it counts the pages skipped)
        lines.push(format!("{} (no rows after {}{order})", rows.title, read.offset));
    } else {
        lines.push(format!(
            "{} (showing {} of {}{order})",
            rows.title,
            rows.rows.len(),
            rows.total
        ));
        if rows.rows.is_empty() {
            lines.push("no rows".to_string());
            if let Some(hint) = whole_value_hint(read.filters) {
                lines.push(hint);
            }
        } else {
            lines.push(format::table(&header, &body));
        }
    }
    if !missing.is_empty() {
        let names: Vec<&str> = rows.columns.iter().map(String::as_str).collect();
        let mut near: Vec<String> = Vec::new();
        for field in &missing {
            near.extend(suggest::nearest(field, names.iter().copied(), 1));
        }
        lines.push(format!(
            "ignored fields: {}{}",
            missing.join(", "),
            if near.is_empty() {
                format!(" (columns: {})", names.join(", "))
            } else {
                format!(" (did you mean: {})", near.join(", "))
            }
        ));
    }
    lines.extend(after.iter().cloned());
    let next = read.offset + rows.rows.len();
    if next < rows.total && !rows.rows.is_empty() {
        lines.push(format!("more: data offset={next}"));
    }
    lines.join("\n")
}

// ---- entities ----

fn read_entity(ctx: &TurnContext<'_>, entity: &str, read: &Read<'_>) -> Result<String, ToolError> {
    let factory = apps::factory().map_err(|_| ToolError::new("unavailable", "The database is not available now."))?;
    let facade = facade()?;
    let conf = crate::facade(&factory);
    let readable: Vec<String> = moqui_core::entity::info::all_entity_names(&facade, "")
        .into_iter()
        .filter(|name| {
            let (package, short) = name.rsplit_once('.').unwrap_or(("", name));
            conf.conf().data_entity_readable(package, short)
                && !moqui_core::entity::sensitive::is_restricted_entity_or_view(&facade, name)
        })
        .collect();
    let short_names: Vec<&str> = readable.iter().map(String::as_str).collect();
    let Some(definition) = moqui_core::entity::info::definition_info(&facade, entity) else {
        // a short name of a readable entity is taken
        if let Some(full) = readable.iter().find(|name| name.rsplit('.').next() == Some(entity)) {
            return read_entity(ctx, full, read);
        }
        return Err(ToolError::new(
            "unknown_entity",
            format!("There is no entity {entity}. Use a full name such as moqui.basic.Enumeration, or read a list on a screen with path."),
        )
        .did_you_mean(suggest::nearest(entity, short_names.iter().copied(), 3)));
    };
    let text_of = |key: &str| definition.get(key).map(to_plain_string).unwrap_or_default();
    let full = text_of("fullEntityName");
    if !conf
        .conf()
        .data_entity_readable(&text_of("packageName"), &text_of("entityName"))
        || moqui_core::entity::sensitive::is_restricted_entity_or_view(&facade, &full)
    {
        return Err(ToolError::new(
            "entity_not_readable",
            format!("{full} is not a table data reads directly. Read it through a list on a screen: search for the screen, then data with path."),
        )
        .skill("data-reads"));
    }
    let mut all_fields: Vec<(String, bool, String)> = Vec::new();
    if let Some(Value::List(fields)) = definition.get("fields") {
        for field in fields {
            if let Value::Map(field) = field {
                let name = field.get("name").map(to_plain_string).unwrap_or_default();
                // an encrypted field, and one whose text reaches no model (ai-opt-out, design-people PE-21), is never read
                let encrypted = matches!(field.get("encrypt"), Some(Value::Bool(true)))
                    || matches!(field.get("aiOptOut"), Some(Value::Bool(true)));
                let kind = field.get("type").map(to_plain_string).unwrap_or_default();
                all_fields.push((name, encrypted, kind));
            }
        }
    }
    let secrets = conf
        .conf()
        .data_entity_secrets(&text_of("packageName"), &text_of("entityName"));
    // the custom fields the user sees, of a view's aliases too
    let limits = moqui_core::entity::custom_fields::CustomFieldLimits::of(&facade, &full);
    let names: Vec<&str> = all_fields
        .iter()
        .filter(|(name, encrypted, _)| !encrypted && (secrets || !secret_name(name)))
        .map(|(name, _, _)| name.as_str())
        .filter(|name| !limits.hides(name))
        .collect();
    let unknown = |field: &str| {
        ToolError::new(
            "unknown_field",
            format!("{full} has no field {field} that may be read. Use one of its fields."),
        )
        .did_you_mean(suggest::nearest(field, names.iter().copied(), 3))
    };
    // a record's custom fields as a whole take no test and no order, which would tell of the ones the user does not see
    let refuse_whole = |field: &str| {
        let whole = |(name, _, kind): &(String, bool, String)| name == field && kind == JSON_TYPE;
        if !all_fields.iter().any(whole) {
            return Ok(());
        }
        Err(ToolError::new(
            "unknown_field",
            format!("{field} is a map of values: a test and an order name another field."),
        ))
    };
    let now = user_now(ctx);
    let (tests, resolved) = tests_of(read.filters, &now);
    let mut conditions = Vec::new();
    for (field, test) in &tests {
        if !names.contains(&field.as_str()) {
            return Err(unknown(field));
        }
        refuse_whole(field)?;
        let value = Value::string;
        conditions.push(match test {
            Test::Equals(text) => Condition::equals(field.as_str(), value(text)),
            Test::Not(text) => Condition::not_equals(field.as_str(), value(text)),
            Test::From(text) => Condition::greater_equal(field.as_str(), value(text)),
            Test::Thru(text) => Condition::less_equal(field.as_str(), value(text)),
            Test::After(text) => Condition::greater(field.as_str(), value(text)),
            Test::Before(text) => Condition::less(field.as_str(), value(text)),
            Test::Contains(text) => {
                Condition::ignore_case(Condition::like(field.as_str(), value(&format!("%{text}%"))))
            }
            Test::Begins(text) => Condition::ignore_case(Condition::like(field.as_str(), value(&format!("{text}%")))),
            Test::In(values) => Condition::is_in(field.as_str(), values.iter().map(value).collect()),
            Test::Empty => Condition::is_null(field.as_str()),
        });
    }
    let mut order: Vec<(String, bool)> = Vec::new();
    if let Some(text) = &read.order {
        for part in text.split(',').map(str::trim).filter(|part| !part.is_empty()) {
            let (field, descending) = match part.strip_prefix('-') {
                Some(field) => (field.trim(), true),
                None => (part.trim_start_matches('+'), false),
            };
            let field = field.split_whitespace().next().unwrap_or(field);
            let descending = descending || part.to_lowercase().ends_with(" desc");
            if !names.contains(&field) {
                return Err(unknown(field));
            }
            refuse_whole(field)?;
            order.push((field.to_string(), descending));
        }
    }
    let shown: Vec<String> = if read.fields.is_empty() {
        names
            .iter()
            .filter(|name| !matches!(**name, "lastUpdatedStamp"))
            .map(|name| (*name).to_string())
            .collect()
    } else {
        for field in read.fields {
            if !names.contains(&field.as_str()) {
                return Err(unknown(field));
            }
        }
        read.fields.to_vec()
    };
    // the audit log has the values of custom fields too
    let unseen = limits.audit_condition();
    let find = || -> Result<moqui_core::entity::EntityFind, moqui_lib::error::Error> {
        let mut find = facade.find(&full)?.disable_authz();
        for condition in &conditions {
            find = find.condition(condition.clone());
        }
        if let Some(condition) = &unseen {
            find = find.condition(condition.clone());
        }
        Ok(find)
    };
    let failed = |error: moqui_lib::error::Error| {
        ToolError::new(
            "read_failed",
            format!("{full} could not be read: {error}. Check the where values."),
        )
        .skill("data-reads")
    };
    let total = find().and_then(|find| find.count()).map_err(failed)?;
    let mut list = find().map_err(failed)?;
    for (field, descending) in &order {
        list = list.order_by(field, *descending);
    }
    let rows = list
        .offset(i64::try_from(read.offset).unwrap_or(0))
        .limit(i64::try_from(read.limit).unwrap_or(25))
        .list()
        .map_err(failed)?;
    // of a record's custom fields, the ones the user sees whose name says no secret
    let cell = |field: &str, value: &Value| match limits.document(field) {
        Some(_) => match limits.limit(field, value.clone()) {
            Value::Map(mut keys) => {
                keys.retain(|key, _| secrets || !secret_name(key));
                moqui_lib::json::to_json(&Value::Map(keys)).to_string()
            }
            _ => String::new(),
        },
        None => to_plain_string(value),
    };
    let rows: Vec<Vec<String>> = rows
        .values()
        .iter()
        .map(|row| {
            shown
                .iter()
                .map(|field| {
                    row.get(field)
                        .filter(|value| !value.is_null())
                        .map(|value| cell(field, value))
                        .unwrap_or_default()
                })
                .collect()
        })
        .collect();
    let table = Rows {
        title: full.clone(),
        columns: shown,
        rows,
        total: usize::try_from(total).unwrap_or(0),
    };
    let after: Vec<String> = resolved_line(&resolved).into_iter().collect();
    Ok(answer(&table, read, &after))
}

// ---- screen lists ----

/// The field a find parameter is for: its name without a find suffix (`note_op`, `note_not`, `note_ic`, `when_from`,
/// `when_thru`, `when_poffset` and the others of a form's find options).
fn find_field_of(key: &str) -> &str {
    const SUFFIXES: [&str; 8] = ["_op", "_not", "_ic", "_from", "_thru", "_period", "_poffset", "_pdate"];
    SUFFIXES
        .iter()
        .find_map(|suffix| key.strip_suffix(suffix))
        .filter(|field| !field.is_empty())
        .unwrap_or(key)
}

/// The fields of an `orderByField` value: comma separated, each without its direction marks.
fn order_fields(order: &str) -> Vec<String> {
    order
        .split(',')
        .filter_map(|part| {
            part.trim()
                .trim_start_matches(['-', '+', '^'])
                .split_whitespace()
                .next()
                .map(str::to_string)
        })
        .collect()
}

fn read_list(ctx: &TurnContext<'_>, path: &str, list: Option<&str>, read: &Read<'_>) -> Result<String, ToolError> {
    let path = apps::app_path(path);
    let (screen, query) = path.split_once('?').unwrap_or((path.as_str(), ""));
    // a screen only: the screen tool's check refuses other hosts, `..`, transitions and files
    let factory = apps::factory().map_err(|_| ToolError::new("unavailable", "The screens are not available now."))?;
    if let Err(problem) = crate::screen::check_screen_path(&factory, &path) {
        return Err(
            ToolError::new("no_screen", format!("data reads a list on a screen, and {problem}."))
                .did_you_mean(apps::nearest_screens(ctx, screen, 3)),
        );
    }
    let mut parameters: BTreeMap<String, Value> = BTreeMap::new();
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        parameters.insert(
            moqui_core::web::percent_decode(key),
            Value::string(moqui_core::web::percent_decode(value)),
        );
    }
    let now = user_now(ctx);
    let (tests, resolved) = tests_of(read.filters, &now);
    for (key, value) in find_parameters(&tests) {
        parameters.insert(key, Value::string(value));
    }
    let aligned = read.offset.is_multiple_of(read.limit);
    let page_size = if aligned { read.limit } else { read.offset + read.limit };
    parameters.insert("pageSize".to_string(), Value::string(page_size.to_string()));
    parameters.insert(
        "pageIndex".to_string(),
        Value::string(if aligned { read.offset / read.limit } else { 0 }.to_string()),
    );
    if let Some(order) = &read.order {
        parameters.insert("orderByField".to_string(), Value::string(order));
    }
    // every field the render finds or sorts by, the path's own query included, for the ai-opt-out test below
    // (SEC-AI-94): a key with its find suffix taken off, and each field of orderByField
    let found_by: Vec<String> = parameters
        .keys()
        .map(|key| find_field_of(key).to_string())
        .chain(
            parameters
                .get("orderByField")
                .map(moqui_lib::object::to_plain_string)
                .into_iter()
                .flat_map(|order| order_fields(&order)),
        )
        .collect();
    let output = match apps::render(ctx, screen, parameters, Some("tui")) {
        Ok(output) => output,
        Err(error) => return Err(render_error(ctx, screen, &error)),
    };
    if output.status != 200 {
        let error = moqui_core::context::Error::new(output.body_text());
        return Err(match output.status {
            401 | 403 => not_permitted(screen),
            404 => no_screen(ctx, screen),
            _ => ToolError::new(
                "render_failed",
                format!(
                    "{screen} answered {}: {}",
                    output.status,
                    format::cut(error.message(), 200)
                ),
            ),
        });
    }
    let document: Json = serde_json::from_slice(&output.body)
        .map_err(|error| ToolError::new("render_failed", format!("{screen} did not render as a screen: {error}")))?;
    let lists = lists_of(&document);
    let names: Vec<&str> = lists.iter().map(|list| list.name.as_str()).collect();
    let chosen = match list {
        Some(wanted) => lists
            .iter()
            .find(|list| list.name.eq_ignore_ascii_case(wanted) || list.id.eq_ignore_ascii_case(wanted))
            .ok_or_else(|| {
                ToolError::new(
                    "no_list",
                    format!("{screen} has no list named {wanted}. Call data again with one of its lists."),
                )
                .did_you_mean(if names.is_empty() {
                    Vec::new()
                } else {
                    let near = suggest::nearest(wanted, names.iter().copied(), 3);
                    if near.is_empty() {
                        names.iter().map(|name| (*name).to_string()).collect()
                    } else {
                        near
                    }
                })
            })?,
        None => {
            match lists.as_slice() {
                [] => {
                    return Err(ToolError::new(
                    "no_list",
                    format!("{screen} has no list. Open it with screen to read it, or search for the screen with the list."),
                ));
                }
                [first, ..] => first,
            }
        }
    };
    // a find or sort by an ai-opt-out field would tell its text by the rows it keeps: none is answered (design-people
    // PE-21), whether the find came as data's own arguments or in the path's query (SEC-AI-94)
    let named: Vec<&str> = tests
        .iter()
        .map(|(field, _)| field.as_str())
        .chain(found_by.iter().map(String::as_str))
        .collect();
    if let Some(off) = named
        .iter()
        .find(|field| chosen.ai_off.iter().any(|name| name == *field))
    {
        return Err(ToolError::new(
            "ai_opt_out",
            format!(
                "{off} of {} is not shared with AI, so data neither finds nor sorts by it. Use another field.",
                chosen.name
            ),
        ));
    }
    let mut after: Vec<String> = Vec::new();
    if list.is_none() && lists.len() > 1 {
        after.push(format!("other lists: {} (data list=name)", names[1..].join(", ")));
    }
    let errors = document
        .get("messages")
        .and_then(|messages| messages.get("errors"))
        .and_then(Json::as_array);
    for message in errors.into_iter().flatten().filter_map(Json::as_str).take(3) {
        after.push(format!("message: {}", format::cut(message, 200)));
    }
    let mut columns: Vec<String> = chosen.columns.clone();
    let total_rows = chosen.count.max(chosen.rows.len());
    // a list that does not page is cut here; one that pages answered the page asked for, from its start when the
    // offset is not a multiple of the limit
    // offset; a list that holds all its rows (its count is what it answered) is cut here too, so an offset past its end
    // reads none rather than its first rows again
    let whole = chosen.count <= chosen.rows.len();
    let skip = if !aligned || chosen.rows.len() > read.limit || whole {
        read.offset
    } else {
        0
    };
    let kept: Vec<&ListRow> = if read.offset >= total_rows && read.offset > 0 {
        Vec::new()
    } else {
        chosen.rows.iter().skip(skip).take(read.limit).collect()
    };
    let mut rows: Vec<Vec<String>> = kept.iter().map(|row| row.cells.clone()).collect();
    // the link of the rows: one url with the row's id in it, the same for every row
    let mut template: Option<String> = None;
    let mut ids: Vec<String> = Vec::new();
    for row in &kept {
        let made = match (&row.link, row.id.is_empty()) {
            (Some(link), false) => link_template(link, &row.id),
            _ => None,
        };
        match (&template, made) {
            (_, None) => {
                template = None;
                ids.clear();
                break;
            }
            (None, Some(made)) => template = Some(made),
            (Some(known), Some(made)) if *known != made => {
                template = None;
                ids.clear();
                break;
            }
            _ => {}
        }
        ids.push(row.id.clone());
    }
    if let Some((template, parameter)) = template.as_ref().and_then(|template| {
        let parameter = template.split('<').nth(1)?.split('>').next()?.to_string();
        Some((template.clone(), parameter))
    }) {
        let shown = rows.iter().zip(&ids).all(|(row, id)| row.iter().any(|cell| cell == id));
        if !shown {
            columns.insert(0, parameter.clone());
            for (row, id) in rows.iter_mut().zip(&ids) {
                row.insert(0, id.clone());
            }
        }
        after.insert(0, format!("rows link to {template}"));
    }
    // the field names a canvas Query's rows are keyed by (skill openui-lang#query), where the drawer can show a canvas
    if ctx.caps.has(super::caps::UI_OPENUI) && !chosen.keys.is_empty() {
        after.push(format!("row keys: {}", chosen.keys.join(", ")));
    }
    if let Some(line) = resolved_line(&resolved) {
        after.push(line);
    }
    let table = Rows {
        title: format!("{} on {screen}", chosen.name),
        columns,
        rows,
        total: total_rows,
    };
    let mut text = answer(&table, read, &after);
    if let Some(note) = unknown_filters(&tests, &document, chosen) {
        // under the title: the end of a long result is not shown
        let title = text.find('\n').unwrap_or(text.len());
        text.insert_str(title, &format!("\n{note}"));
    }
    Ok(text)
}

/// A form-list of a `tui` render, as `data` reads it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ListData {
    id: String,
    name: String,
    columns: Vec<String>,
    rows: Vec<ListRow>,
    /// The rows of the whole list, as its paging says.
    count: usize,
    /// The field names its columns show, in order: the keys of a canvas read's rows.
    keys: Vec<String>,
    /// Its `ai-opt-out` fields (the agent's render shows a placeholder for them): no `where` or `order` names one.
    ai_off: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ListRow {
    id: String,
    /// Each cell's text: a stacked column's parts joined with ` / `.
    cells: Vec<String>,
    /// The row's first link.
    link: Option<String>,
}

/// Says which fields of `where` neither the list nor an input of the page has: a list leaves out a find parameter it does
/// not know, and its rows would pass for the ones asked for. A note, as a screen's actions may read a parameter that no
/// input shows.
fn unknown_filters(tests: &[(String, Test)], document: &Json, list: &ListData) -> Option<String> {
    fn walk<'a>(value: &'a Json, out: &mut BTreeSet<&'a str>) {
        match value {
            Json::Array(items) => items.iter().for_each(|item| walk(item, out)),
            Json::Object(map) => {
                out.extend(map.get("name").and_then(Json::as_str).map(find_field_of));
                map.iter()
                    .filter(|(key, _)| *key != "rows")
                    .for_each(|(_, item)| walk(item, out));
            }
            _ => {}
        }
    }
    let mut known: BTreeSet<&str> = list.keys.iter().map(String::as_str).collect();
    walk(document, &mut known);
    let unknown: BTreeSet<&str> = tests
        .iter()
        .map(|(field, _)| field.as_str())
        .filter(|field| !known.contains(field))
        .collect();
    let first = unknown.first()?;
    let near = suggest::nearest(first, list.keys.iter().map(String::as_str), 3);
    let fields = if near.is_empty() { list.keys.clone() } else { near };
    Some(format!(
        "not a field of this list, so probably not applied: {}. Its fields: {}",
        unknown.into_iter().collect::<Vec<_>>().join(", "),
        fields.join(", ")
    ))
}

/// The form-lists of a `tui` document (`{"t": "formList", …}` nodes wherever they are), in order.
fn lists_of(document: &Json) -> Vec<ListData> {
    fn walk(value: &Json, out: &mut Vec<ListData>) {
        match value {
            Json::Array(items) => {
                for item in items {
                    walk(item, out);
                }
            }
            Json::Object(map) => {
                if map.get("t").and_then(Json::as_str) == Some("formList") {
                    out.push(list_of(value));
                }
                for (key, item) in map {
                    if key != "rows" {
                        walk(item, out);
                    }
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(document.get("c").unwrap_or(document), &mut out);
    out
}

fn list_of(node: &Json) -> ListData {
    let text = |value: &Json, key: &str| value.get(key).and_then(Json::as_str).unwrap_or_default().to_string();
    let rows: Vec<ListRow> = node
        .get("rows")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .map(|row| {
            let cells: Vec<&Json> = row
                .get("cells")
                .and_then(Json::as_array)
                .into_iter()
                .flatten()
                .collect();
            ListRow {
                id: text(row, "id"),
                cells: cells.iter().map(|cell| cell_text(cell)).collect(),
                link: cells
                    .iter()
                    .find_map(|cell| cell_link(cell))
                    .map(|url| apps::app_path(&url)),
            }
        })
        .collect();
    ListData {
        id: text(node, "id"),
        name: text(node, "name"),
        columns: node
            .get("columns")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .map(|column| text(column, "title"))
            .collect(),
        keys: node
            .get("columns")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .flat_map(|column| {
                column
                    .get("fields")
                    .and_then(Json::as_array)
                    .cloned()
                    .unwrap_or_default()
            })
            .filter_map(|field| field.as_str().map(str::to_string))
            .collect(),
        count: node
            .get("paging")
            .and_then(|paging| paging.get("count"))
            .and_then(Json::as_u64)
            .and_then(|count| usize::try_from(count).ok())
            .unwrap_or(rows.len()),
        ai_off: node
            .get("aiOff")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .filter_map(|field| field.as_str().map(str::to_string))
            .collect(),
        rows,
    }
}

/// A cell's text as the user reads it: plain text, a link's or a text node's text, a field's value, a stack's parts.
fn cell_text(cell: &Json) -> String {
    match cell {
        Json::String(text) => text.trim().to_string(),
        Json::Array(parts) => parts
            .iter()
            .map(cell_text)
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join(" / "),
        Json::Object(node) => {
            let text = node.get("text").and_then(Json::as_str);
            let value = node
                .get("w")
                .and_then(|widget| widget.get("text").or_else(|| widget.get("value")))
                .and_then(Json::as_str);
            text.or(value).unwrap_or_default().trim().to_string()
        }
        _ => String::new(),
    }
}

fn cell_link(cell: &Json) -> Option<String> {
    match cell {
        Json::Array(parts) => parts.iter().find_map(cell_link),
        Json::Object(node) if node.get("t").and_then(Json::as_str) == Some("link") => node
            .get("url")
            .and_then(Json::as_str)
            .filter(|url| !url.is_empty() && node.get("disabled").and_then(Json::as_bool) != Some(true))
            .map(str::to_string),
        _ => None,
    }
}

/// Whether a field's name says it holds a secret: a password, token, secret, credential or key (`apiKey`,
/// `privateKey`), which `data` leaves out of a directly read entity unless its `data-entity` allows them.
pub fn secret_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    ["password", "passwd", "token", "secret", "credential", "salt"]
        .iter()
        .any(|word| lower.contains(word))
        || lower.ends_with("key")
}

/// Before `tokens`: a count of them.
const COUNTS_TOKENS: [&str; 15] = [
    "attachment",
    "cap",
    "daily",
    "estimated",
    "input",
    "max",
    "min",
    "monthly",
    "output",
    "prompt",
    "reasoning",
    "total",
    "used",
    "weekly",
    "write",
];

/// The last word of a name that is a count, a time or a kind: `tokenValidDays`, `secretKindEnumId`.
const MEASURES: [&str; 8] = ["count", "date", "days", "hours", "limit", "minutes", "ms", "seconds"];

/// Before `key`: what identifies a record or a call, and opens nothing.
const IDENTIFIES: [&str; 22] = [
    "action",
    "business",
    "date",
    "document",
    "feature",
    "field",
    "foreign",
    "form",
    "group",
    "idempotency",
    "line",
    "menu",
    "operation",
    "page",
    "panel",
    "parent",
    "preference",
    "record",
    "row",
    "setting",
    "settings",
    "template",
];

/// The words of a field's name or label in lower case: `dailyTokens`, `Daily tokens` and `daily_tokens` have the same.
fn name_words(name: &str) -> Vec<String> {
    let chars: Vec<char> = name.chars().collect();
    let mut words = vec![String::new()];
    for (at, ch) in chars.iter().enumerate() {
        let before = at.checked_sub(1).map(|at| chars[at]);
        let starts = ch.is_uppercase()
            && (before.is_some_and(|before| !before.is_uppercase())
                || chars.get(at + 1).is_some_and(|next| next.is_lowercase()));
        if (starts || !ch.is_alphanumeric()) && words.last().is_some_and(|word| !word.is_empty()) {
            words.push(String::new());
        }
        if let (true, Some(word)) = (ch.is_alphanumeric(), words.last_mut()) {
            word.extend(ch.to_lowercase());
        }
    }
    words.retain(|word| !word.is_empty());
    words
}

/// Whether the value under a field's name or label is a credential, which neither the card of an approval, what is said
/// of a conflict nor the audit shows: one that [`secret_name`] or the conf's `redact-keys` (`extra`) names. A name that is
/// plainly a count (`dailyTokens`, `tokenValidDays`) or an identifier (`preferenceKey`, `operationKey`) is none, as a
/// person must see what they approve; one in doubt is.
pub fn credential_name(name: &str, extra: &[String]) -> bool {
    let words = name_words(name);
    if extra.iter().any(|key| name_words(key).concat() == words.concat()) {
        return true;
    }
    if !secret_name(name) && !secret_name(&words.join(" ")) {
        return false;
    }
    let Some((last, rest)) = words.split_last() else {
        return true;
    };
    let before = rest.last().map(String::as_str).unwrap_or_default();
    // a name, as a label of several words may say more than what its value is
    let is_name = name.chars().all(|ch| ch.is_alphanumeric() || ch == '_');
    let is_count = (last == "tokens" && COUNTS_TOKENS.contains(&before))
        || (is_name && (MEASURES.contains(&last.as_str()) || (last == "id" && before == "enum")));
    let is_identifier = last == "key" && IDENTIFIES.contains(&before) && !rest.iter().any(|word| secret_name(word));
    !is_count && !is_identifier
}

/// `url` with the query value that is `id` written `<name>`: `…?userId=<userId>`.
fn link_template(url: &str, id: &str) -> Option<String> {
    let (path, query) = url.split_once('?')?;
    let mut found = false;
    let pairs: Vec<String> = query
        .split('&')
        .map(|pair| match pair.split_once('=') {
            Some((name, value)) if !found && moqui_core::web::percent_decode(value) == id => {
                found = true;
                format!("{name}=<{name}>")
            }
            _ => pair.to_string(),
        })
        .collect();
    found.then(|| format!("{path}?{}", pairs.join("&")))
}

/// The user may not view `screen`: what they turned off in Assist settings, or what would grant it
/// ([`super::discover::refusal_note`]).
fn not_permitted(screen: &str) -> ToolError {
    let note = apps::factory()
        .ok()
        .and_then(|factory| super::discover::refusal_note(&factory, screen));
    not_permitted_text(screen, note.as_ref())
}

fn not_permitted_text(screen: &str, note: Option<&super::discover::Access>) -> ToolError {
    use super::discover::Access;
    let key = super::discover::key_note();
    let instruction = match note {
        Some(Access::Off(what)) => format!(
            "The user turned off {what} for agents in Assist settings, so {screen} is closed to you. Tell the user they \
             can turn it back on there; do not work around it."
        ),
        Some(Access::Needs(grants)) if !grants.is_empty() => format!(
            "The user may not view {screen}; {grants} would grant it{key}. That is the answer about permission; tell the user."
        ),
        _ => format!("The user may not view {screen}{key}. That is the answer about permission; tell the user."),
    };
    ToolError::new("not_permitted", instruction)
}

/// A path that is not a screen: the nearest screens of the user's menus.
fn no_screen(ctx: &TurnContext<'_>, screen: &str) -> ToolError {
    ToolError::new(
        "no_screen",
        format!("There is no screen at {screen}. Use a path that search or a screen returned."),
    )
    .did_you_mean(apps::nearest_screens(ctx, screen, 3))
}

fn render_error(ctx: &TurnContext<'_>, screen: &str, error: &moqui_core::context::Error) -> ToolError {
    use moqui_core::context::ErrorKind;
    match error.kind() {
        ErrorKind::AuthenticationRequired | ErrorKind::Unauthorized | ErrorKind::Tarpit => not_permitted(screen),
        ErrorKind::NotFound => no_screen(ctx, screen),
        _ => ToolError::new(
            "render_failed",
            format!("{screen} could not be read: {}", format::cut(error.message(), 300)),
        ),
    }
}

crate::submit_tool!(Data);

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn where_values_become_find_parameters_with_dates_resolved() {
        let now: ZonedDateTime = "2026-10-21T14:30:00[UTC]".parse().unwrap();
        let filters = json!({"statusId": ["Open", "Held"], "username": "john%", "name": "%acme%",
            "thruDate": "end of last month", "fromDate": ">=2026-01-01", "partyId": "!=X", "note": null,
            "entryDate": {"from": "start of this week", "thru": "today"}});
        let (tests, resolved) = tests_of(filters.as_object().unwrap(), &now);
        let parameters = find_parameters(&tests);
        let has = |key: &str, value: &str| parameters.iter().any(|(k, v)| k == key && v == value);
        assert!(
            has("statusId", "Open,Held") && has("statusId_op", "in"),
            "{parameters:?}"
        );
        assert!(has("username", "john") && has("username_op", "begins"));
        assert!(has("name", "acme") && has("name_op", "contains"));
        assert!(has("thruDate", "2026-09-30 23:59:59"));
        assert!(has("fromDate_from", "2026-01-01"));
        assert!(has("partyId", "X") && has("partyId_not", "Y"));
        assert!(has("note_op", "empty"));
        assert!(has("entryDate_from", "2026-10-19 00:00") && has("entryDate_thru", "2026-10-21 23:59:59"));
        assert_eq!(
            resolved.get("thruDate").map(String::as_str),
            Some("2026-09-30 23:59:59")
        );
        assert_eq!(
            resolved_line(&BTreeMap::from([(
                "thruDate".to_string(),
                "2026-09-30 23:59:59".to_string()
            )]))
            .unwrap(),
            "resolved: {thruDate: \"2026-09-30 23:59:59\"}"
        );
    }

    /// A date field given a span with no comparison reads it as a range: `last 7 days` until now, a bare day as that
    /// day; the resolved line shows both ends.
    #[test]
    fn a_span_on_a_date_field_is_a_range() {
        let now: ZonedDateTime = "2026-10-21T14:30:00[UTC]".parse().unwrap();
        let filters = json!({"fromDate": "last 7 days", "thruDate": "2026-10-20", "statusId": "Open"});
        let (tests, resolved) = tests_of(filters.as_object().unwrap(), &now);
        let parameters = find_parameters(&tests);
        let has = |key: &str, value: &str| parameters.iter().any(|(k, v)| k == key && v == value);
        assert!(
            has("fromDate_from", "2026-10-14 14:30") && has("fromDate_thru", "2026-10-21 14:30"),
            "{parameters:?}"
        );
        assert!(
            has("thruDate_from", "2026-10-20 00:00") && has("thruDate_thru", "2026-10-20 23:59:59"),
            "{parameters:?}"
        );
        assert!(
            has("statusId", "Open"),
            "a value that is no date stays a value: {parameters:?}"
        );
        assert_eq!(
            resolved.get("fromDate").map(String::as_str),
            Some("2026-10-14 14:30 thru 2026-10-21 14:30")
        );
    }

    /// A key that is a find parameter's name for a range bound (`fromDate_from`, as a screen's URL has it) bounds its
    /// field, as `{"from": …}` and `{"thru": …}` do.
    #[test]
    fn a_range_bound_key_bounds_its_field() {
        let now: ZonedDateTime = "2026-10-21T14:30:00[UTC]".parse().unwrap();
        let filters = json!({"fromDate_from": "2026-10-14", "fromDate_thru": "2026-10-21",
            "entryDate_from": "2026-10-01 08:00", "initialRequest": "/x/%"});
        let (tests, _) = tests_of(filters.as_object().unwrap(), &now);
        let parameters = find_parameters(&tests);
        let has = |key: &str, value: &str| parameters.iter().any(|(k, v)| k == key && v == value);
        assert!(
            has("fromDate_from", "2026-10-14") && has("fromDate_thru", "2026-10-21"),
            "{parameters:?}"
        );
        assert!(has("entryDate_from", "2026-10-01 08:00"), "{parameters:?}");
        assert!(
            !parameters
                .iter()
                .any(|(key, _)| key.starts_with("fromDate_from_") || key.starts_with("fromDate_thru_")),
            "{parameters:?}"
        );
        // a phrase on a bound of a field whose name is no date name resolves by the key
        let phrase = json!({"validFrom_from": "yesterday", "validFrom_thru": null});
        let (tests, resolved) = tests_of(phrase.as_object().unwrap(), &now);
        let parameters = find_parameters(&tests);
        assert_eq!(
            parameters,
            [("validFrom_from".to_string(), "2026-10-20 00:00".to_string())]
        );
        assert_eq!(
            resolved.get("validFrom_from").map(String::as_str),
            Some("2026-10-20 00:00")
        );
        // a lower bound on an end field is the start of its day, as a key or in the object form
        let lower = json!({"thruDate_from": "yesterday", "endDate": {"from": "yesterday", "thru": "yesterday"}});
        let (tests, _) = tests_of(lower.as_object().unwrap(), &now);
        let parameters = find_parameters(&tests);
        let has = |key: &str, value: &str| parameters.iter().any(|(k, v)| k == key && v == value);
        assert!(has("thruDate_from", "2026-10-20 00:00"), "{parameters:?}");
        assert!(
            has("endDate_from", "2026-10-20 00:00") && has("endDate_thru", "2026-10-20 23:59:59"),
            "{parameters:?}"
        );
        assert_eq!(range_bound_key("fromDate_from"), Some(("fromDate", false)));
        assert_eq!(range_bound_key("fromDate_thru"), Some(("fromDate", true)));
        assert_eq!(range_bound_key("_from"), None);
        assert_eq!(range_bound_key("fromDate"), None);
    }

    #[test]
    fn a_plain_where_value_that_finds_nothing_says_it_is_whole() {
        let filters = json!({"initialRequest": "/agent-eval-chart/"});
        let hint = whole_value_hint(filters.as_object().unwrap()).unwrap();
        assert!(hint.contains("\"/agent-eval-chart/%\" begins with it"), "{hint}");
        for written in [
            json!({"userGroupId": "AGENT_EVAL_NONE"}),
            json!({"name": "acme%"}),
            json!({"orderDate": ">=2026-01-01"}),
            json!({"statusId": ["A", "B"]}),
            json!({"fromDate": "today"}),
        ] {
            assert_eq!(whole_value_hint(written.as_object().unwrap()), None, "{written}");
        }
    }

    #[test]
    fn fields_named_like_secrets_are_known() {
        for name in [
            "currentPassword",
            "accessToken",
            "clientSecret",
            "apiKey",
            "privateKey",
            "passwordSalt",
        ] {
            assert!(secret_name(name), "{name}");
        }
        for name in ["enumId", "description", "keyword", "statusId"] {
            assert!(!secret_name(name), "{name}");
        }
    }

    #[test]
    fn a_credential_is_told_from_a_count_and_an_identifier() {
        let extra = ["taxId".to_string(), "templateKey".to_string()];
        for name in [
            "password",
            "New Password",
            "apiToken",
            "API Token",
            "API_TOKEN",
            "accessTokens",
            "clientSecret",
            "apiKey",
            "API Key:",
            "Signing Key",
            "privateKey",
            "secretGroupKey",
            // in doubt
            "key",
            "tokens",
            "itemKey",
            "primaryKey",
            "Password (valid 30 days)",
            // the conf's
            "Tax ID",
            "templateKey",
        ] {
            assert!(credential_name(name, &extra), "{name}");
        }
        for name in [
            "dailyTokens",
            "Daily tokens",
            "maxTokens",
            "sessionCapMaxTokens",
            "tokenValidDays",
            "passwordSetDate",
            "secretKindEnumId",
            "preferenceKey",
            "Preference Key",
            "settingKey",
            "pageOperationKey",
            "description",
            "Has alternative",
        ] {
            assert!(!credential_name(name, &extra), "{name}");
        }
    }

    #[test]
    fn a_row_link_with_the_rows_id_is_a_template() {
        assert_eq!(
            link_template("/apps/system/User/Detail?userId=EX_JOHN&tab=a", "EX_JOHN").as_deref(),
            Some("/apps/system/User/Detail?userId=<userId>&tab=a")
        );
        assert!(link_template("/apps/system/User/Detail?userId=EX_JOHN", "OTHER").is_none());
        assert!(link_template("/apps/system/User/Detail", "EX_JOHN").is_none());
    }

    #[test]
    fn columns_are_picked_by_name_or_title_and_empty_ones_left_out() {
        let columns: Vec<String> = ["User Id", "Email Address", "Note"]
            .iter()
            .map(|c| (*c).to_string())
            .collect();
        let rows = vec![
            vec!["a".to_string(), "a@x".to_string(), String::new()],
            vec!["b".to_string(), String::new(), String::new()],
        ];
        assert_eq!(pick_columns(&columns, &rows, &[]).0, [0, 1]);
        let (picked, missing) = pick_columns(&columns, &rows, &["emailAddress".to_string(), "bogus".to_string()]);
        assert_eq!(picked, [1]);
        assert_eq!(missing, ["bogus"]);
    }

    /// A screen the user may not view says what they turned off in Assist settings, or what would grant it.
    #[test]
    fn not_permitted_names_what_was_turned_off_or_what_grants_it() {
        use super::super::discover::Access;
        let off = not_permitted_text(
            "/apps/sales",
            Some(&Access::Off("the authorization \"Sales\"".to_string())),
        );
        assert!(
            off.instruction.starts_with(
                "The user turned off the authorization \"Sales\" for agents in Assist settings, so /apps/sales is \
                 closed to you. Tell the user they can turn it back on there"
            ),
            "{}",
            off.instruction
        );
        let needs = not_permitted_text("/apps/sales", Some(&Access::Needs("\"Sales\" (via SALES)".to_string())));
        assert!(
            needs
                .instruction
                .starts_with("The user may not view /apps/sales; \"Sales\" (via SALES) would grant it."),
            "{}",
            needs.instruction
        );
        let plain = not_permitted_text("/apps/sales", None);
        assert!(plain
            .instruction
            .starts_with("The user may not view /apps/sales. That is"));
        assert_eq!(plain.code, "not_permitted");
    }
}
