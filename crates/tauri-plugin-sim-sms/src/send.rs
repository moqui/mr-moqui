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

//! Sending on the SIM (plans/archive/Comms-Messaging2.md §2, *Sending* and *Out*): the server's deliveries, taken from
//! `/qapps/simOutbox` (each file by `/qapps/simFile`) and answered by `sim-sent` operations to `/qapps/simSent`, and
//! the phone's own (the page's, a notification's Reply, `RESPOND_VIA_MESSAGE`).
//!
//! Sent once:
//! - one take at a time ([`take`]): the push, a start and the front each ask the one taker; one asked while it runs
//!   makes it go round once more;
//! - before Android is asked to send, the send's tag (`d:<chatBridgeDeliveryId>`) is written to the state file as
//!   sending; a take skips a tag sending or answered. A tag still sending at the next start (another process's), with
//!   no sent intent heard, is answered `uncertain` and never sent again ([`on_start`]);
//! - the provider row written for a delivery is kept with its id, and never goes back as the phone's text.
//!
//! An SMS goes by `sendMultipartTextMessage` (one row, a sent and a delivery intent per part); an MMS (files, more than
//! one recipient, or a text longer than the carrier's `MMS_CONFIG_SMS_TO_MMS_TEXT_THRESHOLD` parts) is an m-send-req
//! made here, its pictures scaled to the carrier's `MMS_CONFIG_MAX_MESSAGE_SIZE` (another file over it is refused,
//! `mediaTooLarge`).

use std::sync::atomic::Ordering;

use serde_json::{json, Value};

use crate::keys;
use crate::pdu::{self, Attachment, Outgoing, Pdu};
use crate::phone::{MmsSend, OutPart, Started, TextSend};
use crate::state::Sending;
use crate::{Ctx, QueueError, SIM_SENT};

/// Why a send was not tried: its sending mark was not written (a full disk), so it waits for a later take.
pub const NOT_KEPT: &str = "notKept";

/// The tag of a server's delivery.
pub fn delivery_tag(id: &str) -> String {
    format!("d:{id}")
}

/// What a send is: its numbers (as Android dials them), text, files and SIM.
#[derive(Debug, Clone, Default)]
pub struct Job {
    pub tag: String,
    pub numbers: Vec<String>,
    pub text: String,
    /// `(content type, name, bytes)`.
    pub files: Vec<(String, String, Vec<u8>)>,
    pub sub_id: Option<i64>,
}

/// The number Android sends to for one the server or the page names: an E.164 number, a short code's digits (`x:`
/// left off), or a number as typed (its digits and `+`); none for a named sender (no reply) or no number.
#[must_use]
pub fn dial_number(given: &str) -> Option<String> {
    let given = given.trim();
    if let Some(number) = keys::send_number(given) {
        return Some(number);
    }
    if given.starts_with("x:") {
        return None;
    }
    let number: String = given
        .chars()
        .filter(|c| !matches!(c, ' ' | '-' | '.' | '(' | ')'))
        .collect();
    let digits = number.strip_prefix('+').unwrap_or(&number);
    (!digits.is_empty() && digits.len() <= 20 && digits.bytes().all(|c| c.is_ascii_digit())).then_some(number)
}

/// How many SMS parts a text takes: GSM 7-bit (160, or 153 a part) when it is plain ASCII, else UCS-2 (70, or 67).
#[must_use]
pub fn sms_parts(text: &str) -> usize {
    let gsm = text.chars().all(|c| {
        c == '\n'
            || c == '\r'
            || (' '..='~').contains(&c) && !matches!(c, '[' | ']' | '{' | '}' | '\\' | '^' | '~' | '|' | '`')
    });
    let (count, one, each) = if gsm {
        (text.chars().count(), 160, 153)
    } else {
        (text.encode_utf16().count(), 70, 67)
    };
    if count <= one {
        1
    } else {
        count.div_ceil(each)
    }
}

