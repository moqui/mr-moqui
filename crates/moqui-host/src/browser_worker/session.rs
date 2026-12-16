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

//! One presenter session's browser (plans/archive/Assist-Presenter.md §2.2, §2.7 to §2.9): its own Chromium with a
//! fresh profile removed at the end, behind the session's filtering proxy ([`super::proxy`]), the content tab in a
//! browser context of its own, sized by device metrics as AP0 found (§2.12). Downloads and permissions are refused, a
//! popup is opened in the content tab instead, and every request the tab makes is paused in `Fetch`: one that is not
//! http or https is failed, the sign-in is sent on as a POST with its one-time key in the body, and the rest go on to
//! the proxy, which decides by host. The commands of the `browser` tool run here, one at a time.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use moqui_lib::error::Error;
use moqui_lib::sync::lock;
use moqui_llm::browser::{BrowserCommand, BrowserSize};
use serde_json::{json, Value};
use tokio::sync::{broadcast, mpsc};

use self::screenshot::UserView;
use super::axtree;
use super::overlay;
use super::protocol::Policy;
use super::proxy::{self, Decision, Proxy};
use crate::chromium::cdp::Connection;
use crate::chromium::process::{self, ChromiumProcess};

#[path = "screenshot.rs"]
pub(super) mod screenshot;

/// How long one DevTools call may take.
const CALL_WAIT: Duration = Duration::from_secs(20);
/// How long an open, a back or a forward waits for its page to load.
const LOAD_WAIT: Duration = Duration::from_secs(20);
/// How long after an act the page may start a navigation that the answer waits for.
const SETTLE: Duration = Duration::from_millis(400);
/// How long a point is shown.
const POINT_MS: u64 = 3000;
/// The act preview when the start names none.
const ACT_PREVIEW_MS: u64 = 600;
/// Extra window size beyond the content size, for the window's frame.
const FRAME: (u32, u32) = (16, 160);
/// The permissions refused in the content tab's context (§2.9).
const DENIED: [&str; 10] = [
    "geolocation",
    "notifications",
    "midi",
    "midiSysex",
    "clipboardReadWrite",
    "clipboardSanitizedWrite",
    "audioCapture",
    "videoCapture",
    "displayCapture",
    "sensors",
];

/// What a `start` message asks for.
#[derive(Clone, Debug)]
pub(crate) struct StartSpec {
    pub(crate) session: String,
    pub(crate) size: BrowserSize,
    pub(crate) policy: Policy,
    pub(crate) cert_pins: Vec<String>,
    /// The sign-in path and its one-time key.
    pub(crate) sign_in: Option<(String, String)>,
    pub(crate) home: Option<String>,
    pub(crate) act_preview_ms: u64,
    /// The browser of a picture of a page as its user ([`super::picture`]); none for a presenter's.
    pub(crate) user: Option<UserView>,
    /// The conf's `redact-keys`, for what a picture covers.
    pub(crate) redact_keys: Vec<String>,
}

