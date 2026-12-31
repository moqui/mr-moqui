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

//! A small synchronous Chrome DevTools Protocol client, for the browser of `moqui test-client` (`browser.rs`) and the
//! Gate 3 browser smoke (`tests/gate3_browser.rs`, through `tests/common/cdp.rs`): one Chromium with a temporary
//! profile, pages attached with flat sessions (in browser contexts of their own when asked, or more windows of the
//! same profile, [`Browser::open_tab`], one of them the current at a time), `Runtime.evaluate`, input events, and the
//! console errors, uncaught exceptions, log entries and failed responses the pages report. Each failure is an `Err`
//! with its text. It is not the PDF engine's client (`pdf/cdp.rs`, async) and does not use `chromiumoxide`.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use base64::Engine as _;
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use moqui_lib::sync::lock;
use serde_json::{json, Value};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{connect, Message, WebSocket};

use super::offline::{self, Roots};

/// How long the browser may take to start listening, and a command to answer.
const ANSWER_WAIT: Duration = Duration::from_secs(60);

/// The socket's read timeout, how long a read waits for a message that does not come.
const READ_WAIT: Duration = Duration::from_millis(200);

/// The events kept for the waits; the oldest go first.
const KEPT_EVENTS: usize = 5000;

/// What a page said while it ran: console errors and warnings, uncaught exceptions, log entries, responses of 400
/// and up and failed loads. `session` is the page's.
#[derive(Clone, Debug)]
pub struct Problem {
    /// `exception`, `console.error`, `console.assert`, `console.warning`, `log.error`, `log.warning`, `response` or
    /// `failed`.
    pub kind: String,
    pub text: String,
    pub session: String,
}

impl Problem {
    /// A warning, which is a problem only when asked for.
    #[must_use]
    pub fn is_warning(&self) -> bool {
        self.kind.ends_with(".warning") || self.kind.ends_with(".warn")
    }
}

/// How to start the browser.
#[derive(Clone, Debug)]
pub struct Launch {
    pub binary: PathBuf,
    /// A visible browser, for debugging.
    pub headed: bool,
    /// The window size, which is the viewport of a page with no override.
    pub window: (u32, u32),
    /// The profile's name starts with this, under the system's temporary directory.
    pub profile_prefix: String,
    /// More arguments, such as `--ignore-certificate-errors`.
    pub extra_args: Vec<String>,
}

pub struct Browser {
    child: Child,
    ws: WebSocket<MaybeTlsStream<TcpStream>>,
    session: String,
    /// The first page's session once another was opened.
    first: String,
    next_id: u64,
    events: Vec<Value>,
    problems: Vec<Problem>,
    /// The URLs of the requests in flight, by request id, for a failed load's problem.
    requests: HashMap<String, String>,
    /// The sessions with `Network` on, whose network log entries are left to their responses.
    network: HashSet<String>,
    profile: PathBuf,
    /// Set for an offline page's browser: Fetch pauses `https://moqui.test` and this answers.
    offline: Option<Offline>,
    /// `Fetch.requestPaused` events waiting for a fulfill, so a command can answer them without dropping its own reply.
    paused: VecDeque<Value>,
    /// Command replies that arrived while another command was in flight.
    responses: HashMap<u64, Value>,
    /// A fulfill is in `send`, so `send` does not start another.
    fulfilling: bool,
    /// `moquiPageCase` reports received while a page file runs, in order.
    page_cases: Vec<PageReport>,
    /// `problems.len()` when the current page test started.
    page_mark: usize,
    /// The page test that has started and not finished. A timeout names it.
    page_current: String,
    /// The sessions [`Browser::start_screencast`] records.
    screencasting: HashSet<String>,
    /// The screencast frames received and not yet taken ([`Browser::take_frames`]).
    frames: Vec<ScreencastFrame>,
    /// The ids of the frame acks sent, whose replies nobody waits for.
    acks: HashSet<u64>,
    /// The network traffic of each session a journey measures ([`Browser::measure_traffic`]).
    traffic: HashMap<String, Traffic>,
}

/// What a page's requests were since [`Browser::reset_traffic`]: a journey step's loading (docs/dev/JS-Test-Client.md,
/// "Journeys").
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Traffic {
    /// The requests started, by kind: `document`, `fetch`, `script`, `style`, `image`, `font`, `websocket` (a message
    /// sent), `other`. A redirect is a request of its own.
    pub kinds: BTreeMap<String, u64>,
    /// The bytes transferred, compressed, of the requests that finished.
    pub bytes: u64,
    /// The requests in flight, by request id: their URLs. An event stream is not counted, as it stays open.
    pub open: BTreeMap<String, String>,
    /// The sum of the `Server-Timing` durations of the responses, in milliseconds.
    pub server_ms: f64,
}

/// The kind a journey counts a request as, from the `type` of `Network.requestWillBeSent`.
fn request_kind(kind: &str) -> &'static str {
    match kind {
        "Document" => "document",
        "XHR" | "Fetch" => "fetch",
        "Script" => "script",
        "Stylesheet" => "style",
        "Image" => "image",
        "Font" => "font",
        _ => "other",
    }
}

/// The sum of the `dur=` values of a `Server-Timing` header.
pub fn server_timing_ms(header: &str) -> f64 {
    header
        .split(',')
        .flat_map(|metric| metric.split(';'))
        .filter_map(|part| part.trim().strip_prefix("dur="))
        .filter_map(|value| value.trim_matches('"').parse::<f64>().ok())
        .sum()
}

/// One `Page.screencastFrame`: the image of a page when it changed.
#[derive(Clone, Debug)]
pub struct ScreencastFrame {
    /// The page's session.
    pub session: String,
    /// The image, as the screencast's format (JPEG here).
    pub data: Vec<u8>,
    /// When the frame was drawn, Unix seconds (`metadata.timestamp`), when the browser gave it.
    pub timestamp: Option<f64>,
    /// When it was read, Unix seconds.
    pub received: f64,
}

/// One `test()` the page harness reported.
#[derive(Clone, Debug)]
pub(crate) struct PageReport {
    pub name: String,
    pub event: String,
    pub message: String,
    pub stack: String,
    pub kind: String,
    pub ms: f64,
    pub allow_problems: bool,
    pub problems: Vec<String>,
}

/// The files an offline browser serves, and the document `setContent` stored for [`offline::ORIGIN`]/`.
#[derive(Clone)]
struct Offline {
    roots: Roots,
    content: Option<Vec<u8>>,
}

impl Browser {
    /// Start the browser and attach its first page, the current one.
    ///
    /// # Errors
    ///
    /// Returns why the browser did not start or answer.
    pub fn launch(launch: &Launch) -> Result<Browser, String> {
        let mut browser = Self::start(launch)?;
        browser.session = browser.attach_page(None, false, false)?;
        Ok(browser)
    }

