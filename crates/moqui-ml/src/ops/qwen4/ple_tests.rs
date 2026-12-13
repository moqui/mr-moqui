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

const HC: usize = 2;
const DIM: usize = 4;
const C: usize = HC * DIM;
const PLE_DIM: usize = 6;
const TAPS: usize = 4;
const DIL: usize = 3;

struct Weights {
    key: Vec<f32>,
    value: Vec<f32>,
    norm_key: Vec<f32>,
    norm_query: Vec<f32>,
    norm_conv: Vec<f32>,
    conv: Vec<f32>,
}

fn weights() -> Weights {
    Weights {
        key: seq(C * PLE_DIM, 11),
        value: seq(DIM * PLE_DIM, 12),
        norm_key: seq(C, 13),
        norm_query: seq(C, 14),
        norm_conv: seq(C, 15),
        conv: seq(C * TAPS, 16),
    }
}

fn layer(w: &Weights) -> Ple {
    Ple {
        key: Linear::dense(tensor(&w.key, &[C, PLE_DIM]), None),
        value: Linear::dense(tensor(&w.value, &[DIM, PLE_DIM]), None),
        norm_key: tensor(&w.norm_key, &[HC, DIM]),
        norm_query: tensor(&w.norm_query, &[HC, DIM]),
        norm_conv: tensor(&w.norm_conv, &[HC, DIM]),
        conv: tensor(&w.conv, &[C, TAPS]),
        dilation: DIL,
        eps: 1e-6,
    }
}

/// Each stream of `x` (`C` values) RMS-normalized and scaled by its weight.
fn streams(x: &[f32], w: &[f32]) -> Vec<f32> {
    let mut out = vec![0f32; C];
    for s in 0..HC {
        let row = &x[s * DIM..(s + 1) * DIM];
        let rms = (row.iter().map(|v| v * v).sum::<f32>() / DIM as f32 + 1e-6).sqrt();
        for j in 0..DIM {
            out[s * DIM + j] = row[j] / rms * w[s * DIM + j];
        }
    }
    out
}

fn matvec(w: &[f32], x: &[f32], out: usize) -> Vec<f32> {
    let n = x.len();
    (0..out).map(|o| (0..n).map(|i| w[o * n + i] * x[i]).sum()).collect()
}

/// The layer over all of `hidden` (`T * C`) and `emb` (`T * PLE_DIM`), by the formulas in the module doc.
fn reference(w: &Weights, hidden: &[f32], emb: &[f32], t: usize) -> Vec<f32> {
    let mut gated_all = Vec::new();
    let mut normed_all = Vec::new();
    for i in 0..t {
        let e = &emb[i * PLE_DIM..(i + 1) * PLE_DIM];
        let key = streams(&matvec(&w.key, e, C), &w.norm_key);
        let query = streams(&hidden[i * C..(i + 1) * C], &w.norm_query);
        let value = matvec(&w.value, e, DIM);
        let mut gated = vec![0f32; C];
        for s in 0..HC {
            let dot: f32 = (0..DIM).map(|j| key[s * DIM + j] * query[s * DIM + j]).sum::<f32>() / (DIM as f32).sqrt();
            let g = sigmoid(dot.signum() * dot.abs().max(1e-6).sqrt());
            for j in 0..DIM {
                gated[s * DIM + j] = value[j] * g;
            }
        }
        normed_all.push(streams(&gated, &w.norm_conv));
        gated_all.push(gated);
    }
    let mut out = hidden.to_vec();
    for i in 0..t {
        for c in 0..C {
            let mut conv = 0f32;
            for k in 0..TAPS {
                let back = (TAPS - 1 - k) * DIL;
                if i >= back {
                    conv += w.conv[c * TAPS + k] * normed_all[i - back][c];
                }
            }
            out[i * C + c] += gated_all[i][c] + silu(conv);
        }
    }
    out
}

#[test]
fn forward_matches_the_formulas_in_pieces_or_whole() {
    let w = weights();
    let ple = layer(&w);
    let t = 11;
    let hidden = seq(t * C, 17);
    let emb = seq(t * PLE_DIM, 18);
    let want = reference(&w, &hidden, &emb, t);
    assert_eq!(ple.history().unwrap(), (TAPS - 1) * DIL);

    let mut state = ple.state(&Device::Cpu).unwrap();
    let whole = ple
        .forward(
            &tensor(&hidden, &[t, HC, DIM]),
            &tensor(&emb, &[t, PLE_DIM]),
            &mut state,
        )
        .unwrap();
    close(&whole.flatten_all().unwrap().to_vec1::<f32>().unwrap(), &want, 1e-5);

    let mut state = ple.state(&Device::Cpu).unwrap();
    let mut pieces = Vec::new();
    for (start, len) in [(0, 6), (6, 1), (7, 4)] {
        let h = tensor(&hidden[start * C..(start + len) * C], &[len, HC, DIM]);
        let e = tensor(&emb[start * PLE_DIM..(start + len) * PLE_DIM], &[len, PLE_DIM]);
        pieces.extend(
            ple.forward(&h, &e, &mut state)
                .unwrap()
                .flatten_all()
                .unwrap()
                .to_vec1::<f32>()
                .unwrap(),
        );
    }
    close(&pieces, &want, 1e-5);
}

#[test]
fn a_recorded_call_steps_back_to_after_any_of_its_tokens() {
    let w = weights();
    let ple = layer(&w);
    let t = 11;
    let hidden = seq(t * C, 17);
    let emb = seq(t * PLE_DIM, 18);
    let want = reference(&w, &hidden, &emb, t);
    let run = |state: &mut PleState, start: usize, len: usize, record: bool| {
        let h = tensor(&hidden[start * C..(start + len) * C], &[len, HC, DIM]);
        let e = tensor(&emb[start * PLE_DIM..(start + len) * PLE_DIM], &[len, PLE_DIM]);
        let (out, rows) = if record {
            let (out, rows) = ple.forward_recorded(&h, &e, state).unwrap();
            (out, Some(rows))
        } else {
            (ple.forward(&h, &e, state).unwrap(), None)
        };
        (out.flatten_all().unwrap().to_vec1::<f32>().unwrap(), rows)
    };
    // Five tokens, then four recorded (fewer than the convolution's 9 rows of history), stepped back and run on.
    for keep in 1..=4 {
        let mut state = ple.state(&Device::Cpu).unwrap();
        let mut got = run(&mut state, 0, 5, false).0;
        let (out, rows) = run(&mut state, 5, 4, true);
        close(&out, &want[5 * C..9 * C], 1e-5);
        let mut state = PleState::after(&rows.unwrap(), keep, ple.history().unwrap()).unwrap();
        got.extend(&want[5 * C..(5 + keep) * C]);
        got.extend(run(&mut state, 5 + keep, t - 5 - keep, false).0);
        close(&got, &want, 1e-5);
    }
}
