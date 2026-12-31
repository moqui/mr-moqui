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

const D_MODEL: usize = 6;
const HK: usize = 2;
const HV: usize = 4;
const DH: usize = 4;
const TAPS: usize = 4;
const CH: usize = 2 * HK * DH + HV * DH;

struct Weights {
    qkvz: Vec<f32>,
    ba: Vec<f32>,
    conv: Vec<f32>,
    dt_bias: Vec<f32>,
    a: Vec<f32>,
    norm: Vec<f32>,
    out: Vec<f32>,
}

fn weights() -> Weights {
    Weights {
        qkvz: seq((CH + HV * DH) * D_MODEL, 21),
        ba: seq(2 * HV * D_MODEL, 22),
        conv: seq(CH * TAPS, 23),
        dt_bias: seq(HV, 24),
        a: seq(HV, 25).iter().map(|v| -(v.abs() + 0.1)).collect(),
        norm: seq(DH, 26),
        out: seq(D_MODEL * HV * DH, 27),
    }
}

fn layer(w: &Weights) -> GatedDeltaNet {
    GatedDeltaNet {
        project: Projections::Joined {
            qkvz: Linear::dense(tensor(&w.qkvz, &[CH + HV * DH, D_MODEL]), None),
            beta_alpha: Linear::dense(tensor(&w.ba, &[2 * HV, D_MODEL]), None),
        },
        gate_silu: false,
        conv: tensor(&w.conv, &[CH, TAPS]),
        dt_bias: tensor(&w.dt_bias, &[HV]),
        a: tensor(&w.a, &[HV]),
        norm: tensor(&w.norm, &[DH]),
        out: Linear::dense(tensor(&w.out, &[D_MODEL, HV * DH]), None),
        k_heads: HK,
        v_heads: HV,
        head_dim: DH,
        eps: 1e-6,
    }
}

fn matvec(w: &[f32], x: &[f32], out: usize) -> Vec<f32> {
    let n = x.len();
    (0..out).map(|o| (0..n).map(|i| w[o * n + i] * x[i]).sum()).collect()
}

fn l2(x: &[f32]) -> Vec<f32> {
    let n = (x.iter().map(|v| v * v).sum::<f32>() + 1e-6).sqrt();
    x.iter().map(|v| v / n).collect()
}

/// The layer over all of `x` (`T * D_MODEL`), by the formulas in the module doc, a scalar at a time.
fn reference(w: &Weights, x: &[f32], t: usize) -> Vec<f32> {
    let proj: Vec<Vec<f32>> = (0..t)
        .map(|i| matvec(&w.qkvz, &x[i * D_MODEL..(i + 1) * D_MODEL], CH + HV * DH))
        .collect();
    let mut s = vec![0f32; HV * DH * DH];
    let mut out = Vec::new();
    for i in 0..t {
        let ba = matvec(&w.ba, &x[i * D_MODEL..(i + 1) * D_MODEL], 2 * HV);
        let conv: Vec<f32> = (0..CH)
            .map(|c| {
                let mut acc = 0f32;
                for k in 0..TAPS {
                    let back = TAPS - 1 - k;
                    if i >= back {
                        acc += w.conv[c * TAPS + k] * proj[i - back][c];
                    }
                }
                silu(acc)
            })
            .collect();
        let mut o = vec![0f32; HV * DH];
        for h in 0..HV {
            let kh = h % HK;
            let q = l2(&conv[kh * DH..(kh + 1) * DH]);
            let k = l2(&conv[HK * DH + kh * DH..HK * DH + (kh + 1) * DH]);
            let v = &conv[2 * HK * DH + h * DH..2 * HK * DH + (h + 1) * DH];
            let beta = sigmoid(ba[h]);
            let a = ba[HV + h] + w.dt_bias[h];
            let g = (1.0 + a.exp()).ln() * w.a[h];
            let st = &mut s[h * DH * DH..(h + 1) * DH * DH];
            for e in st.iter_mut() {
                *e *= g.exp();
            }
            let delta: Vec<f32> = (0..DH)
                .map(|j| (v[j] - (0..DH).map(|ii| st[ii * DH + j] * k[ii]).sum::<f32>()) * beta)
                .collect();
            for ii in 0..DH {
                for j in 0..DH {
                    st[ii * DH + j] += k[ii] * delta[j];
                }
            }
            let head: Vec<f32> = (0..DH)
                .map(|j| (0..DH).map(|ii| st[ii * DH + j] * q[ii]).sum::<f32>() / (DH as f32).sqrt())
                .collect();
            let rms = (head.iter().map(|v| v * v).sum::<f32>() / DH as f32 + 1e-6).sqrt();
            for j in 0..DH {
                let z = proj[i][CH + h * DH + j];
                o[h * DH + j] = head[j] / rms * w.norm[j] * sigmoid(z);
            }
        }
        out.extend(matvec(&w.out, &o, D_MODEL));
    }
    out
}

#[test]
fn forward_matches_the_formulas_in_pieces_or_whole() {
    let w = weights();
    let net = layer(&w);
    let t = 7;
    let x = seq(t * D_MODEL, 28);
    let want = reference(&w, &x, t);

    let mut state = net.state(&Device::Cpu).unwrap();
    let whole = net.forward(&tensor(&x, &[t, D_MODEL]), &mut state).unwrap();
    close(&whole.flatten_all().unwrap().to_vec1::<f32>().unwrap(), &want, 1e-4);

    let mut state = net.state(&Device::Cpu).unwrap();
    let mut pieces = Vec::new();
    for (start, len) in [(0, 2), (2, 1), (3, 4)] {
        let xi = tensor(&x[start * D_MODEL..(start + len) * D_MODEL], &[len, D_MODEL]);
        pieces.extend(
            net.forward(&xi, &mut state)
                .unwrap()
                .flatten_all()
                .unwrap()
                .to_vec1::<f32>()
                .unwrap(),
        );
    }
    close(&pieces, &want, 1e-4);
}

#[test]
fn a_recorded_call_steps_back_to_after_any_of_its_tokens() {
    let w = weights();
    let net = layer(&w);
    let t = 7;
    let x = seq(t * D_MODEL, 28);
    let want = reference(&w, &x, t);
    let rows = |start: usize, len: usize| tensor(&x[start * D_MODEL..(start + len) * D_MODEL], &[len, D_MODEL]);
    let flat = |y: Tensor| y.flatten_all().unwrap().to_vec1::<f32>().unwrap();
    // Two tokens, then four recorded: the recorded call's outputs are the layer's, and stepping back to after any of
    // its tokens then running the rest gives the whole run's outputs.
    for keep in 1..=4 {
        let mut state = net.state(&Device::Cpu).unwrap();
        let mut got = flat(net.forward(&rows(0, 2), &mut state).unwrap());
        let (out, trail) = net.forward_recorded(&rows(2, 4), &mut state).unwrap();
        close(&flat(out), &want[2 * D_MODEL..6 * D_MODEL], 1e-4);
        let mut state = trail.state_after(keep).unwrap();
        got.extend(&want[2 * D_MODEL..(2 + keep) * D_MODEL]);
        got.extend(flat(net.forward(&rows(2 + keep, t - 2 - keep), &mut state).unwrap()));
        close(&got, &want, 1e-4);
    }
}