    /// Start the browser with no page attached: [`Browser::new_page`] attaches each.
    ///
    /// # Errors
    ///
    /// Returns why the browser did not start or answer.
    pub fn start(launch: &Launch) -> Result<Browser, String> {
        // a new directory of this user (0700, a random name, never one already there), so the DevTools address read
        // from it is the browser's, not a file another local user planted in the shared temp directory (SEC-DEV-84)
        let profile = moqui_lib::private_fs::new_dir_in(&std::env::temp_dir(), &launch.profile_prefix)
            .map_err(|err| format!("{}: {err}", std::env::temp_dir().display()))?;
        let mut args: Vec<String> = crate::chromium::launch_args()
            .iter()
            .filter(|arg| !launch.headed || !arg.starts_with("--headless"))
            .map(|arg| (*arg).to_string())
            .collect();
        args.extend(crate::chromium::PORT_ARGS.iter().map(|arg| (*arg).to_string()));
        args.extend(launch.extra_args.iter().cloned());
        args.push(format!("--window-size={},{}", launch.window.0, launch.window.1));
        args.push(format!("--user-data-dir={}", profile.display()));
        args.push("about:blank".to_string());
        let mut command = Command::new(&launch.binary);
        command
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        isolate_process_group(&mut command);
        let spawned = command.spawn();
        let child = match spawned {
            Ok(child) => child,
            Err(err) => {
                let _ = std::fs::remove_dir_all(&profile);
                return Err(format!("could not start {}: {err}", launch.binary.display()));
            }
        };
        lock(&OPEN).push(Open {
            pid: child.id(),
            profile: profile.clone(),
            watcher: watch(child.id(), &profile),
        });
        let mut guard = ChildGuard(Some(child), profile.clone());
        let child = guard.0.as_mut().ok_or("the browser did not start")?;
        let url = crate::chromium::devtools_url(&profile, child, Duration::from_secs(30)).map_err(|err| {
            if crate::chromium::userns_restricted() {
                format!(
                    "{err}; AppArmor limits unprivileged user namespaces here, so {} may need an AppArmor profile to \
                     start its sandbox (./moq help chromium-download)",
                    launch.binary.display()
                )
            } else {
                err.to_string()
            }
        })?;
        let (ws, _) = connect(url.as_str()).map_err(|err| format!("devtools socket {url}: {err}"))?;
        let child = guard.0.take().ok_or("the browser did not start")?;
        let mut browser = Browser {
            child,
            ws,
            session: String::new(),
            first: String::new(),
            next_id: 0,
            events: Vec::new(),
            problems: Vec::new(),
            requests: HashMap::new(),
            network: HashSet::new(),
            profile,
            offline: None,
            paused: VecDeque::new(),
            responses: HashMap::new(),
            fulfilling: false,
            page_cases: Vec::new(),
            page_mark: 0,
            page_current: String::new(),
            screencasting: HashSet::new(),
            frames: Vec::new(),
            acks: HashSet::new(),
            traffic: HashMap::new(),
        };
        browser.set_timeout(READ_WAIT)?;
        Ok(browser)
    }

    /// A browser context of its own (its own cookies and storage), for [`Browser::new_page`].
    ///
    /// # Errors
    ///
    /// Returns the browser's error.
    pub fn new_context(&mut self) -> Result<String, String> {
        let created = self.call_browser("Target.createBrowserContext", json!({"disposeOnDetach": true}))?;
        created["browserContextId"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| "Target.createBrowserContext answered without browserContextId".to_string())
    }

    /// A new page in `context` (or the default one), attached with its own session and made the current page. With
    /// `network`, its responses and failed loads are problems; `scripts` run in each new document before the page's own.
    /// The answer is the page's session.
    ///
    /// # Errors
    ///
    /// Returns the browser's error.
    pub fn new_page(&mut self, context: Option<&str>, network: bool, scripts: &[&str]) -> Result<String, String> {
        let session = self.attach_page(context, false, network)?;
        for script in scripts {
            self.send(
                "Page.addScriptToEvaluateOnNewDocument",
                json!({"source": script}),
                Some(&session),
            )?;
        }
        self.session = session.clone();
        Ok(session)
    }

    /// Close the page of `session` (none when it is empty), and its browser context when it had one of its own.
    pub fn close_page(&mut self, session: &str, context: Option<&str>) {
        let target = if session.is_empty() {
            Err(String::new())
        } else {
            self.send("Target.getTargetInfo", json!({}), Some(session))
        };
        if let Some(target_id) = target
            .ok()
            .and_then(|info| info["targetInfo"]["targetId"].as_str().map(str::to_string))
        {
            let _ = self.call_browser("Target.closeTarget", json!({"targetId": target_id}));
        }
        if let Some(context) = context {
            let _ = self.call_browser("Target.disposeBrowserContext", json!({"browserContextId": context}));
        }
        self.network.remove(session);
        self.traffic.remove(session);
        self.screencasting.remove(session);
        self.problems.retain(|problem| problem.session != session);
        if self.session == session {
            self.session.clear();
        }
    }

    /// A new page attached with its own session: in a window of its own when `window`, so each is visible (a page in a
    /// background tab is hidden).
    fn attach_page(&mut self, context: Option<&str>, window: bool, network: bool) -> Result<String, String> {
        let mut params = json!({"url": "about:blank", "newWindow": window});
        if let Some(context) = context {
            // a context of its own has no window yet, and Chrome opens a tab only in a window
            params["browserContextId"] = Value::String(context.to_string());
            params["newWindow"] = Value::Bool(true);
        }
        let target = self.call_browser("Target.createTarget", params)?;
        let target_id = target["targetId"]
            .as_str()
            .ok_or("Target.createTarget answered without targetId")?
            .to_string();
        let attached = self.call_browser("Target.attachToTarget", json!({"targetId": target_id, "flatten": true}))?;
        let session = attached["sessionId"]
            .as_str()
            .ok_or("Target.attachToTarget answered without sessionId")?
            .to_string();
        let mut domains = vec!["Runtime.enable", "Log.enable", "Page.enable"];
        if network {
            domains.push("Network.enable");
            self.network.insert(session.clone());
        }
        for domain in domains {
            self.send(domain, json!({}), Some(&session))?;
        }
        // Offline pages pause every request and fulfill moqui.test from disk. A page on a real server does not.
        if self.offline.is_some() {
            self.send(
                "Fetch.enable",
                json!({"patterns": [{"urlPattern": "*", "requestStage": "Request"}]}),
                Some(&session),
            )?;
        }
        Ok(session)
    }

    /// Serve later pages from `roots`. Call this before the first [`Browser::new_page`] of an offline spec.
    pub fn use_offline(&mut self, roots: Roots) {
        self.offline = Some(Offline { roots, content: None });
    }

    /// The document `setContent` serves for [`offline::ORIGIN`]/`.
    pub fn set_offline_content(&mut self, html: &str) {
        if let Some(offline) = &mut self.offline {
            offline.content = Some(html.as_bytes().to_vec());
        }
    }

    /// Whether this browser fulfills `moqui.test` itself.
    #[must_use]
    pub fn is_offline(&self) -> bool {
        self.offline.is_some()
    }

    /// Open another page (a second tab of the same profile, so the same sign-in, in a window of its own) and make it the
    /// current one. The answer names it for [`Browser::use_tab`]; the first page is [`Browser::first_tab`].
    ///
    /// # Errors
    ///
    /// Returns the browser's error.
    pub fn open_tab(&mut self) -> Result<String, String> {
        let first = self.session.clone();
        if self.first.is_empty() {
            self.first = first;
        }
        self.session = self.attach_page(None, true, false)?;
        Ok(self.session.clone())
    }

    /// The page [`Browser::launch`] opened.
    #[must_use]
    pub fn first_tab(&self) -> String {
        if self.first.is_empty() {
            self.session.clone()
        } else {
            self.first.clone()
        }
    }

