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

impl Experts {
    /// Whether they are on a GPU.
    pub fn on_gpu(&self) -> bool {
        matches!(self, Experts::Stacked { on_cpu: false, .. })
    }

    /// The bytes of their quantized weights, stacked.
    pub fn bytes(&self) -> u64 {
        let of = |m: &QMatMul| match m {
            QMatMul::QTensor(q) => q.storage_size_in_bytes() as u64,
            QMatMul::Tensor(t) | QMatMul::TensorF16(t) => (t.elem_count() * t.dtype().size_in_bytes()) as u64,
        };
        match self {
            Experts::Split(_) => 0,
            Experts::Stacked { gate, up, down, .. } => of(gate) + of(up) + of(down),
        }
    }
}

/// The fewest tokens a call runs through the grouped expert GEMM on a GPU (candle-nn's `moe_gemm_gguf`, on f16 tensor
/// cores), with experts held on the CPU copied up for it where the CPU has no prompt kernel for them; fewer go through
/// a product per (token, expert).
pub const GROUPED_FROM: usize = 32;

/// The fewest tokens whose experts, held on the GPU, run through the grouped GEMM (MMQ, int8 tensor cores) rather than
/// a product per (token, expert): a batched step's (several contexts' drafts and checks). Measured on the 5070 Ti and
/// the 5060 Ti (plans/archive/Qwen4-Local.md S4): at a single context's 3 the product per pair is faster (a drafted step 167
/// tok/s against 150); from 6 MMQ is (four contexts stepped together 215 to 237 tok/s greedy, 198 to 229 sampled).
pub const MMQ_FROM: usize = 6;

/// The fewest tokens whose experts run grouped on Vulkan ([`vulkan_grouped_forward`]).
/// Small decode batches still use the indexed matrix-vector products.
#[cfg(feature = "vulkan")]
pub const VULKAN_GROUPED_FROM: usize = GROUPED_FROM;

/// The fewest tokens whose experts run grouped on Metal ([`metal_grouped_forward`]): each expert's weights read once for
/// the tokens that chose it, as tiles of a matrix product, rather than a product per (token, expert).
#[cfg(feature = "metal")]
pub const METAL_GROUPED_FROM: usize = 16;

