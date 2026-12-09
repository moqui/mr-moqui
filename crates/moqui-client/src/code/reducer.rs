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

//! The pure reducers of the `/agentws` streams (plan 14 §2.2). Keep this file and the `agent-code-sync` block of
//! `Workbench.qvue` the same: `CL-REDUCER` runs both on every vector.
//!
//! Shell stream rules:
//!
//! 1. A snapshot replaces the projection and sets the cursor in one step.
//! 2. A change from another generation drops the projection and asks for a new subscription with no cursor.
//! 3. The feed can commit out of order, and the server reads a window of [`WINDOW`] numbers again. The client keeps the
//!    same window: a number at or below the floor, or one it has seen, is a repeat and is ignored.
//! 4. Gaps are allowed: the server filters the feed per user.
//! 5. An upsert older than the last change applied to its thread is ignored. A removal is final; the id is never used
//!    again.
//! 6. Before the first snapshot, changes are ignored.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Map, Value};

/// The numbers below the top that the server reads again (`moqui_code::change::REREAD_WINDOW`).
pub const WINDOW: i64 = 256;

/// Where a projection is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Status {
    /// No snapshot yet.
    #[default]
    Empty,
    /// A snapshot and the changes after it.
    Live,
    /// The projection was dropped; it waits for a new snapshot.
    Resync,
    /// The thread was removed or the stream ended (thread view only).
    Ended,
}

impl Status {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Live => "live",
            Self::Resync => "resync",
            Self::Ended => "ended",
        }
    }
}

/// What the caller must do after an item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    None,
    /// Cancel the stream and subscribe again with no cursor.
    Resubscribe,
}

/// The cursor of an item: `{"generation": .., "sequence": ..}`.
fn cursor_of(item: &Value) -> (Option<&str>, i64) {
    let cursor = item.get("cursor");
    (
        cursor.and_then(|c| c.get("generation")).and_then(Value::as_str),
        cursor
            .and_then(|c| c.get("sequence"))
            .and_then(Value::as_i64)
            .unwrap_or(0),
    )
}

/// The thread list projection.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shell {
    pub status: Status,
    pub generation: Option<String>,
    /// The highest number applied.
    pub top: i64,
    /// Numbers at or below this are applied or in the snapshot.
    pub floor: i64,
    /// The numbers above the floor that are applied.
    pub seen: BTreeSet<i64>,
    /// Each thread's summary.
    pub threads: BTreeMap<String, Value>,
    /// The number of the last change applied to each thread; 0 = from the snapshot.
    pub thread_seq: BTreeMap<String, i64>,
    /// Removed thread ids. They never come back.
    pub removed: BTreeSet<String>,
}

impl Shell {
    /// The subscribe parameters that resume this projection: `{}` asks for a snapshot.
    #[must_use]
    pub fn resume(&self) -> Value {
        match (&self.status, &self.generation) {
            (Status::Live, Some(generation)) => json!({"generation": generation, "afterSequence": self.floor}),
            _ => json!({}),
        }
    }

    /// Apply one stream item (the `i` of a frame).
    pub fn apply(&mut self, item: &Value) -> Effect {
        match item.get("kind").and_then(Value::as_str) {
            Some("snapshot") => {
                let (generation, sequence) = cursor_of(item);
                self.status = Status::Live;
                self.generation = generation.map(str::to_string);
                self.top = sequence;
                self.floor = sequence;
                self.seen.clear();
                self.threads.clear();
                self.thread_seq.clear();
                let threads = item
                    .get("snapshot")
                    .and_then(|s| s.get("threads"))
                    .and_then(Value::as_array);
                for thread in threads.into_iter().flatten() {
                    if let Some(id) = thread.get("id").and_then(Value::as_str) {
                        if !self.removed.contains(id) {
                            self.threads.insert(id.to_string(), thread.clone());
                            self.thread_seq.insert(id.to_string(), 0);
                        }
                    }
                }
                Effect::None
            }
            Some("change") => self.change(item),
            _ => Effect::None,
        }
    }