    /// Make `tab` the page that the commands, the waits and the clicks go to.
    pub fn use_tab(&mut self, tab: &str) {
        self.session = tab.to_string();
    }

    /// The current page's session.
    #[must_use]
    pub fn current(&self) -> &str {
        &self.session
    }

    fn set_timeout(&mut self, timeout: Duration) -> Result<(), String> {
        if let MaybeTlsStream::Plain(stream) = self.ws.get_mut() {
            stream
                .set_read_timeout(Some(timeout))
                .map_err(|err| format!("devtools socket: {err}"))?;
        }
        Ok(())
    }

    fn call_browser(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.send(method, params, None)
    }

    /// A command to the current page.
    ///
    /// # Errors
    ///
    /// Returns the browser's error, or that it did not answer.
    pub fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let session = self.session.clone();
        self.send(method, params, Some(&session))
    }

    fn send(&mut self, method: &str, params: Value, session: Option<&str>) -> Result<Value, String> {
        self.send_for(method, params, session, ANSWER_WAIT)
    }

    /// [`Browser::send`] with its own deadline. The in-page runner waits for a whole file, which can be longer than
    /// [`ANSWER_WAIT`].
    fn send_for(
        &mut self,
        method: &str,
        params: Value,
        session: Option<&str>,
        timeout: Duration,
    ) -> Result<Value, String> {
        self.next_id += 1;
        let id = self.next_id;
        let mut message = json!({"id": id, "method": method, "params": params});
        if let Some(session) = session {
            message["sessionId"] = Value::String(session.to_string());
        }
        self.ws
            .send(Message::Text(message.to_string().into()))
            .map_err(|err| format!("{method}: devtools socket: {err}"))?;
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(message) = self.responses.remove(&id) {
                return Self::command_result(method, &message);
            }
            if !self.fulfilling {
                self.drain_paused()?;
            }
            if let Some(message) = self.responses.remove(&id) {
                return Self::command_result(method, &message);
            }
            if Instant::now() >= deadline {
                return Err(format!("no answer to {method} within {}s", timeout.as_secs_f64()));
            }
            let Some(message) = self.read()? else { continue };
            if message.get("method").is_some() {
                continue;
            }
            if message["id"].as_u64() == Some(id) {
                return Self::command_result(method, &message);
            }
            if let Some(other) = message["id"].as_u64() {
                if !self.acks.remove(&other) {
                    self.responses.insert(other, message);
                }
            }
        }
    }

    /// Fulfill the paused offline requests. A fulfill's own `send` does not enter here again.
    fn drain_paused(&mut self) -> Result<(), String> {
        if self.fulfilling || self.paused.is_empty() {
            return Ok(());
        }
        self.fulfilling = true;
        let mut result = Ok(());
        while result.is_ok() {
            let Some(event) = self.paused.pop_front() else {
                break;
            };
            result = self.fulfill_paused(&event);
        }
        self.fulfilling = false;
        result
    }

    /// Answer one `Fetch.requestPaused`. Anything but `moqui.test` continues to the network, which an offline page
    /// does not use. A 404 is a page problem, except the favicon the browser asks for on its own.
    fn fulfill_paused(&mut self, event: &Value) -> Result<(), String> {
        let params = &event["params"];
        let request_id = params["requestId"].as_str().unwrap_or("").to_string();
        let url = params["request"]["url"].as_str().unwrap_or("").to_string();
        let session = event["sessionId"].as_str().map(str::to_string);
        let Some(offline) = self.offline.clone() else {
            return self
                .send(
                    "Fetch.continueRequest",
                    json!({"requestId": request_id}),
                    session.as_deref(),
                )
                .map(|_| ());
        };
        if !url.starts_with(offline::ORIGIN) {
            return self
                .send(
                    "Fetch.continueRequest",
                    json!({"requestId": request_id}),
                    session.as_deref(),
                )
                .map(|_| ());
        }
        let served = offline::answer(&offline.roots, &url, offline.content.as_deref());
        if served.status >= 400 {
            self.problem(
                "response",
                format!("{} {}", served.status, url),
                session.as_deref().unwrap_or(""),
            );
        }
        let body = base64::engine::general_purpose::STANDARD.encode(&served.body);
        self.send(
            "Fetch.fulfillRequest",
            json!({
                "requestId": request_id,
                "responseCode": served.status,
                "responseHeaders": [{"name": "Content-Type", "value": served.content_type}],
                "body": body,
            }),
            session.as_deref(),
        )
        .map(|_| ())
    }

    /// One message, or `None` when nothing came within the read timeout or a signal ended the wait. Events are kept.
    fn read(&mut self) -> Result<Option<Value>, String> {
        match self.ws.read() {
            Ok(Message::Text(text)) => {
                let message: Value = serde_json::from_str(&text)
                    .map_err(|err| format!("devtools socket: a message did not read: {err}"))?;
                if message.get("method").is_some() {
                    self.record(&message);
                }
                Ok(Some(message))
            }
            Ok(_) => Ok(None),
            Err(tungstenite::Error::Io(err))
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut | std::io::ErrorKind::Interrupted
                ) =>
            {
                Ok(None)
            }
            Err(err) => Err(format!("devtools socket: {err}")),
        }
    }

    fn command_result(method: &str, message: &Value) -> Result<Value, String> {
        if let Some(error) = message.get("error") {
            return Err(format!("{method}: {error}"));
        }
        Ok(message["result"].clone())
    }

    fn problem(&mut self, kind: impl Into<String>, text: String, session: &str) {
        self.problems.push(Problem {
            kind: kind.into(),
            text,
            session: session.to_string(),
        });
    }

    fn record(&mut self, event: &Value) {
        let params = &event["params"];
        let session = event["sessionId"].as_str().unwrap_or("").to_string();
        let method = event["method"].as_str().unwrap_or("");
        if method == "Runtime.bindingCalled" && params["name"] == "moquiPageCase" {
            if let Some(payload) = params["payload"].as_str() {
                self.note_page_report(payload);
            }
            return;
        }
        if method == "Fetch.requestPaused" {
            self.paused.push_back(event.clone());
            return;
        }
        if method == "Page.screencastFrame" {
            self.screencast_frame(params, &session);
            return;
        }
        if let Some(traffic) = self.traffic.get_mut(&session) {
            note_traffic(traffic, method, params);
        }
        match method {
            "Runtime.exceptionThrown" => {
                let details = &params["exceptionDetails"];
                let text = details["exception"]["description"]
                    .as_str()
                    .or_else(|| details["text"].as_str())
                    .unwrap_or("")
                    .to_string();
                let at = format!("{text} at {}:{}", details["url"], details["lineNumber"]);
                self.problem("exception", at, &session);
            }
            "Runtime.consoleAPICalled" => {
                let kind = params["type"].as_str().unwrap_or("");
                if matches!(kind, "error" | "assert" | "warning" | "warn") {
                    let text = params["args"]
                        .as_array()
                        .map(|args| {
                            args.iter()
                                .map(|arg| {
                                    arg["value"]
                                        .as_str()
                                        .map(str::to_string)
                                        .or_else(|| arg["description"].as_str().map(str::to_string))
                                        .unwrap_or_else(|| arg["value"].to_string())
                                })
                                .collect::<Vec<_>>()
                                .join(" ")
                        })
                        .unwrap_or_default();
                    self.problem(format!("console.{kind}"), text, &session);
                }
            }
            "Log.entryAdded" => {
                let entry = &params["entry"];
                let level = entry["level"].as_str().unwrap_or("");
                // a page with Network on reports its responses and failed loads from there
                let from_network = entry["source"] == "network" && self.network.contains(&session);
                if matches!(level, "error" | "warning") && !from_network {
                    let text = format!(
                        "{} {}",
                        entry["text"].as_str().unwrap_or(""),
                        entry["url"].as_str().unwrap_or("")
                    );
                    self.problem(format!("log.{level}"), text, &session);
                }
            }
            "Network.requestWillBeSent" => {
                if let (Some(id), Some(url)) = (params["requestId"].as_str(), params["request"]["url"].as_str()) {
                    if self.requests.len() > 10_000 {
                        self.requests.clear();
                    }
                    self.requests.insert(id.to_string(), url.to_string());
                }
                return;
            }
            "Network.responseReceived" => {
                let response = &params["response"];
                let status = response["status"].as_u64().unwrap_or(0);
                if status >= 400 {
                    let text = format!(
                        "{status} {} {}",
                        response["statusText"].as_str().unwrap_or(""),
                        response["url"].as_str().unwrap_or("")
                    );
                    self.problem("response", text.replace("  ", " "), &session);
                }
                // a document's answer is kept for its navigation's status
                if params["type"] != "Document" {
                    return;
                }
            }
            "Network.loadingFinished" => {
                if let Some(id) = params["requestId"].as_str() {
                    self.requests.remove(id);
                }
                return;
            }
            "Network.loadingFailed" => {
                let url = params["requestId"]
                    .as_str()
                    .and_then(|id| self.requests.remove(id))
                    .unwrap_or_default();
                if params["canceled"] != true {
                    let text = format!("{} {url}", params["errorText"].as_str().unwrap_or("failed"));
                    self.problem("failed", text, &session);
                }
                return;
            }
            other if other.starts_with("Network.") => return,
            _ => {}
        }
        if self.events.len() >= KEPT_EVENTS {
            self.events.drain(..KEPT_EVENTS / 2);
        }
        self.events.push(event.clone());
    }

    /// Count the network traffic of `session` from now on, for a journey: its requests, bytes and the requests in
    /// flight. The page needs `Network` on, as every page of a server has.
    pub fn measure_traffic(&mut self, session: &str) {
        self.traffic.entry(session.to_string()).or_default();
    }

    /// Start the count of `session` again: a journey step begins. The requests in flight stay in flight.
    pub fn reset_traffic(&mut self, session: &str) {
        if let Some(traffic) = self.traffic.get_mut(session) {
            let open = std::mem::take(&mut traffic.open);
            *traffic = Traffic {
                open,
                ..Traffic::default()
            };
        }
    }

    /// The traffic of `session` since [`Browser::reset_traffic`].
    #[must_use]
    pub fn traffic_of(&self, session: &str) -> Traffic {
        self.traffic.get(session).cloned().unwrap_or_default()
    }

    /// The accessibility tree of the current page, every node (CDP `Accessibility.getFullAXTree`), as the
    /// browser gives it. It is read beside [`Browser::call`], on the same session.
    ///
    /// # Errors
    ///
    /// Returns the browser's error.
    pub fn full_ax_tree(&mut self) -> Result<Value, String> {
        match self.call("Accessibility.getFullAXTree", json!({})) {
            Ok(tree) => Ok(tree),
            // a browser that answers only once the domain is on
            Err(_) => {
                self.call("Accessibility.enable", json!({}))?;
                self.call("Accessibility.getFullAXTree", json!({}))
            }
        }
    }

    /// Record the page of `session` with the CDP screencast: a JPEG frame each time it changes, kept until
    /// [`Browser::take_frames`]. Each frame is acknowledged as it is read, so the browser sends the next.
    ///
    /// # Errors
    ///
    /// Returns the browser's error.
    pub fn start_screencast(&mut self, session: &str) -> Result<(), String> {
        self.send(
            "Page.startScreencast",
            json!({"format": "jpeg", "quality": 80, "everyNthFrame": 1}),
            Some(session),
        )?;
        self.screencasting.insert(session.to_string());
        Ok(())
    }

    /// Stop recording the page of `session`, when it is recorded.
    pub fn stop_screencast(&mut self, session: &str) {
        if self.screencasting.remove(session) {
            let _ = self.send("Page.stopScreencast", json!({}), Some(session));
        }
    }

    /// The sessions recorded.
    #[must_use]
    pub fn screencasting(&self) -> Vec<String> {
        self.screencasting.iter().cloned().collect()
    }

    /// The frames received since the last call, in the order read.
    pub fn take_frames(&mut self) -> Vec<ScreencastFrame> {
        std::mem::take(&mut self.frames)
    }

    /// Keep a `Page.screencastFrame` and acknowledge it. The ack is sent without waiting for its reply, which is
    /// dropped when it comes.
    fn screencast_frame(&mut self, params: &Value, session: &str) {
        if let Some(id) = params["sessionId"].as_u64() {
            self.next_id += 1;
            let ack_id = self.next_id;
            let ack = json!({"id": ack_id, "method": "Page.screencastFrameAck", "params": {"sessionId": id},
                "sessionId": session});
            if self.acks.len() > 10_000 {
                self.acks.clear();
            }
            self.acks.insert(ack_id);
            if let Err(err) = self.ws.send(Message::Text(ack.to_string().into())) {
                tracing::error!("the screencast frame ack of page {session}: {err}");
            }
        }
        if !self.screencasting.contains(session) {
            return;
        }
        let data = match base64::engine::general_purpose::STANDARD.decode(params["data"].as_str().unwrap_or("")) {
            Ok(data) => data,
            Err(err) => {
                tracing::error!("a screencast frame of page {session} did not decode: {err}");
                return;
            }
        };
        let received = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |since| since.as_secs_f64());
        self.frames.push(ScreencastFrame {
            session: session.to_string(),
            data,
            timestamp: params["metadata"]["timestamp"].as_f64(),
            received,
        });
    }

    /// Read events for `duration`, and no longer: each read waits at most what is left of it, not [`READ_WAIT`].
    ///
    /// # Errors
    ///
    /// Returns an error when the socket fails.
    pub fn pump(&mut self, duration: Duration) -> Result<(), String> {
        let deadline = Instant::now() + duration;
        let mut read = Ok(());
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            if let Err(err) = self.drain_paused() {
                read = Err(err);
                break;
            }
            if let Err(err) = self.set_timeout(left.min(READ_WAIT).max(Duration::from_millis(1))) {
                read = Err(err);
                break;
            }
            if let Err(err) = self.read() {
                read = Err(err);
                break;
            }
        }
        self.set_timeout(READ_WAIT)?;
        read
    }

    /// Go to `url` and wait for its load event; the navigation's loader id, which is the request id of its document.
    ///
    /// # Errors
    ///
    /// Returns the navigation's error, or that the load event did not come within `timeout`.
    pub fn navigate_within(&mut self, url: &str, timeout: Duration) -> Result<String, String> {
        self.events.clear();
        let result = self.call("Page.navigate", json!({"url": url}))?;
        if let Some(error) = result.get("errorText") {
            return Err(format!("navigate {url}: {error}"));
        }
        self.wait_event("Page.loadEventFired", timeout)?;
        Ok(result["loaderId"].as_str().unwrap_or("").to_string())
    }

    /// Go to `url` and wait for its load event, for up to 60 seconds.
    ///
    /// # Errors
    ///
    /// As [`Browser::navigate_within`].
    pub fn navigate(&mut self, url: &str) -> Result<(), String> {
        self.navigate_within(url, ANSWER_WAIT).map(|_| ())
    }

    /// The status, URL and response headers of the document `loader` (a navigation's loader id) answered with, once its
    /// response came. The headers are an object of their names in lower case, each value as the browser gives it (the
    /// values of a repeated header joined by a line break).
    #[must_use]
    pub fn document_status(&self, loader: &str) -> Option<(u64, String, Value)> {
        self.events.iter().rev().find_map(|event| {
            let params = &event["params"];
            (event["method"] == "Network.responseReceived"
                && event["sessionId"] == self.session.as_str()
                && params["requestId"] == loader)
                .then(|| {
                    (
                        params["response"]["status"].as_u64().unwrap_or(0),
                        params["response"]["url"].as_str().unwrap_or("").to_string(),
                        lower_case_headers(&params["response"]["headers"]),
                    )
                })
        })
    }

    /// Load the current page again and wait for its load event.
    ///
    /// # Errors
    ///
    /// Returns that the load event did not come.
    pub fn reload(&mut self) -> Result<(), String> {
        self.events.clear();
        self.call("Page.reload", json!({}))?;
        self.wait_event("Page.loadEventFired", ANSWER_WAIT)
    }

    /// Whether an event of the current page named `method` came after the last [`Browser::navigate`] or
    /// [`Browser::clear_events`].
    #[must_use]
    pub fn has_event(&self, method: &str) -> bool {
        self.events.iter().any(|event| {
            event["method"] == method
                && event["sessionId"]
                    .as_str()
                    .is_none_or(|session| session == self.session)
        })
    }

    /// Wait for an event of the current page named `method` that came after the last [`Browser::navigate`] or
    /// [`Browser::clear_events`].
    ///
    /// # Errors
    ///
    /// Returns that it did not come within `timeout`.
    pub fn wait_event(&mut self, method: &str, timeout: Duration) -> Result<(), String> {
        let deadline = Instant::now() + timeout;
        loop {
            if self.has_event(method) {
                return Ok(());
            }
            self.drain_paused()?;
            if self.has_event(method) {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(format!("no {method} within {timeout:?}"));
            }
            self.read()?;
        }
    }

    pub fn clear_events(&mut self) {
        self.events.clear();
    }

    /// Drop page-test reports from an earlier file.
    pub(crate) fn clear_page_cases(&mut self) {
        self.page_cases.clear();
        self.page_mark = self.problems.len();
        self.page_current.clear();
    }

    /// The reports so far, and the name of a test that started and did not finish.
    pub(crate) fn take_page_cases(&mut self) -> (Vec<PageReport>, Option<String>) {
        let cases = std::mem::take(&mut self.page_cases);
        let current = std::mem::take(&mut self.page_current);
        let hung = if current.is_empty() { None } else { Some(current) };
        (cases, hung)
    }

    fn note_page_report(&mut self, payload: &str) {
        let Ok(value) = serde_json::from_str::<Value>(payload) else {
            return;
        };
        let event = value["event"].as_str().unwrap_or("");
        if event == "start" {
            self.page_mark = self.problems.len();
            self.page_current = value["name"].as_str().unwrap_or("").to_string();
            return;
        }
        if event != "pass" && event != "fail" {
            return;
        }
        // take_problems and closing a page drop problems, so the mark may be past the end
        let problems = self
            .problems
            .get(self.page_mark..)
            .unwrap_or_default()
            .iter()
            .map(|problem| format!("{}: {}", problem.kind, problem.text))
            .collect();
        self.page_current.clear();
        self.page_cases.push(PageReport {
            name: value["name"].as_str().unwrap_or("").to_string(),
            event: event.to_string(),
            message: value["message"].as_str().unwrap_or("").to_string(),
            stack: value["stack"].as_str().unwrap_or("").to_string(),
            kind: value["kind"].as_str().unwrap_or("").to_string(),
            ms: value["ms"].as_f64().unwrap_or(0.0),
            allow_problems: value["allowProblems"] == true,
            problems,
        });
    }

    /// The value of a JavaScript expression in the page, after its promise settles. An exception is an `Err` with its
    /// text, and so is a browser error.
    ///
    /// # Errors
    ///
    /// Returns the exception's text or the browser's error.
    pub fn try_eval(&mut self, expression: &str) -> Result<Value, String> {
        self.try_eval_for(expression, ANSWER_WAIT)
    }

    /// [`Browser::try_eval`] that waits up to `timeout` for the promise.
    ///
    /// # Errors
    ///
    /// Returns the exception's text, or that the browser did not answer in time.
    pub fn try_eval_for(&mut self, expression: &str, timeout: Duration) -> Result<Value, String> {
        let session = self.session.clone();
        let result = self.send_for(
            "Runtime.evaluate",
            json!({"expression": expression, "returnByValue": true, "awaitPromise": true, "userGesture": true}),
            Some(&session),
            timeout,
        )?;
        if let Some(details) = result.get("exceptionDetails") {
            let text = details["exception"]["description"]
                .as_str()
                .or_else(|| details["text"].as_str())
                .unwrap_or("exception")
                .to_string();
            return Err(text);
        }
        Ok(result["result"]["value"].clone())
    }

    /// [`Browser::try_eval`] with the expression in the error.
    ///
    /// # Errors
    ///
    /// Returns the expression and its exception's text.
    pub fn eval(&mut self, expression: &str) -> Result<Value, String> {
        self.try_eval(expression).map_err(|err| format!("{expression}: {err}"))
    }

    /// Poll `expression` until it is truthy. The failure names `what`, the last value, the problems and the page text.
    ///
    /// # Errors
    ///
    /// Returns that it was not true within `timeout`.
    pub fn wait_for(&mut self, what: &str, expression: &str, timeout: Duration) -> Result<Value, String> {
        let deadline = Instant::now() + timeout;
        let mut last;
        loop {
            match self.try_eval(expression) {
                Ok(value) if truthy(&value) => return Ok(value),
                Ok(value) => last = value,
                Err(err) => last = Value::String(err),
            }
            if Instant::now() >= deadline {
                let text = self
                    .try_eval("document.body ? document.body.innerText.slice(0, 3000) : ''")
                    .unwrap_or_default();
                let session = self.session.clone();
                let problems: Vec<&Problem> = self.problems.iter().filter(|p| p.session == session).collect();
                return Err(format!(
                    "{what}: not true within {timeout:?} (last {last}); problems {problems:?}\npage text: {text}"
                ));
            }
            self.pump(Duration::from_millis(100))?;
        }
    }

    /// A left click at `(x, y)` of the viewport: the mouse moves there, presses and releases, as a user's click.
    ///
    /// # Errors
    ///
    /// Returns the browser's error.
    pub fn click_at(&mut self, x: f64, y: f64) -> Result<(), String> {
        for kind in ["mouseMoved", "mousePressed", "mouseReleased"] {
            self.call(
                "Input.dispatchMouseEvent",
                json!({"type": kind, "x": x, "y": y, "button": "left", "buttons": if kind == "mousePressed" { 1 } else { 0 }, "clickCount": 1}),
            )?;
        }
        Ok(())
    }

    /// The mouse to `(x, y)` with no button down.
    ///
    /// # Errors
    ///
    /// Returns the browser's error.
    pub fn hover_at(&mut self, x: f64, y: f64) -> Result<(), String> {
        self.call(
            "Input.dispatchMouseEvent",
            json!({"type": "mouseMoved", "x": x, "y": y, "button": "none", "buttons": 0}),
        )
        .map(|_| ())
    }

    /// A mouse click at the middle of the element `element` (an expression), after it is scrolled into view, as a user's click:
    /// Quasar opens menus and popups on pointer events that `element.click()` does not send.
    ///
    /// # Errors
    ///
    /// Returns that the element was not there with a box within 20 seconds, or the browser's error.
    pub fn click(&mut self, what: &str, element: &str) -> Result<(), String> {
        let rect = self.wait_for(
            what,
            &format!(
                "(() => {{ const el = ({element}); if (!el) return null; el.scrollIntoView({{block: 'center'}}); const r = el.getBoundingClientRect(); \
                 return r.width > 0 && r.height > 0 ? [r.left + r.width / 2, r.top + r.height / 2] : null; }})()"
            ),
            Duration::from_secs(20),
        )?;
        let (x, y) = (rect[0].as_f64().unwrap_or(0.0), rect[1].as_f64().unwrap_or(0.0));
        self.click_at(x, y)?;
        self.pump(Duration::from_millis(150))
    }

    /// Type text into the focused element.
    ///
    /// # Errors
    ///
    /// Returns the browser's error.
    pub fn type_text(&mut self, text: &str) -> Result<(), String> {
        self.call("Input.insertText", json!({"text": text}))?;
        self.pump(Duration::from_millis(100))
    }

    /// Type `text` as key events, one character at a time. `fill` stays on [`Browser::type_text`], which inserts the
    /// text without keys.
    ///
    /// # Errors
    ///
    /// Returns the browser's error.
    pub fn type_keys(&mut self, text: &str) -> Result<(), String> {
        for ch in text.chars() {
            self.press_chord(&ch.to_string())?;
        }
        self.pump(Duration::from_millis(50))
    }

    /// Press a key such as `Enter` or `Escape` on the focused element.
    ///
    /// # Errors
    ///
    /// Returns the browser's error.
    pub fn press(&mut self, key: &str) -> Result<(), String> {
        for kind in ["keyDown", "keyUp"] {
            self.call(
                "Input.dispatchKeyEvent",
                json!({"type": kind, "key": key, "code": key, "windowsVirtualKeyCode": match key { "Enter" => 13, "Escape" => 27, _ => 0 }}),
            )?;
        }
        self.pump(Duration::from_millis(150))
    }

    /// Press a key with its modifiers, as Playwright names them: `Enter`, `Tab`, `ArrowDown`, `a`, `Control+a`,
    /// `Shift+Tab`. A printable key with no Control, Alt or Meta types its text. The editing shortcuts are the machine's own
    /// ([`editing_shortcut`]), so a spec's `Control+A` selects all on a Mac too.
    ///
    /// # Errors
    ///
    /// Returns the browser's error.
    pub fn press_chord(&mut self, chord: &str) -> Result<(), String> {
        let parts: Vec<&str> = if chord == "+" {
            vec!["+"]
        } else {
            chord.split('+').filter(|part| !part.is_empty()).collect()
        };
        let Some((key, modifier_names)) = parts.split_last() else {
            return Err(format!("press: '{chord}' names no key"));
        };
        let mut modifiers = 0;
        for name in modifier_names {
            modifiers |= match *name {
                "Alt" => 1,
                "Control" | "Ctrl" => 2,
                "Meta" | "Command" => 4,
                "Shift" => 8,
                other => {
                    return Err(format!(
                        "press: {other} in '{chord}' is not Alt, Control, Meta or Shift"
                    ))
                }
            };
        }
        let shortcut = editing_shortcut(key, modifiers, cfg!(target_os = "macos"));
        if let Some((sent, _)) = shortcut {
            modifiers = sent;
        }
        let KeyCodes { key, code, key_code } = key_codes(key);
        let typed = key.chars().count() == 1 && modifiers & 7 == 0;
        let down = if typed { "keyDown" } else { "rawKeyDown" };
        let mut event =
            json!({"type": down, "key": key, "code": code, "windowsVirtualKeyCode": key_code, "modifiers": modifiers});
        if typed {
            event["text"] = Value::String(key.clone());
        } else if key == "Enter" {
            event["text"] = Value::String("\r".to_string());
            event["type"] = Value::String("keyDown".to_string());
        }
        if let Some((_, command)) = shortcut {
            event["commands"] = json!([command]);
        }
        self.call("Input.dispatchKeyEvent", event)?;
        self.call(
            "Input.dispatchKeyEvent",
            json!({"type": "keyUp", "key": key, "code": code, "windowsVirtualKeyCode": key_code, "modifiers": modifiers}),
        )?;
        Ok(())
    }

    /// The problems reported since the last call, and forget them.
    ///
    /// # Errors
    ///
    /// Returns an error when the socket fails.
    pub fn take_problems(&mut self) -> Result<Vec<Problem>, String> {
        self.pump(Duration::from_millis(300))?;
        Ok(std::mem::take(&mut self.problems))
    }

    /// The problems of the page of `session` so far, and forget them, with no wait.
    pub fn take_problems_of(&mut self, session: &str) -> Vec<Problem> {
        let (taken, kept): (Vec<Problem>, Vec<Problem>) = std::mem::take(&mut self.problems)
            .into_iter()
            .partition(|problem| problem.session == session);
        self.problems = kept;
        taken
    }

    /// The problems of the page of `session` so far, kept.
    #[must_use]
    pub fn problems_of(&self, session: &str) -> Vec<Problem> {
        self.problems
            .iter()
            .filter(|problem| problem.session == session)
            .cloned()
            .collect()
    }

    /// The profile directory, removed when the browser drops.
    #[must_use]
    pub fn profile(&self) -> &Path {
        &self.profile
    }
}

