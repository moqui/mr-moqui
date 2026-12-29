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

//! The `browser` of a client spec (plans/archive/ClientTestHarness.md 5.5): headless Chromium over [`cdp`], one per spec file,
//! started on the first `newPage` and stopped after the spec, with a browser context per page so each has its own
//! cookies; a user signs in through `/Login` once a spec, and the user's later pages are given those cookies. Pages
//! navigate and settle; locators wait for their element to be attached, visible, enabled and stable before they act
//! through input events. Each page's problems (uncaught exceptions, console errors, responses of 400 and up, failed
//! loads, render-error text and the client's error notifications) fail the case they happen in unless allowed; on a
//! failure each open page leaves a screenshot and its text in the output directory.
//!
//! The page side is `locate.js`, evaluated in each new document before the page's own scripts.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use base64::Engine as _;
use moqui_lib::sync::lock;
use serde_json::{json, Value};

use super::cdp::{self, truthy};
use super::http::{magic, Server};
use super::load::file_part;
use super::video;
use super::{field, text_field};

const LOCATE: &str = include_str!("locate.js");
const ASSERT_JS: &str = include_str!("../../../moqui-devkit/src/testkit/assert.js");
const PAGE_HARNESS: &str = include_str!("page_harness.js");
const JOURNEY_PAGE: &str = include_str!("journey_page.js");

/// The viewport of a page that names none.
const VIEWPORT: (u32, u32) = (1440, 1000);

/// The settle's quiet time: the page is idle this long.
const IDLE: Duration = Duration::from_millis(100);

/// The idle time, the time between two looks at an element that must not move, and the time after a feature, of a page
/// that waits for the effect of its own input (`settleAfterAction: false`): a frame, and some.
const EXPLICIT: Duration = Duration::from_millis(25);

/// How long to wait before a condition of the page that was asked for `waited` so far is asked again. Most come true
/// within a frame or two of the input before them, so the first questions follow one another closely; one that takes
/// seconds is not asked hundreds of times.
fn ask_again(waited: Duration) -> Duration {
    Duration::from_millis(match waited.as_millis() {
        0..=499 => 10,
        500..=1999 => 25,
        _ => 100,
    })
}

/// The text after which a page is not settled.
const RENDER_ERROR: &str = r"Error rendering[^\n]*|Exception in render[^\n]*";

/// What the browser of a run needs from its options.
pub(crate) struct BrowserConfig {
    pub(crate) loopback_tls: bool,
    pub(crate) chromium: Option<String>,
    pub(crate) headed: bool,
    pub(crate) insecure: bool,
    pub(crate) runtime: Option<PathBuf>,
}

/// One open page.
struct Page {
    session: String,
    /// The browser context of its own.
    context: Option<String>,
    /// The feature it was opened in, closed after it; `None` for one of `setupSpec`, closed after the spec.
    feature: Option<String>,
    timeout: Duration,
    /// Offline fixtures may wait for the effect of each input themselves.
    settle_after_action: bool,
    warnings: bool,
    allow: Vec<regex::Regex>,
    /// The problems so far, as the report shows them.
    problems: Vec<String>,
    /// Render errors already reported, by URL and line.
    reported: HashSet<String>,
    /// The user and password whose kept sign-in it was given, until its first `goto` shows the session still works.
    reused: Option<(String, String)>,
    /// The media features it emulates.
    media: Media,
    /// Whether its own scripts are off (`javaScript: false`).
    scripts_off: bool,
}

/// The media features a page emulates (`newPage`, `page.setEmulation`); `None` is the browser's own.
#[derive(Debug, Clone, Default, PartialEq)]
struct Media {
    color_scheme: Option<String>,
    reduced_motion: Option<String>,
}

impl Media {
    /// This media with the `colorScheme` and `reducedMotion` of `args` that are set, each checked; `call` names the
    /// call in an error.
    fn with(&self, args: &Value, call: &str) -> Result<Media, String> {
        let mut media = self.clone();
        if let Some(scheme) = field(args, "colorScheme").as_str() {
            if !matches!(scheme, "light" | "dark" | "no-preference") {
                return Err(format!(
                    "{call}: colorScheme is light, dark or no-preference, not {scheme}"
                ));
            }
            media.color_scheme = Some(scheme.to_string());
        }
        if let Some(motion) = field(args, "reducedMotion").as_str() {
            if !matches!(motion, "reduce" | "no-preference") {
                return Err(format!(
                    "{call}: reducedMotion is reduce or no-preference, not {motion}"
                ));
            }
            media.reduced_motion = Some(motion.to_string());
        }
        Ok(media)
    }

    /// The parameters of one `Emulation.setEmulatedMedia` carrying every feature, since each call replaces the last.
    fn params(&self) -> Value {
        let mut features = Vec::new();
        if let Some(scheme) = &self.color_scheme {
            features.push(json!({ "name": "prefers-color-scheme", "value": scheme }));
        }
        if let Some(motion) = &self.reduced_motion {
            features.push(json!({ "name": "prefers-reduced-motion", "value": motion }));
        }
        json!({ "features": features })
    }
}

/// The device and throttle settings named in an emulation call.
#[derive(Debug)]
struct Emulation {
    device: Option<Device>,
    cpu_throttle: Option<f64>,
    network: Option<Value>,
}

#[derive(Debug)]
struct Device {
    metrics: Value,
    touch: bool,
}

impl Emulation {
    fn parse(args: &Value, call: &str) -> Result<Self, String> {
        let device = args.get("device").map(|value| Device::parse(value, call)).transpose()?;
        let cpu_throttle = args
            .get("cpuThrottle")
            .map(|value| emulation_number(value, call, "cpuThrottle", "a number of at least 1", |n| n >= 1.0))
            .transpose()?;
        let network = args
            .get("network")
            .map(|value| Self::network(value, call))
            .transpose()?;
        Ok(Self {
            device,
            cpu_throttle,
            network,
        })
    }

    fn network(value: &Value, call: &str) -> Result<Value, String> {
        if value.is_null() || value == false {
            return Ok(json!({ "offline": false, "latency": 0, "downloadThroughput": -1, "uploadThroughput": -1 }));
        }
        if !value.is_object() {
            return Err(format!("{call}: network needs an object, null or false, got {value}"));
        }
        let latency = emulation_number(
            &value["latencyMs"],
            call,
            "network.latencyMs",
            "a nonnegative number",
            |n| n >= 0.0,
        )?;
        let throughput = |key, name| {
            emulation_number(&value[key], call, name, "a nonnegative rate in Kbps", |n| {
                n >= 0.0 && (n * 125.0).is_finite()
            })
            .map(|n| n * 125.0)
        };
        Ok(json!({
            "offline": false,
            "latency": latency,
            "downloadThroughput": throughput("downloadKbps", "network.downloadKbps")?,
            "uploadThroughput": throughput("uploadKbps", "network.uploadKbps")?,
        }))
    }
}

impl Device {
    fn parse(value: &Value, call: &str) -> Result<Self, String> {
        if !value.is_object() {
            return Err(format!("{call}: device needs an object, got {value}"));
        }
        let size = |key, name| emulation_number(&value[key], call, name, "a number of at least 1", |n| n >= 1.0);
        let width = size("width", "device.width")?;
        let height = size("height", "device.height")?;
        let scale = match value.get("deviceScaleFactor") {
            Some(scale) => emulation_number(scale, call, "device.deviceScaleFactor", "a positive number", |n| {
                n > 0.0
            })?,
            None => 1.0,
        };
        let flag = |key, name| match value.get(key) {
            Some(flag) => flag
                .as_bool()
                .ok_or_else(|| format!("{call}: {name} needs a boolean, got {flag}")),
            None => Ok(false),
        };
        let mobile = flag("mobile", "device.mobile")?;
        let touch = flag("touch", "device.touch")?;
        let metrics =
            json!({ "width": width.round(), "height": height.round(), "deviceScaleFactor": scale, "mobile": mobile });
        Ok(Self { metrics, touch })
    }
}

fn emulation_number(
    value: &Value,
    call: &str,
    name: &str,
    expected: &str,
    valid: impl FnOnce(f64) -> bool,
) -> Result<f64, String> {
    value
        .as_f64()
        .filter(|n| n.is_finite() && valid(*n))
        .ok_or_else(|| format!("{call}: {name} needs {expected}, got {value}"))
}

/// The spec's browser and its pages.
pub(crate) struct SpecBrowser {
    driver: cdp::Browser,
    pages: BTreeMap<u64, Page>,
    /// The cookies of each user's first sign-in (by user and password), given to the user's later pages so they share
    /// its server session instead of signing in through `/Login` each time.
    signed_in: HashMap<(String, String), Vec<Value>>,
    /// `--video`: the spec's recording, which each page is screencast to.
    video: Option<video::Shared>,
}

/// A page call's target: the browser and the page.
struct At<'a> {
    driver: &'a mut cdp::Browser,
    page: &'a mut Page,
}

