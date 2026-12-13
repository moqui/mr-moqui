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

//! The key/value cache: appends grow it, the maximum holds, truncate and reset.

use crate::tensor::{DType, Tensor};

use super::*;
use crate::testdata::test_device;

fn step(len: usize, value: f32) -> Tensor {
    Tensor::full(value, (1, 2, len, 4), &test_device()).unwrap()
}

#[test]
fn appends_along_the_sequence_and_grows_past_the_first_buffer() {
    let mut cache = KVCache::new(2, 1000);
    let (k, v) = cache.append(&step(3, 1.0), &step(3, -1.0)).unwrap();
    assert_eq!(k.dims(), [1, 2, 3, 4]);
    assert_eq!(v.dims(), [1, 2, 3, 4]);
    for i in 0..300 {
        cache.append(&step(1, i as f32), &step(1, i as f32)).unwrap();
    }
    assert_eq!(cache.len(), 303);
    let k = cache.k().unwrap().unwrap();
    let row: Vec<f32> = k.narrow(2, 0, 4).unwrap().flatten_all().unwrap().to_vec1().unwrap();
    assert_eq!(&row[..4], &[1.0; 4], "the first rows survive growing");
    let last: f32 = k
        .narrow(2, 302, 1)
        .unwrap()
        .flatten_all()
        .unwrap()
        .to_vec1::<f32>()
        .unwrap()[0];
    assert_eq!(last, 299.0);
}

#[test]
fn the_maximum_holds_and_truncate_and_reset_work() {
    let mut cache = KVCache::new(2, 4);
    cache.append(&step(3, 1.0), &step(3, 1.0)).unwrap();
    let err = cache.append(&step(2, 2.0), &step(2, 2.0)).unwrap_err().to_string();
    assert!(
        err.contains("KVCache.append") && err.contains("5 positions are over the maximum of 4"),
        "{err}"
    );
    cache.truncate(1);
    let (k, _) = cache.append(&step(2, 5.0), &step(2, 5.0)).unwrap();
    let values: Vec<f32> = k.i_col().flatten_all().unwrap().to_vec1().unwrap();
    assert_eq!(values, vec![1.0, 5.0, 5.0]);
    cache.reset();
    assert!(cache.is_empty() && cache.k().unwrap().is_none());
    assert_eq!(
        cache.append(&step(1, 0.0), &step(1, 0.0)).unwrap().0.dtype(),
        DType::F32
    );
}

trait FirstCol {
    fn i_col(&self) -> Tensor;
}

impl FirstCol for Tensor {
    /// The first head's first feature at each position.
    fn i_col(&self) -> Tensor {
        self.narrow(1, 0, 1).unwrap().narrow(3, 0, 1).unwrap()
    }
}

#[test]
fn a_view_never_changes_and_clones_are_independent() {
    let mut cache = KVCache::new(2, 64);
    let (before, _) = cache.append(&step(3, 1.0), &step(3, 1.0)).unwrap();
    cache.truncate(1);
    cache.append(&step(2, 9.0), &step(2, 9.0)).unwrap();
    let seen: Vec<f32> = before.i_col().flatten_all().unwrap().to_vec1().unwrap();
    assert_eq!(
        seen,
        vec![1.0, 1.0, 1.0],
        "a view from before the truncate is unchanged"
    );

    let mut copy = cache.clone();
    let (mine, _) = cache.append(&step(1, 2.0), &step(1, 2.0)).unwrap();
    let (theirs, _) = copy.append(&step(1, 3.0), &step(1, 3.0)).unwrap();
    let mine: Vec<f32> = mine.i_col().flatten_all().unwrap().to_vec1().unwrap();
    let theirs: Vec<f32> = theirs.i_col().flatten_all().unwrap().to_vec1().unwrap();
    assert_eq!(mine, vec![1.0, 9.0, 9.0, 2.0]);
    assert_eq!(theirs, vec![1.0, 9.0, 9.0, 3.0]);
}