/// A key as `Input.dispatchKeyEvent` names it: the DOM key and code, and the Windows key code.
#[derive(Debug, PartialEq, Eq)]
struct KeyCodes {
    key: String,
    code: String,
    key_code: u32,
}

impl KeyCodes {
    fn new(key: impl Into<String>, code: impl Into<String>, key_code: u32) -> Self {
        Self {
            key: key.into(),
            code: code.into(),
            key_code,
        }
    }
}

const CONTROL: u32 = 2;
const META: u32 = 4;
const SHIFT: u32 = 8;

/// An editing shortcut as a Mac sends it: the modifiers, with Meta for Control, and the command to run, as Chrome runs none
/// there for a key event of the DevTools protocol by itself. None on other systems, where the key event is enough, and for
/// any other chord.
fn editing_shortcut(key: &str, modifiers: u32, is_mac: bool) -> Option<(u32, &'static str)> {
    let is_plain = modifiers == CONTROL || modifiers == META;
    let is_shifted = modifiers == CONTROL | SHIFT || modifiers == META | SHIFT;
    let command = match key.to_ascii_lowercase().as_str() {
        "a" if is_plain => "selectAll",
        "c" if is_plain => "copy",
        "x" if is_plain => "cut",
        "v" if is_plain => "paste",
        "z" if is_plain => "undo",
        "z" if is_shifted => "redo",
        _ => return None,
    };
    is_mac.then_some(((modifiers & SHIFT) | META, command))
}

