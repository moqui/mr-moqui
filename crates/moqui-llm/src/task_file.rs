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

//! The file of an `extract` task (docs/ai/Assist.md, "AI tasks and AI fields"): a receipt, an invoice or a scan whose
//! values are read. It is a file of a drive, opened as the current user ([`Named`]: a path they may not see is not found),
//! or bytes the calling code has (an upload of its request, what it read itself). A location is never taken: nothing would
//! check whose it is. An image goes to the model as a picture; a PDF gives the text of its pages, and those with none (a
//! scan), or the pages named, as pictures too.
//!
//! Only `extract` takes one. Its answer is the caller's fields and nothing else, so what a picture tells the model to do has
//! no place to go.

use std::collections::BTreeMap;
use std::sync::Arc;

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::screen::{PdfPageRange, PdfRenderer, PdfStop};
use moqui_core::web::multipart::UploadedFile;
use moqui_lib::error::Error;
use moqui_lib::object::{to_plain_string, Value};
use serde_json::Value as Json;

use crate::images::{send, STORED_SIDE};
use crate::registry::Target;

/// The largest file read.
pub const MAX_BYTES: u64 = 20_000_000;
/// The most pages of a PDF that go as pictures, and whose text is read when none are named.
pub const MAX_PAGES: u32 = 5;
/// The characters of a PDF's text read.
const MAX_TEXT: usize = 60_000;

/// Bytes the caller gave, with a name for them.
#[derive(Clone)]
pub struct Given {
    pub name: String,
    pub bytes: Arc<[u8]>,
}

impl Given {
    /// Of an uploaded file, or of bytes (a script's `Uint8Array`); `None` for anything else.
    ///
    /// # Errors
    ///
    /// Why the upload does not read, or that it is too large.
    pub fn of(value: &Value) -> Result<Option<Self>, Error> {
        match value {
            Value::Bytes(bytes) => {
                fits(bytes.len() as u64)?;
                Ok(Some(Self {
                    name: "file".to_string(),
                    bytes: bytes.as_slice().into(),
                }))
            }
            Value::Object(object) => {
                let Some(upload) = object.downcast::<UploadedFile>() else {
                    return Ok(None);
                };
                let source = upload.source()?;
                fits(source.len())?;
                Ok(Some(Self {
                    name: upload.file_name.clone(),
                    bytes: moqui_core::resource::source::read_all(source.as_ref())?.into(),
                }))
            }
            _ => Ok(None),
        }
    }
}

/// What the model gets of a file: its text, and pictures with a name each.
#[derive(Default)]
pub(crate) struct Read {
    pub text: String,
    pub images: Vec<(String, Arc<[u8]>)>,
}

fn fits(size: u64) -> Result<(), Error> {
    if size > MAX_BYTES {
        return Err(Error::new(format!(
            "the file is larger than the {} MB an AI task reads",
            MAX_BYTES / 1_000_000
        )));
    }
    Ok(())
}

/// A file of a drive, as a task's input names it (`file`: `{driveId, path}`).
struct Named {
    drive_id: String,
    path: String,
}

impl Named {
    fn of(input: &Json) -> Result<Option<Self>, Error> {
        let file = match input.get("file") {
            None | Some(Json::Null) => return Ok(None),
            Some(file) => file,
        };
        let text = |key: &str| {
            let text = file.get(key).and_then(Json::as_str).unwrap_or_default().trim();
            (!text.is_empty()).then(|| text.to_string())
        };
        match (text("driveId"), text("path")) {
            (Some(drive_id), Some(path)) => Ok(Some(Self { drive_id, path })),
            _ => Err(Error::new(
                "the file of an AI task is {driveId, path} of a file in Files, an uploaded file, or its bytes; not a location",
            )),
        }
    }

    /// Read it as the current user: `get#ResourceInfo` says whether they may. An image is not read for a model that sees
    /// none.
    fn open(&self, factory: &ExecutionContextFactory, target: &Target) -> Result<Given, Error> {
        let parameters = BTreeMap::from([
            ("driveId".to_string(), Value::string(&self.drive_id)),
            ("path".to_string(), Value::string(&self.path)),
        ]);
        let mark = ExecutionContext::with_current(|ec| ec.message().error_mark());
        let found = moqui_core::service::sync("org.moqui.resource.FileServices.get#ResourceInfo", &parameters);
        let errors: Vec<String> = mark
            .and_then(|mark| ExecutionContext::with_current(|ec| ec.message().take_errors_since(mark)))
            .unwrap_or_default();
        let found = found?;
        let Some(Value::Map(resource)) = found.get("resource").filter(|_| errors.is_empty()) else {
            return Err(Error::new(format!("{}: {}", self.path, errors.join("; "))));
        };
        let field = |key: &str| resource.get(key).map(to_plain_string).unwrap_or_default();
        if field("isDirectory") == "true" {
            return Err(Error::new(format!("{} is a folder", self.path)));
        }
        fits(field("size").parse().unwrap_or(0))?;
        if field("contentType").starts_with("image/") && !target.sees_images() {
            return Err(send::blind(target));
        }
        use std::io::Read as _;
        let opened = factory
            .resource()
            .open(&field("location"))?
            .ok_or_else(|| Error::new(format!("{} could not be read", self.path)))?;
        let mut bytes = Vec::new();
        moqui_core::resource::source::SourceReader::from(opened.source, 0)
            .take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| Error::new(format!("cannot read file: {e}")))?;
        fits(bytes.len() as u64)?;
        Ok(Given {
            name: field("name"),
            bytes: bytes.into(),
        })
    }
}

