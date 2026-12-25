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

//! The vault as a passkey provider in a web tab (plans/archive/Autofill-Tools.md §3.13, AT8). At each document's start a
//! script in the page's main world ([`WRAPPER`]) wraps `navigator.credentials.create` and `get`: a request for an
//! ES256 public-key credential of the top document goes to the host by a DevTools binding ([`BINDING`]); anything else
//! (another algorithm, a frame, conditional mediation) goes on to Chromium's own.
//!
//! The host takes the request's origin from Chromium (the binding's execution context, its frame in the frame tree, the
//! document's own origin in an isolated world), never from the page, checks the relying party id against it (`moqui_vault::fill::rp_id_valid`), and asks in the
//! chrome: which vault to make a passkey in, which passkey to sign in with. The click is the user's presence and the
//! open vault the verification. The host makes the client data itself (the type, the page's challenge, that origin)
//! and answers the page with what the vault module made (`passkey_create`, `passkey_assert`), after reading the
//! document again: a page that moved meanwhile gets nothing. A page can call the binding itself, but that only asks;
//! nothing is made or signed without the user's pick in the chrome.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use moqui_client::vault::host::PasskeyUser;
use moqui_vault::passkey::{base64url, client_data, from_base64url};
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use super::fill::{origin_of, own_origin, tab_devtools, Devtools};
use crate::tools::host::host;

/// The longest request that is read: a challenge, a user and [`IDS_MAX`] credential ids fit. The wrapper sends no longer
/// one ([`WRAPPER`]'s `LONGEST`), which goes to Chromium's own instead.
const REQUEST_MAX: usize = 128 * 1024;
/// The requests of a tab that wait while one of it is read; more at once are refused ([`TOO_MANY`]).
const REQUESTS_WAITING: usize = 8;
/// The refusals of a tab that wait for their answer; past them a page that floods its host is not answered.
const REFUSALS_WAITING: usize = 64;
/// In a waiting request's place: it is one too many, and answered so.
const TOO_MANY: &str = "tooMany";
/// The longest challenge, as base64url text: a server's own is tens of bytes, a signed one a few thousand.
const CHALLENGE_MAX: usize = 8 * 1024;
/// The most credentials a request names that are looked at.
const IDS_MAX: usize = 64;

/// The binding the wrapper calls with a request.
pub(crate) const BINDING: &str = "__moquiPasskeyAsk";

