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

//! Select a reader by the declared type and the bytes. Never send a binary through the text fallback.
use super::{formats, json, Document, Result};
use crate::screen::{PdfPageRange, PdfRenderer};
use std::sync::Arc;

/// The kind of a document, by its first bytes, its name's extension or its declared type; and that type alone.
pub(super) fn kind_of(name: &str, mime: &str, bytes: &[u8]) -> Result<(String, String)> {
    let mut ext = name
        .rsplit_once('.')
        .map(|(_, x)| x.to_ascii_lowercase())
        .unwrap_or_default();
    let mime = mime.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    if ext.is_empty() {
        ext = super::media_types()
            .into_iter()
            .find(|(_, ty)| *ty == mime)
            .map(|(name, _)| name.to_owned())
            .unwrap_or_default();
    }
    let kind = if bytes.starts_with(b"%PDF-") {
        "pdf"
    } else if bytes.starts_with(b"SQLite format 3\0") {
        "sqlite"
    } else if bytes.starts_with(b"\xd0\xcf\x11\xe0") {
        let package = matches!(ext.as_str(), "docx" | "xlsx" | "xlsm" | "xlsb" | "pptx");
        return Err(if package && holds_encrypted_package(bytes) {
            "encrypted"
        } else {
            "unsupportedFormat"
        });
    } else if bytes.starts_with(b"PK\x03\x04") && ext.is_empty() {
        "zip"
    } else if ext.is_empty() {
        match mime.as_str() {
            "message/rfc822" => "eml",
            "text/calendar" => "ics",
            "text/vcard" => "vcf",
            "text/html" => "html",
            "text/csv" => "csv",
            "text/tab-separated-values" => "tsv",
            "application/rtf" => "rtf",
            _ => "txt",
        }
    } else {
        ext.as_str()
    };
    Ok((kind.to_owned(), mime))
}

/// Whether an OLE file is a protected Office file: its directory, of entries of 128 bytes that each begin with a name in
/// UTF-16, has the stream with the package. An older format has none.
fn holds_encrypted_package(bytes: &[u8]) -> bool {
    let name: Vec<u8> = "EncryptedPackage\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let (entries, _) = bytes.as_chunks::<128>();
    entries.iter().any(|entry| entry.starts_with(&name))
}

