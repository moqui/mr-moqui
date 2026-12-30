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

//! PDF output for the `html-print` mode. The engine is the host's (`plans/archive/Architecture-Proposal.md`, Tool components
//! and print): one long-lived Chromium. Core has no browser, so the host installs a [`PdfEngine`] at startup. With
//! none installed, or a build without the `pdf` feature, a request for PDF bytes reports that PDF is not available.
//!
//! The engine's page makes no request, so an `<img>` whose `src` is a resource location (`component://`,
//! `dbresource://`, and the other schemes of the resource facade) is given its bytes as a `data:` URL first, as Java's
//! FOP resolved image URIs through the resource facade. An `http` or `https` source is not fetched. A print
//! `@font-face` whose source is `/libs/fonts-extra/*.woff2` is inlined the same way, and only when its
//! `unicode-range` contains a character of the document or of a page margin `content`.
//!
//! The same engine previews a PDF ([`PdfRenderer::preview`]): the vendored pdf.js (`webroot/libs/pdfjs`) runs in the
//! engine's page, draws page 1 to a PNG and reads the text of the first pages, or reads a range of pages one by one and
//! draws those with no text ([`PdfRenderer::pages`]). An engine that has no page to run it in
//! keeps the default [`PdfEngine::preview`], which reports that previews are not supported.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::{Arc, OnceLock, RwLock};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use moqui_lib::sync::{read, write};

use crate::context::{Error, ExecutionContext};

/// What a caller sees when it asks for PDF bytes and the host installed no engine.
pub const PDF_UNAVAILABLE: &str =
    "PDF is not available: no Chromium binary was found (run ./moq chromium-download or set screen-facade/pdf@chromium-path)";

/// Turns an `html-print` document into PDF bytes. It blocks the calling worker until the bytes come back, so a
/// caller renders the document first and holds no enlisted connection while it waits.
pub trait PdfEngine: Send + Sync {
    /// # Errors
    ///
    /// Returns an error when the browser fails, exits, or the render passes its timeout.
    fn render(&self, html_print_document: &str) -> Result<Vec<u8>, Error>;

    /// Whether its browser runs or may start: false once a start failed. The default takes an engine as able.
    fn able(&self) -> bool {
        true
    }

    /// Capture a completed self-contained HTML report as PNG under the same isolation as PDF.
    fn render_png(&self, _html_document: &str) -> Result<Vec<u8>, Error> {
        Err(Error::new(
            "PNG report rendering is not supported by the installed PDF engine",
        ))
    }

    /// Page 1 of a PDF as a PNG, with the page count and the text of the first pages. Blocks like [`Self::render`].
    ///
    /// # Errors
    ///
    /// Returns an error when the engine cannot preview (the default), the PDF does not open, or the browser fails.
    fn preview(&self, request: &PdfPreviewRequest<'_>) -> Result<PdfPreview, Error> {
        let _ = request;
        Err(Error::new(PREVIEW_UNSUPPORTED))
    }
}

/// What the default [`PdfEngine::preview`] reports.
pub const PREVIEW_UNSUPPORTED: &str = "PDF preview is not supported by the installed PDF engine";

/// Where the vendored pdf.js modules are.
pub const PDFJS_LOCATION: &str = "component://webroot/screen/webroot/libs/pdfjs/pdf.min.mjs";
/// The pdf.js worker module, run on the page's main thread.
pub const PDFJS_WORKER_LOCATION: &str = "component://webroot/screen/webroot/libs/pdfjs/pdf.worker.min.mjs";
/// pdf.js's decoder of JPEG 2000 pictures, and the one of JBIG2: what many scanners write.
const OPENJPEG_LOCATION: &str = "component://webroot/screen/webroot/libs/pdfjs/openjpeg.wasm";
const JBIG2_LOCATION: &str = "component://webroot/screen/webroot/libs/pdfjs/jbig2.wasm";

