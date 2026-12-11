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

//! Drive files as resources: `moqui://drive/{driveId}/{+path}`, the file's preview as `FileServices.get#Preview` makes
//! it for the caller (who must reach the file: `get#DriveAccess`, a drive's members and shares, `.trash` its owner's;
//! the path held inside the drive): a text file's first 4000 characters, a spreadsheet's first 100 rows as CSV, an
//! image's or PDF's page as a PNG and a video's poster as a JPEG (from the preview it wrote under
//! `runtime://tmp/preview/`), never the stored bytes. Listed: the 50 files of the caller's drives last changed
//! (`find#Resources`).

use std::collections::BTreeMap;

use moqui_lib::object::{to_plain_string, Value};

use super::{encode, encode_path, role_permits, Content, Listed, MoquiUri, Read};
use crate::mcp::tools::Ctx;
use moqui_core::service::call::{sync_checked, CallOptions};

const PREVIEW: &str = "org.moqui.resource.FileServices.get#Preview";
const FIND: &str = "org.moqui.resource.FileServices.find#Resources";
/// The most files listed.
const LISTED: i64 = 50;
/// Where `get#Preview` writes the images it makes: the only place a blob is read from.
const PREVIEWS: &str = "runtime://tmp/preview/";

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

fn text(out: &BTreeMap<String, Value>, key: &str) -> Option<String> {
    out.get(key).map(to_plain_string).filter(|text| !text.is_empty())
}

pub(super) fn listed(ctx: &Ctx<'_>) -> Vec<Listed> {
    if !role_permits(ctx, FIND) {
        return Vec::new();
    }
    let Some(out) = call(
        FIND,
        &[("modifiedPeriod", Value::string("year")), ("limit", Value::I64(LISTED))],
    ) else {
        return Vec::new();
    };
    let Some(Value::List(rows)) = out.get("resultList") else {
        return Vec::new();
    };
    rows.iter()
        .filter_map(|row| {
            let Value::Map(row) = row else {
                return None;
            };
            let field = |key: &str| row.get(key).map(to_plain_string).filter(|text| !text.is_empty());
            let drive = field("driveId")?;
            let path = field("path")?;
            let name = field("name").unwrap_or_else(|| path.clone());
            Some(Listed {
                uri: format!("moqui://drive/{}/{}", encode(&drive), encode_path(&path)),
                name: name.clone(),
                title: format!("{}: {path}", field("driveName").unwrap_or(drive)),
                description: format!("The file {name}: its preview (text, rows, or an image)"),
                mime_type: field("contentType").unwrap_or_else(|| "application/octet-stream".to_string()),
                last_modified: row
                    .get("modified")
                    .and_then(crate::millis_of)
                    .map(crate::a2a::types::rfc3339),
            })
        })
        .collect()
}

pub(super) fn read(ctx: &Ctx<'_>, uri: &MoquiUri) -> Option<Read> {
    let (drive, path) = uri.segments.split_first()?;
    if path.is_empty() || !role_permits(ctx, PREVIEW) {
        return None;
    }
    let path = path.join("/");
    let out = call(
        PREVIEW,
        &[
            ("driveId", Value::string(drive)),
            ("path", Value::string(&path)),
            ("size", Value::I64(1024)),
        ],
    )?;
    let kind = text(&out, "kind").unwrap_or_default();
    let content = match kind.as_str() {
        "text" => Content::Text {
            mime_type: "text/plain".to_string(),
            text: text(&out, "text").unwrap_or_default(),
        },
        "spreadsheet" => Content::Text {
            mime_type: "text/csv".to_string(),
            text: csv(out.get("rows")),
        },
        "image" | "pdf" | "video" => {
            let location = text(&out, "previewLocation").filter(|location| location.starts_with(PREVIEWS))?;
            let bytes = match ctx.factory.resource().location_bytes(&location) {
                Ok(Some(bytes)) => bytes,
                Ok(None) => return None,
                Err(error) => {
                    tracing::error!("the preview {location} could not be read for an MCP resource: {error}");
                    return None;
                }
            };
            // the preview's own type: an image's or a PDF's page as PNG, a video's poster as JPEG
            let mime_type = if kind == "video" { "image/jpeg" } else { "image/png" };
            Content::Blob {
                mime_type: mime_type.to_string(),
                bytes,
            }
        }
        // audio, or a type with no preview: what is known of it, as text
        _ => Content::Text {
            mime_type: "text/plain".to_string(),
            text: format!("The file {path} has no preview here (kind {kind}); open it in Moqui's Files."),
        },
    };
    Some(Read {
        content,
        last_modified: None,
    })
}

/// Spreadsheet rows (lists of cells) as CSV.
pub(super) fn csv(rows: Option<&Value>) -> String {
    let Some(Value::List(rows)) = rows else {
        return String::new();
    };
    let cell = |value: &Value| {
        let text = to_plain_string(value);
        if text.contains([',', '"', '\n', '\r']) {
            format!("\"{}\"", text.replace('"', "\"\""))
        } else {
            text
        }
    };
    rows.iter()
        .map(|row| match row {
            Value::List(cells) => cells.iter().map(cell).collect::<Vec<_>>().join(","),
            other => cell(other),
        })
        .collect::<Vec<_>>()
        .join("\n")
}
