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

//! `PdfRenderer`'s engine: one long-lived headless Chromium, driven over the DevTools Protocol
//! (`plans/archive/Architecture-Proposal.md`, Tool components and print).
//!
//! The binary is the conf's `screen-facade` `pdf` `chromium-path` (`screen-facade/pdf@chromium-path`), else the one `./moq
//! chromium-download` put in `runtime/chromium`, else an installed Chromium, Google Chrome or Microsoft Edge (on the
//! `PATH` or where this OS installs it); early in startup [`find_chromium`] (in [`crate::chromium`], which the browser
//! tests share) logs every one it finds and the one it uses. It is not vendored. When none is found the server still starts and PDF reports that it is not available. The browser starts on the first render and is kept; when it exits, the next
//! render starts it again.
//!
//! Each document gets its own page: the `html-print` text becomes the content of `about:blank`, every request the page
//! makes is failed (the document reaches no network, no server, and no session), `Page.printToPDF` runs with the
//! document's `@page` size, and the page closes. `pdf` `page-limit` pages print at once and `timeout` seconds bound
//! each one. The caller's thread blocks on the edge runtime until the bytes come back.
//!
//! A preview ([`moqui_core::screen::PdfEngine::preview`]) uses a page the same way, under the same limits: the page's
//! content is a `<canvas>`, and one `Runtime.evaluate` imports the vendored pdf.js modules from `data:` URLs (which the
//! request blocker never sees), runs its worker on the page's main thread, opens the PDF from bytes, draws page 1 to
//! the canvas, and reads the text of the first pages. No request leaves the page: there are no font, cmap or wasm
//! URLs, so the standard fonts come from the system and a JPEG 2000 image is left out. `pdf` `preview-max-size` bytes
//! is the largest PDF previewed.
//!
//! The protocol client is [`crate::chromium::cdp`] and the process [`crate::chromium::process`], on `tokio-tungstenite`. `chromiumoxide` was the planned crate, but it parses
//! messages through an untagged enum, which fails on every event with a float once the workspace's `serde_json` has
//! `arbitrary_precision`, so its pages never finish loading.

use std::path::{Path, PathBuf};
#[cfg(not(target_os = "linux"))]
use std::process::Command;
#[cfg(all(unix, not(target_os = "linux")))]
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use moqui_lib::error::Error;
use serde_json::{json, Value};
use tokio::sync::{Mutex, Semaphore};

use crate::chromium::cdp::Connection;
use crate::chromium::process::{self, ChromiumProcess};
use crate::chromium::{find_chromium, launch_args};

/// Default concurrent pages.
const PAGE_LIMIT: u64 = 4;
/// Default seconds a render may take.
const TIMEOUT_SECONDS: u64 = 60;
/// Default largest PDF previewed, in bytes.
const PREVIEW_MAX_SIZE: u64 = 25 * 1024 * 1024;
/// Before [`launch_args`]: a proxy that is not there for every request but loopback, and WebRTC kept to it.
///
/// `Fetch` interception fails every HTTP request a page makes, but not a WebSocket or WebRTC connection. Those go to a
/// proxy that is not there, loopback included, and WebRTC may not use UDP outside the proxy, so they fail too.
const ISOLATION_ARGS: [&str; 3] = [
    "--proxy-server=127.0.0.1:9",
    "--proxy-bypass-list=<-loopback>",
    "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
];
/// What the page waits for before it prints: the load event, then the fonts.
const LOADED: &str = "new Promise((resolve) => { const done = () => document.fonts.ready.then(() => resolve(true)); \
    if (document.readyState === 'complete') done(); else window.addEventListener('load', done, { once: true }); })";

