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
use crate::ops::qwen4::test_util::{close, seq, sigmoid, silu, tensor};

const T: usize = 3;
const HC: usize = 2;
const DIM: usize = 8;
const LR: usize = 3;

/// `y = x W^T` for `W` `(out, in)` row-major.
fn matvec(w: &[f32], x: &[f32], out: usize) -> Vec<f32> {
    let n = x.len();
    (0..out).map(|o| (0..n).map(|i| w[o * n + i] * x[i]).sum()).collect()
}

/// The mix of one token, by the formulas in the module doc: `(mixed, inject)`.
fn reference_mix(x: &[f32], norm: &[f32], down_inject: &[f32], up: &[f32], n_inject: usize) -> (Vec<f32>, Vec<f32>) {
    let mut xn = vec![0f32; HC * DIM];
    for s in 0..HC {
        let row = &x[s * DIM..(s + 1) * DIM];
        let ms = row.iter().map(|v| v * v).sum::<f32>() / DIM as f32;
        for j in 0..DIM {
            xn[s * DIM + j] = row[j] / (ms + 1e-6).sqrt() * norm[s * DIM + j];
        }
    }
    let lo_inject: Vec<f32> = matvec(down_inject, &xn, LR + n_inject)
        .iter()
        .map(|v| v / HC as f32)
        .collect();
    let lo: Vec<f32> = lo_inject[..LR].iter().map(|&v| silu(v)).collect();
    let gate = matvec(up, &lo, HC * DIM);
    let mixed = (0..DIM)
        .map(|j| {
            (0..HC)
                .map(|s| xn[s * DIM + j] * sigmoid(gate[s * DIM + j]))
                .sum::<f32>()
                / HC as f32
        })
        .collect();
    // The inject rows as the projection gives them: combine takes them over hc.
    (mixed, lo_inject[LR..].iter().map(|v| v * HC as f32).collect())
}

fn connection(n_inject: usize) -> (HyperConnection, Vec<f32>, Vec<f32>, Vec<f32>) {
    let norm = seq(HC * DIM, 1);
    let down_inject = seq((LR + n_inject) * HC * DIM, 2);
    let up = seq(HC * DIM * LR, 3);
    let hc = HyperConnection {
        norm: tensor(&norm, &[HC, DIM]),
        down_inject: Linear::dense(tensor(&down_inject, &[LR + n_inject, HC * DIM]), None),
        up: Linear::dense(tensor(&up, &[HC * DIM, LR]), None),
        low_rank: LR,
        eps: 1e-6,
    };
    (hc, norm, down_inject, up)
}

#[test]
fn mix_matches_the_formulas() {
    for n_inject in [HC, 0] {
        let (hc, norm, down_inject, up) = connection(n_inject);
        let x = seq(T * HC * DIM, 4);
        let mix = hc.mix(&tensor(&x, &[T, HC, DIM])).unwrap();
        let mixed = mix.mixed.to_vec2::<f32>().unwrap();
        assert_eq!(mix.inject.is_some(), n_inject > 0);
        for t in 0..T {
            let (want, want_inject) =
                reference_mix(&x[t * HC * DIM..(t + 1) * HC * DIM], &norm, &down_inject, &up, n_inject);
            close(&mixed[t], &want, 1e-5);
            if let Some(inject) = &mix.inject {
                close(&inject.to_vec2::<f32>().unwrap()[t], &want_inject, 1e-5);
            }
        }
    }
}

#[test]
fn combine_adds_the_output_to_each_stream_by_its_weight() {
    let residual = seq(T * HC * DIM, 5);
    let out = seq(T * DIM, 6);
    let inject = seq(T * HC, 7);
    let got = combine(
        &tensor(&residual, &[T, HC, DIM]),
        &tensor(&out, &[T, DIM]),
        &tensor(&inject, &[T, HC]),
    )
    .unwrap()
    .flatten_all()
    .unwrap()
    .to_vec1::<f32>()
    .unwrap();
    let mut want = residual.clone();
    for t in 0..T {
        for s in 0..HC {
            let w = 2.0 * sigmoid(inject[t * HC + s] / HC as f32);
            for j in 0..DIM {
                want[(t * HC + s) * DIM + j] += out[t * DIM + j] * w;
            }
        }
    }
    close(&got, &want, 1e-6);
}