/// The file of a task's `input`, or the one `given` beside it, as the model gets it, with the pages `input.pages` names (`2`,
/// `1-3`); `None` when there is none.
///
/// # Errors
///
/// The user may not see it, it is too large, it is neither an image nor a PDF this server reads, or it says something only
/// in a picture and `target` sees none.
pub(crate) fn read(
    factory: &ExecutionContextFactory,
    input: &Json,
    given: Option<&Given>,
    target: &Target,
) -> Result<Option<Read>, Error> {
    let opened = match given {
        Some(given) => given.clone(),
        None => match Named::of(input)? {
            Some(named) => named.open(factory, target)?,
            None => return Ok(None),
        },
    };
    let ext = opened
        .name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    if !opened.bytes.starts_with(b"%PDF")
        && (moqui_core::document::office_text(&ext)
            || matches!(
                ext.as_str(),
                "xlsx" | "xlsm" | "xlsb" | "ods" | "csv" | "tsv" | "txt" | "md" | "json" | "xml" | "html"
            ))
    {
        if !input["pages"].is_null() {
            return Err(Error::new("pages is for a PDF only"));
        }
        let text = moqui_core::document::extracted_text(&opened.name, "", &opened.bytes, MAX_TEXT)
            .map_err(|reason| Error::new(format!("Document could not be read: {reason}")))?;
        if text.trim().is_empty() {
            return Err(Error::new("Document has no extractable text"));
        }
        return Ok(Some(Read {
            text,
            images: Vec::new(),
        }));
    }
    let sees = target.sees_images();
    if !sees && !opened.bytes.starts_with(b"%PDF") {
        return Err(send::blind(target));
    }
    let pages = match input.get("pages") {
        None | Some(Json::Null) => None,
        Some(pages) => {
            let text = pages.as_str().map_or_else(|| pages.to_string(), str::to_string);
            Some(crate::assist::pictures::page_range(&text).ok_or_else(|| {
                Error::new(format!(
                    "pages is a page or a range of them, such as 2 or 1-3, not {text}"
                ))
            })?)
        }
    };
    // by what it is, whatever its name says
    if !opened.bytes.starts_with(b"%PDF") {
        return Ok(Some(Read {
            text: String::new(),
            images: vec![(opened.name, opened.bytes)],
        }));
    }
    if !PdfRenderer::available() {
        return Err(Error::new(
            "this server cannot read a PDF: it has no Chromium (screen-facade/pdf@chromium-path). Give its pages as images",
        ));
    }
    let (from, to) = pages.unwrap_or((1, MAX_PAGES));
    let range = PdfPageRange {
        from,
        to: to.min(from.saturating_add(MAX_PAGES - 1)),
        // a model that sees nothing gets the text alone
        images: if sees { MAX_PAGES } else { 0 },
        draw_all: sees && pages.is_some(),
    };
    let stop: PdfStop = Arc::new(|| false);
    let found = PdfRenderer::pages(&opened.bytes, range, STORED_SIDE, MAX_TEXT, &stop).map_err(|error| {
        Error::new(format!(
            "{} could not be read as a PDF: {}",
            opened.name,
            error.message()
        ))
    })?;
    if found.list.is_empty() {
        return Err(Error::new(format!(
            "{} has {} pages, none of those asked for",
            opened.name, found.pages
        )));
    }
    let mut read = Read::default();
    for page in found.list {
        if page.scan && !sees {
            return Err(send::blind(target));
        }
        if page.scan && page.undrawn {
            return Err(Error::new(format!(
                "page {} of {} is a picture this server cannot draw",
                page.number, opened.name
            )));
        }
        if !page.text.trim().is_empty() {
            read.text
                .push_str(&format!("--- page {} ---\n{}\n", page.number, page.text.trim()));
        }
        if !page.png.is_empty() {
            read.images
                .push((format!("{}, page {}", opened.name, page.number), page.png.into()));
        }
    }
    Ok(Some(read))
}