/// Find the binary and install the engine into core, or install the reason PDF is not available. The settings are the
/// conf's `screen-facade` `pdf` element. The returned guard removes the engine and stops the browser when it drops.
#[must_use = "dropping the guard stops the PDF browser"]
pub fn install(factory: &moqui_core::context::ExecutionContextFactory) -> PdfGuard {
    let runtime_dir = factory.runtime_dir();
    let mut configured = factory.conf_setting("screen-facade/pdf", "chromium-path");
    if configured.is_empty() {
        configured = crate::chromium::configured_chromium();
    }
    match find_chromium(runtime_dir, &configured) {
        Ok(binary) => {
            moqui_core::startup::integration(
                factory,
                "PDF",
                moqui_core::startup::State::on(format!("Chromium {}", binary.display())),
            );
            let temp_dir = runtime_dir.join("tmp");
            remove_orphan_profiles(&temp_dir);
            let pages = factory
                .conf_number("screen-facade/pdf", "page-limit", PAGE_LIMIT)
                .max(1);
            let timeout = factory
                .conf_number("screen-facade/pdf", "timeout", TIMEOUT_SECONDS)
                .max(1);
            let preview_max = factory.conf_number("screen-facade/pdf", "preview-max-size", PREVIEW_MAX_SIZE);
            let engine =
                Arc::new(ChromiumPdf::with_limits(binary, temp_dir, pages, timeout).with_preview_max_size(preview_max));
            moqui_core::screen::install_pdf_engine(engine.clone());
            PdfGuard { engine: Some(engine) }
        }
        Err(reason) => {
            moqui_core::startup::integration(factory, "PDF", moqui_core::startup::State::off("no Chromium found"));
            moqui_core::screen::install_pdf_unavailable(reason);
            PdfGuard { engine: None }
        }
    }
}

/// Remove the `chromium-<pid>-<n>` profiles under `temp_dir` whose process is gone, such as those a server that
/// crashed left behind. A profile is removed when its browser stops, so one of a live process is in use.
fn remove_orphan_profiles(temp_dir: &Path) {
    let Ok(entries) = std::fs::read_dir(temp_dir) else {
        return;
    };
    let own = std::process::id();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name
            .to_str()
            .and_then(|name| name.strip_prefix("chromium-"))
            .and_then(|rest| rest.split_once('-'))
            .and_then(|(pid, _)| pid.parse::<u32>().ok())
        else {
            continue;
        };
        if pid == own || process_live(pid) {
            continue;
        }
        let dir = entry.path();
        if let Err(err) = std::fs::remove_dir_all(&dir) {
            tracing::warn!("could not remove the old PDF browser profile {}: {err}", dir.display());
        }
    }
}

/// True while process `pid` exists.
fn process_live(pid: u32) -> bool {
    #[cfg(target_os = "linux")]
    {
        Path::new("/proc").join(pid.to_string()).exists()
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }
    #[cfg(windows)]
    {
        windows_process_live(pid)
    }
}

/// Whether a `tasklist /FI "PID eq <pid>"` probe says `pid` is live.
///
/// `ran` is false when `tasklist` did not start; `success` is a zero exit. A probe that did not
/// run, or that exited without success, counts as live, so an orphan sweep does not remove a
/// profile it could not tell was free. A successful listing is live when it names `pid` and is
/// not the English "no tasks" line. A successful listing that does not name `pid` (a localized
/// absence line included) is not live. The same rule as the embedded cluster's probe; this copy
/// stays here because that one is exported only with `embedded-postgres`.
#[cfg(windows)]
fn tasklist_probe_live(ran: bool, success: bool, stdout: &str, pid: u32) -> bool {
    if !ran || !success {
        return true;
    }
    stdout.contains(&pid.to_string()) && !stdout.to_ascii_lowercase().contains("no tasks")
}

/// `tasklist` is the process probe that does not add a Windows crate.
#[cfg(windows)]
fn windows_process_live(pid: u32) -> bool {
    match Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
        .output()
    {
        Ok(output) => {
            let text = String::from_utf8_lossy(&output.stdout);
            tasklist_probe_live(true, output.status.success(), &text, pid)
        }
        Err(_) => tasklist_probe_live(false, false, "", pid),
    }
}

/// Removes the engine from core, if it is still the installed one, and stops its browser.
pub struct PdfGuard {
    engine: Option<Arc<ChromiumPdf>>,
}

impl Drop for PdfGuard {
    fn drop(&mut self) {
        let engine = self.engine.take();
        let installed = engine
            .clone()
            .map(|engine| engine as Arc<dyn moqui_core::screen::PdfEngine>);
        moqui_core::screen::remove_pdf_engine(installed.as_ref());
        if let Some(engine) = engine {
            engine.shutdown();
        }
    }
}

/// The engine.
pub struct ChromiumPdf {
    inner: Arc<Inner>,
}

