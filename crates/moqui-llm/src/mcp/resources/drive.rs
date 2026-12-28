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
//! image's or PDF's page as a PNG (from the preview it wrote under `runtime://tmp/preview/`) and a video's poster as a
//! JPEG (from the thumbnail kept under `media@variant-location`), never the stored bytes; a file with no preview made
//! is described in text. Listed: the 50 files (not folders) of the caller's drives last changed (`find#Resources`), each
//! with the type a read gives. A remote chat member's user reads no drive ([`super::remote_member`]).

use std::collections::BTreeMap;

use moqui_lib::object::{to_plain_string, Value};

use super::{encode, encode_path, role_permits, Content, Listed, MoquiUri, Read};
use crate::mcp::tools::Ctx;
use moqui_core::service::call::{sync_checked, CallOptions};

const PREVIEW: &str = "org.moqui.resource.FileServices.get#Preview";
const FIND: &str = "org.moqui.resource.FileServices.find#Resources";
/// The most files listed.
const LISTED: i64 = 50;
/// Where `get#Preview` writes the images it makes, and with the media variants' place the only places a blob is read
/// from.
const PREVIEWS: &str = "runtime://tmp/preview/";
/// `media@variant-location`'s default, where a video's poster is kept.
const VARIANTS: &str = "runtime://tmp/media-variant";

/// Whether `location` is a preview `get#Preview` made: under its own place or the media variants'.
fn made_preview(ctx: &Ctx<'_>, location: &str) -> bool {
    let variants = ctx
        .factory
        .conf_value("media@variant-location")
        .map(|found| found.value)
        .unwrap_or_default();
    under_previews(location, &variants)
}

/// Whether `location` is under the previews' place or `variants` (empty: its default), with no `..`.
fn under_previews(location: &str, variants: &str) -> bool {
    let variants = match variants.trim().trim_end_matches('/') {
        "" => VARIANTS,
        set => set,
    };
    !location.contains("..") && (location.starts_with(PREVIEWS) || location.starts_with(&format!("{variants}/")))
}

/// The type a read of a file of this name and `content_type` gives: a page or poster as an image, a spreadsheet's rows, a
/// table's and the list of an archive as CSV, text.
fn read_type(name: &str, content_type: &str) -> &'static str {
    // as get#Preview takes them: a CSV file is text
    let extension = name.rsplit_once('.').map(|(_, end)| end.to_ascii_lowercase());
    let spreadsheet = content_type.contains("spreadsheet")
        || content_type.contains("ms-excel")
        || matches!(
            extension.as_deref(),
            Some("zip" | "tar" | "tgz" | "gz" | "sqlite" | "sqlite3" | "db")
        );
    if content_type.starts_with("image/") || content_type == "application/pdf" {
        "image/png"
    } else if content_type.starts_with("video/") {
        "image/jpeg"
    } else if spreadsheet {
        "text/csv"
    } else {
        "text/plain"
    }
}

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
    if !role_permits(ctx, FIND) || super::remote_member(ctx) {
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
            if matches!(field("isDirectory").as_deref(), Some("true" | "Y")) {
                return None;
            }
            let drive = field("driveId")?;
            let path = field("path")?;
            let name = field("name").unwrap_or_else(|| path.clone());
            Some(Listed {
                uri: format!("moqui://drive/{}/{}", encode(&drive), encode_path(&path)),
                name: name.clone(),
                title: format!("{}: {path}", field("driveName").unwrap_or(drive)),
                description: format!("The file {name}: its preview (text, rows, or an image)"),
                mime_type: read_type(&name, &field("contentType").unwrap_or_default()).to_string(),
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
    if path.is_empty() || !role_permits(ctx, PREVIEW) || super::remote_member(ctx) {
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
        "spreadsheet" | "archive" => Content::Text {
            mime_type: "text/csv".to_string(),
            text: csv(out.get("rows")),
        },
        "image" | "pdf" | "video" => {
            let bytes = match text(&out, "previewLocation") {
                Some(location) if made_preview(ctx, &location) => {
                    match ctx.factory.resource().location_bytes(&location) {
                        Ok(bytes) => bytes,
                        Err(error) => {
                            tracing::error!("the preview {location} could not be read for an MCP resource: {error}");
                            None
                        }
                    }
                }
                Some(location) => {
                    tracing::error!(
                        "get#Preview gave {location}, not a preview it makes; not read for an MCP resource"
                    );
                    None
                }
                None => None,
            };
            match bytes {
                // the preview's own type, as get#Preview says (an image's or a PDF's page PNG, a video's poster JPEG)
                Some(bytes) => Content::Blob {
                    mime_type: text(&out, "contentType")
                        .filter(|mime| mime.starts_with("image/"))
                        .unwrap_or_else(|| if kind == "video" { "image/jpeg" } else { "image/png" }.to_string()),
                    bytes,
                },
                None => Content::Text {
                    mime_type: "text/plain".to_string(),
                    text: format!("The file {path} ({kind}) has no preview made here; open it in Moqui's Files."),
                },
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blob_is_read_only_from_a_preview_or_a_media_variant() {
        assert!(under_previews("runtime://tmp/preview/ab.png", ""));
        assert!(under_previews("runtime://tmp/media-variant/ab/poster.jpg", ""));
        assert!(under_previews(
            "runtime://cache/variants/ab.jpg",
            "runtime://cache/variants/"
        ));
        assert!(!under_previews(
            "runtime://tmp/media-variant/ab.jpg",
            "runtime://cache/variants"
        ));
        assert!(!under_previews("runtime://tmp/preview/../../conf/x", ""));
        assert!(!under_previews("dbresource://drive/x.png", ""));
        assert!(!under_previews("runtime://tmp/media-variantx/a.jpg", ""));
    }

    #[test]
    fn a_listed_file_names_the_type_its_read_gives() {
        assert_eq!(read_type("a.pdf", "application/pdf"), "image/png");
        assert_eq!(read_type("a.jpg", "image/jpeg"), "image/png");
        assert_eq!(read_type("a.mp4", "video/mp4"), "image/jpeg");
        assert_eq!(
            read_type(
                "a.xlsx",
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
            ),
            "text/csv"
        );
        assert_eq!(read_type("a.ZIP", "application/zip"), "text/csv");
        assert_eq!(read_type("a.md", "text/markdown"), "text/plain");
        assert_eq!(
            read_type("a.csv", "text/csv"),
            "text/plain",
            "a CSV file reads as its text"
        );
    }
}
