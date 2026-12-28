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

//! The voices of a place in a build without calls (the `rtc` feature): there are none. A page that wants one is told so; the
//! rest is what `voice.rs` has for the rooms, and does nothing.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use moqui_core::context::ExecutionContextFactory;
use serde_json::{json, Value as Json};

use super::page::Inbox;
use super::{Held, Limits, Member, Person, Place, Rooms, Slot, Spot};

#[derive(Default)]
pub(crate) struct OfSlot {
    told: AtomicU64,
}

impl OfSlot {
    #[allow(clippy::unused_self)] // as in voice.rs
    pub(crate) fn has_line(&self) -> bool {
        false
    }
}

/// There are no words on voices.
pub(super) enum Word {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Talk {}

pub(super) struct Part {
    pub(super) offered: bool,
}

impl Part {
    pub(super) fn new(_now: Instant) -> Self {
        Self { offered: false }
    }
}

#[derive(Default)]
pub(super) struct Voices;

impl Voices {
    #[allow(clippy::unused_self)] // as in voice.rs
    pub(super) fn is_quiet(&self) -> bool {
        true
    }

    #[allow(clippy::unused_self)] // as in voice.rs
    pub(super) fn look(&mut self, _limits: &Limits, _now: Instant) {}

    #[allow(clippy::unused_self)] // as in voice.rs
    pub(super) fn may_offer(&self, _slot: &Slot, _now: Instant) -> bool {
        false
    }

    #[allow(clippy::unused_self)] // as in voice.rs
    pub(super) fn closed(&mut self, _socket: u64, _due: &mut Due) {}
}

#[derive(Default)]
pub(super) struct Due {
    pub(super) wakes: bool,
}

#[allow(clippy::unused_self)] // as in voice.rs
impl Member {
    pub(super) fn settle(&mut self, _now: Instant) {}

    pub(super) fn hears_of(&self, _person: &Person) -> (bool, bool) {
        (false, false)
    }

    pub(super) fn pair<'a>(&mut self, _near: impl Iterator<Item = (&'a Person, Spot)>, _now: Instant) -> Vec<Arc<str>> {
        Vec::new()
    }
}

#[allow(clippy::unused_self)] // as in voice.rs
impl Place {
    pub(super) fn has_voices(&self) -> bool {
        false
    }
}

#[allow(clippy::unused_self)] // as in voice.rs
impl Held {
    pub(super) fn take_voice(&mut self, _limits: &Limits, word: Word, _now: Instant, _due: &mut Due) {
        match word {}
    }

    pub(super) fn judge_voices(&mut self, _limits: &Limits, _now: Instant, _due: &mut Due) {}

    pub(super) fn tell_voices(&mut self, _now: Instant, _due: &mut Due) {}
}

pub(super) fn takes_long(_slot: &Slot, _text: &str, _now: Instant) -> bool {
    false
}

pub(super) fn receive(
    _factory: &ExecutionContextFactory,
    _inbox: &Inbox,
    slot: &Arc<Slot>,
    message: &Json,
    _long: bool,
    _now: Instant,
) -> bool {
    let what = message.get("do").and_then(Json::as_str).unwrap_or_default();
    if matches!(what, "want" | "off" | "mic") {
        let no = message.get("no").and_then(Json::as_u64).unwrap_or_default();
        let n = slot.voice.told.fetch_add(1, Ordering::Relaxed) + 1;
        let frame = json!({
            "room": "voice", "no": no, "state": "off", "why": "none", "in": 0, "listen": false, "mic": false, "micWhy": "",
        });
        slot.latest.voice(n, &frame);
    }
    false
}

pub(super) fn is_open(_factory: &ExecutionContextFactory) -> bool {
    false
}

pub(super) fn go(_factory: &Arc<ExecutionContextFactory>, _rooms: &Arc<Rooms>, _due: Due) {}