struct Inner {
    binary: PathBuf,
    temp_dir: PathBuf,
    pages: Semaphore,
    timeout: Duration,
    preview_max: usize,
    live: Mutex<Option<Live>>,
    /// The last start of the browser failed.
    failed: AtomicBool,
}

/// A started browser.
struct Live {
    connection: Connection,
    process: ChromiumProcess,
}

impl ChromiumPdf {
    /// An engine for `binary` whose profiles go under `temp_dir`, with the default limits. Nothing starts until the
    /// first render.
    #[must_use]
    pub fn new(binary: PathBuf, temp_dir: PathBuf) -> Self {
        Self::with_limits(binary, temp_dir, PAGE_LIMIT, TIMEOUT_SECONDS)
    }

    /// [`Self::new`] with `pages` printing at once and `timeout` seconds for one document.
    #[must_use]
    pub fn with_limits(binary: PathBuf, temp_dir: PathBuf, pages: u64, timeout: u64) -> Self {
        Self {
            inner: Arc::new(Inner {
                binary,
                temp_dir,
                pages: Semaphore::new(usize::try_from(pages).unwrap_or(4)),
                timeout: Duration::from_secs(timeout),
                preview_max: usize::try_from(PREVIEW_MAX_SIZE).unwrap_or(usize::MAX),
                live: Mutex::new(None),
                failed: AtomicBool::new(false),
            }),
        }
    }

    /// This engine with `bytes` as the largest PDF it previews. Call it before the engine is shared.
    #[must_use]
    pub fn with_preview_max_size(mut self, bytes: u64) -> Self {
        if let Some(inner) = Arc::get_mut(&mut self.inner) {
            inner.preview_max = usize::try_from(bytes).unwrap_or(usize::MAX);
        }
        self
    }

    /// The binary this engine starts.
    #[must_use]
    pub fn binary(&self) -> &Path {
        &self.inner.binary
    }

    /// Stop the browser, if one is running. A later render starts it again.
    pub fn shutdown(&self) {
        let inner = Arc::clone(&self.inner);
        let _ = crate::edge::block_on(async move {
            inner.live.lock().await.take();
        });
    }
}

impl moqui_core::screen::PdfEngine for ChromiumPdf {
    fn able(&self) -> bool {
        !self.inner.failed.load(Ordering::Relaxed)
    }

    fn render_png(&self, html_document: &str) -> Result<Vec<u8>, moqui_core::context::Error> {
        let inner = Arc::clone(&self.inner);
        let html = html_document.to_string();
        crate::edge::block_on(async move { inner.render_output(html, true).await })
            .and_then(|rendered| rendered)
            .map_err(|err| moqui_core::context::Error::new(err.to_string()))
    }
    fn render(&self, html_print_document: &str) -> Result<Vec<u8>, moqui_core::context::Error> {
        let inner = Arc::clone(&self.inner);
        let html = html_print_document.to_string();
        crate::edge::block_on(async move { inner.render(html).await })
            .and_then(|rendered| rendered)
            .map_err(|err| moqui_core::context::Error::new(err.to_string()))
    }

    fn preview(
        &self,
        request: &moqui_core::screen::PdfPreviewRequest<'_>,
    ) -> Result<moqui_core::screen::PdfPreview, moqui_core::context::Error> {
        if request.pdf.len() > self.inner.preview_max {
            return Err(moqui_core::context::Error::new(format!(
                "the PDF is {} bytes, larger than the {} bytes previewed (pdf preview-max-size)",
                request.pdf.len(),
                self.inner.preview_max
            )));
        }
        let inner = Arc::clone(&self.inner);
        let expression = preview_expression(request);
        let stop = request.stop.cloned();
        crate::edge::block_on(async move { inner.preview(expression, stop).await })
            .and_then(|previewed| previewed)
            .map_err(|err| moqui_core::context::Error::new(err.to_string()))
    }
}

