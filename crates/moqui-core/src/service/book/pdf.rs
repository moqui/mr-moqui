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

//! What a PDF says of itself (`org.moqui.media.MediaServices` `read#PdfInfo`; its contract is in MediaServices.xml), and its first
//! page as a picture, of which the store of derived pictures makes its own ([`first_page`]).
//!
//! No bytes of the file are parsed here: the engine of [`PdfRenderer`] does it, in a page of its browser that reaches nothing.

use std::collections::BTreeMap;

use moqui_lib::object::Value;

use crate::context::ExecutionContext;
use crate::entity::EntityFacade;
use crate::resource::source::ByteSource;
use crate::screen::{PdfPreview, PdfRenderer};
use crate::service::derived::Why;
use crate::service::photo::{location, open, values, Out, Parameters};

/// The most bytes that are given to the engine, where the setting of its own limit says nothing.
const MOST_BYTES: u64 = 25 << 20;

pub(super) fn register(
    map: &mut BTreeMap<&'static str, crate::service::rust_services::RustServiceFn>,
) -> Result<(), String> {
    rust_service!(map, read_pdf_info)
}

/// The engine's answer for the PDF, with its first page as a picture whose longest side is `side`, or none.
fn asked(content: &dyn ByteSource, side: Option<u32>) -> Result<PdfPreview, Why> {
    if !PdfRenderer::available() {
        return Err(Why::new("notAvailable", "This server has no program that reads a PDF"));
    }
    let head = content.read_at(0, 1024).map_err(|err| Why::failed(err.message()))?;
    // some programs write a line before it, which readers allow
    if !head.windows(5).any(|part| part == b"%PDF-") {
        return Err(Why::new("unsupported", "The file is not a PDF"));
    }
    let most = ExecutionContext::with_current(|ctx| {
        let factory = ctx.factory();
        factory.conf_number("screen-facade/pdf", "preview-max-size", MOST_BYTES)
    });
    let size = content.len();
    if size > most.unwrap_or(MOST_BYTES) {
        return Err(Why::new("refused", "The PDF is too large to be looked into here"));
    }
    let size = usize::try_from(size).map_err(Why::failed)?;
    let bytes = content.read_at(0, size).map_err(|err| Why::failed(err.message()))?;
    let read = PdfRenderer::preview(&bytes, side.is_some(), side.unwrap_or(16), 0, 0).map_err(|err| {
        // else the browser's own fault, or the time
        if err.message().contains("pdf.js could not") {
            Why::new("badInput", "The PDF is damaged or locked and cannot be read")
        } else {
            Why::failed(err.message())
        }
    })?;
    if read.pages == 0 {
        return Err(Why::new("badInput", "The PDF has no pages"));
    }
    Ok(read)
}

/// The first page of a PDF as a PNG whose longest side is `side`.
#[cfg(feature = "image")]
pub(in crate::service) fn first_page(content: &dyn ByteSource, side: u32) -> Result<Vec<u8>, Why> {
    Ok(asked(content, Some(side))?.png)
}

/// `read#PdfInfo`: how many pages a PDF has, and what it says of itself.
fn read_pdf_info(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    let content = match location(parameters).and_then(|location| open(&location)) {
        Ok(content) => content,
        Err(refused) => return refused,
    };
    let read = match asked(&*content, None) {
        Ok(read) => read,
        Err(why) => return why.answer(),
    };
    let said = |text: &str| {
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        (!text.is_empty()).then(|| Value::String(text))
    };
    Ok(values([
        ("title", said(&read.title)),
        ("author", said(&read.author)),
        ("language", said(&read.language)),
        ("pageCount", i32::try_from(read.pages).ok().map(Value::I32)),
        ("structureTag", Some(Value::String(format!("pages:{}", read.pages)))),
    ]))
}
