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

//! Optional block 40. It proposes tokens from the previous normalized
//! hidden row and the current embedding. Only the trunk samples tokens.
use super::{gdp, moe, mqa, placement, Context, Memory, NemoChonk, Weights, OP};
use crate::error::{Error, Result};
use crate::ops::{SampleOptions, Sampler};
use candle_core::{quantized::QMatMul, Device, Module, Result as CandleResult, Tensor};
use candle_nn::ops::rms_norm;

pub(super) struct Draft {
    pub(super) count: usize,
    embedding_norm: Tensor,
    hidden_norm: Tensor,
    projection: QMatMul,
    attn_norm: Tensor,
    attn: mqa::Mqa,
    ffn_norm: Tensor,
    dense: moe::Dense,
    pre: Tensor,
    routed: moe::Routed,
    head: Tensor,
}

#[derive(Clone, Default)]
pub(super) struct State {
    cache: mqa::State,
    last: Option<Tensor>,
}

impl State {
    pub(super) fn bytes(&self) -> u64 {
        self.cache.bytes() + if self.last.is_some() { placement::HIDDEN } else { 0 }
    }
}

impl Draft {
    pub(super) fn load(w: &mut Weights<'_>, count: usize) -> CandleResult<Self> {
        let mut norm = |name| w.tensor(&format!("blk.40.{name}.weight"))?.reshape(3072);
        Ok(Self {
            count,
            embedding_norm: norm("nextn.enorm")?,
            hidden_norm: norm("nextn.hnorm")?,
            attn_norm: norm("attn_norm")?,
            ffn_norm: norm("ffn_norm")?,
            pre: norm("ffn_pre_exp_norm")?,
            head: norm("nextn.shared_head_norm")?,
            projection: w.matrix("blk.40.nextn.eh_proj.weight", &[3072, 6144], w.device)?,
            attn: mqa::Mqa::load(w, 40)?,
            dense: moe::Dense::load(w, 40, true)?,
            routed: moe::Routed::load(w, 40, if w.device.is_vulkan() { w.device } else { &Device::Cpu })?,
        })
    }

    fn project(&self, emb: &Tensor, hidden: &Tensor) -> CandleResult<Tensor> {
        let e = rms_norm(emb, &self.embedding_norm, 1e-5)?;
        let h = rms_norm(hidden, &self.hidden_norm, 1e-5)?;
        self.projection.forward(&Tensor::cat(&[e, h], 1)?)
    }

    pub(super) fn catch_up(&self, state: &mut State, emb: &Tensor, hidden: &Tensor) -> CandleResult<()> {
        let n = emb.dim(0)?;
        let first = match &state.last {
            Some(row) => row.clone(),
            None => Tensor::zeros_like(&emb.narrow(0, 0, 1)?)?,
        };
        let prev = if n == 1 {
            first
        } else {
            Tensor::cat(&[first, hidden.narrow(0, 0, n - 1)?], 0)?
        };
        let x = self.project(emb, &prev)?;
        self.attn
            .append(&rms_norm(&x, &self.attn_norm, 1e-5)?, &mut state.cache)?;
        state.last = Some(hidden.narrow(0, n - 1, 1)?.force_contiguous()?);
        Ok(())
    }

    fn predict(&self, emb: &Tensor, hidden: &Tensor, cache: &mut mqa::State) -> CandleResult<Tensor> {
        let x = self.project(emb, hidden)?;
        let attn = self.attn.forward(&rms_norm(&x, &self.attn_norm, 1e-5)?, cache)?;
        let residual = (&x + attn)?;
        let shared = self.dense.forward(&rms_norm(&residual, &self.ffn_norm, 1e-5)?)?;
        let routed = self.routed.forward(&rms_norm(&x, &self.pre, 1e-5)?)?;
        rms_norm(&(residual + (shared + routed)?)?, &self.head, 1e-5)
    }
}

impl NemoChonk {
    fn embed(&self, ids: &[u32]) -> CandleResult<Tensor> {
        self.embedding
            .embedding(&Tensor::new(ids, &Device::Cpu)?)?
            .to_device(&self.device)
    }

