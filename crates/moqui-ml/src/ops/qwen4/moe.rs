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

//! Qwen4's mixture of experts: 256 routed experts, 8 per token, and one shared expert, each a SwiGLU feed-forward of
//! width 512.
//!
//! As llama.cpp's `build_layer_ffn` and `build_moe_ffn` compute it for `qwen4exp`: the router's logits go through a
//! softmax over all experts, the top 8 are kept and their weights renormalized to sum to 1 (no further scale); each
//! chosen expert gives `down(silu(gate(x)) * up(x))`, summed by those weights; the shared expert's output is scaled by
//! `sigmoid(x · w)` with its own gate vector and added.
//!
//! The routed experts are held one of two ways ([`Experts`]): each its own dense or quantized weight on the CPU, run on
//! the rows of the tokens that chose it (the tests' small experts); or the GGUF's three stacked `(256, out, in)`
//! tensors, run by candle's `indexed_moe_forward` for every (token, choice) at once, on a GPU or (in our candle fork)
//! on the CPU. The router, the shared
//! expert and the result stay on the device of the layer's input; experts on the CPU take a host copy of the input (a
//! row of 2048 values per token) and give their sum back.

use candle_core::quantized::QMatMul;

use crate::error::{Error, OpContext, Result};
use crate::ops::linear::Linear;
use crate::tensor::{Device, Tensor};

use super::{fused, on_candle};

const OP: &str = "qwen4.moe";

/// One SwiGLU feed-forward.
#[derive(Debug, Clone)]
pub struct Expert {
    /// `(width, d)` each.
    pub gate: Linear,
    pub up: Linear,
    /// `(d, width)`.
    pub down: Linear,
}

impl Expert {
    /// `down(silu(gate(x)) * up(x))` for `x` `(n, d)`.
    pub fn forward(&self, x: &Tensor) -> Result<Tensor> {
        let g = self.gate.forward(x)?;
        let u = self.up.forward(x)?;
        let operands = [("gate", &g), ("up", &u)];
        let h = fused(
            OP,
            &operands,
            candle_nn::fused::silu_mul(&on_candle(OP, &g)?, &on_candle(OP, &u)?),
        )?;
        self.down.forward(&h)
    }
}

/// Where and how the routed experts are held.
#[derive(Debug, Clone)]
pub enum Experts {
    /// Each expert its own weights, on the CPU.
    Split(Vec<Expert>),
    /// The `(experts, out, in)` tensors whole, for candle's indexed matmul, on a GPU or on the CPU.
    Stacked {
        gate: QMatMul,
        up: QMatMul,
        down: QMatMul,
        on_cpu: bool,
    },
}

/// The fewest tokens a call runs through the grouped expert GEMM on a GPU (candle-nn's `moe_gemm_gguf`, on f16 tensor
/// cores), with experts held on the CPU copied up for it where the CPU has no prompt kernel for them; fewer go through
/// a product per (token, expert).
pub const GROUPED_FROM: usize = 32;

/// Whether experts held on the CPU run a prompt's tokens there: where our candle fork has its expert-major kernel for
/// their dtypes, which reads each expert's rows once for its tokens and is faster than copying the experts up to the
/// GPU (plans/Qwen4-Local.md S3).
#[cfg(feature = "cuda")]
fn cpu_runs_prompts(mats: [&QMatMul; 3]) -> bool {
    let [QMatMul::QTensor(gate), QMatMul::QTensor(up), QMatMul::QTensor(down)] = mats else {
        return false;
    };
    candle_core::quantized::QTensor::moe_swiglu_cpu_prompt_kernel(gate.dtype(), up.dtype(), down.dtype())
}

/// The layer's weights.
#[derive(Debug, Clone)]
pub struct Moe {
    /// `(experts, d)`, on the device of the layer's input.
    pub router: Tensor,
    /// A copy on the CPU, for experts held there: a decode step routes on the host's copy of its input, by the
    /// engine's few-rows linear path.
    pub router_host: Option<Linear>,
    pub experts: Experts,
    pub top_k: usize,
    pub shared: Expert,
    /// The shared expert's gate vector, `(d,)`.
    pub shared_gate: Tensor,
}

/// The experts each token chose, `(T, top_k)` u32, and their weights, `(T, top_k)`, on the device that routed.
struct Routes {
    ids: candle_core::Tensor,
    weights: candle_core::Tensor,
}