pub(super) fn parse(name: &str, mime: &str, bytes: &[u8], doc: &mut Document) -> Result<()> {
    let (kind, mime) = kind_of(name, mime, bytes)?;
    let kind = kind.as_str();
    doc.format = kind.to_owned();
    // A transcript must not reinterpret markup, delimiters or message bodies
    // as raw timestamped lines and skip the format's own visibility rules.
    if matches!(
        kind,
        "html" | "htm" | "csv" | "tsv" | "edi" | "x12" | "edifact" | "itrade"
    ) {
        if !doc.range["timeMs"].is_null() {
            return Err("invalidRange");
        }
        if doc.view == "transcript" {
            return Err("invalidView");
        }
    }
    for key in doc.range.as_object().into_iter().flat_map(serde_json::Map::keys) {
        let valid = match key.as_str() {
            "sheet" | "sheetIndex" | "cells" => matches!(kind, "xlsx" | "xlsm" | "xlsb" | "ods"),
            "member" => matches!(kind, "eml" | "mbox" | "zip" | "tar" | "gz" | "tgz"),
            "message" => matches!(kind, "eml" | "mbox"),
            "pages" => kind == "pdf",
            "slides" | "includeNotes" | "includeHidden" => matches!(kind, "pptx" | "odp"),
            "section" | "paragraphs" => {
                matches!(kind, "docx" | "odt" | "epub" | "rtf" | "ics" | "vcf" | "htm" | "html")
            }
            "rows" => matches!(kind, "csv" | "tsv" | "sqlite" | "sqlite3" | "db"),
            "table" => matches!(kind, "sqlite" | "sqlite3" | "db"),
            "segments" => matches!(kind, "edi" | "x12" | "edifact" | "itrade"),
            "lines" | "timeMs" => !matches!(
                kind,
                "pdf"
                    | "png"
                    | "jpg"
                    | "jpeg"
                    | "gif"
                    | "tiff"
                    | "tif"
                    | "bmp"
                    | "webp"
                    | "heif"
                    | "heic"
                    | "docx"
                    | "odt"
                    | "pptx"
                    | "odp"
                    | "epub"
                    | "rtf"
                    | "ics"
                    | "vcf"
                    | "xlsx"
                    | "xlsm"
                    | "xlsb"
                    | "ods"
                    | "zip"
                    | "tar"
                    | "gz"
                    | "tgz"
                    | "eml"
                    | "mbox"
                    | "sqlite"
                    | "db"
                    | "sqlite3"
            ),
            _ => false,
        };
        if !valid {
            return Err("invalidRange");
        }
    }
    match kind {
        "xlsx" | "xlsm" | "xlsb" | "ods" => workbook(doc, bytes),
        "docx" | "odt" | "pptx" | "odp" | "epub" | "rtf" | "eml" | "mbox" | "ics" | "vcf" | "zip" | "tar" | "gz"
        | "tgz" => formats::parse(kind, bytes, &doc.range.clone(), doc),
        "sqlite" | "sqlite3" | "db" => crate::script::host::sqlite::document(bytes, doc),
        "pdf" => pdf(doc, bytes),
        "doc" | "ppt" | "xls" | "msg" => Err("unsupportedFormat"),
        "png" | "jpg" | "jpeg" | "gif" | "tiff" | "tif" | "bmp" | "webp" | "heif" | "heic" => image(doc, bytes),
        _ if mime.starts_with("image/") => image(doc, bytes),
        _ if mime.starts_with("audio/") || mime.starts_with("video/") => Err("needsTranscript"),
        _ if matches!(
            kind,
            "txt"
                | "md"
                | "markdown"
                | "log"
                | "csv"
                | "tsv"
                | "xml"
                | "json"
                | "html"
                | "htm"
                | "yaml"
                | "yml"
                | "edi"
                | "x12"
                | "edifact"
                | "itrade"
                | "rs"
                | "py"
                | "js"
                | "java"
                | "ts"
                | "css"
                | "sql"
                | "toml"
                | "jsonl"
                | "sh"
                | "qvue"
                | "vue"
                | "properties"
                | "adoc"
                | "ini"
        ) || moqui_lib::resource::is_text_content_type(&mime)
            || mime == "application/csv"
            || mime == "application/x-yaml" =>
        {
            text(doc, bytes, kind)
        }
        _ => Err("unsupportedFormat"),
    }
}

