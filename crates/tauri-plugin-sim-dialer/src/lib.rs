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

//! The default phone app (plans/archive/Comms-Messaging2.md §3): the mobile app as Android's default dialer (`ROLE_DIALER`), in
//! the phone APK only (moqui-mobile's `sim-dialer` feature): carrier calls on the crate's native call screen through an
//! `InCallService`, the line per call, one call log merged from the phone's and the server's, and a
//! `CallScreeningService` that reads the Blocked list's copy. The Android parts are this crate's library (`android/`,
//! package `org.moqui.simdialer`), merged only with the feature; Rust reaches them by JNI ([`android`]), and they reach
//! Rust by the `Java_org_moqui_simdialer_SimDialerNative_*` exports, in the app's one library.
//!
//! What the crate needs of the app is the [`SimHost`] moqui-mobile implements and installs ([`init`]) from
//! `Native.init`. The Blocked list's copy and its rules are moqui-mobile's (`src/screening.rs`), so a build with the
//! texts alone has them too.
//!
//! The shell's `sim_dial`, `sim_call_log`, `sim_lines` and `sim_role_request` (`{role: "dialer"}`) are moqui-mobile's
//! commands; with the feature each calls the function of its name here, with the current account and the page's
//! arguments (a JSON object).
//!
//! - [`line`]: the lines a call may go on and the default among them, worked out from the merged log (pure).
//! - [`recents`] (`log.rs`): the merged call log, the phone's `CallLog` with the server's `find#Calls`, paged by time
//!   (pure).
//! - [`screen`]: what the screening does with an incoming call, from the Blocked list's copy (pure).
//! - [`android`]: the JNI both ways (`SimCalls`, `SimRole`; the `SimDialerNative` exports).
//!
//! A carrier call's screen is the crate's own native `SimCallActivity` (it works with no account, no network and a
//! locked phone); the shell hears of the call ([`call_changed`], `simCall`) for its call bar.

// The JNI half is Android's.
#![cfg_attr(not(target_os = "android"), allow(dead_code))]

#[cfg(target_os = "android")]
pub mod android;
pub mod line;
// named apart from the log crate
#[path = "log.rs"]
pub mod recents;
pub mod screen;

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use serde_json::{json, Value};

use crate::line::{Line, Sim};
// Tauri is a dependency for the build script (its DEP_TAURI_ANDROID_LIBRARY_PATH, the Android API the library builds
// against), not for its API: named here so it counts as used.
use tauri as _;

/// A post's answer from the account's server ([`SimHost::post`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Posted {
    pub status: u16,
    /// The answer's `Content-Type`; empty when it had none.
    pub content_type: String,
    pub body: Vec<u8>,
}

impl Posted {
    /// Whether the server took it (2xx).
    #[must_use]
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// The answer's JSON; null for one that is not JSON.
    #[must_use]
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }
}

/// What the Blocked list's copy on the phone says of a number ([`SimHost::screening`]): every signed-in account's list
/// applies.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Screening {
    /// On an account's Blocked list (the number, or a prefix ending in `*`): the call is refused and kept in the log
    /// as blocked.
    pub blocked: bool,
    /// An account silences unknown callers: a number in no contact and not in the log of the last 90 days rings
    /// silently.
    pub silence_unknown: bool,
}

/// What the crate needs of the app, which moqui-mobile implements (`src/sim.rs`) and installs with [`init`].
pub trait SimHost: Send + Sync {
    /// The app's client directory (`<app data>/client`): the crate keeps its own files under `sim-dialer/` there.
    fn data_dir(&self) -> PathBuf;

    /// The accounts signed in here (with a device key), the current one first.
    fn accounts(&self) -> Vec<String>;

    /// A form `POST` to a path of `account`'s server through the client's proxy, with its device key: the SIM's own
    /// transitions only (`/qapps/sim*`, `/qapps/phoneScreening`); the host refuses any other path.
    ///
    /// # Errors
    ///
    /// No answer, or the account is not signed in here.
    fn post(&self, account: &str, path: &str, form: &[(&str, &str)]) -> Result<Posted, String>;

    /// Tell the shell's page something (`simCall`: a carrier call's state for its call bar), when the shell shows;
    /// nothing otherwise. The page hears it as `moqui.sim.told(what, json)`.
    fn tell_page(&self, what: &str, json: &Value);

