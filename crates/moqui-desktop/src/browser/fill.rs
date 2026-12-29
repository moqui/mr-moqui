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

//! Fill in a web tab (plans/archive/Autofill-Tools.md §3.4, §3.6): on the user's act in the chrome (its key button, or the
//! fill key), the host finds the sign-in fields of the tab in front, in an isolated world of each frame of the page's
//! own site, so the page's scripts neither see nor change what is done there; it reads the top document's and the
//! frame's addresses from Chromium (`Page.getFrameTree`), never from the page, and a frame whose document is not of its
//! address' origin ([`own_origin`], a sandboxed one) is left out; the picker lists the host session's
//! items that match ([`moqui_client::vault::host`], `moqui_vault::fill`). At the fill it reads the frame again and
//! fills only the document it checked (its frame id and loader id): each value is set in the isolated world by the
//! script that finds its field ([`PUT_SCRIPT`]), never typed at whatever has the focus. A vault others hold records the
//! fill (`record#VaultItemUse`). An item with a code seed then offers its code for a `one-time-code` field. A details
//! form fills from the vault's identities and contacts, or from a contact of the apps (§3.8, "Fill from a contact"):
//! the record the server's fill sources answer the user (`moqui/fill/sources`), fetched by the host when the user picks
//! it, filled by the same tokens.

use std::collections::HashMap;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use moqui_client::vault::host::VaultRest;
use serde_json::{json, Value};
use tauri::{AppHandle, Manager, Webview};
use tauri_runtime_cef::{allocate_devtools_message_id, DevToolsProtocol, WebviewCefExt};

use crate::tools::host::host;

/// How long a DevTools request may take.
const TIMEOUT: Duration = Duration::from_secs(5);
/// The isolated world's name.
const WORLD: &str = "moqui-fill";
/// How long a scan stays good for its fill.
const SCAN_FOR: Duration = Duration::from_secs(300);
/// The apps' fill sources on the server (`org.moqui.ui.ShellServices.get#FillRecords`, §3.8).
const FILL_SOURCES: &str = "moqui/fill/sources";
/// The most contacts a search lists.
const CONTACTS_MAX: u64 = 10;
/// The longest search sent.
const CONTACT_QUERY_MAX: usize = 100;
/// The codes found in the user's texts of the last minutes (`ChatPrivacyServices.get#RecentCodes`, §3.7).
const TEXT_CODES: &str = "moqui/fill/codes";

/// Finds the fields in an isolated world of a frame and keeps them there (its globals are not the page's): the
/// password (current, not new), the username (by its token, else the text field before the password in its form,
/// else an email field), and a one-time-code field. Only visible, enabled, writable fields; of a profile or payment
/// form those the person can see alone (`drawn`: not transparent, clipped away, off the page, or under something else),
/// as each is filled without being asked for by itself. Answers what it found, whether the frame has the focus, and the
/// document's origin, read in this world, where the page changes nothing (`null` for a sandboxed document's).
pub(crate) const FIND_SCRIPT: &str = r#"(() => {
  const PROFILE = ["name", "given-name", "family-name", "organization", "email", "tel", "street-address", "address-line1",
    "address-line2", "address-level2", "address-level1", "postal-code", "country", "country-name", "cc-name", "cc-type",
    "cc-number", "cc-exp", "cc-exp-month", "cc-exp-year", "cc-csc"];
  const shown = (el) => { const r = el.getBoundingClientRect(); const s = getComputedStyle(el);
    return r.width > 0 && r.height > 0 && s.visibility !== "hidden" && s.display !== "none" && !el.disabled && !el.readOnly; };
  const drawn = (el) => {
    const own = el.getBoundingClientRect();
    // what of its box can be seen, once what holds it is scrolled, and what of it is seen now
    const seen = { left: own.left, right: own.right, top: own.top, bottom: own.bottom }, now = Object.assign({}, seen);
    let opacity = 1;
    for (let at = el; at && at !== document.documentElement; at = at.parentElement) {
      const s = getComputedStyle(at);
      opacity *= Number(s.opacity);
      if ((s.clip !== "auto" && /absolute|fixed/.test(s.position)) || /^(inset\((50|100)%|circle\(0)/.test(s.clipPath)) return false;
      if (at === el || at === document.body) continue;
      const box = at.getBoundingClientRect();
      for (const [near, far, overflow, scrolled] of [["left", "right", s.overflowX, at.scrollLeft], ["top", "bottom", s.overflowY, at.scrollTop]]) {
        if (overflow === "visible") continue;
        now[near] = Math.max(now[near], box[near]); now[far] = Math.min(now[far], box[far]);
        if (overflow === "auto" || overflow === "scroll") {
          if (s.direction !== "rtl" && seen[far] - box[near] + scrolled <= 0) return false;
          seen[near] = box[near]; seen[far] = box[far];
        } else {
          seen[near] = Math.max(seen[near], box[near]); seen[far] = Math.min(seen[far], box[far]);
        }
      }
    }
    if (opacity < 0.1 || seen.right - seen.left < 3 || seen.bottom - seen.top < 3) return false;
    const page = document.scrollingElement || document.documentElement;
    const rtl = getComputedStyle(page).direction === "rtl";
    const x = seen.right + scrollX, y = seen.bottom + scrollY;
    if (y <= 0 || (!rtl && x <= 0) || seen.top + scrollY >= page.scrollHeight || (!rtl && seen.left + scrollX >= page.scrollWidth)) return false;
    // what is at its place now, where the window shows it: the field, its label, or a see-through text laid over it
    const clear = (hit) => { const s = getComputedStyle(hit); return s.backgroundImage === "none" && /^(transparent|rgba\(.*, 0\))$/.test(s.backgroundColor); };
    const hits = [0.5, 0.2, 0.8].map((part) => [own.left + own.width * part, own.top + own.height / 2])
      .filter(([px, py]) => px >= Math.max(0, now.left) && py >= Math.max(0, now.top) && px < Math.min(innerWidth, now.right) && py < Math.min(innerHeight, now.bottom))
      .map(([px, py]) => document.elementFromPoint(px, py));
    return !hits.length || hits.some((hit) => hit && (hit === el || (hit !== el.parentElement && el.parentElement.contains(hit) && clear(hit))
      || Array.from(el.labels || []).some((label) => label.contains(hit))));
  };
  const tokens = (el) => String(el.getAttribute("autocomplete") || "").toLowerCase().split(/\s+/);
  const inputs = Array.from(document.querySelectorAll("input")).filter(shown);
  const pass = inputs.find((el) => el.type === "password" && tokens(el).includes("current-password"))
    || inputs.find((el) => el.type === "password" && !tokens(el).includes("new-password")) || null;
  let user = inputs.find((el) => tokens(el).includes("username")) || null;
  if (!user && pass) {
    const scope = pass.form || document;
    const before = Array.from(scope.querySelectorAll("input")).filter(shown)
      .filter((el) => ["text", "email", "tel", ""].includes(el.type) && (el.compareDocumentPosition(pass) & Node.DOCUMENT_POSITION_FOLLOWING));
    user = before[before.length - 1] || null;
  }
  if (!user) user = inputs.find((el) => el.type === "email") || null;
  const otp = inputs.find((el) => tokens(el).includes("one-time-code")) || null;
  // a profile or payment form's fields, each by the token that names it (the first of each)
  const named = {};
  for (const el of Array.from(document.querySelectorAll("input, select")).filter(shown).filter(drawn)) {
    for (const token of tokens(el)) if (PROFILE.includes(token) && !named[token]) named[token] = el;
  }
  // a new password and its confirmation (a sign-up or a change): the generator's
  const fresh = inputs.filter((el) => el.type === "password" && tokens(el).includes("new-password"));
  window.__moquiFill = { user, pass, otp, named, fresh };
  return { user: !!user, pass: !!pass, otp: !!otp, focused: document.hasFocus(), tokens: Object.keys(named), fresh: fresh.length,
    origin: self.origin };
})()"#;

