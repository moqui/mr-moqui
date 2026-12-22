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

//! NemoChonk shares one KV head across all queries, with no rotary embedding.
//! The indexer retains a normalized key for every token. Past 2,048 visible
//! keys, each token chooses its own positions for all sixteen attention heads.

use super::Weights;
use candle_core::{quantized::QMatMul, DType, Device, Module, Result, Tensor};
use candle_nn::fused::{attention_gated_selected, kv_write, qsa_select};
use std::sync::Arc;

const HIDDEN: usize = 3072;
const HEADS: usize = 16;
const WIDTH: usize = 256;
const INDEX_HEADS: usize = 4;
const INDEX_WIDTH: usize = 128;
const PICKS: usize = 2048;
const CHUNK: usize = 256;

pub(super) struct Mqa {
    pub(super) single_rows: bool,
    q: QMatMul,
    k: QMatMul,
    v: QMatMul,
    output: QMatMul,
    index_q: QMatMul,
    index_k: QMatMul,
    index_proj: QMatMul,
    q_norm: Norm,
    k_norm: Norm,
}

struct Norm {
    weight: Tensor,
    bias: Tensor,
}

impl Norm {
    fn apply(&self, x: &Tensor) -> Result<Tensor> {
        candle_nn::ops::layer_norm(x, &self.weight, &self.bias, 1e-6)
    }
}

struct Cache {
    kv: Tensor,
    index: Tensor,
}

#[derive(Clone, Default)]
pub(super) struct State {
    cache: Option<Arc<Cache>>,
    len: usize,
}

impl State {
    pub(super) fn truncate(&mut self, end: usize) -> Result<()> {
        if end > self.len {
            candle_core::bail!("cannot extend MQA history by truncating it")
        }
        self.len = end;
        Ok(())
    }

    pub(super) fn bytes(&self) -> u64 {
        self.cache
            .as_ref()
            .map_or(0, |c| (c.kv.elem_count() + c.index.elem_count()) as u64 * 4)
    }

    /// In-place writes are safe only on a private cache. A branch gets its own
    /// buffers on first use, otherwise the pair grows geometrically together.
    fn reserve(&mut self, end: usize, dev: &Device) -> Result<&Cache> {
        let capacity = end.max(CHUNK).next_power_of_two();
        let reusable = self
            .cache
            .as_ref()
            .is_some_and(|c| Arc::strong_count(c) == 1 && c.index.dims()[0] >= end);
        if !reusable {
            let next = Cache {
                kv: Tensor::zeros((2, 1, capacity, WIDTH), DType::F32, dev)?,
                index: Tensor::zeros((capacity, INDEX_WIDTH), DType::F32, dev)?,
            };
            if let Some(old) = &self.cache {
                let copy = capacity.min(old.index.dim(0)?);
                next.kv.slice_set(&old.kv.narrow(2, 0, copy)?.contiguous()?, 2, 0)?;
                next.index.slice_set(&old.index.narrow(0, 0, copy)?, 0, 0)?;
            }
            self.cache = Some(Arc::new(next));
        }
        Ok(self.cache.as_deref().expect("reserved MQA cache"))
    }
}

impl Mqa {
    pub(super) fn load(w: &mut Weights<'_>, i: usize) -> Result<Self> {
        let mut norm = |which: &str, size: usize| -> Result<Norm> {
            let prefix = format!("blk.{i}.indexer.{which}_norm");
            Ok(Norm {
                weight: w.tensor(&format!("{prefix}.weight"))?.reshape(size)?,
                bias: w.tensor(&format!("{prefix}.bias"))?.reshape(size)?,
            })
        };
        let q_norm = norm("q", HIDDEN)?;
        let k_norm = norm("k", INDEX_WIDTH)?;
        let single_rows = w.single_rows;
        let mut linear = |name: &str, rows, cols| w.matrix(&format!("blk.{i}.{name}.weight"), &[rows, cols], w.device);
        Ok(Self {
            single_rows,
            q: linear("attn_q", HEADS * WIDTH, HIDDEN)?,
            k: linear("attn_k", WIDTH, HIDDEN)?,
            v: linear("attn_v", WIDTH, HIDDEN)?,
            output: linear("attn_output", HIDDEN, HEADS * WIDTH)?,
            index_q: linear("indexer.attn_q_b", INDEX_HEADS * INDEX_WIDTH, HIDDEN)?,
            index_k: linear("indexer.attn_k", INDEX_WIDTH, HIDDEN)?,
            index_proj: linear("indexer.proj", INDEX_HEADS, HIDDEN)?,
            q_norm,
            k_norm,
        })
    }

