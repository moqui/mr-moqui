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

#[test]
fn causal_mqa_shares_one_head_and_scales_logits() -> Result<()> {
    let device = crate::testdata::test_device();
    let dev = device.as_candle().unwrap_or(&Device::Cpu);
    let kv = Tensor::zeros((2, 1, 3, WIDTH), DType::F32, dev)?;
    let mut k = vec![0f32; 3 * WIDTH];
    k[WIDTH] = 16. * 3f32.ln();
    let k = Tensor::from_vec(k, (3, 1, WIDTH), dev)?;
    let mut v = vec![0f32; 3 * WIDTH];
    v[WIDTH..2 * WIDTH].fill(4.);
    v[2 * WIDTH..].fill(8.);
    kv_write(&kv, &k, &Tensor::from_vec(v, (3, 1, WIDTH), dev)?, 0)?;
    let mut q = vec![0f32; 2 * HEADS * WIDTH];
    q[0] = 1.;
    let q = Tensor::from_vec(q, (2, HEADS, WIDTH), dev)?;
    let out = attend(&q, &kv, 1, None)?.to_vec2::<f32>()?;
    // The first head sees weights 1:3. The others see the same values,
    // with uniform weights. The last value becomes visible at token two.
    assert!((out[0][0] - 3.).abs() < 1e-5);
    assert!((out[0][WIDTH] - 2.).abs() < 1e-5);
    assert!((out[1][HEADS * WIDTH - 1] - 4.).abs() < 1e-5);
    Ok(())
}

#[test]
fn indexer_crosses_top_k_with_signed_weights_and_causal_visibility() -> Result<()> {
    let device = crate::testdata::test_device();
    let dev = device.as_candle().unwrap_or(&Device::Cpu);
    let seen = PICKS + 2;
    let mut keys = vec![0f32; seen * INDEX_WIDTH];
    // Key 0 has a negative score. Key 1 scores zero after ReLU, above
    // key 0. A high-scoring final key may not displace either prematurely.
    keys[0] = -1.;
    keys[INDEX_WIDTH] = -4.;
    keys[INDEX_WIDTH + 1] = 4.;
    for i in 2..seen {
        keys[i * INDEX_WIDTH] = i as f32;
    }
    let keys = Tensor::from_vec(keys, (seen, INDEX_WIDTH), dev)?;
    let mut q = vec![0f32; INDEX_HEADS * INDEX_WIDTH];
    q[0] = 1.;
    q[INDEX_WIDTH] = -1.;
    q[INDEX_WIDTH + 1] = -1.;
    let q = Tensor::from_vec(q.repeat(3), (3, INDEX_HEADS * INDEX_WIDTH), dev)?;
    let w = Tensor::new(&[[1f32, -1., 0., 0.]; 3], dev)?;
    let selected = select(&q, &w, &keys, PICKS - 1)?;
    for (i, row) in selected.to_vec2::<u32>()?.iter().enumerate() {
        assert!(row.iter().copied().eq(i as u32..(i + PICKS) as u32));
    }
    let kv = Tensor::zeros((2, 1, seen, WIDTH), DType::F32, dev)?;
    let k = Tensor::zeros((1, 1, WIDTH), DType::F32, dev)?;
    let v = Tensor::full(PICKS as f32, (1, 1, WIDTH), dev)?;
    kv_write(&kv, &k, &v, 1)?;
    let q = Tensor::zeros((3, HEADS, WIDTH), DType::F32, dev)?;
    let out = attend(&q, &kv, PICKS - 1, Some(&selected))?.to_vec2::<f32>()?;
    assert_eq!([out[0][0], out[1][0], out[2][0]], [1., 1., 0.]);
    Ok(())
}

#[test]
fn cache_growth_and_branch_writes_preserve_history() -> Result<()> {
    let device = crate::testdata::test_device();
    let dev = device.as_candle().unwrap_or(&Device::Cpu);
    let mut state = State::default();
    let keys = Tensor::full(2f32, (1, 1, WIDTH), dev)?;
    let values = Tensor::full(3f32, (1, 1, WIDTH), dev)?;
    let index = Tensor::full(4f32, (1, INDEX_WIDTH), dev)?;
    let initial = state.reserve(1, dev)?;
    kv_write(&initial.kv, &keys, &values, 0)?;
    initial.index.slice_set(&index, 0, 0)?;
    state.len = 1;
    let mut branch = state.clone();
    let other = branch.reserve(2, dev)?;
    kv_write(&other.kv, &keys, &values, 1)?;
    other.index.slice_set(&index, 0, 1)?;
    let grown = state.reserve(CHUNK + 1, dev)?;
    let rows = grown.kv.narrow(2, 0, 2)?.flatten_all()?.to_vec1::<f32>()?;
    assert_eq!(
        [rows[0], rows[WIDTH], rows[2 * WIDTH], rows[3 * WIDTH]],
        [2., 0., 3., 0.]
    );
    let rows = grown.index.narrow(0, 0, 2)?.to_vec2::<f32>()?;
    assert_eq!([rows[0][0], rows[1][0]], [4., 0.]);
    // Verification crossed a growth boundary and the last guess was
    // rejected. Only the length rewinds. Parking still charges the buffer.
    state.len = CHUNK + 1;
    state.truncate(CHUNK)?;
    assert_eq!(state.bytes(), 2 * branch.bytes());
    assert!(state.truncate(CHUNK + 1).is_err());
    Ok(())
}
