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

//! The crate's own queue of texts for the server (plans/archive/Comms-Messaging2.md §2, *In*): a provider row becomes one or
//! two `sim-in` items ([`pending_of`]), kept in the state file, and the queue feeds the outbox at most
//! [`SIM_IN_AT_ONCE`] operations of the account at a time ([`pump`]), so the outbox's 50 always have room for the
//! user's chat sends and a full outbox only leaves a text here.
//!
//! An operation is the next texts of one room, in their order, within the outbox's limits: at most 50 items, 20 files
//! (10 an item) and 48 KiB of JSON. Each group item names its members (the server makes the room from them, whichever
//! item it takes first). An item the server would refuse is left out alone, logged (`refusal`, the server's rules), and
//! an operation the outbox refuses goes again one text an operation, so only the bad text is dropped. The import's rows come in as the queue runs low ([`crate::import`]).

use serde_json::{json, Value};

use crate::keys;
use crate::phone::{Addr, Row};
use crate::state::{Pending, State};
use crate::{Ctx, QueueError, SimFile, SIM_IN, SIM_IN_AT_ONCE};

/// The outbox's limits of a `sim-in` (moqui-client's `check_host`), with room in the JSON for the operation's own
/// fields and its files' names.
pub const OP_ITEMS_MAX: usize = 50;
pub const OP_FILES_MAX: usize = 20;
pub const ITEM_FILES_MAX: usize = 10;
pub const OP_JSON_MAX: usize = 44 * 1024;
/// The longest text of an item, in bytes (an operation of one must fit).
pub const TEXT_MAX: usize = 40 * 1024;
/// How long an MMS's pictures go with it: an older one goes as its text and "[Picture]".
pub const PICTURE_DAYS: i64 = 90;
const DAY_MS: i64 = 86_400_000;

/// Whether a part of an MMS is a file for the server (not its text, not its SMIL).
fn is_file(content_type: &str) -> bool {
    let media = content_type.to_ascii_lowercase();
    media != "text/plain" && media != "application/smil"
}

