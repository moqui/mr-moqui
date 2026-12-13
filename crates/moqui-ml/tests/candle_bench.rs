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

//! Timings of candle's CPU paths the model scripts depend on (plans/archive/Machine-Learning.md §2.1.1, M0b): ignored,
//! not checks. Run in a release build, since the dev profile builds gemm with debug assertions that make its matmul
//! about eight times slower: `cargo test -p moqui-ml --release --test candle_bench -- --ignored --nocapture`, with
//! `MOQUI_ML_BENCH_THREADS` (and `RAYON_NUM_THREADS`, candle's own split) to set the threads.

use std::time::Instant;

use moqui_ml::tensor::{Device, Tensor};

/// Deterministic values in [-0.2, 0.2).
fn values(count: usize) -> Vec<f32> {
    (0..count as u64)
        .map(|i| (((i * 2_654_435_761) & 0xffff_ffff) as f64 / 4_294_967_296.0 - 0.5) as f32 * 0.4)
        .collect()
}

/// The compute pool, sized by `MOQUI_ML_BENCH_THREADS` when set (else `ml@threads`' default).
fn rayon_threads() -> usize {
    let wanted = std::env::var("MOQUI_ML_BENCH_THREADS")
        .ok()
        .and_then(|t| t.parse().ok())
        .unwrap_or(0);
    moqui_ml::session::pool::init_compute_pool(wanted)
}

/// Where a plain-CPU forward pass spends its time (a timing, not a check): candle's matmul as `F.linear` and
/// `nn.Linear` call it, for the shapes of a Qwen3-0.6B MLP projection over a batch of 5 texts of 40 tokens.
#[test]
#[ignore = "timing: cargo test -p moqui-ml --release --test candle_bench -- --ignored --nocapture"]
fn cpu_matmul_timings() {
    use moqui_ml::candle_core::quantized::QMatMul;
    use moqui_ml::candle_core::Module;
    let dev = Device::Cpu;
    println!(
        "rayon pool {} threads; candle's matmul splits its work {} ways",
        rayon_threads(),
        moqui_ml::candle_core::utils::get_num_threads()
    );
    for (rows, inner, out) in [(200usize, 1024usize, 3072usize), (200, 3072, 1024), (85, 1024, 2048)] {
        let x = Tensor::from_vec(values(rows * inner), (5, rows / 5, inner), &dev).expect("x");
        let w = Tensor::from_vec(values(out * inner), (out, inner), &dev).expect("w");
        let wt = w.t().and_then(|t| t.contiguous()).expect("wt");
        let x2 = x.reshape((rows, inner)).expect("x2");
        // candle's own: QMatMul and candle_nn's Linear on the candle tensors (the bench of candle itself)
        let (xc, wc) = (x.as_candle().expect("candle"), w.as_candle().expect("candle"));
        let q = QMatMul::Tensor(wc.clone());
        let lin = candle_nn::Linear::new(wc.clone(), None);
        let flops = 2.0 * (rows * inner * out) as f64;
        let time = |name: &str, f: &dyn Fn() -> Tensor| {
            let _ = f();
            let n = 10;
            let started = Instant::now();
            for _ in 0..n {
                let _ = f();
            }
            let s = started.elapsed().as_secs_f64() / n as f64;
            println!(
                "  [{rows}x{inner}]x[{inner}x{out}] {name:34} {:7.2} ms {:6.1} GFLOP/s",
                s * 1e3,
                flops / s / 1e9
            );
        };
        time("x3.matmul(w.t()) broadcast", &|| {
            x.broadcast_matmul(&w.t().unwrap()).unwrap()
        });
        time("x2.matmul(w.t())", &|| x2.matmul(&w.t().unwrap()).unwrap());
        time("x2.matmul(w_t contiguous)", &|| x2.matmul(&wt).unwrap());
        time("x3.broadcast_matmul(w_t contiguous)", &|| {
            x.broadcast_matmul(&wt).unwrap()
        });
        time("QMatMul::Tensor (nn.Linear)", &|| {
            Tensor::from_candle(q.forward(xc).unwrap()).unwrap()
        });
        time("candle_nn::Linear", &|| {
            Tensor::from_candle(lin.forward(xc).unwrap()).unwrap()
        });
    }
}