/// A JavaScript regular expression `{ re, flags }` as a Rust one: the flags `i`, `m` and `s` carry over.
pub(super) fn regex_of(source: &str, flags: &str) -> Result<regex::Regex, String> {
    let mut prefix = String::new();
    for flag in flags.chars().filter(|flag| matches!(flag, 'i' | 'm' | 's')) {
        prefix.push(flag);
    }
    let pattern = if prefix.is_empty() {
        source.to_string()
    } else {
        format!("(?{prefix}){source}")
    };
    regex::Regex::new(&pattern).map_err(|err| format!("allowProblems: /{source}/{flags} is not a pattern here: {err}"))
}

fn page_load_failure(message: impl Into<String>) -> Value {
    json!({
        "cases": [{
            "name": "in-page",
            "status": "failed",
            "kind": "error",
            "message": message.into(),
            "ms": 0
        }]
    })
}

fn page_report_json(report: &cdp::PageReport) -> Value {
    let mut status = if report.event == "pass" { "passed" } else { "failed" };
    let mut kind = report.kind.clone();
    let mut message = report.message.clone();
    let mut output = String::new();
    if status == "passed" && !report.problems.is_empty() {
        if report.allow_problems {
            output = report.problems.join("\n");
        } else {
            status = "failed";
            kind = "problems".to_string();
            message = format!("the test left {} page problem(s)", report.problems.len());
        }
    }
    json!({
        "name": report.name,
        "status": status,
        "kind": kind,
        "message": message,
        "stack": report.stack,
        "ms": report.ms,
        "problems": if status == "passed" { Vec::<String>::new() } else { report.problems.clone() },
        "output": output,
    })
}

/// A value as JavaScript source.
fn js(value: &Value) -> String {
    value.to_string()
}

/// A text as a JavaScript string.
fn js_text(text: &str) -> String {
    Value::String(text.to_string()).to_string()
}

/// The expression of a page function `source` (a function's text when `function`) called with `arg`.
fn call_expression(source: &str, function: bool, arg: &Value) -> String {
    if function {
        format!("({source})({})", js(arg))
    } else {
        source.to_string()
    }
}

