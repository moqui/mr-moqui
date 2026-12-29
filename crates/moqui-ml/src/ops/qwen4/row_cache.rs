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

//! A RAM cache of the engram's rows (plans/archive/Qwen4-Local.md §5): the table stays on disk, and the rows read most lately
//! are kept as their quantized bytes, about 14 times as many per gigabyte as the page cache keeps (which holds a 4 KB
//! page for each row of 72 bytes it serves).
//!
//! Set-associative: a row id picks a set by a multiplicative hash, and a set's [`WAYS`] slots are replaced in turn. The
//! hits and misses are counted, to judge whether the cache pays for its memory.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

/// Slots per set.
pub const WAYS: usize = 4;

/// An empty slot's key.
const EMPTY: u64 = u64::MAX;

/// The cache's hits and misses since it was made.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CacheStats {
    pub hits: u64,
    pub misses: u64,
}

impl CacheStats {
    /// The share of lookups that hit, 0 before any.
    pub fn hit_rate(&self) -> f64 {
        let all = self.hits + self.misses;
        if all == 0 {
            0.0
        } else {
            self.hits as f64 / all as f64
        }
    }
}

#[derive(Debug)]
struct Slots {
    sets: usize,
    keys: Vec<u64>,
    data: Vec<u8>,
    /// Each set's next slot to replace.
    next: Vec<u8>,
}

/// Rows of `row_bytes` each, at most about `capacity` bytes of them with their keys.
#[derive(Debug)]
pub struct RowCache {
    row_bytes: usize,
    slots: Mutex<Slots>,
    hits: AtomicU64,
    misses: AtomicU64,
}

impl RowCache {
    /// A cache of about `capacity` bytes for rows of `row_bytes`; `None` when that holds less than one set.
    pub fn new(capacity: usize, row_bytes: usize) -> Option<Self> {
        let sets = capacity / ((row_bytes + 8) * WAYS);
        if sets == 0 || row_bytes == 0 {
            return None;
        }
        Some(RowCache {
            row_bytes,
            slots: Mutex::new(Slots {
                sets,
                keys: vec![EMPTY; sets * WAYS],
                data: vec![0; sets * WAYS * row_bytes],
                next: vec![0; sets],
            }),
            hits: AtomicU64::new(0),
            misses: AtomicU64::new(0),
        })
    }

    /// The rows it can hold.
    pub fn capacity_rows(&self) -> usize {
        self.slots.lock().unwrap_or_else(PoisonError::into_inner).keys.len()
    }

    /// The hits and misses so far.
    pub fn stats(&self) -> CacheStats {
        CacheStats {
            hits: self.hits.load(Ordering::Relaxed),
            misses: self.misses.load(Ordering::Relaxed),
        }
    }

    /// Copies the held rows of `ids` into their places in `out` (`ids.len() * row_bytes`) and gives the positions in
    /// `ids` it does not hold, for the caller to read and [`Self::insert`].
    pub fn lookup(&self, ids: &[u64], out: &mut [u8]) -> Vec<usize> {
        let rb = self.row_bytes;
        let slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        let mut missing = Vec::new();
        for (i, (&id, buf)) in ids.iter().zip(out.chunks_exact_mut(rb)).enumerate() {
            let base = set_of(id, slots.sets) * WAYS;
            match (base..base + WAYS).find(|&s| slots.keys[s] == id) {
                Some(s) => buf.copy_from_slice(&slots.data[s * rb..(s + 1) * rb]),
                None => missing.push(i),
            }
        }
        self.hits
            .fetch_add((ids.len() - missing.len()) as u64, Ordering::Relaxed);
        self.misses.fetch_add(missing.len() as u64, Ordering::Relaxed);
        missing
    }

    /// Keeps the rows at `positions` of `ids`, read into their places in `rows`, each replacing its set's next slot.
    pub fn insert(&self, ids: &[u64], rows: &[u8], positions: &[usize]) {
        let rb = self.row_bytes;
        let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        for &i in positions {
            let id = ids[i];
            let set = set_of(id, slots.sets);
            let base = set * WAYS;
            if (base..base + WAYS).any(|s| slots.keys[s] == id) {
                continue;
            }
            let s = base + slots.next[set] as usize;
            slots.next[set] = ((slots.next[set] as usize + 1) % WAYS) as u8;
            slots.keys[s] = id;
            slots.data[s * rb..(s + 1) * rb].copy_from_slice(&rows[i * rb..(i + 1) * rb]);
        }
    }

    /// [`Self::lookup`], `read` for each row it does not hold (given the row id and its slice of `out`), then
    /// [`Self::insert`].
    pub fn fetch<E>(
        &self,
        ids: &[u64],
        out: &mut [u8],
        mut read: impl FnMut(u64, &mut [u8]) -> Result<(), E>,
    ) -> Result<(), E> {
        let rb = self.row_bytes;
        let missing = self.lookup(ids, out);
        let (unique, repeats) = first_of_each(ids, &missing);
        for &i in &unique {
            read(ids[i], &mut out[i * rb..(i + 1) * rb])?;
        }
        copy_repeats(out, rb, &repeats);
        self.insert(ids, out, &unique);
        Ok(())
    }
}

/// Splits `positions` of `ids` into the first position of each id and the rest, each with the first position it
/// repeats: a prompt names the same row many times, and each is read once.
pub fn first_of_each(ids: &[u64], positions: &[usize]) -> (Vec<usize>, Vec<(usize, usize)>) {
    let mut first: std::collections::HashMap<u64, usize> = std::collections::HashMap::with_capacity(positions.len());
    let (mut unique, mut repeats) = (Vec::with_capacity(positions.len()), Vec::new());
    for &i in positions {
        match first.entry(ids[i]) {
            std::collections::hash_map::Entry::Occupied(at) => repeats.push((i, *at.get())),
            std::collections::hash_map::Entry::Vacant(slot) => {
                slot.insert(i);
                unique.push(i);
            }
        }
    }
    (unique, repeats)
}

/// Copies each repeated row from its first position, rows of `row_bytes` in `out`.
pub fn copy_repeats(out: &mut [u8], row_bytes: usize, repeats: &[(usize, usize)]) {
    for &(to, from) in repeats {
        out.copy_within(from * row_bytes..(from + 1) * row_bytes, to * row_bytes);
    }
}

/// A row id's set: Fibonacci hashing, since the ids are themselves a modulus of a hash and cluster in their heads'
/// ranges.
fn set_of(id: u64, sets: usize) -> usize {
    ((id.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 16) % sets as u64) as usize
}

#[cfg(test)]
#[path = "row_cache_tests.rs"]
mod tests;
