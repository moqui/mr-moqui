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
//! may read (`get#Definition`'s rule): `moqui://report/{definitionId}`, the definition and its panels as Markdown;
//! `moqui://report/{definitionId}/{panelId}{?format,from,thru}`, a panel's data as CSV, or with `format=png` its chart
//! as a PNG (`preview#Report`). Listed: the definitions the caller may read (`list#Definitions`).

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
    if !role_permits(ctx, LIST) {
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
            (!id.is_empty()).then(|| Listed {
                uri: format!("moqui://report/{}", encode(&id)),
                name: id.clone(),
                title: str_of(definition, "title"),
                description: format!(
                    "A {} of Dashboards: its panels, each readable as CSV or a PNG chart",
                    Some(str_of(definition, "type"))
                        .filter(|kind| !kind.is_empty())
                        .unwrap_or_else(|| "report".to_string())
                ),
                mime_type: "text/markdown".to_string(),
                last_modified: None,
            })
        })
        .collect()
}

/// A definition's panels: `(id, title)`, from its body's `panels` (a map by id, or a list of panels with `id` or
/// `panelRef`).
fn panels(definition: &Json) -> Vec<(String, String)> {
    let title = |panel: &Json| str_of(panel, "title");
    match &definition["body"]["panels"] {
        Json::Object(map) => map.iter().map(|(id, panel)| (id.clone(), title(panel))).collect(),
        Json::Array(list) => list
            .iter()
            .filter_map(|panel| {
                let id = Some(str_of(panel, "id"))
                    .filter(|id| !id.is_empty())
                    .or_else(|| Some(str_of(panel, "panelRef")).filter(|id| !id.is_empty()))?;
                Some((id, title(panel)))
            })
            .collect(),
        _ => Vec::new(),
    }
}

pub(super) fn read(ctx: &Ctx<'_>, uri: &MoquiUri) -> Option<Read> {
    match uri.segments.as_slice() {
        [definition_id] => {
            if !role_permits(ctx, GET) {
                return None;
            }
            let out = call(GET, &[("definitionId", Value::string(definition_id))])?;
            let definition = json_of(out.get("definition"));
            if definition.is_null() {
                return None;
            }
            let mut text = format!(
                "# {}\n\n{}\n",
                Some(str_of(&definition, "title"))
                    .filter(|title| !title.is_empty())
                    .unwrap_or_else(|| definition_id.clone()),
                str_of(&definition, "description")
            );
            let panels = panels(&definition);
            if panels.is_empty() {
                text.push_str(&format!(
                    "\nRead it as data: moqui://report/{}/{} (CSV, or ?format=png for its chart).\n",
                    encode(definition_id),
                    encode(definition_id)
                ));
            } else {
                text.push_str("\n## Panels\n\n");
                for (id, title) in panels {
                    text.push_str(&format!(
                        "- {}: moqui://report/{}/{} (CSV, or ?format=png)\n",
                        if title.is_empty() { id.clone() } else { title },
                        encode(definition_id),
                        encode(&id)
                    ));
                }
            }
            Some(Read::markdown(text))
        }
        [definition_id, panel_id] => {
            if !role_permits(ctx, PREVIEW) {
                return None;
            }
            let png = uri.param("format") == Some("png");
            let mut parameters = vec![
                ("definitionId", Value::string(definition_id)),
                ("panelId", Value::string(panel_id)),
                ("renderMode", Value::string(if png { "png" } else { "csv" })),
            ];
            for (key, name) in [("from", "from"), ("thru", "thru")] {
                if let Some(value) = uri.param(key) {
                    parameters.push((name, Value::string(value)));
                }
            }
            let out = call(PREVIEW, &parameters)?;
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
        _ => None,
    }
}
