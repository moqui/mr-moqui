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

//! Decider tickets: how the terminal pane decides over `moqui tui --server` (plans/archive/LLM-A2A-Assist2.md AS18).
//!
//! That client signs every request with its `login_key`, a header login a program could use, so a request of it is
//! never a person's decision by itself ([`super::Decider::from_request`]). The user confirms who they are once (the
//! drawer call `deciderTicket`: the password, and the code of their second factor, as `reauthenticate` checks them,
//! a wrong one counting as a failed login); the answer is a ticket bound to that user and to the hash of that key, which
//! the decision calls carry as `deciderTicket` for [`LIFE`]. A ticket alone is nothing without the key, and the key
//! alone is nothing without a ticket. Tickets are held in this node's memory, never stored; a client sent to another
//! node asks again.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long a ticket holds.
pub const LIFE: Duration = Duration::from_secs(600);

/// How long after it was given a ticket stands for a recent sign-in, as `require#RecentAuth` has it.
const RECENT: Duration = Duration::from_secs(300);

/// The tickets given: ticket → (user, login key hash, when).
type Tickets = HashMap<String, (String, String, Instant)>;

static TICKETS: Mutex<Option<Tickets>> = Mutex::new(None);

fn with<T>(body: impl FnOnce(&mut Tickets) -> T) -> T {
    let mut guard = TICKETS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let tickets = guard.get_or_insert_with(HashMap::new);
    tickets.retain(|_, (_, _, given)| given.elapsed() < LIFE);
    body(tickets)
}

/// A new ticket for `user_id` signed in by the key whose hash is `key_hash`.
///
/// # Errors
///
/// The random source failed.
pub fn issue(user_id: &str, key_hash: &str) -> Result<String, String> {
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes).map_err(|error| format!("random source failed: {error}"))?;
    let ticket = moqui_lib::codec::hex_encode(&bytes);
    with(|tickets| {
        tickets.insert(
            ticket.clone(),
            (user_id.to_string(), key_hash.to_string(), Instant::now()),
        );
    });
    Ok(ticket)
}

/// Whether `ticket` was given to `user_id` signed in by the key whose hash is `key_hash`, within [`LIFE`].
#[must_use]
pub fn holds(ticket: &str, user_id: &str, key_hash: &str) -> bool {
    !ticket.is_empty()
        && !user_id.is_empty()
        && !key_hash.is_empty()
        && with(|tickets| {
            tickets
                .get(ticket)
                .is_some_and(|(owner, key, _)| owner == user_id && key == key_hash)
        })
}

/// Whether `ticket`, which [`holds`], was given a moment ago: its user confirmed who they are then.
pub(super) fn is_recent(ticket: &str) -> bool {
    with(|tickets| {
        tickets
            .get(ticket)
            .is_some_and(|(_, _, given)| given.elapsed() < RECENT)
    })
}

/// Make every ticket of `user_id` older than [`LIFE`] (the tests of expiry).
#[cfg(test)]
pub(crate) fn age(user_id: &str) {
    age_by(user_id, LIFE + Duration::from_secs(1));
}

#[cfg(test)]
fn age_by(user_id: &str, by: Duration) {
    with(|tickets| {
        for (owner, _, given) in tickets.values_mut() {
            if owner == user_id {
                *given = Instant::now().checked_sub(by).unwrap_or(*given);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ticket_holds_for_its_user_and_key_only_and_not_past_its_life() {
        let ticket = issue("ticket.user", "KEYHASH1").unwrap();
        assert!(holds(&ticket, "ticket.user", "KEYHASH1"));
        assert!(!holds(&ticket, "ticket.other", "KEYHASH1"), "another user");
        assert!(!holds(&ticket, "ticket.user", "KEYHASH2"), "another key");
        assert!(!holds("", "ticket.user", "KEYHASH1"));
        assert!(!holds("not-a-ticket", "ticket.user", "KEYHASH1"));
        assert!(is_recent(&ticket) && !is_recent("not-a-ticket"));
        age_by("ticket.user", RECENT + Duration::from_secs(1));
        assert!(holds(&ticket, "ticket.user", "KEYHASH1") && !is_recent(&ticket));
        age("ticket.user");
        assert!(!holds(&ticket, "ticket.user", "KEYHASH1"), "expired");
    }
}