impl At<'_> {
    fn eval(&mut self, expression: &str) -> Result<Value, String> {
        self.driver.use_tab(&self.page.session);
        self.driver.try_eval(expression)
    }

    /// Install `locate.js` in a document that did not get it (one that loaded before the page was set up).
    fn ensure_locate(&mut self) -> Result<(), String> {
        if !truthy(&self.eval("!!window.__moquiTest")?) {
            self.eval(LOCATE)?;
        }
        Ok(())
    }

    /// Move the page's problems from the driver into its list: warnings only when asked, and none that `allow`
    /// matches.
    fn gather(&mut self) {
        for problem in self.driver.take_problems_of(&self.page.session) {
            if problem.is_warning() && !self.page.warnings {
                continue;
            }
            let text = format!("{}: {}", problem.kind, problem.text);
            self.add_problem(text);
        }
    }

    fn add_problem(&mut self, text: String) {
        if !self.page.allow.iter().any(|allow| allow.is_match(&text)) {
            self.page.problems.push(text);
        }
    }

    /// Wait until the Moqui client is idle for [`IDLE`] (no load pending, no loading bar, no fetch in flight), for up
    /// to `timeout`; then take the client's error notifications and any render-error text as problems. Whether it
    /// settled.
    fn settle(&mut self, timeout: Duration) -> Result<bool, String> {
        self.settle_for(IDLE, timeout)
    }

    /// [`At::settle`] with the time the client is to be idle.
    fn settle_for(&mut self, idle: Duration, timeout: Duration) -> Result<bool, String> {
        let deadline = Instant::now() + timeout;
        let mut idle_since: Option<Instant> = None;
        let mut injected = false;
        let settled = loop {
            let state = self.eval(
                "window.__moquiTest ? window.__moquiTest.busy() : (document.readyState === 'complete' ? 'none' : 'document')",
            );
            let now = Instant::now();
            match state.as_ref().ok().and_then(Value::as_str) {
                Some("") => {
                    if now.duration_since(*idle_since.get_or_insert(now)) >= idle {
                        break true;
                    }
                }
                Some("none") if !injected => {
                    injected = true;
                    self.ensure_locate()?;
                    idle_since = None;
                }
                _ => idle_since = None,
            }
            if now >= deadline {
                break false;
            }
            self.driver.pump(Duration::from_millis(25))?;
        };
        self.check_page()?;
        Ok(settled)
    }

    /// The client's error notifications and a render error in the text, as problems.
    fn check_page(&mut self) -> Result<(), String> {
        let found = self.eval(&format!(
            "(() => {{ const T = window.__moquiTest; const errors = T && T.takeErrors ? T.takeErrors() : []; \
             const text = document.body ? document.body.innerText : ''; const m = new RegExp({}).exec(text); \
             return {{ errors, render: m ? m[0].slice(0, 300) : null, url: location.href }}; }})()",
            js_text(RENDER_ERROR)
        ));
        let Ok(found) = found else {
            // a navigation under way: the next settle looks
            return Ok(());
        };
        let url = text_field(&found, "url");
        for error in found["errors"].as_array().into_iter().flatten() {
            let text = error.as_str().unwrap_or("").to_string();
            self.add_problem(format!("notification: {text} at {url}"));
        }
        if let Some(line) = found["render"].as_str() {
            if self.page.reported.insert(format!("{url} {line}")) {
                self.add_problem(format!("render error: {line} at {url}"));
            }
        }
        self.gather();
        Ok(())
    }

    fn page_text(&mut self) -> String {
        self.eval("document.body ? document.body.innerText : ''")
            .ok()
            .and_then(|value| value.as_str().map(str::to_string))
            .unwrap_or_default()
    }

    /// The end of a wait that timed out: what waited, why, the problems and the start of the page text.
    fn timed_out(&mut self, what: &str, why: &str, timeout: Duration) -> String {
        self.gather();
        let text: String = self.page_text().chars().take(1500).collect();
        let url = self
            .eval("location.href")
            .ok()
            .and_then(|url| url.as_str().map(str::to_string))
            .unwrap_or_default();
        let mut out = format!("{what}: {why} within {}s at {url}", timeout.as_secs_f64());
        if !self.page.problems.is_empty() {
            out.push_str(&format!("\nproblems: {}", self.page.problems.join("; ")));
        }
        out.push_str(&format!("\npage text: {text}"));
        out
    }

    fn goto(&mut self, server: &Server, args: &Value) -> Result<Value, String> {
        let path = text_field(args, "path");
        let url = if self.driver.is_offline() {
            super::offline::url(&path)
        } else {
            server.join(&path)
        };
        self.open_url(&url)
    }

    fn open_url(&mut self, url: &str) -> Result<Value, String> {
        self.driver.use_tab(&self.page.session);
        let timeout = self.page.timeout.max(Duration::from_secs(30));
        let loader = self.driver.navigate_within(url, timeout)?;
        let status = self.driver.document_status(&loader);
        let idle = if self.page.settle_after_action { IDLE } else { EXPLICIT };
        self.settle_for(idle, self.page.timeout)?;
        let now = self.eval("location.href").unwrap_or(Value::Null);
        let (status, headers) = status.map_or((None, json!({})), |(status, _, headers)| (Some(status), headers));
        Ok(json!({ "status": status, "url": now, "headers": headers }))
    }

    /// `page.setContent(html)`: navigate to the offline origin and fulfill that document with `html`.
    fn set_content(&mut self, html: &str) -> Result<Value, String> {
        if !self.driver.is_offline() {
            return Err("setContent is for a spec with server: false".to_string());
        }
        self.driver.set_offline_content(html);
        self.open_url(&super::offline::url("/"))
    }

    /// `page.addScript({ path } | { content })`. A path loads on the page's origin and the call waits for it.
    fn add_script(&mut self, args: &Value) -> Result<Value, String> {
        self.add_asset(args, true)
    }

    /// `page.addStyle({ path } | { content })`.
    fn add_style(&mut self, args: &Value) -> Result<Value, String> {
        self.add_asset(args, false)
    }

    fn add_asset(&mut self, args: &Value, script: bool) -> Result<Value, String> {
        self.driver.use_tab(&self.page.session);
        let expression = if let Some(content) = field(args, "content").as_str() {
            if script {
                format!(
                    "(() => {{ const s = document.createElement('script'); s.text = {}; (document.head || document.documentElement).appendChild(s); return true; }})()",
                    js_text(content)
                )
            } else {
                format!(
                    "(() => {{ const s = document.createElement('style'); s.textContent = {}; (document.head || document.documentElement).appendChild(s); return true; }})()",
                    js_text(content)
                )
            }
        } else {
            let path = text_field(args, "path");
            if path.is_empty() {
                return Err(if script {
                    "addScript needs path or content".to_string()
                } else {
                    "addStyle needs path or content".to_string()
                });
            }
            let src = if self.driver.is_offline() {
                super::offline::url(&path)
            } else if path.starts_with('/') {
                path
            } else {
                format!("/{path}")
            };
            if script {
                format!(
                    "(() => {{ const s = document.createElement('script'); s.async = false; s.src = {}; \
                     const done = new Promise((resolve) => {{ s.onload = () => resolve(true); s.onerror = () => resolve(false); }}); \
                     (document.head || document.documentElement).appendChild(s); return done; }})()",
                    js_text(&src)
                )
            } else {
                format!(
                    "(() => {{ const s = document.createElement('link'); s.rel = 'stylesheet'; s.href = {}; \
                     const done = new Promise((resolve) => {{ s.onload = () => resolve(true); s.onerror = () => resolve(false); }}); \
                     (document.head || document.documentElement).appendChild(s); return done; }})()",
                    js_text(&src)
                )
            }
        };
        let loaded = self.driver.try_eval(&expression)?;
        if loaded == Value::Bool(false) {
            return Err(if script {
                "addScript: the script did not load".to_string()
            } else {
                "addStyle: the stylesheet did not load".to_string()
            });
        }
        Ok(Value::Bool(true))
    }

    /// Sign in through the form at `/Login`, as a user does; an error when the page stays there.
    fn login(&mut self, server: &Server, user: &str, password: &str) -> Result<(), String> {
        if self.driver.is_offline() {
            return Err("login needs a server; this spec has server: false".to_string());
        }
        self.goto(server, &json!({ "path": "/Login" }))?;
        self.driver.clear_events();
        let submitted = self.eval(&format!(
            "(() => {{ const form = document.getElementById('login_form'); if (!form) return false; form.username.value = {}; \
             form.password.value = {}; form.requestSubmit(); return true; }})()",
            js_text(user),
            js_text(password)
        ))?;
        if !truthy(&submitted) {
            return Err(format!("login of {user}: /Login has no login_form"));
        }
        let timeout = self.page.timeout.max(Duration::from_secs(30));
        self.driver.wait_event("Page.loadEventFired", timeout)?;
        self.settle(self.page.timeout)?;
        let path = self.eval("location.pathname")?;
        if path.as_str().is_some_and(|path| path.starts_with("/Login")) {
            let text: String = self.page_text().chars().take(400).collect();
            return Err(format!("login of {user} failed: the page is still /Login: {text}"));
        }
        Ok(())
    }

    /// The cookies of the page's URL, as `Network.setCookies` takes them.
    fn cookies(&mut self) -> Result<Vec<Value>, String> {
        self.driver.use_tab(&self.page.session);
        let found = self.driver.call("Network.getCookies", json!({}))?;
        let mut cookies = Vec::new();
        for cookie in found["cookies"].as_array().into_iter().flatten() {
            let mut param = json!({});
            for name in [
                "name", "value", "domain", "path", "secure", "httpOnly", "sameSite", "priority",
            ] {
                if let Some(value) = cookie.get(name) {
                    param[name] = value.clone();
                }
            }
            if cookie["session"] != true {
                if let Some(expires) = cookie.get("expires") {
                    param["expires"] = expires.clone();
                }
            }
            cookies.push(param);
        }
        Ok(cookies)
    }

    fn set_cookies(&mut self, cookies: Vec<Value>) -> Result<(), String> {
        self.driver.use_tab(&self.page.session);
        self.driver.call("Network.setCookies", json!({ "cookies": cookies }))?;
        Ok(())
    }

    /// The usual grace period for work scheduled by an input, then the client's idle check.
    /// Explicit waits in an offline fixture replace both delays, but still check for page errors.
    fn after_action(&mut self) -> Result<(), String> {
        if !self.page.settle_after_action {
            return self.check_page();
        }
        self.driver.pump(Duration::from_millis(50))?;
        self.settle(self.page.timeout)?;
        Ok(())
    }

    /// Wait for the first element of `chain` to be ready for `action`, then act.
    fn act(&mut self, args: &Value) -> Result<Value, String> {
        let chain = js(field(args, "chain"));
        let what = text_field(args, "desc");
        let action = text_field(args, "action");
        let timeout = seconds(args, "timeout").unwrap_or(self.page.timeout);
        let deadline = Instant::now() + timeout;
        let between = if self.page.settle_after_action {
            Duration::from_millis(50)
        } else {
            EXPLICIT
        };
        let mut last_box: Option<Value> = None;
        let state = loop {
            let state = self.eval(&format!("window.__moquiTest.actionable({chain}, true)"));
            let why = match &state {
                Err(err) if err.contains("__moquiTest") => {
                    self.ensure_locate()?;
                    "the page was loading".to_string()
                }
                Err(err) => err.clone(),
                Ok(state) => {
                    let count = state["count"].as_u64().unwrap_or(0);
                    let stable = last_box.as_ref().is_some_and(|last| same_box(last, &state["box"]));
                    last_box = Some(state["box"].clone());
                    if count == 0 {
                        "no element matches".to_string()
                    } else if state["visible"] != true {
                        "the element is not visible".to_string()
                    } else if state["enabled"] != true && action != "hover" && action != "focus" {
                        "the element is not enabled".to_string()
                    } else if action == "fill" && state["editable"] != true {
                        "the element is not editable".to_string()
                    } else if !stable {
                        "the element is moving".to_string()
                    } else if (action == "click" || action == "hover") && state["hit"] != true {
                        format!(
                            "{} would get the click",
                            state["hit"].as_str().unwrap_or("another element")
                        )
                    } else {
                        break state.clone();
                    }
                }
            };
            if Instant::now() >= deadline {
                return Err(self.timed_out(&format!("{action} {what}"), &why, timeout));
            }
            self.driver.pump(between)?;
        };
        // the point locate.js chose (a client rectangle of a wrapped inline element), else the middle of the box
        let rect = &state["box"];
        let middle_x = rect["x"].as_f64().unwrap_or(0.0) + rect["width"].as_f64().unwrap_or(0.0) / 2.0;
        let middle_y = rect["y"].as_f64().unwrap_or(0.0) + rect["height"].as_f64().unwrap_or(0.0) / 2.0;
        let point = &state["point"];
        let x = point["x"].as_f64().unwrap_or(middle_x);
        let y = point["y"].as_f64().unwrap_or(middle_y);
        match action.as_str() {
            "click" => self.driver.click_at(x, y)?,
            "hover" => self.driver.hover_at(x, y)?,
            "focus" => {
                self.eval(&format!("window.__moquiTest.focus({chain})"))?;
            }
            "fill" => {
                let value = text_field(args, "value");
                if !truthy(&self.eval(&format!("window.__moquiTest.focusForFill({chain})"))?) {
                    return Err(format!("fill {what}: the element did not take the focus"));
                }
                if value.is_empty() {
                    self.eval(&format!("window.__moquiTest.clear({chain})"))?;
                } else {
                    self.driver.call("Input.insertText", json!({ "text": value }))?;
                }
            }
            "press" => {
                self.eval(&format!("window.__moquiTest.focus({chain})"))?;
                self.driver.press_chord(&text_field(args, "key"))?;
            }
            other => return Err(format!("{other} is not a locator action")),
        }
        self.after_action()?;
        Ok(Value::Null)
    }

    /// `locator.waitFor({ state })`: visible (the default), hidden, attached or detached.
    fn wait_locator(&mut self, args: &Value) -> Result<Value, String> {
        let chain = js(field(args, "chain"));
        let state = field(args, "state").as_str().unwrap_or("visible").to_string();
        let timeout = seconds(args, "timeout").unwrap_or(self.page.timeout);
        let started = Instant::now();
        let deadline = started + timeout;
        let expression = match state.as_str() {
            "visible" => format!("window.__moquiTest.read({chain}, 'visible')"),
            "hidden" => format!("!window.__moquiTest.read({chain}, 'visible')"),
            "attached" => format!("window.__moquiTest.read({chain}, 'count') > 0"),
            "detached" => format!("window.__moquiTest.read({chain}, 'count') === 0"),
            other => {
                return Err(format!(
                    "waitFor: state is visible, hidden, attached or detached, not {other}"
                ))
            }
        };
        loop {
            match self.eval(&expression) {
                Ok(value) if truthy(&value) => return Ok(Value::Bool(true)),
                Err(err) if err.contains("__moquiTest") => self.ensure_locate()?,
                _ => {}
            }
            if Instant::now() >= deadline {
                let what = format!("waitFor {} {}", text_field(args, "desc"), state);
                return Err(self.timed_out(&what, &format!("not {state}"), timeout));
            }
            self.driver.pump(ask_again(started.elapsed()))?;
        }
    }

    fn read_locator(&mut self, args: &Value) -> Result<Value, String> {
        let chain = js(field(args, "chain"));
        let what = text_field(args, "what");
        let value = self.eval(&format!(
            "window.__moquiTest.read({chain}, {}, {})",
            js_text(&what),
            js(field(args, "arg"))
        ));
        let value = match value {
            Err(err) if err.contains("__moquiTest") => {
                self.ensure_locate()?;
                self.eval(&format!(
                    "window.__moquiTest.read({chain}, {}, {})",
                    js_text(&what),
                    js(field(args, "arg"))
                ))?
            }
            other => other?,
        };
        if value.get("missing") == Some(&Value::Bool(true)) {
            return Err(format!("{what} of {}: no element matches", text_field(args, "desc")));
        }
        Ok(value)
    }

    fn evaluate_locator(&mut self, args: &Value) -> Result<Value, String> {
        let chain = js(field(args, "chain"));
        let source = text_field(args, "source");
        let expression = format!(
            "(() => {{ const el = window.__moquiTest.element({chain}); if (!el) throw new Error('no element matches'); \
             return ({source})(el, {}); }})()",
            js(field(args, "arg"))
        );
        self.eval(&expression)
            .map_err(|err| format!("evaluate on {}: {err}", text_field(args, "desc")))
    }

    fn wait_page(&mut self, args: &Value) -> Result<Value, String> {
        let expression = call_expression(
            &text_field(args, "source"),
            field(args, "function") == true,
            field(args, "arg"),
        );
        let timeout = seconds(args, "timeout").unwrap_or(self.page.timeout);
        let started = Instant::now();
        let deadline = started + timeout;
        loop {
            let last = match self.eval(&expression) {
                Ok(value) if truthy(&value) => return Ok(value),
                Ok(value) => value,
                Err(err) => Value::String(err),
            };
            if Instant::now() >= deadline {
                let why = format!("not true (the last value was {last})");
                return Err(self.timed_out("waitFor", &why, timeout));
            }
            self.driver.pump(ask_again(started.elapsed()))?;
        }
    }

    /// A PNG of the page into `path`: the viewport, or the whole page with `full`.
    fn screenshot(&mut self, path: &Path, full: bool) -> Result<(), String> {
        self.driver.use_tab(&self.page.session);
        if !full {
            let shot = self.driver.call("Page.captureScreenshot", json!({ "format": "png" }))?;
            return write_base64(path, shot["data"].as_str().unwrap_or(""));
        }
        // A capture beyond the viewport has no scrollbars, and the page reflows the wider for it: the clip is measured
        // with them hidden, or its right edge is cut by a scrollbar's width. They come back after the capture.
        self.driver
            .call("Emulation.setScrollbarsHidden", json!({ "hidden": true }))?;
        let shot = self.full_page_shot();
        let shown = self
            .driver
            .call("Emulation.setScrollbarsHidden", json!({ "hidden": false }));
        let shot = shot?;
        shown?;
        write_base64(path, shot["data"].as_str().unwrap_or(""))
    }

    /// The capture of the whole page, its scrollbars hidden: clipped to the content as it is laid out then, and never
    /// narrower than the window (`innerWidth`, which counts a scrollbar's width the layout may still hold).
    fn full_page_shot(&mut self) -> Result<Value, String> {
        self.driver.pump(Duration::from_millis(50))?;
        let metrics = self.driver.call("Page.getLayoutMetrics", json!({}))?;
        let window = self.eval("window.innerWidth").ok().and_then(|width| width.as_f64());
        let (width, height) = full_page_size(&metrics, window);
        self.driver.call(
            "Page.captureScreenshot",
            json!({
                "format": "png",
                "captureBeyondViewport": true,
                "clip": { "x": 0, "y": 0, "width": width, "height": height, "scale": 1 },
            }),
        )
    }

    fn pdf(&mut self, path: &Path, landscape: bool) -> Result<Value, String> {
        self.driver.use_tab(&self.page.session);
        let printed = self.driver.call(
            "Page.printToPDF",
            json!({ "printBackground": true, "preferCSSPageSize": true, "landscape": landscape }),
        )?;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(printed["data"].as_str().unwrap_or(""))
            .map_err(|err| format!("pdf: {err}"))?;
        std::fs::write(path, &bytes).map_err(|err| format!("{}: {err}", path.display()))?;
        Ok(json!({ "path": path.display().to_string(), "size": bytes.len(), "magic": magic(&bytes) }))
    }

    fn set_viewport(&mut self, width: f64, height: f64) -> Result<(), String> {
        if !(width >= 1.0 && height >= 1.0) {
            return Err(format!("setViewport: {width} × {height} is not a size"));
        }
        self.driver.use_tab(&self.page.session);
        self.driver.call(
            "Emulation.setDeviceMetricsOverride",
            json!({ "width": width.round(), "height": height.round(), "deviceScaleFactor": 1, "mobile": false }),
        )?;
        Ok(())
    }

    /// Emulate the media of `args` (`colorScheme`, `reducedMotion`) over what the page has, in one call.
    fn set_media(&mut self, args: &Value, call: &str) -> Result<(), String> {
        let media = self.page.media.with(args, call)?;
        if media == self.page.media {
            return Ok(());
        }
        self.driver.use_tab(&self.page.session);
        self.driver.call("Emulation.setEmulatedMedia", media.params())?;
        self.page.media = media;
        Ok(())
    }

    fn set_emulation(&mut self, emulation: Emulation) -> Result<(), String> {
        self.driver.use_tab(&self.page.session);
        if let Some(device) = emulation.device {
            self.driver.call("Emulation.setDeviceMetricsOverride", device.metrics)?;
            // Chromium rejects zero for maxTouchPoints even when touch is disabled.
            let touch = if device.touch {
                json!({ "enabled": true, "maxTouchPoints": 5 })
            } else {
                json!({ "enabled": false })
            };
            self.driver.call("Emulation.setTouchEmulationEnabled", touch)?;
        }
        if let Some(rate) = emulation.cpu_throttle {
            self.driver
                .call("Emulation.setCPUThrottlingRate", json!({ "rate": rate }))?;
        }
        if let Some(network) = emulation.network {
            // new_page enables Network on every spec page to report failed requests.
            self.driver.call("Network.emulateNetworkConditions", network)?;
        }
        Ok(())
    }

    /// Turn the page's own scripts off or on. The harness still evaluates in the page (`evaluate`, the locators), and
    /// `locate.js` is put in each document by evaluation where the page's scripts no longer run it.
    fn set_scripts(&mut self, enabled: bool) -> Result<(), String> {
        self.driver.use_tab(&self.page.session);
        self.driver
            .call("Emulation.setScriptExecutionDisabled", json!({ "value": !enabled }))?;
        self.page.scripts_off = !enabled;
        Ok(())
    }
}

