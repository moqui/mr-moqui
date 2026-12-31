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

//! Permission-checked reads and bounded document views. See plans/archive/Document-Reading.md.
//! Only the source service resolves identifiers. Decoders have no access to the source location.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::resource::blob::blob_id;
use crate::screen::PdfStop;
use serde_json::{json, Value as Json};

mod away;
mod convert;
mod film;
mod formats;
mod page;
mod preview;
mod readers;
mod service;
#[cfg(test)]
mod specialist_tests;
#[cfg(test)]
mod tests;
pub(crate) use away::{work_apart, APART};
pub(crate) use convert::{work_apart as convert_apart, APART as CONVERT_APART};
pub use film::Film;
pub(crate) use service::register;
pub use service::{assist_may_open, prepare, resolve, Source};

const MAX_CHARS: usize = 2_000_000;
/// Raise this when what a reader of [`office_text`] gives for a file changes: a text kept from before is then read anew.
pub const TEXT_VERSION: u32 = 3;
type Result<T> = std::result::Result<T, &'static str>;

/// An ordered, citeable result, images to deliver through the caller's vision pipeline, and sounds (WAV files) for a model that
/// hears, each with what it is.
#[derive(Debug, Default)]
pub struct ResultPage {
    pub result: Json,
    pub images: Vec<(String, Vec<u8>)>,
    pub sounds: Vec<(String, Vec<u8>)>,
}

fn setting(key: &str, default: usize) -> usize {
    crate::context::conf_env::setting(&format!("resource-facade/document-reader@{key}"))
        .parse()
        .ok()
        .filter(|n| *n > 0)
        .unwrap_or(default)
}

/// Effective input limit for a document, including when opening a saved attachment.
pub fn max_bytes() -> usize {
    setting("max-bytes", 16 * 1024 * 1024).min(16 * 1024 * 1024)
}

struct Permit(String);
static ACTIVE: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
impl Permit {
    fn take() -> Result<Self> {
        let id = crate::user::current_user_id().ok().flatten().unwrap_or_default();
        let total = setting("max-concurrent", 4);
        let per_user = setting("max-per-user", 2);
        let mut active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
        if active.len() >= total || active.iter().filter(|v| **v == id).count() >= per_user {
            return Err("busy");
        }
        active.push(id.clone());
        Ok(Self(id))
    }
}
impl Drop for Permit {
    fn drop(&mut self) {
        let mut active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = active.iter().position(|v| v == &self.0) {
            active.swap_remove(i);
        }
    }
}

#[derive(Default)]
pub(crate) struct Document {
    pub(crate) info: bool,
    size_bytes: usize,
    format: String,
    pub(crate) outline: Vec<Json>,
    member: Option<(String, Vec<u8>)>,
    expanded: usize,
    member_count: usize,
    stop: Option<PdfStop>,
    deadline: Option<Instant>,
    pub(crate) range: Json,
    view: String,
    parts: Vec<Json>,
    warnings: Vec<String>,
    images: Vec<(String, Vec<u8>)>,
    sounds: Vec<(String, Vec<u8>)>,
    chars: usize,
    pub(crate) cut: bool,
    query: Option<String>,
    case_sensitive: bool,
    vision: bool,
    /// Whether the caller hears: a film's sound is for it alone.
    hearing: bool,
    /// How many rows of a table are enough, for a preview: those of the first table when none is named.
    pub(crate) first_rows: Option<usize>,
    pub(crate) views: Vec<&'static str>,
    /// Where a reader may write, in a process of its own; none in the server, whose readers make their own.
    #[cfg_attr(
        not(feature = "sqlite"),
        expect(dead_code, reason = "a SQLite file's reader alone writes")
    )]
    pub(crate) scratch: Option<std::path::PathBuf>,
}

impl Document {
    fn check(&self) -> Result<()> {
        if self.stop.as_ref().is_some_and(|f| f()) {
            return Err("canceled");
        }
        if self.deadline.is_some_and(|d| Instant::now() >= d) {
            return Err("timeout");
        }
        Ok(())
    }
    pub(crate) fn warn(&mut self, warning: &str) {
        if self.warnings.len() < 8 && !self.warnings.iter().any(|v| v == warning) {
            self.warnings.push(warning.chars().take(160).collect());
        }
    }
    fn text(&mut self, at: Json, body: &str) -> bool {
        self.push(at, "text", Json::from(body))
    }
    pub(crate) fn push(&mut self, at: Json, key: &str, mut value: Json) -> bool {
        if self.check().is_err() || self.cut {
            return false;
        }
        if self.info || !self.matches(&at) {
            return true;
        }
        let size = value
            .as_str()
            .map_or_else(|| value.to_string().len(), |s| s.chars().count());
        if self.parts.len() >= 50_000 || self.chars.saturating_add(size) > MAX_CHARS {
            self.cut = true;
            if let Some(text) = value
                .as_str()
                .filter(|_| self.chars < MAX_CHARS && self.parts.len() < 50_000)
            {
                value = Json::from(text.chars().take(MAX_CHARS - self.chars).collect::<String>());
            } else {
                return false;
            }
        }
        self.chars += size;
        self.parts.push(json!({"at":at, (key):value}));
        !self.cut
    }
    fn matches(&self, at: &Json) -> bool {
        for key in ["section", "message", "sheet", "table"] {
            if !self.range[key].is_null() && self.range[key] != at[key] {
                return false;
            }
        }
        for key in ["lines", "rows", "slides", "paragraphs", "pages", "timeMs", "segments"] {
            if let Some(bounds) = self.range[key].as_array() {
                let Some(start) = at[key][0].as_u64() else { return false };
                let end = at[key][1].as_u64().unwrap_or(start);
                let low = bounds[0].as_u64().unwrap_or_default();
                let high = bounds[1].as_u64().unwrap_or_default();
                if (key == "timeMs" && (end <= low || start >= high)) || end < low || start > high {
                    return false;
                }
            }
        }
        true
    }
}