/// Send `job` on the SIM: by SMS, or as an MMS when it has files, several numbers, or a text longer than the carrier
/// allows an SMS. What Android took (its provider row), or why not (`noNumber`, `noReply`, `tooManyRecipients`,
/// `mediaTooLarge`, `empty`, or the native code's error).
///
/// # Errors
///
/// Why it was not sent.
pub fn send_out(ctx: &Ctx<'_>, job: &Job) -> Result<Started, String> {
    let numbers: Vec<String> = job.numbers.iter().filter_map(|number| dial_number(number)).collect();
    if numbers.is_empty() {
        return Err(if job.numbers.iter().any(|number| number.starts_with("x:")) {
            "noReply".to_string()
        } else {
            "noNumber".to_string()
        });
    }
    if job.text.trim().is_empty() && job.files.is_empty() {
        return Err("empty".to_string());
    }
    let config = ctx.phone.mms_config(job.sub_id);
    let mms = !job.files.is_empty()
        || numbers.len() > 1
        || (config.sms_to_mms_text_threshold > 0
            && i64::try_from(sms_parts(&job.text)).unwrap_or(i64::MAX) > config.sms_to_mms_text_threshold);
    if !mms {
        return ctx.phone.send_text(&TextSend {
            tag: job.tag.clone(),
            sub_id: job.sub_id,
            number: numbers[0].clone(),
            text: job.text.clone(),
        });
    }
    if config.recipient_limit > 0 && i64::try_from(numbers.len()).unwrap_or(i64::MAX) > config.recipient_limit {
        return Err("tooManyRecipients".to_string());
    }
    let attachments = fit_files(ctx, job, &config)?;
    let transaction_id = ctx
        .store
        .with(|state| format!("T{:x}{:04x}", ctx.now, state.next_seq() & 0xFFFF));
    let pdu_bytes = pdu::encode_send_req(&Outgoing {
        transaction_id: transaction_id.clone(),
        to: numbers.clone(),
        date: u64::try_from(ctx.now / 1000).ok(),
        delivery_report: true,
        expiry_seconds: Some(7 * 86_400),
        text: Some(job.text.clone()).filter(|text| !text.is_empty()),
        attachments: attachments.clone(),
        ..Outgoing::default()
    })
    .map_err(|err| {
        if err == pdu::PduError::TooLarge {
            "mediaTooLarge".to_string()
        } else {
            err.to_string()
        }
    })?;
    let out = ctx.store.dir().join("out");
    std::fs::create_dir_all(&out).map_err(|err| err.to_string())?;
    let stem: String = job
        .tag
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let pdu_file = out.join(format!("{stem}.pdu"));
    std::fs::write(&pdu_file, &pdu_bytes).map_err(|err| err.to_string())?;
    let mut parts = Vec::new();
    for (at, attachment) in attachments.iter().enumerate() {
        let file = out.join(format!("{stem}-{at}"));
        std::fs::write(&file, &attachment.data).map_err(|err| err.to_string())?;
        parts.push(OutPart {
            content_type: attachment.content_type.clone(),
            name: attachment.name.clone(),
            file: file.to_string_lossy().into_owned(),
        });
    }
    ctx.phone.send_mms(&MmsSend {
        tag: job.tag.clone(),
        sub_id: job.sub_id,
        numbers,
        text: job.text.clone(),
        pdu_file: pdu_file.to_string_lossy().into_owned(),
        parts,
        transaction_id,
    })
}

/// The job's files made to fit the carrier's largest MMS (less its headers and text): pictures scaled by the Kotlin to
/// their share, another file over its share refused.
fn fit_files(ctx: &Ctx<'_>, job: &Job, config: &crate::phone::MmsConfig) -> Result<Vec<Attachment>, String> {
    if job.files.is_empty() {
        return Ok(Vec::new());
    }
    let max = usize::try_from(config.max_message_size).unwrap_or(0).max(32 * 1024);
    let room = max.saturating_sub(2048 + job.text.len() + 512 * job.files.len());
    let share = room / job.files.len();
    let mut fitted = Vec::new();
    for (content_type, name, bytes) in &job.files {
        let data = if bytes.len() <= share {
            bytes.clone()
        } else if content_type.starts_with("image/") {
            ctx.phone
                .scale_picture(bytes, share)
                .filter(|scaled| scaled.len() <= share)
                .ok_or_else(|| "mediaTooLarge".to_string())?
        } else {
            return Err("mediaTooLarge".to_string());
        };
        let content_type = if data.len() != bytes.len() && content_type.starts_with("image/") {
            "image/jpeg".to_string()
        } else {
            content_type.clone()
        };
        fitted.push(Attachment {
            content_type,
            name: name.clone(),
            data,
        });
    }
    Ok(fitted)
}