#[test]
fn append_bytes_are_the_new_buffers_at_a_capacity_boundary() {
    let mut c = KVCache::new(2, 1000);
    let one = Tensor::zeros((1, 2, 1, 4), crate::tensor::DType::F32, &test_device()).unwrap();
    let f32 = crate::tensor::DType::F32;
    // the first buffers: 256 positions, keys and values
    assert_eq!(c.append_bytes(one.dims(), 1, f32), 2 * 256 * 8 * 4);
    c.append(&one, &one).unwrap();
    assert_eq!(c.append_bytes(one.dims(), 1, f32), 0);
    for _ in 1..256 {
        c.append(&one, &one).unwrap();
    }
    assert_eq!(c.append_bytes(one.dims(), 1, f32), 2 * 512 * 8 * 4);
    c.truncate(10);
    // new buffers after a truncate, of the first length again (twice the 11 positions is under it), not doubled
    assert_eq!(c.append_bytes(one.dims(), 1, f32), 2 * 256 * 8 * 4);
}

/// A chat whose every turn truncates to the turn before's prompt (as Qwen3's template renders an earlier reply without
/// the generation prompt's empty think block) keeps buffers near the conversation's length: 10 turns of a 300-token
/// prompt and a 200-token reply, each turn cut back to where the last reply began.
#[test]
fn a_truncate_every_turn_keeps_the_capacity_near_what_is_held() {
    let max_len = 8192;
    let mut cache = KVCache::new(2, max_len);
    let mut most_held = 0;
    for turn in 0..10 {
        // the new turn: cut back 200 (the last reply, rendered otherwise), then the prompt's new 300 in one prefill
        if turn > 0 {
            cache.truncate(cache.len() - 200);
        }
        cache.append(&step(300, turn as f32), &step(300, turn as f32)).unwrap();
        for _ in 0..200 {
            cache.append(&step(1, 0.5), &step(1, 0.5)).unwrap();
        }
        most_held = most_held.max(cache.len());
        assert!(
            cache.capacity() <= 2 * cache.len() + 256,
            "turn {turn}: capacity {} for {} held",
            cache.capacity(),
            cache.len()
        );
        assert_eq!(cache.bytes(), 2 * cache.capacity() * 2 * 4 * 4);
    }
    assert_eq!(most_held, 300 * 10 + 200);
    assert!(cache.capacity() < max_len, "capacity {} of {max_len}", cache.capacity());
}

/// Keys of another shape are refused with the positions held kept, not lost to a buffer dropped mid-append.
#[test]
fn a_refused_append_keeps_the_positions_held() {
    let mut cache = KVCache::new(2, 1000);
    cache.append(&step(1, 7.0), &step(1, 7.0)).unwrap();
    let wide = Tensor::full(1f32, (1, 3, 1, 4), &test_device()).unwrap();
    let err = cache.append(&wide, &wide).unwrap_err().to_string();
    assert!(err.contains("do not match the positions held"), "{err}");
    assert_eq!(cache.len(), 1);
    let (k, _) = cache.append(&step(1, 8.0), &step(1, 8.0)).unwrap();
    let firsts: Vec<f32> = k.narrow(3, 0, 1).unwrap().flatten_all().unwrap().to_vec1().unwrap();
    assert_eq!(firsts, [7.0, 8.0, 7.0, 8.0]);
}

/// A truncate in place appends into the same buffers: the capacity stays and the kept rows are as they were.
#[test]
fn a_truncate_in_place_keeps_the_buffers() {
    let mut cache = KVCache::new(2, 1000);
    cache.append(&step(300, 1.0), &step(300, 1.0)).unwrap();
    let capacity = cache.capacity();
    cache.truncate_in_place(2);
    assert_eq!(cache.append_bytes(&[1, 2, 1, 4], 1, DType::F32), 0, "no new buffers");
    let (k, _) = cache.append(&step(1, 4.0), &step(1, 4.0)).unwrap();
    let values: Vec<f32> = k.i_col().flatten_all().unwrap().to_vec1().unwrap();
    assert_eq!(values, vec![1.0, 1.0, 4.0]);
    assert_eq!(cache.capacity(), capacity);
}