fn request_range(request: &Json) -> Result<Json> {
    let mut range = request["range"].clone();
    if range.is_null() {
        range = json!({})
    }
    // [start, null]: to the end of the film or the recording, which no such number of milliseconds reaches
    let part = range.get_mut("timeMs").and_then(Json::as_array_mut);
    if let Some([start, end @ Json::Null]) = part.map(Vec::as_mut_slice) {
        *end = json!(start.as_u64().unwrap_or(0).saturating_add(10_000_000_000));
    }
    let mut group = None;
    for (key, value) in range.as_object().ok_or("invalidRange")? {
        let domain = match key.as_str() {
            "cells" | "sheet" | "sheetIndex" => "sheet",
            "section" | "paragraphs" => "section",
            "table" | "rows" => "rows",
            "slides" | "includeNotes" | "includeHidden" => "slides",
            "message" | "member" => "mail",
            "lines" | "pages" | "segments" | "timeMs" => key.as_str(),
            _ => return Err("invalidRange"),
        };
        if group.replace(domain).is_some_and(|prior| prior != domain) {
            return Err("invalidRange");
        }
        let valid = match key.as_str() {
            "includeNotes" | "includeHidden" => value.is_boolean(),
            "message" | "sheetIndex" => value.as_u64().is_some_and(|n| n > 0),
            "member" | "cells" | "sheet" | "table" | "section" => {
                value.as_str().is_some_and(|s| !s.is_empty() && s.len() <= 512)
            }
            _ => value.as_array().is_some_and(|v| {
                v.len() == 2
                    && v[0].as_u64().zip(v[1].as_u64()).is_some_and(|(a, b)| {
                        if key == "timeMs" {
                            b > a
                        } else {
                            a > 0 && b >= a
                        }
                    })
            }),
        };
        if !valid {
            return Err("invalidRange");
        }
    }
    Ok(range)
}

/// Read an authorized snapshot. The caller supplies the scope and stop signal for this invocation.
///
/// # Errors
/// Returns a public reason code, never the content or the underlying location.
pub fn read(name: &str, mime: &str, bytes: &[u8], request: &Json, stop: PdfStop) -> Result<ResultPage> {
    let started = Instant::now();
    let mut format = String::new();
    let mut expanded = 0;
    let result = (|| {
        let _slot = Permit::take()?;
        if bytes.len() > max_bytes() {
            return Err("limit");
        }
        let version = blob_id(bytes);
        let mut doc = decode(name, mime, bytes, request, stop)?;
        doc.check()?;
        expanded = doc.expanded;
        format = doc.format.clone();
        page::finish(&mut doc, request, &version)
    })();
    let page = result.as_ref().ok().map(|p| &p.result);
    // No paths, names, text, search strings or caller-supplied identifiers in this event.
    tracing::debug!(
        input_bytes = bytes.len(),
        expanded_bytes = expanded,
        reader = if media_types().contains_key(format.as_str()) {
            format.as_str()
        } else {
            "other"
        },
        outcome = result.as_ref().err().copied().unwrap_or("ok"),
        parts = page.and_then(|p| p["parts"].as_array()).map_or(0, Vec::len),
        complete = page.is_some_and(|p| p["coverage"]["complete"] == true),
        elapsed_ms = started.elapsed().as_millis(),
        "document read"
    );
    result
}

