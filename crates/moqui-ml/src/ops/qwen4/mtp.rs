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

//! Qwen4's multi-token prediction (MTP) block, the GGUF's last `blk`, and greedy drafting with it, as llama.cpp's
//! `graph_mtp` (`src/models/qwen4exp.cpp`) and its `draft-mtp` speculative decoding run it.
//!
//! The block reads pairs: for position `q`, the main model's residual after its last layer at `q - 1` (`(hc, d)`,
//! zeros before the first token) and the token at `q`. Each residual is RMS-normalized whole (over `hc * d`, `hnorm`),
//! the token's embedding on its own (`enorm`); each stream joins the two (`[embedding ; stream]`) and `eh_proj` takes
//! that to `d`. A full-attention layer with its own experts follows, with its own cache at the main model's positions,
//! then the block's own final mixer (`nextn.hc_head_*`) and the main output head: the logits guess the token at
//! `q + 1`. Its residual stands in for the main model's to draft one more.
//!
//! A step of greedy decoding ([`Qwen4::generate_mtp`]):
//! 1. the block reads the pairs the main model has confirmed since the last step, ending with the last sampled
//!    token, and drafts from the last; further drafts chain its own residual;
//! 2. the main model checks the sampled token and the drafts in one call ([`Qwen4::forward_checked`]);
//! 3. the drafts that match its choice are kept, with its choice after them, and both models' states step back to the
//!    kept tokens ([`Qwen4::rollback`]; the block's cache drops its drafts' rows).

use super::hyper::{combine, HyperConnection};
use super::model::{Layer, Mixer, Qwen4};
use super::AttentionState;
use crate::error::{Error, OpContext, Result};
use crate::ops::linear::Linear;
use crate::tensor::{nn, DType, Tensor};

const OP: &str = "qwen4.mtp";

/// The block's weights: a decoder layer (full attention and experts) and the parts around it.
#[derive(Debug, Clone)]
pub struct Mtp {
    pub layer: Layer,
    /// `(d, 2 * d)`: the embedding and a stream of the residual, joined, to the layer's residual stream.
    pub eh_proj: Linear,
    /// `(d,)`: the token embedding's norm.
    pub enorm: Tensor,
    /// `(hc * d,)`: the main model's residual's norm, over all its streams.
    pub hnorm: Tensor,
    /// The block's final mixer before the output head.
    pub head_hc: HyperConnection,
    pub eps: f64,
}

/// The block's state: its attention cache, at the main model's positions.
#[derive(Debug, Clone)]
pub struct MtpState {
    pub attn: AttentionState,
}

/// What [`Qwen4::generate_mtp`] did.
#[derive(Debug, Clone, Copy, Default)]
pub struct DraftStats {
    /// Main model checks.
    pub steps: usize,
    pub drafted: usize,
    pub accepted: usize,
}

impl Qwen4 {
    fn mtp_block(&self) -> Result<&Mtp> {
        self.mtp
            .as_ref()
            .ok_or_else(|| Error::op(OP, &[], "the model was loaded without its MTP block"))
    }

    /// The block's state before any token, for at most `max_len` positions.
    pub fn mtp_state(&self, max_len: usize) -> Result<MtpState> {
        let mtp = self.mtp_block()?;
        let Mixer::Full(attn) = &mtp.layer.mixer else {
            return Err(Error::op(OP, &[], "the MTP layer is not full attention"));
        };
        Ok(MtpState {
            attn: attn.state(max_len, &mtp.layer.device, self.kv_cache)?,
        })
    }

    /// The block over pairs at the next positions of its cache: `h` `(T, hc, d)` the main model's residuals of the
    /// tokens before `tokens`. Gives its residual `(T, hc, d)` and the logits of the last pair `(1, vocab)`.
    pub fn mtp_forward(&self, h: &Tensor, tokens: &[u32], state: &mut MtpState) -> Result<(Tensor, Tensor)> {
        let mtp = self.mtp_block()?;
        let (t, hc, d) = h.dims3().op(OP, &[("h", h)])?;
        if t != tokens.len() || t == 0 {
            return Err(Error::op(
                OP,
                &[("h", h)],
                format!("{t} residuals for {} tokens", tokens.len()),
            ));
        }
        let eps = mtp.eps as f32;
        let ids: Vec<u64> = tokens.iter().map(|&t| t as u64).collect();
        let emb = self.embed.gather(&ids, &mtp.layer.device)?;
        let mut res = (|| -> crate::tensor::Result<Tensor> {
            let hn = nn::rms_norm(&h.reshape((t, hc * d))?, &mtp.hnorm, eps)?.reshape((t, hc, d))?;
            let en = nn::rms_norm(&emb, &mtp.enorm, eps)?
                .unsqueeze(1)?
                .broadcast_as((t, hc, d))?
                .contiguous()?;
            Tensor::cat(&[&en, &hn], 2)?.reshape((t * hc, 2 * d))
        })()
        .op(OP, &[("h", h), ("embed", &emb)])
        .and_then(|eh| mtp.eh_proj.forward(&eh))
        .and_then(|r| r.reshape((t, hc, d)).op(OP, &[("eh_proj", &r)]))?;
        let layer = &mtp.layer;
        let mix = layer.mixer_hc.mix(&res)?;
        let Mixer::Full(attn) = &layer.mixer else {
            return Err(Error::op(OP, &[], "the MTP layer is not full attention"));
        };
        let out = attn.forward(&mix.mixed, &mut state.attn)?;
        res = combine(&res, &out, injection(&mix.inject)?)?;
        let mix = layer.ffn_hc.mix(&res)?;
        let out = layer.moe.forward(&mix.mixed)?;
        res = combine(&res, &out, injection(&mix.inject)?)?;
        let last = res.narrow(0, t - 1, 1).op(OP, &[("res", &res)])?;
        let mixed = mtp.head_hc.mix(&last)?.mixed;
        let logits = self.output.forward(&mixed)?;
        Ok((res, logits))
    }