/// `text` cut to at most `max` bytes, at a character's end.
fn cut(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// The `sim-in` items of a provider row of the thread with `recipients`, at `now`: none for a row the phone wrote for
/// the server, one not sent (a draft, the outbox, a failure), one of no room, or one with nothing in it; two for an MMS
/// of more than 10 files (the second `m:<_id>:<date>:2`, the rest of them and no text).
#[must_use]
pub fn pending_of(row: &Row, recipients: &[Addr], state: &State, now: i64, import: bool) -> Vec<Pending> {
    let event = row.event_id();
    if state.server_rows.contains_key(&event) {
        return Vec::new();
    }
    if row.outgoing && !matches!(row.status.as_str(), "sent" | "delivered") {
        return Vec::new();
    }
    let people: Vec<String> = recipients.iter().filter_map(Addr::key).collect();
    let own = state.own_numbers();
    let Some(room) = keys::room_of(&people, &own) else {
        log::warn!(
            "SIM texts: thread {} has no room the server takes; not synced",
            row.thread_id
        );
        return Vec::new();
    };
    let sender = if row.outgoing {
        // the user's own: the SIM's number, else none (a SIM that reports none; the server keeps it as the owner's)
        state.own_number(row.sub_id).unwrap_or_default()
    } else if room.is_group() {
        match row.sender.as_ref().and_then(Addr::key) {
            Some(sender) => sender,
            None => {
                log::warn!("SIM texts: a group text of no sender the server takes; not synced");
                return Vec::new();
            }
        }
    } else {
        // in a thread of one the other is the sender
        room.key.clone()
    };
    let mut text = cut(&row.text, TEXT_MAX).to_string();
    let mut files: Vec<_> = row
        .parts
        .iter()
        .filter(|part| is_file(&part.content_type))
        .cloned()
        .collect();
    if !files.is_empty() && now - row.date > PICTURE_DAYS * DAY_MS {
        files.clear();
        text = if text.is_empty() {
            "[Picture]".to_string()
        } else {
            format!("{text}\n[Picture]")
        };
    }
    files.truncate(2 * ITEM_FILES_MAX);
    if text.trim().is_empty() && files.is_empty() {
        return Vec::new();
    }
    // a date the provider lost (0 or less, as a restored backup has) is the time it is seen
    let origin = if row.date > 0 { row.date } else { now };
    let item = |event: &str, text: &str| {
        json!({
            "type": "message",
            "externalRoomId": room.key,
            "externalEventId": event,
            "externalUserId": sender,
            "text": text,
            "originDate": origin,
            "subId": row.sub_id,
            "ownerEcho": row.outgoing,
        })
    };
    let rest = if files.len() > ITEM_FILES_MAX {
        files.split_off(ITEM_FILES_MAX)
    } else {
        Vec::new()
    };
    let mut pending = vec![Pending {
        room: room.key.clone(),
        members: room.members.clone(),
        item: item(&event, &text),
        parts: files,
        import,
    }];
    if !rest.is_empty() {
        pending.push(Pending {
            room: room.key.clone(),
            members: room.members.clone(),
            item: item(&format!("{event}:2"), ""),
            parts: rest,
            import,
        });
    }
    // failure tolerance: an item the server would refuse is left out alone (logged), never its operation's others
    pending.retain(|pending| match refusal(pending) {
        None => true,
        Some(reason) => {
            log::error!(
                "SIM texts: {} is not sent to the server ({reason})",
                pending.item["externalEventId"]
            );
            false
        }
    });
    pending
}

/// An event id as the server takes it: `s:` or `m:`, 1 to 19 digits, `:`, 1 to 15 digits, and optionally `:` and 1 or 2
/// digits.
fn event_ok(event: &str) -> bool {
    let Some(rest) = event.strip_prefix("s:").or_else(|| event.strip_prefix("m:")) else {
        return false;
    };
    let parts: Vec<&str> = rest.split(':').collect();
    let digits = |part: &str, max: usize| (1..=max).contains(&part.len()) && part.bytes().all(|c| c.is_ascii_digit());
    match parts.as_slice() {
        [id, date] => digits(id, 19) && digits(date, 15),
        [id, date, nth] => digits(id, 19) && digits(date, 15) && digits(nth, 2),
        _ => false,
    }
}

/// Why the server would refuse a queued item (Sim.js `itemRefusal`, the same rules as moqui-client's outbox), or none:
/// its room key, event id, sender (a person's key; in a thread of one the room's; empty only for the user's own), text
/// (at most 65536 characters), date (above 0), a group's members (2 to 20 person keys whose key is the room's), and a
/// text or a file.
#[must_use]
pub fn refusal(pending: &Pending) -> Option<&'static str> {
    let item = &pending.item;
    let room = item["externalRoomId"].as_str().unwrap_or("");
    if item["type"] != "message" {
        return Some("malformed");
    }
    if !keys::is_room(room) || room != pending.room {
        return Some("badRoom");
    }
    if !event_ok(item["externalEventId"].as_str().unwrap_or("")) {
        return Some("badEvent");
    }
    let echo = item["ownerEcho"].as_bool() == Some(true);
    let sender = item["externalUserId"].as_str().unwrap_or("");
    if !(echo && sender.is_empty()) && (!keys::is_person(sender) || (!echo && !keys::is_group(room) && sender != room))
    {
        return Some("badSender");
    }
    let text = item["text"].as_str().unwrap_or("");
    if text.chars().count() > 65_536 || !(item["subId"].is_null() || item["subId"].is_i64()) {
        return Some("malformed");
    }
    if !item["originDate"].as_i64().is_some_and(|date| date > 0) {
        return Some("badDate");
    }
    if keys::is_group(room) {
        let members = &pending.members;
        if !(2..=keys::MEMBERS_MAX).contains(&members.len())
            || !members.iter().all(|member| keys::is_person(member))
            || keys::group_key(members) != room
        {
            return Some("badMembers");
        }
    } else if !pending.members.is_empty() {
        return Some("badMembers");
    }
    if pending.parts.len() > ITEM_FILES_MAX {
        return Some("badFiles");
    }
    if text.trim().is_empty() && pending.parts.is_empty() {
        return Some("empty");
    }
    None
}

/// The queue's next operation: the indexes of the next texts of the first one's room, in order, within the limits and
/// at most `most` of them.
#[must_use]
pub fn next_batch(queue: &[Pending], most: usize) -> Vec<usize> {
    let Some(first) = queue.first() else {
        return Vec::new();
    };
    let mut taken = Vec::new();
    let (mut files, mut bytes) = (0usize, 64usize);
    for (at, pending) in queue.iter().enumerate() {
        if pending.room != first.room {
            continue;
        }
        let size = pending.item.to_string().len()
            + 8 * pending.parts.len()
            + 96 * pending.parts.len()
            + 24 * pending.members.len();
        if !taken.is_empty()
            && (taken.len() >= most || files + pending.parts.len() > OP_FILES_MAX || bytes + size > OP_JSON_MAX)
        {
            break;
        }
        files += pending.parts.len();
        bytes += size;
        taken.push(at);
    }
    taken
}