    /// Each emitted token consumes exactly one target sample, including the
    /// first mismatch or the bonus after a complete match. The last emitted
    /// token is the pending anchor; it has not yet entered either cache.
    pub(crate) fn step(
        &self,
        ctx: &mut Context,
        history: &[u32],
        anchor: u32,
        opts: &SampleOptions,
        rng: &mut Sampler,
        drafts: usize,
    ) -> Result<Vec<u32>> {
        if ctx.states.len() != self.layers.len() || ctx.position >= self.context || anchor >= 262144 {
            return Err(Error::invalid(OP, "invalid token or context for decode"));
        }
        let count = drafts.min(self.context - ctx.position - 1);
        let Some(draft) = self.mtp.as_ref().filter(|_| count > 0 && ctx.draft.last.is_some()) else {
            let logits = self.prefill(ctx, &[anchor], || false)?.expect("uninterrupted step");
            let logits = crate::tensor::Tensor::from_candle(logits).map_err(|e| Error::invalid(OP, e))?;
            ctx.draft_count.saw(0, 0);
            return rng.sample(&logits, opts, &[history]);
        };
        let count = count.min(draft.count);
        let result = self.verify(ctx, draft, anchor, count, |row, accepted| {
            let mut previous = history.to_vec();
            previous.extend_from_slice(accepted);
            let logits = crate::tensor::Tensor::from_candle(row).map_err(|e| candle_core::Error::Msg(e.to_string()))?;
            rng.sample(&logits, opts, &[&previous])
                .map(|ids| ids[0])
                .map_err(|e| candle_core::Error::Msg(e.to_string()))
        });
        match &result {
            Ok(ids) => ctx.draft_count.saw(count, ids.len() - 1),
            Err(_) => ctx.states.clear(),
        }
        result.map_err(|e| Error::invalid(OP, e))
    }

    fn verify(
        &self,
        ctx: &mut Context,
        draft: &Draft,
        anchor: u32,
        count: usize,
        mut sample: impl FnMut(Tensor, &[u32]) -> CandleResult<u32>,
    ) -> CandleResult<Vec<u32>> {
        let mut inputs = vec![anchor];
        let mut hidden = ctx.draft.last.clone().expect("prefilled MTP context");
        for i in 0..count {
            let e = self.embed(&inputs[i..])?;
            hidden = draft.predict(&e, &hidden, &mut ctx.draft.cache)?;
            inputs.push(self.output.forward(&hidden)?.argmax(1)?.to_vec1::<u32>()?[0]);
        }
        let emb = self.embed(&inputs)?;
        let mut streams = emb.reshape(((), 1))?.repeat((1, 3))?;
        let mut saved = Vec::<gdp::Steps>::with_capacity(32);
        for (layer, state) in self.layers.iter().zip(&mut ctx.states) {
            streams = layer.forward(&streams, state, Some(&mut saved))?;
        }
        let target = self.head.apply(&streams)?;
        let logits = self.output.forward(&target)?.to_device(&Device::Cpu)?;
        let mut ids = Vec::with_capacity(inputs.len());
        for i in 0..inputs.len() {
            let id = sample(logits.get(i)?, &ids)?;
            ids.push(id);
            if inputs.get(i + 1) != Some(&id) {
                break;
            }
        }
        let keep = ids.len();
        let mut checkpoints = saved.into_iter();
        for state in &mut ctx.states {
            match state {
                Memory::Gdp(s) => *s = checkpoints.next().expect("GDP checkpoint").commit(keep)?,
                Memory::Mqa(s) => s.truncate(ctx.position + keep)?,
            }
        }
        // Only the anchor was proposed with a real target hidden row. Replace
        // subsequent speculative keys with their verified counterparts.
        ctx.draft.cache.truncate(ctx.position + 1)?;
        ctx.draft.last = Some(target.narrow(0, 0, 1)?.force_contiguous()?);
        if keep > 1 {
            draft.catch_up(
                &mut ctx.draft,
                &emb.narrow(0, 1, keep - 1)?,
                &target.narrow(0, 1, keep - 1)?,
            )?;
        }
        ctx.position += keep;
        Ok(ids)
    }
}