/// The DOM key, code and Windows key code of a Playwright key name.
fn key_codes(key: &str) -> KeyCodes {
    let named = match key {
        "Enter" => Some(("Enter", 13)),
        "Escape" => Some(("Escape", 27)),
        "Tab" => Some(("Tab", 9)),
        "Backspace" => Some(("Backspace", 8)),
        "Delete" => Some(("Delete", 46)),
        "ArrowUp" => Some(("ArrowUp", 38)),
        "ArrowDown" => Some(("ArrowDown", 40)),
        "ArrowLeft" => Some(("ArrowLeft", 37)),
        "ArrowRight" => Some(("ArrowRight", 39)),
        "Home" => Some(("Home", 36)),
        "End" => Some(("End", 35)),
        "PageUp" => Some(("PageUp", 33)),
        "PageDown" => Some(("PageDown", 34)),
        "Space" | " " => return KeyCodes::new(" ", "Space", 32),
        _ => None,
    };
    if let Some((code, key_code)) = named {
        return KeyCodes::new(key, code, key_code);
    }
    let mut chars = key.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c.is_ascii_alphabetic() => KeyCodes::new(
            key,
            format!("Key{}", c.to_ascii_uppercase()),
            u32::from(c.to_ascii_uppercase()),
        ),
        (Some(c), None) if c.is_ascii_digit() => KeyCodes::new(key, format!("Digit{c}"), u32::from(c)),
        _ => KeyCodes::new(key, key, 0),
    }
}