    // Prompt catch-up for the prediction block needs only the keys, values
    // and index entries. No queries, attention, experts or logits.
    pub(super) fn append(&self, x: &Tensor, state: &mut State) -> Result<()> {
        let (tokens, _) = x.dims2()?;
        if tokens == 0 {
            candle_core::bail!("MQA needs at least one token")
        }
        let start = state.len;
        let end = start + tokens;
        let cache = state.reserve(end, x.device())?;
        let k = self.k.forward(x)?.reshape((tokens, 1, WIDTH))?;
        let v = self.v.forward(x)?.reshape((tokens, 1, WIDTH))?;
        kv_write(&cache.kv, &k, &v, start)?;
        cache
            .index
            .slice_set(&self.k_norm.apply(&self.index_k.forward(x)?)?, 0, start)?;

        state.len = end;
        Ok(())
    }

    pub(super) fn forward(&self, x: &Tensor, state: &mut State) -> Result<Tensor> {
        let start = state.len;
        self.append(x, state)?;
        let end = state.len;
        let cache = state.cache.as_deref().expect("appended MQA rows");
        let q = self.q.forward(x)?.reshape((end - start, HEADS, WIDTH))?;
        let selection = if end > PICKS {
            let queries = self.index_q.forward(&self.q_norm.apply(x)?)?;
            let weights = self
                .index_proj
                .forward(x)?
                .affine(((INDEX_WIDTH * INDEX_HEADS) as f64).sqrt().recip(), 0.)?;
            Some(select(&queries, &weights, &cache.index.narrow(0, 0, end)?, start)?)
        } else {
            None
        };
        let context = attend(&q, &cache.kv, start, selection.as_ref())?;
        self.output.forward(&context)
    }
}

fn attend(q: &Tensor, kv: &Tensor, start: usize, selection: Option<&Tensor>) -> Result<Tensor> {
    // The fused kernel handles causal and indexed MQA. This model has no
    // output gate, so supply a constant whose sigmoid rounds to exactly one.
    let gate = Tensor::full(80f32, (q.dim(0)?, 2 * HEADS * WIDTH), q.device())?;
    attention_gated_selected(q, kv, &gate, start, (WIDTH as f32).sqrt().recip(), selection, 1)
}

/// Score each key with a signed mixture of rectified head dot products.
/// A block size of one in qsa_select masks future positions in each row and
/// picks individual tokens. Bound each four-head score tensor to 16 MiB.
fn select(q: &Tensor, weights: &Tensor, keys: &Tensor, start: usize) -> Result<Tensor> {
    let tokens = q.dim(0)?;
    let seen = keys.dim(0)?;
    let chunk = (4 * 1024 * 1024 / (INDEX_HEADS * seen)).clamp(1, CHUNK);
    let mut parts = Vec::with_capacity(tokens.div_ceil(chunk));
    for offset in (0..tokens).step_by(chunk) {
        let count = chunk.min(tokens - offset);
        let query = q
            .narrow(0, offset, count)?
            .reshape((count * INDEX_HEADS, INDEX_WIDTH))?;
        let w = weights.narrow(0, offset, count)?.reshape((count, INDEX_HEADS, 1))?;
        let scores = query
            .matmul(&keys.t()?)?
            .relu()?
            .reshape((count, INDEX_HEADS, seen))?
            .broadcast_mul(&w)?
            .sum(1)?;
        // At large contexts the radix selector's bitmaps exceed GPU shared
        // memory. Only transfer the reduced scores and the resulting indices.
        let positions = if seen > 65536 {
            qsa_select(&scores.to_device(&Device::Cpu)?, start + offset, 1, PICKS)?.to_device(q.device())?
        } else {
            qsa_select(&scores, start + offset, 1, PICKS)?
        };
        parts.push(positions);
    }
    Tensor::cat(&parts, 0)
}

#[cfg(test)]
#[path = "mqa_tests.rs"]
mod tests;