/// Queue a `sim-sent` answer for a delivery (kept in the state file while the outbox is full, sent with the next).
pub fn answer(ctx: &Ctx<'_>, delivery: &str, status: &str, event: Option<&str>, code: Option<&str>) {
    let state = ctx.store.read();
    let mut payload = json!({ "installId": state.install_id, "chatBridgeDeliveryId": delivery, "status": status });
    if let Some(event) = event {
        payload["externalEventId"] = json!(event);
    }
    if let Some(code) = code {
        payload["errorCode"] = json!(code.chars().take(64).collect::<String>());
    }
    ctx.store.with(|state| state.answers.push(payload));
    flush_answers(ctx);
}

/// The answers waiting for the outbox, queued in order while it takes them.
pub fn flush_answers(ctx: &Ctx<'_>) {
    let Some(account) = ctx.store.read().sync_account else {
        return;
    };
    loop {
        let Some(next) = ctx.store.read().answers.first().cloned() else {
            return;
        };
        match ctx.host.queue_op(&account, SIM_SENT, &next, &[]) {
            Ok(()) => {}
            Err(QueueError::Full) => return,
            Err(QueueError::Refused(why)) => log::error!("SIM texts: a send's answer was not taken: {why}"),
        }
        ctx.store.with(|state| {
            if state.answers.first() == Some(&next) {
                state.answers.remove(0);
            }
        });
    }
}