impl StartSpec {
    /// The spec of a `start` message.
    ///
    /// # Errors
    ///
    /// Why the message is not one the worker starts.
    pub(crate) fn from_message(start: &Value) -> Result<Self, String> {
        let text = |name: &str| {
            start
                .get(name)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        };
        let session = text("session").ok_or("session is required")?.to_string();
        let size = match start.get("size") {
            Some(size) => BrowserSize::from_json(size).ok_or("size is not a size the presenter takes")?,
            None => BrowserSize::default(),
        };
        let policy = Policy::from_start(start);
        if policy.origins.is_empty() {
            return Err("origins is required".to_string());
        }
        if policy
            .origins
            .iter()
            .any(|origin| !origin.starts_with("http://") && !origin.starts_with("https://"))
        {
            return Err("an origin is not http or https".to_string());
        }
        let cert_pins = start
            .get("certPins")
            .and_then(Value::as_array)
            .map(|pins| {
                pins.iter()
                    .filter_map(Value::as_str)
                    .filter(|pin| pin.chars().all(|c| c.is_ascii_alphanumeric() || "+/=".contains(c)))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let sign_in = start.get("signIn").and_then(|sign_in| {
            let path = sign_in.get("path")?.as_str()?.trim();
            let key = sign_in.get("key")?.as_str()?.trim();
            (path.starts_with('/') && !key.is_empty()).then(|| (path.to_string(), key.to_string()))
        });
        let home = text("home").filter(|home| home.starts_with('/')).map(str::to_string);
        let act_preview_ms = start
            .get("actPreviewMs")
            .and_then(Value::as_u64)
            .unwrap_or(ACT_PREVIEW_MS)
            .min(5000);
        let redact_keys = start
            .get("redactKeys")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        Ok(Self {
            redact_keys,
            session,
            size,
            policy,
            cert_pins,
            sign_in,
            home,
            act_preview_ms,
            user: None,
        })
    }
}

/// A command's answer, or why it did not run: `(error, message)` with `error` one of the protocol's.
pub(crate) type Answer = Result<Value, (&'static str, String)>;

fn refused(message: impl Into<String>) -> (&'static str, String) {
    ("refused", message.into())
}

fn failed(err: impl std::fmt::Display) -> (&'static str, String) {
    ("failed", err.to_string())
}

/// A live session.
pub(crate) struct Session {
    pub(crate) id: String,
    /// The title the call tab picks the content tab by (AP2).
    pub(crate) capture_title: String,
    connection: Connection,
    target: String,
    page: String,
    policy: Arc<Policy>,
    size: Mutex<BrowserSize>,
    refs: Mutex<HashSet<i64>>,
    act_preview: Duration,
    redact_keys: Vec<String>,
    page_events: broadcast::Sender<Value>,
    /// Kept for its drop: the browser stops and its profile goes.
    process: Mutex<Option<ChromiumProcess>>,
    _proxy: Proxy,
    /// One command at a time.
    busy: tokio::sync::Mutex<()>,
    tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    /// The call tab (AP2): its target and flat session once opened.
    call: Mutex<Option<(String, String)>>,
    /// The page asked for a file to upload since the last act: no file is ever given (§2.9), and the act says so.
    upload_refused: AtomicBool,
}

/// Run in every frame of the content tab before its own scripts: no WebRTC there (the call tab's is the only media).
const NO_WEBRTC: &str = "(() => { for (const name of ['RTCPeerConnection', 'webkitRTCPeerConnection', 'RTCDataChannel', \
    'RTCRtpSender', 'RTCRtpReceiver']) { try { Object.defineProperty(window, name, { value: undefined, configurable: false }) } \
    catch (_) {} } })()";

/// Run there too: every shadow root is an open one, so that what is in it can be looked at before a picture.
const OPEN_ROOTS: &str =
    "(() => { const attach = Element.prototype.attachShadow; Object.defineProperty(Element.prototype, \
    'attachShadow', { configurable: false, writable: false, value: function (init) { \
    return attach.call(this, Object.assign({}, init, { mode: 'open' })); } }); })()";

/// How long the call tab may take to sign in, open and join the call.
const CALL_JOIN_WAIT: Duration = Duration::from_secs(45);

impl Drop for Session {
    fn drop(&mut self) {
        for task in lock(&self.tasks).drain(..) {
            task.abort();
        }
    }
}

impl Session {
    /// Start the session's browser and sign the content tab in. `events` gets the session's `event` and `ended`
    /// messages.
    ///
    /// # Errors
    ///
    /// Why the browser did not start or the tab could not be made.
    pub(crate) async fn start(
        binary: &Path,
        temp: &Path,
        spec: StartSpec,
        events: mpsc::UnboundedSender<Value>,
    ) -> Result<Arc<Self>, Error> {
        let policy = Arc::new(spec.policy.clone());
        let proxy = Proxy::start(Arc::clone(&policy)).await?;
        let capture_title = format!(
            "moqui-presenter-{}",
            moqui_core::user::random_string(16).map_err(|err| Error::new(err.message().to_string()))?
        );
        // one named as the PDF engine's is removed at a start after a crash (pdf.rs remove_orphan_profiles)
        let prefix = match &spec.user {
            Some(_) => format!("chromium-{}", std::process::id()),
            None => "moqui-presenter".to_string(),
        };
        let profile = moqui_lib::private_fs::new_dir_in(temp, &prefix).map_err(|err| {
            Error::new(format!(
                "could not make the browser's profile in {}: {err}",
                temp.display()
            ))
        })?;
        let args = launch_arguments(&spec, proxy.port, &capture_title);
        let binary_owned: PathBuf = binary.to_path_buf();
        let (process, endpoint) = match tokio::task::spawn_blocking(move || {
            ChromiumProcess::spawn(&binary_owned, profile, &args, "presenter")
        })
        .await
        {
            Ok(started) => started?,
            Err(err) => return Err(Error::new(format!("the browser start panicked: {err}"))),
        };
        let connection = process::connect(endpoint, binary, "presenter").await?;
        let browser = |method: &'static str, params: Value| {
            let connection = connection.clone();
            async move { connection.call(None, method, params, CALL_WAIT).await }
        };
        let context = text_of(
            &browser("Target.createBrowserContext", json!({ "disposeOnDetach": false })).await?,
            "browserContextId",
        )?;
        let created = browser(
            "Target.createTarget",
            json!({ "url": "about:blank", "browserContextId": context, "newWindow": true }),
        )
        .await?;
        let target = text_of(&created, "targetId")?;
        let page = text_of(
            &browser("Target.attachToTarget", json!({ "targetId": target, "flatten": true })).await?,
            "sessionId",
        )?;
        let _ = browser(
            "Browser.setDownloadBehavior",
            json!({ "behavior": "deny", "browserContextId": context }),
        )
        .await;
        for permission in DENIED {
            if let Err(err) = browser(
                "Browser.setPermission",
                json!({ "permission": { "name": permission }, "setting": "denied", "browserContextId": context }),
            )
            .await
            {
                tracing::debug!(permission, "presenter: permission not set: {err}");
            }
        }
        let _ = browser("Target.setDiscoverTargets", json!({ "discover": true })).await;
        let (page_events, _) = broadcast::channel(256);
        let session = Arc::new(Self {
            id: spec.session.clone(),
            capture_title,
            connection: connection.clone(),
            target: target.clone(),
            page: page.clone(),
            policy: Arc::clone(&policy),
            size: Mutex::new(spec.size),
            refs: Mutex::new(HashSet::new()),
            act_preview: Duration::from_millis(spec.act_preview_ms),
            redact_keys: spec.redact_keys.clone(),
            page_events: page_events.clone(),
            process: Mutex::new(Some(process)),
            _proxy: proxy,
            busy: tokio::sync::Mutex::new(()),
            tasks: Mutex::new(Vec::new()),
            call: Mutex::new(None),
            upload_refused: AtomicBool::new(false),
        });
        // the page's events: requests to judge, navigations to report, and the end when the browser goes
        let sign_in = spec
            .sign_in
            .as_ref()
            .map(|(path, key)| (format!("{}{path}", origin_base(&policy)), key.clone()));
        let page_task = tokio::spawn(page_loop(
            Arc::downgrade(&session),
            connection.events(&page),
            sign_in.clone(),
            events.clone(),
        ));
        let browser_task = tokio::spawn(popup_loop(
            Arc::downgrade(&session),
            connection.browser_events(),
            context.clone(),
            target.clone(),
        ));
        lock(&session.tasks).extend([page_task, browser_task]);
        session.page_call("Page.enable", json!({})).await?;
        // uploads refused: a file chooser opens no dialog and is never given a file (Page.fileChooserOpened)
        session
            .page_call("Page.setInterceptFileChooserDialog", json!({ "enabled": true }))
            .await?;
        session.page_call("DOM.enable", json!({})).await?;
        session.page_call("Accessibility.enable", json!({})).await?;
        session
            .page_call(
                "Page.addScriptToEvaluateOnNewDocument",
                json!({ "source": format!("{NO_WEBRTC};{OPEN_ROOTS}") }),
            )
            .await?;
        session
            .page_call(
                "Fetch.enable",
                json!({ "patterns": [{ "urlPattern": "*", "requestStage": "Request" }] }),
            )
            .await?;
        session.apply_size(spec.size).await?;
        if let Some(user) = &spec.user {
            session.as_user(user).await?;
        }
        if let Some((url, _)) = &sign_in {
            session
                .navigate(url)
                .await
                .map_err(|(_, why)| Error::new(format!("the sign-in failed: {why}")))?;
        }
        if let Some(home) = &spec.home {
            let url = format!("{}{home}", origin_base(&policy));
            session
                .navigate(&url)
                .await
                .map_err(|(_, why)| Error::new(format!("the home page failed: {why}")))?;
        }
        Ok(session)
    }

    /// Whether the browser has not exited.
    pub(crate) fn alive(&self) -> bool {
        !self.connection.is_closed() && lock(&self.process).as_mut().is_some_and(ChromiumProcess::running)
    }

    /// Open the call tab (plans/archive/Assist-Presenter.md §2.4): a browser context of its own, signed in by `key`
    /// (the profile's chat user), at `path`; once its page says it joined the call, the content tab's title is the
    /// capture title for a moment and the page captures it (`presenterCall.capture`), then the title is put back.
    pub(crate) async fn open_call(&self, path: &str, key: &str, sign_in_path: &str, audio: bool) -> Answer {
        let base = origin_base(&self.policy);
        let browser = |method: &'static str, params: Value| async move {
            self.connection
                .call(None, method, params, CALL_WAIT)
                .await
                .map_err(failed)
        };
        let context = text_of(
            &browser("Target.createBrowserContext", json!({ "disposeOnDetach": false })).await?,
            "browserContextId",
        )
        .map_err(failed)?;
        let created = browser(
            "Target.createTarget",
            json!({ "url": "about:blank", "browserContextId": context, "newWindow": true }),
        )
        .await?;
        let target = text_of(&created, "targetId").map_err(failed)?;
        let page = text_of(
            &browser("Target.attachToTarget", json!({ "targetId": target, "flatten": true })).await?,
            "sessionId",
        )
        .map_err(failed)?;
        *lock(&self.call) = Some((target, page.clone()));
        let call = |method: &'static str, params: Value| {
            let page = page.clone();
            async move {
                self.connection
                    .call(Some(&page), method, params, CALL_WAIT)
                    .await
                    .map_err(failed)
            }
        };
        // the call tab's requests: its sign-in once as a POST, the rest on to the proxy
        let sign_in_url = format!("{base}{sign_in_path}");
        let events = self.connection.events(&page);
        let task = tokio::spawn(call_loop(
            self.connection.clone(),
            page.clone(),
            events,
            sign_in_url.clone(),
            key.to_string(),
        ));
        lock(&self.tasks).push(task);
        call("Page.enable", json!({})).await?;
        call(
            "Fetch.enable",
            json!({ "patterns": [{ "urlPattern": "*", "requestStage": "Request" }] }),
        )
        .await?;
        call("Page.navigate", json!({ "url": sign_in_url })).await?;
        tokio::time::sleep(Duration::from_millis(500)).await;
        call("Page.navigate", json!({ "url": format!("{base}{path}") })).await?;
        let state = |expression: &'static str| {
            let call = &call;
            async move {
                call(
                    "Runtime.evaluate",
                    json!({ "expression": expression, "returnByValue": true }),
                )
                .await
                .ok()
                .and_then(|out| out.pointer("/result/value").cloned())
                .unwrap_or(Value::Null)
            }
        };
        let deadline = tokio::time::Instant::now() + CALL_JOIN_WAIT;
        loop {
            let now =
                state("window.presenterCall ? {state: presenterCall.state, error: presenterCall.error} : null").await;
            match now.get("state").and_then(Value::as_str) {
                Some("joined" | "live") => break,
                Some("failed") => {
                    return Err(failed(format!(
                        "the call tab did not join: {}",
                        now.get("error").and_then(Value::as_str).unwrap_or("failed")
                    )))
                }
                _ => {}
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(failed("the call tab did not join the call in time"));
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        let title = self.location().await.1;
        let set_title =
            |text: &str| json!({ "expression": format!("document.title = {}", Value::String(text.to_string())) });
        self.page_call("Runtime.evaluate", set_title(&self.capture_title))
            .await
            .map_err(failed)?;
        let captured = call(
            "Runtime.evaluate",
            json!({
                "expression": format!("presenterCall.capture({audio})"),
                "awaitPromise": true, "userGesture": true, "returnByValue": true,
            }),
        )
        .await;
        let _ = self.page_call("Runtime.evaluate", set_title(&title)).await;
        let captured = captured?;
        if let Some(error) = captured
            .pointer("/exceptionDetails/exception/description")
            .and_then(Value::as_str)
        {
            return Err(failed(format!("the call tab did not capture the content tab: {error}")));
        }
        Ok(json!({ "text": "the call tab is sending the content tab" }))
    }

    /// Tell the call tab the content tab is on an internal screen, which it sends as a follow frame (AP3).
    pub(crate) async fn follow(&self, url: &str) {
        let Some((_, page)) = lock(&self.call).clone() else {
            return;
        };
        let base = origin_base(&self.policy);
        let Some(path) = url.strip_prefix(&base).filter(|path| path.starts_with('/')) else {
            return;
        };
        let expression = format!(
            "window.presenterCall && presenterCall.navigate && presenterCall.navigate({})",
            Value::String(path.to_string())
        );
        let _ = self
            .connection
            .call(
                Some(&page),
                "Runtime.evaluate",
                json!({ "expression": expression }),
                CALL_WAIT,
            )
            .await;
    }

    /// Stop the browser and remove its profile.
    pub(crate) async fn close(&self) {
        let _ = self
            .connection
            .call(
                None,
                "Target.closeTarget",
                json!({ "targetId": self.target }),
                Duration::from_secs(2),
            )
            .await;
        for task in lock(&self.tasks).drain(..) {
            task.abort();
        }
        let process = lock(&self.process).take();
        if let Some(process) = process {
            let _ = tokio::task::spawn_blocking(move || drop(process)).await;
        }
    }

    /// Run one command of the `browser` tool.
    pub(crate) async fn command(&self, command: &BrowserCommand) -> Answer {
        let _busy = self.busy.lock().await;
        if !self.alive() {
            return Err(failed("the browser exited"));
        }
        match command {
            BrowserCommand::Open { url } => {
                let url = self.resolve(url)?;
                self.navigate(&url).await?;
                self.answer(format!("opened {url}")).await
            }
            BrowserCommand::Read { max_chars } => self.read(max_chars.map(|n| n as usize)).await,
            BrowserCommand::Act { reference, kind, value } => self.act(reference, kind, value.as_deref()).await,
            BrowserCommand::Point { reference, label } => {
                let object = self.element(reference).await?;
                self.call_on(
                    &object,
                    overlay::POINT_FN,
                    &[json!(label.clone().unwrap_or_default()), json!(POINT_MS)],
                )
                .await?;
                self.answer(format!("pointed at {reference}")).await
            }
            BrowserCommand::Screenshot { reference, full, side } => {
                self.screenshot(reference.as_deref(), *full, *side).await
            }
            BrowserCommand::Back => self.history(-1).await,
            BrowserCommand::Forward => self.history(1).await,
            BrowserCommand::Find { text } => {
                let context = self.world().await?;
                let found = self
                    .page_call(
                        "Runtime.evaluate",
                        json!({ "expression": overlay::find_expression(text), "contextId": context, "returnByValue": true }),
                    )
                    .await
                    .map_err(failed)?;
                match found.pointer("/result/value").and_then(Value::as_str) {
                    Some(around) => self.answer(format!("found and scrolled to: {around}")).await,
                    None => Err(refused(format!("{text} is not on this page"))),
                }
            }
            BrowserCommand::Size { size } => {
                self.apply_size(*size).await.map_err(failed)?;
                self.answer(format!("size {}x{} at scale {}", size.width, size.height, size.scale))
                    .await
            }
        }
    }

    /// An internal path against the server's first origin, or a full http or https URL the policy allows.
    fn resolve(&self, url: &str) -> Result<String, (&'static str, String)> {
        let url = url.trim();
        if url.starts_with('/') && !url.starts_with("//") {
            return Ok(format!("{}{url}", origin_base(&self.policy)));
        }
        let parsed = url::Url::parse(url).map_err(|_| refused(format!("{url} is not a URL or a path")))?;
        if parsed.scheme() != "http" && parsed.scheme() != "https" {
            return Err(refused("only http and https pages open"));
        }
        let host = parsed.host_str().unwrap_or("");
        let port = parsed.port_or_known_default().unwrap_or(443);
        if let Decision::Refused(why) = proxy::decide(&self.policy, host, port) {
            return Err(refused(why));
        }
        Ok(parsed.to_string())
    }

    /// Go to `url` and wait for its load; the navigation's error when it has one.
    async fn navigate(&self, url: &str) -> Result<(), (&'static str, String)> {
        let mut events = self.page_events.subscribe();
        let navigated = self
            .page_call("Page.navigate", json!({ "url": url }))
            .await
            .map_err(failed)?;
        if let Some(error) = navigated
            .get("errorText")
            .and_then(Value::as_str)
            .filter(|e| !e.is_empty())
        {
            return Err(refused(format!("{url} did not open: {error}")));
        }
        wait_for(&mut events, "Page.loadEventFired", LOAD_WAIT).await;
        Ok(())
    }

    async fn read(&self, max_chars: Option<usize>) -> Answer {
        let tree = self
            .page_call("Accessibility.getFullAXTree", json!({}))
            .await
            .map_err(failed)?;
        let (url, title) = self.location().await;
        let budget = max_chars
            .unwrap_or(axtree::DEFAULT_MAX_CHARS)
            .clamp(500, axtree::MAX_CHARS);
        let rendered = axtree::render(&tree, &url, &title, budget);
        *lock(&self.refs) = rendered.refs;
        Ok(json!({ "text": rendered.text, "url": url, "title": title, "internal": self.internal(&url) }))
    }

    async fn act(&self, reference: &str, kind: &str, value: Option<&str>) -> Answer {
        let object = self.element(reference).await?;
        let described = self.call_on(&object, overlay::DESCRIBE_FN, &[]).await?;
        let field = |name: &str| described.get(name).and_then(Value::as_str).unwrap_or("").to_string();
        if overlay::secret_field(&field("type"), &field("autocomplete"), &field("name")) {
            return Err(refused("the agent types no passwords, one-time codes or card numbers"));
        }
        if described.get("disabled").and_then(Value::as_bool).unwrap_or(false) && kind != "scroll" {
            return Err(refused(format!("{reference} is disabled")));
        }
        let shown = match kind {
            "type" => format!(
                "typing \"{}\"",
                value.unwrap_or("").chars().take(40).collect::<String>()
            ),
            other => other.to_string(),
        };
        // the act preview: the target shown before the act
        let point = self
            .call_on(
                &object,
                overlay::POINT_FN,
                &[json!(shown), json!(self.act_preview.as_millis().max(800))],
            )
            .await?;
        if !self.act_preview.is_zero() && matches!(kind, "click" | "type" | "check" | "select") {
            tokio::time::sleep(self.act_preview).await;
        }
        // a click or a key may start a navigation: listen before the act
        let mut events = self.page_events.subscribe();
        let x = point.get("x").and_then(Value::as_f64).unwrap_or(0.0);
        let y = point.get("y").and_then(Value::as_f64).unwrap_or(0.0);
        let done = match kind {
            "click" => {
                self.click(x, y).await?;
                format!("clicked {reference}")
            }
            "type" => {
                if !described.get("editable").and_then(Value::as_bool).unwrap_or(false) {
                    return Err(refused(format!("{reference} is not a text field")));
                }
                self.call_on(&object, overlay::FOCUS_FN, &[]).await?;
                self.page_call("Input.insertText", json!({ "text": value.unwrap_or("") }))
                    .await
                    .map_err(failed)?;
                format!("typed into {reference}")
            }
            "select" => {
                if field("tag") != "select" {
                    return Err(refused(format!(
                        "{reference} is not a select; click it and read the options"
                    )));
                }
                let chosen = self
                    .call_on(&object, overlay::SELECT_FN, &[json!(value.unwrap_or(""))])
                    .await?;
                match chosen.as_str() {
                    Some(label) => format!("chose {label} in {reference}"),
                    None => return Err(refused(format!("{reference} has no option {}", value.unwrap_or("")))),
                }
            }
            "check" => {
                let want = !matches!(value.map(str::trim), Some("false" | "no" | "off" | "0"));
                let checked = described.get("checked").and_then(Value::as_bool).unwrap_or(false);
                if checked != want {
                    self.click(x, y).await?;
                }
                format!("{reference} is {}", if want { "checked" } else { "unchecked" })
            }
            "scroll" => {
                let up = matches!(value.map(str::trim), Some("up"));
                let height = f64::from(lock(&self.size).height);
                let delta = if up { -height * 0.8 } else { height * 0.8 };
                self.page_call(
                    "Input.dispatchMouseEvent",
                    json!({ "type": "mouseWheel", "x": x, "y": y, "deltaX": 0, "deltaY": delta }),
                )
                .await
                .map_err(failed)?;
                format!("scrolled {}", if up { "up" } else { "down" })
            }
            "press" => {
                let key = value.unwrap_or("Enter");
                let Some((name, code, keycode)) = key_of(key) else {
                    return Err(refused(format!("the key {key} is not one the agent presses")));
                };
                self.call_on(&object, "function () { this.focus(); return true; }", &[])
                    .await?;
                for kind in ["rawKeyDown", "keyUp"] {
                    let mut event = json!({
                        "type": kind, "key": name, "code": code,
                        "windowsVirtualKeyCode": keycode, "nativeVirtualKeyCode": keycode,
                    });
                    if kind == "rawKeyDown" && name == "Enter" {
                        event["text"] = json!("\r");
                        event["type"] = json!("keyDown");
                    }
                    self.page_call("Input.dispatchKeyEvent", event).await.map_err(failed)?;
                }
                format!("pressed {name}")
            }
            other => return Err(("badRequest", format!("unknown act {other}"))),
        };
        // let a navigation the act started begin, and then load
        tokio::time::sleep(SETTLE).await;
        if lock(&self.refs).is_empty() {
            wait_for(&mut events, "Page.loadEventFired", LOAD_WAIT).await;
        }
        let done = if self.upload_refused.swap(false, Ordering::Relaxed) {
            format!("{done}; the page asked for a file to upload, and the presenter uploads nothing")
        } else {
            done
        };
        self.answer(done).await
    }

    async fn click(&self, x: f64, y: f64) -> Result<(), (&'static str, String)> {
        for (kind, buttons) in [("mouseMoved", 0), ("mousePressed", 1), ("mouseReleased", 0)] {
            let mut event = json!({ "type": kind, "x": x, "y": y, "buttons": buttons });
            if kind != "mouseMoved" {
                event["button"] = json!("left");
                event["clickCount"] = json!(1);
            }
            self.page_call("Input.dispatchMouseEvent", event)
                .await
                .map_err(failed)?;
        }
        Ok(())
    }

    async fn history(&self, step: i64) -> Answer {
        let history = self
            .page_call("Page.getNavigationHistory", json!({}))
            .await
            .map_err(failed)?;
        let current = history.get("currentIndex").and_then(Value::as_i64).unwrap_or(0);
        let entries = history
            .get("entries")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let Some(entry) = usize::try_from(current + step)
            .ok()
            .and_then(|index| entries.get(index))
        else {
            return Err(refused(if step < 0 {
                "there is no page back"
            } else {
                "there is no page forward"
            }));
        };
        let url = entry.get("url").and_then(Value::as_str).unwrap_or("").to_string();
        if !url.starts_with("http://") && !url.starts_with("https://") {
            return Err(refused("that page is not one the presenter opens"));
        }
        let mut events = self.page_events.subscribe();
        self.page_call("Page.navigateToHistoryEntry", json!({ "entryId": entry.get("id") }))
            .await
            .map_err(failed)?;
        wait_for(&mut events, "Page.loadEventFired", LOAD_WAIT).await;
        self.answer(format!("went {}", if step < 0 { "back" } else { "forward" }))
            .await
    }

    /// The element of `reference` (`e<id>` from the last read) resolved in the worker's isolated world.
    async fn element(&self, reference: &str) -> Result<String, (&'static str, String)> {
        let id: i64 = reference
            .trim()
            .trim_start_matches(['e', 'E'])
            .parse()
            .map_err(|_| refused(format!("{reference} is not a ref from a read")))?;
        if !lock(&self.refs).contains(&id) {
            return Err(refused(format!(
                "{reference} is not in the last read; read the page again"
            )));
        }
        let context = self.world().await?;
        let resolved = self
            .page_call(
                "DOM.resolveNode",
                json!({ "backendNodeId": id, "executionContextId": context }),
            )
            .await
            .map_err(|_| refused(format!("{reference} is gone from the page; read it again")))?;
        resolved
            .pointer("/object/objectId")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| refused(format!("{reference} is gone from the page; read it again")))
    }