impl Drop for Browser {
    /// Ask the browser to close, so it stops its helper processes, then kill what is left of its process group and remove the profile,
    /// which a helper may still be writing to for a moment.
    fn drop(&mut self) {
        self.next_id += 1;
        let close = json!({"id": self.next_id, "method": "Browser.close", "params": {}});
        let _ = self.ws.send(Message::Text(close.to_string().into()));
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && matches!(self.child.try_wait(), Ok(None)) {
            std::thread::sleep(Duration::from_millis(50));
        }
        kill_group(&mut self.child);
        remove_profile(&self.profile);
    }
}

/// Put the browser in its own process group so its renderer and GPU children die with it.
fn isolate_process_group(command: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        // CREATE_NEW_PROCESS_GROUP. `taskkill /T` then reaches the renderer and GPU processes.
        command.creation_flags(0x0000_0200);
    }
}

/// A browser that runs: its process (and group), its profile, and what ends it with this process ([`watch`]).
struct Open {
    pid: u32,
    profile: PathBuf,
    watcher: Option<Child>,
}

/// The browsers that run, for [`kill_open`].
static OPEN: Mutex<Vec<Open>> = Mutex::new(Vec::new());

/// A process that kills the browser `pid` with its group and removes `profile` once this one is gone, however it ended: a
/// SIGKILL reaches neither a drop nor a signal handler, and the browser is in a group of its own. It is a shell that reads
/// a pipe whose other end only this process holds, in a group of its own too, so a signal to this one's leaves it. None on
/// Windows and where there is no `sh`: there only a run that ends by itself or by a signal it catches takes its browser.
fn watch(pid: u32, profile: &Path) -> Option<Child> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        let started = Command::new("sh")
            .args([
                "-c",
                // a helper may still be writing to the profile for a moment
                // the shell's own kill (dash's takes no `--` there), which reads a negative pid as a group, as procps-ng 4.0.4's
                // `kill` program may not
                "read -r _; kill -KILL \"-$1\"; for _ in 1 2 3 4 5; do rm -rf -- \"$2\" && break; sleep 1; done",
                "moqui-browser-watch",
                &pid.to_string(),
            ])
            .arg(profile)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn();
        match started {
            Ok(watcher) => Some(watcher),
            Err(err) => {
                tracing::warn!("The browser is not watched, so it stays when this process is killed: {err}");
                None
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (pid, profile);
        None
    }
}