/// Which field of the scanned document a value goes into.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Field<'a> {
    /// The sign-in's, by the scan's name for it: `user` or `pass`.
    Kept(&'a str),
    /// A one-time code's: the one the scan kept, else one the document has now (a page that asks for the code after
    /// the sign-in, in the same document), else the text field in focus there.
    Code,
    /// The one a form names by this autocomplete token.
    Named(&'a str),
    /// The new password's, or its confirmation's.
    Fresh(usize),
}

impl Field<'_> {
    /// The field in the scan's world, where `f` is what the scan kept.
    fn expression(self) -> String {
        match self {
            Self::Kept(name) => format!("f[{}]", json!(name)),
            Self::Code => "code()".to_string(),
            Self::Named(token) => format!("f.named && f.named[{}]", json!(token)),
            Self::Fresh(at) => format!("f.fresh && f.fresh[{at}]"),
        }
    }
}

/// Sets a field's value in the one script that finds it, in the scan's world, whose `value` setter is the browser's
/// own whatever the page did to its: so the value goes into that field of that document, and nowhere else when the
/// focus moves. Then the events of a field the browser filled, which a page's own code follows. A `<select>` takes
/// the option whose value or text is the value (case aside, and a month's number with or without its 0); a code for
/// boxes of one character each is put one to a box. Answers `set`, `none` (a `<select>` with no such option) or `gone`.
const PUT_SCRIPT: &str = r#"
  const f = window.__moquiFill || {};
  const writable = (el) => !!el && el.isConnected && el.ownerDocument === document && !el.disabled && !el.readOnly;
  const code = () => {
    if (writable(f.otp)) return f.otp;
    const typed = (el) => writable(el) && el.tagName === "INPUT" && ["text", "tel", "number", "password", ""].includes(el.type);
    const asked = Array.from(document.querySelectorAll("input[autocomplete]")).find((el) => typed(el)
      && el.getClientRects().length && el.autocomplete.toLowerCase().split(/\s+/).includes("one-time-code"));
    return asked || (typed(document.activeElement) ? document.activeElement : null);
  };
  const tell = (el, event) => el.dispatchEvent(event);
  const changed = (el) => tell(el, new Event("change", { bubbles: true }));
  const put = (el, text) => {
    el.value = el.maxLength > 1 ? text.slice(0, el.maxLength) : text;
    tell(el, new InputEvent("input", { bubbles: true, composed: true, inputType: "insertReplacementText", data: text }));
    changed(el);
  };
  const el = field();
  if (!writable(el)) return "gone";
  if (el.tagName === "SELECT") {
    const want = value.toLowerCase(), bare = want.replace(/^0+/, "");
    const option = Array.from(el.options).find((o) => [o.value, o.text].some((v) => { const t = String(v).trim().toLowerCase();
      return t === want || (bare && t.replace(/^0+/, "") === bare); }));
    if (!option) return "none";
    el.value = option.value;
    tell(el, new Event("input", { bubbles: true }));
    changed(el);
    return "set";
  }
  el.focus();
  if (!writable(el)) return "gone";
  if (el.maxLength === 1 && value.length > 1) {
    const all = Array.from((el.form || document).querySelectorAll("input")).filter((one) => one.maxLength === 1 && writable(one));
    const boxes = all.slice(all.indexOf(el), all.indexOf(el) + value.length);
    if (boxes.length < value.length) return "gone";
    boxes.forEach((box, at) => { if (writable(box)) put(box, value[at]); });
    return "set";
  }
  put(el, value);
  return "set";
"#;

/// The script that puts `value` into `field` ([`PUT_SCRIPT`]).
pub(crate) fn put_script(field: Field<'_>, value: &str) -> String {
    format!(
        "(() => {{ const value = {}; const field = () => {};{PUT_SCRIPT}}})()",
        json!(value),
        field.expression()
    )
}

/// A frame of the page, as Chromium names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Frame {
    pub(crate) id: String,
    pub(crate) loader: String,
    pub(crate) url: String,
}

/// The frames of a `Page.getFrameTree` answer, the main frame first.
pub(crate) fn frames(tree: &Value) -> Vec<Frame> {
    fn walk(node: &Value, out: &mut Vec<Frame>) {
        let frame = &node["frame"];
        let text = |name: &str| frame[name].as_str().unwrap_or("").to_string();
        if !text("id").is_empty() {
            out.push(Frame {
                id: text("id"),
                loader: text("loaderId"),
                url: text("url"),
            });
        }
        for child in node["childFrames"].as_array().map(Vec::as_slice).unwrap_or_default() {
            walk(child, out);
        }
    }
    let mut out = Vec::new();
    walk(&tree["frameTree"], &mut out);
    out
}