/// The path of a URL, with its query: `/Login?x=1` of `http://host:8080/Login?x=1`.
fn url_path(url: &str) -> &str {
    match url.split_once("://") {
        Some((_, rest)) => rest.find('/').and_then(|slash| rest.get(slash..)).unwrap_or("/"),
        None => url,
    }
}

/// The width and height of a full-page capture from `Page.getLayoutMetrics` and the window's width: the content's
/// size, at least the layout viewport's and the window's (the capture has no scrollbar, so a page laid out beside one is
/// shot to the window's whole width), at most 16,000 pixels high.
fn full_page_size(metrics: &Value, window: Option<f64>) -> (f64, f64) {
    let content = &metrics["cssContentSize"];
    let viewport = &metrics["cssLayoutViewport"];
    let width = content["width"]
        .as_f64()
        .unwrap_or(f64::from(VIEWPORT.0))
        .max(viewport["clientWidth"].as_f64().unwrap_or(0.0))
        .max(window.unwrap_or(0.0))
        .ceil();
    let height = content["height"]
        .as_f64()
        .unwrap_or(f64::from(VIEWPORT.1))
        .ceil()
        .min(16_000.0);
    (width, height)
}

fn same_box(a: &Value, b: &Value) -> bool {
    ["x", "y", "width", "height"].iter().all(|key| {
        let (a, b) = (a[key].as_f64(), b[key].as_f64());
        matches!((a, b), (Some(a), Some(b)) if (a - b).abs() < 1.0)
    })
}

fn seconds(args: &Value, name: &str) -> Option<Duration> {
    field(args, name)
        .as_f64()
        .filter(|seconds| *seconds >= 0.0 && seconds.is_finite())
        .map(Duration::from_secs_f64)
}

fn write_base64(path: &Path, data: &str) -> Result<(), String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|err| format!("{}: {err}", path.display()))?;
    std::fs::write(path, bytes).map_err(|err| format!("{}: {err}", path.display()))
}