/// The script at each document's start, in the page's main world: `navigator.credentials` wrapped, once.
pub(crate) const WRAPPER: &str = r#"(() => {
  if (window.__moquiPasskeyAnswer || !navigator.credentials || typeof window.__moquiPasskeyAsk !== "function") return;
  const ask = window.__moquiPasskeyAsk;
  const original = { create: navigator.credentials.create.bind(navigator.credentials),
    get: navigator.credentials.get.bind(navigator.credentials) };
  const pending = new Map();
  const LONGEST = 131072;
  let next = 0;
  const b64 = (data) => { if (data == null) return null;
    const bytes = data instanceof ArrayBuffer ? new Uint8Array(data) : new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
    let text = ""; for (const b of bytes) text += String.fromCharCode(b);
    return btoa(text).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, ""); };
  const buf = (text) => { const bin = atob(String(text).replace(/-/g, "+").replace(/_/g, "/"));
    const out = new Uint8Array(bin.length); for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i); return out.buffer; };
  Object.defineProperty(window, "__moquiPasskeyAnswer", { configurable: false, writable: false, value: (id, answer) => {
    const waiting = pending.get(id); if (!waiting) return; pending.delete(id);
    if (answer.fallback) { waiting.fallback(); return; }
    if (answer.error) { waiting.reject(new DOMException(answer.message || "The request was not allowed", answer.error)); return; }
    const isCreate = answer.kind === "create";
    const response = isCreate ? {
      clientDataJSON: buf(answer.clientDataJSON), attestationObject: buf(answer.attestationObject),
      getAuthenticatorData: () => buf(answer.authenticatorData), getPublicKey: () => buf(answer.publicKey),
      getPublicKeyAlgorithm: () => -7, getTransports: () => ["internal", "hybrid"] } : {
      clientDataJSON: buf(answer.clientDataJSON), authenticatorData: buf(answer.authenticatorData),
      signature: buf(answer.signature), userHandle: answer.userHandle ? buf(answer.userHandle) : null };
    const proto = isCreate ? window.AuthenticatorAttestationResponse : window.AuthenticatorAssertionResponse;
    if (proto) Object.setPrototypeOf(response, proto.prototype);
    const json = () => ({ id: answer.id, rawId: answer.id, type: "public-key", authenticatorAttachment: "platform",
      clientExtensionResults: {}, response: isCreate ? { clientDataJSON: answer.clientDataJSON, attestationObject: answer.attestationObject,
        authenticatorData: answer.authenticatorData, publicKey: answer.publicKey, publicKeyAlgorithm: -7, transports: ["internal", "hybrid"] }
        : { clientDataJSON: answer.clientDataJSON, authenticatorData: answer.authenticatorData, signature: answer.signature,
            userHandle: answer.userHandle || null } });
    const credential = { id: answer.id, rawId: buf(answer.id), type: "public-key", authenticatorAttachment: "platform", response,
      getClientExtensionResults: () => ({}), toJSON: json };
    if (window.PublicKeyCredential) Object.setPrototypeOf(credential, window.PublicKeyCredential.prototype);
    waiting.resolve(credential);
  } });
  const send = (kind, request, fallback) => new Promise((resolve, reject) => {
    const id = ++next;
    pending.set(id, { resolve, reject, fallback: () => fallback().then(resolve, reject) });
    try {
      const text = JSON.stringify(Object.assign({ id, kind }, request));
      if (new TextEncoder().encode(text).length > LONGEST) throw new RangeError("too long");
      ask(text);
    } catch (err) { pending.delete(id); fallback().then(resolve, reject); }
  });
  navigator.credentials.create = (options) => {
    const pk = options && options.publicKey;
    if (!pk || window.top !== window || !(pk.pubKeyCredParams || []).some((p) => p && p.alg === -7)) return original.create(options);
    return send("create", { rpId: (pk.rp && pk.rp.id) || location.hostname, rpName: (pk.rp && pk.rp.name) || "",
      user: { id: b64(pk.user && pk.user.id), name: (pk.user && pk.user.name) || "", displayName: (pk.user && pk.user.displayName) || "" },
      challenge: b64(pk.challenge), exclude: (pk.excludeCredentials || []).map((c) => b64(c.id)) }, () => original.create(options));
  };
  navigator.credentials.get = (options) => {
    const pk = options && options.publicKey;
    if (!pk || window.top !== window || options.mediation === "conditional") return original.get(options);
    return send("get", { rpId: pk.rpId || location.hostname, challenge: b64(pk.challenge),
      allow: (pk.allowCredentials || []).map((c) => b64(c.id)) }, () => original.get(options));
  };
})()"#;

/// A request waiting for the user's pick in the chrome.
#[derive(Clone, Debug)]
pub(crate) struct Ask {
    pub(crate) id: u64,
    pub(crate) tab: u32,
    /// The execution context the request came from, to answer in.
    pub(crate) context: i64,
    /// The page's request id, as its wrapper numbered it.
    pub(crate) page_id: u64,
    pub(crate) create: bool,
    pub(crate) origin: String,
    /// The top document as it was at the request: its frame and loader ids.
    pub(crate) frame: String,
    pub(crate) loader: String,
    pub(crate) rp_id: String,
    pub(crate) challenge: String,
    pub(crate) user: Option<(String, String, String)>,
    pub(crate) allow: Vec<String>,
}

/// A tab's requests not read yet: the execution context each came from and what its page sent.
type Requests = VecDeque<(i64, String)>;

/// The tabs' execution contexts (the frame each is of, and whether it is the frame's main world), the requests being
/// read (a tab is in it while a thread reads its) and the asks, at most one for a tab.
#[derive(Default)]
pub(crate) struct Passkeys {
    contexts: Mutex<HashMap<(u32, i64), (String, bool)>>,
    installed: Mutex<Vec<u32>>,
    reading: Mutex<HashMap<u32, Requests>>,
    asks: Mutex<Vec<Ask>>,
    next: Mutex<u64>,
}