    /// A new isolated world in the main frame, for the overlay and the element functions.
    async fn world(&self) -> Result<i64, (&'static str, String)> {
        let tree = self.page_call("Page.getFrameTree", json!({})).await.map_err(failed)?;
        let frame = tree
            .pointer("/frameTree/frame/id")
            .and_then(Value::as_str)
            .ok_or_else(|| failed("the page has no frame"))?
            .to_string();
        let world = self
            .page_call(
                "Page.createIsolatedWorld",
                json!({ "frameId": frame, "worldName": overlay::WORLD, "grantUniveralAccess": false }),
            )
            .await
            .map_err(failed)?;
        world
            .get("executionContextId")
            .and_then(Value::as_i64)
            .ok_or_else(|| failed("no isolated world"))
    }

    /// Call `function` on `object` with `args`; its value.
    async fn call_on(&self, object: &str, function: &str, args: &[Value]) -> Result<Value, (&'static str, String)> {
        let arguments: Vec<Value> = args.iter().map(|value| json!({ "value": value })).collect();
        let called = self
            .page_call(
                "Runtime.callFunctionOn",
                json!({
                    "objectId": object, "functionDeclaration": function, "arguments": arguments,
                    "returnByValue": true, "awaitPromise": true,
                }),
            )
            .await
            .map_err(failed)?;
        if let Some(exception) = called.get("exceptionDetails") {
            let text = exception
                .pointer("/exception/description")
                .and_then(Value::as_str)
                .unwrap_or("an error");
            return Err(failed(format!("the page threw {text}")));
        }
        Ok(called.pointer("/result/value").cloned().unwrap_or(Value::Null))
    }