    /// A number the role's `DIAL` intent handed over (`SimDialActivity`), kept under a nonce for the existing
    /// `org.moqui.mobile:/dial?nonce=` link to the shell's Dialer: the nonce, or none for no number.
    fn dial_link(&self, number: &str) -> Option<String>;

    /// What the Blocked list's copy says of `number` (E.164, as the phone made it). Read within the screening's five
    /// seconds: never a request.
    fn screening(&self, number: &str) -> Screening;

    /// Fetch the Blocked list's copy again from each account's server (`/qapps/phoneScreening`), now; a failure keeps the
    /// copy there was. Makes requests, so never on the main thread.
    fn refresh_screening(&self);
}

/// The host, once moqui-mobile installed it.
static HOST: OnceLock<Arc<dyn SimHost>> = OnceLock::new();

/// Install the app's host (moqui-mobile's `Native.init` and the app's setup): the first one stays.
pub fn init(host: Arc<dyn SimHost>) {
    if HOST.set(host).is_err() {
        log::debug!("Phone app: the host was installed already");
    }
}

/// The host, when it is installed.
pub fn host() -> Option<Arc<dyn SimHost>> {
    HOST.get().cloned()
}

/// The most characters of a number the Dialer hands over.
const NUMBER_MAX: usize = 40;

/// A number to call as the Dialer hands it over: digits, `+` first, `*`, `#`, `,` and `;` (pauses), its spaces, dashes,
/// dots and brackets dropped; none for anything else or no digit.
#[must_use]
pub fn dial_number(text: &str) -> Option<String> {
    let plain: String = text
        .trim()
        .chars()
        .filter(|c| !matches!(c, ' ' | '-' | '.' | '/' | '(' | ')'))
        .collect();
    let shaped = plain
        .char_indices()
        .all(|(at, c)| c.is_ascii_digit() || matches!(c, '*' | '#' | ',' | ';') || (c == '+' && at == 0));
    (shaped && plain.len() <= NUMBER_MAX && plain.chars().any(|c| c.is_ascii_digit())).then_some(plain)
}

/// `sim_state`'s `dialer`: `{built, held, missing}` (`held`: the app is the default phone app; `missing`: the role's
/// permissions not granted, which the role request asks for).
#[must_use]
pub fn state(account: Option<&str>) -> Value {
    let _ = account;
    #[cfg(target_os = "android")]
    {
        match android::role_state() {
            Ok(text) => {
                let read = serde_json::from_str::<Value>(&text).unwrap_or_else(|_| json!({}));
                json!({
                    "built": true,
                    "held": read.get("held").and_then(Value::as_bool) == Some(true),
                    "missing": read.get("missing").cloned().unwrap_or_else(|| json!([])),
                })
            }
            Err(err) => {
                log::warn!("Phone app: the role's state was not read: {err}");
                json!({ "built": true, "held": false, "missing": [] })
            }
        }
    }
    #[cfg(not(target_os = "android"))]
    json!({ "built": true, "held": false, "missing": [] })
}

/// `sim_role_request` with `{role: "dialer"}`: the app's dialog first (what the role means; emergency calls stay with
/// the carrier), then Android's role dialog (`RoleManager.createRequestRoleIntent(ROLE_DIALER)`, or
/// `ACTION_CHANGE_DEFAULT_DIALER` below Android 10), then the role's permissions not granted with it; waits for the
/// person's answer. `{state: held | refused | cancelled}`; `{unavailable: true}` with no phone here.
///
/// # Errors
///
/// The native code failed.
pub fn role_request(account: Option<&str>, args: &Value) -> Result<Value, String> {
    let _ = (account, args);
    #[cfg(target_os = "android")]
    {
        let state = android::role_request()?;
        Ok(json!({ "state": state }))
    }
    #[cfg(not(target_os = "android"))]
    Ok(json!({ "unavailable": true }))
}

/// The SIMs of the phone (`SimCalls.lines`).
fn sims() -> Result<Vec<Sim>, String> {
    #[cfg(target_os = "android")]
    {
        let text = android::sims()?;
        let value = serde_json::from_str::<Value>(&text).map_err(|err| err.to_string())?;
        Ok(Sim::list_of(&value))
    }
    #[cfg(not(target_os = "android"))]
    Ok(Vec::new())
}

/// The phone's call log rows before `before` (none: from now), at most `limit` (`SimCalls.log`); none without the
/// permission.
fn phone_log(before: Option<i64>, limit: usize) -> Result<Vec<Value>, String> {
    #[cfg(target_os = "android")]
    {
        let text = android::call_log(before.unwrap_or(-1), i32::try_from(limit).unwrap_or(30))?;
        let value = serde_json::from_str::<Value>(&text).map_err(|err| err.to_string())?;
        Ok(value.as_array().cloned().unwrap_or_default())
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (before, limit);
        Ok(Vec::new())
    }
}