/// What a frame's scan found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Found {
    pub(crate) user: bool,
    pub(crate) pass: bool,
    pub(crate) otp: bool,
    pub(crate) focused: bool,
    /// The autocomplete tokens of a profile's or a card's fields the form has (§3.8).
    pub(crate) tokens: Vec<String>,
    /// How many new-password fields it has (§3.6, the generator).
    pub(crate) fresh: usize,
    /// The document's own origin ([`own_origin`]).
    pub(crate) origin: String,
}

impl Found {
    fn from_json(value: &Value) -> Found {
        let flag = |name: &str| value[name].as_bool().unwrap_or(false);
        Found {
            user: flag("user"),
            pass: flag("pass"),
            otp: flag("otp"),
            focused: flag("focused"),
            origin: value["origin"].as_str().unwrap_or("").to_string(),
            fresh: value["fresh"]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .unwrap_or(0),
            tokens: value["tokens"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default()
                .iter()
                .filter_map(|token| token.as_str().map(str::to_string))
                .collect(),
        }
    }

    /// The form takes a card: one of its fields is named `cc-…`.
    pub(crate) fn card(&self) -> bool {
        self.tokens.iter().any(|token| token.starts_with("cc-"))
    }

    /// What a frame of another site may fill: a card's fields alone, nothing of a sign-in or a person's details.
    pub(crate) fn card_only(self) -> Found {
        Found {
            user: false,
            pass: false,
            otp: false,
            fresh: 0,
            tokens: self
                .tokens
                .into_iter()
                .filter(|token| token.starts_with("cc-"))
                .collect(),
            focused: self.focused,
            origin: self.origin,
        }
    }

    /// The form takes a person's details: a field named by a profile token.
    pub(crate) fn profile(&self) -> bool {
        self.tokens.iter().any(|token| !token.starts_with("cc-"))
    }

    fn any(&self) -> bool {
        self.user || self.pass || self.otp || self.fresh > 0 || !self.tokens.is_empty()
    }
}

/// The frame to fill: of the frames scanned that found a field, the focused one, else the first with a password,
/// else the first with any field.
pub(crate) fn pick(scanned: &[(usize, Found)]) -> Option<usize> {
    let with_fields = || scanned.iter().filter(|(_, found)| found.any());
    with_fields()
        .find(|(_, found)| found.focused)
        .or_else(|| with_fields().find(|(_, found)| found.pass))
        .or_else(|| with_fields().next())
        .map(|(at, _)| *at)
}

/// The origin of a URL, `scheme://host[:port]`: what the item gets when the user adds the site to it.
pub(crate) fn origin_of(url: &str) -> Option<String> {
    let parsed = tauri::Url::parse(url).ok()?;
    matches!(parsed.scheme(), "http" | "https").then(|| parsed.origin().ascii_serialization())
}

/// Whether a document at `url` is of that address' origin: `origin` is its own as Chromium gives it in an isolated
/// world (`self.origin`), which is `null` for a document in a sandbox without `allow-same-origin` (what others wrote,
/// served from a site's own host), so nothing kept for the site goes into it.
pub(crate) fn own_origin(url: &str, origin: &str) -> bool {
    origin_of(url).is_some_and(|of_url| of_url == origin)
}

/// A scan the picker fills from: the tab, the frame and its document, the isolated world that holds the fields.
#[derive(Clone, Debug)]
pub(crate) struct Scan {
    pub(crate) tab: u32,
    pub(crate) frame: Frame,
    pub(crate) top_url: String,
    pub(crate) context: i64,
    pub(crate) found: Found,
    /// The DevTools session of the frame's own target, for a frame of another site in a process of its own (a
    /// payment provider's card frame): its fields are read and filled through it.
    pub(crate) session: Option<String>,
    at: std::time::Instant,
}

/// The DevTools requests waiting for their answers, by message id.
type Waiting = Arc<Mutex<HashMap<i32, Sender<Result<Value, String>>>>>;

/// The DevTools sessions of a tab's frames that are targets of their own (out-of-process frames of other sites), by
/// their target id, which is the frame's id.
type Sessions = Arc<Mutex<HashMap<String, String>>>;

/// What a tab's DevTools observer keeps: the requests waiting, the frames' sessions, and the runtime's other
/// events' listeners (a passkey request, §3.13).
#[derive(Clone, Default)]
pub(crate) struct Observed {
    waiting: Waiting,
    sessions: Sessions,
    pub(crate) events: Arc<Mutex<Vec<EventListener>>>,
}

/// A listener of a tab's DevTools events: the method and its params.
pub(crate) type EventListener = Arc<dyn Fn(&str, &Value) + Send + Sync>;

/// The fills' state: each tab's DevTools observer, and the scans by id.
#[derive(Default)]
pub(crate) struct Fills {
    observed: Mutex<HashMap<String, Observed>>,
    scans: Mutex<HashMap<u64, Scan>>,
    next: Mutex<u64>,
}

/// A tab's DevTools: requests sent and their answers waited for, off the main thread; in the tab's own target, or in
/// the session of one of its frames' targets.
#[derive(Clone)]
pub(crate) struct Devtools {
    webview: Webview,
    observed: Observed,
    session: Option<String>,
}

impl Devtools {
    fn of(app: &AppHandle, webview: Webview) -> Result<Devtools, String> {
        let fills = app.state::<Fills>();
        let (observed, new) = {
            let mut kept = moqui_lib::sync::lock(&fills.observed);
            match kept.get(webview.label()) {
                Some(observed) => (observed.clone(), false),
                None => {
                    let observed = Observed::default();
                    let seen = observed.clone();
                    webview
                        .on_dev_tools_protocol(move |message| observe(&seen, message))
                        .map_err(|err| format!("the tab has no DevTools protocol: {err}"))?;
                    kept.insert(webview.label().to_string(), observed.clone());
                    (observed, true)
                }
            }
        };
        let devtools = Devtools {
            webview,
            observed,
            session: None,
        };
        if new {
            // the frames of other sites in processes of their own are targets of their own: their sessions come in
            // Target.attachedToTarget, on the same connection (flat)
            match devtools.call(
                "Target.setAutoAttach",
                json!({ "autoAttach": true, "waitForDebuggerOnStart": false, "flatten": true }),
            ) {
                Ok(_) => {}
                Err(err) => tracing::debug!("The tab's frames are not attached: {err}"),
            }
        }
        Ok(devtools)
    }

