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

//! The log of the filters that fail closed: one that cannot be computed gives a find no records and refuses a write. A
//! spec asks for those of its own calls ([`begin_closed_filters`]).

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use super::super::authz::generation;

/// A find or a write that a filter closed, and why.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ClosedFilter {
    pub entity_name: String,
    pub message: String,
}

thread_local! {
    /// What was closed on this thread since each [`begin_closed_filters`] that has not ended, the outermost first.
    static KEPT: RefCell<Vec<BTreeSet<ClosedFilter>>> = const { RefCell::new(Vec::new()) };
}

/// Keep the filters that fail closed on this thread, until [`end_closed_filters`]; one of these may be inside another.
pub fn begin_closed_filters() {
    KEPT.with_borrow_mut(|kept| kept.push(BTreeSet::new()));
}

/// The filters that failed closed since the last [`begin_closed_filters`], each entity and reason once.
pub fn end_closed_filters() -> Vec<ClosedFilter> {
    KEPT.with_borrow_mut(Vec::pop).unwrap_or_default().into_iter().collect()
}

/// The most reasons counted at a time; past it the counts start again.
const MAX_CLOSED: usize = 1_000;

/// Log that a filter which cannot be computed closed a find or a write: an error the first time for an entity and reason
/// since the authorization records changed, again at each tenfold with the count, and at debug level between, so a rule
/// that is wrong on a busy entity does not fill the log.
pub(super) fn note_closed(entity_name: &str, message: &str) {
    static CLOSED: Mutex<(u64, BTreeMap<String, u64>)> = Mutex::new((0, BTreeMap::new()));
    KEPT.with_borrow_mut(|kept| {
        for kept in kept {
            kept.insert(ClosedFilter {
                entity_name: entity_name.to_string(),
                message: message.to_string(),
            });
        }
    });
    let times = {
        let mut closed = moqui_lib::sync::lock(&CLOSED);
        let now = generation();
        if closed.0 != now || closed.1.len() >= MAX_CLOSED {
            *closed = (now, BTreeMap::new());
        }
        let times = closed.1.entry(format!("{entity_name}\u{1}{message}")).or_default();
        *times += 1;
        *times
    };
    // the entity and the reason in the message, which the console log shows without the fields
    if times == 1 {
        tracing::error!(entity = %entity_name, "{message}");
    } else if times.checked_ilog10().is_some_and(|power| 10_u64.pow(power) == times) {
        tracing::error!(entity = %entity_name, times, "{message} ({times} times)");
    } else {
        tracing::debug!(entity = %entity_name, times, "{message}");
    }
}
