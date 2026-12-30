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

//! What a page says ([`receive`]), on its socket's own task, which its notifications and calls share: it never waits for a
//! turn. Where the user is stays with the page's socket, the newest alone, until a turn looks ([`Claims`]); the rest waits in
//! the [`Inbox`] for whoever has the lock next. What waits is bounded by the rates here.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use moqui_core::context::ExecutionContextFactory;
use moqui_lib::sync::lock;
use serde_json::Value as Json;

use super::asking::{Ask, Right};
use super::{centimetres, valid_place, Limits, Slot, Spot, FAR};

/// Short messages of one page: one a second, and this many at once.
const SAYS_AT_ONCE: f64 = 5.0;

/// Tokens given back by the second.
pub(super) struct Rate {
    tokens: f64,
    at: Instant,
}

impl Rate {
    pub(super) fn take(rate: &mut Option<Self>, now: Instant, per_second: f64, at_once: f64) -> bool {
        let rate = rate.get_or_insert(Self {
            tokens: at_once,
            at: now,
        });
        let back = now.saturating_duration_since(rate.at).as_secs_f64() * per_second;
        rate.tokens = (rate.tokens + back).min(at_once);
        rate.at = now;
        if rate.tokens < 1.0 {
            return false;
        }
        rate.tokens -= 1.0;
        true
    }

    /// Whether all are back, so that it is as one that was never used.
    #[cfg(feature = "rtc")]
    pub(super) fn is_full(&self, now: Instant, per_second: f64, at_once: f64) -> bool {
        self.tokens + now.saturating_duration_since(self.at).as_secs_f64() * per_second >= at_once
    }
}

/// Where the page says its user is, and how fast it may say so.
#[derive(Default)]
pub(super) struct Claims {
    /// The page's join it is of, so that it is not taken for a place the page left since.
    join: u64,
    /// It joined and did not leave.
    joined: bool,
    spot: Option<Spot>,
    heard: Option<Instant>,
    moves: Option<Rate>,
    says: Option<Rate>,
}

impl Claims {
    /// Where its user is said to be in the place of its join `join`, and when the page was last heard of there.
    pub(super) fn of(&self, join: u64) -> (Option<Spot>, Option<Instant>) {
        if self.join == join {
            (self.spot, self.heard)
        } else {
            (None, None)
        }
    }
}

/// What is to be done with the lock, in the order it came.
pub(super) enum Word {
    Join {
        slot: Arc<Slot>,
        join: u64,
        place: Arc<str>,
        tab: Arc<str>,
        no: Json,
    },
    Say {
        socket: u64,
        message: Json,
    },
    /// The page left.
    Leave {
        socket: u64,
    },
    Closed {
        socket: u64,
    },
    #[cfg_attr(not(feature = "rtc"), allow(dead_code))]
    Voice(super::voice::Word),
    /// The user's own chat status is another, or whether they are in a call.
    Status {
        user: Arc<str>,
    },
    /// The web sessions of these visits ended.
    Ended {
        visits: Vec<u64>,
    },
    /// The service answered `ask`, asked at `asked`.
    Answer {
        ask: Arc<Ask>,
        asked: Instant,
        right: Right,
    },
}

#[derive(Default)]
pub(super) struct Inbox {
    words: Mutex<Vec<Word>>,
    /// Somebody is on the way to take them.
    coming: AtomicBool,
}

impl Inbox {
    /// Leave a word. True for who has to see to it that they are taken ([`Self::take`]).
    pub(super) fn put(&self, word: Word) -> bool {
        lock(&self.words).push(word);
        !self.coming.swap(true, Ordering::AcqRel)
    }

    /// Leave a word for the next turn, which nobody comes for.
    #[cfg(feature = "rtc")]
    pub(super) fn leave(&self, word: Word) {
        lock(&self.words).push(word);
    }

    /// Who comes for the words is there, so that a word left from here on has somebody else come: also when this one fails
    /// before it takes them.
    pub(super) fn came(&self) {
        self.coming.store(false, Ordering::Release);
    }