    /// The same tab's DevTools in the session of a frame's target (`None`: the tab's own).
    pub(crate) fn in_session(&self, session: Option<String>) -> Devtools {
        Devtools {
            session,
            ..self.clone()
        }
    }

    /// Listen to the tab's DevTools events (a passkey request's binding, §3.13), for as long as the tab is there.
    pub(crate) fn listen(&self, listener: EventListener) {
        moqui_lib::sync::lock(&self.observed.events).push(listener);
    }

    /// The sessions of the tab's frame targets: `(target id, session id)`.
    pub(crate) fn sessions(&self) -> Vec<(String, String)> {
        moqui_lib::sync::lock(&self.observed.sessions)
            .iter()
            .map(|(target, session)| (target.clone(), session.clone()))
            .collect()
    }

    /// The session of frame `frame`'s own target, if it has one.
    pub(crate) fn session_of(&self, frame: &str) -> Option<String> {
        moqui_lib::sync::lock(&self.observed.sessions).get(frame).cloned()
    }

    /// Send `method` and wait for its answer; never on the main thread.
    pub(crate) fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        let id = allocate_devtools_message_id().map_err(|err| err.to_string())?;
        let (sender, answer) = std::sync::mpsc::channel();
        moqui_lib::sync::lock(&self.observed.waiting).insert(id, sender);
        let mut message = json!({ "id": id, "method": method, "params": params });
        if let Some(session) = &self.session {
            message["sessionId"] = json!(session);
        }
        let message = message.to_string();
        let sent = self.webview.send_dev_tools_message(message.as_bytes());
        let answered = sent.map_err(|err| err.to_string()).and_then(|()| {
            answer
                .recv_timeout(TIMEOUT)
                .map_err(|_| "the page did not answer".to_string())?
        });
        moqui_lib::sync::lock(&self.observed.waiting).remove(&id);
        answered.map_err(|err| format!("{method}: {err}"))
    }

    /// A new isolated world in `frame`: its execution context id.
    pub(crate) fn world(&self, frame: &str) -> Result<i64, String> {
        let made = self.call(
            "Page.createIsolatedWorld",
            json!({ "frameId": frame, "worldName": WORLD, "grantUniveralAccess": false }),
        )?;
        made["executionContextId"]
            .as_i64()
            .ok_or_else(|| "no isolated world".to_string())
    }

    pub(crate) fn evaluate(&self, context: i64, expression: &str) -> Result<Value, String> {
        let answer = self.call(
            "Runtime.evaluate",
            json!({ "expression": expression, "contextId": context, "returnByValue": true }),
        )?;
        if answer["exceptionDetails"].is_object() {
            return Err("the page's frame refused the script".to_string());
        }
        Ok(answer["result"]["value"].clone())
    }

    pub(crate) fn frames(&self) -> Result<Vec<Frame>, String> {
        Ok(frames(&self.call("Page.getFrameTree", json!({}))?))
    }
}

/// A message of a tab's DevTools: a result to its waiting request, a frame's target attached or gone, an event to
/// its listeners.
fn observe(observed: &Observed, message: DevToolsProtocol) {
    match message {
        DevToolsProtocol::MethodResult {
            message_id,
            success,
            result,
        } => {
            if let Some(sender) = moqui_lib::sync::lock(&observed.waiting).remove(&message_id) {
                let answer = if success {
                    serde_json::from_slice(&result).map_err(|err| err.to_string())
                } else {
                    Err(String::from_utf8_lossy(&result).into_owned())
                };
                let _ = sender.send(answer);
            }
        }
        DevToolsProtocol::Event { method, params } => {
            let params: Value = serde_json::from_slice(&params).unwrap_or(Value::Null);
            match method.as_str() {
                "Target.attachedToTarget" if params["targetInfo"]["type"] == json!("iframe") => {
                    if let (Some(target), Some(session)) =
                        (params["targetInfo"]["targetId"].as_str(), params["sessionId"].as_str())
                    {
                        moqui_lib::sync::lock(&observed.sessions).insert(target.to_string(), session.to_string());
                    }
                }
                "Target.detachedFromTarget" => {
                    if let Some(session) = params["sessionId"].as_str() {
                        moqui_lib::sync::lock(&observed.sessions).retain(|_, kept| kept != session);
                    }
                }
                _ => {}
            }
            let listeners = moqui_lib::sync::lock(&observed.events).clone();
            for listener in listeners {
                listener(&method, &params);
            }
        }
        // a reply of a frame target's session comes only raw (CEF classifies the tab's own): delivered by its id
        DevToolsProtocol::Message(raw) => {
            let Ok(message) = serde_json::from_slice::<Value>(&raw) else {
                return;
            };
            let (Some(id), true) = (message["id"].as_i64(), message["sessionId"].is_string()) else {
                return;
            };
            let Ok(id) = i32::try_from(id) else {
                return;
            };
            if let Some(sender) = moqui_lib::sync::lock(&observed.waiting).remove(&id) {
                let answer = if message["error"].is_object() {
                    Err(message["error"].to_string())
                } else {
                    Ok(message["result"].clone())
                };
                let _ = sender.send(answer);
            }
        }
    }
}

pub(crate) fn tab_devtools(app: &AppHandle, tab: u32) -> Result<Devtools, String> {
    let webview = super::webview_of(app, tab).ok_or("No such tab")?;
    Devtools::of(app, webview)
}

/// The DevTools of one of the app's own pages ([`crate::bridge::capture_page`]).
pub(crate) fn page_devtools(app: &AppHandle, webview: Webview) -> Result<Devtools, String> {
    Devtools::of(app, webview)
}

/// The DevTools of a scan's frame: the tab's, or its frame's own target's session.
fn scan_devtools(app: &AppHandle, scan: &Scan) -> Result<Devtools, String> {
    Ok(tab_devtools(app, scan.tab)?.in_session(scan.session.clone()))
}