/// The source text of the pdf.js modules, given to the engine's page.
#[derive(Debug)]
pub struct PdfLibrary {
    /// `pdf.min.mjs`.
    pub main: String,
    /// `pdf.worker.min.mjs`.
    pub worker: String,
    /// `openjpeg.wasm` and `jbig2.wasm`; empty when one is not there, so its pictures are not drawn
    /// ([`PdfPage::undrawn`]).
    pub openjpeg: Vec<u8>,
    pub jbig2: Vec<u8>,
}

/// Whether the work a read of a PDF is for was stopped, asked while it waits and works.
pub type PdfStop = Arc<dyn Fn() -> bool + Send + Sync>;

/// What to preview, and how much.
pub struct PdfPreviewRequest<'a> {
    /// The PDF.
    pub pdf: &'a [u8],
    /// pdf.js.
    pub library: &'a PdfLibrary,
    /// Whether to draw page 1; false reads only the text.
    pub image: bool,
    /// The longest side of the image, in pixels.
    pub max_size: u32,
    /// The pages whose text is read, from page 1.
    pub text_pages: u32,
    /// The most characters of text returned.
    pub max_chars: usize,
    /// Read these pages one by one into [`PdfPreview::list`], in place of page 1 and the text of the first pages.
    pub range: Option<PdfPageRange>,
    /// Stops the read when it says so.
    pub stop: Option<&'a PdfStop>,
}

/// The pages of a PDF to read one by one, from 1 and both included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PdfPageRange {
    pub from: u32,
    pub to: u32,
    /// The most pages drawn, the first of those that are to be.
    pub images: u32,
    /// Draw every page; else only one with no text of its own (a scan).
    pub draw_all: bool,
}

/// A preview: page 1 as a PNG (empty when no image was asked for), its size, the page count, and the text.
#[derive(Debug, Default)]
pub struct PdfPreview {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub pages: u32,
    pub text: String,
    /// The pages of the request's `range`, when it has one.
    pub list: Vec<PdfPage>,
    /// What the file says of itself, at most 1,000 characters each; empty for nothing.
    pub title: String,
    pub author: String,
    pub language: String,
}

/// One page of a PDF.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PdfPage {
    pub number: u32,
    /// Its text layer; empty or a few characters for a scan.
    pub text: String,
    /// Whether it has (nearly) no text, so only its picture says what is on it.
    pub scan: bool,
    /// Its picture as a PNG, when it was drawn.
    pub png: Vec<u8>,
    /// Some of it could not be drawn (a picture in a format with no decoder, or a broken one), so `png` lacks it.
    pub undrawn: bool,
}

enum Installed {
    Engine(Arc<dyn PdfEngine>),
    /// Why there is no engine, reported to every caller.
    Unavailable(String),
}

fn slot() -> &'static RwLock<Option<Installed>> {
    static SLOT: RwLock<Option<Installed>> = RwLock::new(None);
    &SLOT
}

/// Use `engine` for every PDF in this process.
pub fn install_pdf_engine(engine: Arc<dyn PdfEngine>) {
    *write(slot()) = Some(Installed::Engine(engine));
}

/// No engine; every caller gets `reason`, for example that the build left out the `pdf` feature.
pub fn install_pdf_unavailable(reason: impl Into<String>) {
    *write(slot()) = Some(Installed::Unavailable(reason.into()));
}

/// Whether an engine is installed (not none, nor a reason there is none): a host with an engine of its own (the
/// desktop app's CEF) installs it only where the server found no Chromium.
#[must_use]
pub fn pdf_engine_installed() -> bool {
    matches!(&*read(slot()), Some(Installed::Engine(_)))
}

/// Remove the installed engine or reason.
pub fn clear_pdf_engine() {
    *write(slot()) = None;
}

/// Remove `engine` if it is still the installed one, or with `None` a reason if one is installed. A host's guard
/// removes only what it installed: a server that boots again in the same process (after loading an empty database)
/// installs its own engine before the first boot's guard drops.
pub fn remove_pdf_engine(engine: Option<&Arc<dyn PdfEngine>>) {
    let mut slot = write(slot());
    let installed = match (&*slot, engine) {
        (Some(Installed::Engine(current)), Some(engine)) => {
            std::ptr::addr_eq(Arc::as_ptr(current), Arc::as_ptr(engine))
        }
        (Some(Installed::Unavailable(_)), None) => true,
        _ => false,
    };
    if installed {
        *slot = None;
    }
}