/// The expression a preview page evaluates: [`PREVIEW_SCRIPT`] called with the vendored pdf.js, the PDF and the
/// request's limits. It resolves to `{png, width, height, pages, text, list, title, author, language}`, each `png` base64.
#[must_use]
pub fn preview_expression(request: &moqui_core::screen::PdfPreviewRequest<'_>) -> String {
    let engine = base64::engine::general_purpose::STANDARD;
    let module = |source: &str| format!("data:text/javascript;base64,{}", engine.encode(source));
    let quoted = |text: String| serde_json::to_string(&text).unwrap_or_else(|_| "\"\"".to_string());
    format!(
        "({PREVIEW_SCRIPT})({main}, {worker}, {pdf}, {image}, {max_size}, {text_pages}, {max_chars}, {range}, {decoders})",
        main = quoted(module(&request.library.main)),
        worker = quoted(module(&request.library.worker)),
        pdf = quoted(engine.encode(request.pdf)),
        image = request.image,
        max_size = request.max_size.clamp(16, 4096),
        text_pages = request.text_pages,
        max_chars = request.max_chars,
        range = request.range.map_or(Value::Null, |range| {
            json!({"from": range.from.max(1), "to": range.to, "images": range.images, "all": range.draw_all})
        }),
        decoders = json!({"openjpeg.wasm": engine.encode(&request.library.openjpeg),
            "jbig2.wasm": engine.encode(&request.library.jbig2)}),
    )
}

/// The preview, as a function of the module URLs, the PDF in base64, and the limits. pdf.js finds its worker in
/// `globalThis.pdfjsWorker` and runs it on this thread (its "fake worker"), so no Worker script is fetched; it asks the
/// `BinaryDataFactory` for its decoders, which are given here too. A picture it cannot draw is only a warning to it, which
/// on this thread is this page's console, so a page drawn with one says so (`undrawn`).
const PREVIEW_SCRIPT: &str = r##"async (mainUrl, workerUrl, pdfBase64, image, maxSize, textPages, maxChars, range, decoders) => {
    const pdfjs = await import(mainUrl);
    globalThis.pdfjsWorker = await import(workerUrl);
    const bytes = (base64) => typeof Uint8Array.fromBase64 === "function" ? Uint8Array.fromBase64(base64)
        : Uint8Array.from(atob(base64), (c) => c.charCodeAt(0));
    class Decoders {
        async fetch({ filename }) {
            if (!decoders[filename]) throw new Error("no " + filename);
            return bytes(decoders[filename]);
        }
    }
    let undrawn = false;
    const warn = console.warn;
    console.warn = (...args) => {
        if (/Unable to decode|Dependent image|ignoring XObject/.test(String(args[0]))) undrawn = true;
        warn.apply(console, args);
    };
    const task = pdfjs.getDocument({ data: bytes(pdfBase64), enableXfa: false, isEvalSupported: false, useWasm: true,
        useWorkerFetch: false, wasmUrl: "decoders/", BinaryDataFactory: Decoders,
        useSystemFonts: true, stopAtErrors: false });
    const doc = await task.promise;
    try {
        const said = await doc.getMetadata().then(({ info }) => info || {}, () => ({}));
        const about = (name) => typeof said[name] === "string" ? said[name].slice(0, 1000) : "";
        const out = { png: "", width: 0, height: 0, pages: doc.numPages, text: "", list: [],
            title: about("Title"), author: about("Author"), language: about("Language") };
        const draw = async (page) => {
            const base = page.getViewport({ scale: 1 });
            const viewport = page.getViewport({ scale: Math.min(maxSize / base.width, maxSize / base.height) });
            const canvas = document.querySelector("canvas") || document.body.appendChild(document.createElement("canvas"));
            canvas.width = Math.max(1, Math.floor(viewport.width));
            canvas.height = Math.max(1, Math.floor(viewport.height));
            const canvasContext = canvas.getContext("2d");
            await page.render({ canvas, canvasContext, viewport, background: "#ffffff" }).promise;
            return { png: canvas.toDataURL("image/png").replace(/^data:image\/png;base64,/, ""), width: canvas.width, height: canvas.height };
        };
        const textOf = async (page) => {
            let text = "";
            for (const item of (await page.getTextContent()).items) {
                if (typeof item.str === "string") text += item.str + (item.hasEOL ? "\n" : "");
            }
            return text;
        };
        if (range) {
            let chars = 0, drawn = 0;
            for (let n = range.from; n <= Math.min(doc.numPages, range.to) && chars < maxChars; n++) {
                const page = await doc.getPage(n);
                const text = (await textOf(page)).slice(0, maxChars - chars);
                chars += text.length;
                // a page number or a stamp on a scan is no text layer
                const scan = text.replace(/\s/g, "").length < 20;
                undrawn = false;
                const picture = (range.all || scan) && drawn < range.images ? await draw(page) : null;
                if (picture) drawn++;
                out.list.push({ number: n, text, scan, png: picture ? picture.png : "", undrawn });
                page.cleanup();
            }
            return out;
        }
        if (image && doc.numPages > 0) Object.assign(out, await draw(await doc.getPage(1)));
        let text = "";
        for (let n = 1; n <= Math.min(doc.numPages, textPages) && text.length < maxChars; n++)
            text += (await textOf(await doc.getPage(n))) + "\n";
        out.text = text.length > maxChars ? text.slice(0, maxChars) : text;
        return out;
    } finally {
        await task.destroy();
    }
}"##;

