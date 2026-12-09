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

//! The Agent Code outbox (plan 14 §2.2, command rules 1–6).
//!
//! 1. [`Outbox::enqueue`] gives each command a `UUIDv7` `commandId`. The caller saves [`Outbox::to_json`] before it
//!    shows the command as pending.
//! 2. [`Outbox::due`] gives at most one command per thread: the oldest. A lost reply sends the same id and payload
//!    again.
//! 3. The server checks access and refuses a reused id with another payload; the outbox never changes a payload.
//! 4. A command to a removed thread is refused here and moved to the drafts.
//! 5. An entry leaves the outbox only with its terminal receipt. A refused command's text becomes a draft with the
//!    reason.
//! 6. Approvals and thread creation need a live connection. Only commands to known threads are queued.
//!
//! A locked outbox (auth expired, another account) sends nothing until the same account signs in again.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

/// Command types that need a live connection (rule 6).
pub const LIVE_ONLY: &[&str] = &["thread.create", "runtime-request.respond", "project.create"];

/// A new `UUIDv7` (RFC 9562) from `now_ms` and 10 random bytes.
#[must_use]
pub fn uuid_v7(now_ms: u64, random: [u8; 10]) -> String {
    let mut b = [0u8; 16];
    b[..6].copy_from_slice(&now_ms.to_be_bytes()[2..]);
    b[6..].copy_from_slice(&random);
    b[6] = 0x70 | (b[6] & 0x0f);
    b[8] = 0x80 | (b[8] & 0x3f);
    let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

/// Where an entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Queued,
    /// Sent; no reply yet.
    Sent,
}

/// One queued command.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub command_id: String,
    pub thread_id: String,
    /// The whole command, with its `commandId`. Never changed after enqueue.
    pub command: Value,
    pub state: State,
}

/// Text kept for the user after a refusal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    pub thread_id: String,
    pub command_id: String,
    pub text: String,
    pub reason: String,
}

/// Why a command was not queued.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// The command type needs a live connection (rule 6).
    NeedsLive,
    /// The command names no thread, or one the client does not know.
    NoThread,
    /// The thread was removed (rule 4).
    Removed,
    /// The outbox is locked.
    Locked,
}

/// A receipt from the server for one command.
#[derive(Debug, Clone, PartialEq)]
pub enum Receipt {
    Accepted(Value),
    Rejected { code: String, message: String },
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outbox {
    entries: Vec<Entry>,
    drafts: Vec<Draft>,
    receipts: BTreeMap<String, Value>,
    removed: BTreeSet<String>,
    locked: bool,
}

impl Outbox {
    /// Queue `command` (rule 1). `online` is the live connection; `known` says whether a thread id exists on the
    /// client. Returns the `commandId`.
    ///
    /// # Errors
    ///
    /// [`Refused`] when the command cannot be queued.
    pub fn enqueue(
        &mut self,
        mut command: Value,
        online: bool,
        known: impl Fn(&str) -> bool,
        new_id: impl FnOnce() -> String,
    ) -> Result<String, Refused> {
        if self.locked {
            return Err(Refused::Locked);
        }
        let kind = command.get("type").and_then(Value::as_str).unwrap_or_default();
        if LIVE_ONLY.contains(&kind) && !online {
            return Err(Refused::NeedsLive);
        }
        let thread_id = command
            .get("threadId")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or(Refused::NoThread)?;
        if self.removed.contains(&thread_id) {
            return Err(Refused::Removed);
        }
        if kind != "thread.create" && !known(&thread_id) {
            return Err(Refused::NoThread);
        }
        let command_id = match command.get("commandId").and_then(Value::as_str) {
            Some(id) => id.to_string(),
            None => {
                let id = new_id();
                command["commandId"] = json!(id);
                id
            }
        };
        self.entries.push(Entry {
            command_id: command_id.clone(),
            thread_id,
            command,
            state: State::Queued,
        });
        Ok(command_id)
    }