thread_local! {
    /// The data file whose service this thread runs ([`loading`]).
    static LOADING: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// This thread runs a service of the data file at `location`, until the guard is dropped.
pub(crate) fn loading(location: &str) -> impl Drop {
    struct Loading(Option<String>);
    impl Drop for Loading {
        fn drop(&mut self) {
            LOADING.with(|loading| *loading.borrow_mut() = self.0.take());
        }
    }
    Loading(LOADING.with(|loading| loading.borrow_mut().replace(location.to_string())))
}

/// What a document is when no browser can print it: `err`, or in the load of a demo data file [`blank_pdf`].
fn not_printed(err: Error) -> Result<Vec<u8>, Error> {
    let demo = LOADING.with(|loading| loading.borrow().clone()).filter(|location| {
        let path = ExecutionContext::with_current(|ec| {
            let reference = ec.factory().resource().get(location).ok()?;
            reference.file_path().map(std::path::Path::to_path_buf)
        });
        path.flatten().is_some_and(|path| {
            crate::entity::load_feed::data_types_of(&path)
                .iter()
                .any(|kind| kind == "demo")
        })
    });
    let Some(location) = demo else {
        return Err(err);
    };
    tracing::error!("A document of the demo data of {location} was not printed, a blank page stands for it: {err}");
    Ok(blank_pdf())
}

/// A PDF of one page that says it was not printed.
fn blank_pdf() -> Vec<u8> {
    let text = "BT /F1 12 Tf 72 720 Td (Not printed: this server had no browser to print with) Tj ET";
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>"
            .to_string(),
        format!("<< /Length {} >>\nstream\n{text}\nendstream", text.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    let mut pdf = String::from("%PDF-1.4\n");
    let mut table = String::from("0000000000 65535 f \n");
    for (index, object) in objects.iter().enumerate() {
        table.push_str(&format!("{:010} 00000 n \n", pdf.len()));
        pdf.push_str(&format!("{} 0 obj\n{object}\nendobj\n", index + 1));
    }
    let (count, at) = (objects.len() + 1, pdf.len());
    pdf.push_str(&format!(
        "xref\n0 {count}\n{table}trailer\n<< /Size {count} /Root 1 0 R >>\nstartxref\n{at}\n%%EOF\n"
    ));
    pdf.into_bytes()
}

/// The PDF renderer: the installed engine.
pub struct PdfRenderer;

impl PdfRenderer {
    pub fn render_png(html_document: &str) -> Result<Vec<u8>, Error> {
        let engine = match &*read(slot()) {
            Some(Installed::Engine(engine)) => Arc::clone(engine),
            Some(Installed::Unavailable(reason)) => return Err(Error::new(reason.clone())),
            None => return Err(Error::new(PDF_UNAVAILABLE)),
        };
        engine.render_png(&inline_images(&inline_print_fonts(html_document)))
    }
    /// Whether an engine is installed.
    #[must_use]
    pub fn available() -> bool {
        matches!(*read(slot()), Some(Installed::Engine(_)))
    }

    /// PDF bytes for an `html-print` document, its resource images and the print faces it uses inlined.
    ///
    /// # Errors
    ///
    /// Returns [`PDF_UNAVAILABLE`] (or the installed reason) when there is no engine, else the engine's error. Not in the
    /// load of a demo data file ([`loading`]) on a machine with no browser able to start: that logs an error and has a page
    /// that says so, so the rest of the file's rows are there.
    pub fn render(html_print_document: &str) -> Result<Vec<u8>, Error> {
        let engine = match &*read(slot()) {
            Some(Installed::Engine(engine)) => Ok(Arc::clone(engine)),
            Some(Installed::Unavailable(reason)) => Err(Error::new(reason.clone())),
            None => Err(Error::new(PDF_UNAVAILABLE)),
        };
        let engine = match engine {
            Ok(engine) => engine,
            Err(err) => return not_printed(err),
        };
        match engine.render(&inline_images(&inline_print_fonts(html_print_document))) {
            Err(err) if !engine.able() => not_printed(err),
            rendered => rendered,
        }
    }

    /// A preview of `pdf` from the installed engine: page 1 drawn to fit `max_size` pixels when `image` is set, and up
    /// to `max_chars` of the text of the first `text_pages` pages.
    ///
    /// # Errors
    ///
    /// Returns [`PDF_UNAVAILABLE`] (or the installed reason) when there is no engine, an error when pdf.js cannot be
    /// read, else the engine's error.
    pub fn preview(
        pdf: &[u8],
        image: bool,
        max_size: u32,
        text_pages: u32,
        max_chars: usize,
    ) -> Result<PdfPreview, Error> {
        Self::read(pdf, image, max_size, text_pages, max_chars, None, None)
    }

    /// The pages of `pdf` in `range`, each with its text and those to be drawn as a PNG that fits `max_size` pixels
    /// ([`PdfPreview::list`]), up to `max_chars` of text in all; and the page count. `stop` ends it early, and it waits
    /// only so long for a free page of the engine.
    ///
    /// # Errors
    ///
    /// As [`Self::preview`].
    pub fn pages(
        pdf: &[u8],
        range: PdfPageRange,
        max_size: u32,
        max_chars: usize,
        stop: &PdfStop,
    ) -> Result<PdfPreview, Error> {
        Self::read(pdf, false, max_size, 0, max_chars, Some(range), Some(stop))
    }

    fn read(
        pdf: &[u8],
        image: bool,
        max_size: u32,
        text_pages: u32,
        max_chars: usize,
        range: Option<PdfPageRange>,
        stop: Option<&PdfStop>,
    ) -> Result<PdfPreview, Error> {
        let engine = match &*read(slot()) {
            Some(Installed::Engine(engine)) => Arc::clone(engine),
            Some(Installed::Unavailable(reason)) => return Err(Error::new(reason.clone())),
            None => return Err(Error::new(PDF_UNAVAILABLE)),
        };
        let library = pdf_library()?;
        engine.preview(&PdfPreviewRequest {
            pdf,
            library: &library,
            image,
            max_size,
            text_pages,
            max_chars,
            range,
            stop,
        })
    }
}

/// pdf.js, read once through the resource facade. A failed read is not kept, so a later call tries again.
fn pdf_library() -> Result<Arc<PdfLibrary>, Error> {
    static LIBRARY: OnceLock<Arc<PdfLibrary>> = OnceLock::new();
    if let Some(library) = LIBRARY.get() {
        return Ok(Arc::clone(library));
    }
    let read = |location: &str| {
        let text = ExecutionContext::with_current(|ctx| {
            ctx.factory()
                .resource()
                .get(location)
                .and_then(|resource| resource.read_text())
        })
        .unwrap_or_else(|| Err(Error::new("no execution context is entered")));
        // A test context has no webroot component.
        #[cfg(test)]
        let text = text.or_else(|_| {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../runtime/components/base/webroot/screen/webroot")
                .join(location.trim_start_matches("component://webroot/screen/webroot/"));
            std::fs::read_to_string(path).map_err(|err| Error::new(err.to_string()))
        });
        text.map_err(|err| Error::new(format!("pdf.js is not available at {location}: {}", err.message())))
    };
    let decoder = |location: &str| {
        let bytes = ExecutionContext::with_current(|ctx| ctx.factory().resource().location_bytes(location));
        bytes.and_then(Result::ok).flatten().unwrap_or_else(|| {
            tracing::error!("{location} is missing (./moq build-js): its pictures in a PDF are not drawn");
            Vec::new()
        })
    };
    let library = Arc::new(PdfLibrary {
        main: read(PDFJS_LOCATION)?,
        worker: read(PDFJS_WORKER_LOCATION)?,
        openjpeg: decoder(OPENJPEG_LOCATION),
        jbig2: decoder(JBIG2_LOCATION),
    });
    Ok(Arc::clone(LIBRARY.get_or_init(|| library)))
}

/// The document with the `src` of each `<img>` that names a resource location replaced by a `data:` URL of the image.
/// A source that cannot be read, or is not an image Chromium shows, is left as written with a warning naming it.
fn inline_images(html: &str) -> Cow<'_, str> {
    let lower = html.to_ascii_lowercase();
    if !lower.contains("<img") {
        return Cow::Borrowed(html);
    }
    let mut out = String::with_capacity(html.len());
    let mut copied = 0;
    let mut from = 0;
    while let Some(found) = lower[from..].find("<img") {
        let start = from + found + "<img".len();
        let Some((value, end)) = src_value(html, start) else {
            from = start;
            continue;
        };
        from = end;
        let location = decode_attribute(html[value.clone()].trim());
        if let Some(url) = data_url(&location) {
            out.push_str(&html[copied..value.start]);
            out.push_str(&url);
            copied = value.end;
        }
    }
    if copied == 0 {
        return Cow::Borrowed(html);
    }
    out.push_str(&html[copied..]);
    Cow::Owned(out)
}

/// The byte range of the `src` value of the tag whose attributes start at `start`, and where the tag ends. `None`
/// when the tag has no `src`.
fn src_value(html: &str, start: usize) -> Option<(std::ops::Range<usize>, usize)> {
    let bytes = html.as_bytes();
    // `<imgx` is another element
    if !bytes
        .get(start)
        .is_some_and(|byte| byte.is_ascii_whitespace() || *byte == b'/')
    {
        return None;
    }
    let mut index = start;
    let mut src = None;
    loop {
        while bytes
            .get(index)
            .is_some_and(|byte| byte.is_ascii_whitespace() || *byte == b'/')
        {
            index += 1;
        }
        match bytes.get(index) {
            None => return None,
            Some(b'>') => return src.map(|range| (range, index + 1)),
            Some(_) => {}
        }
        let name_start = index;
        while bytes
            .get(index)
            .is_some_and(|byte| !byte.is_ascii_whitespace() && !matches!(byte, b'=' | b'>' | b'/'))
        {
            index += 1;
        }
        let name = &html[name_start..index];
        while bytes.get(index).is_some_and(u8::is_ascii_whitespace) {
            index += 1;
        }
        if bytes.get(index) != Some(&b'=') {
            continue;
        }
        index += 1;
        while bytes.get(index).is_some_and(u8::is_ascii_whitespace) {
            index += 1;
        }
        let value = match bytes.get(index) {
            Some(quote @ (b'"' | b'\'')) => {
                let close = html[index + 1..].find(char::from(*quote))? + index + 1;
                let range = index + 1..close;
                index = close + 1;
                range
            }
            _ => {
                let value_start = index;
                while bytes
                    .get(index)
                    .is_some_and(|byte| !byte.is_ascii_whitespace() && *byte != b'>')
                {
                    index += 1;
                }
                value_start..index
            }
        };
        if src.is_none() && name.eq_ignore_ascii_case("src") {
            src = Some(value);
        }
    }
}

/// An attribute value with the entities a template's HTML escaping writes turned back into text.
fn decode_attribute(text: &str) -> Cow<'_, str> {
    if !text.contains('&') {
        return Cow::Borrowed(text);
    }
    Cow::Owned(
        text.replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&#39;", "'")
            .replace("&#x27;", "'")
            .replace("&#123;", "{")
            .replace("&amp;", "&"),
    )
}