/// Feed the outbox of the sync's account from the queue (and the import), while it has fewer than
/// [`SIM_IN_AT_ONCE`] of the crate's operations waiting. One feed at a time; one asked while another runs is left to
/// it (it goes on while there is room).
pub fn pump(ctx: &Ctx<'_>) {
    let Ok(_pumping) = ctx.store.pumping.try_lock() else {
        return;
    };
    let Some(account) = ctx.store.read().sync_account else {
        return;
    };
    // after an operation the outbox refused, its texts go one an operation, so only the one it refuses is dropped
    let mut singles = 0usize;
    // a bound, so a refusing outbox never loops
    for _ in 0..400 {
        if ctx.host.waiting_ops(&account, SIM_IN) >= SIM_IN_AT_ONCE {
            return;
        }
        if ctx.store.read().queue.len() < OP_ITEMS_MAX {
            crate::import::fetch(ctx);
        }
        let state = ctx.store.read();
        let batch = next_batch(&state.queue, if singles > 0 { 1 } else { OP_ITEMS_MAX });
        if batch.is_empty() {
            crate::import::finish_if_done(ctx, &account);
            return;
        }
        let import_done = state.import.as_ref().is_some_and(|import| import.fetched_all)
            && batch.iter().any(|at| state.queue[*at].import)
            && !state
                .queue
                .iter()
                .enumerate()
                .any(|(at, pending)| pending.import && !batch.contains(&at));
        let (payload, files) = operation(ctx, &state, &batch, import_done);
        let events: Vec<Value> = batch
            .iter()
            .map(|at| state.queue[*at].item["externalEventId"].clone())
            .collect();
        match ctx.host.queue_op(&account, SIM_IN, &payload, &files) {
            Ok(()) => {
                singles = singles.saturating_sub(1);
                ctx.store.with(|state| {
                    remove(&mut state.queue, &events);
                    if import_done {
                        state.import = None;
                    }
                });
            }
            Err(QueueError::Full) => return,
            Err(QueueError::Refused(why)) if batch.len() > 1 => {
                // failure tolerance: its texts again one an operation, so only the bad one is dropped
                log::warn!(
                    "SIM texts: the outbox refused an operation of {} texts ({why}); each goes alone",
                    batch.len()
                );
                singles = batch.len();
            }
            Err(QueueError::Refused(why)) => {
                singles = singles.saturating_sub(1);
                log::error!(
                    "SIM texts: {} was not taken by the outbox, and is not sent: {why}",
                    events.first().cloned().unwrap_or(Value::Null)
                );
                ctx.store.with(|state| {
                    remove(&mut state.queue, &events);
                    if import_done {
                        state.import = None;
                    }
                });
            }
        }
    }
}

/// Remove the texts of these event ids from the queue (the queue may have changed while their operation was made: a
/// live text added, the sync turned off).
fn remove(queue: &mut Vec<Pending>, events: &[Value]) {
    queue.retain(|pending| !events.contains(&pending.item["externalEventId"]));
}

/// The `sim-in` operation of the texts at `batch`: its payload (`installId`, the items with their files' indexes, each
/// group item's members, `importDone` with the import's last) and its files, read from the provider. A part
/// that is gone is left out; an item left with nothing says "[Picture]".
fn operation(ctx: &Ctx<'_>, state: &State, batch: &[usize], import_done: bool) -> (Value, Vec<SimFile>) {
    let mut files = Vec::new();
    let mut items = Vec::new();
    for at in batch {
        let pending = &state.queue[*at];
        let mut item = pending.item.clone();
        let mut indexes = Vec::new();
        for part in &pending.parts {
            match ctx.phone.part_bytes(part.part_id) {
                Some(bytes) => {
                    indexes.push(files.len());
                    files.push(SimFile {
                        name: part_name(&part.name, part.part_id, &part.content_type),
                        content_type: part.content_type.clone(),
                        bytes,
                    });
                }
                None => log::warn!("SIM texts: an MMS part is gone from the provider; its text goes without it"),
            }
        }
        if !indexes.is_empty() {
            item["files"] = json!(indexes);
        } else if item["text"].as_str().unwrap_or("").trim().is_empty() {
            item["text"] = json!("[Picture]");
        }
        // each group item names its members, so the room is made whichever item the server takes first
        if !pending.members.is_empty() {
            item["members"] = json!(pending.members);
        }
        items.push(item);
    }
    let mut payload = json!({ "installId": state.install_id, "items": items });
    if import_done {
        payload["importDone"] = json!(true);
    }
    (payload, files)
}

/// A file's name for the server: the part's, else one of its id and type.
fn part_name(name: &str, part_id: i64, content_type: &str) -> String {
    let clean: String = name
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, '.' | '_' | '-' | ' '))
        .take(80)
        .collect();
    let clean = clean.trim().trim_start_matches('.');
    if !clean.is_empty() {
        return clean.to_string();
    }
    let extension = content_type.rsplit('/').next().unwrap_or("bin");
    let extension: String = extension.chars().filter(char::is_ascii_alphanumeric).take(8).collect();
    format!("part-{part_id}.{extension}")
}

/// A live row (received, or sent from the phone) for the server, when the threads sync: left to the import when its
/// thread is one the import has yet to post, else queued, then the queue fed.
pub fn live(ctx: &Ctx<'_>, row: &Row) {
    let queued = ctx.store.with(|state| {
        if state.sync_account.is_none() {
            return false;
        }
        if let Some(import) = &state.import {
            if import
                .threads
                .iter()
                .skip(import.at)
                .any(|thread| *thread == row.thread_id)
            {
                return false;
            }
        }
        let pending = pending_of(row, &row.recipients, state, ctx.now, false);
        let any = !pending.is_empty();
        state.queue.extend(pending);
        any
    });
    if queued {
        pump(ctx);
    }
}