fn passkeys(app: &AppHandle) -> &Passkeys {
    app.state::<Passkeys>().inner()
}

/// Install the wrapper in tab `tab`: the binding, the script at each document's start (and in the document there now),
/// and the listener of its contexts and its binding's calls. Off the main thread; once a tab.
pub(crate) fn install(app: &AppHandle, tab: u32) {
    {
        let mut installed = moqui_lib::sync::lock(&passkeys(app).installed);
        if installed.contains(&tab) {
            return;
        }
        installed.push(tab);
    }
    let Ok(devtools) = tab_devtools(app, tab) else {
        return;
    };
    let handle = app.clone();
    devtools.listen(Arc::new(move |method: &str, params: &Value| {
        event(&handle, tab, method, params)
    }));
    for (method, params) in [
        ("Runtime.enable", json!({})),
        ("Runtime.addBinding", json!({ "name": BINDING })),
        ("Page.addScriptToEvaluateOnNewDocument", json!({ "source": WRAPPER })),
        ("Runtime.evaluate", json!({ "expression": WRAPPER })),
    ] {
        if let Err(err) = devtools.call(method, params) {
            tracing::info!("A web tab has no passkeys from the vault ({method}): {err}");
        }
    }
}

/// A DevTools event of tab `tab`: a context made or gone, or a request by the binding.
fn event(app: &AppHandle, tab: u32, method: &str, params: &Value) {
    let state = passkeys(app);
    match method {
        "Runtime.executionContextCreated" => {
            let context = &params["context"];
            if let (Some(id), Some(frame)) = (context["id"].as_i64(), context["auxData"]["frameId"].as_str()) {
                let main_world = context["auxData"]["isDefault"] == json!(true);
                moqui_lib::sync::lock(&state.contexts).insert((tab, id), (frame.to_string(), main_world));
            }
        }
        "Runtime.executionContextDestroyed" => {
            if let Some(id) = params["executionContextId"].as_i64() {
                moqui_lib::sync::lock(&state.contexts).remove(&(tab, id));
            }
        }
        "Runtime.executionContextsCleared" => moqui_lib::sync::lock(&state.contexts).retain(|(of, _), _| *of != tab),
        "Runtime.bindingCalled" if params["name"] == json!(BINDING) => {
            let (Some(context), Some(payload)) = (params["executionContextId"].as_i64(), params["payload"].as_str())
            else {
                return;
            };
            if payload.len() > REQUEST_MAX || !queue(&state.reading, tab, context, payload) {
                return;
            }
            // never on CEF's thread: the host reads the frame tree and asks the vault; one thread for a tab
            let handle = app.clone();
            let started = std::thread::Builder::new()
                .name("passkey-requests".to_string())
                .spawn(move || {
                    while let Some((context, payload)) = next_request(&passkeys(&handle).reading, tab) {
                        requested(&handle, tab, context, &payload);
                    }
                });
            if let Err(err) = started {
                tracing::warn!("A passkey request was not read: {err}");
                moqui_lib::sync::lock(&state.reading).remove(&tab);
            }
        }
        _ => {}
    }
}

/// Queue a request of tab `tab`; whether a thread is to be started for the tab, as none reads its requests now.
fn queue(reading: &Mutex<HashMap<u32, Requests>>, tab: u32, context: i64, payload: &str) -> bool {
    let mut reading = moqui_lib::sync::lock(reading);
    let start = !reading.contains_key(&tab);
    let waiting = reading.entry(tab).or_default();
    if waiting.len() < REQUESTS_WAITING {
        waiting.push_back((context, payload.to_string()));
    } else if waiting.len() < REQUESTS_WAITING + REFUSALS_WAITING {
        let request = serde_json::from_str::<Value>(payload).unwrap_or_default();
        if let Some(id) = request["id"].as_u64() {
            waiting.push_back((context, json!({ "id": id, (TOO_MANY): true }).to_string()));
        }
    }
    start
}

