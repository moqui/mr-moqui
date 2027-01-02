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

//! How many requests of one user wait for the media helpers at once. A request that waits lends its worker's place
//! ([`moqui_core::service::outside`]), and as many may do so as there are request workers, so one user's waits, for a
//! helper ([`super::pool`]) and for a variant another request makes ([`super::variant`]) together, take three quarters of
//! those places at most, and the rest are left for others.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use super::types::JobError;

/// The waits of one user at most: three quarters of the request workers, and one where there are too few.
fn most_of_user() -> usize {
    (moqui_core::comms::request_workers() * 3 / 4).max(1)
}

/// The requests that wait, counted by user (an empty id where no one is signed in).
#[derive(Debug, Default)]
pub(crate) struct UserWaits(Mutex<HashMap<String, usize>>);

/// A request that waits; dropped, it is counted no more.
pub(crate) struct Wait {
    waits: Arc<UserWaits>,
    who: String,
}

impl UserWaits {
    /// Counts a wait of `who`, or answers busy when as many of theirs wait as may.
    pub(crate) fn take(self: &Arc<Self>, who: &str) -> Result<Wait, JobError> {
        let most = most_of_user();
        let mut counts = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let count = counts.get(who).copied().unwrap_or_default();
        if count >= most {
            return Err(JobError::Busy);
        }
        counts.insert(who.to_string(), count + 1);
        Ok(Wait {
            waits: Arc::clone(self),
            who: who.to_string(),
        })
    }

    #[cfg(test)]
    pub(crate) fn of(&self, who: &str) -> usize {
        let counts = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        counts.get(who).copied().unwrap_or_default()
    }
}

impl Drop for Wait {
    fn drop(&mut self) {
        let mut counts = self.waits.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = counts.get_mut(&self.who) {
            *count -= 1;
            if *count == 0 {
                counts.remove(&self.who);
            }
        }
    }
}