    /// Greedy decoding of `n` tokens after `prompt`, drafting `drafts` tokens a step with the MTP block, for contexts
    /// of at most `max_len`. Gives the tokens and what the drafting did.
    pub fn generate_mtp(
        &self,
        prompt: &[u32],
        n: usize,
        drafts: usize,
        max_len: usize,
    ) -> Result<(Vec<u32>, DraftStats)> {
        if prompt.is_empty() || drafts == 0 {
            return Err(Error::op(OP, &[], "a prompt and at least one draft a step"));
        }
        let mut state = self.state(max_len)?;
        let mut mtp = self.mtp_state(max_len)?;
        let (hc, d) = (self.hc, self.d);
        let device = &self.mtp_block()?.layer.device;
        // The prompt, a piece at a time, the block reading each piece's pairs after it.
        let chunk = if self.prefill_chunk == 0 {
            prompt.len()
        } else {
            self.prefill_chunk
        };
        let mut prev = Tensor::zeros((1, hc, d), DType::F32, device).op(OP, &[])?;
        let mut logits = Vec::new();
        for piece in prompt.chunks(chunk) {
            let (h, l) = self.forward_hidden(piece, &mut state)?;
            let t = piece.len();
            let pairs = (|| Tensor::cat(&[&prev, &h.narrow(0, 0, t - 1)?], 0))().op(OP, &[("h", &h)])?;
            self.mtp_forward(&pairs, piece, &mut mtp)?;
            prev = h.narrow(0, t - 1, 1).op(OP, &[("h", &h)])?;
            logits = l;
        }
        let first = argmax(&logits);
        let mut out = vec![first];
        let mut stats = DraftStats::default();
        // The pairs the block has yet to read: the main model's residuals and the tokens after them.
        let (mut pend_h, mut pend_t) = (prev, vec![first]);
        while out.len() < n {
            // 1. Drafts: the confirmed pairs, then a chain of the block's own residual.
            let (res, l) = self.mtp_forward(&pend_h, &pend_t, &mut mtp)?;
            // The chained drafts' rows go: the cache's length and the indexer's state back to the confirmed pairs'.
            let confirmed = mtp.attn.len;
            let confirmed_index = mtp.attn.index.clone();
            let mut drafted = vec![argmax_rows(&l)?[0]];
            let mut last = res.narrow(0, pend_t.len() - 1, 1).op(OP, &[("res", &res)])?;
            while drafted.len() < drafts {
                let (res, l) = self.mtp_forward(&last, &drafted[drafted.len() - 1..], &mut mtp)?;
                drafted.push(argmax_rows(&l)?[0]);
                last = res;
            }
            mtp.attn.len = confirmed;
            mtp.attn.index = confirmed_index;
            // 2. The check: the last token and the drafts.
            let mut batch = vec![*out.last().expect("a token")];
            batch.extend_from_slice(&drafted);
            let (h, l) = self.forward_checked(&batch, &mut state)?;
            let chosen = argmax_rows(&l)?;
            // 3. The drafts the main model agrees with, and its choice after them.
            let kept = drafted.iter().zip(&chosen).take_while(|(a, b)| a == b).count();
            self.rollback(&mut state, kept + 1)?;
            out.extend_from_slice(&drafted[..kept]);
            out.push(chosen[kept]);
            stats.steps += 1;
            stats.drafted += drafted.len();
            stats.accepted += kept;
            pend_h = h.narrow(0, 0, kept + 1).op(OP, &[("h", &h)])?;
            pend_t = drafted[..kept].to_vec();
            pend_t.push(chosen[kept]);
        }
        out.truncate(n);
        Ok((out, stats))
    }
}

fn injection(inject: &Option<Tensor>) -> Result<&Tensor> {
    inject
        .as_ref()
        .ok_or_else(|| Error::op(OP, &[], "the MTP layer's mix has no injection weights"))
}

/// The index of the largest of `logits`.
fn argmax(logits: &[f32]) -> u32 {
    let mut best = 0;
    for (i, v) in logits.iter().enumerate() {
        if *v > logits[best] {
            best = i;
        }
    }
    best as u32
}

/// Each row's largest logit's index, on the logits' device.
fn argmax_rows(logits: &Tensor) -> Result<Vec<u32>> {
    let c = logits
        .as_candle()
        .ok_or_else(|| Error::op(OP, &[("logits", logits)], "needs candle's tensors"))?;
    (|| c.argmax(candle_core::D::Minus1)?.to_vec1::<u32>())().map_err(|e| Error::op(OP, &[("logits", logits)], e))
}