/// The next request of tab `tab` to read; with none left its thread ends.
fn next_request(reading: &Mutex<HashMap<u32, Requests>>, tab: u32) -> Option<(i64, String)> {
    let mut reading = moqui_lib::sync::lock(reading);
    let next = reading.get_mut(&tab).and_then(VecDeque::pop_front);
    if next.is_none() {
        reading.remove(&tab);
    }
    next
}

/// Put `ask` in place of what its tab asked before, which is answered as a request the page gave up: the page's last
/// one is the one the user sees.
fn put_ask(asks: &mut Vec<Ask>, ask: Ask) -> Vec<Ask> {
    let (before, others): (Vec<Ask>, Vec<Ask>) = std::mem::take(asks).into_iter().partition(|kept| kept.tab == ask.tab);
    *asks = others;
    asks.push(ask);
    before
}

/// A request a page's wrapper sent, read: a valid one waits for the user's pick; the others are answered at once.
fn requested(app: &AppHandle, tab: u32, context: i64, payload: &str) {
    let Ok(request) = serde_json::from_str::<Value>(payload) else {
        return;
    };
    let Some(page_id) = request["id"].as_u64() else {
        return;
    };
    let answer = |answer: Value| {
        if let Ok(devtools) = tab_devtools(app, tab) {
            reply(&devtools, context, page_id, &answer);
        }
    };
    if request[TOO_MANY] == json!(true) {
        answer(json!({ "error": "NotAllowedError", "message": "Too many requests at once" }));
        return;
    }
    let Ok(devtools) = tab_devtools(app, tab) else {
        return;
    };
    // the context's frame, from Chromium: the top document's main world only (a frame's request goes on)
    let frame = moqui_lib::sync::lock(&passkeys(app).contexts)
        .get(&(tab, context))
        .cloned();
    let Some(top) = devtools.frames().ok().and_then(|frames| frames.first().cloned()) else {
        answer(json!({ "fallback": true }));
        return;
    };
    if frame
        .as_ref()
        .is_none_or(|(frame, main_world)| *frame != top.id || !main_world)
    {
        answer(json!({ "fallback": true }));
        return;
    }
    let Some(origin) = origin_of(&top.url) else {
        answer(json!({ "fallback": true }));
        return;
    };
    // a sandboxed document is of no site, whatever its address: Chromium's own answers it
    let document = devtools
        .world(&top.id)
        .and_then(|world| devtools.evaluate(world, "self.origin"));
    if !document.is_ok_and(|document| own_origin(&top.url, document.as_str().unwrap_or(""))) {
        answer(json!({ "fallback": true }));
        return;
    }
    let text = |name: &str| request[name].as_str().unwrap_or("").trim().to_string();
    let rp_id = text("rpId");
    if !moqui_vault::fill::rp_id_valid(&origin, &rp_id) {
        answer(json!({ "error": "SecurityError", "message": "The relying party is not this site" }));
        return;
    }
    let challenge = text("challenge");
    if challenge.is_empty() || from_base64url(&challenge).is_none() {
        answer(json!({ "error": "TypeError", "message": "No challenge" }));
        return;
    }
    if challenge.len() > CHALLENGE_MAX {
        answer(json!({ "error": "TypeError", "message": "The challenge is too long" }));
        return;
    }
    let list = |name: &str| -> Vec<String> {
        request[name]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter_map(|id| id.as_str().map(str::to_string))
            .take(IDS_MAX)
            .collect()
    };
    let create = request["kind"] == json!("create");
    let user = create.then(|| {
        let user = &request["user"];
        let field = |name: &str| user[name].as_str().unwrap_or("").chars().take(256).collect::<String>();
        (field("id"), field("name"), field("displayName"))
    });
    // a get the vault has nothing for goes on to Chromium's own (a security key); a create of a credential the vault
    // holds already is refused, as WebAuthn says
    if let Ok(host) = host(app) {
        let vaults = host.vaults();
        if vaults.host_status(&host.account)["open"] == json!(true) {
            if create
                && !vaults.host_passkeys(&host.account, &rp_id, &list("exclude")).is_empty()
                && !list("exclude").is_empty()
            {
                answer(
                    json!({ "error": "InvalidStateError", "message": "A passkey for this account is in your vault already" }),
                );
                return;
            }
            if !create && vaults.host_passkeys(&host.account, &rp_id, &list("allow")).is_empty() {
                answer(json!({ "fallback": true }));
                return;
            }
        }
    }
    let state = passkeys(app);
    let id = {
        let mut next = moqui_lib::sync::lock(&state.next);
        *next += 1;
        *next
    };
    let ask = Ask {
        id,
        tab,
        context,
        page_id,
        create,
        origin,
        frame: top.id,
        loader: top.loader,
        rp_id,
        challenge,
        user,
        allow: list("allow"),
    };
    let before = put_ask(&mut moqui_lib::sync::lock(&state.asks), ask.clone());
    for ask in before {
        let gone = json!({ "error": "AbortError", "message": "Another request of the page took its place" });
        reply(&devtools, ask.context, ask.page_id, &gone);
    }
    // the tab may have gone to another document while this one was read, before there was an ask to take away; a page
    // that is still there, but did not say so in time, goes on with the browser's own
    if !still_there(&devtools, &ask) {
        answer(json!({ "fallback": true }));
        moqui_lib::sync::lock(&state.asks).retain(|kept| kept.id != ask.id);
    }
    super::chrome::tell(app);
}