/// The `data:` URL for the image at `location`, or `None` to leave the source as written: a `data:` URL already, an
/// `http` or `https` URL, a path with no resource scheme (which the resource facade would read as a file), a location
/// that cannot be read, or bytes that are not an image.
fn data_url(location: &str) -> Option<String> {
    let scheme = match location.split_once(':') {
        Some((scheme, _)) if scheme.len() > 1 && !scheme.contains('/') => scheme.to_ascii_lowercase(),
        _ => {
            tracing::warn!(src = location, "PDF image not inlined: it is not a resource location");
            return None;
        }
    };
    if matches!(scheme.as_str(), "data" | "http" | "https") {
        if scheme != "data" {
            tracing::debug!(src = location, "PDF image not inlined: URLs are not fetched");
        }
        return None;
    }
    let read = ExecutionContext::with_current(|ctx| {
        ctx.factory()
            .resource()
            .get(location)
            .and_then(|resource| resource.read_bytes())
    });
    let bytes = match read {
        Some(Ok(bytes)) => bytes,
        Some(Err(err)) => {
            tracing::warn!(src = location, "PDF image not inlined: {}", err.message());
            return None;
        }
        None => {
            tracing::warn!(src = location, "PDF image not inlined: no execution context is entered");
            return None;
        }
    };
    let Some(mime) = image_type(&bytes) else {
        tracing::warn!(
            src = location,
            "PDF image not inlined: it is not a png, jpeg, gif, webp, bmp or svg image"
        );
        return None;
    };
    Some(format!("data:{mime};base64,{}", STANDARD.encode(&bytes)))
}