    /// The commands to send now: the oldest of each thread that is not sent (rule 2). None while locked.
    #[must_use]
    pub fn due(&self) -> Vec<&Entry> {
        if self.locked {
            return Vec::new();
        }
        let mut heads: BTreeSet<&str> = BTreeSet::new();
        let mut due = Vec::new();
        for entry in &self.entries {
            if heads.insert(entry.thread_id.as_str()) && entry.state == State::Queued {
                due.push(entry);
            }
        }
        due
    }

    /// The command was written to the socket.
    pub fn sent(&mut self, command_id: &str) {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.command_id == command_id) {
            entry.state = State::Sent;
        }
    }

    /// The socket closed before the replies came: every sent command is due again, with the same id and payload.
    pub fn reply_lost(&mut self) {
        for entry in &mut self.entries {
            entry.state = State::Queued;
        }
    }

    /// The terminal receipt of `command_id` (rule 5). The receipt is kept before the entry goes.
    pub fn receipt(&mut self, command_id: &str, receipt: Receipt) {
        let Some(at) = self.entries.iter().position(|e| e.command_id == command_id) else {
            return;
        };
        match receipt {
            Receipt::Accepted(value) => {
                self.receipts.insert(command_id.to_string(), value);
            }
            Receipt::Rejected { code, message } => {
                let entry = &self.entries[at];
                self.receipts.insert(
                    command_id.to_string(),
                    json!({"rejected": {"code": code, "message": message}}),
                );
                self.drafts.push(Draft {
                    thread_id: entry.thread_id.clone(),
                    command_id: command_id.to_string(),
                    text: text_of(&entry.command),
                    reason: format!("{code}: {message}"),
                });
            }
        }
        self.entries.remove(at);
    }

    /// The thread was removed (rule 4): its queued commands become drafts, and new ones are refused.
    pub fn thread_removed(&mut self, thread_id: &str) {
        self.removed.insert(thread_id.to_string());
        let (gone, kept): (Vec<Entry>, Vec<Entry>) = std::mem::take(&mut self.entries)
            .into_iter()
            .partition(|e| e.thread_id == thread_id);
        self.entries = kept;
        for entry in gone {
            self.drafts.push(Draft {
                thread_id: entry.thread_id,
                text: text_of(&entry.command),
                command_id: entry.command_id,
                reason: "the thread was deleted".into(),
            });
        }
    }

    /// Stop all sends (auth expired, another account signed in).
    pub fn lock(&mut self) {
        self.locked = true;
        self.reply_lost();
    }

    /// The same account signed in again.
    pub fn unlock(&mut self) {
        self.locked = false;
    }

    #[must_use]
    pub const fn is_locked(&self) -> bool {
        self.locked
    }

    #[must_use]
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    #[must_use]
    pub fn drafts(&self) -> &[Draft] {
        &self.drafts
    }

    #[must_use]
    pub fn receipt_of(&self, command_id: &str) -> Option<&Value> {
        self.receipts.get(command_id)
    }

    /// The saved form (rule 1: save before showing pending).
    #[must_use]
    pub fn to_json(&self) -> Value {
        json!({
            "locked": self.locked,
            "entries": self.entries.iter().map(|e| json!({
                "commandId": e.command_id,
                "threadId": e.thread_id,
                "command": e.command,
                "sent": e.state == State::Sent,
            })).collect::<Vec<_>>(),
            "drafts": self.drafts.iter().map(|d| json!({
                "threadId": d.thread_id, "commandId": d.command_id, "text": d.text, "reason": d.reason,
            })).collect::<Vec<_>>(),
            "removed": self.removed.iter().collect::<Vec<_>>(),
        })
    }
}

fn text_of(command: &Value) -> String {
    command
        .get("text")
        .or_else(|| command.get("message").and_then(|m| m.get("text")))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}