/// Answer the page's request in its context.
fn reply(devtools: &Devtools, context: i64, page_id: u64, answer: &Value) {
    let script = format!("window.__moquiPasskeyAnswer && window.__moquiPasskeyAnswer({page_id}, {answer})");
    if let Err(err) = devtools.call(
        "Runtime.evaluate",
        json!({ "expression": script, "contextId": context }),
    ) {
        tracing::info!("A passkey answer did not reach its page: {err}");
    }
}

/// What the chrome shows of the asks of tab `tab`: for a create the user's name and the open vaults to make it in,
/// for a get the vault's passkeys for the site; locked, says so.
pub(crate) fn state_of(app: &AppHandle, tab: u32) -> Vec<Value> {
    let asks: Vec<Ask> = moqui_lib::sync::lock(&passkeys(app).asks)
        .iter()
        .filter(|ask| ask.tab == tab)
        .cloned()
        .collect();
    let host = host(app).ok();
    asks.iter()
        .map(|ask| {
            let (locked, choices) = match &host {
                Some(host) if host.vaults().host_status(&host.account)["open"] == json!(true) => {
                    let status = host.vaults().host_status(&host.account);
                    let choices: Vec<Value> = if ask.create {
                        status["vaults"]
                            .as_array()
                            .map(Vec::as_slice)
                            .unwrap_or_default()
                            .iter()
                            .filter(|vault| vault["open"] == json!(true))
                            .map(|vault| json!({ "vaultId": vault["vaultId"], "name": vault["name"] }))
                            .collect()
                    } else {
                        host.vaults()
                            .host_passkeys(&host.account, &ask.rp_id, &ask.allow)
                            .iter()
                            .map(|item| json!({ "vaultId": item.vault_id, "itemId": item.item_id, "name": item.name,
                                                 "user": item.shown["userName"] }))
                            .collect()
                    };
                    (false, choices)
                }
                _ => (true, Vec::new()),
            };
            json!({ "id": ask.id, "create": ask.create, "site": super::site::site_names(&ask.origin),
                    "rpId": ask.rp_id, "user": ask.user.as_ref().map(|(_, name, display)| json!({ "name": name, "displayName": display })),
                    "locked": locked, "choices": choices })
        })
        .collect()
}