/// `name` as a plain file in `dir`. With `ext`, sanitize the name and add that extension if needed.
pub(super) fn output_file(dir: &Path, name: &str, ext: Option<&str>) -> Result<PathBuf, String> {
    if name.is_empty() || name.contains(['/', '\\']) || name.starts_with('.') {
        return Err(format!("'{name}' is not a plain file name"));
    }
    let file = if let Some(ext) = ext {
        let mut file = file_part(name);
        if !file.to_ascii_lowercase().ends_with(&format!(".{ext}")) {
            file.push('.');
            file.push_str(ext);
        }
        file
    } else {
        if name.contains("..") || name.contains([':', '\0']) {
            return Err(format!("'{name}' is not a plain file name"));
        }
        name.to_string()
    };
    std::fs::create_dir_all(dir).map_err(|err| format!("{}: {err}", dir.display()))?;
    Ok(dir.join(file))
}

/// A file in `dir` named `stem.ext`, or `stem-2.ext` and on when that is taken.
fn fresh_file(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let mut path = dir.join(format!("{stem}.{ext}"));
    let mut number = 2;
    while path.exists() {
        path = dir.join(format!("{stem}-{number}.{ext}"));
        number += 1;
    }
    path
}

/// The spec browser's switches beyond the shared ones: Chromium's fake camera and microphone, granted without a prompt,
/// and media that plays without a gesture, so a call spec has media (plans/archive/Comms-Framework.md §7.3); WebGL drawn in
/// software, as the shared switches leave the graphics card out and a page that draws in 3D would have no context; with
/// `--insecure`, certificate errors ignored. The PDF engine has none of these.
fn browser_args(insecure: bool, capture_this_tab: bool) -> Vec<String> {
    let mut args = vec![
        "--use-fake-device-for-media-stream".to_string(),
        "--autoplay-policy=no-user-gesture-required".to_string(),
        "--enable-unsafe-swiftshader".to_string(),
    ];
    if capture_this_tab {
        // The fake UI also fakes a monitor for getDisplayMedia. Grant this tab and the synthetic devices separately.
        args.push("--auto-accept-this-tab-capture".to_string());
        args.push("--auto-accept-camera-and-microphone-capture".to_string());
    } else {
        args.push("--use-fake-ui-for-media-stream".to_string());
    }
    if insecure {
        args.push("--ignore-certificate-errors".to_string());
    }
    args
}

/// Chromium accepts an SPKI in the presented chain. Pin the managed leaf of this runtime.
fn managed_leaf_pin(runtime: Option<&Path>) -> Option<String> {
    use base64::Engine as _;
    use rustls::pki_types::{pem::PemObject as _, CertificateDer};
    use sha2::Digest as _;

    let runtime = runtime
        .map(Path::to_path_buf)
        .unwrap_or_else(moqui_lib::dev_ca::runtime_dir);
    let dir = runtime.join("cert");
    let chain = std::fs::read(dir.join("localhost.crt")).ok()?;
    let marker = std::fs::read_to_string(dir.join("dev-ca/managed-leaves")).ok()?;
    let fingerprint = crate::tls_pin::hex(&sha2::Sha256::digest(&chain).into());
    if !marker.lines().any(|entry| entry == fingerprint) {
        return None;
    }
    let cert = CertificateDer::from_pem_slice(&chain).ok()?;
    Some(base64::engine::general_purpose::STANDARD.encode(crate::tls_pin::public_key_sha256(&cert)?))
}

impl SpecBrowser {
    /// Start the spec's browser.
    pub(crate) fn launch(config: &BrowserConfig, capture_this_tab: bool) -> Result<SpecBrowser, String> {
        let binary =
            crate::chromium::find_test_browser(config.runtime.as_deref(), config.chromium.as_deref().unwrap_or(""))?;
        let mut extra_args = browser_args(config.insecure, capture_this_tab);
        if !config.insecure && config.loopback_tls {
            if let Some(pin) = managed_leaf_pin(config.runtime.as_deref()) {
                extra_args.push(format!("--ignore-certificate-errors-spki-list={pin}"));
            }
        }
        let launch = cdp::Launch {
            binary,
            headed: config.headed,
            window: VIEWPORT,
            profile_prefix: "moqui-test-chromium".to_string(),
            extra_args,
        };
        let driver = cdp::Browser::start(&launch)?;
        Ok(SpecBrowser {
            driver,
            pages: BTreeMap::new(),
            signed_in: HashMap::new(),
            video: None,
        })
    }

    /// Screencast each page opened from now into `shared`'s recording (`--video`).
    pub(crate) fn record_to(&mut self, shared: video::Shared) {
        self.video = Some(shared);
    }

    /// Move the screencast frames read so far into the recording.
    fn feed_video(&mut self) {
        let frames = self.driver.take_frames();
        if frames.is_empty() {
            return;
        }
        if let Some(shared) = &self.video {
            if let Some(recorder) = lock(shared).as_mut() {
                for frame in frames {
                    recorder.frame(frame);
                }
            }
        }
    }

    /// The end of the spec's recording: the frames still on their way, then each screencast stopped.
    pub(crate) fn stop_video(&mut self) {
        if self.video.is_none() {
            return;
        }
        let _ = self.driver.pump(Duration::from_millis(150));
        self.feed_video();
        for session in self.driver.screencasting() {
            self.driver.stop_screencast(&session);
        }
        self.feed_video();
    }

    /// Later pages fulfill `https://moqui.test` from `roots`. Call this before the first page.
    pub(crate) fn use_offline(&mut self, roots: super::offline::Roots) {
        self.driver.use_offline(roots);
    }