    /// The words, for who has the lock of the places, so that they are taken in their order.
    pub(super) fn take(&self) -> Vec<Word> {
        // first, so that a word left after this has somebody come for it
        self.came();
        std::mem::take(&mut *lock(&self.words))
    }
}

/// The id a page gives its tab: small hexadecimal digits, as others are told the first of them and it is to be no word.
pub(super) fn valid_tab(tab: &str) -> bool {
    (8..=32).contains(&tab.len()) && tab.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// `[x, z]` in metres; none for anything else.
pub(super) fn point(value: &Json) -> Option<(f64, f64)> {
    let list = value.as_array().filter(|list| list.len() == 2)?;
    let number = |at: usize| list.get(at)?.as_f64().filter(|number| number.abs() < FAR);
    Some((number(0)?, number(1)?))
}

/// Where a page says its user is, in whole centimetres and degrees from here on, so that what is decided of it is decided of
/// what the others are told.
#[allow(clippy::cast_possible_truncation)] // the turn is taken within one round first
fn spot(message: &Json) -> Option<Spot> {
    let (x, z) = point(message.get("at")?)?;
    let turn = message
        .get("turn")
        .map_or(Some(0.0), Json::as_f64)
        .filter(|turn| turn.is_finite())?;
    let gait = message.get("gait").map_or(Some(0), Json::as_u64)?;
    Some(Spot {
        x: centimetres(x),
        z: centimetres(z),
        turn: (turn.rem_euclid(360.0).round() as i32) % 360,
        gait: u8::try_from(gait).ok().filter(|gait| *gait <= 3)?,
    })
}

/// Take a page's message. True when somebody has to come for the [`Inbox`].
pub(super) fn receive(
    factory: &ExecutionContextFactory,
    inbox: &Inbox,
    limits: &Limits,
    slot: &Arc<Slot>,
    message: &Json,
    now: Instant,
) -> bool {
    let kind = message.get("room").and_then(Json::as_str).unwrap_or_default();
    if kind == "join" {
        let place = message.get("place").and_then(Json::as_str);
        let Some(place) = place.filter(|place| valid_place(place).is_some()) else {
            return false;
        };
        // of a join that is not taken nothing changes: the page stays where it is
        let caps = super::super::PresenceCaps::of(factory);
        let why = if !limits.on {
            Some("off")
        } else if !super::super::join_allowed(slot.id, &slot.user_id, &caps) {
            Some("full")
        } else {
            None
        };
        if let Some(why) = why {
            slot.latest.not_joined(place, why);
            return false;
        }
        let join = {
            let mut claims = lock(&slot.latest.claims);
            claims.join += 1;
            claims.joined = true;
            claims.spot = spot(message);
            claims.heard = None;
            claims.join
        };
        return inbox.put(Word::Join {
            slot: Arc::clone(slot),
            join,
            place: Arc::from(place),
            tab: Arc::from(
                message
                    .get("tab")
                    .and_then(Json::as_str)
                    .filter(|tab| valid_tab(tab))
                    .unwrap_or_default(),
            ),
            no: message.get("no").filter(|no| no.is_u64()).cloned().unwrap_or_default(),
        });
    }
    let mut claims = lock(&slot.latest.claims);
    if !claims.joined {
        return false;
    }
    match kind {
        "at" => {
            if let Some(spot) = spot(message) {
                if Rate::take(&mut claims.moves, now, limits.moves, limits.moves) {
                    claims.spot = Some(spot);
                    claims.heard = Some(now);
                }
            }
            false
        }
        "say" if Rate::take(&mut claims.says, now, 1.0, SAYS_AT_ONCE) => inbox.put(Word::Say {
            socket: slot.id,
            message: message.clone(),
        }),
        "leave" => {
            claims.joined = false;
            inbox.put(Word::Leave { socket: slot.id })
        }
        _ => false,
    }
}