/// The server's `find#Calls` rows the page hands over (`serverCalls`, its `callList`).
fn server_rows(args: &Value) -> Vec<Value> {
    args.get("serverCalls")
        .and_then(Value::as_array)
        .map(|rows| rows.iter().take(recents::LIMIT_MAX).cloned().collect())
        .unwrap_or_default()
}

/// `sim_lines`: the SIMs, `{simList: [{subId, slot, carrier, number, countryIso, handle}]}`. With `{for: "dial"}` the
/// Dialer's
/// lines for a call (`numbers`, the user's numbers of `get#DialerData` `callerIdList`; `person`, `{number, userId}` of
/// the person picked or the number typed; `serverCalls`, the first page of the server's `find#Calls`):
/// `{simList, lineList, defaultLine}`, a Moqui call only when a user was picked ([`line`]), the default from the merged
/// log with the phone's latest calls.
///
/// # Errors
///
/// The native code failed.
pub fn lines(account: Option<&str>, args: &Value) -> Result<Value, String> {
    let _ = account;
    let sims = sims()?;
    if args.get("for").and_then(Value::as_str) != Some("dial") {
        return Ok(json!({ "simList": sims.iter().map(Sim::to_json).collect::<Vec<_>>() }));
    }
    let phone = phone_log(None, recents::LIMIT_DEFAULT).unwrap_or_else(|err| {
        log::warn!("Phone app: the call log was not read for the line: {err}");
        Vec::new()
    });
    Ok(dial_lines(&sims, &phone, args))
}