/// The media type of an image Chromium shows, from its leading bytes: png, jpeg, gif, webp or bmp, else svg text.
/// No image decoder is needed for this, so PDF does not depend on the `image` feature.
pub(crate) fn image_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else if bytes.starts_with(b"BM") {
        Some("image/bmp")
    } else {
        String::from_utf8_lossy(&bytes[..bytes.len().min(1024)])
            .contains("<svg")
            .then_some("image/svg+xml")
    }
}

/// The document with each print `@font-face` of `/libs/fonts-extra/*.woff2` either inlined or removed.
/// A face whose `unicode-range` misses the document and the page margin `content` is removed, so Chromium
/// is not asked for a file the page cannot fetch. A face that is used and cannot be read is left as written.
fn inline_print_fonts(html: &str) -> Cow<'_, str> {
    if !html.contains("@font-face") || !html.contains("/libs/fonts-extra/") {
        return Cow::Borrowed(html);
    }
    let chars = document_chars(html);
    let mut out = String::new();
    let mut copied = 0;
    let mut changed = false;
    for (start, end) in font_face_spans(html) {
        match printed_face(&html[start..end], &chars) {
            PrintedFace::Keep => {}
            PrintedFace::Drop => {
                out.push_str(&html[copied..start]);
                copied = skip_following_newline(html, end);
                changed = true;
            }
            PrintedFace::Replace(text) => {
                out.push_str(&html[copied..start]);
                out.push_str(&text);
                copied = end;
                changed = true;
            }
        }
    }
    if !changed {
        return Cow::Borrowed(html);
    }
    out.push_str(&html[copied..]);
    Cow::Owned(out)
}