fn text(doc: &mut Document, bytes: &[u8], kind: &str) -> Result<()> {
    let (text, _, loss) = encoding_rs::UTF_8.decode(bytes);
    if text.contains('\0') || bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"MZ\x90") {
        return Err("unsupportedFormat");
    }
    if loss {
        doc.warn("Some characters could not be decoded.")
    }
    // Bound work even when a selector would discard every line. In particular,
    // allocating a CSV field index for every delimiter may dwarf the input.
    let text = if let Some((end, _)) = text.char_indices().nth(super::MAX_CHARS) {
        doc.warn("Text reached the extraction limit. The last record may be incomplete.");
        &text[..end]
    } else {
        text.as_ref()
    };
    doc.check()?;
    if matches!(kind, "csv" | "tsv") {
        doc.views.push("rows");
        if doc.view != "text" && doc.range["lines"].is_null() {
            let mut csv = csv::ReaderBuilder::new()
                .has_headers(false)
                .flexible(true)
                .delimiter(if kind == "csv" { b',' } else { b'\t' })
                .from_reader(text.as_bytes());
            for (i, row) in csv.records().enumerate() {
                let row = row.map_err(|_| "malformed")?;
                if doc.info {
                    doc.outline.push(json!({"columns":row.len()}));
                    break;
                }
                if row.len() > 26 {
                    doc.warn("Only the first 26 columns are shown.")
                }
                let cells: Vec<_> = row.iter().take(26).collect();
                if !doc.push(json!({"rows":[i+1,i+1]}), "rows", json!([cells])) {
                    break;
                }
            }
            return Ok(());
        }
    }
    if doc.info {
        doc.outline.push(json!({"lines":text.lines().count()}));
        return Ok(());
    }
    if doc.view == "transcript" || !doc.range["timeMs"].is_null() {
        doc.views.push("transcript");
        let mut prior = None;
        for (i, line) in text.lines().enumerate() {
            if i % 1024 == 0 {
                doc.check()?;
            }
            let Some(time) = timestamp(line) else { continue };
            if let Some((n, start, body)) = prior.take() {
                if !doc.text(json!({"lines":[n,n],"timeMs":[start,time]}), body) {
                    break;
                }
            }
            prior = Some((i + 1, time, line));
        }
        if let Some((n, start, body)) = prior {
            doc.text(json!({"lines":[n,n],"timeMs":[start,start+1]}), body);
            doc.warn("Only the start of the final turn is known.");
        }
        return Ok(());
    }
    if matches!(kind, "html" | "htm") {
        for (i, block) in crate::screen::html_text::html_text(text).blocks.iter().enumerate() {
            if !doc.text(json!({"paragraphs":[i+1,i+1]}), &block.text) {
                break;
            }
        }
    } else if matches!(kind, "edi" | "x12" | "edifact" | "itrade") {
        let segments = crate::edi::document_segments(text, kind).map_err(|_| "malformed")?;
        for (i, line) in segments.enumerate() {
            if !doc.text(json!({"segments":[i+1,i+1]}), line.trim()) {
                break;
            }
        }
    } else {
        for (i, line) in text.lines().enumerate() {
            if !doc.text(json!({"lines":[i+1,i+1]}), line) {
                break;
            }
        }
    }
    Ok(())
}

fn image(doc: &mut Document, bytes: &[u8]) -> Result<()> {
    use crate::service::model_image;
    if !cfg!(feature = "image") || (matches!(doc.format.as_str(), "heif" | "heic") && !cfg!(feature = "heic")) {
        return Err("featureOff");
    }
    doc.views = vec!["image"];
    if doc.range.as_object().is_some_and(|range| !range.is_empty()) {
        return Err("invalidRange");
    }
    if doc.info {
        // The optional HEIC decoder works outside image::ImageReader.
        let size = model_image::size_of(bytes);
        if size.is_none() {
            if !matches!(doc.format.as_str(), "heif" | "heic") || bytes.get(4..8) != Some(b"ftyp") {
                return Err("malformed");
            }
            doc.warn("Image dimensions unavailable without decoding.");
        }
        doc.outline.push(json!({"size":size}));
    } else if doc.query.is_some() {
        doc.warn("Image has no searchable text.")
    } else if !doc.vision {
        return Err("needsVision");
    } else {
        let rendered = model_image::render(bytes, 2576).map_err(|e| match e {
            model_image::RenderError::Busy(_) => "busy",
            _ => "malformed",
        })?;
        doc.images.push(("Image 1".into(), rendered.bytes));
        doc.push(json!({"frame":1}), "image", json!(0));
        if matches!(doc.format.as_str(), "gif" | "webp" | "tiff" | "tif" | "heic" | "heif")
            || bytes.starts_with(b"GIF8")
            || bytes.get(8..12) == Some(b"WEBP")
            || bytes.starts_with(b"II*\0")
            || bytes.starts_with(b"MM\0*")
        {
            doc.warn("First image only.")
        }
    }
    Ok(())
}