    fn at(&mut self, args: &Value) -> Result<At<'_>, String> {
        let id = field(args, "page").as_u64().unwrap_or(0);
        let page = self.pages.get_mut(&id).ok_or_else(|| format!("page {id} is closed"))?;
        Ok(At {
            driver: &mut self.driver,
            page,
        })
    }

    /// `browser.newPage(opts)`: a page in a context of its own, with emulation applied before sign-in.
    pub(crate) fn new_page(
        &mut self,
        id: u64,
        server: &Server,
        args: &Value,
        default_timeout: Duration,
    ) -> Result<(), String> {
        let settle_after_action = field(args, "settleAfterAction") != false;
        if !settle_after_action && !self.driver.is_offline() {
            return Err("settleAfterAction: false needs an offline spec".to_string());
        }
        let context = self.driver.new_context()?;
        let session = match self.driver.new_page(Some(&context), true, &[LOCATE]) {
            Ok(session) => session,
            Err(err) => {
                self.driver.close_page("", Some(&context));
                return Err(err);
            }
        };
        if let Some(shared) = &self.video {
            match self.driver.start_screencast(&session) {
                Ok(()) => {
                    if let Some(recorder) = lock(shared).as_mut() {
                        recorder.page_opened(&session);
                    }
                }
                Err(err) => tracing::error!("--video: the screencast of page {id}: {err}"),
            }
        }
        let problems = field(args, "problems");
        let page = Page {
            session,
            context: Some(context),
            feature: field(args, "feature").as_str().map(str::to_string),
            timeout: seconds(args, "timeout").unwrap_or(default_timeout),
            settle_after_action,
            warnings: field(problems, "warnings") == true,
            allow: Vec::new(),
            problems: Vec::new(),
            reported: HashSet::new(),
            reused: None,
            media: Media::default(),
            scripts_off: false,
        };
        self.pages.insert(id, page);
        let opened = self.set_up(id, server, args);
        if opened.is_err() {
            self.close(id);
        }
        self.feed_video();
        opened
    }

    /// Set the viewport and emulation, then sign in. With `javaScript: false`, turn the page's scripts off after sign-in.
    fn set_up(&mut self, id: u64, server: &Server, args: &Value) -> Result<(), String> {
        self.set_up_signed_in(id, server, args)?;
        if field(args, "javaScript") == false {
            self.at(&json!({ "page": id }))?.set_scripts(false)?;
        }
        Ok(())
    }

    fn set_up_signed_in(&mut self, id: u64, server: &Server, args: &Value) -> Result<(), String> {
        let sign_in = field(args, "user").as_str().map(|user| {
            let password = field(args, "password").as_str().unwrap_or("moqui");
            (user.to_string(), password.to_string())
        });
        let kept = sign_in.as_ref().and_then(|key| self.signed_in.get(key).cloned());
        let mut at = self.at(&json!({ "page": id }))?;
        let emulation = Emulation::parse(args, "newPage")?;
        if emulation.device.is_none() {
            let viewport = field(args, "viewport");
            let width = viewport["width"].as_f64().unwrap_or(f64::from(VIEWPORT.0));
            let height = viewport["height"].as_f64().unwrap_or(f64::from(VIEWPORT.1));
            at.set_viewport(width, height)?;
        }
        at.set_media(args, "newPage")?;
        at.set_emulation(emulation).map_err(|err| format!("newPage: {err}"))?;
        let Some((user, password)) = sign_in else {
            return Ok(());
        };
        if let Some(cookies) = kept {
            at.set_cookies(cookies)?;
            at.page.reused = Some((user, password));
            return Ok(());
        }
        at.login(server, &user, &password)?;
        // what the sign-in left is not the feature's
        at.gather();
        at.page.problems.clear();
        let cookies = at.cookies()?;
        self.signed_in.insert((user, password), cookies);
        Ok(())
    }

    /// `page.goto`; on the first of a page given a kept sign-in, when it lands on `/Login` (the shared session ended,
    /// by a sign-out or its expiry), sign in again, keep the new cookies and go again.
    fn goto(&mut self, server: &Server, args: &Value) -> Result<Value, String> {
        let mut at = self.at(args)?;
        let went = at.goto(server, args)?;
        let Some((user, password)) = at.page.reused.take() else {
            return Ok(went);
        };
        let landed = url_path(went["url"].as_str().unwrap_or(""));
        if !landed.starts_with("/Login") || text_field(args, "path").starts_with("/Login") {
            return Ok(went);
        }
        // the form at /Login signs in with the page's scripts on, as at newPage
        let scripts_off = at.page.scripts_off;
        if scripts_off {
            at.set_scripts(true)?;
        }
        let signed_in = at.login(server, &user, &password);
        if scripts_off {
            at.set_scripts(false)?;
        }
        signed_in?;
        at.gather();
        at.page.problems.clear();
        let cookies = at.cookies()?;
        let went = at.goto(server, args)?;
        self.signed_in.insert((user, password), cookies);
        Ok(went)
    }

    fn close(&mut self, id: u64) {
        if let Some(page) = self.pages.remove(&id) {
            self.feed_video();
            self.driver.close_page(&page.session, page.context.as_deref());
            if let Some(shared) = &self.video {
                if let Some(recorder) = lock(shared).as_mut() {
                    recorder.page_closed(&page.session);
                }
            }
        }
    }

    /// `browser.runInPage`: a fresh offline page, the scripts in order, then the test file. Each `test()` is one case.
    /// The page is closed before this returns.
    pub(crate) fn run_in_page(
        &mut self,
        id: u64,
        server: &Server,
        args: &Value,
        default_timeout: Duration,
    ) -> Result<Value, String> {
        let timeout = args["timeout"]
            .as_f64()
            .filter(|seconds| *seconds > 0.0)
            .map(Duration::from_secs_f64)
            .unwrap_or(default_timeout)
            .max(Duration::from_secs(1));
        if let Err(err) = self.new_page(id, server, &json!({ "timeout": timeout.as_secs_f64() }), timeout) {
            self.close(id);
            return Ok(page_load_failure(err));
        }
        let result = self.drive_page_file(id, args, timeout);
        self.close(id);
        result
    }

    fn drive_page_file(&mut self, id: u64, args: &Value, timeout: Duration) -> Result<Value, String> {
        let mut at = self.at(&json!({ "page": id }))?;
        if let Err(err) = at.set_content("<!doctype html><html><head></head><body></body></html>") {
            return Ok(page_load_failure(err));
        }
        if let Err(err) = at.driver.call("Runtime.addBinding", json!({ "name": "moquiPageCase" })) {
            return Ok(page_load_failure(err));
        }
        if let Err(err) = at.add_script(&json!({ "content": ASSERT_JS })) {
            return Ok(page_load_failure(err));
        }
        if let Err(err) = at.add_script(&json!({ "content": PAGE_HARNESS })) {
            return Ok(page_load_failure(err));
        }
        for style in args["styles"].as_array().into_iter().flatten() {
            let path = style.as_str().unwrap_or("");
            if let Err(err) = at.add_style(&json!({ "path": path })) {
                return Ok(page_load_failure(format!("{path}: {err}")));
            }
        }
        for script in args["scripts"].as_array().into_iter().flatten() {
            let path = script.as_str().unwrap_or("");
            if let Err(err) = at.add_script(&json!({ "path": path })) {
                return Ok(page_load_failure(format!("{path}: {err}")));
            }
        }
        let test = args["test"].as_str().unwrap_or("");
        if let Err(err) = at.add_script(&json!({ "path": test })) {
            return Ok(page_load_failure(format!("{test}: {err}")));
        }
        let filter = args["filter"].as_str().unwrap_or("");
        let expression = format!(
            "__moquiRunPageTests({})",
            serde_json::to_string(filter).unwrap_or_else(|_| "\"\"".to_string())
        );
        at.driver.clear_page_cases();
        let started = Instant::now();
        let ran = at.driver.try_eval_for(&expression, timeout);
        let (mut reports, hung) = at.driver.take_page_cases();
        if let Err(err) = ran {
            reports.push(cdp::PageReport {
                name: hung.unwrap_or_else(|| "in-page".to_string()),
                event: "fail".to_string(),
                message: err,
                stack: String::new(),
                kind: "error".to_string(),
                ms: started.elapsed().as_secs_f64() * 1000.0,
                allow_problems: false,
                problems: Vec::new(),
            });
        } else if let Some(name) = hung {
            reports.push(cdp::PageReport {
                name,
                event: "fail".to_string(),
                message: "the test did not finish".to_string(),
                stack: String::new(),
                kind: "error".to_string(),
                ms: started.elapsed().as_secs_f64() * 1000.0,
                allow_problems: false,
                problems: Vec::new(),
            });
        }
        let cases: Vec<Value> = reports.iter().map(page_report_json).collect();
        Ok(json!({ "cases": cases }))
    }

    /// One `page.*` or `locator.*` call; the frames it brought go to the recording.
    pub(crate) fn call(&mut self, name: &str, args: &Value, server: &Server, out_dir: &Path) -> Result<Value, String> {
        let answer = self.call_page(name, args, server, out_dir);
        self.feed_video();
        answer
    }

    fn call_page(&mut self, name: &str, args: &Value, server: &Server, out_dir: &Path) -> Result<Value, String> {
        if name == "page.close" {
            let id = field(args, "page").as_u64().unwrap_or(0);
            self.close(id);
            return Ok(Value::Null);
        }
        if name == "page.goto" {
            return self.goto(server, args);
        }
        let mut at = self.at(args)?;
        match name {
            "page.url" => at.eval("location.href"),
            "page.title" => at.eval("document.title"),
            "page.text" => at.eval("document.body ? document.body.innerText : ''"),
            "page.html" => at.eval("document.documentElement ? document.documentElement.outerHTML : ''"),
            "page.evaluate" => {
                let expression = call_expression(
                    &text_field(args, "source"),
                    field(args, "function") == true,
                    field(args, "arg"),
                );
                at.eval(&expression)
            }
            "page.waitFor" => at.wait_page(args),
            "page.settle" => {
                let timeout = seconds(args, "timeout").unwrap_or(at.page.timeout);
                if at.settle(timeout)? {
                    Ok(Value::Bool(true))
                } else {
                    Err(at.timed_out("settle", "the Moqui client did not go idle", timeout))
                }
            }
            "page.press" => {
                at.driver.use_tab(&at.page.session);
                at.driver.press_chord(&text_field(args, "key"))?;
                at.after_action()?;
                Ok(Value::Null)
            }
            "page.type" => {
                at.driver.use_tab(&at.page.session);
                at.driver.type_keys(&text_field(args, "text"))?;
                Ok(Value::Bool(true))
            }
            "page.setContent" => at.set_content(&text_field(args, "html")),
            "page.addInitScript" => {
                at.driver.use_tab(&at.page.session);
                at.driver.call(
                    "Page.addScriptToEvaluateOnNewDocument",
                    json!({ "source": text_field(args, "source") }),
                )?;
                Ok(Value::Null)
            }
            "page.addScript" => at.add_script(args),
            "page.addStyle" => at.add_style(args),
            "page.screenshot" => {
                let path = output_file(out_dir, &text_field(args, "name"), Some("png"))
                    .map_err(|err| format!("screenshot: {err}"))?;
                at.screenshot(&path, field(args, "fullPage") == true)?;
                Ok(Value::String(path.display().to_string()))
            }
            "page.pdf" => {
                let path = output_file(out_dir, &text_field(args, "name"), Some("pdf"))
                    .map_err(|err| format!("pdf: {err}"))?;
                at.pdf(&path, field(args, "landscape") == true)
            }
            "page.problems" => {
                at.gather();
                Ok(json!(at.page.problems))
            }
            "page.takeProblems" => {
                at.gather();
                Ok(json!(std::mem::take(&mut at.page.problems)))
            }
            "page.allowProblems" => {
                let allow = regex_of(&text_field(args, "re"), &text_field(args, "flags"))?;
                at.gather();
                at.page.problems.retain(|problem| !allow.is_match(problem));
                at.page.allow.push(allow);
                Ok(Value::Null)
            }
            "page.setViewport" => {
                let width = field(args, "width").as_f64().unwrap_or(0.0);
                let height = field(args, "height").as_f64().unwrap_or(0.0);
                at.set_viewport(width, height)?;
                Ok(Value::Null)
            }
            "page.setEmulation" => {
                let emulation = Emulation::parse(args, "setEmulation")?;
                at.set_media(args, "setEmulation")?;
                at.set_emulation(emulation)
                    .map_err(|err| format!("setEmulation: {err}"))?;
                if let Some(enabled) = field(args, "javaScript").as_bool() {
                    at.set_scripts(enabled)?;
                }
                Ok(Value::Null)
            }
            "page.outline" => {
                let tree = at.driver.full_ax_tree()?;
                let out = super::outline::outline(&super::outline::parse_ax_tree(&tree));
                Ok(Value::String(super::outline::transcript_lines(&out).join("\n")))
            }
            "locator.act" => at.act(args),
            "locator.read" => at.read_locator(args),
            "locator.waitFor" => at.wait_locator(args),
            "locator.evaluate" => at.evaluate_locator(args),
            other => Err(format!("{other} is not a call of the browser")),
        }
    }

    /// A journey's page (journey.rs): the cache off, so each step's requests are the same on each run, the page
    /// side of the journey in each new document, and its traffic counted.
    pub(crate) fn journey_begin(&mut self, args: &Value) -> Result<(), String> {
        let mut at = self.at(args)?;
        let session = at.page.session.clone();
        at.driver.use_tab(&session);
        at.driver
            .call("Network.setCacheDisabled", json!({ "cacheDisabled": true }))?;
        at.driver.call(
            "Page.addScriptToEvaluateOnNewDocument",
            json!({ "source": JOURNEY_PAGE }),
        )?;
        at.eval(JOURNEY_PAGE)?;
        at.driver.measure_traffic(&session);
        Ok(())
    }

    /// A journey step begins: its traffic, layout shifts and long tasks are counted from 0.
    pub(crate) fn journey_step_begin(&mut self, args: &Value) -> Result<(), String> {
        let mut at = self.at(args)?;
        let session = at.page.session.clone();
        at.driver.reset_traffic(&session);
        at.eval("window.__moquiJourney && window.__moquiJourney.reset()")?;
        Ok(())
    }

    /// Wait until the step's page is settled: the Moqui client idle, no request in flight, no finite animation
    /// running, no spinner shown, and no layout shift for 2 frames. The error names what kept it from settling.
    pub(crate) fn journey_settle(&mut self, args: &Value, timeout: Duration) -> Result<(), String> {
        let mut at = self.at(args)?;
        let session = at.page.session.clone();
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let idle = at.settle(left.max(Duration::from_millis(1)))?;
            let open = at.driver.traffic_of(&session).open;
            let quiet = at
                .eval("window.__moquiJourney ? window.__moquiJourney.quiet() : { animations: 0, spinners: 0, shifted: false }")
                .unwrap_or(Value::Null);
            let animations = quiet["animations"].as_u64().unwrap_or(0);
            let spinners = quiet["spinners"].as_u64().unwrap_or(0);
            if idle && open.is_empty() && animations == 0 && spinners == 0 && quiet["shifted"] != true {
                return Ok(());
            }
            if Instant::now() >= deadline {
                let mut why = Vec::new();
                if !idle {
                    why.push("the Moqui client is busy".to_string());
                }
                if !open.is_empty() {
                    let urls: Vec<&str> = open.values().map(String::as_str).collect();
                    why.push(format!("{} requests open: {}", urls.len(), urls.join(", ")));
                }
                if animations > 0 {
                    why.push(format!("{animations} animations running"));
                }
                if spinners > 0 {
                    why.push(format!("stuck loading: {spinners} spinners shown"));
                }
                if quiet["shifted"] == true {
                    why.push("the layout still shifts".to_string());
                }
                return Err(format!(
                    "the step did not settle within {}s: {}",
                    timeout.as_secs_f64(),
                    why.join("; ")
                ));
            }
            at.driver.pump(Duration::from_millis(25))?;
        }
    }

    /// What a settled journey step shows: the path, the title, the accessibility outline, the boxes of its regions
    /// and controls, the step's traffic and the page's problems so far; with `shot`, a screenshot there.
    pub(crate) fn journey_capture(
        &mut self,
        args: &Value,
        shot: Option<&Path>,
    ) -> Result<super::journey::PageCapture, String> {
        use super::outline;
        let mut at = self.at(args)?;
        let session = at.page.session.clone();
        at.driver.use_tab(&session);
        let place = at.eval("({ path: location.pathname + location.search, title: document.title })")?;
        let tree = at.driver.full_ax_tree()?;
        let outline = outline::outline(&outline::parse_ax_tree(&tree));
        let targets = super::journey::layout_targets(&outline);
        at.eval("window.__moquiJourneyEls = []")?;
        for (index, backend) in targets.iter().enumerate() {
            let Some(backend) = backend else { continue };
            let Ok(resolved) = at.driver.call("DOM.resolveNode", json!({ "backendNodeId": backend })) else {
                continue;
            };
            let Some(object) = resolved["object"]["objectId"].as_str() else {
                continue;
            };
            at.driver.call(
                "Runtime.callFunctionOn",
                json!({ "objectId": object,
                    "functionDeclaration": "function (i) { (window.__moquiJourneyEls = window.__moquiJourneyEls || [])[i] = this; }",
                    "arguments": [{ "value": index }] }),
            )?;
        }
        let measured = at.eval(&format!("window.__moquiJourney.measure({})", targets.len()))?;
        at.gather();
        let problems = at.page.problems.clone();
        if let Some(path) = shot {
            at.screenshot(path, false)?;
        }
        Ok(super::journey::PageCapture {
            path: text_field(&place, "path"),
            title: text_field(&place, "title"),
            outline,
            measured,
            traffic: at.driver.traffic_of(&session),
            problems,
        })
    }

    /// Ignore the page problems that match `allow` on the page of `args`, from now on: a journey's expected errors.
    pub(crate) fn allow_problem(&mut self, args: &Value, allow: regex::Regex) -> Result<(), String> {
        let mut at = self.at(args)?;
        at.gather();
        at.page.problems.retain(|problem| !allow.is_match(problem));
        at.page.allow.push(allow);
        Ok(())
    }

    /// Plant a temporary break on the page of `args` (hide `backend_node_id`), capture the resulting accessibility
    /// outline, and restore the node's display immediately so later steps see the unchanged page.
    pub(crate) fn journey_prove_break(
        &mut self,
        args: &Value,
        backend_node_id: i64,
    ) -> Result<super::outline::Outline, String> {
        use super::outline;
        let at = self.at(args)?;
        let session = at.page.session.clone();
        at.driver.use_tab(&session);
        let resolved = at
            .driver
            .call("DOM.resolveNode", json!({ "backendNodeId": backend_node_id }))?;
        let object = resolved["object"]["objectId"]
            .as_str()
            .ok_or_else(|| "could not resolve target node to prove journey break".to_string())?
            .to_string();
        let saved = at.driver.call(
            "Runtime.callFunctionOn",
            json!({
                "objectId": object,
                "functionDeclaration": "function () { const prev = this.style.display; this.style.display = 'none'; return prev; }",
                "returnByValue": true
            }),
        )?;
        let prev = saved["result"]["value"].as_str().unwrap_or("").to_string();
        let tree = at.driver.full_ax_tree();
        let _ = at.driver.call(
            "Runtime.callFunctionOn",
            json!({
                "objectId": object,
                "functionDeclaration": "function (prev) { this.style.display = prev; }",
                "arguments": [{ "value": prev }]
            }),
        );
        let tree = tree?;
        Ok(outline::outline(&outline::parse_ax_tree(&tree)))
    }

    /// After a case: each page's problems, prefixed with the page when there are several; on a failure (a block that
    /// failed, or problems that are not allowed), each page's screenshot and text in `out_dir`. The pages the case
    /// opened close.
    pub(crate) fn after_case(
        &mut self,
        failed: bool,
        allow_problems: bool,
        feature: &str,
        out_dir: &Path,
    ) -> (Vec<String>, Vec<String>) {
        let explicit = self.pages.values().all(|page| !page.settle_after_action);
        let _ = self.driver.pump(if explicit { EXPLICIT } else { IDLE });
        let ids: Vec<u64> = self.pages.keys().copied().collect();
        let several = ids.len() > 1;
        let mut taken: Vec<(u64, Vec<String>)> = Vec::new();
        for id in &ids {
            if let Ok(mut at) = self.at(&json!({ "page": id })) {
                // A notification or render error can arrive after the last input's own check: a frame later, or one that
                // the feature waited for.
                if !at.page.settle_after_action {
                    let _ = at.check_page();
                }
                at.gather();
                taken.push((*id, std::mem::take(&mut at.page.problems)));
            }
        }
        let failed = failed || (!allow_problems && taken.iter().any(|(_, list)| !list.is_empty()));
        let mut problems = Vec::new();
        let mut attachments = Vec::new();
        for (number, (id, list)) in taken.into_iter().enumerate() {
            if failed {
                if let Ok(mut at) = self.at(&json!({ "page": id })) {
                    attachments.extend(failure_files(&mut at, feature, number + 1, &list, out_dir));
                }
            }
            for problem in list {
                problems.push(if several {
                    format!("page {}: {problem}", number + 1)
                } else {
                    problem
                });
            }
        }
        let closing: Vec<u64> = self
            .pages
            .iter()
            .filter(|(_, page)| page.feature.is_some())
            .map(|(id, _)| *id)
            .collect();
        for id in closing {
            self.close(id);
        }
        self.feed_video();
        (problems, attachments)
    }
}