fn decode(name: &str, mime: &str, bytes: &[u8], request: &Json, stop: PdfStop) -> Result<Document> {
    let op = request["op"].as_str().unwrap_or("read");
    if !matches!(op, "info" | "read" | "search") {
        return Err("invalidRange");
    }
    let query = if op == "search" {
        Some(
            request["query"]
                .as_str()
                .filter(|s| !s.trim().is_empty() && s.len() <= 1024)
                .ok_or("invalidQuery")?
                .to_owned(),
        )
    } else {
        None
    };
    let range = request_range(request)?;
    if !request["childRange"].is_null() && range["member"].is_null() {
        return Err("invalidRange");
    }
    let mut doc = Document {
        stop: Some(stop),
        deadline: Some(Instant::now() + Duration::from_secs(setting("timeout-seconds", 30).min(300) as u64)),
        info: op == "info",
        size_bytes: bytes.len(),
        query,
        range,
        case_sensitive: request["caseSensitive"] == true,
        view: request["view"].as_str().unwrap_or("auto").into(),
        vision: request["vision"] != false,
        views: vec!["text"],
        ..Document::default()
    };
    doc.check()?;
    away::parse(name, mime, bytes, &mut doc)?;
    if let Some((child, data)) = doc.member.take() {
        if data.len() > max_bytes() {
            return Err("limit");
        }
        let id = doc.range["member"].clone();
        doc.outline.clear();
        doc.parts.clear();
        doc.size_bytes = data.len();
        doc.range = request_range(&json!({"range":request["childRange"]}))?;
        if !doc.range["member"].is_null() {
            return Err("limit");
        }
        away::parse(&child, "", &data, &mut doc)?;
        for part in &mut doc.parts {
            part["at"]["member"] = id.clone();
        }
    }
    if !doc.info && doc.view != "auto" && !doc.views.contains(&doc.view.as_str()) {
        return Err("invalidView");
    }
    if !doc.info
        && doc.parts.is_empty()
        && doc.warnings.is_empty()
        && doc.range.as_object().is_some_and(|o| !o.is_empty())
    {
        return Err("invalidRange");
    }
    doc.check()?;
    Ok(doc)
}

/// Text for the existing Files preview/index and structured extraction. No calls to a model.
///
/// # Errors
/// Returns the reader's refusal code on invalid input or when a limit prevents the read.
pub fn extracted_text(name: &str, mime: &str, bytes: &[u8], max: usize) -> Result<String> {
    let _slot = Permit::take()?;
    if bytes.len() > max_bytes() {
        return Err("limit");
    }
    let doc = decode(
        name,
        mime,
        bytes,
        &json!({"op":"read","vision":false}),
        Arc::new(|| false),
    )?;
    let mut text = String::new();
    let mut left = max;
    let mut partial = doc.cut;
    for part in doc.parts {
        if left == 0 {
            partial = true;
            break;
        }
        if !text.is_empty() {
            text.push('\n');
            left -= 1;
        }
        let line = part["text"]
            .as_str()
            .map_or_else(|| part["rows"].to_string(), str::to_owned);
        if line.chars().count() > left {
            partial = true;
        }
        for c in line.chars().take(left) {
            text.push(c);
            left -= 1;
        }
    }
    if partial {
        const NOTE: &str = "\n[Partial text]";
        text = text
            .chars()
            .take(max.saturating_sub(NOTE.len()))
            .chain(NOTE.chars())
            .take(max)
            .collect();
    }
    Ok(text)
}

/// Extra accepted media types and the fallback when a browser sends an untyped file.
/// The reader still checks its own format and the server applies its configured allowlist.
pub fn media_types() -> std::collections::BTreeMap<&'static str, &'static str> {
    let mut types = std::collections::BTreeMap::from([
        (
            "docx",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        ),
        (
            "pptx",
            "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        ),
        ("odt", "application/vnd.oasis.opendocument.text"),
        ("odp", "application/vnd.oasis.opendocument.presentation"),
        ("epub", "application/epub+zip"),
        ("rtf", "application/rtf"),
        ("eml", "message/rfc822"),
        ("mbox", "application/mbox"),
        ("vcf", "text/vcard"),
        ("ics", "text/calendar"),
        ("zip", "application/zip"),
        ("tar", "application/x-tar"),
        ("tgz", "application/gzip"),
        ("gz", "application/gzip"),
        ("edi", "application/edi-x12"),
        ("x12", "application/edi-x12"),
        ("edifact", "application/edifact"),
        ("yaml", "application/yaml"),
        ("yml", "application/yaml"),
        ("jsonl", "application/x-ndjson"),
        ("csv", "text/csv"),
        ("tsv", "text/tab-separated-values"),
        ("md", "text/markdown"),
        ("txt", "text/plain"),
        ("json", "application/json"),
        ("xml", "application/xml"),
        ("pdf", "application/pdf"),
        ("html", "text/html"),
        ("log", "text/plain"),
    ]);
    #[cfg(feature = "xlsx")]
    types.extend([
        (
            "xlsx",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        ),
        ("xlsb", "application/vnd.ms-excel.sheet.binary.macroenabled.12"),
        ("xlsm", "application/vnd.ms-excel.sheet.macroenabled.12"),
        ("ods", "application/vnd.oasis.opendocument.spreadsheet"),
    ]);
    if cfg!(feature = "sqlite") {
        types.extend([
            ("sqlite", "application/vnd.sqlite3"),
            ("sqlite3", "application/vnd.sqlite3"),
            ("db", "application/vnd.sqlite3"),
        ]);
    }
    if cfg!(feature = "image") {
        types.extend([("tif", "image/tiff"), ("tiff", "image/tiff"), ("bmp", "image/bmp")]);
    }
    if cfg!(feature = "heic") {
        types.extend([("heic", "image/heic"), ("heif", "image/heif")]);
    }
    types
}

/// Readers eligible for a Files text preview and indexing. No mail, archives or embedded objects.
pub fn office_text(extension: &str) -> bool {
    matches!(extension, "docx" | "odt" | "pptx" | "odp" | "epub" | "rtf")
}