/// How long a read that may be stopped waits for a free page.
const PAGE_WAIT: Duration = Duration::from_secs(30);
/// What a read that was stopped ends with.
const STOPPED: &str = "the read of the PDF was stopped";

/// Ready once `stop` says so; never without one.
async fn stopped(stop: Option<moqui_core::screen::PdfStop>) {
    let Some(stop) = stop else {
        return std::future::pending().await;
    };
    while !stop() {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

impl Inner {
    async fn render(&self, html: String) -> Result<Vec<u8>, Error> {
        self.render_output(html, false).await
    }

    async fn render_output(&self, html: String, png: bool) -> Result<Vec<u8>, Error> {
        let _permit = self
            .pages
            .acquire()
            .await
            .map_err(|_| Error::new("the PDF engine is shutting down"))?;
        let connection = self.connection().await?;
        let page = Page::open(&connection, self.timeout).await?;
        let printed = match tokio::time::timeout(self.timeout, print_page(&page, &html, png)).await {
            Ok(printed) => printed,
            Err(_) => Err(Error::new(format!(
                "PDF render did not finish in {} seconds",
                self.timeout.as_secs()
            ))),
        };
        page.close().await;
        printed
    }

    /// Preview in a page of its own. With `stop` it waits at most [`PAGE_WAIT`] for one, and ends when that says so.
    async fn preview(
        &self,
        expression: String,
        stop: Option<moqui_core::screen::PdfStop>,
    ) -> Result<moqui_core::screen::PdfPreview, Error> {
        let free = async {
            let permit = self.pages.acquire().await;
            permit.map_err(|_| Error::new("the PDF engine is shutting down"))
        };
        let _permit = if stop.is_some() {
            tokio::select! {
                permit = free => permit?,
                () = tokio::time::sleep(PAGE_WAIT) => return Err(Error::new(format!(
                    "the PDF engine is busy: no page came free in {} seconds",
                    PAGE_WAIT.as_secs()
                ))),
                () = stopped(stop.clone()) => return Err(Error::new(STOPPED)),
            }
        } else {
            free.await?
        };
        let connection = self.connection().await?;
        let page = Page::open(&connection, self.timeout).await?;
        // whichever ends it, the page is closed
        let previewed = tokio::select! {
            previewed = preview_page(&page, &expression) => previewed,
            () = tokio::time::sleep(self.timeout) => Err(Error::new(format!(
                "PDF preview did not finish in {} seconds",
                self.timeout.as_secs()
            ))),
            () = stopped(stop) => Err(Error::new(STOPPED)),
        };
        page.close().await;
        previewed
    }

    /// The browser connection, starting the browser (or starting it again after it exited) as needed.
    async fn connection(&self) -> Result<Connection, Error> {
        let mut live = self.live.lock().await;
        if let Some(current) = live.as_mut() {
            if !current.connection.is_closed() && current.process.running() {
                return Ok(current.connection.clone());
            }
            tracing::warn!("the PDF browser exited; starting it again");
            live.take();
        }
        self.failed.store(true, Ordering::Relaxed);
        let binary = self.binary.clone();
        let temp_dir = self.temp_dir.clone();
        let (process, endpoint) = tokio::task::spawn_blocking(move || spawn_pdf_browser(&binary, &temp_dir))
            .await
            .map_err(|err| Error::new(format!("the PDF browser start panicked: {err}")))??;
        let connection = process::connect(endpoint, &self.binary, "pdf").await?;
        tracing::info!(binary = %self.binary.display(), "started the PDF browser");
        self.failed.store(false, Ordering::Relaxed);
        *live = Some(Live {
            connection: connection.clone(),
            process,
        });
        Ok(connection)
    }
}

/// One page, attached with a flat session. Its requests are failed by a task until the page closes.
struct Page {
    connection: Connection,
    target: String,
    session: String,
    timeout: Duration,
    blocker: tokio::task::JoinHandle<()>,
}

impl Page {
    async fn open(connection: &Connection, timeout: Duration) -> Result<Self, Error> {
        let created = connection
            .call(None, "Target.createTarget", json!({ "url": "about:blank" }), timeout)
            .await?;
        let target = text_of(&created, "targetId")?;
        let attached = connection
            .call(
                None,
                "Target.attachToTarget",
                json!({ "targetId": target, "flatten": true }),
                timeout,
            )
            .await;
        let session = match attached.and_then(|attached| text_of(&attached, "sessionId")) {
            Ok(session) => session,
            Err(err) => {
                let _ = connection
                    .call(None, "Target.closeTarget", json!({ "targetId": target }), timeout)
                    .await;
                return Err(err);
            }
        };
        let mut events = connection.events(&session);
        let blocker_connection = connection.clone();
        let blocker_session = session.clone();
        let blocker = tokio::spawn(async move {
            while let Some(event) = events.recv().await {
                if event.get("method").and_then(Value::as_str) != Some("Fetch.requestPaused") {
                    continue;
                }
                let params = event.get("params").cloned().unwrap_or(Value::Null);
                let url = params.pointer("/request/url").and_then(Value::as_str).unwrap_or("");
                tracing::debug!(%url, "PDF page request blocked");
                let fail = json!({ "requestId": params.get("requestId"), "errorReason": "BlockedByClient" });
                let _ = blocker_connection
                    .call(Some(&blocker_session), "Fetch.failRequest", fail, timeout)
                    .await;
            }
        });
        Ok(Self {
            connection: connection.clone(),
            target,
            session,
            timeout,
            blocker,
        })
    }

    async fn call(&self, method: &str, params: Value) -> Result<Value, Error> {
        self.connection
            .call(Some(&self.session), method, params, self.timeout)
            .await
    }

    async fn close(self) {
        self.blocker.abort();
        self.connection.forget(&self.session);
        let _ = self
            .connection
            .call(
                None,
                "Target.closeTarget",
                json!({ "targetId": self.target }),
                self.timeout,
            )
            .await;
    }
}

/// One page of a browser over the DevTools Protocol, which [`print_page`] and [`preview_page`] drive: a method and its
/// parameters, answered with the result. Once `Fetch.enable` is called the page fails each request it pauses, so a
/// document reaches no network.
pub trait DevtoolsPage: Send + Sync {
    fn call<'a>(
        &'a self,
        method: &'a str,
        params: Value,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value, Error>> + Send + 'a>>;
}

impl DevtoolsPage for Page {
    fn call<'a>(
        &'a self,
        method: &'a str,
        params: Value,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value, Error>> + Send + 'a>> {
        Box::pin(Page::call(self, method, params))
    }
}

/// Print `html` (an `html-print` document) to PDF, or capture it as a PNG, on `page`: its content set, its requests
/// failed (`Fetch.enable` with no patterns: the page fails each paused request), its fonts and a dashboard's charts
/// waited for, then `Page.printToPDF` with the document's `@page` size. The headless Chromium's pages and, in the
/// desktop app, a CEF page run it.
///
/// # Errors
///
/// Returns the browser's error, or one when the document does not load or the answer is not base64.
pub async fn print_page(page: &dyn DevtoolsPage, html: &str, png: bool) -> Result<Vec<u8>, Error> {
    // With no patterns every request pauses; data: URLs never do.
    page.call("Fetch.enable", json!({})).await?;
    let tree = page.call("Page.getFrameTree", json!({})).await?;
    let frame = tree
        .pointer("/frameTree/frame/id")
        .and_then(Value::as_str)
        .ok_or_else(|| Error::new("the PDF page has no frame"))?
        .to_string();
    page.call("Page.setDocumentContent", json!({ "frameId": frame, "html": html }))
        .await
        .map_err(|err| Error::new(format!("could not load the html-print document: {err}")))?;
    let loaded = page
        .call(
            "Runtime.evaluate",
            json!({ "expression": LOADED, "awaitPromise": true, "returnByValue": true }),
        )
        .await?;
    if let Some(thrown) = loaded.get("exceptionDetails") {
        return Err(Error::new(format!(
            "the html-print document did not finish loading: {thrown}"
        )));
    }
    if html.contains("name=\"moqui-report\"") {
        let ready = page.call("Runtime.evaluate", json!({"expression": "new Promise((resolve,reject)=>{const until=Date.now()+25000;const check=()=>{if(window.moquiReportError)reject(new Error(window.moquiReportError));else if(window.moquiReportRendered===true)resolve(true);else if(Date.now()>until)reject(new Error('report render timed out'));else setTimeout(check,20);};check();})", "awaitPromise":true,"returnByValue":true})).await?;
        if ready.get("exceptionDetails").is_some() {
            return Err(Error::new("dashboard charts did not finish rendering"));
        }
    }
    if png {
        let metrics = page.call("Page.getLayoutMetrics", json!({})).await?;
        let size = metrics.get("cssContentSize").or_else(|| metrics.get("contentSize"));
        let width = size
            .and_then(|s| s.get("width"))
            .and_then(Value::as_f64)
            .unwrap_or(1200.0)
            .clamp(1.0, 8192.0);
        let height = size
            .and_then(|s| s.get("height"))
            .and_then(Value::as_f64)
            .unwrap_or(800.0)
            .clamp(1.0, 16384.0);
        let captured = page.call("Page.captureScreenshot", json!({"format":"png","captureBeyondViewport":true,"clip":{"x":0,"y":0,"width":width,"height":height,"scale":1}})).await?;
        let data = captured
            .get("data")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::new("Chromium returned no PNG data"))?;
        return base64::engine::general_purpose::STANDARD
            .decode(data)
            .map_err(|error| Error::new(format!("Chromium returned invalid PNG data: {error}")));
    }
    let printed = page
        .call(
            "Page.printToPDF",
            json!({ "preferCSSPageSize": true, "printBackground": true, "transferMode": "ReturnAsBase64" }),
        )
        .await
        .map_err(|err| Error::new(format!("Chromium could not print the document: {err}")))?;
    let data = printed
        .get("data")
        .and_then(Value::as_str)
        .ok_or_else(|| Error::new("Chromium returned no PDF data"))?;
    base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|err| Error::new(format!("Chromium returned PDF data that is not base64: {err}")))
}

