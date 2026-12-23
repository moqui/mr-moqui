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

//! What is kept for each received metric series, bounded in number and in bytes, and shared fairly by the senders. One
//! sender may use all of it while there is room. Once it is full, an entry not updated for [`IDLE`] makes room first;
//! then a sender that holds less than the one that holds most gets room from that one, whose entries updated longest ago
//! go. So a sender with very many series, or very large ones, does not keep another's new series out.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// An entry not updated for this long makes room for a new one.
const IDLE: Duration = Duration::from_secs(3600);

/// The most of the bytes one entry may take, as a part of all: a thousandth.
const ENTRY_PART: usize = 1000;

#[derive(Debug)]
struct Entry<T> {
    value: T,
    sender: Arc<str>,
    bytes: usize,
    updated: Instant,
}

/// What one sender holds.
#[derive(Clone, Copy, Debug, Default)]
struct Held {
    count: usize,
    bytes: usize,
}

#[derive(Debug)]
pub(super) struct Shares<T> {
    entries: HashMap<String, Entry<T>>,
    held: HashMap<Arc<str>, Held>,
    bytes: usize,
    max_count: usize,
    max_bytes: usize,
}

impl<T> Shares<T> {
    pub(super) fn new(max_count: usize, max_bytes: usize) -> Self {
        Self {
            entries: HashMap::new(),
            held: HashMap::new(),
            bytes: 0,
            max_count,
            max_bytes,
        }
    }

    pub(super) fn get(&self, key: &str) -> Option<&T> {
        self.entries.get(key).map(|entry| &entry.value)
    }

    #[cfg_attr(not(feature = "telemetry"), allow(dead_code))]
    pub(super) fn values(&self) -> impl Iterator<Item = &T> {
        self.entries.values().map(|entry| &entry.value)
    }

    #[cfg_attr(not(feature = "telemetry"), allow(dead_code))]
    pub(super) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Whether an entry of about `bytes` can be kept under `key` for `sender`; room is made for a new one.
    pub(super) fn admit(&mut self, key: &str, sender: &str, bytes: usize) -> bool {
        bytes <= self.max_bytes / ENTRY_PART && (self.entries.contains_key(key) || self.make_room(sender, bytes))
    }

    /// Keep `value`, of about `bytes`, under `key` for `sender`, in place of the one there. False when it is not kept, as
    /// it is too large or there is no room for the sender; one that was there is then gone too.
    pub(super) fn insert(&mut self, key: &str, sender: &str, bytes: usize, value: T) -> bool {
        self.remove(key);
        if bytes > self.max_bytes / ENTRY_PART || !self.make_room(sender, bytes) {
            return false;
        }
        let sender: Arc<str> = match self.held.get_key_value(sender) {
            Some((sender, _)) => Arc::clone(sender),
            None => Arc::from(sender),
        };
        let held = self.held.entry(Arc::clone(&sender)).or_default();
        held.count += 1;
        held.bytes += bytes;
        self.bytes += bytes;
        self.entries.insert(
            key.to_string(),
            Entry {
                value,
                sender,
                bytes,
                updated: Instant::now(),
            },
        );
        true
    }

    pub(super) fn remove(&mut self, key: &str) -> Option<T> {
        let entry = self.entries.remove(key)?;
        self.bytes -= entry.bytes;
        if let Some(held) = self.held.get_mut(&entry.sender) {
            held.count -= 1;
            held.bytes -= entry.bytes;
            if held.count == 0 {
                self.held.remove(&entry.sender);
            }
        }
        Some(entry.value)
    }

    /// Drop the entries not updated for [`IDLE`].
    pub(super) fn drop_idle(&mut self) {
        self.drop_where(|entry| entry.updated.elapsed() >= IDLE);
    }

    fn drop_where(&mut self, drop: impl Fn(&Entry<T>) -> bool) {
        let keys: Vec<String> = self
            .entries
            .iter()
            .filter(|(_, entry)| drop(entry))
            .map(|(key, _)| key.clone())
            .collect();
        for key in keys {
            self.remove(&key);
        }
    }

    fn has_room(&self, bytes: usize) -> bool {
        self.entries.len() < self.max_count && self.bytes + bytes <= self.max_bytes
    }

