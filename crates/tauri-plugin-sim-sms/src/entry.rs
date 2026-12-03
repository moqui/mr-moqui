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

//! The crate's entry points: the host's install ([`init`]), the shell's `sim_*` commands (moqui-mobile's, with the
//! current account and the page's arguments), the pushes, and what the Kotlin hands over (the `SimSmsNative` exports
//! of android.rs: a text received, a send answered, an MMS pushed or fetched, the take, a reply, a compose).
//!
//! Each works on a [`Ctx`]: the host, the crate's Kotlin and the state file. Without them (before the host is
//! installed, or off Android) a command answers `{unavailable: true}`.

use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

use base64::Engine;
use serde_json::{json, Value};

use crate::phone::{self, Phone, Row};
use crate::state::{self, Store};
use crate::{import as imports, keys, pdu, queue, send as sends, SimHost};

/// The host, once moqui-mobile installed it.
static HOST: OnceLock<Arc<dyn SimHost>> = OnceLock::new();
/// The crate's Kotlin (Android's JNI), from the host's install.
static PHONE: OnceLock<Arc<dyn Phone>> = OnceLock::new();
/// The state file, under the host's directory.
static STORE: OnceLock<Store> = OnceLock::new();

/// Install the app's host (moqui-mobile's `Native.init` and the app's setup): the first one stays. On Android the
/// process's start follows on a thread of its own: a send cut off by the last process answered `uncertain`, the
/// check-in (`/qapps/simBridge`), the take, and the queue fed.
pub fn init(host: Arc<dyn SimHost>) {
    if HOST.set(host).is_err() {
        log::debug!("SIM texts: the host was installed already");
    } else {
        start_android();
    }
}

/// The crate's Kotlin installed, and the process's start on a thread of its own.
#[cfg(target_os = "android")]
fn start_android() {
    let _ = PHONE.set(Arc::new(crate::android::AndroidPhone));
    let started = std::thread::Builder::new().name("sim-sms-start".to_string()).spawn(|| {
        with_ctx(start);
    });
    if let Err(err) = started {
        log::error!("SIM texts: the start did not run: {err}");
    }
}

/// Off Android there is no Kotlin: the entry points answer `{unavailable: true}`.
#[cfg(not(target_os = "android"))]
fn start_android() {}

/// The host, when it is installed.
pub fn host() -> Option<Arc<dyn SimHost>> {
    HOST.get().cloned()
}

/// What one call works on: the host, the Kotlin, the state, this process's session and the time.
pub(crate) struct Ctx<'a> {
    pub(crate) host: &'a dyn SimHost,
    pub(crate) phone: &'a dyn Phone,
    pub(crate) store: &'a Store,
    /// This process's own id: a send marked sending by another was cut off.
    pub(crate) session: &'a str,
    /// Milliseconds since 1970.
    pub(crate) now: i64,
}

/// This process's session id.
fn session() -> &'static str {
    static SESSION: OnceLock<String> = OnceLock::new();
    SESSION.get_or_init(|| {
        let mut bytes = [0u8; 8];
        let _ = getrandom::fill(&mut bytes);
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    })
}

/// Milliseconds since 1970.
pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| i64::try_from(since.as_millis()).unwrap_or(i64::MAX))
}