/// The user's answer to ask `id`: `None` cancels; a vault id makes the passkey there (a create); a vault and item id
/// signs with that passkey (a get).
pub(crate) fn answer(app: &AppHandle, id: u64, vault_id: Option<&str>, item_id: Option<&str>) -> Result<(), String> {
    let ask = {
        let mut asks = moqui_lib::sync::lock(&passkeys(app).asks);
        let at = asks
            .iter()
            .position(|ask| ask.id == id)
            .ok_or("That request is no longer waiting")?;
        asks.remove(at)
    };
    let devtools = tab_devtools(app, ask.tab)?;
    // nothing is made or signed for a page that moved on
    if !still_there(&devtools, &ask) {
        super::chrome::tell(app);
        return Err("The page changed: ask again".to_string());
    }
    let result = respond(app, &ask, vault_id, item_id);
    let page_answer = match &result {
        Ok(answer) => answer.clone(),
        Err(_) => json!({ "error": "NotAllowedError", "message": "The request was not allowed" }),
    };
    // the document read again: a page that moved meanwhile gets nothing
    let same = still_there(&devtools, &ask);
    if same {
        reply(&devtools, ask.context, ask.page_id, &page_answer);
    }
    super::chrome::tell(app);
    if !same {
        return Err("The page changed: ask again".to_string());
    }
    result.map(|_| ())
}

/// Whether the tab still shows the document that asked.
fn still_there(devtools: &Devtools, ask: &Ask) -> bool {
    devtools
        .frames()
        .ok()
        .and_then(|frames| frames.first().cloned())
        .is_some_and(|top| top.id == ask.frame && top.loader == ask.loader)
}

fn respond(app: &AppHandle, ask: &Ask, vault_id: Option<&str>, item_id: Option<&str>) -> Result<Value, String> {
    let vault_id = vault_id.ok_or("Cancelled")?;
    let host = host(app)?;
    let rest = host.rest()?;
    let kind = if ask.create { "webauthn.create" } else { "webauthn.get" };
    let (client_json, hash) = client_data(kind, &ask.challenge, &ask.origin);
    // plans/archive/Autofill-Tools.md §3.13: in a desktop tab the user's click in the chrome is the presence and the vault
    // unlocked in the app the verification, so the passkey says the user was verified (the phone asks for a biometric
    // or the lock screen at the use instead: crates/moqui-mobile/src/passkey.rs)
    let user_verified = true;
    if ask.create {
        let (handle, name, display) = ask.user.clone().ok_or("No user to make a passkey for")?;
        let user = PasskeyUser {
            handle,
            name,
            display_name: display,
        };
        let made =
            host.vaults()
                .host_passkey_create(&host.account, rest, vault_id, &ask.rp_id, &user, user_verified, None)?;
        Ok(
            json!({ "kind": "create", "id": made["credential_id"], "clientDataJSON": base64url(client_json.as_bytes()),
                   "attestationObject": made["attestation_object"], "authenticatorData": made["authenticator_data"],
                   "publicKey": made["public_key_spki"] }),
        )
    } else {
        let item_id = item_id.ok_or("Pick a passkey")?;
        let signed = host.vaults().host_passkey_assert(
            &host.account,
            rest,
            vault_id,
            item_id,
            &ask.rp_id,
            &moqui_vault::text::hex(&hash),
            user_verified,
        )?;
        Ok(
            json!({ "kind": "get", "id": signed["credential_id"], "clientDataJSON": base64url(client_json.as_bytes()),
                   "authenticatorData": signed["authenticator_data"], "signature": signed["signature"],
                   "userHandle": signed["user_handle"] }),
        )
    }
}

/// Tab `tab` shows another document: what the one before asked goes.
pub(crate) fn tab_moved(app: &AppHandle, tab: u32) {
    moqui_lib::sync::lock(&passkeys(app).asks).retain(|ask| ask.tab != tab);
}

/// Tab `tab` closed: its contexts and asks go (a request's page is gone with it).
pub(crate) fn tab_closed(app: &AppHandle, tab: u32) {
    let state = passkeys(app);
    moqui_lib::sync::lock(&state.contexts).retain(|(of, _), _| *of != tab);
    moqui_lib::sync::lock(&state.asks).retain(|ask| ask.tab != tab);
    moqui_lib::sync::lock(&state.installed).retain(|of| *of != tab);
}

#[cfg(test)]
#[path = "passkey_tests.rs"]
mod tests;