/// At the start of a process: a send of another process still marked sending was cut off with no sent intent heard;
/// a delivery's is answered `uncertain` (never sent again). And the MMS files of old sends go.
pub fn on_start(ctx: &Ctx<'_>) {
    let cut_off: Vec<String> = ctx.store.with(|state| {
        let tags: Vec<String> = state
            .sending
            .iter()
            .filter(|(_, sending)| sending.session != ctx.session)
            .map(|(tag, _)| tag.clone())
            .collect();
        for tag in &tags {
            state.sending.remove(tag);
            state.keep_handled(tag, ctx.now);
        }
        tags
    });
    for tag in cut_off {
        if let Some(delivery) = tag.strip_prefix("d:") {
            log::warn!("SIM texts: delivery {delivery} was being sent when the app stopped: uncertain");
            answer(ctx, delivery, "uncertain", None, None);
        }
    }
    let out = ctx.store.dir().join("out");
    if let Ok(entries) = std::fs::read_dir(&out) {
        for entry in entries.flatten() {
            let old = entry
                .metadata()
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|modified| modified.elapsed().ok())
                .is_some_and(|age| age.as_secs() > 86_400);
            if old {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

/// Take the server's deliveries and send them, one taker at a time: true when it should be tried again (no answer).
pub fn take(ctx: &Ctx<'_>) -> bool {
    if ctx.store.read().sync_account.is_none() {
        return false;
    }
    let Ok(_taking) = ctx.store.taking.try_lock() else {
        ctx.store.take_again.store(true, Ordering::SeqCst);
        return false;
    };
    let mut retry;
    loop {
        ctx.store.take_again.store(false, Ordering::SeqCst);
        retry = take_once(ctx);
        if !ctx.store.take_again.swap(false, Ordering::SeqCst) {
            break;
        }
    }
    retry
}

/// The deliveries' ids of a `simOutbox` answer, with each delivery.
fn deliveries(answer: &Value) -> Vec<(String, &Value)> {
    answer["deliveryList"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|delivery| {
            let id = match &delivery["chatBridgeDeliveryId"] {
                Value::String(id) => id.clone(),
                Value::Number(id) => id.to_string(),
                _ => return None,
            };
            (!id.is_empty() && id.len() <= 64).then_some((id, delivery))
        })
        .collect()
}

/// One take: the outbox listed, each delivery not sending or answered sent.
fn take_once(ctx: &Ctx<'_>) -> bool {
    flush_answers(ctx);
    let state = ctx.store.read();
    let Some(account) = state.sync_account.clone() else {
        return false;
    };
    let install = state.install_id.clone();
    let posted = match ctx
        .host
        .post(&account, "/qapps/simOutbox", &[("installId", install.as_str())])
    {
        Ok(posted) => posted,
        Err(err) => {
            log::warn!("SIM texts: the server's outbox was not read: {err}");
            return true;
        }
    };
    if !posted.ok() {
        log::warn!("SIM texts: the server's outbox answered {}", posted.status);
        return posted.status >= 500 || posted.status == 408 || posted.status == 429;
    }
    let listed = posted.json();
    if let Some(reason) = listed["reasonCode"].as_str() {
        log::info!("SIM texts: the server's outbox is not this phone's now ({reason})");
        return false;
    }
    let mut retry = false;
    for (id, delivery) in deliveries(&listed) {
        let tag = delivery_tag(&id);
        let known = {
            let state = ctx.store.read();
            state.sending.contains_key(&tag) || state.handled.contains_key(&tag)
        };
        if known {
            continue;
        }
        let mut files = Vec::new();
        let mut fetched = true;
        for file in delivery["files"].as_array().into_iter().flatten() {
            let index = file["index"].as_u64().unwrap_or(0).to_string();
            match ctx.host.post(
                &account,
                "/qapps/simFile",
                &[
                    ("installId", install.as_str()),
                    ("chatBridgeDeliveryId", id.as_str()),
                    ("index", index.as_str()),
                ],
            ) {
                Ok(posted) if posted.ok() => {
                    let content_type = file["contentType"]
                        .as_str()
                        .map(str::to_string)
                        .or_else(|| Some(posted.content_type.clone()).filter(|kind| !kind.is_empty()))
                        .unwrap_or_else(|| "application/octet-stream".to_string());
                    files.push((content_type, format!("file{index}"), posted.body));
                }
                answered => {
                    let why = answered.map_or_else(|err| err.to_string(), |posted| format!("status {}", posted.status));
                    log::warn!("SIM texts: a file of delivery {id} was not read: {why}");
                    fetched = false;
                    break;
                }
            }
        }
        if !fetched {
            retry = true;
            continue;
        }
        let job = Job {
            tag: tag.clone(),
            numbers: delivery["numbers"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
            text: delivery["text"].as_str().unwrap_or("").to_string(),
            files,
            sub_id: delivery["subId"].as_i64(),
        };
        if send_marked(ctx, &job, Some(&id)).is_err_and(|why| why == NOT_KEPT) {
            retry = true;
        }
    }
    retry
}

/// Send `job` with its tag written as sending first; a delivery's (`delivery`) refusal answered `failed`. What Android
/// took, or why not.
///
/// # Errors
///
/// Why it was not sent.
pub fn send_marked(ctx: &Ctx<'_>, job: &Job, delivery: Option<&str>) -> Result<Started, String> {
    // sent once: never sent unless its mark is on the disk; a delivery not marked is left for a later take
    let marked = ctx.store.try_with(|state| {
        state.sending.insert(
            job.tag.clone(),
            Sending {
                at: ctx.now,
                session: ctx.session.to_string(),
                ..Sending::default()
            },
        );
    });
    if let Err(err) = marked {
        log::error!("SIM texts: {} was not sent: its mark was not kept ({err})", job.tag);
        return Err(NOT_KEPT.to_string());
    }
    let sent = send_out(ctx, job).and_then(|started| match started.error.clone() {
        Some(error) => Err(error),
        None => Ok(started),
    });
    match &sent {
        Ok(started) => {
            ctx.store.with(|state| {
                let event = started_event(started);
                if let Some(sending) = state.sending.get_mut(&job.tag) {
                    sending.row = Some(event.clone());
                    sending.parts = sending.parts.max(started.parts.max(1));
                    sending.thread_id = Some(started.thread_id);
                }
                if delivery.is_some() {
                    state.keep_server_row(&event, ctx.now);
                }
            });
        }
        Err(why) => {
            log::warn!("SIM texts: a send was refused: {why}");
            ctx.store.with(|state| {
                state.sending.remove(&job.tag);
                state.keep_handled(&job.tag, ctx.now);
            });
            if let Some(delivery) = delivery {
                answer(ctx, delivery, "failed", None, Some(why));
            }
        }
    }
    sent
}

/// The event id of the provider row Android wrote for a send: an MMS's `m:`, an SMS's `s:`.
fn started_event(started: &Started) -> String {
    let kind = if started.kind == "mms" { "m" } else { "s" };
    format!("{kind}:{}:{}", started.row_id, started.date.max(0))
}

/// A part of a send answered (an SMS segment's sent intent; an MMS's one): `{done, ok}` once each part is, when the
/// Kotlin sets the row sent or failed. A delivery's answer goes to the server then: `sent` with its row, or `failed`
/// with Android's code.
pub fn sent_part(ctx: &Ctx<'_>, tag: &str, count: u32, ok: bool, code: i64) -> Value {
    let finished = ctx.store.with(|state| {
        let sending = state.sending.get_mut(tag)?;
        sending.parts = sending.parts.max(count.max(1));
        sending.answered += 1;
        if !ok && sending.failed.is_none() {
            sending.failed = Some(code);
        }
        if sending.answered < sending.parts {
            return Some(None);
        }
        let done = state.sending.remove(tag)?;
        state.keep_handled(tag, ctx.now);
        Some(Some(done))
    });
    match finished {
        None => json!({ "done": true, "ok": ok, "known": false }),
        Some(None) => json!({ "done": false }),
        Some(Some(done)) => {
            let ok = done.failed.is_none();
            if let Some(delivery) = tag.strip_prefix("d:") {
                if ok {
                    answer(ctx, delivery, "sent", done.row.as_deref(), None);
                } else {
                    let code = done.failed.unwrap_or(0).to_string();
                    answer(ctx, delivery, "failed", None, Some(&code));
                }
            }
            json!({ "done": true, "ok": ok, "known": true })
        }
    }
}

/// A send's delivery report (an SMS part's delivery intent, an MMS's m-delivery-ind): a delivery's `delivered`,
/// once.
pub fn delivered(ctx: &Ctx<'_>, tag: &str, ok: bool) {
    let Some(delivery) = tag.strip_prefix("d:") else {
        return;
    };
    let receipt = format!("delivered:{tag}");
    let first = ok
        && ctx.store.with(|state| {
            if state.handled.contains_key(&receipt) {
                return false;
            }
            state.keep_handled(&receipt, ctx.now);
            true
        });
    if first {
        answer(ctx, delivery, "delivered", None, None);
    }
}

/// An MMS send's answer from Android (its sent intent: Android's result, and the MMSC's m-send-conf when there is
/// one): `{done, ok, messageId}`; the Message-ID is kept for its receipts.
pub fn mms_sent(ctx: &Ctx<'_>, tag: &str, result_ok: bool, code: i64, conf: Option<&[u8]>) -> Value {
    let conf = conf.and_then(|bytes| match pdu::decode(bytes) {
        Ok(Pdu::SendConf(conf)) => Some(conf),
        Ok(other) => {
            log::warn!(
                "SIM texts: an MMS send's answer is not an m-send-conf but {}",
                other.name()
            );
            None
        }
        Err(err) => {
            log::warn!("SIM texts: an MMS send's answer does not read: {err}");
            None
        }
    });
    let ok = result_ok && conf.as_ref().is_none_or(pdu::SendConf::ok);
    let code = if result_ok {
        conf.as_ref().map_or(code, |conf| i64::from(conf.response_status))
    } else {
        code
    };
    let message_id = conf.and_then(|conf| conf.message_id);
    if let Some(message_id) = &message_id {
        ctx.store.with(|state| state.keep_mms_id(message_id, tag));
    }
    let mut answered = sent_part(ctx, tag, 1, ok, code);
    answered["messageId"] = json!(message_id);
    answered
}

/// The tag of the MMS send whose Message-ID is `message_id`.
#[must_use]
pub fn tag_of_message(ctx: &Ctx<'_>, message_id: &str) -> Option<String> {
    ctx.store.read().mms_ids.get(message_id).cloned()
}
