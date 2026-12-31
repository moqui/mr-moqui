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

//! A live conversation (plans/ML-Helper-Initial.md, Live conversation and video) with a model of mode `live`, or a chat
//! model that holds them too: it hears while it speaks or writes, and decides itself when to answer, stop or stay silent.
//! Some have a voice of their own ([`LiveEvent::Speech`]), and some see ([`LiveSession::see`]): [`LiveTraits`].
//!
//! [`LiveSession::hear`] takes the sound as it comes and gives back what the model did ([`LiveEvent`]). What happened
//! outside the sound goes with it as notes ([`LiveNote`]): typed text, what a tool gave, and which reply's speech was
//! played to its end, without which a voice after it would count as talking over it.
//!
//! Each conversation says how it keeps up ([`Pace`]); [`now`] lists those there are, for the Built-in page.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use moqui_lib::sync::lock;
pub use moqui_ml_meta::catalog::LiveTraits;
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use super::{Call, LocalError, STT_RATE};

/// How a conversation begins.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LiveOptions {
    /// The system message.
    pub instructions: String,
    /// The tools it may call, as a chat request's (`{type: "function", function: {..}}`).
    pub tools: Vec<Json>,
    /// A model with a voice of its own leaves it out: its words are said by another.
    pub silent: bool,
}

/// What happened since the last sound.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum LiveNote {
    Message {
        #[serde(rename = "tell")]
        from: LiveRole,
        text: String,
    },
    /// The speech of this reply was played to its end.
    Heard { heard: u64 },
    /// `false`: there is nothing to see any more, until the next picture.
    See { see: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LiveRole {
    /// Typed text.
    User,
    /// What a tool gave. Its first line is `progress`, `result done` or `result failed`.
    Tool,
}

/// What the model did, in order.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LiveEvent {
    /// A reply begins; its text follows as it is made.
    Reply {
        reply: u64,
    },
    Text {
        reply: u64,
        delta: String,
    },
    /// The reply's last word is written. It counts as being spoken until [`LiveNote::Heard`].
    Written {
        reply: u64,
    },
    /// The reply in the model's own voice, as far as it goes on: 24 kHz.
    Speech {
        reply: u64,
        samples: usize,
        #[serde(skip)]
        pcm: Vec<f32>,
    },
    /// Somebody talks over the reply: its speech is to stop now.
    Stop {
        reply: u64,
    },
    ToolCall {
        name: String,
        arguments: Json,
    },
    /// A call that could not be read. The model has been told.
    BadToolCall {
        reason: String,
    },
    /// The conversation is as long as it can be: nothing more is heard.
    Full,
    /// Something a newer script says.
    #[serde(other)]
    Other,
}

/// A conversation ([`super::LocalEngine::open_live`]); it ends when it is dropped.
pub trait LiveSession: Send {
    /// More 16 kHz sound, of any length, with what happened before it.
    ///
    /// # Errors
    ///
    /// The engine's error, or `call`'s bound; the conversation is not usable after one.
    fn hear(&mut self, pcm16k: &[f32], notes: &[LiveNote], call: &Call<'_>) -> Result<Vec<LiveEvent>, LocalError>;

    /// What it sees from now on, a picture's file. A model that sees none says so.
    ///
    /// # Errors
    ///
    /// The engine's error, or `call`'s bound. The conversation goes on without the picture.
    fn see(&mut self, picture: &[u8], call: &Call<'_>) -> Result<(), LocalError>;

    fn pace(&self) -> Pace;
}

/// Gives each [`LiveEvent::Speech`] its part of `pcm`, which is all of theirs one after the other.
///
/// # Errors
///
/// There is not that much.
pub fn give_sound(events: &mut [LiveEvent], mut pcm: &[f32]) -> Result<(), String> {
    for event in events {
        if let LiveEvent::Speech { samples, pcm: own, .. } = event {
            let (now, rest) = pcm
                .split_at_checked(*samples)
                .ok_or_else(|| format!("speech of {samples} samples, of which {} came", pcm.len()))?;
            *own = now.to_vec();
            pcm = rest;
        }
    }
    Ok(())
}

/// How a conversation keeps up with its sound.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pace {
    pub heard: Duration,
    pub worked: Duration,
    /// The longest one call took.
    pub slowest: Duration,
    /// How far the model is behind sound that comes as it is spoken.
    pub behind: Duration,
    pub furthest_behind: Duration,
    /// How full the conversation is, from 0 to 1.
    pub full: f64,
}

impl Pace {
    /// A call that heard `samples` took `worked`.
    pub fn count(&mut self, samples: usize, worked: Duration) {
        let sound = Duration::from_secs_f64(samples as f64 / f64::from(STT_RATE));
        self.heard += sound;
        self.worked += worked;
        self.slowest = self.slowest.max(worked);
        // while it works the next sound waits, and quiet work lets it catch up
        self.behind = (self.behind + worked).saturating_sub(sound);
        self.furthest_behind = self.furthest_behind.max(self.behind);
    }

    /// The work of a second of sound, in seconds: over 1 it does not keep up.
    pub fn load(&self) -> f64 {
        self.worked.as_secs_f64() / self.heard.as_secs_f64().max(1e-6)
    }

    pub fn text(&self) -> String {
        let minutes = self.heard.as_secs_f64() / 60.0;
        let mut text = format!(
            "{minutes:.1} minutes heard, {:.0}% of its time at work",
            self.load() * 100.0
        );
        if self.furthest_behind >= Duration::from_millis(100) {
            text.push_str(&format!(
                ", {:.1} s behind at most and {:.1} s now",
                self.furthest_behind.as_secs_f64(),
                self.behind.as_secs_f64()
            ));
        }
        text.push_str(&format!(", {:.0}% full", self.full * 100.0));
        text
    }
}

static NOW: Mutex<BTreeMap<u64, (String, Pace)>> = Mutex::new(BTreeMap::new());

/// The conversations there are, each as its model's name and its pace.
pub fn now() -> Vec<(String, Pace)> {
    lock(&NOW).values().cloned().collect()
}

/// A conversation's place among those of [`now`], until it is dropped.
#[derive(Debug)]
pub struct Listed(u64);

impl Listed {
    pub fn new(model: &str) -> Listed {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        lock(&NOW).insert(id, (model.to_string(), Pace::default()));
        Listed(id)
    }

    pub fn update(&self, pace: Pace) {
        if let Some((_, kept)) = lock(&NOW).get_mut(&self.0) {
            *kept = pace;
        }
    }
}

impl Drop for Listed {
    fn drop(&mut self) {
        lock(&NOW).remove(&self.0);
    }
}