/// The Dialer's lines for a call ([`lines`] with `{for: "dial"}`), of the SIMs and the phone's latest calls.
#[must_use]
pub fn dial_lines(sims: &[Sim], phone: &[Value], args: &Value) -> Value {
    let numbers: Vec<String> = args
        .get("numbers")
        .and_then(Value::as_array)
        .map(|numbers| {
            numbers
                .iter()
                .filter_map(Value::as_str)
                .filter(|number| !number.is_empty() && number.len() <= 32)
                .take(50)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let person = args.get("person").cloned().unwrap_or(Value::Null);
    let user = person
        .get("userId")
        .and_then(Value::as_str)
        .filter(|user| !user.is_empty() && user.len() <= 64);
    let number = person.get("number").and_then(Value::as_str).unwrap_or("");
    let mut keys = Vec::new();
    if let Some(user) = user {
        keys.push(format!("user:{user}"));
    }
    if !recents::plain_number(number).is_empty() {
        keys.push(recents::number_key(number));
    }
    let offered = line::offered(sims, &numbers, user);
    let merged = recents::merge(&server_rows(args), phone, sims, None, recents::LIMIT_DEFAULT);
    let default = line::default_line(&recents::called(&merged.calls), &keys, &offered);
    json!({
        "simList": sims.iter().map(Sim::to_json).collect::<Vec<_>>(),
        "lineList": offered.iter().map(Line::to_json).collect::<Vec<_>>(),
        "defaultLine": default.as_ref().map(Line::to_json),
    })
}

/// The most characters of what the Dialer hands over as a number.
const TEXT_MAX: usize = 64;

/// `sim_dial`: a Call of the Dialer, `{number, line}`, the host's first. Whatever was typed and whatever line was picked
/// (one that does not parse is no SIM), it reaches `SimCalls.place`, which asks whether it is an emergency number before
/// anything else: an emergency number goes to the carrier at once with no account handle (`{state: placed, emergency:
/// true}`), or, when Android refuses (the role not held, so no `CALL_PHONE`), the phone's own dialer (not this app)
/// opens with it filled in for the person to call (`{state: dialer, emergency: true}`). Any other number goes on its SIM
/// line (`placed`), or the page places its provider or Moqui call as now (`goOn`); `{state: refused, reason}` when it is not placed (`noNumber`: not a number the
/// phone calls, a name; `noSim`; or Android's). With `{open: "callScreen"}` (the shell's call bar) the carrier call's
/// screen opens: `{state: shown}`. With `{voicemail: true, line}` and no number (the Dialer's long 1 with nothing typed)
/// the SIM's voicemail is called ([`dial_or_voicemail`]).
///
/// # Errors
///
/// The native code failed.
pub fn dial(account: Option<&str>, args: &Value) -> Result<Value, String> {
    let _ = account;
    if args.get("open").and_then(Value::as_str) == Some("callScreen") {
        #[cfg(target_os = "android")]
        {
            android::show_call_screen()?;
            return Ok(json!({ "state": "shown" }));
        }
        #[cfg(not(target_os = "android"))]
        return Ok(refused("noCall"));
    }
    #[cfg(target_os = "android")]
    {
        dial_or_voicemail(args, android::place, android::voicemail)
    }
    #[cfg(not(target_os = "android"))]
    dial_or_voicemail(
        args,
        |_, sub_id| {
            // the desktop has no SIM and no emergency dialer: what Kotlin answers for a number that is not an emergency
            // one
            Ok(if sub_id >= 0 {
                refused("noSim").to_string()
            } else {
                json!({ "state": "goOn" }).to_string()
            })
        },
        // the desktop has no SIM
        |_| Ok(refused("noSim").to_string()),
    )
}

/// [`dial`]'s choice: a Call with anything typed goes to `place` ([`dial_with`]) whatever else came with it, so an
/// emergency number always reaches its check; `{voicemail: true}` is the SIM's voicemail ([`voicemail_with`]) only with
/// no number.
///
/// # Errors
///
/// `place` or `voicemail` failed, or its answer is not JSON.
pub fn dial_or_voicemail(
    args: &Value,
    place: impl FnOnce(&str, i64) -> Result<String, String>,
    voicemail: impl FnOnce(i64) -> Result<String, String>,
) -> Result<Value, String> {
    // any number sent but null or a blank text: a JSON number (911) too
    let typed = match args.get("number") {
        None | Some(Value::Null) => false,
        Some(Value::String(number)) => !number.trim().is_empty(),
        Some(_) => true,
    };
    if !typed && args.get("voicemail").and_then(Value::as_bool) == Some(true) {
        voicemail_with(args, voicemail)
    } else {
        dial_with(args, place)
    }
}

/// [`dial`]'s rule with the native `place(number, subId)`: every text that may be a number reaches it (so its emergency
/// check sees an emergency number whatever the line), with the SIM's subscription only for a dial number on a SIM line
/// (-1 otherwise); a text that is not a dial number is never placed on a SIM, and its `goOn` is `noNumber`.
///
/// # Errors
///
/// `place` failed, or its answer is not JSON.
pub fn dial_with(args: &Value, place: impl FnOnce(&str, i64) -> Result<String, String>) -> Result<Value, String> {
    // a text, or a JSON number (911) as its digits
    let sent = match args.get("number") {
        Some(Value::String(number)) => number.clone(),
        Some(Value::Number(number)) => number.to_string(),
        _ => String::new(),
    };
    let text: String = sent.trim().chars().filter(|c| !c.is_control()).take(TEXT_MAX).collect();
    if text.is_empty() {
        return Ok(refused("noNumber"));
    }
    let number = dial_number(&text);
    let sub_id = match (number.is_some(), args.get("line").and_then(Line::of)) {
        (true, Some(Line::Sim(sub_id))) if sub_id >= 0 => sub_id,
        _ => -1,
    };
    let text = place(number.as_deref().unwrap_or(&text), sub_id)?;
    let answer = serde_json::from_str::<Value>(&text).map_err(|err| err.to_string())?;
    if number.is_none() && answer.get("state").and_then(Value::as_str) == Some("goOn") {
        return Ok(refused("noNumber"));
    }
    Ok(answer)
}

/// [`dial`] with `{voicemail: true, line}` (the Dialer's long 1) and the native `voicemail(subId)`: the voicemail number
/// of the SIM of a SIM line, else of the default voice SIM (-1), which `SimCalls.voicemail` places on that SIM through
/// `SimCalls.place` (its emergency check first, as for every call). Its answer is `place`'s, or `{state: refused,
/// reason: noSim | noVoicemail}`. Used only with no number ([`dial_or_voicemail`]).
///
/// # Errors
///
/// `voicemail` failed, or its answer is not JSON.
pub fn voicemail_with(args: &Value, voicemail: impl FnOnce(i64) -> Result<String, String>) -> Result<Value, String> {
    let sub_id = match args.get("line").and_then(Line::of) {
        Some(Line::Sim(sub_id)) if sub_id >= 0 => sub_id,
        _ => -1,
    };
    let text = voicemail(sub_id)?;
    serde_json::from_str::<Value>(&text).map_err(|err| err.to_string())
}

/// A Call not placed, and why.
fn refused(reason: &str) -> Value {
    json!({ "state": "refused", "emergency": false, "reason": reason })
}

/// `sim_call_log`: the Dialer's Recents, `{serverCalls, before, limit, markSeen}`: the server's `find#Calls` page (with
/// `beforeDate` and `pageSize` the page's `before` and `limit`) merged with the phone's `CallLog` rows before the same
/// time ([`recents`]): `{calls, before}`, `before` the next page's (null at the end). With `markSeen` the phone's missed
/// calls are marked seen (`CallLog.Calls.NEW`), as Recents opens.
///
/// # Errors
///
/// The native code failed.
pub fn call_log(account: Option<&str>, args: &Value) -> Result<Value, String> {
    let _ = account;
    let before = args.get("before").and_then(Value::as_i64).filter(|before| *before > 0);
    let limit = recents::limit_of(args.get("limit").and_then(Value::as_i64));
    let sims = sims().unwrap_or_else(|err| {
        log::warn!("Phone app: the SIMs were not read for the call log: {err}");
        Vec::new()
    });
    let phone = phone_log(before, limit)?;
    let merged = recents::merge(&server_rows(args), &phone, &sims, before, limit);
    #[cfg(target_os = "android")]
    if args.get("markSeen").and_then(Value::as_bool) == Some(true) {
        if let Err(err) = android::mark_seen() {
            log::warn!("Phone app: the missed calls were not marked seen: {err}");
        }
    }
    Ok(json!({ "calls": recents::groups(&merged.calls), "before": merged.before }))
}

/// What the shell's page is told of a carrier call (`simCall`, for its call bar), from `SimInCallService`'s JSON: its
/// state (`ringing`, `dialing`, `active`, `holding`, `ended`; `none` with no call left), when it started, the other
/// side's name and number, how many calls there are and whether it is an emergency call; none for one that is not one.
#[must_use]
pub fn told_call(json: &Value) -> Option<Value> {
    let state = json.get("state").and_then(Value::as_str)?;
    if !matches!(state, "ringing" | "dialing" | "active" | "holding" | "ended" | "none") {
        return None;
    }
    let text = |name: &str| -> String {
        json.get(name)
            .and_then(Value::as_str)
            .unwrap_or("")
            .chars()
            .filter(|c| !c.is_control())
            .take(100)
            .collect()
    };
    Some(json!({
        "state": state,
        "startedMs": json.get("startedMs").and_then(Value::as_i64).filter(|ms| *ms > 0),
        "name": text("name"),
        "number": recents::plain_number(&text("number")),
        "count": json.get("count").and_then(Value::as_u64).unwrap_or(0).min(10),
        "emergency": json.get("emergency").and_then(Value::as_bool) == Some(true),
    }))
}

/// A carrier call changed (`SimDialerNative.callChanged`): the shell's page is told, when the host is there.
pub fn call_changed(json: &str) {
    let Some(told) = serde_json::from_str::<Value>(json).ok().as_ref().and_then(told_call) else {
        log::warn!("Phone app: a call's change that is not one");
        return;
    };
    if let Some(host) = host() {
        host.tell_page("simCall", &told);
    }
}

/// What the screening's first look says of an incoming call from `number` ([`screen`]), from the host's copy of the
/// Blocked lists; without the host every call rings, and so does every call while `emergency` (an emergency callback,
/// or the window after an emergency call).
#[must_use]
pub fn screen_number(number: &str, emergency: bool) -> screen::Look {
    screen::look(host().map(|host| host.screening(number)), number, emergency)
}

/// A number the role's `DIAL` intent handed over, for the shell's Dialer (`/dial?nonce=`): the nonce, or none (no
/// account signed in, no host, or not a number).
#[must_use]
pub fn dial_link(number: &str) -> Option<String> {
    let host = host()?;
    if host.accounts().is_empty() {
        return None;
    }
    host.dial_link(number)
}

/// Whether an account is signed in here (`SimDialActivity` opens the shell's Dialer then, else its own keypad).
#[must_use]
pub fn signed_in() -> bool {
    host().is_some_and(|host| !host.accounts().is_empty())
}

/// Fetch the Blocked list's copy again (`ScreeningWorker`, the app coming to the front): the host's.
pub fn refresh_screening() {
    match host() {
        Some(host) => host.refresh_screening(),
        None => log::info!("Phone app: no host to refresh the screening"),
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