/// `work` with the host, the Kotlin and the state; none before the host is installed (or off Android).
fn with_ctx<T>(work: impl FnOnce(&Ctx<'_>) -> T) -> Option<T> {
    let host = HOST.get()?;
    let phone = PHONE.get()?;
    let store = STORE.get_or_init(|| Store::open(&host.data_dir()));
    Some(work(&Ctx {
        host: host.as_ref(),
        phone: phone.as_ref(),
        store,
        session: session(),
        now: now_ms(),
    }))
}

/// The answer of an entry point with no host or Kotlin.
fn unavailable() -> Value {
    json!({ "unavailable": true })
}

/// A refusal as the page's answer (`{reasonCode, reason}`): every command answers an object, never an error.
pub(crate) fn refused(answer: Result<Value, String>) -> Result<Value, String> {
    Ok(answer.unwrap_or_else(|reason| {
        let code = if reason.contains("threadId") {
            "noThread"
        } else {
            "failed"
        };
        json!({ "reasonCode": code, "reason": reason })
    }))
}

/// A process's start: sends cut off answered `uncertain`, the SIMs read, and with the sync on the check-in, the take
/// (every 15 minutes too) and the queue fed.
pub(crate) fn start(ctx: &Ctx<'_>) {
    sends::on_start(ctx);
    read_lines(ctx);
    let account = ctx.store.read().sync_account;
    ctx.phone.schedule(false, account.is_some());
    if let Some(account) = account {
        match check_in(ctx, &account, None) {
            Ok(answer) if answer["reasonCode"].is_string() => {
                log::warn!("SIM texts: the check-in was refused: {}", answer["reasonCode"]);
            }
            Ok(_) => {}
            Err(err) => log::warn!("SIM texts: no check-in: {err}"),
        }
        sends::take(ctx);
        queue::pump(ctx);
    }
}

/// The SIMs, read again and kept.
fn read_lines(ctx: &Ctx<'_>) -> Vec<state::Line> {
    let lines = ctx.phone.lines();
    if !lines.is_empty() && ctx.store.read().lines != lines {
        ctx.store.with(|state| state.lines.clone_from(&lines));
    }
    lines
}

/// The phone's check-in, or the sync turned on (`/qapps/simBridge`): its install id, name and SIMs (each number in
/// E.164, or none), and `importDone` when given. The server's answer (`{chatBridgeId, created, importDone}`, or a
/// `reasonCode`).
///
/// # Errors
///
/// No answer, or one that is not 2xx.
pub(crate) fn check_in(ctx: &Ctx<'_>, account: &str, import_done: Option<bool>) -> Result<Value, String> {
    let lines: Vec<Value> = read_lines(ctx)
        .iter()
        .take(4)
        .map(|line| {
            json!({ "subId": line.sub_id, "number": line.e164, "carrier": line.carrier,
                "countryIso": line.country_iso.to_ascii_lowercase() })
        })
        .collect();
    let lines = Value::Array(lines).to_string();
    let install = ctx.store.read().install_id;
    let name = ctx.phone.phone_name();
    let mut form = vec![
        ("installId", install.as_str()),
        ("phoneName", name.as_str()),
        ("lines", lines.as_str()),
    ];
    match import_done {
        Some(true) => form.push(("importDone", "true")),
        Some(false) => form.push(("importDone", "false")),
        None => {}
    }
    let posted = ctx.host.post(account, "/qapps/simBridge", &form)?;
    let answer = posted.json();
    if posted.ok() {
        Ok(answer)
    } else {
        Err(format!(
            "{} {}",
            posted.status,
            answer["reasonCode"].as_str().unwrap_or_default()
        ))
    }
}

/// The page's thread id (`threadId`, a number or its text, `sim:` before it or not).
fn thread_arg(args: &Value) -> Option<i64> {
    match &args["threadId"] {
        Value::Number(id) => id.as_i64(),
        Value::String(id) => id.trim().trim_start_matches("sim:").parse().ok(),
        _ => None,
    }
    .filter(|id| *id > 0)
}

/// The page's `before` (epoch ms), or none.
fn before_arg(args: &Value) -> Option<i64> {
    args["before"].as_i64().filter(|before| *before > 0)
}

/// The page's `limit`, from 1 to `max`, else `default`.
fn limit_arg(args: &Value, default: usize, max: usize) -> usize {
    args["limit"]
        .as_u64()
        .and_then(|limit| usize::try_from(limit).ok())
        .filter(|limit| *limit > 0)
        .map_or(default, |limit| limit.min(max))
}

/// `sim_state`'s `sms`: `{built, held, syncAccount, lost}`. `held`: the app is the default SMS app; `syncAccount`: the
/// account whose server the SIM threads sync to, or null; `lost`: the role was taken by another app since it was
/// given (the shell's row says so).
#[must_use]
pub fn state(account: Option<&str>) -> Value {
    let _ = account;
    with_ctx(state_of).unwrap_or_else(|| json!({ "built": true, "held": false, "syncAccount": null, "lost": false }))
}

pub(crate) fn state_of(ctx: &Ctx<'_>) -> Value {
    let held = ctx.phone.role_held();
    let mut state = ctx.store.read();
    if held && !state.role_given {
        ctx.store.with(|state| state.role_given = true);
        state.role_given = true;
    }
    json!({ "built": true, "held": held, "syncAccount": state.sync_account, "lost": state.role_given && !held })
}

/// The answer of the role's question, which the Kotlin gives (`SimSmsNative.roleAnswered`).
static ROLE_ANSWER: Mutex<Option<String>> = Mutex::new(None);
static ROLE_ANSWERED: Condvar = Condvar::new();
/// How long the role's question waits for the person.
const ROLE_WAIT: Duration = Duration::from_secs(300);

/// The role's question answered: `held`, `refused` or `cancelled`.
pub fn role_answered(answer: &str) {
    *ROLE_ANSWER.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(answer.to_string());
    ROLE_ANSWERED.notify_all();
}

/// `sim_role_request` with `{role: "sms"}`: the RCS warning (the crate's dialog), then Android's role dialog; waits for
/// the person's answer. `{state: held | refused | cancelled}`.
///
/// # Errors
///
/// The native code failed.
pub fn role_request(account: Option<&str>, args: &Value) -> Result<Value, String> {
    let _ = (account, args);
    refused(with_ctx(role_request_in).unwrap_or_else(|| Ok(unavailable())))
}

fn role_request_in(ctx: &Ctx<'_>) -> Result<Value, String> {
    if ctx.phone.role_held() {
        ctx.store.with(|state| state.role_given = true);
        return Ok(json!({ "state": "held" }));
    }
    *ROLE_ANSWER.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    ctx.phone.role_request()?;
    let waiting = ROLE_ANSWER.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let (mut answered, _) = ROLE_ANSWERED
        .wait_timeout_while(waiting, ROLE_WAIT, |answer| answer.is_none())
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let answer = answered.take().unwrap_or_else(|| "cancelled".to_string());
    drop(answered);
    let held = ctx.phone.role_held();
    if held {
        ctx.store.with(|state| state.role_given = true);
    }
    let answer = if held { "held" } else { answer.as_str() };
    Ok(json!({ "state": answer }))
}

/// `sim_sync_set`: `{on: true, account}` turns the sync on for the account (the current one when none is named):
/// `/qapps/simBridge`, then the import (unless the server has it). `{on: false, deleteRooms}` turns it off: nothing
/// more goes to the server (the queue and the import go), then the server is told. `{state: on | off | unavailable |
/// refused, reason}`.
///
/// # Errors
///
/// The native code failed.
pub fn sync_set(account: Option<&str>, args: &Value) -> Result<Value, String> {
    Ok(with_ctx(|ctx| sync_set_in(ctx, account, args)).unwrap_or_else(unavailable))
}

pub(crate) fn sync_set_in(ctx: &Ctx<'_>, account: Option<&str>, args: &Value) -> Value {
    if args["on"].as_bool() == Some(true) {
        let Some(account) = args["account"].as_str().or(account).map(str::to_string) else {
            return json!({ "state": "refused", "reason": "No account is signed in" });
        };
        if !ctx.host.accounts().contains(&account) {
            return json!({ "state": "refused", "reason": "That account is not signed in here" });
        }
        let answer = match check_in(ctx, &account, None) {
            Ok(answer) => answer,
            Err(err) => return json!({ "state": "refused", "reason": err }),
        };
        match answer["reasonCode"].as_str() {
            Some("syncOff") => return json!({ "state": "unavailable", "reason": "syncOff" }),
            Some(reason) => return json!({ "state": "refused", "reason": reason }),
            None => {}
        }
        ctx.store.with(|state| state.sync_account = Some(account.clone()));
        let importing = answer["importDone"].as_bool() != Some(true);
        if importing {
            if let Err(err) = imports::start(ctx) {
                log::error!("SIM texts: the import did not start: {err}");
            }
        }
        ctx.phone.schedule(true, true);
        sends::take(ctx);
        queue::pump(ctx);
        return json!({ "state": "on", "chatBridgeId": answer["chatBridgeId"], "importing": importing });
    }
    let Some(account) = ctx.store.with(|state| {
        let account = state.sync_account.take();
        state.import = None;
        state.queue.clear();
        account
    }) else {
        return json!({ "state": "off" });
    };
    ctx.phone.schedule(false, false);
    let install = ctx.store.read().install_id;
    let delete = if args["deleteRooms"].as_bool() == Some(true) {
        "true"
    } else {
        "false"
    };
    let told = ctx
        .host
        .post(
            &account,
            "/qapps/simBridge",
            &[
                ("installId", install.as_str()),
                ("sync", "false"),
                ("deleteRooms", delete),
            ],
        )
        .is_ok_and(|posted| posted.ok());
    json!({ "state": "off", "told": told })
}

/// `sim_import`: the import again from the start ("Import again"). `{state: started, threads}` or `{state: off}`.
///
/// # Errors
///
/// The provider did not list the threads.
pub fn import(account: Option<&str>, args: &Value) -> Result<Value, String> {
    let _ = (account, args);
    refused(
        with_ctx(|ctx| -> Result<Value, String> {
            if ctx.store.read().sync_account.is_none() {
                return Ok(json!({ "state": "off" }));
            }
            let threads = imports::start(ctx)?;
            queue::pump(ctx);
            Ok(json!({ "state": "started", "threads": threads }))
        })
        .unwrap_or_else(|| Ok(unavailable())),
    )
}

/// `sim_lines`: the SIMs, `{simList: [{subId, slot, carrier, number, countryIso}]}` (also the dialer's, when it is not
/// built).
///
/// # Errors
///
/// The native code failed.
pub fn lines(account: Option<&str>, args: &Value) -> Result<Value, String> {
    let _ = (account, args);
    Ok(with_ctx(|ctx| {
        let lines: Vec<Value> = read_lines(ctx)
            .iter()
            .map(|line| {
                json!({ "subId": line.sub_id, "slot": line.slot, "carrier": line.carrier,
                    "number": line.e164.clone().unwrap_or_else(|| line.number.clone()),
                    "countryIso": line.country_iso })
            })
            .collect();
        json!({ "simList": lines })
    })
    .unwrap_or_else(unavailable))
}

/// `sim_threads`: the SIM threads by their last message, `{before, limit}` a page of them: `{threads: [{threadId, key,
/// numbers, snippet, date, unreadCount, subId, outgoing}]}`, `key` the room's (null for a thread the server would not
/// take) and `numbers` the other members' keys.
///
/// # Errors
///
/// The provider did not answer.
pub fn threads(account: Option<&str>, args: &Value) -> Result<Value, String> {
    let _ = account;
    refused(with_ctx(|ctx| threads_in(ctx, args)).unwrap_or_else(|| Ok(unavailable())))
}

pub(crate) fn threads_in(ctx: &Ctx<'_>, args: &Value) -> Result<Value, String> {
    let own = ctx.store.read().own_numbers();
    let threads = ctx.phone.threads(before_arg(args), limit_arg(args, 200, 500))?;
    let listed: Vec<Value> = threads
        .iter()
        .map(|thread| {
            let people: Vec<String> = thread.recipients.iter().filter_map(phone::Addr::key).collect();
            let room = keys::room_of(&people, &own);
            let numbers = match &room {
                Some(room) if room.is_group() => room.members.clone(),
                Some(room) => vec![room.key.clone()],
                None => people,
            };
            json!({
                "threadId": thread.thread_id,
                "key": room.map(|room| room.key),
                "numbers": numbers,
                "snippet": thread.snippet,
                "date": thread.date,
                "unreadCount": thread.unread_count,
                "subId": thread.sub_id,
                "outgoing": thread.outgoing,
            })
        })
        .collect();
    Ok(json!({ "threads": listed }))
}

/// The largest picture shown in a thread's page, and the most bytes of them a page.
const PICTURE_SHOWN_MAX: usize = 1024 * 1024;
const PICTURES_PAGE_MAX: usize = 6 * 1024 * 1024;

/// `sim_thread`: a page of a thread's messages, `{threadId, before, limit}`: `{messages: [{id, date, text, outgoing,
/// status, sender, files: [{contentType, name, dataUrl}]}], more}`, oldest first; a picture as a `data:` URL (null past
/// its size, or past the page's).
///
/// # Errors
///
/// No thread, or the provider did not answer.
pub fn thread(account: Option<&str>, args: &Value) -> Result<Value, String> {
    let _ = account;
    refused(with_ctx(|ctx| thread_in(ctx, args)).unwrap_or_else(|| Ok(unavailable())))
}

pub(crate) fn thread_in(ctx: &Ctx<'_>, args: &Value) -> Result<Value, String> {
    let thread = thread_arg(args).ok_or("A thread's messages need its threadId")?;
    let limit = limit_arg(args, 50, 200);
    let rows = ctx.phone.messages(thread, before_arg(args), limit)?;
    let mut shown = 0usize;
    let mut messages = Vec::with_capacity(rows.len());
    for row in &rows {
        let mut files = Vec::new();
        for part in row
            .parts
            .iter()
            .filter(|part| part.content_type != "text/plain" && part.content_type != "application/smil")
        {
            // a size the provider does not keep (-1) is read and checked
            let small = part.size <= 0 || usize::try_from(part.size).is_ok_and(|size| size <= PICTURE_SHOWN_MAX);
            let url = if part.content_type.starts_with("image/") && small && shown < PICTURES_PAGE_MAX {
                ctx.phone
                    .part_bytes(part.part_id)
                    .filter(|bytes| bytes.len() <= PICTURE_SHOWN_MAX)
                    .map(|bytes| {
                        shown += bytes.len();
                        format!(
                            "data:{};base64,{}",
                            part.content_type,
                            base64::engine::general_purpose::STANDARD.encode(bytes)
                        )
                    })
            } else {
                None
            };
            files.push(json!({ "contentType": part.content_type, "name": part.name, "dataUrl": url }));
        }
        let sender = if row.outgoing {
            None
        } else {
            row.sender.as_ref().and_then(phone::Addr::key)
        };
        messages.push(json!({
            "id": row.page_id(),
            "date": row.date,
            "text": row.text,
            "outgoing": row.outgoing,
            "status": row.status,
            "sender": sender,
            "files": files,
        }));
    }
    Ok(json!({ "more": rows.len() >= limit, "messages": messages }))
}

/// `sim_send`: a text on the SIM, `{threadId, numbers, text, subId}` (`threadId` null for a new thread): `{id,
/// threadId}`, or `{reasonCode}` when it was not sent (`noNumber`, `noReply`, `empty`, `tooManyRecipients`, ...).
///
/// # Errors
///
/// The native code failed.
pub fn send(account: Option<&str>, args: &Value) -> Result<Value, String> {
    let _ = account;
    Ok(with_ctx(|ctx| send_in(ctx, args)).unwrap_or_else(unavailable))
}

pub(crate) fn send_in(ctx: &Ctx<'_>, args: &Value) -> Value {
    let numbers: Vec<String> = args["numbers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .take(keys::MEMBERS_MAX + 1)
        .map(str::to_string)
        .collect();
    let text: String = args["text"].as_str().unwrap_or("").chars().take(5000).collect();
    let tag = ctx.store.with(|state| format!("l:{}", state.next_seq()));
    let job = sends::Job {
        tag: tag.clone(),
        numbers,
        text,
        files: Vec::new(),
        sub_id: args["subId"].as_i64(),
    };
    match sends::send_marked(ctx, &job, None) {
        Ok(started) => {
            let thread = Some(started.thread_id)
                .filter(|id| *id > 0)
                .or_else(|| thread_arg(args));
            ctx.host.tell_page("simChanged", &json!({ "threadId": thread }));
            json!({ "id": tag, "threadId": thread })
        }
        Err(reason) => json!({ "reasonCode": reason }),
    }
}

/// `sim_read`: a thread read and seen, `{threadId}`, and its notification cancelled.
///
/// # Errors
///
/// No thread, or the provider did not answer.
pub fn read(account: Option<&str>, args: &Value) -> Result<Value, String> {
    let _ = account;
    with_ctx(|ctx| -> Result<Value, String> {
        let thread = thread_arg(args).ok_or("A thread read needs its threadId")?;
        ctx.phone.mark_read(thread)?;
        Ok(json!({ "read": true }))
    })
    .map_or_else(|| Ok(unavailable()), refused)
}

/// `sim_delete`: a thread deleted from the phone, `{threadId}`: `{deleted: true}`.
///
/// # Errors
///
/// No thread, or the provider did not answer.
pub fn delete(account: Option<&str>, args: &Value) -> Result<Value, String> {
    let _ = account;
    with_ctx(|ctx| -> Result<Value, String> {
        let thread = thread_arg(args).ok_or("A thread deleted needs its threadId")?;
        ctx.phone.delete_thread(thread)?;
        ctx.host.tell_page("simChanged", &json!({ "threadId": thread }));
        Ok(json!({ "deleted": true }))
    })
    .map_or_else(|| Ok(unavailable()), refused)
}

/// A push of a `sim` kind for `account` (`Native.pluginPush`, opened with the account's keys): `simSend` starts the
/// crate's expedited take (`SimTakeWorker`, which a push lowered in priority does not hold back). Not on the main
/// thread.
pub fn on_push(account: &str, kind: &str, json: &Value) {
    let _ = json;
    let taken = with_ctx(|ctx| {
        if kind != "simSend" {
            log::info!("SIM texts: a {kind} push is not one the phone takes");
        } else if ctx.store.read().sync_account.as_deref() == Some(account) {
            ctx.phone.schedule(true, true);
        } else {
            log::info!("SIM texts: a simSend push of an account the texts do not sync to");
        }
    });
    if taken.is_none() {
        log::info!("SIM texts: a {kind} push before the host was installed");
    }
}

/// A text received and written to the provider (its row): `{notify, blocked, senderKey}`, `notify` false for a sender
/// on a Blocked list (written, not notified); with the sync on, it goes to the server.
pub fn on_received(row: &Row) -> Value {
    with_ctx(|ctx| received_in(ctx, row)).unwrap_or_else(|| json!({ "notify": true }))
}

pub(crate) fn received_in(ctx: &Ctx<'_>, row: &Row) -> Value {
    let sender = row
        .sender
        .as_ref()
        .and_then(phone::Addr::key)
        .or_else(|| row.recipients.first().and_then(phone::Addr::key));
    let blocked = sender
        .as_deref()
        .is_some_and(|key| keys::is_e164(key) && ctx.host.screening(key).blocked);
    queue::live(ctx, row);
    ctx.host.tell_page("simChanged", &json!({ "threadId": row.thread_id }));
    json!({ "notify": !blocked, "blocked": blocked, "senderKey": sender })
}

/// A text the phone sent (its row, set sent): with the sync on it goes to the server as the user's own, unless it was
/// a delivery of the server's.
pub fn on_outgoing(row: &Row) {
    with_ctx(|ctx| {
        queue::live(ctx, row);
        ctx.host.tell_page("simChanged", &json!({ "threadId": row.thread_id }));
    });
}

/// A part of a send answered by its sent intent (Android's result: `-1` is OK): `{done, ok}`.
pub fn on_sent(tag: &str, count: u32, result_code: i64) -> Value {
    with_ctx(|ctx| sends::sent_part(ctx, tag, count, result_code == -1, result_code))
        .unwrap_or_else(|| json!({ "done": true, "ok": result_code == -1 }))
}

/// A part of an SMS send delivered (its delivery intent).
pub fn on_delivered(tag: &str, ok: bool) {
    with_ctx(|ctx| {
        sends::delivered(ctx, tag, ok);
        ctx.host.tell_page("simChanged", &json!({}));
    });
}

/// An MMS send answered (Android's result, `-1` OK, and the MMSC's m-send-conf): `{done, ok, messageId}`.
pub fn on_mms_sent(tag: &str, result_code: i64, conf: Option<&[u8]>) -> Value {
    with_ctx(|ctx| sends::mms_sent(ctx, tag, result_code == -1, result_code, conf))
        .unwrap_or_else(|| json!({ "done": true, "ok": result_code == -1 }))
}

/// A WAP push of an MMS PDU (`WAP_PUSH_DELIVER`'s `data`): what it is. A notification (130) `{type: notification,
/// transactionId, contentLocation, from, subject, size, expiry}` for the Kotlin to fetch; a delivery report (134)
/// `{type: delivered, messageId, ok}` and a read report (136) `{type: read, messageId, read}` of a sent MMS; `{type:
/// other}`, or `{type: error}` for one that does not read.
pub fn on_mms_push(pdu_bytes: &[u8]) -> Value {
    match pdu::decode(pdu_bytes) {
        Ok(pdu::Pdu::Notification(notified)) => {
            let expiry = match notified.expiry {
                Some(pdu::Expiry::At(at)) => json!(at),
                Some(pdu::Expiry::In(seconds)) => json!(now_ms() / 1000 + i64::try_from(seconds).unwrap_or(0)),
                None => Value::Null,
            };
            json!({
                "type": "notification",
                "transactionId": notified.transaction_id,
                "contentLocation": notified.content_location,
                "from": notified.from,
                "subject": notified.subject,
                "size": notified.message_size,
                "expiry": expiry,
            })
        }
        Ok(pdu::Pdu::DeliveryInd(delivered)) => {
            let ok = delivered.status == pdu::STATUS_RETRIEVED;
            with_ctx(|ctx| {
                if let Some(tag) = sends::tag_of_message(ctx, &delivered.message_id) {
                    sends::delivered(ctx, &tag, ok);
                }
                ctx.host.tell_page("simChanged", &json!({}));
            });
            json!({ "type": "delivered", "messageId": delivered.message_id, "ok": ok })
        }
        Ok(pdu::Pdu::ReadOrigInd(read)) => {
            json!({ "type": "read", "messageId": read.message_id, "read": read.read_status == pdu::READ_STATUS_READ })
        }
        Ok(other) => {
            log::info!("SIM texts: an MMS push of another type: {other:?}");
            json!({ "type": "other" })
        }
        Err(err) => {
            log::warn!("SIM texts: an MMS push does not read: {err}");
            json!({ "type": "error", "reason": err.to_string() })
        }
    }
}

/// An MMS fetched (`downloadMultimediaMessage`'s file, an m-retrieve-conf): `{ok: false, status}` when its
/// `X-Mms-Retrieve-Status` is not OK (the message stays failed to download, with Retry); else `{ok: true, transactionId,
/// messageId, from, to, cc, subject, date, text, parts: [{contentType, name, cid, location, charset, text | file}]}`,
/// each file's bytes in a file of the crate's for the Kotlin to write to the provider (and delete).
pub fn on_mms_downloaded(pdu_bytes: &[u8]) -> Value {
    let dir = with_ctx(|ctx| ctx.store.dir().join("in"));
    downloaded_into(pdu_bytes, dir.as_deref(), now_ms())
}

pub(crate) fn downloaded_into(pdu_bytes: &[u8], dir: Option<&std::path::Path>, stamp: i64) -> Value {
    let message = match pdu::decode(pdu_bytes) {
        Ok(pdu::Pdu::RetrieveConf(message)) => message,
        Ok(other) => {
            log::warn!("SIM texts: a fetched MMS is not an m-retrieve-conf: {other:?}");
            return json!({ "ok": false, "status": "notRetrieveConf" });
        }
        Err(err) => {
            log::warn!("SIM texts: a fetched MMS does not read: {err}");
            return json!({ "ok": false, "status": err.to_string() });
        }
    };
    if !message.retrieved() {
        return json!({ "ok": false, "status": message.headers.retrieve_status,
            "reason": message.headers.retrieve_text });
    }
    let mut parts = Vec::new();
    for (at, part) in message.parts.iter().enumerate() {
        let media = part.content_type.media.as_str();
        let mut entry = json!({ "contentType": media, "name": part.name(), "cid": part.content_id,
            "location": part.content_location });
        if media == "text/plain" || media == "application/smil" {
            entry["text"] = json!(pdu::wsp::decode_text(
                &part.data,
                part.content_type.charset.unwrap_or(pdu::wsp::UTF_8)
            ));
            entry["charset"] = json!(pdu::wsp::UTF_8);
        } else {
            let Some(dir) = dir else {
                continue;
            };
            let file = dir.join(format!("{stamp}-{at}"));
            let written = std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&file, &part.data));
            if let Err(err) = written {
                log::error!("SIM texts: a part of a fetched MMS was not kept: {err}");
                continue;
            }
            entry["file"] = json!(file.to_string_lossy());
        }
        parts.push(entry);
    }
    let headers = &message.headers;
    json!({
        "ok": true,
        "transactionId": headers.transaction_id,
        "messageId": headers.message_id,
        "from": headers.from,
        "to": headers.to,
        "cc": headers.cc,
        "subject": headers.subject,
        "date": headers.date.map(|date| i64::try_from(date).unwrap_or(0).saturating_mul(1000)),
        "text": message.text(),
        "parts": parts,
    })
}

