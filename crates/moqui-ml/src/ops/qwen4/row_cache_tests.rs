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

use super::*;

/// A row's bytes made from its id.
fn row(id: u64) -> [u8; 8] {
    id.to_le_bytes()
}

fn read_counting(reads: &mut Vec<u64>) -> impl FnMut(u64, &mut [u8]) -> Result<(), ()> + '_ {
    move |id, buf| {
        reads.push(id);
        buf.copy_from_slice(&row(id));
        Ok(())
    }
}

#[test]
fn gives_the_rows_and_reads_each_once_while_held() {
    let cache = RowCache::new(1 << 16, 8).unwrap();
    let ids = [5u64, 900, 5, 42];
    let mut out = vec![0u8; ids.len() * 8];
    let mut reads = Vec::new();
    cache.fetch(&ids, &mut out, read_counting(&mut reads)).unwrap();
    cache.fetch(&ids, &mut out, read_counting(&mut reads)).unwrap();
    let want: Vec<u8> = ids.iter().flat_map(|&id| row(id)).collect();
    assert_eq!(out, want);
    assert_eq!(reads, vec![5, 900, 42]);
    // Row 5 twice in one batch: both look-ups miss, and it is read once.
    assert_eq!(cache.stats(), CacheStats { hits: 4, misses: 4 });
}

#[test]
fn a_full_set_replaces_its_slots_in_turn() {
    // One set of WAYS slots: the (WAYS + 1)th row replaces the first.
    let cache = RowCache::new((8 + 8) * WAYS, 8).unwrap();
    assert_eq!(cache.capacity_rows(), WAYS);
    let ids: Vec<u64> = (0..=WAYS as u64).collect();
    let mut out = vec![0u8; ids.len() * 8];
    let mut reads = Vec::new();
    cache.fetch(&ids, &mut out, read_counting(&mut reads)).unwrap();
    let mut one = vec![0u8; 8];
    cache.fetch(&[0], &mut one, read_counting(&mut reads)).unwrap();
    assert_eq!(one, row(0).to_vec());
    assert_eq!(reads.last(), Some(&0), "row 0 was replaced and read again");
}

#[test]
fn too_small_is_none() {
    assert!(RowCache::new(10, 8).is_none());
}