    async fn apply_size(&self, size: BrowserSize) -> Result<(), Error> {
        let window = self
            .connection
            .call(
                None,
                "Browser.getWindowForTarget",
                json!({ "targetId": self.target }),
                CALL_WAIT,
            )
            .await?;
        if let Some(window) = window.get("windowId") {
            let _ = self
                .connection
                .call(
                    None,
                    "Browser.setWindowBounds",
                    json!({ "windowId": window, "bounds": {
                        "width": size.width + FRAME.0, "height": size.height + FRAME.1, "windowState": "normal" } }),
                    CALL_WAIT,
                )
                .await;
        }
        self.page_call(
            "Emulation.setDeviceMetricsOverride",
            json!({ "width": size.width, "height": size.height, "deviceScaleFactor": size.scale, "mobile": false }),
        )
        .await?;
        *lock(&self.size) = size;
        Ok(())
    }

    /// The current page's URL and title.
    pub(crate) async fn location(&self) -> (String, String) {
        let Ok(history) = self.page_call("Page.getNavigationHistory", json!({})).await else {
            return (String::new(), String::new());
        };
        let index = history.get("currentIndex").and_then(Value::as_u64).unwrap_or(0);
        let entry = history
            .get("entries")
            .and_then(Value::as_array)
            .and_then(|entries| usize::try_from(index).ok().and_then(|index| entries.get(index)));
        let field = |name: &str| {
            entry
                .and_then(|entry| entry.get(name))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        (field("url"), field("title"))
    }

    async fn answer(&self, line: String) -> Answer {
        let (url, title) = self.location().await;
        let internal = self.internal(&url);
        Ok(
            json!({ "text": format!("{line}\nurl: {url}\ntitle: {title}"), "url": url, "title": title, "internal": internal }),
        )
    }

    /// Whether `url` is on one of the server's origins.
    pub(crate) fn internal(&self, url: &str) -> bool {
        url::Url::parse(url).is_ok_and(|parsed| {
            let host = parsed.host_str().unwrap_or("");
            let port = parsed.port_or_known_default().unwrap_or(0);
            proxy::decide(
                &Policy {
                    origins: self.policy.origins.clone(),
                    ..Policy::default()
                },
                host,
                port,
            ) == Decision::Origin
        })
    }

    async fn page_call(&self, method: &str, params: Value) -> Result<Value, Error> {
        self.connection.call(Some(&self.page), method, params, CALL_WAIT).await
    }
}

/// The browser's arguments for a session: the shared ones, the proxy, WebRTC kept to it, the server's pins, and the
/// title the call tab captures by.
fn launch_arguments(spec: &StartSpec, proxy_port: u16, capture_title: &str) -> Vec<String> {
    let mut args: Vec<String> = crate::chromium::launch_args()
        .iter()
        .map(|arg| (*arg).to_string())
        .collect();
    args.push(format!("--proxy-server=127.0.0.1:{proxy_port}"));
    args.push("--proxy-bypass-list=<-loopback>".to_string());
    // no --force-webrtc-ip-handling-policy: the call tab's media goes to the media server; the content tab's WebRTC
    // is taken away in its own pages instead (NO_WEBRTC). Revisit with external sites
    // (plans/archive/Assist-Presenter.md AP5).
    args.push(format!("--auto-select-tab-capture-source-by-title={capture_title}"));
    args.push(format!(
        "--window-size={},{}",
        spec.size.width + FRAME.0,
        spec.size.height + FRAME.1
    ));
    if !spec.cert_pins.is_empty() {
        args.push(format!(
            "--ignore-certificate-errors-spki-list={}",
            spec.cert_pins.join(",")
        ));
    }
    args
}

/// The first origin, `scheme://host:port`, with no trailing slash.
fn origin_base(policy: &Policy) -> String {
    policy
        .origins
        .first()
        .map(|origin| origin.trim_end_matches('/').to_string())
        .unwrap_or_default()
}

/// Wait for `method` among `events`, or `wait`.
async fn wait_for(events: &mut broadcast::Receiver<Value>, method: &str, wait: Duration) {
    let _ = tokio::time::timeout(wait, async {
        loop {
            match events.recv().await {
                Ok(event) if event.get("method").and_then(Value::as_str) == Some(method) => break,
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    })
    .await;
}

/// The keys the agent presses: its name, code and key code.
fn key_of(key: &str) -> Option<(&'static str, &'static str, i64)> {
    const KEYS: [(&str, &str, i64); 11] = [
        ("Enter", "Enter", 13),
        ("Tab", "Tab", 9),
        ("Escape", "Escape", 27),
        ("ArrowUp", "ArrowUp", 38),
        ("ArrowDown", "ArrowDown", 40),
        ("ArrowLeft", "ArrowLeft", 37),
        ("ArrowRight", "ArrowRight", 39),
        ("PageUp", "PageUp", 33),
        ("PageDown", "PageDown", 34),
        ("Home", "Home", 36),
        ("End", "End", 35),
    ];
    let key = key.trim();
    let alias = match key.to_ascii_lowercase().as_str() {
        "return" => "Enter",
        "esc" => "Escape",
        "up" => "ArrowUp",
        "down" => "ArrowDown",
        "left" => "ArrowLeft",
        "right" => "ArrowRight",
        _ => key,
    };
    KEYS.iter()
        .find(|(name, ..)| name.eq_ignore_ascii_case(alias))
        .map(|&(name, code, keycode)| (name, code, keycode))
}

/// What `Fetch` does with a paused request.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RequestRule {
    /// On to the proxy.
    Continue,
    /// The sign-in: sent on as a POST with the key in its body.
    SignIn,
    Fail(&'static str),
}

/// The rule for a request of `url` of `resource_type` (`Document` for a navigation): http and https go on (the proxy
/// decides by host), the sign-in URL once becomes a POST, and anything else is failed.
#[must_use]
pub(crate) fn request_rule(url: &str, resource_type: &str, sign_in_url: Option<&str>) -> RequestRule {
    let scheme = url.split(':').next().unwrap_or("").to_ascii_lowercase();
    if sign_in_url.is_some_and(|sign_in| url == sign_in) && resource_type == "Document" {
        return RequestRule::SignIn;
    }
    match scheme.as_str() {
        "http" | "https" => RequestRule::Continue,
        "blob" if resource_type != "Document" => RequestRule::Continue,
        "data" if resource_type != "Document" => RequestRule::Continue,
        _ => RequestRule::Fail("only http and https pages open"),
    }
}

/// The content tab's events: judge each paused request, report each main-frame navigation, and end the session when
/// the browser goes.
async fn page_loop(
    session: std::sync::Weak<Session>,
    mut events: mpsc::UnboundedReceiver<Value>,
    sign_in: Option<(String, String)>,
    out: mpsc::UnboundedSender<Value>,
) {
    let mut sign_in = sign_in;
    let mut session_id = String::new();
    while let Some(event) = events.recv().await {
        let Some(session) = session.upgrade() else {
            return;
        };
        session_id.clone_from(&session.id);
        let _ = session.page_events.send(event.clone());
        let method = event.get("method").and_then(Value::as_str).unwrap_or("");
        let params = event.get("params").cloned().unwrap_or(Value::Null);
        match method {
            "Fetch.requestPaused" => {
                let request_id = params.get("requestId").cloned().unwrap_or(Value::Null);
                let url = params.pointer("/request/url").and_then(Value::as_str).unwrap_or("");
                let resource_type = params.get("resourceType").and_then(Value::as_str).unwrap_or("");
                let sign_in_url = sign_in.as_ref().map(|(url, _)| url.as_str());
                let rule = match request_rule(url, resource_type, sign_in_url) {
                    // who is there: this browser only reads, and the server would refuse it and log each beat
                    RequestRule::Continue if url.ends_with("/userStatusHeartbeat") => {
                        RequestRule::Fail("the browser only reads")
                    }
                    rule => rule,
                };
                let result = match rule {
                    RequestRule::Continue => {
                        session
                            .page_call("Fetch.continueRequest", json!({ "requestId": request_id }))
                            .await
                    }
                    RequestRule::SignIn => {
                        let key = sign_in.take().map(|(_, key)| key).unwrap_or_default();
                        let body = format!("key={}", url_encode(&key));
                        let mut headers: Vec<Value> = params
                            .pointer("/request/headers")
                            .and_then(Value::as_object)
                            .map(|headers| {
                                headers
                                    .iter()
                                    .filter(|(name, _)| !name.eq_ignore_ascii_case("content-type"))
                                    .map(|(name, value)| json!({ "name": name, "value": value.as_str().unwrap_or("") }))
                                    .collect()
                            })
                            .unwrap_or_default();
                        headers.push(json!({ "name": "Content-Type", "value": "application/x-www-form-urlencoded" }));
                        session
                            .page_call(
                                "Fetch.continueRequest",
                                json!({
                                    "requestId": request_id, "method": "POST", "headers": headers,
                                    "postData": base64::engine::general_purpose::STANDARD.encode(body),
                                }),
                            )
                            .await
                    }
                    RequestRule::Fail(why) => {
                        tracing::debug!(%url, "presenter: request refused: {why}");
                        session
                            .page_call(
                                "Fetch.failRequest",
                                json!({ "requestId": request_id, "errorReason": "BlockedByClient" }),
                            )
                            .await
                    }
                };
                if let Err(err) = result {
                    tracing::debug!("presenter: a paused request was not answered: {err}");
                }
            }
            "Page.fileChooserOpened" => {
                tracing::info!("presenter: an upload was refused");
                session.upload_refused.store(true, Ordering::Relaxed);
            }
            "Page.frameNavigated" if params.pointer("/frame/parentId").is_none() => {
                lock(&session.refs).clear();
            }
            "Page.loadEventFired" | "Page.navigatedWithinDocument" => {
                let (url, title) = session.location().await;
                let internal = session.internal(&url);
                if internal {
                    session.follow(&url).await;
                }
                let _ = out.send(json!({
                    "type": "event", "session": session.id, "event": "nav",
                    "url": url, "title": title, "internal": internal,
                }));
            }
            _ => {}
        }
    }
    // the browser's pipe closed: it exited
    if !session_id.is_empty() {
        let _ = out.send(json!({ "type": "ended", "session": session_id, "reason": "exited" }));
    }
}

/// The call tab's paused requests: its sign-in once as a POST with the key in its body, anything not http(s) failed,
/// the rest on to the proxy.
async fn call_loop(
    connection: Connection,
    page: String,
    mut events: mpsc::UnboundedReceiver<Value>,
    sign_in_url: String,
    key: String,
) {
    let mut key = Some(key);
    while let Some(event) = events.recv().await {
        if event.get("method").and_then(Value::as_str) != Some("Fetch.requestPaused") {
            continue;
        }
        let params = event.get("params").cloned().unwrap_or(Value::Null);
        let request_id = params.get("requestId").cloned().unwrap_or(Value::Null);
        let url = params.pointer("/request/url").and_then(Value::as_str).unwrap_or("");
        let resource_type = params.get("resourceType").and_then(Value::as_str).unwrap_or("");
        let sign_in = key.as_ref().map(|_| sign_in_url.as_str());
        let answer = match request_rule(url, resource_type, sign_in) {
            RequestRule::Continue => json!({ "requestId": request_id }),
            RequestRule::SignIn => {
                let body = format!("key={}", url_encode(&key.take().unwrap_or_default()));
                json!({ "requestId": request_id, "method": "POST",
                    "headers": [{ "name": "Content-Type", "value": "application/x-www-form-urlencoded" }],
                    "postData": base64::engine::general_purpose::STANDARD.encode(body) })
            }
            RequestRule::Fail(_) => {
                let _ = connection
                    .call(
                        Some(&page),
                        "Fetch.failRequest",
                        json!({ "requestId": request_id, "errorReason": "BlockedByClient" }),
                        CALL_WAIT,
                    )
                    .await;
                continue;
            }
        };
        if let Err(err) = connection
            .call(Some(&page), "Fetch.continueRequest", answer, CALL_WAIT)
            .await
        {
            tracing::debug!("presenter: a call tab request was not answered: {err}");
        }
    }
}

/// The browser's own events: a page the content tab opens (a popup, a target of `_blank`) is closed and its URL opened
/// in the content tab instead, once it has one.
async fn popup_loop(
    session: std::sync::Weak<Session>,
    mut events: mpsc::UnboundedReceiver<Value>,
    context: String,
    content: String,
) {
    let mut waiting: HashMap<String, tokio::time::Instant> = HashMap::new();
    while let Some(event) = events.recv().await {
        let method = event.get("method").and_then(Value::as_str).unwrap_or("");
        if method != "Target.targetCreated" && method != "Target.targetInfoChanged" {
            continue;
        }
        let Some(info) = event.pointer("/params/targetInfo") else {
            continue;
        };
        let field = |name: &str| info.get(name).and_then(Value::as_str).unwrap_or("").to_string();
        let id = field("targetId");
        if field("type") != "page" || id == content || field("browserContextId") != context {
            continue;
        }
        if method == "Target.targetCreated" {
            waiting.insert(id.clone(), tokio::time::Instant::now());
        }
        if !waiting.contains_key(&id) {
            continue;
        }
        let url = field("url");
        let Some(session) = session.upgrade() else {
            return;
        };
        if url.starts_with("http://") || url.starts_with("https://") {
            waiting.remove(&id);
            let _ = session
                .connection
                .call(None, "Target.closeTarget", json!({ "targetId": id }), CALL_WAIT)
                .await;
            let session = Arc::clone(&session);
            tokio::spawn(async move {
                if session.resolve(&url).is_ok() {
                    let _ = session.navigate(&url).await;
                }
            });
        } else if waiting
            .get(&id)
            .is_some_and(|since| since.elapsed() > Duration::from_secs(5))
        {
            waiting.remove(&id);
            let _ = session
                .connection
                .call(None, "Target.closeTarget", json!({ "targetId": id }), CALL_WAIT)
                .await;
        }
    }
}

/// `text` for a form body.
fn url_encode(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (byte as char).to_string(),
            other => format!("%{other:02X}"),
        })
        .collect()
}

fn text_of(value: &Value, name: &str) -> Result<String, Error> {
    value
        .get(name)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| Error::new(format!("the browser answered without {name}")))
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