/// `failed-<feature>-<n>.png` and `.txt` (the URL, the problems and the text) for page `n`; the paths written. A
/// screenshot that fails is logged, and the text is still written.
fn failure_files(at: &mut At<'_>, feature: &str, number: usize, problems: &[String], out_dir: &Path) -> Vec<String> {
    let mut written = Vec::new();
    if let Err(err) = std::fs::create_dir_all(out_dir) {
        tracing::error!("failure files: {}: {err}", out_dir.display());
        return written;
    }
    let stem = format!("failed-{}-{number}", file_part(feature));
    let shot = fresh_file(out_dir, &stem, "png");
    match at.screenshot(&shot, true) {
        Ok(()) => written.push(shot.display().to_string()),
        Err(err) => tracing::error!("the failure screenshot of page {number} of {feature}: {err}"),
    }
    let url = at
        .eval("location.href")
        .ok()
        .and_then(|url| url.as_str().map(str::to_string))
        .unwrap_or_default();
    let mut text = format!("URL: {url}\n\nProblems:\n");
    if problems.is_empty() {
        text.push_str("(none)\n");
    }
    for problem in problems {
        text.push_str(&format!("- {problem}\n"));
    }
    text.push_str("\nText:\n");
    text.push_str(&at.page_text());
    text.push('\n');
    let path = shot.with_extension("txt");
    match std::fs::write(&path, text) {
        Ok(()) => written.push(path.display().to_string()),
        Err(err) => tracing::error!("{}: {err}", path.display()),
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A full-page capture is the content's size, never narrower than the layout viewport or the window, and at most
    /// 16,000 high.
    #[test]
    fn a_full_page_capture_is_at_least_the_viewport_wide() {
        let metrics = |content: (f64, f64), client_width: f64| {
            json!({ "cssContentSize": { "width": content.0, "height": content.1 },
                "cssLayoutViewport": { "clientWidth": client_width } })
        };
        assert_eq!(
            full_page_size(&metrics((1024.0, 3000.5), 1024.0), None),
            (1024.0, 3001.0)
        );
        assert_eq!(
            full_page_size(&metrics((1009.0, 3000.0), 1024.0), None),
            (1024.0, 3000.0)
        );
        // laid out beside a 15 px scrollbar the capture drops: the window's width
        assert_eq!(
            full_page_size(&metrics((1009.0, 3000.0), 1009.0), Some(1024.0)),
            (1024.0, 3000.0)
        );
        assert_eq!(
            full_page_size(&metrics((1400.2, 900.0), 1024.0), Some(1024.0)),
            (1401.0, 900.0)
        );
        assert_eq!(
            full_page_size(&metrics((800.0, 90_000.0), 800.0), None),
            (800.0, 16_000.0)
        );
        assert_eq!(
            full_page_size(&json!({}), None),
            (f64::from(VIEWPORT.0), f64::from(VIEWPORT.1))
        );
    }

    #[test]
    fn the_path_of_a_url_keeps_its_query() {
        assert_eq!(url_path("http://host:8080/Login?x=1"), "/Login?x=1");
        assert_eq!(url_path("http://host:8080"), "/");
        assert_eq!(url_path("/apps/x"), "/apps/x");
        assert_eq!(url_path(""), "");
    }

    /// Color scheme and reduced motion go in one `setEmulatedMedia`, since each call replaces the features of the last;
    /// a later call keeps what it does not name; a value outside the feature's is refused.
    #[test]
    fn emulated_media_carries_both_features() {
        let media = Media::default()
            .with(&json!({ "colorScheme": "dark", "reducedMotion": null }), "newPage")
            .unwrap();
        assert_eq!(
            media.params(),
            json!({ "features": [{ "name": "prefers-color-scheme", "value": "dark" }] })
        );
        let media = media
            .with(&json!({ "reducedMotion": "reduce" }), "setEmulation")
            .unwrap();
        assert_eq!(
            media.params(),
            json!({ "features": [
                { "name": "prefers-color-scheme", "value": "dark" },
                { "name": "prefers-reduced-motion", "value": "reduce" },
            ] })
        );
        assert_eq!(Media::default().params(), json!({ "features": [] }));
        let err = media.with(&json!({ "reducedMotion": "less" }), "newPage").unwrap_err();
        assert_eq!(err, "newPage: reducedMotion is reduce or no-preference, not less");
        assert!(media.with(&json!({ "colorScheme": "blue" }), "setEmulation").is_err());
    }

    #[test]
    fn emulated_device_checks_size_scale_and_flags() {
        let valid = json!({ "width": 412, "height": 915 });
        let device = Device::parse(&valid, "newPage").unwrap();
        assert_eq!(device.metrics["deviceScaleFactor"], 1.0);
        assert_eq!(device.metrics["mobile"], false);
        assert!(!device.touch);

        for (key, value) in [
            ("width", json!(0)),
            ("height", json!(-1)),
            ("deviceScaleFactor", json!(0)),
            ("mobile", json!("yes")),
            ("touch", json!(5)),
        ] {
            let mut invalid = valid.clone();
            invalid[key] = value.clone();
            let err = Device::parse(&invalid, "newPage").unwrap_err();
            assert!(err.starts_with(&format!("newPage: device.{key}")), "{err}");
            assert!(err.ends_with(&format!("got {value}")), "{err}");
        }
        assert!(Device::parse(&Value::Null, "newPage").is_err());
    }

    #[test]
    fn emulated_throttles_check_values_and_distinguish_omitted_from_off() {
        let omitted = Emulation::parse(&json!({}), "setEmulation").unwrap();
        assert!(omitted.device.is_none() && omitted.cpu_throttle.is_none() && omitted.network.is_none());
        let profile = json!({ "latencyMs": 400, "downloadKbps": 1600, "uploadKbps": 400 });
        let set = Emulation::parse(&json!({ "cpuThrottle": 4, "network": profile }), "newPage").unwrap();
        assert_eq!(set.cpu_throttle, Some(4.0));
        assert_eq!(
            set.network.unwrap(),
            json!({
                "offline": false, "latency": 400.0, "downloadThroughput": 200_000.0, "uploadThroughput": 50_000.0,
            })
        );
        for off in [json!(false), Value::Null] {
            let set = Emulation::parse(&json!({ "cpuThrottle": 1, "network": off }), "setEmulation").unwrap();
            assert_eq!(set.cpu_throttle, Some(1.0));
            assert_eq!(
                set.network.unwrap(),
                json!({
                    "offline": false, "latency": 0, "downloadThroughput": -1, "uploadThroughput": -1,
                })
            );
        }
        for value in [json!(0.5), json!("fast"), Value::Null] {
            let err = Emulation::parse(&json!({ "cpuThrottle": value }), "setEmulation").unwrap_err();
            assert!(
                err.starts_with("setEmulation: cpuThrottle") && err.ends_with(&format!("got {value}")),
                "{err}"
            );
        }
        for key in ["latencyMs", "downloadKbps", "uploadKbps"] {
            let mut invalid = profile.clone();
            invalid[key] = json!(-2);
            let err = Emulation::parse(&json!({ "network": invalid }), "setEmulation").unwrap_err();
            assert!(
                err.starts_with(&format!("setEmulation: network.{key}")) && err.ends_with("got -2"),
                "{err}"
            );
        }
        assert!(Emulation::parse(&json!({ "network": true }), "setEmulation").is_err());
        assert!(Emulation::parse(&json!({ "network": {} }), "setEmulation").is_err());
    }

    #[test]
    fn a_js_pattern_carries_its_flags() {
        let re = regex_of("favicon\\.ico", "i").unwrap();
        assert!(re.is_match("response: 404 Not Found http://x/FAVICON.ico"));
        assert!(regex_of("(", "").is_err());
    }

    #[test]
    fn output_names_are_plain_and_get_their_extension() {
        let dir = std::env::temp_dir().join(format!("moqui-browser-names-{}", std::process::id()));
        assert_eq!(
            output_file(&dir, "Find Order", Some("png")).unwrap(),
            dir.join("Find-Order.png")
        );
        assert_eq!(
            output_file(&dir, "order.PDF", Some("pdf")).unwrap(),
            dir.join("order.PDF")
        );
        assert!(output_file(&dir, "../x", Some("png")).is_err());
        assert!(output_file(&dir, ".hidden", Some("png")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