fn pdf(doc: &mut Document, bytes: &[u8]) -> Result<()> {
    if !PdfRenderer::available() {
        return Err("featureOff");
    }
    doc.views.push("image");
    if doc.view == "image" && !doc.info {
        if doc.query.is_some() {
            return Err("invalidView");
        }
        if !doc.vision {
            return Err("needsVision");
        }
    }
    let pages = &doc.range["pages"];
    let from = u32::try_from(pages[0].as_u64().unwrap_or(1)).map_err(|_| "invalidRange")?;
    let end = u32::try_from(pages[1].as_u64().unwrap_or(u64::from(u32::MAX))).map_err(|_| "invalidRange")?;
    let draw = doc.query.is_none() && !doc.info && doc.vision && doc.view != "text";
    let range = PdfPageRange {
        from,
        to: if doc.info {
            from
        } else {
            end.min(from.saturating_add(199))
        },
        draw_all: draw && (doc.view == "image" || !pages.is_null()),
        images: if draw { 5 } else { 0 },
    };
    let timeout = doc.deadline;
    let stop = doc.stop.clone();
    let stop: crate::screen::PdfStop =
        Arc::new(move || stop.as_ref().is_some_and(|s| s()) || timeout.is_some_and(|d| std::time::Instant::now() >= d));
    let read = PdfRenderer::pages(bytes, range, 2576, super::MAX_CHARS, &stop)
        .map_err(|_| doc.check().err().unwrap_or("malformed"))?;
    pdf_pages(doc, read, end)
}

/// Convert the engine's response into the same page-numbered parts as the other readers.
/// Keep scan gaps explicit even in a search with no matching text.
pub(super) fn pdf_pages(doc: &mut Document, read: crate::screen::PdfPreview, end: u32) -> Result<()> {
    doc.outline.push(json!({"pages":read.pages}));
    if doc.info {
        return Ok(());
    }
    if read.list.is_empty() {
        return Err("invalidRange");
    }
    if read.list.last().is_none_or(|p| p.number < read.pages.min(end)) {
        doc.warn("More pages available. Request a narrower page range.")
    }
    // The browser counts UTF-16 units, and can cut the last page inside its text layer.
    if read.list.iter().map(|p| p.text.encode_utf16().count()).sum::<usize>() >= super::MAX_CHARS {
        doc.warn("PDF text reached the extraction limit.");
    }
    for page in read.list {
        doc.check()?;
        let at = json!({"pages":[page.number,page.number]});
        if !page.text.is_empty() && doc.view != "image" {
            doc.text(at.clone(), &page.text);
        }
        if page.undrawn || (page.png.is_empty() && (page.scan || doc.view == "image")) {
            doc.warn(&format!("Page {} has missing image content.", page.number));
        }
        if !page.png.is_empty() && doc.query.is_none() && doc.view != "text" && doc.vision {
            if doc.images.len() >= 5 {
                doc.warn("Image limit reached. Request a narrower page range.");
                continue;
            }
            doc.push(at, "image", json!(doc.images.len()));
            doc.images.push((format!("Page {}", page.number), page.png));
        }
    }
    if doc.parts.is_empty() && !doc.vision && doc.query.is_none() {
        return Err("needsVision");
    }
    Ok(())
}

#[cfg(not(feature = "xlsx"))]
fn workbook(_: &mut Document, _: &[u8]) -> Result<()> {
    Err("featureOff")
}