/// Scan the tab in front: its frames of the page's own site, for sign-in fields; then what the host session has for
/// the frame chosen. Answers the picker's state.
pub(crate) fn scan(app: &AppHandle) -> Result<Value, String> {
    let tab = moqui_lib::sync::lock(&super::browser(app).tabs)
        .front
        .ok_or("No web tab is in front")?;
    let devtools = tab_devtools(app, tab)?;
    let mut frames = devtools.frames()?;
    let top = frames.first().cloned().ok_or("The page has no frame")?;
    // a frame in a process of its own (another site's) is not in the page target's tree: its own target's root frame
    for (target, session) in devtools.sessions() {
        if frames.iter().any(|frame| frame.id == target) {
            continue;
        }
        match devtools.in_session(Some(session)).frames() {
            Ok(theirs) => frames.extend(theirs.into_iter().take(1)),
            Err(err) => tracing::debug!("A frame target of the tab was not read: {err}"),
        }
    }
    let mut scanned = Vec::new();
    let mut contexts = Vec::new();
    for (at, frame) in frames.iter().enumerate() {
        // a frame of another site gets no sign-in and no details (§3.4): only its card fields are looked at (a
        // payment provider's frame), through its own target when it is in a process of its own; the fill then wants
        // both https
        let cross_site = !moqui_client::vault::host::same_site(&top.url, &frame.url);
        let session = if cross_site {
            devtools.session_of(&frame.id).or_else(|| {
                // a target attached just now may still be on its way
                std::thread::sleep(Duration::from_millis(200));
                devtools.session_of(&frame.id)
            })
        } else {
            None
        };
        let frame_devtools = devtools.in_session(session.clone());
        let Ok(context) = frame_devtools.world(&frame.id) else {
            continue;
        };
        match frame_devtools.evaluate(context, FIND_SCRIPT) {
            Ok(found) => {
                let mut found = Found::from_json(&found);
                if !own_origin(&frame.url, &found.origin) {
                    continue;
                }
                if cross_site {
                    found = found.card_only();
                }
                scanned.push((at, found));
                contexts.push((at, context, session));
            }
            Err(err) => tracing::debug!("A frame of the tab was not scanned: {err}"),
        }
    }
    let Some(at) = pick(&scanned) else {
        return Ok(json!({ "found": false, "site": origin_of(&top.url) }));
    };
    let found = scanned
        .iter()
        .find(|(i, _)| *i == at)
        .map(|(_, f)| f.clone())
        .unwrap_or_default();
    let (context, session) = contexts
        .iter()
        .find(|(i, _, _)| *i == at)
        .map_or((0, None), |(_, c, session)| (*c, session.clone()));
    let frame = frames[at].clone();
    let fills = app.state::<Fills>();
    let id = {
        let mut next = moqui_lib::sync::lock(&fills.next);
        *next += 1;
        *next
    };
    let scan = Scan {
        tab,
        frame,
        top_url: top.url.clone(),
        context,
        found,
        session,
        at: std::time::Instant::now(),
    };
    let answer = picker(app, id, &scan);
    let mut scans = moqui_lib::sync::lock(&fills.scans);
    scans.retain(|_, kept| kept.at.elapsed() < SCAN_FOR);
    scans.insert(id, scan);
    answer
}

