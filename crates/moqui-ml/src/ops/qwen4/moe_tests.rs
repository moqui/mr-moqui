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
const WIDTH: usize = 3;
const EXPERTS: usize = 5;
const TOP_K: usize = 2;
const T: usize = 4;

fn matvec(w: &[f32], x: &[f32], out: usize) -> Vec<f32> {
    let n = x.len();
    (0..out).map(|o| (0..n).map(|i| w[o * n + i] * x[i]).sum()).collect()
}

/// An expert's three weights, made from `seed`.
fn expert_weights(seed: u64) -> [Vec<f32>; 3] {
    [
        seq(WIDTH * D_MODEL, seed),
        seq(WIDTH * D_MODEL, seed + 1),
        seq(D_MODEL * WIDTH, seed + 2),
    ]
}

fn expert(w: &[Vec<f32>; 3]) -> Expert {
    Expert {
        gate: Linear::dense(tensor(&w[0], &[WIDTH, D_MODEL]), None),
        up: Linear::dense(tensor(&w[1], &[WIDTH, D_MODEL]), None),
        down: Linear::dense(tensor(&w[2], &[D_MODEL, WIDTH]), None),
    }
}

fn expert_ref(w: &[Vec<f32>; 3], x: &[f32]) -> Vec<f32> {
    let g = matvec(&w[0], x, WIDTH);
    let u = matvec(&w[1], x, WIDTH);
    let h: Vec<f32> = g.iter().zip(&u).map(|(g, u)| silu(*g) * u).collect();
    matvec(&w[2], &h, D_MODEL)
}

#[test]
fn routes_each_token_to_its_top_experts_and_the_shared_one() {
    let router = seq(EXPERTS * D_MODEL, 31);
    let weights: Vec<[Vec<f32>; 3]> = (0..EXPERTS as u64).map(|e| expert_weights(40 + 3 * e)).collect();
    let shared_w = expert_weights(70);
    let shared_gate = seq(D_MODEL, 80);
    let moe = Moe {
        router: tensor(&router, &[EXPERTS, D_MODEL]),
        router_host: None,
        experts: Experts::Split(weights.iter().map(expert).collect()),
        top_k: TOP_K,
        shared: expert(&shared_w),
        shared_gate: tensor(&shared_gate, &[D_MODEL]),
    };
    let x = seq(T * D_MODEL, 90);
    let got = moe
        .forward(&tensor(&x, &[T, D_MODEL]))
        .unwrap()
        .flatten_all()
        .unwrap()
        .to_vec1::<f32>()
        .unwrap();

    let mut want = Vec::new();
    for t in 0..T {
        let xt = &x[t * D_MODEL..(t + 1) * D_MODEL];
        let logits = matvec(&router, xt, EXPERTS);
        let max = logits.iter().cloned().fold(f32::MIN, f32::max);
        let exps: Vec<f32> = logits.iter().map(|l| (l - max).exp()).collect();
        let sum: f32 = exps.iter().sum();
        let mut order: Vec<usize> = (0..EXPERTS).collect();
        order.sort_by(|&a, &b| exps[b].total_cmp(&exps[a]));
        let chosen = &order[..TOP_K];
        let norm: f32 = chosen.iter().map(|&e| exps[e] / sum).sum();
        let g = sigmoid(xt.iter().zip(&shared_gate).map(|(a, b)| a * b).sum());
        let mut y: Vec<f32> = expert_ref(&shared_w, xt).iter().map(|v| v * g).collect();
        for &e in chosen {
            let w = exps[e] / sum / norm;
            for (acc, v) in y.iter_mut().zip(expert_ref(&weights[e], xt)) {
                *acc += w * v;
            }
        }
        want.extend(y);
    }
    close(&got, &want, 1e-5);
}

/// A prompt's tokens through stacked experts on a CUDA GPU (the grouped MMQ path, from MMQ_FROM tokens) give what the
/// same tokens a few at a time give (the per-pair path, on views of the prompt at an offset): each token's output is
/// its own.
#[cfg(feature = "cuda")]
#[test]
fn a_prompts_tokens_on_the_gpu_match_a_few_at_a_time() {
    use candle_core::quantized::{GgmlDType, QMatMul, QTensor};
    let Ok(cuda) = candle_core::Device::new_cuda(0) else {
        return;
    };
    let device = crate::tensor::Device::from_candle(&cuda);
    let (d, width, experts, top_k, t) = (256, 256, 16, 4, 40);
    let on = |v: Vec<f32>, shape: &[usize]| {
        crate::tensor::Tensor::from_candle(candle_core::Tensor::from_vec(v, shape, &cuda).unwrap()).unwrap()
    };
    let stacked = |rows: usize, cols: usize, seed: u64| {
        let w = candle_core::Tensor::from_vec(
            seq(experts * rows * cols, seed),
            (experts * rows, cols),
            &candle_core::Device::Cpu,
        )
        .unwrap();
        let q = QTensor::quantize(&w, GgmlDType::Q4K).unwrap();
        let storage = candle_core::quantized::QStorage::from_data(q.data().unwrap(), &cuda, GgmlDType::Q4K).unwrap();
        QMatMul::from_qtensor(QTensor::new(storage, (experts, rows, cols)).unwrap()).unwrap()
    };
    let dense = |rows: usize, cols: usize, seed: u64| Linear::dense(on(seq(rows * cols, seed), &[rows, cols]), None);
    let moe = Moe {
        router: on(seq(experts * d, 31), &[experts, d]),
        router_host: None,
        experts: Experts::Stacked {
            gate: stacked(width, d, 40),
            up: stacked(width, d, 41),
            down: stacked(d, width, 42),
            on_cpu: false,
        },
        top_k,
        shared: Expert {
            gate: dense(width, d, 50),
            up: dense(width, d, 51),
            down: dense(d, width, 52),
        },
        shared_gate: on(seq(d, 60), &[d]),
    };
    let x = on(seq(t * d, 90), &[t, d]);
    assert_eq!(x.device().is_cuda(), device.is_cuda());
    let whole = moe
        .forward(&x)
        .unwrap()
        .flatten_all()
        .unwrap()
        .to_vec1::<f32>()
        .unwrap();
    let mut pieces = Vec::new();
    let few = 4;
    assert!(few < MMQ_FROM && t >= MMQ_FROM);
    for at in (0..t).step_by(few) {
        let part = x.narrow(0, at, few).unwrap();
        pieces.extend(
            moe.forward(&part)
                .unwrap()
                .flatten_all()
                .unwrap()
                .to_vec1::<f32>()
                .unwrap(),
        );
    }
    let scale = pieces.iter().fold(0f32, |m, v| m.max(v.abs()));
    let err = whole.iter().zip(&pieces).fold(0f32, |m, (a, b)| m.max((a - b).abs()));
    assert!(err < 0.02 * scale, "{err} of {scale}");
}