/// End a watcher whose browser is gone.
fn end_watcher(watcher: Option<Child>) {
    if let Some(mut watcher) = watcher {
        // killed before its pipe closes, which would make it act
        let _ = watcher.kill();
        let _ = watcher.wait();
    }
}

/// Kill the browsers of this process and remove their profiles: a signal ends the process with no drop, and a browser is
/// in a group of its own.
pub(super) fn kill_open() {
    let open = std::mem::take(&mut *lock(&OPEN));
    for browser in open {
        kill_process_group(browser.pid);
        end_watcher(browser.watcher);
        remove_profile(&browser.profile);
    }
}

fn kill_process_group(pid: u32) {
    #[cfg(unix)]
    {
        // by kill(2): procps-ng 4.0.4's `kill` before Debian's 4.0.4-8 (Ubuntu 24.04's) misreads a negative pid as an
        // option and may signal every process of the user (procps-ng commit bfbaf43a)
        if let Some(pid) = i32::try_from(pid).ok().and_then(rustix::process::Pid::from_raw) {
            let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
        }
    }
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/F", "/T", "/PID", &pid.to_string()])
            .stderr(Stdio::null())
            .status();
    }
}

fn kill_group(child: &mut Child) {
    let pid = child.id();
    kill_process_group(pid);
    // before the browser is waited for, which frees its process id
    let opened = {
        let mut open = lock(&OPEN);
        open.iter()
            .position(|browser| browser.pid == pid)
            .map(|at| open.swap_remove(at))
    };
    end_watcher(opened.and_then(|browser| browser.watcher));
    let _ = child.kill();
    let _ = child.wait();
}