/// The picker's state for a scan: locked, or the matches with what matched, and the site.
fn picker(app: &AppHandle, id: u64, scan: &Scan) -> Result<Value, String> {
    let host = host(app)?;
    let vaults = host.vaults();
    let status = vaults.host_status(&host.account);
    let site = origin_of(&scan.frame.url);
    // both https: a card fills nothing else, and the picker says so of the rest
    let secure = scan.top_url.starts_with("https://") && scan.frame.url.starts_with("https://");
    // a one-time-code field: the codes of the user's recent texts beside it, as with the vault locked (§3.7)
    let text_codes = if scan.found.otp { text_codes(app) } else { Vec::new() };
    if status["open"] != json!(true) {
        // a contact of the apps fills with the vault locked (§3.8)
        return Ok(json!({ "found": true, "scan": id, "locked": true, "site": site,
                          "fields": { "tokens": scan.found.tokens, "otp": scan.found.otp }, "cardSecure": secure,
                          "textCodes": text_codes }));
    }
    let matches: Vec<Value> = vaults
        .host_matches(&host.account, &scan.top_url, &scan.frame.url)
        .into_iter()
        .map(|(item, candidate)| {
            let mut shown = item.to_json();
            shown["matched"] = json!(candidate.uri);
            shown["insecure"] = json!(candidate.insecure);
            shown
        })
        .collect();
    let others: Vec<Value> = vaults
        .host_search(&host.account, "")
        .into_iter()
        .filter(|item| item.item_type == "login")
        .map(|item| item.to_json())
        .collect();
    // a form of a person's details or of a card: the vault's identities and contacts, or its cards (§3.8)
    let of_types = |types: &[&str]| -> Vec<Value> {
        vaults
            .host_search(&host.account, "")
            .into_iter()
            .filter(|item| types.contains(&item.item_type.as_str()))
            .map(|item| item.to_json())
            .collect()
    };
    let profiles = if scan.found.profile() {
        of_types(&["identity", "contact"])
    } else {
        Vec::new()
    };
    let cards = if scan.found.card() {
        of_types(&["card"])
    } else {
        Vec::new()
    };
    // a card's frame of another site (a payment provider's): both sites named, and the user asked (§3.4)
    let card_frame = (!moqui_client::vault::host::same_site(&scan.top_url, &scan.frame.url)).then(|| {
        let origin = |url: &str| origin_of(url).unwrap_or_default();
        json!({ "top": super::site::site_names(&origin(&scan.top_url)),
                "frame": super::site::site_names(&origin(&scan.frame.url)) })
    });
    // where a sign-in may be saved: the vaults open here
    let open_vaults: Vec<Value> = status["vaults"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter(|vault| vault["open"] == json!(true))
        .map(|vault| json!({ "vaultId": vault["vaultId"], "name": vault["name"] }))
        .collect();
    Ok(
        json!({ "found": true, "scan": id, "locked": false, "site": site, "fields": {
                 "user": scan.found.user, "pass": scan.found.pass, "otp": scan.found.otp, "tokens": scan.found.tokens,
                 "fresh": scan.found.fresh },
               "matches": matches, "others": others, "profiles": profiles, "cards": cards, "cardSecure": secure,
               "vaults": open_vaults, "textCodes": text_codes, "cardFrame": card_frame }),
    )
}

fn kept_scan(app: &AppHandle, id: u64) -> Result<Scan, String> {
    moqui_lib::sync::lock(&app.state::<Fills>().scans)
        .get(&id)
        .filter(|scan| scan.at.elapsed() < SCAN_FOR)
        .cloned()
        .ok_or_else(|| "Fill again: the page was read too long ago".to_string())
}

/// The frame the scan checked, read again: still there, still the same document (§3.4, checked again at the fill).
/// The top document from the tab's own target; a frame of its own target from that target's.
fn checked_again(devtools: &Devtools, scan: &Scan) -> Result<(), String> {
    let now = devtools.in_session(None).frames()?;
    let top_same = now.first().is_some_and(|top| top.url == scan.top_url);
    let in_frame = if devtools.session.is_some() {
        devtools.frames()?
    } else {
        now
    };
    let frame_same = in_frame
        .iter()
        .any(|frame| frame.id == scan.frame.id && frame.loader == scan.frame.loader && frame.url == scan.frame.url);
    if top_same && frame_same {
        Ok(())
    } else {
        Err("The page changed since it was read: fill again".to_string())
    }
}

/// Put `text` into `field` of the scan's document; whether it was there to take it.
fn put(devtools: &Devtools, scan: &Scan, field: Field<'_>, text: &str) -> Result<bool, String> {
    Ok(devtools.evaluate(scan.context, &put_script(field, text))? == json!("set"))
}

/// [`put`] for a sign-in's field, which must be there.
fn insert(devtools: &Devtools, scan: &Scan, field: &str, text: &str) -> Result<(), String> {
    if put(devtools, scan, Field::Kept(field), text)? {
        Ok(())
    } else {
        Err(format!("The {field} field is gone"))
    }
}

/// [`put`] for a one-time code.
fn insert_code(devtools: &Devtools, scan: &Scan, code: &str) -> Result<(), String> {
    if put(devtools, scan, Field::Code, code)? {
        Ok(())
    } else {
        Err("Click into the page's field for the code, then fill it again".to_string())
    }
}

/// Fill the item into the scan's frame: checked again, the username and the password inserted, the use recorded for
/// a vault others hold. Answers whether the item has a code to offer.
pub(crate) fn fill(app: &AppHandle, id: u64, vault_id: &str, item_id: &str) -> Result<Value, String> {
    let scan = kept_scan(app, id)?;
    let host = host(app)?;
    let vaults = host.vaults();
    // an operational item's websites are known only from its body: revealed at this pick (recorded by the server),
    // then checked against the frame as any other (AT4)
    let operational = vaults
        .host_item(&host.account, vault_id, item_id)
        .is_some_and(|item| item.operational);
    if operational {
        vaults.host_reveal(&host.account, host.rest()?, vault_id, item_id)?;
    }
    let (item, candidate) = vaults
        .host_matches(&host.account, &scan.top_url, &scan.frame.url)
        .into_iter()
        .find(|(item, _)| item.vault_id == vault_id && item.item_id == item_id)
        .ok_or(if operational {
            "That operational item is not for this site"
        } else {
            "That item is not for this site: add the site to it first"
        })?;
    let devtools = scan_devtools(app, &scan)?;
    checked_again(&devtools, &scan)?;
    let username = item.shown["username"].as_str().unwrap_or("").to_string();
    if scan.found.user && !username.is_empty() {
        insert(&devtools, &scan, "user", &username)?;
    }
    if scan.found.pass {
        let password = vaults.host_field(&host.account, vault_id, item_id, "password")?;
        // the page may have navigated while the value was opened
        checked_again(&devtools, &scan)?;
        insert(&devtools, &scan, "pass", &password)?;
    }
    if let Ok(rest) = host.rest() {
        if let Err(err) = vaults.host_record_use(rest, &item, "VeItemFill", Some(&candidate.uri)) {
            tracing::warn!("The fill was not recorded in the vault's events: {err}");
        }
    }
    Ok(json!({ "filled": true, "hasCode": item.has_code, "otpField": scan.found.otp }))
}

/// Fill the item's one-time code into the code field of the scan's document ([`Field::Code`]).
pub(crate) fn fill_code(app: &AppHandle, id: u64, vault_id: &str, item_id: &str) -> Result<Value, String> {
    let scan = kept_scan(app, id)?;
    let host = host(app)?;
    let vaults = host.vaults();
    // the item must still be one for this site
    vaults
        .host_matches(&host.account, &scan.top_url, &scan.frame.url)
        .into_iter()
        .find(|(item, _)| item.vault_id == vault_id && item.item_id == item_id)
        .ok_or("That item is not for this site")?;
    let code = vaults.host_code(&host.account, vault_id, item_id)?;
    let text = code["code"].as_str().ok_or("The item has no code")?.to_string();
    let devtools = scan_devtools(app, &scan)?;
    checked_again(&devtools, &scan)?;
    insert_code(&devtools, &scan, &text)?;
    Ok(json!({ "filled": true, "remainingMs": code["remaining_ms"] }))
}

/// The codes found in the user's texts of the last minutes, newest first: `{code, roomName, sentDate}`, the room
/// and the time for the user to tell them apart. None when the server is not reached.
fn text_codes(app: &AppHandle) -> Vec<Value> {
    let asked = host(app).and_then(|host| {
        host.rest()?
            .send_rest("GET", TEXT_CODES, None)
            .map_err(|err| err.to_string())
    });
    match asked {
        Ok(answer) => answer["codeList"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter(|one| one["code"].as_str().is_some_and(is_code))
            .map(|one| json!({ "code": one["code"], "roomName": one["roomName"], "sentDate": one["sentDate"] }))
            .collect(),
        Err(err) => {
            tracing::debug!("No codes from texts: {err}");
            Vec::new()
        }
    }
}

/// A one-time code as texts carry it: 4 to 8 digits (ChatOtp.js).
pub(crate) fn is_code(text: &str) -> bool {
    (4..=8).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_digit())
}

/// Fill a code from a text into the scan's code field: only one the server answers for the user's texts now, so the
/// chrome types nothing else; the frame read again first.
pub(crate) fn fill_text_code(app: &AppHandle, id: u64, code: &str) -> Result<Value, String> {
    let scan = kept_scan(app, id)?;
    if !scan.found.otp {
        return Err("The page has no field for a one-time code".to_string());
    }
    let known = text_codes(app).iter().any(|one| one["code"].as_str() == Some(code));
    if !known {
        return Err("That code is no longer among your recent texts".to_string());
    }
    let devtools = scan_devtools(app, &scan)?;
    checked_again(&devtools, &scan)?;
    insert_code(&devtools, &scan, code)?;
    Ok(json!({ "filled": true }))
}

/// Add the scan's site to the item (a new revision of it, §3.4), then fill it.
pub(crate) fn add_site_and_fill(app: &AppHandle, id: u64, vault_id: &str, item_id: &str) -> Result<Value, String> {
    let scan = kept_scan(app, id)?;
    let origin = origin_of(&scan.frame.url).ok_or("This page has no web address to add")?;
    let host = host(app)?;
    host.vaults()
        .host_add_uri(&host.account, host.rest()?, vault_id, item_id, &origin)?;
    fill(app, id, vault_id, item_id)
}

/// The value an item gives a field a form names by `token` (§3.8, D10): an identity's or a contact's details for the
/// profile tokens, a card's for the `cc-` ones; none for a token the item's type does not fill. `field` reads one of
/// the item's fields (the secret ones opened only when asked for).
pub(crate) fn token_value(item_type: &str, token: &str, field: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let card = item_type == "card";
    let person = matches!(item_type, "identity" | "contact");
    let words = || field("fullName").map(|name| name.split_whitespace().map(str::to_string).collect::<Vec<_>>());
    let value = match token {
        "cc-name" if card => field("cardholder"),
        "cc-type" if card => field("brand"),
        "cc-number" if card => field("number").map(|number| number.chars().filter(char::is_ascii_digit).collect()),
        "cc-csc" if card => field("code"),
        "cc-exp-month" if card => field("expMonth").map(|month| two_digits(&month)),
        "cc-exp-year" if card => field("expYear"),
        "cc-exp" if card => {
            let month = field("expMonth").map(|month| two_digits(&month))?;
            let year = field("expYear")?;
            let short = if year.len() == 4 { year[2..].to_string() } else { year };
            Some(format!("{month}/{short}"))
        }
        "name" if person => field("fullName"),
        "given-name" if person => words().and_then(|words| words.first().cloned()),
        "family-name" if person => words()
            .filter(|words| words.len() > 1)
            .map(|words| words[1..].join(" ")),
        "organization" if person => field("organization"),
        "email" if person => field("email"),
        "tel" if person => field("phone"),
        "street-address" if person => {
            let lines: Vec<String> = ["address1", "address2"].iter().filter_map(|name| field(name)).collect();
            (!lines.is_empty()).then(|| lines.join("\n"))
        }
        "address-line1" if person => field("address1"),
        "address-line2" if person => field("address2"),
        "address-level2" if person => field("city"),
        "address-level1" if person => field("region"),
        "postal-code" if person => field("postalCode"),
        "country" | "country-name" if person => field("country"),
        _ => None,
    };
    value.filter(|value| !value.trim().is_empty())
}

fn two_digits(month: &str) -> String {
    match month.trim().parse::<u8>() {
        Ok(number) if (1..=12).contains(&number) => format!("{number:02}"),
        _ => month.trim().to_string(),
    }
}

/// Fill an identity, a contact or a card into the form the scan read (§3.8): each field it names by a token the item's
/// type fills. A card only into an https frame of an https page. Checked again first, as a sign-in is.
pub(crate) fn fill_profile(app: &AppHandle, id: u64, vault_id: &str, item_id: &str) -> Result<Value, String> {
    let scan = kept_scan(app, id)?;
    let host = host(app)?;
    let vaults = host.vaults();
    let item = vaults
        .host_item(&host.account, vault_id, item_id)
        .ok_or("The vault is locked, or has no such item")?;
    if !matches!(item.item_type.as_str(), "identity" | "contact" | "card") {
        return Err("Only your details or a card fill a form".to_string());
    }
    let secure = |url: &str| url.starts_with("https://");
    if item.item_type == "card" && !(secure(&scan.top_url) && secure(&scan.frame.url)) {
        return Err("A card fills only a secure (https) page".to_string());
    }
    if item.item_type != "card" && !moqui_client::vault::host::same_site(&scan.top_url, &scan.frame.url) {
        return Err("A frame of another site gets no details: only a card, with both sites named".to_string());
    }
    let devtools = scan_devtools(app, &scan)?;
    checked_again(&devtools, &scan)?;
    // a field the summary shows, else opened from the item: a card's number and code, and any field whose name the
    // vault takes for a secret's (a postal code)
    let read = |name: &str| -> Option<String> {
        item.shown[name].as_str().map(str::to_string).or_else(|| {
            vaults
                .host_field(&host.account, vault_id, item_id, name)
                .ok()
                .map(|value| value.to_string())
        })
    };
    let filled = fill_tokens(&devtools, &scan, &|token| token_value(&item.item_type, token, &read))?;
    if filled == 0 {
        return Err("Nothing on the form is one this item fills".to_string());
    }
    if let Ok(rest) = host.rest() {
        if let Err(err) = vaults.host_record_use(rest, &item, "VeItemFill", None) {
            tracing::warn!("The fill was not recorded in the vault's events: {err}");
        }
    }
    Ok(json!({ "filled": filled }))
}

/// Fill each field the scan found by its token with what `value_of` gives that token. Answers how many were filled.
fn fill_tokens(devtools: &Devtools, scan: &Scan, value_of: &dyn Fn(&str) -> Option<String>) -> Result<usize, String> {
    let mut filled = 0;
    for token in &scan.found.tokens {
        let Some(value) = value_of(token) else {
            continue;
        };
        if put(devtools, scan, Field::Named(token), &value)? {
            filled += 1;
        }
    }
    Ok(filled)
}

/// The records the apps' fill sources answer the user for `body` (`text`, `partyId` or `ownOnly`), the user's own
/// first (§3.8).
pub(crate) fn fill_sources(rest: &dyn VaultRest, body: &Value) -> Result<Vec<Value>, String> {
    let answer = rest
        .send_rest("POST", FILL_SOURCES, Some(body))
        .map_err(|err| err.to_string())?;
    Ok(answer["recordList"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter(|record| record["partyId"].is_string() || record["isSelf"] == json!(true))
        .cloned()
        .collect())
}

/// What the picker lists of a record: its id, whether it is the user's own, its label and a line of its details.
pub(crate) fn contact_row(record: &Value) -> Value {
    let text = |name: &str| record[name].as_str().unwrap_or("").trim().to_string();
    let label = [text("label"), text("fullName")]
        .into_iter()
        .find(|value| !value.is_empty())
        .unwrap_or_default();
    let detail: Vec<String> = ["email", "phone", "city"]
        .iter()
        .map(|name| text(name))
        .filter(|value| !value.is_empty())
        .collect();
    json!({ "partyId": record["partyId"], "self": record["isSelf"] == json!(true), "label": label,
            "detail": detail.join(" · ") })
}

/// The contacts of the apps for the picker (§3.8): the user's own first, then those `text` finds.
pub(crate) fn contacts(app: &AppHandle, text: &str) -> Result<Value, String> {
    let host = host(app)?;
    let text: String = text.trim().chars().take(CONTACT_QUERY_MAX).collect();
    let records = fill_sources(host.rest()?, &json!({ "text": text, "limit": CONTACTS_MAX }))?;
    Ok(json!({ "contacts": records.iter().map(contact_row).collect::<Vec<_>>() }))
}

/// The value a record of the apps' fill sources gives a field a form names by `token`: a contact's by the vault's
/// token table ([`token_value`]), with `country` its ISO code where the record has one and `country-name` its name.
pub(crate) fn record_token_value(record: &Value, token: &str) -> Option<String> {
    let text = |name: &str| record[name].as_str().map(str::to_string);
    let read = |name: &str| match (token, name) {
        ("country", "country") => text("countryCode").or_else(|| text("country")),
        _ => text(name),
    };
    token_value("contact", token, &read)
}

/// Fill a record of the apps' fill sources into the form the scan read (§3.8), as [`fill_profile`] fills a vault
/// item: checked again first, then each field by its token.
pub(crate) fn fill_record(app: &AppHandle, id: u64, record: &Value) -> Result<Value, String> {
    let scan = kept_scan(app, id)?;
    let devtools = scan_devtools(app, &scan)?;
    checked_again(&devtools, &scan)?;
    let filled = fill_tokens(&devtools, &scan, &|token| record_token_value(record, token))?;
    if filled == 0 {
        return Err("Nothing on the form is one this contact fills".to_string());
    }
    Ok(json!({ "filled": filled }))
}

/// Fill the contact the user picked (`party_id`, or none for their own details): the record read again from the
/// server, which answers only one the user may see, then filled.
pub(crate) fn fill_contact(app: &AppHandle, id: u64, party_id: Option<&str>) -> Result<Value, String> {
    let scan = kept_scan(app, id)?;
    if !scan.found.profile() {
        return Err("This form takes no one's details".to_string());
    }
    let body = match party_id.map(str::trim).filter(|party| !party.is_empty()) {
        Some(party) => json!({ "partyId": party }),
        None => json!({ "ownOnly": true }),
    };
    let host = host(app)?;
    let record = fill_sources(host.rest()?, &body)?
        .into_iter()
        .next()
        .ok_or("That contact is not one you may see")?;
    fill_record(app, id, &record)
}

/// Reads the form's sign-in from the scan's world: its username, and its password (a new one when the form has one).
const READ_SIGN_IN: &str =
    "(() => { const f = window.__moquiFill || {}; const pass = (f.fresh && f.fresh[0]) || f.pass; \
    return { username: f.user && f.user.isConnected ? String(f.user.value || '') : '', \
             password: pass && pass.isConnected ? String(pass.value || '') : '' }; })()";

/// Save the form's sign-in (§3.6, on the user's ask): a new item in `vault_id`, named by the site, or with `item_id`
/// the matching item's password changed. The form is read again from the document the scan checked.
pub(crate) fn save_sign_in(app: &AppHandle, id: u64, vault_id: &str, item_id: Option<&str>) -> Result<Value, String> {
    let scan = kept_scan(app, id)?;
    let devtools = scan_devtools(app, &scan)?;
    checked_again(&devtools, &scan)?;
    let read = devtools.evaluate(scan.context, READ_SIGN_IN)?;
    let password = zeroize::Zeroizing::new(read["password"].as_str().unwrap_or("").to_string());
    if password.is_empty() {
        return Err("The form has no password to save".to_string());
    }
    let username = read["username"].as_str().unwrap_or("").trim().to_string();
    let host = host(app)?;
    let vaults = host.vaults();
    let rest = host.rest()?;
    match item_id {
        Some(item_id) => {
            // only an item that is for this site
            vaults
                .host_matches(&host.account, &scan.top_url, &scan.frame.url)
                .into_iter()
                .find(|(item, _)| item.vault_id == vault_id && item.item_id == item_id)
                .ok_or("That item is not for this site")?;
            vaults.host_set_password(&host.account, rest, vault_id, item_id, &password)?;
            Ok(json!({ "saved": true, "itemId": item_id }))
        }
        None => {
            let origin = origin_of(&scan.frame.url).ok_or("This page has no web address to save")?;
            let name = tauri::Url::parse(&origin)
                .ok()
                .and_then(|url| url.host_str().map(str::to_string))
                .unwrap_or_else(|| origin.clone());
            let sign_in = moqui_client::vault::host::NewLogin {
                name,
                username,
                password,
                origin,
            };
            let made = vaults.host_new_login(&host.account, rest, vault_id, &sign_in)?;
            Ok(json!({ "saved": true, "itemId": made["itemId"] }))
        }
    }
}

/// Generate a password into the form's new-password fields (and its confirmation); the user then saves
/// it with the sign-in (§3.6). The password goes nowhere else.
pub(crate) fn generate(app: &AppHandle, id: u64) -> Result<Value, String> {
    let scan = kept_scan(app, id)?;
    if scan.found.fresh == 0 {
        return Err("The form has no new-password field".to_string());
    }
    let devtools = scan_devtools(app, &scan)?;
    checked_again(&devtools, &scan)?;
    let password = moqui_client::vault::host::generate_password(20);
    let mut typed = 0;
    for at in 0..scan.found.fresh.min(2) {
        if put(&devtools, &scan, Field::Fresh(at), &password)? {
            typed += 1;
        }
    }
    Ok(json!({ "typed": typed }))
}