/// Run [`PREVIEW_SCRIPT`] (inside `expression`, [`preview_expression`]) on `page`, its content a canvas.
///
/// # Errors
///
/// Returns the browser's error, or pdf.js's when it cannot preview the PDF.
pub async fn preview_page(page: &dyn DevtoolsPage, expression: &str) -> Result<moqui_core::screen::PdfPreview, Error> {
    page.call("Fetch.enable", json!({})).await?;
    let tree = page.call("Page.getFrameTree", json!({})).await?;
    let frame = tree
        .pointer("/frameTree/frame/id")
        .and_then(Value::as_str)
        .ok_or_else(|| Error::new("the PDF page has no frame"))?
        .to_string();
    page.call(
        "Page.setDocumentContent",
        json!({ "frameId": frame, "html": "<!DOCTYPE html><html><body><canvas></canvas></body></html>" }),
    )
    .await?;
    let evaluated = page
        .call(
            "Runtime.evaluate",
            json!({ "expression": expression, "awaitPromise": true, "returnByValue": true }),
        )
        .await?;
    if let Some(thrown) = evaluated.get("exceptionDetails") {
        let message = thrown
            .pointer("/exception/description")
            .or_else(|| thrown.get("text"))
            .and_then(Value::as_str)
            .unwrap_or("unknown error");
        return Err(Error::new(format!("pdf.js could not preview the PDF: {message}")));
    }
    let value = evaluated
        .pointer("/result/value")
        .ok_or_else(|| Error::new("the PDF preview returned nothing"))?;
    let number = |value: &Value, name: &str| {
        value
            .get(name)
            .and_then(|number| number.as_f64())
            .filter(|number| number.is_finite() && *number >= 0.0)
            .map_or(0, |number| {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let whole = number as u32;
                whole
            })
    };
    let png = |value: &Value| match value.get("png").and_then(Value::as_str) {
        Some(data) if !data.is_empty() => base64::engine::general_purpose::STANDARD
            .decode(data)
            .map_err(|err| Error::new(format!("the PDF preview image is not base64: {err}"))),
        _ => Ok(Vec::new()),
    };
    let named = |value: &Value, name: &str| value.get(name).and_then(Value::as_str).unwrap_or("").to_string();
    let text = |value: &Value| named(value, "text");
    let list = value.get("list").and_then(Value::as_array).into_iter().flatten();
    Ok(moqui_core::screen::PdfPreview {
        png: png(value)?,
        width: number(value, "width"),
        height: number(value, "height"),
        pages: number(value, "pages"),
        text: text(value),
        title: named(value, "title"),
        author: named(value, "author"),
        language: named(value, "language"),
        list: list
            .map(|page| {
                Ok(moqui_core::screen::PdfPage {
                    number: number(page, "number"),
                    text: text(page),
                    scan: page.get("scan").and_then(Value::as_bool).unwrap_or(false),
                    png: png(page)?,
                    undrawn: page.get("undrawn").and_then(Value::as_bool).unwrap_or(false),
                })
            })
            .collect::<Result<_, Error>>()?,
    })
}

