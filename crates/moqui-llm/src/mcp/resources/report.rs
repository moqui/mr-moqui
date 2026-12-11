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

//! Report definitions and panels as resources, read through the Dashboards app's own services as the caller, so only
//! someone the app lets read reports gets them (`ReportServices` is granted with the app) and only a definition they
//! may read (`get#Definition`'s rule): `moqui://report/{definitionId}`, the definition and its panels as Markdown, and
//! with `format=csv` (or `png`) the whole definition's data; `moqui://report/{definitionId}/{panelId}{?format,from,thru}`,
//! a dashboard's panel's data as CSV, or with `format=png` its chart as a PNG (`preview#Report`). Listed: the
//! dashboards, reports and calculation grids the caller may read (`list#Definitions`). A remote chat member's user
//! reads none ([`super::remote_member`]).

use std::collections::BTreeMap;

use base64::Engine;
use moqui_lib::object::{to_plain_string, Value};
use serde_json::Value as Json;

use super::{encode, role_permits, Content, Listed, MoquiUri, Read};
use crate::mcp::tools::Ctx;
use moqui_core::service::call::{sync_checked, CallOptions};

const LIST: &str = "org.moqui.report.ReportServices.list#Definitions";
const GET: &str = "org.moqui.report.ReportServices.get#Definition";
const PREVIEW: &str = "org.moqui.report.ReportServices.preview#Report";
/// The definition types read as data: the others (datasets, alerts, contact points, ...) are not listed.
const READ_TYPES: &[&str] = &["dashboard", "report", "calcgrid"];

fn call(name: &str, parameters: &[(&str, Value)]) -> Option<BTreeMap<String, Value>> {
    let parameters: BTreeMap<String, Value> = parameters
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect();
    match sync_checked(name, &parameters, &CallOptions::default()) {
        Ok(out) => Some(out),
        Err(error) => {
            tracing::debug!("{name} refused or failed for an MCP resource: {error}");
            None
        }
    }
}

fn json_of(value: Option<&Value>) -> Json {
    value.map(moqui_lib::json::to_json).unwrap_or(Json::Null)
}

fn str_of(json: &Json, key: &str) -> String {
    json.get(key).and_then(Json::as_str).unwrap_or_default().to_string()
}

pub(super) fn listed(ctx: &Ctx<'_>) -> Vec<Listed> {
    if !role_permits(ctx, LIST) || super::remote_member(ctx) {
        return Vec::new();
    }
    let Some(out) = call(LIST, &[]) else {
        return Vec::new();
    };
    let definitions = json_of(out.get("definitions"));
    definitions
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|definition| {
            let id = str_of(definition, "id");
            let kind = str_of(definition, "type");
            (!id.is_empty() && READ_TYPES.contains(&kind.as_str())).then(|| Listed {
                uri: format!("moqui://report/{}", encode(&id)),
                name: id.clone(),
                title: str_of(definition, "title"),
                description: match kind.as_str() {
                    "dashboard" => "A dashboard of Dashboards: its panels, each readable as CSV or a PNG chart",
                    "report" => "A report of Dashboards: its dashboards, readable as CSV or a PNG",
                    _ => "A calculation grid of Dashboards, readable as CSV",
                }
                .to_string(),
                mime_type: "text/markdown".to_string(),
                last_modified: None,
            })
        })
        .collect()
}

/// A dashboard's panels: `(id, title)`, from its body's `panels`, a map by id as `preview#Report` selects them.
fn panels(definition: &Json) -> Vec<(String, String)> {
    match &definition["body"]["panels"] {
        Json::Object(map) => map
            .iter()
            .map(|(id, panel)| (id.clone(), str_of(panel, "title")))
            .collect(),
        _ => Vec::new(),
    }
}

/// `preview#Report`'s answer for `parameters` as content: text for a text type, else a blob.
fn data(parameters: &[(&str, Value)]) -> Option<Read> {
    let out = call(PREVIEW, parameters)?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(out.get("contentBase64").map(to_plain_string).unwrap_or_default())
        .ok()?;
    let content_type = out.get("contentType").map(to_plain_string).unwrap_or_default();
    let content = if content_type.starts_with("text/") {
        Content::Text {
            mime_type: content_type,
            text: String::from_utf8(bytes).ok()?,
        }
    } else {
        Content::Blob {
            mime_type: if content_type.is_empty() {
                "application/octet-stream".to_string()
            } else {
                content_type
            },
            bytes,
        }
    };
    Some(Read {
        content,
        last_modified: None,
    })
}

/// The parameters of a data read: the definition, the panel when one, the render mode by `format` and the range.
fn data_parameters<'a>(uri: &'a MoquiUri, definition_id: &str, panel_id: Option<&str>) -> Vec<(&'a str, Value)> {
    let png = uri.param("format") == Some("png");
    let mut parameters = vec![
        ("definitionId", Value::string(definition_id)),
        ("renderMode", Value::string(if png { "png" } else { "csv" })),
    ];
    if let Some(panel_id) = panel_id {
        parameters.push(("panelId", Value::string(panel_id)));
    }
    for key in ["from", "thru"] {
        if let Some(value) = uri.param(key) {
            parameters.push((key, Value::string(value)));
        }
    }
    parameters
}

pub(super) fn read(ctx: &Ctx<'_>, uri: &MoquiUri) -> Option<Read> {
    // the formats there are: CSV (several tables as one zip) and a PNG chart
    if super::remote_member(ctx)
        || uri
            .param("format")
            .is_some_and(|format| !matches!(format, "csv" | "png"))
    {
        return None;
    }
    match uri.segments.as_slice() {
        [definition_id] if uri.param("format").is_some() => {
            if !role_permits(ctx, PREVIEW) {
                return None;
            }
            data(&data_parameters(uri, definition_id, None))
        }
        [definition_id] => {
            if !role_permits(ctx, GET) {
                return None;
            }
            let out = call(GET, &[("definitionId", Value::string(definition_id))])?;
            let definition = json_of(out.get("definition"));
            if definition.is_null() {
                return None;
            }
            let kind = str_of(&definition, "type");
            let mut text = format!(
                "# {}\n\n{}\n",
                Some(str_of(&definition, "title"))
                    .filter(|title| !title.is_empty())
                    .unwrap_or_else(|| definition_id.clone()),
                str_of(&definition, "description")
            );
            let whole = format!("moqui://report/{}?format=csv", encode(definition_id));
            let panels = panels(&definition);
            if kind == "dashboard" && !panels.is_empty() {
                text.push_str("\n## Panels\n\n");
                for (id, title) in panels {
                    text.push_str(&format!(
                        "- {}: moqui://report/{}/{} (CSV, or ?format=png)\n",
                        if title.is_empty() { id.clone() } else { title },
                        encode(definition_id),
                        encode(&id)
                    ));
                }
                text.push_str(&format!("\nAll of it: {whole}\n"));
            } else if kind == "calcgrid" {
                text.push_str(&format!("\nRead it as data: {whole}\n"));
            } else {
                text.push_str(&format!("\nRead it as data: {whole} (or ?format=png)\n"));
            }
            Some(Read::markdown(text))
        }
        [definition_id, panel_id] => {
            if !role_permits(ctx, PREVIEW) {
                return None;
            }
            data(&data_parameters(uri, definition_id, Some(panel_id)))
        }
        _ => None,
    }
}