impl Moe {
    /// The layer's output for `x` `(T, d)`.
    pub fn forward(&self, x: &Tensor) -> Result<Tensor> {
        // The shared expert first: on a GPU it is queued, and runs while experts on the CPU work.
        let shared = self.shared.forward(x)?;
        #[cfg(feature = "cuda")]
        let rows = x.dim(0).op(OP, &[("x", x)])?;
        let routed = match &self.experts {
            #[cfg(feature = "cuda")]
            Experts::Stacked { gate, up, down, on_cpu }
                if rows >= GROUPED_FROM && x.device().is_cuda() && !(*on_cpu && cpu_runs_prompts([gate, up, down])) =>
            {
                let routes = self.route(x, &self.router)?;
                grouped_forward([gate, up, down], *on_cpu, x, &routes)?
            }
            Experts::Stacked {
                gate,
                up,
                down,
                on_cpu: false,
            } => {
                // Routed on the GPU too, so the step does not wait on the host here.
                let routes = self.route(x, &self.router)?;
                stacked_forward([gate, up, down], x, &routes)?
            }
            experts => {
                // One copy of the input to the host, routed there by the CPU's copy of the router.
                let host = x.to_device(&Device::Cpu).op(OP, &[("x", x)])?;
                let logits = match &self.router_host {
                    Some(router) => router.forward(&host)?,
                    None => self.logits(&host, &self.router)?,
                };
                let routes = self.top_k(&logits)?;
                let out = match experts {
                    Experts::Split(experts) => split_forward(experts, &host, &routes)?,
                    Experts::Stacked { gate, up, down, .. } => fused_cpu_forward([gate, up, down], &host, &routes)?,
                };
                out.to_device(&x.device()).op(OP, &[("routed", &out)])?
            }
        };
        // routed + shared * sigmoid(x . shared_gate), in one pass.
        let operands = [("x", x), ("routed", &routed), ("shared", &shared)];
        let (r, s, xc, v) = (
            on_candle(OP, &routed)?,
            on_candle(OP, &shared)?,
            on_candle(OP, x)?,
            on_candle(OP, &self.shared_gate)?,
        );
        fused(OP, &operands, candle_nn::fused::add_gated(&r, &s, &xc, &v))
    }

    /// The router's logits for `x`, `router` `(experts, d)` on `x`'s device.
    fn logits(&self, x: &Tensor, router: &Tensor) -> Result<Tensor> {
        x.matmul(&router.t().op(OP, &[("router", router)])?).op(OP, &[("x", x)])
    }

    /// The softmax of `router` over `x` (on the router's device): see [`Self::top_k`].
    fn route(&self, x: &Tensor, router: &Tensor) -> Result<Routes> {
        self.top_k(&self.logits(x, router)?)
    }

    /// The router's top `top_k` per token and their softmax among themselves, which is the full softmax renormalized
    /// over them (candle_nn::fused::topk_softmax, one launch).
    fn top_k(&self, logits: &Tensor) -> Result<Routes> {
        let (ids, weights) = candle_nn::fused::topk_softmax(&on_candle(OP, logits)?, self.top_k)
            .map_err(|e| Error::op(OP, &[("logits", logits)], e))?;
        Ok(Routes { ids, weights })
    }
}

/// Each chosen expert once, on the rows of the tokens that chose it, summed by their weights: `(T, d)` on the CPU.
fn split_forward(experts: &[Expert], x: &Tensor, routes: &Routes) -> Result<Tensor> {
    let fail = |e: candle_core::Error| Error::op(OP, &[("x", x)], e);
    let ids = routes.ids.to_vec2::<u32>().map_err(fail)?;
    let weights = routes.weights.to_vec2::<f32>().map_err(fail)?;
    let mut by_expert: Vec<Vec<(u32, f32)>> = vec![Vec::new(); experts.len()];
    for (token, (es, ws)) in ids.iter().zip(&weights).enumerate() {
        for (&e, &w) in es.iter().zip(ws) {
            let Some(rows) = by_expert.get_mut(e as usize) else {
                return Err(Error::op(OP, &[("x", x)], format!("expert {e} out of range")));
            };
            rows.push((token as u32, w));
        }
    }
    let mut out = x.zeros_like().op(OP, &[("x", x)])?;
    for (e, rows) in by_expert.iter().enumerate().filter(|(_, rows)| !rows.is_empty()) {
        let tokens: Vec<u32> = rows.iter().map(|&(token, _)| token).collect();
        let ws: Vec<f32> = rows.iter().map(|&(_, w)| w).collect();
        let index = Tensor::from_vec(tokens, rows.len(), &Device::Cpu).op(OP, &[])?;
        let xe = x.index_select(&index, 0).op(OP, &[("x", x)])?;
        let ye = experts[e].forward(&xe)?;
        out = (|| {
            let w = Tensor::from_vec(ws, (rows.len(), 1), &Device::Cpu)?;
            let contribution = ye.broadcast_mul(&w)?;
            let (n, d) = contribution.dims2()?;
            let at = index.unsqueeze(1)?.broadcast_as((n, d))?.contiguous()?;
            out.scatter_add(&at, &contribution, 0)
        })()
        .op(OP, &[("expert", &ye)])?;
    }
    Ok(out)
}