#[cfg(feature = "xlsx")]
fn workbook(doc: &mut Document, bytes: &[u8]) -> Result<()> {
    use crate::service::spreadsheet;
    use calamine::Reader;
    formats::check_package(bytes, doc)?;
    let (mut book, _slot) = spreadsheet::open_book(bytes, spreadsheet::REQUEST_CELLS).map_err(|e| {
        if spreadsheet::is_slot_busy(&e) {
            "busy"
        } else {
            "malformed"
        }
    })?;
    doc.views.push("rows");
    let sheets = spreadsheet::visible_sheet_names(&book).map_err(|_| "malformed")?;
    if sheets.len() != book.sheets_metadata().len() {
        doc.warn("Hidden sheets omitted.");
    }
    for (i, name) in sheets.iter().enumerate() {
        doc.outline.push(json!({"sheet":name,"sheetIndex":i+1}));
    }
    if doc.info {
        return Ok(());
    }
    let range = doc.range.clone();
    let selected = if let Some(index) = range["sheetIndex"].as_u64() {
        if !range["sheet"].is_null() {
            return Err("invalidRange");
        }
        let index = usize::try_from(index - 1).map_err(|_| "invalidRange")?;
        Some(sheets.get(index).ok_or("invalidRange")?.as_str())
    } else {
        range["sheet"].as_str()
    };
    let cells = range["cells"].as_str().map(cell_range).transpose()?;
    if selected.is_some_and(|s| !sheets.iter().any(|n| n == s)) {
        return Err("invalidRange");
    }
    for (i, name) in sheets.iter().enumerate() {
        if selected.map_or(i > 0 && doc.query.is_none(), |s| s != name) {
            continue;
        }
        let mut row = None;
        let mut values = Vec::<String>::new();
        let mut left = 0;
        let emit = |doc: &mut Document, row: u32, left: u32, values: &mut Vec<String>| {
            let last = left + u32::try_from(values.len()).unwrap_or(26) - 1;
            let at = json!({"sheet":name,"sheetIndex":i+1,"rows":[row,row],"cells":format!("{}{row}:{}{row}",column_name(left),column_name(last))});
            if doc.view == "text" {
                doc.text(at, &values.join("\t"))
            } else {
                doc.push(at, "rows", json!([values]))
            }
        };
        let result = spreadsheet::visit_cells(&mut book, name, |r, c, value| {
            if r >= 1_048_576 || c >= 16_384 {
                doc.cut = true;
                return false;
            }
            let (r, c) = (r + 1, c + 1);
            if let Some((x, y, end_x, end_y)) = cells {
                if r > end_y {
                    return false;
                }
                if r < y || c < x || c > end_x {
                    return true;
                }
            }
            if row != Some(r) || c >= left + 26 || c < left {
                if let Some(prev) = row.take() {
                    if !emit(doc, prev, left, &mut values) {
                        return false;
                    }
                }
                left = cells.map_or(c, |b| b.0);
                row = Some(r);
                values = vec![String::new(); cells.map_or(1, |b| (b.2 - left + 1) as usize)];
            }
            let idx = (c - left) as usize;
            if values.len() <= idx {
                values.resize(idx + 1, String::new());
            }
            values[idx] = spreadsheet::cell_text(&value);
            true
        });
        if let Some(prev) = row {
            emit(doc, prev, left, &mut values);
        }
        if result.is_err() {
            doc.warn(&format!("Could not read all of sheet {name}."));
        }
        doc.check()?;
        if doc.cut {
            break;
        }
    }
    Ok(())
}

#[cfg(feature = "xlsx")]
fn column_name(mut n: u32) -> String {
    let mut s = String::new();
    while n > 0 {
        n -= 1;
        s.insert(0, char::from(b'A' + (n % 26) as u8));
        n /= 26;
    }
    s
}

#[cfg(feature = "xlsx")]
fn cell_range(text: &str) -> Result<(u32, u32, u32, u32)> {
    let cell = |s: &str| -> Result<(u32, u32)> {
        let i = s.find(|c: char| c.is_ascii_digit()).ok_or("invalidRange")?;
        let (col, row) = s.split_at(i);
        if col.is_empty() || i > 3 || !col.bytes().all(|b| b.is_ascii_alphabetic()) {
            return Err("invalidRange");
        }
        let x = col
            .bytes()
            .fold(0u32, |v, b| v * 26 + u32::from(b.to_ascii_uppercase() - b'A' + 1));
        let y = row.parse::<u32>().map_err(|_| "invalidRange")?;
        if x > 16384 || y == 0 || y > 1048576 {
            return Err("invalidRange");
        }
        Ok((x, y))
    };
    let (a, b) = text.split_once(':').unwrap_or((text, text));
    let (x, y) = cell(a)?;
    let (right, end) = cell(b)?;
    if right < x || end < y || right - x >= 26 {
        return Err("invalidRange");
    }
    Ok((x, y, right, end))
}

fn timestamp(line: &str) -> Option<u64> {
    let fields: Vec<_> = line.trim_start_matches([' ', '*', '[']).get(..8)?.split(':').collect();
    if fields.len() != 3 || fields.iter().any(|s| s.len() != 2) {
        return None;
    }
    let mut n = 0;
    for f in fields {
        n = n * 60 + f.parse::<u64>().ok()?;
    }
    Some(n * 1000)
}