fn text_of(value: &Value, name: &str) -> Result<String, Error> {
    value
        .get(name)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| Error::new(format!("the browser answered without {name}")))
}

/// Start the PDF browser with a fresh profile `chromium-<pid>-<n>` under `temp_dir` (which [`remove_orphan_profiles`]
/// sweeps when its process is gone), every request but loopback sent to a proxy that is not there.
fn spawn_pdf_browser(binary: &Path, temp_dir: &Path) -> Result<(ChromiumProcess, process::Endpoint), Error> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let profile = temp_dir.join(format!(
        "chromium-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&profile);
    std::fs::create_dir_all(&profile)
        .map_err(|err| Error::new(format!("could not create {}", profile.display())).with_source(err))?;
    let args: Vec<String> = ISOLATION_ARGS
        .iter()
        .chain(launch_args().iter())
        .map(|arg| (*arg).to_string())
        .collect();
    ChromiumProcess::spawn(binary, profile, &args, "PDF")
}

#[cfg(test)]
mod tests {
    use super::remove_orphan_profiles;

    #[test]
    fn profiles_of_gone_processes_are_removed_at_install() {
        let temp = std::env::temp_dir().join(format!("moqui-pdf-sweep-{}", std::process::id()));
        let own = temp.join(format!("chromium-{}-0", std::process::id()));
        // Above the Linux pid limit, so no process has it.
        let gone = temp.join("chromium-99999999-3");
        let other = temp.join("chromium-cache");
        for dir in [&own, &gone, &other] {
            std::fs::create_dir_all(dir).unwrap();
        }
        remove_orphan_profiles(&temp);
        assert!(own.is_dir());
        assert!(!gone.exists());
        assert!(other.is_dir());
        let _ = std::fs::remove_dir_all(&temp);
    }

    /// A page that answers as Chromium does and keeps the methods it was sent.
    struct FakePage(std::sync::Mutex<Vec<String>>);

    impl super::DevtoolsPage for FakePage {
        fn call<'a>(
            &'a self,
            method: &'a str,
            _params: serde_json::Value,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<serde_json::Value, super::Error>> + Send + 'a>>
        {
            moqui_lib::sync::lock(&self.0).push(method.to_string());
            let answer = match method {
                "Page.getFrameTree" => serde_json::json!({ "frameTree": { "frame": { "id": "F1" } } }),
                // "%PDF-1.7"
                "Page.printToPDF" => serde_json::json!({ "data": "JVBERi0xLjc=" }),
                _ => serde_json::json!({}),
            };
            Box::pin(async move { Ok(answer) })
        }
    }

    #[test]
    fn a_page_prints_with_its_requests_failed_and_its_content_set_first() {
        let page = FakePage(std::sync::Mutex::new(Vec::new()));
        let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let pdf = runtime
            .block_on(super::print_page(&page, "<html><body>x</body></html>", false))
            .unwrap();
        assert_eq!(pdf, b"%PDF-1.7");
        let sent = moqui_lib::sync::lock(&page.0).clone();
        assert_eq!(
            sent,
            [
                "Fetch.enable",
                "Page.getFrameTree",
                "Page.setDocumentContent",
                "Runtime.evaluate",
                "Page.printToPDF"
            ]
        );
    }
}