    /// How much of the whole a sender holds, by number or by bytes, whichever is more.
    fn part(&self, held: Held) -> f64 {
        let part = |value: usize, max: usize| value as f64 / max.max(1) as f64;
        part(held.count, self.max_count).max(part(held.bytes, self.max_bytes))
    }

    /// Room for one more entry of `sender`: false when it holds as much as any other one does.
    fn make_room(&mut self, sender: &str, bytes: usize) -> bool {
        if self.has_room(bytes) {
            return true;
        }
        let own = self.held.get(sender).copied().unwrap_or_default();
        let wanted = self.part(Held {
            count: own.count + 1,
            bytes: own.bytes + bytes,
        });
        let most = self
            .held
            .iter()
            .filter(|(name, _)| &***name != sender)
            .map(|(name, held)| (self.part(*held), Arc::clone(name)))
            .max_by(|a, b| a.0.total_cmp(&b.0));
        let Some((_, most)) = most.filter(|(part, _)| *part > wanted) else {
            // its own that ended make room
            let before = self.entries.len();
            self.drop_where(|entry| &*entry.sender == sender && entry.updated.elapsed() >= IDLE);
            return self.entries.len() < before && self.has_room(bytes);
        };
        // from the sender that holds most, the entries updated longest ago: a few at once, so that a request with many
        // new series does not look through them all for each, but no more than leaves it what this one then has
        let mut oldest: Vec<(Instant, String)> = self
            .entries
            .iter()
            .filter(|(_, entry)| entry.sender == most)
            .map(|(key, entry)| (entry.updated, key.clone()))
            .collect();
        oldest.sort_unstable();
        let batch = (self.max_count / 100).max(1);
        for (position, (_, key)) in oldest.into_iter().enumerate() {
            let left = self.held.get(&most).copied().unwrap_or_default();
            if self.has_room(bytes) && (position >= batch || self.part(left) <= wanted) {
                break;
            }
            if self.part(left) <= wanted {
                return false;
            }
            self.remove(&key);
        }
        self.has_room(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(shares: &Shares<u32>, sender: &str) -> usize {
        shares.held.get(sender).map_or(0, |held| held.count)
    }

    #[test]
    fn one_sender_may_use_all_the_room() {
        let mut shares = Shares::new(4, 100_000);
        for n in 0..4 {
            assert!(shares.insert(&format!("a{n}"), "a", 10, n));
        }
        assert!(!shares.insert("a4", "a", 10, 4), "it is full");
        assert!(shares.insert("a0", "a", 10, 9), "one it has is updated");
        assert_eq!(shares.get("a0"), Some(&9));
        assert_eq!(count(&shares, "a"), 4);
        assert_eq!(shares.bytes, 40);
    }

    #[test]
    fn a_full_store_makes_room_for_the_sender_with_less() {
        let mut shares = Shares::new(4, 100_000);
        for n in 0..4 {
            shares.insert(&format!("a{n}"), "a", 10, n);
        }
        assert!(shares.insert("b0", "b", 10, 0));
        assert!(shares.insert("b1", "b", 10, 1));
        assert_eq!((count(&shares, "a"), count(&shares, "b")), (2, 2));
        assert_eq!(shares.get("a0"), None, "the one updated longest ago went");
        assert_eq!(shares.get("a3"), Some(&3));
        assert!(!shares.insert("b2", "b", 10, 2), "both have half");
        assert_eq!((count(&shares, "a"), count(&shares, "b")), (2, 2));
    }

    #[test]
    fn the_bytes_are_shared_as_the_number_is() {
        let mut shares = Shares::new(5000, 5000);
        for n in 0..1000 {
            assert!(shares.insert(&format!("a{n}"), "a", 5, n));
        }
        assert!(!shares.insert("a1000", "a", 5, 0));
        assert!(!shares.insert("large", "b", 6, 0), "larger than one entry may be");
        assert!(shares.insert("b0", "b", 5, 0));
        assert!(shares.bytes <= 5000);
        shares.drop_idle();
        assert_eq!(shares.get("b0"), Some(&0), "what is in use stays");
    }
}