enum PrintedFace {
    Keep,
    Drop,
    Replace(String),
}

fn printed_face(block: &str, chars: &HashSet<char>) -> PrintedFace {
    let urls = fonts_extra_urls(block);
    if urls.is_empty() {
        return PrintedFace::Keep;
    }
    if let Some(ranges) = unicode_ranges(block) {
        if !ranges.is_empty() && !ranges_cover(&ranges, chars) {
            return PrintedFace::Drop;
        }
    }
    let mut text = block.to_string();
    let mut replaced = false;
    for url in urls.into_iter().rev() {
        let Some(data) = font_data_url(&url.path) else {
            continue;
        };
        text.replace_range(url.span, &format!("url(\"{data}\")"));
        replaced = true;
    }
    if replaced {
        PrintedFace::Replace(text)
    } else {
        PrintedFace::Keep
    }
}

struct FontUrl {
    span: std::ops::Range<usize>,
    path: String,
}

fn fonts_extra_urls(block: &str) -> Vec<FontUrl> {
    let lower = block.to_ascii_lowercase();
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(rel) = lower[from..].find("url(") {
        let start = from + rel;
        let Some(close) = block[start..].find(')') else {
            break;
        };
        let end = start + close + 1;
        let inner = block[start + 4..start + close].trim().trim_matches(['"', '\'']);
        if is_fonts_extra_woff2(inner) {
            found.push(FontUrl {
                span: start..end,
                path: inner.to_string(),
            });
        }
        from = end;
    }
    found
}