/// The m-notifyresp-ind of a notification once fetched (`retrieved`), or deferred.
#[must_use]
pub fn notify_resp(transaction_id: &str, retrieved: bool) -> Vec<u8> {
    let status = if retrieved {
        pdu::STATUS_RETRIEVED
    } else {
        pdu::STATUS_DEFERRED
    };
    pdu::encode_notifyresp_ind(transaction_id, status, true)
}

/// The m-acknowledge-ind of a message fetched later by hand.
#[must_use]
pub fn acknowledge(transaction_id: &str) -> Vec<u8> {
    pdu::encode_acknowledge_ind(transaction_id, true)
}

/// The take (`SimTakeWorker`, the app at the front): the server's deliveries sent and the queue fed; true when it
/// should be tried again.
pub fn on_take() -> bool {
    with_ctx(|ctx| {
        let retry = sends::take(ctx);
        queue::pump(ctx);
        retry
    })
    .unwrap_or(false)
}

/// A reply from a notification or `RESPOND_VIA_MESSAGE` (`{threadId, numbers, text, subId}`), as the page's send.
pub fn on_reply(json: &Value) -> Value {
    with_ctx(|ctx| send_in(ctx, json)).unwrap_or_else(unavailable)
}

/// The Blocked list's copy fetched again from each account's server (`SimScreeningWorker`, every 6 hours, the job the
/// phone app's plugin schedules under the same name). Makes requests, so never on the main thread.
pub fn on_refresh_screening() {
    match HOST.get() {
        Some(host) => host.refresh_screening(),
        None => log::info!("SIM texts: the Blocked list was not fetched before the host was installed"),
    }
}

/// A compose Android handed the app (`SENDTO`, `SEND`; `{numbers, text}`): the nonce of its `/sim` link, or none.
pub fn on_compose(json: &Value) -> Option<String> {
    HOST.get()?.keep_link(json)
}