/// Whether experts held on the CPU run a prompt's tokens there: where our candle fork has its expert-major kernel for
/// their dtypes, which reads each expert's rows once for its tokens and is faster than copying the experts up to the
/// GPU (plans/archive/Qwen4-Local.md S3).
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
    /// Whether the experts, held in RAM beside a GPU, are copied up to it for a prompt ([`Self::forward`]).
    pub fn copies_up(&self) -> bool {
        #[cfg(feature = "cuda")]
        if let (Experts::Stacked { gate, up, down, .. }, true) = (&self.experts, self.router.device().is_cuda()) {
            return !cpu_runs_prompts([gate, up, down]);
        }
        false
    }

    /// The layer's output for `x` `(T, d)`.
    pub fn forward(&self, x: &Tensor) -> Result<Tensor> {
        #[cfg(any(feature = "cuda", feature = "metal", feature = "vulkan"))]
        let rows = x.dim(0).op(OP, &[("x", x)])?;
        let routed = || -> Result<Tensor> {
            Ok(match &self.experts {
                #[cfg(feature = "cuda")]
                Experts::Stacked { gate, up, down, on_cpu }
                    if rows >= if *on_cpu { GROUPED_FROM } else { MMQ_FROM }
                        && x.device().is_cuda()
                        && !(*on_cpu && cpu_runs_prompts([gate, up, down])) =>
                {
                    let routes = self.route(x, &self.router)?;
                    grouped_forward([gate, up, down], *on_cpu, x, &routes)?
                }
                #[cfg(feature = "metal")]
                Experts::Stacked {
                    gate,
                    up,
                    down,
                    on_cpu: false,
                } if rows >= METAL_GROUPED_FROM && x.device().is_metal() => {
                    let routes = self.route(x, &self.router)?;
                    metal_grouped_forward([gate, up, down], x, &routes)?
                }
                #[cfg(feature = "vulkan")]
                Experts::Stacked {
                    gate,
                    up,
                    down,
                    on_cpu: false,
                } if rows >= VULKAN_GROUPED_FROM && x.device().is_vulkan() => {
                    let routes = self.route(x, &self.router)?;
                    let experts = self.router.dim(0).op(OP, &[("router", &self.router)])?;
                    vulkan_grouped_forward([gate, up, down], x, &routes, experts)?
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
                    let (host, routes) = if x.device().is_cuda() || x.device().is_vulkan() {
                        // Routed on the GPU, which holds the router (its f32 product on the host cost a decode step 50 us
                        // a layer on CUDA); then the input and its routes to the host in one copy.
                        self.routed_to_host(x)?
                    } else {
                        // One copy of the input to the host, routed there by the CPU's copy of the router.
                        let host = x.to_device(&Device::Cpu).op(OP, &[("x", x)])?;
                        let logits = match &self.router_host {
                            Some(router) => router.forward(&host)?,
                            None => self.logits(&host, &self.router)?,
                        };
                        let routes = self.top_k(&logits)?;
                        (host, routes)
                    };
                    let out = match experts {
                        Experts::Split(experts) => split_forward(experts, &host, &routes)?,
                        Experts::Stacked { gate, up, down, .. } => fused_cpu_forward([gate, up, down], &host, &routes)?,
                    };
                    out.to_device(&x.device()).op(OP, &[("routed", &out)])?
                }
            })
        };
        let (shared, routed) = if x.device().is_cpu() {
            // On the CPU the shared expert streams its weights (on candle's pool for its products) while the routing
            // and the routed experts run (on rayon's), rather than before them.
            let (shared, routed) = rayon::join(|| self.shared.forward(x), routed);
            (shared?, routed?)
        } else {
            // The shared expert first: on a GPU it is queued, and runs while experts on the CPU work.
            let shared = self.shared.forward(x)?;
            (shared, routed()?)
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

    /// `x` routed on its device, then it and its routes copied to the host together: `(x, routes)` on the CPU.
    fn routed_to_host(&self, x: &Tensor) -> Result<(Tensor, Routes)> {
        let routes = self.route(x, &self.router)?;
        let Some(xc) = x.as_candle() else {
            return Err(Error::op(
                OP,
                &[("x", x)],
                "routing on the device needs candle's tensors",
            ));
        };
        let fail = |e: candle_core::Error| Error::op(OP, &[("x", x)], e);
        let (_, d) = xc.dims2().map_err(fail)?;
        let k = self.top_k;
        let host = (|| {
            let ids = routes.ids.to_dtype(candle_core::DType::F32)?;
            candle_core::Tensor::cat(&[xc, &ids, &routes.weights], 1)?.to_device(&candle_core::Device::Cpu)
        })()
        .map_err(fail)?;
        let part = |from: usize, len: usize| host.narrow(1, from, len).and_then(|p| p.contiguous());
        let routes = Routes {
            ids: part(d, k)
                .and_then(|i| i.to_dtype(candle_core::DType::U32))
                .map_err(fail)?,
            weights: part(d + k, k).map_err(fail)?,
        };
        Ok((
            Tensor::from_candle(part(0, d).map_err(fail)?).op(OP, &[("x", x)])?,
            routes,
        ))
    }

    /// The router's logits for `x`, `router` `(experts, d)` on `x`'s device.
    fn logits(&self, x: &Tensor, router: &Tensor) -> Result<Tensor> {
        if let (true, Some(xc), Some(rc)) = (
            x.device().is_cpu() && router.device().is_cpu(),
            x.as_candle(),
            router.as_candle(),
        ) {
            if xc.dim(0).is_ok_and(|t| t < GROUPED_FROM) {
                return host_logits(xc, rc).op(OP, &[("x", x)]);
            }
        }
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

/// A decode step's router logits on the CPU, `(T, experts)` for `x` `(T, d)` and `router` `(experts, d)`: the router's rows
/// shared out over the pool. One row's product through the matmul runs on one thread, at a fraction of the memory's
/// speed for the router's 2 MB (f32, as stored).
fn host_logits(x: &candle_core::Tensor, router: &candle_core::Tensor) -> candle_core::Result<Tensor> {
    use rayon::prelude::*;
    let (t, d) = x.dims2()?;
    let (experts, rd) = router.dims2()?;
    if rd != d {
        candle_core::bail!("router {:?} for x {:?}", router.shape(), x.shape())
    }
    let xs = x.flatten_all()?.to_vec1::<f32>()?;
    let router = router.contiguous()?;
    let (storage, layout) = router.storage_and_layout();
    let candle_core::Storage::Cpu(cpu) = &*storage else {
        candle_core::bail!("the router is not on the CPU")
    };
    let w = &cpu.as_slice::<f32>()?[layout.start_offset()..layout.start_offset() + experts * d];
    let mut out = vec![0f32; t * experts];
    // A task a block of the router's rows, for every token.
    const ROWS: usize = 16;
    let mut by_row = vec![0f32; experts * t];
    by_row.par_chunks_mut(ROWS * t).enumerate().for_each(|(block, dst)| {
        for (i, dst) in dst.chunks_mut(t).enumerate() {
            let row = &w[(block * ROWS + i) * d..(block * ROWS + i + 1) * d];
            for (o, xr) in dst.iter_mut().zip(xs.chunks_exact(d)) {
                *o = dot(row, xr);
            }
        }
    });
    for (e, logits) in by_row.chunks_exact(t).enumerate() {
        for (ti, &v) in logits.iter().enumerate() {
            out[ti * experts + e] = v;
        }
    }
    Tensor::from_candle(candle_core::Tensor::from_vec(out, (t, experts), x.device())?)
        .map_err(|e| candle_core::Error::Msg(e.to_string()))
}

/// A dot product in eight running sums, which the compiler keeps in vector registers.
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut acc = [0f32; 8];
    let ((ac, ar), (bc, br)) = (a.as_chunks::<8>(), b.as_chunks::<8>());
    for (x, y) in ac.iter().zip(bc) {
        for i in 0..8 {
            acc[i] += x[i] * y[i];
        }
    }
    acc.iter().sum::<f32>() + ar.iter().zip(br).map(|(x, y)| x * y).sum::<f32>()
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

/// [`stacked_forward`] for many tokens on Metal: the (token, choice) pairs grouped by expert once, and each product run
/// over the groups (our candle fork's `QTensor::moe_grouped_forward`). [`stacked_forward`] where a dtype has no kernel.
#[cfg(feature = "metal")]
fn metal_grouped_forward([gate, up, down]: [&QMatMul; 3], x: &Tensor, routes: &Routes) -> Result<Tensor> {
    let fail = |e: candle_core::Error| Error::op(OP, &[("x", x)], e);
    let (QMatMul::QTensor(g), QMatMul::QTensor(u), QMatMul::QTensor(d)) = (gate, up, down) else {
        return stacked_forward([gate, up, down], x, routes);
    };
    let xc = on_candle(OP, x)?;
    let run = || -> candle_core::Result<Option<candle_core::Tensor>> {
        let groups = candle_core::quantized::QTensor::moe_groups(&routes.ids, g.shape().dim(0)?)?;
        let (Some(gx), Some(ux)) = (
            g.moe_grouped_forward(&xc, &groups)?,
            u.moe_grouped_forward(&xc, &groups)?,
        ) else {
            return Ok(None);
        };
        let h = candle_nn::fused::silu_mul(&gx, &ux)?;
        let (t, k, w) = h.dims3()?;
        let Some(y) = d.moe_grouped_forward(&h.reshape((t * k, w))?, &groups)? else {
            return Ok(None);
        };
        candle_nn::fused::weighted_sum(&y, &routes.weights).map(Some)
    };
    match run().map_err(fail)? {
        Some(out) => Tensor::from_candle(out).op(OP, &[("x", x)]),
        None => stacked_forward([gate, up, down], x, routes),
    }
}

/// [`stacked_forward`] for many tokens on a Vulkan GPU: each expert's rows read once for a tile of the pairs that chose
/// it. Group the router's choices once on the device for all three products. [`stacked_forward`] where a dtype
/// has no kernel.
#[cfg(feature = "vulkan")]
fn vulkan_grouped_forward(
    [gate, up, down]: [&QMatMul; 3],
    x: &Tensor,
    routes: &Routes,
    experts: usize,
) -> Result<Tensor> {
    let fail = |e: candle_core::Error| Error::op(OP, &[("x", x)], e);
    let (QMatMul::QTensor(g), QMatMul::QTensor(u), QMatMul::QTensor(d)) = (gate, up, down) else {
        return stacked_forward([gate, up, down], x, routes);
    };
    let xc = on_candle(OP, x)?;
    let run = || -> candle_core::Result<Option<candle_core::Tensor>> {
        // Top-k indexes the router. Each grouped product checks its expert count against that router.
        let Some(groups) = candle_core::quantized::QTensor::moe_tiles_from_topk(&routes.ids, experts)? else {
            return Ok(None);
        };
        let (Some(gx), Some(ux)) = (
            g.moe_mmq_forward_grouped(&xc, &groups)?,
            u.moe_mmq_forward_grouped(&xc, &groups)?,
        ) else {
            return Ok(None);
        };
        let h = candle_nn::fused::silu_mul(&gx, &ux)?;
        let (t, k, w) = h.dims3()?;
        let Some(y) = d.moe_mmq_forward_grouped(&h.reshape((t * k, w))?, &groups)? else {
            return Ok(None);
        };
        candle_nn::fused::weighted_sum(&y, &routes.weights).map(Some)
    };
    match run().map_err(fail)? {
        Some(out) => Tensor::from_candle(out).op(OP, &[("x", x)]),
        None => stacked_forward([gate, up, down], x, routes),
    }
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
    // MMQ, llama.cpp's int8 tensor-core GEMM for a prompt's experts, where the dtypes have it (our candle fork's
    // moe_mmq_forward): about 10 times the f16 grouped GEMM's speed on the 5070 Ti.
    if let Some(g) = gate.moe_mmq_forward(xc, &routes.ids).map_err(fail)? {
        let mmq = || -> candle_core::Result<Option<candle_core::Tensor>> {
            let Some(u) = up.moe_mmq_forward(xc, &routes.ids)? else {
                return Ok(None);
            };
            let h = candle_nn::fused::silu_mul(&g, &u)?;
            let (t, k, w) = h.dims3()?;
            let Some(y) = down.moe_mmq_forward(&h.reshape((t * k, w))?, &routes.ids)? else {
                return Ok(None);
            };
            candle_nn::fused::weighted_sum(&y, &routes.weights).map(Some)
        };
        if let Some(out) = mmq().map_err(fail)? {
            return Tensor::from_candle(out).op(OP, &[("x", x)]);
        }
    }
    // The f16 grouped GEMM reads Q8_0 and the K-quants alone: experts of another dtype (IQ1_M, which MMQ has no tile
    // loader for) go through the product per (token, choice), on the weights here.
    let gemm_reads = |q: &QTensor| {
        use candle_core::quantized::GgmlDType::*;
        matches!(q.dtype(), Q8_0 | Q2K | Q3K | Q4K | Q5K | Q6K)
    };
    if ![&gate, &up, &down].into_iter().all(|q| gemm_reads(q)) {
        let mats = [&gate, &up, &down].map(|q| QMatMul::from_arc(q.clone()).map_err(fail));
        let [g, u, d] = mats;
        return stacked_forward([&g?, &u?, &d?], x, routes);
    }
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