/// `/libs/fonts-extra/<pack>/<file>.woff2`, with one pack directory and a file name of letters, digits, `.`, `_` and `-`.
fn is_fonts_extra_woff2(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/libs/fonts-extra/") else {
        return false;
    };
    let Some((pack, file)) = rest.split_once('/') else {
        return false;
    };
    if file.contains('/') || pack.is_empty() || !file.ends_with(".woff2") || file.len() == ".woff2".len() {
        return false;
    }
    pack.chars()
        .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
        && file
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
}

fn font_data_url(path: &str) -> Option<String> {
    let location = format!("component://webroot/screen/webroot{path}");
    let read = ExecutionContext::with_current(|ctx| {
        ctx.factory()
            .resource()
            .get(&location)
            .and_then(|resource| resource.read_bytes())
    });
    let bytes = match read {
        Some(Ok(bytes)) => bytes,
        Some(Err(err)) => {
            tracing::warn!(src = path, "PDF font not inlined: {}", err.message());
            return None;
        }
        None => {
            tracing::warn!(src = path, "PDF font not inlined: no execution context is entered");
            return None;
        }
    };
    Some(format!("data:font/woff2;base64,{}", STANDARD.encode(&bytes)))
}

fn font_face_spans(html: &str) -> Vec<(usize, usize)> {
    let lower = html.to_ascii_lowercase();
    let mut spans = Vec::new();
    let mut from = 0;
    while let Some(rel) = lower[from..].find("@font-face") {
        let start = from + rel;
        let Some(brace) = html[start..].find('{') else {
            break;
        };
        let open = start + brace;
        let Some(end) = matching_brace(html, open) else {
            break;
        };
        spans.push((start, end));
        from = end;
    }
    spans
}

fn matching_brace(html: &str, open: usize) -> Option<usize> {
    let mut depth = 0_i32;
    for (offset, ch) in html[open..].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + offset + ch.len_utf8());
                }
            }
            _ => {}
        }
    }
    None
}

fn skip_following_newline(html: &str, index: usize) -> usize {
    if html.as_bytes().get(index) == Some(&b'\r') && html.as_bytes().get(index + 1) == Some(&b'\n') {
        index + 2
    } else if html.as_bytes().get(index) == Some(&b'\n') {
        index + 1
    } else {
        index
    }
}

/// Characters the print can draw: the text outside `style` and `script`, and the quoted strings of CSS `content`.
fn document_chars(html: &str) -> HashSet<char> {
    let mut chars = HashSet::new();
    collect_content_chars(html, &mut chars);
    let visible = strip_style_and_script(html);
    let mut text = String::new();
    let mut in_tag = false;
    for ch in visible.chars() {
        if ch == '<' {
            in_tag = true;
            continue;
        }
        if in_tag {
            if ch == '>' {
                in_tag = false;
            }
            continue;
        }
        text.push(ch);
    }
    chars.extend(decode_text_entities(&text).chars());
    chars
}

fn collect_content_chars(html: &str, chars: &mut HashSet<char>) {
    let lower = html.to_ascii_lowercase();
    let mut from = 0;
    while let Some(rel) = lower[from..].find("content:") {
        let start = from + rel + "content:".len();
        let rest = &html[start..];
        let mut end = rest.len();
        for (offset, ch) in rest.char_indices() {
            if ch == ';' || ch == '{' || ch == '}' {
                end = offset;
                break;
            }
        }
        let mut iter = rest[..end].chars();
        while let Some(ch) = iter.next() {
            if ch != '"' && ch != '\'' {
                continue;
            }
            let mut literal = String::new();
            while let Some(inner) = iter.next() {
                if inner == '\\' {
                    if let Some(escaped) = iter.next() {
                        literal.push(escaped);
                    }
                } else if inner == ch {
                    break;
                } else {
                    literal.push(inner);
                }
            }
            chars.extend(literal.chars());
        }
        from = start + end;
    }
}

