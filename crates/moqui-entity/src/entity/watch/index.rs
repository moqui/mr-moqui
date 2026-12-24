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

//! From a record's key to the watch sets that hold it. In shards with a lock each, so the threads that commit rarely wait
//! for each other or for a render that registers. A record with one watcher, nearly all of them, is one 16 byte entry of
//! a hash table; the sets of one with more are in a list of their own.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::Mutex;

use moqui_lib::sync::lock;

const SHARDS: usize = 16;
/// Set in [`Entry::at`] when it is a place in the shard's lists and not a set.
const MANY: u32 = 1 << 31;

/// The keys are hashes already.
#[derive(Default)]
pub(super) struct AsIs(u64);

impl Hasher for AsIs {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = self.0.rotate_left(8) ^ u64::from(*byte);
        }
    }

    fn write_u64(&mut self, key: u64) {
        self.0 = key;
    }
}

pub(super) type ByKey<T> = HashMap<u64, T, BuildHasherDefault<AsIs>>;

#[derive(Clone, Copy)]
struct Entry {
    at: u32,
    /// The entity's number in this process.
    entity: u32,
}

#[derive(Default)]
struct Shard {
    entries: ByKey<Entry>,
    lists: Vec<Vec<u32>>,
    free: Vec<u32>,
}

impl Shard {
    fn insert(&mut self, key: u64, set: u32, entity: u32) {
        let Some(entry) = self.entries.get_mut(&key) else {
            self.entries.insert(key, Entry { at: set, entity });
            return;
        };
        if entry.at & MANY != 0 {
            let list = &mut self.lists[(entry.at & !MANY) as usize];
            if !list.contains(&set) {
                list.push(set);
            }
            return;
        }
        if entry.at == set {
            return;
        }
        let list = vec![entry.at, set];
        let place = match self.free.pop() {
            Some(place) => {
                self.lists[place as usize] = list;
                place
            }
            None => {
                self.lists.push(list);
                u32::try_from(self.lists.len() - 1).unwrap_or(0)
            }
        };
        entry.at = place | MANY;
    }

    fn remove(&mut self, key: u64, set: u32) {
        let Some(entry) = self.entries.get_mut(&key) else {
            return;
        };
        if entry.at & MANY == 0 {
            if entry.at == set {
                self.entries.remove(&key);
            }
            return;
        }
        let place = entry.at & !MANY;
        let list = &mut self.lists[place as usize];
        list.retain(|held| *held != set);
        if let [last] = list.as_slice() {
            entry.at = *last;
            self.lists[place as usize] = Vec::new();
            self.free.push(place);
        }
    }

    fn sets(&self, entry: &Entry, out: &mut Vec<u32>) {
        if entry.at & MANY == 0 {
            out.push(entry.at);
        } else {
            out.extend_from_slice(&self.lists[(entry.at & !MANY) as usize]);
        }
    }

    /// Give back the room of a table that is mostly empty.
    fn shrink(&mut self) {
        let len = self.entries.len();
        if self.entries.capacity() > 1_024 && len < self.entries.capacity() / 4 {
            self.entries.shrink_to(len * 2);
        }
        if self.entries.is_empty() {
            self.lists = Vec::new();
            self.free = Vec::new();
        }
    }

    fn bytes(&self) -> usize {
        // a table of hashbrown is a power of two of buckets, filled to seven eighths, with a byte of control each
        let buckets = (self.entries.capacity() * 8 / 7).next_power_of_two();
        let table = if self.entries.capacity() == 0 { 0 } else { buckets * 17 };
        let lists: usize = self.lists.iter().map(|list| 24 + list.capacity() * 4).sum();
        table + lists + self.free.capacity() * 4
    }
}

#[derive(Default)]
pub(super) struct Index {
    shards: [Mutex<Shard>; SHARDS],
}

impl Index {
    fn shard(&self, key: u64) -> &Mutex<Shard> {
        // not the bits hashbrown goes by (the lowest for the bucket, the top seven for the control byte)
        &self.shards[(key >> 40) as usize % SHARDS]
    }

    pub(super) fn insert(&self, key: u64, set: u32, entity: u32) {
        lock(self.shard(key)).insert(key, set, entity);
    }

    pub(super) fn remove(&self, key: u64, set: u32) {
        lock(self.shard(key)).remove(key, set);
    }

    /// Add the sets that hold `key` to `out`.
    pub(super) fn sets(&self, key: u64, out: &mut Vec<u32>) {
        let shard = lock(self.shard(key));
        if let Some(entry) = shard.entries.get(&key) {
            shard.sets(entry, out);
        }
    }

    /// Add the sets that hold a record of `entity` to `out`, each once. Reads every entry.
    pub(super) fn sets_of_entity(&self, entity: u32, out: &mut Vec<u32>) {
        for shard in &self.shards {
            let shard = lock(shard);
            for entry in shard.entries.values().filter(|entry| entry.entity == entity) {
                shard.sets(entry, out);
            }
        }
        out.sort_unstable();
        out.dedup();
    }

    /// The records watched, each counted once.
    pub(super) fn records(&self) -> usize {
        self.shards.iter().map(|shard| lock(shard).entries.len()).sum()
    }

    pub(super) fn bytes(&self) -> usize {
        self.shards.iter().map(|shard| lock(shard).bytes()).sum()
    }

    pub(super) fn shrink(&self) {
        for shard in &self.shards {
            lock(shard).shrink();
        }
    }
}
