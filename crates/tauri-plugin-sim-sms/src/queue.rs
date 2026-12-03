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

//! The crate's own queue of texts for the server (plans/Comms-Messaging2.md §2, *In*): a provider row becomes one or
//! two `sim-in` items ([`pending_of`]), kept in the state file, and the queue feeds the outbox at most
//! [`SIM_IN_AT_ONCE`] operations of the account at a time ([`pump`]), so the outbox's 50 always have room for the
//! user's chat sends and a full outbox only leaves a text here.
//!
//! An operation is the next texts of one room, in their order, within the outbox's limits: at most 50 items, 20 files
//! (10 an item) and 48 KiB of JSON. A group's first item in each operation names its members (the server makes the
//! room from them). The import's rows come in as the queue runs low ([`crate::import`]).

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
        // the user's own: the SIM's number, else a key of the room's (the server keeps it as the owner's either way)
        state
            .own_number(row.sub_id)
            .or_else(|| room.members.first().cloned())
            .unwrap_or_else(|| room.key.clone())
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
    let item = |event: &str, text: &str| {
        json!({
            "type": "message",
            "externalRoomId": room.key,
            "externalEventId": event,
            "externalUserId": sender,
            "text": text,
            "originDate": row.date,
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
    pending
}

/// The queue's next operation: the indexes of the next texts of the first one's room, in order, within the limits.
#[must_use]
pub fn next_batch(queue: &[Pending]) -> Vec<usize> {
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
            + if taken.is_empty() {
                24 * pending.members.len()
            } else {
                0
            };
        if !taken.is_empty()
            && (taken.len() >= OP_ITEMS_MAX || files + pending.parts.len() > OP_FILES_MAX || bytes + size > OP_JSON_MAX)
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
    // a bound, so a refusing outbox never loops
    for _ in 0..200 {
        if ctx.host.waiting_ops(&account, SIM_IN) >= SIM_IN_AT_ONCE {
            return;
        }
        if ctx.store.read().queue.len() < OP_ITEMS_MAX {
            crate::import::fetch(ctx);
        }
        let state = ctx.store.read();
        let batch = next_batch(&state.queue);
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
                ctx.store.with(|state| {
                    remove(&mut state.queue, &events);
                    if import_done {
                        state.import = None;
                    }
                });
            }
            Err(QueueError::Full) => return,
            Err(QueueError::Refused(why)) => {
                // failure tolerance: this operation is dropped, the rest go
                log::error!(
                    "SIM texts: {} texts of a room were not taken by the outbox: {why}",
                    batch.len()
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

/// The `sim-in` operation of the texts at `batch`: its payload (`installId`, the items with their files' indexes, a
/// group's members on the first, `importDone` with the import's last) and its files, read from the provider. A part
/// that is gone is left out; an item left with nothing says "[Picture]".
fn operation(ctx: &Ctx<'_>, state: &State, batch: &[usize], import_done: bool) -> (Value, Vec<SimFile>) {
    let mut files = Vec::new();
    let mut items = Vec::new();
    for (nth, at) in batch.iter().enumerate() {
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
        if nth == 0 && !pending.members.is_empty() {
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
