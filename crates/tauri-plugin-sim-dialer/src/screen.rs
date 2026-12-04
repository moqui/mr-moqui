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

//! What the screening does with an incoming carrier call (plans/archive/Comms-Messaging2.md §3, Screening and the Blocked
//! list), pure. `SimScreeningService` asks Rust first with the number ([`look`], from the Blocked list's copy behind
//! `SimHost::screening`, never a request: it answers within five seconds); only when unknown callers are silenced does
//! it look the number up in the phone's contacts and its log of 90 days, then [`verdict`] decides.
//!
//! An emergency callback (Telecom's emergency callback mode or the network's word), and any call in the window after
//! an emergency call ([`EMERGENCY_WINDOW_MS`], the emergency centre calling back), always rings: neither a Blocked
//! prefix nor Silence unknown callers holds it. `SimScreeningService` answers so itself before asking Rust.
//!
//! A number on a Blocked list is refused (disallowed, rejected, no notification; Android keeps it in the log as
//! blocked). An unknown caller rings silently while an account silences them; a withheld number is unknown. Without the
//! copy (the library not loaded) every call rings: the screening never refuses a call it is not sure of.

use crate::Screening;

/// What Rust says of a number before the phone looks it up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// Ring as usual.
    Allow,
    /// On a Blocked list: refused.
    Block,
    /// Unknown callers are silenced: the phone checks whether the number is known.
    AskKnown,
    /// Unknown callers are silenced and the number is withheld: silenced.
    Silence,
}

impl Look {
    /// The code `SimDialerNative.screen` answers (`SimScreeningService`'s `LOOK_*`).
    #[must_use]
    pub fn code(self) -> i32 {
        match self {
            Look::Allow => 0,
            Look::Block => 1,
            Look::AskKnown => 2,
            Look::Silence => 3,
        }
    }
}

/// How long after an emergency call every incoming call rings (the emergency centre's callback), in milliseconds.
pub const EMERGENCY_WINDOW_MS: i64 = 30 * 60 * 1000;

/// Whether `now` is in the window after an emergency call made at `last_ms` (0: none).
#[must_use]
pub fn in_emergency_window(last_ms: i64, now: i64) -> bool {
    last_ms > 0 && now >= last_ms && now - last_ms < EMERGENCY_WINDOW_MS
}

/// The first look at an incoming call from `number` (empty when withheld) with the copy's `screening` of it; `emergency`
/// (an emergency callback, or in the window after an emergency call) always rings.
#[must_use]
pub fn look(screening: Option<Screening>, number: &str, emergency: bool) -> Look {
    if emergency {
        return Look::Allow;
    }
    let Some(screening) = screening else {
        return Look::Allow;
    };
    let withheld = number.trim().is_empty();
    if screening.blocked && !withheld {
        Look::Block
    } else if !screening.silence_unknown {
        Look::Allow
    } else if withheld {
        Look::Silence
    } else {
        Look::AskKnown
    }
}

/// What the screening answers for a call: refused, silenced, or let ring.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    Block,
    Silence,
}

/// The verdict of the first look and, after [`Look::AskKnown`], whether the phone knows the number (in a contact, or in
/// its log of the last 90 days).
#[must_use]
pub fn verdict(look: Look, known: bool) -> Verdict {
    match look {
        Look::Allow => Verdict::Allow,
        Look::Block => Verdict::Block,
        Look::Silence => Verdict::Silence,
        Look::AskKnown if known => Verdict::Allow,
        Look::AskKnown => Verdict::Silence,
    }
}