fn remove_profile(profile: &Path) {
    for _ in 0..20 {
        if std::fs::remove_dir_all(profile).is_ok() || !profile.exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// JavaScript's truthiness of a value the page answered.
#[must_use]
pub fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64().is_some_and(|n| n != 0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// Count one network event of a measured page into `traffic`.
fn note_traffic(traffic: &mut Traffic, method: &str, params: &Value) {
    let id = params["requestId"].as_str().unwrap_or("").to_string();
    match method {
        "Network.requestWillBeSent" => {
            let url = params["request"]["url"].as_str().unwrap_or("");
            if url.starts_with("data:") || url.starts_with("blob:") {
                return;
            }
            let kind = params["type"].as_str().unwrap_or("");
            *traffic.kinds.entry(request_kind(kind).to_string()).or_insert(0) += 1;
            if kind != "EventSource" {
                traffic.open.insert(id, url.to_string());
            }
        }
        "Network.responseReceived" => {
            let headers = lower_case_headers(&params["response"]["headers"]);
            if let Some(timing) = headers["server-timing"].as_str() {
                traffic.server_ms += server_timing_ms(timing);
            }
        }
        "Network.loadingFinished" => {
            if traffic.open.remove(&id).is_some() {
                traffic.bytes += params["encodedDataLength"].as_f64().unwrap_or(0.0).max(0.0) as u64;
            }
        }
        "Network.loadingFailed" => {
            traffic.open.remove(&id);
        }
        "Network.webSocketFrameSent" => *traffic.kinds.entry("websocket".to_string()).or_insert(0) += 1,
        _ => {}
    }
}

/// A response's headers as `Network.responseReceived` gives them, with their names in lower case: an object of text
/// values (the browser joins a repeated header's values with a line break, and two names that are one in lower case are
/// joined so too), any other value an empty object.
fn lower_case_headers(headers: &Value) -> Value {
    let Some(map) = headers.as_object() else {
        return json!({});
    };
    let mut out = serde_json::Map::new();
    for (name, value) in map {
        let text = value.as_str().map_or_else(|| value.to_string(), str::to_string);
        let lower = name.to_ascii_lowercase();
        match out.get_mut(&lower) {
            Some(Value::String(before)) => {
                before.push('\n');
                before.push_str(&text);
            }
            _ => {
                out.insert(lower, Value::String(text));
            }
        }
    }
    Value::Object(out)
}

/// Kills the browser and removes its profile when the launch stops before the `Browser` owns it.
struct ChildGuard(Option<Child>, PathBuf);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(child) = self.0.as_mut() {
            kill_group(child);
            remove_profile(&self.1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{editing_shortcut, key_codes, lower_case_headers, KeyCodes, CONTROL, META, SHIFT};
    use serde_json::json;

    #[test]
    fn an_editing_shortcut_of_a_spec_is_the_machines_own() {
        for (key, modifiers, on_mac) in [
            ("A", CONTROL, Some((META, "selectAll"))),
            ("a", META, Some((META, "selectAll"))),
            ("c", CONTROL, Some((META, "copy"))),
            ("X", META, Some((META, "cut"))),
            ("v", CONTROL, Some((META, "paste"))),
            ("z", CONTROL, Some((META, "undo"))),
            ("z", CONTROL | SHIFT, Some((META | SHIFT, "redo"))),
            // a page's own shortcuts, and keys that are typed
            ("k", CONTROL, None),
            ("a", CONTROL | SHIFT, None),
            ("a", CONTROL | META, None),
            ("a", 0, None),
        ] {
            assert_eq!(editing_shortcut(key, modifiers, true), on_mac, "{key} with {modifiers}");
            assert_eq!(editing_shortcut(key, modifiers, false), None, "{key} with {modifiers}");
        }
    }

    #[test]
    fn response_headers_are_named_in_lower_case() {
        let headers =
            lower_case_headers(&json!({"Referrer-Policy": "strict-origin", "cache-control": "no-store", "X-Count": 2}));
        assert_eq!(
            headers,
            json!({"referrer-policy": "strict-origin", "cache-control": "no-store", "x-count": "2"})
        );
        assert_eq!(lower_case_headers(&json!(null)), json!({}));
        // two names that are one in lower case: both values, joined with a line break
        let joined = lower_case_headers(&json!({"Set-Cookie": "a=1", "set-cookie": "b=2"}));
        let text = joined["set-cookie"].as_str().unwrap_or_default();
        assert!(text == "a=1\nb=2" || text == "b=2\na=1", "{text}");
    }

    /// What a killed run leaves: its end of the watcher's pipe closed, and nothing else done.
    #[cfg(unix)]
    #[test]
    fn a_browser_whose_run_was_killed_is_killed_with_its_group_and_its_profile() {
        use std::process::{Command, Stdio};
        use std::time::{Duration, Instant};
        let profile = std::env::temp_dir().join(format!("moqui-watch-test-{}", std::process::id()));
        std::fs::create_dir_all(profile.join("Default")).expect("profile");
        // a stand-in: a process of a group of its own that has a child
        let mut command = Command::new("sh");
        command.args(["-c", "sleep 60 & echo $!; wait"]).stdout(Stdio::piped());
        super::isolate_process_group(&mut command);
        let mut browser = command.spawn().expect("sh");
        let mut helper = String::new();
        std::io::BufRead::read_line(
            &mut std::io::BufReader::new(browser.stdout.take().expect("its output")),
            &mut helper,
        )
        .expect("the helper's id");
        let mut watcher = super::watch(browser.id(), &profile).expect("a watcher");
        std::thread::sleep(Duration::from_millis(100));
        assert!(
            browser.try_wait().expect("asked").is_none() && watcher.try_wait().expect("asked").is_none(),
            "it ended while its run goes on"
        );

        drop(watcher.stdin.take());
        let deadline = Instant::now() + Duration::from_secs(10);
        let helper_runs = || {
            Command::new("kill")
                .args(["-0", helper.trim()])
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|status| status.success())
        };
        while Instant::now() < deadline
            && (browser.try_wait().expect("asked").is_none() || helper_runs() || profile.exists())
        {
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = watcher.wait();
        assert!(browser.try_wait().expect("asked").is_some(), "the browser runs on");
        assert!(!helper_runs(), "its helper runs on");
        assert!(!profile.exists(), "its profile stays");
    }

    #[test]
    fn keys_have_their_codes() {
        assert_eq!(key_codes("Enter"), KeyCodes::new("Enter", "Enter", 13));
        assert_eq!(key_codes("a"), KeyCodes::new("a", "KeyA", 65));
        assert_eq!(key_codes("7"), KeyCodes::new("7", "Digit7", 55));
        assert_eq!(key_codes("Space"), KeyCodes::new(" ", "Space", 32));
    }

    /// A page at https://moqui.test with no server: the webroot stylesheet and a repo file, and a parent path is not
    /// served. Skips when no Chromium is installed.
    #[test]
    fn an_offline_page_loads_a_stylesheet_and_a_repo_file() {
        let runtime = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime");
        let binary = match crate::chromium::find_test_browser(Some(&runtime), "") {
            Ok(path) => path,
            Err(reason) => {
                eprintln!("skipping the offline page: {reason}");
                return;
            }
        };
        let mut browser = super::Browser::start(&super::Launch {
            binary,
            headed: false,
            window: (800, 600),
            profile_prefix: "moqui-offline-page".to_string(),
            extra_args: Vec::new(),
        })
        .expect("browser");
        browser.use_offline(super::super::offline::Roots::from_runtime(&runtime));
        browser.new_page(None, true, &[]).expect("page");
        browser.set_offline_content(
            r#"<!doctype html><html><head><link rel="stylesheet" href="/css/moqui-html.css"></head>
            <body><p id="t">Hi</p><script>
            fetch("/files/crates/moqui-lib/testdata/format-vectors.json").then(r => r.text().then(t => { document.body.dataset.got = r.status + " " + t.slice(0, 1); }));
            fetch("/files/../Cargo.toml").then(r => { document.body.dataset.dot = String(r.status); });
            </script></body></html>"#,
        );
        browser
            .navigate_within(&super::super::offline::url("/"), std::time::Duration::from_secs(20))
            .expect("navigate");
        let got = browser
            .wait_for(
                "the vectors",
                "document.body && document.body.dataset.got || ''",
                std::time::Duration::from_secs(10),
            )
            .expect("fetch");
        assert_eq!(got.as_str(), Some("200 ["), "{got}");
        let dot = browser.eval("document.body.dataset.dot").expect("the parent path");
        assert_eq!(dot.as_str(), Some("404"));
        let rules = browser
            .eval("document.styleSheets[0] && document.styleSheets[0].cssRules.length")
            .expect("css");
        let count = rules.as_u64().or_else(|| rules.as_f64().map(|n| n as u64)).unwrap_or(0);
        assert!(count > 0, "stylesheet rules: {rules}");
    }
}