/// Every (token, choice) through the stacked experts, on the device of `x` and of the routes: `(T, d)`.
fn stacked_forward([gate, up, down]: [&QMatMul; 3], x: &Tensor, routes: &Routes) -> Result<Tensor> {
    let fail = |e: candle_core::Error| Error::op(OP, &[("x", x)], e);
    let Some(xc) = x.as_candle() else {
        return Err(Error::op(OP, &[("x", x)], "stacked experts need candle's tensors"));
    };
    let x3 = xc.unsqueeze(1).and_then(|x| x.contiguous()).map_err(fail)?;
    let g = gate.indexed_moe_forward(&x3, &routes.ids).map_err(fail)?;
    let u = up.indexed_moe_forward(&x3, &routes.ids).map_err(fail)?;
    let h = candle_nn::fused::silu_mul(&g, &u).map_err(fail)?;
    let y = down.indexed_moe_forward(&h, &routes.ids).map_err(fail)?;
    let out = candle_nn::fused::weighted_sum(&y, &routes.weights).map_err(fail)?;
    Tensor::from_candle(out).op(OP, &[("x", x)])
}

/// The experts held stacked on the CPU, run by our candle fork's fused SwiGLU mixture: gate, up, SwiGLU, down and the
/// weighted sum over plain buffers, each input row quantized once per projection.
fn fused_cpu_forward([gate, up, down]: [&QMatMul; 3], x: &Tensor, routes: &Routes) -> Result<Tensor> {
    let fail = |e: candle_core::Error| Error::op(OP, &[("x", x)], e);
    let (QMatMul::QTensor(gate), QMatMul::QTensor(up), QMatMul::QTensor(down)) = (gate, up, down) else {
        return stacked_forward([gate, up, down], x, routes);
    };
    let Some(xc) = x.as_candle() else {
        return Err(Error::op(OP, &[("x", x)], "stacked experts need candle's tensors"));
    };
    let out = candle_core::quantized::QTensor::moe_swiglu_cpu(gate, up, down, xc, &routes.ids, &routes.weights)
        .map_err(fail)?;
    Tensor::from_candle(out).op(OP, &[("x", x)])
}

/// Every (token, choice) through candle-nn's grouped expert GEMM on the input's GPU: each expert's rows read once for
/// all the tokens that chose it, on f16 tensor cores. Experts held on the CPU (`on_cpu`) are copied up for the call
/// and dropped after it, as llama.cpp does for a prompt's batch.
#[cfg(feature = "cuda")]
fn grouped_forward([gate, up, down]: [&QMatMul; 3], on_cpu: bool, x: &Tensor, routes: &Routes) -> Result<Tensor> {
    use candle_core::quantized::{QStorage, QTensor};
    use std::sync::Arc;
    let fail = |e: candle_core::Error| Error::op(OP, &[("x", x)], e);
    let Some(xc) = x.as_candle() else {
        return Err(Error::op(OP, &[("x", x)], "grouped experts need candle's tensors"));
    };
    let device = xc.device();
    let weights = |q: &QMatMul| -> Result<Arc<QTensor>> {
        let QMatMul::QTensor(q) = q else {
            return Err(Error::op(OP, &[("x", x)], "grouped experts need quantized weights"));
        };
        if !on_cpu {
            return Ok(q.clone());
        }
        let data = q.data().map_err(fail)?;
        let storage = QStorage::from_data(data, device, q.dtype()).map_err(fail)?;
        Ok(Arc::new(QTensor::new(storage, q.shape().clone()).map_err(fail)?))
    };
    let (gate, up, down) = (weights(gate)?, weights(up)?, weights(down)?);
    let (t, top_k) = routes.ids.dims2().map_err(fail)?;
    let (expert_ids, sorted) = routes
        .ids
        .flatten_all()
        .and_then(|i| i.sort_last_dim(true))
        .map_err(fail)?;
    let topk_weights = routes.weights.contiguous().map_err(fail)?;
    let half = candle_core::DType::F16;
    let gemm = |input: &candle_core::Tensor, w: &QTensor, wts: &Option<candle_core::Tensor>| {
        candle_nn::moe::moe_gemm_gguf(input, w, wts, &sorted, &expert_ids, top_k, true, half).map_err(fail)
    };
    let g = gemm(xc, &gate, &None)?;
    let u = gemm(xc, &up, &None)?;
    let h = candle_nn::fused::silu_mul(&g, &u).map_err(fail)?;
    let y = gemm(&h, &down, &Some(topk_weights))?;
    let (_, d) = y.dims2().map_err(fail)?;
    let out = y.reshape((t, top_k, d)).and_then(|y| y.sum(1)).map_err(fail)?;
    Tensor::from_candle(out).op(OP, &[("x", x)])
}

#[cfg(test)]
#[path = "moe_tests.rs"]
mod tests;