    fn change(&mut self, item: &Value) -> Effect {
        if self.status != Status::Live {
            return Effect::None;
        }
        let (generation, seq) = cursor_of(item);
        if generation != self.generation.as_deref() {
            self.drop_projection();
            return Effect::Resubscribe;
        }
        if seq <= self.floor || !self.seen.insert(seq) {
            return Effect::None;
        }
        self.top = self.top.max(seq);
        self.floor = self.floor.max(self.top - WINDOW);
        self.seen = self.seen.split_off(&(self.floor + 1));
        let change = item.get("change").cloned().unwrap_or(Value::Null);
        let Some(thread_id) = change.get("threadId").and_then(Value::as_str) else {
            return Effect::None;
        };
        match change.get("type").and_then(Value::as_str) {
            Some("thread.upserted") => {
                let newer = self.thread_seq.get(thread_id).is_none_or(|last| seq > *last);
                if newer && !self.removed.contains(thread_id) {
                    let payload = change.get("payload").cloned().unwrap_or(Value::Null);
                    self.threads.insert(thread_id.to_string(), payload);
                    self.thread_seq.insert(thread_id.to_string(), seq);
                }
            }
            Some("thread.removed") => {
                self.threads.remove(thread_id);
                self.thread_seq.remove(thread_id);
                self.removed.insert(thread_id.to_string());
            }
            _ => {}
        }
        Effect::None
    }

    /// Drop the projection and the cursor (a generation change, a revoke). Removed ids stay removed.
    pub fn drop_projection(&mut self) {
        let removed = std::mem::take(&mut self.removed);
        *self = Self {
            status: Status::Resync,
            removed,
            ..Self::default()
        };
    }

    /// The canonical JSON of the state, which the vectors compare.
    #[must_use]
    pub fn to_json(&self) -> Value {
        json!({
            "status": self.status.name(),
            "generation": self.generation,
            "top": self.top,
            "floor": self.floor,
            "seen": self.seen.iter().collect::<Vec<_>>(),
            "threads": Value::Object(self.threads.iter().map(|(k, v)| (k.clone(), v.clone())).collect::<Map<_, _>>()),
            "threadSeq": Value::Object(self.thread_seq.iter().map(|(k, v)| (k.clone(), json!(v))).collect::<Map<_, _>>()),
            "removed": self.removed.iter().collect::<Vec<_>>(),
        })
    }
}

/// One thread's view projection. The thread stream sends only snapshots.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ThreadView {
    pub thread_id: String,
    pub status: Status,
    pub generation: Option<String>,
    pub sequence: i64,
    pub snapshot: Option<Value>,
}

impl ThreadView {
    #[must_use]
    pub fn new(thread_id: impl Into<String>) -> Self {
        Self {
            thread_id: thread_id.into(),
            ..Self::default()
        }
    }

    /// The subscribe parameters.
    #[must_use]
    pub fn resume(&self) -> Value {
        match (&self.status, &self.generation) {
            (Status::Live, Some(generation)) => {
                json!({"threadId": self.thread_id, "generation": generation, "afterSequence": self.sequence})
            }
            _ => json!({"threadId": self.thread_id}),
        }
    }

    /// Apply one stream item, or `{"end": true}` for the stream end.
    pub fn apply(&mut self, item: &Value) -> Effect {
        if item.get("end").and_then(Value::as_bool) == Some(true) {
            self.end();
            return Effect::None;
        }
        if item.get("kind").and_then(Value::as_str) != Some("snapshot") {
            return Effect::None;
        }
        let snapshot = item.get("snapshot").cloned().unwrap_or(Value::Null);
        let id = snapshot.get("thread").and_then(|t| t.get("id")).and_then(Value::as_str);
        if id != Some(self.thread_id.as_str()) || self.status == Status::Ended {
            return Effect::None;
        }
        let (generation, sequence) = cursor_of(item);
        let same = generation.is_some() && generation == self.generation.as_deref();
        if same && self.status == Status::Live && sequence < self.sequence {
            return Effect::None;
        }
        self.status = Status::Live;
        self.generation = generation.map(str::to_string);
        self.sequence = sequence;
        self.snapshot = Some(snapshot);
        Effect::None
    }

    /// The thread was removed or the follow ended: drop its content.
    pub fn end(&mut self) {
        self.status = Status::Ended;
        self.snapshot = None;
    }

    #[must_use]
    pub fn to_json(&self) -> Value {
        json!({
            "threadId": self.thread_id,
            "status": self.status.name(),
            "generation": self.generation,
            "sequence": self.sequence,
            "snapshot": self.snapshot,
        })
    }
}
