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

//! The switch of a WebSocket endpoint of the `webroot` webapp: `<endpoint path="..." enabled="..."/>`, whose
//! `enabled` is `true`, `false`, or `dev` (on only on a dev instance), the XSD type `endpoint-enabled`. `/notws`,
//! `/termws` and `/agentws` read it here, and so do the Agent Code services, for which `/agentws` is the one switch
//! (plans/agent-code/14-Security.md section 1).

use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::context::ExecutionContextFactory;

/// The meaning of an `enabled` value, with `dev` saying whether this is a dev instance; `None` for a value that is
/// none of `true`, `false` and `dev`.
#[must_use]
pub fn switch_on(value: &str, dev: bool) -> Option<bool> {
    match value.trim() {
        "true" => Some(true),
        "false" => Some(false),
        "dev" => Some(dev),
        _ => None,
    }
}

/// Whether the endpoint at `path` is on: its `enabled`, or `default` when the conf gives none. A value that is not
/// `true`, `false` or `dev` is logged as an error (once for each path and value, as far as [`first_sight`] tells) and
/// counts as off, so a typo never opens an endpoint. A route reads this on each request (plans/archive/Runtime-Config.md §3.8),
/// so a value that is no switch costs no lock and no allocation past the first.
#[must_use]
pub fn endpoint_on(factory: &ExecutionContextFactory, path: &str, default: &str) -> bool {
    let value = factory.webapp_child_setting("webroot", &format!("endpoint {path}"), "enabled");
    let value = if value.is_empty() { default } else { value.as_str() };
    if let Some(on) = switch_on(value, crate::devtools::is_dev_instance()) {
        return on;
    }
    if first_sight(path, value) {
        tracing::error!(
            "the webroot endpoint {path} has enabled=\"{value}\", which is not true, false or dev; it is off"
        );
    }
    false
}

/// How many path and value pairs that are no switch [`first_sight`] remembers.
const SEEN_SLOTS: usize = 32;

/// Whether this is the first time `path` has `value` that is no switch: the pair's hash kept in a fixed set of slots,
/// with no lock and no allocation. Past [`SEEN_SLOTS`] pairs one is logged again now and then, and a hash shared by two
/// pairs logs only the first: an error log, not a record.
fn first_sight(path: &str, value: &str) -> bool {
    static SEEN: [AtomicU64; SEEN_SLOTS] = [const { AtomicU64::new(0) }; SEEN_SLOTS];
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (path, value).hash(&mut hasher);
    // 0 marks an empty slot
    let key = hasher.finish().max(1);
    if SEEN.iter().any(|slot| slot.load(Ordering::Relaxed) == key) {
        return false;
    }
    let free = SEEN.iter().find(|slot| {
        slot.compare_exchange(0, key, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
    });
    if free.is_none() {
        // every slot taken: the pair's own slot by its hash is written over
        let slot = usize::try_from(key % SEEN_SLOTS as u64).unwrap_or(0);
        SEEN[slot].store(key, Ordering::Relaxed);
    }
    true
}

#[cfg(test)]
#[path = "endpoint_tests.rs"]
mod tests;