fn strip_style_and_script(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let mut out = String::with_capacity(html.len());
    let mut index = 0;
    while index < html.len() {
        if let Some(tag) = style_or_script_open(&lower, index) {
            let Some(gt) = lower[index..].find('>') else {
                break;
            };
            let close = if tag == "style" { "</style" } else { "</script" };
            let search_from = index + gt;
            if let Some(rel) = lower[search_from..].find(close) {
                let after = search_from + rel;
                if let Some(end_gt) = lower[after..].find('>') {
                    index = after + end_gt + 1;
                    continue;
                }
            }
        }
        let ch = html[index..].chars().next().unwrap_or('\u{FFFD}');
        out.push(ch);
        index += ch.len_utf8();
    }
    out
}

fn style_or_script_open(lower: &str, index: usize) -> Option<&'static str> {
    let rest = lower.as_bytes().get(index..)?;
    let tag = if rest.starts_with(b"<style") {
        "style"
    } else if rest.starts_with(b"<script") {
        "script"
    } else {
        return None;
    };
    let next = *rest.get(1 + tag.len())?;
    (next.is_ascii_whitespace() || next == b'>' || next == b'/').then_some(tag)
}

fn decode_text_entities(text: &str) -> Cow<'_, str> {
    if !text.contains('&') {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(end) = after.find(';') {
            if let Some(ch) = entity_char(&after[..end]) {
                out.push(ch);
                rest = &after[end + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    Cow::Owned(out)
}

fn entity_char(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" | "#39" => '\'',
        _ => return numeric_entity(name),
    })
}

fn numeric_entity(name: &str) -> Option<char> {
    let code = if let Some(hex) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
        u32::from_str_radix(hex, 16).ok()?
    } else {
        name.strip_prefix('#')?.parse().ok()?
    };
    char::from_u32(code)
}

/// The `unicode-range` of a face, or `None` when the face names none.
fn unicode_ranges(block: &str) -> Option<Vec<(u32, u32)>> {
    let lower = block.to_ascii_lowercase();
    let index = lower.find("unicode-range:")?;
    let after = &block[index + "unicode-range:".len()..];
    let end = after.find([';', '}']).unwrap_or(after.len());
    Some(parse_unicode_ranges(&after[..end]))
}

fn parse_unicode_ranges(spec: &str) -> Vec<(u32, u32)> {
    let chars: Vec<char> = spec.chars().collect();
    let mut ranges = Vec::new();
    let mut index = 0;
    while index + 1 < chars.len() {
        if !matches!(chars[index], 'U' | 'u') || chars[index + 1] != '+' {
            index += 1;
            continue;
        }
        index += 2;
        let start = index;
        while index < chars.len() && index - start < 6 && (chars[index].is_ascii_hexdigit() || chars[index] == '?') {
            index += 1;
        }
        if index == start {
            continue;
        }
        let token: String = chars[start..index].iter().collect();
        if token.contains('?') {
            if let (Ok(low), Ok(high)) = (
                u32::from_str_radix(&token.replace('?', "0"), 16),
                u32::from_str_radix(&token.replace('?', "F"), 16),
            ) {
                push_range(&mut ranges, low, high);
            }
        } else if chars.get(index) == Some(&'-') {
            index += 1;
            let end_at = index;
            while index < chars.len() && index - end_at < 6 && chars[index].is_ascii_hexdigit() {
                index += 1;
            }
            let end_token: String = chars[end_at..index].iter().collect();
            if let (Ok(low), Ok(high)) = (u32::from_str_radix(&token, 16), u32::from_str_radix(&end_token, 16)) {
                push_range(&mut ranges, low, high);
            }
        } else if let Ok(code) = u32::from_str_radix(&token, 16) {
            push_range(&mut ranges, code, code);
        }
    }
    ranges
}

fn push_range(ranges: &mut Vec<(u32, u32)>, low: u32, high: u32) {
    let low = low.min(0x10_FFFF);
    let high = high.min(0x10_FFFF);
    ranges.push((low.min(high), low.max(high)));
}

fn ranges_cover(ranges: &[(u32, u32)], chars: &HashSet<char>) -> bool {
    chars.iter().any(|ch| {
        let code = u32::from(*ch);
        ranges.iter().any(|(low, high)| code >= *low && code <= *high)
    })
}

/// Tests that install an engine hold this, since the slot is process-wide.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn pdf_test_lock() -> moqui_lib::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    moqui_lib::sync::lock(&LOCK)
}
