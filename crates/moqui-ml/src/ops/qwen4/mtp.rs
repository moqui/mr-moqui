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
//! A step of decoding ([`Qwen4::generate`]):
//! 1. the block reads the pairs the main model has confirmed since the last step, ending with the last sampled
//!    token, and drafts from the last; further drafts chain its own residual;
//! 2. the main model checks the sampled token and the drafts in one call ([`Qwen4::forward_checked`]);
//! 3. greedily, the drafts that match its choice are kept, with its choice after them; sampling, each draft is kept
//!    with the chance speculative sampling gives it (the main model's probability over the block's, at most 1), the
//!    first one not kept is replaced by a draw from what the main model has over the block, and when all are kept one
//!    more is drawn from the main model. Both models' states step back to the kept tokens ([`Qwen4::rollback`]; the
//!    block's cache drops its drafts' rows).

use super::hyper::{combine, HyperConnection};
use super::model::{Layer, Mixer, Qwen4};
use super::AttentionState;
use crate::error::{Error, OpContext, Result};
use crate::ops::linear::Linear;
use crate::ops::sample::{draw_sparse, sparse_probabilities, speculate, SampleOptions, Sampler};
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

/// How [`Qwen4::generate`] picks each token.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GenerateOptions {
    pub sample: SampleOptions,
    /// Tokens the MTP block drafts a step (0 for none, as without the block).
    pub mtp_drafts: usize,
    pub seed: u64,
}

/// What [`Qwen4::generate`] did.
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
    /// of at most `max_len` ([`Self::generate`] at temperature 0).
    pub fn generate_mtp(
        &self,
        prompt: &[u32],
        n: usize,
        drafts: usize,
        max_len: usize,
    ) -> Result<(Vec<u32>, DraftStats)> {
        let opts = GenerateOptions {
            sample: SampleOptions {
                temperature: 0.0,
                ..SampleOptions::default()
            },
            mtp_drafts: drafts,
            seed: 0,
        };
        self.generate(prompt, n, &opts, max_len)
    }

    /// `n` tokens after `prompt`, for contexts of at most `max_len`: sampled with `opts.sample` (greedy at temperature
    /// 0), the penalties over the tokens generated so far (vLLM's presence penalty), from a generator seeded by
    /// `opts.seed`. With `opts.mtp_drafts` and the MTP block loaded, the block drafts that many a step and the main
    /// model checks them in one call: greedily, a draft is kept while it is the main model's choice; sampling, by
    /// speculative sampling ([`crate::ops::sample::speculate`]), so the tokens follow the main model's distribution.
    pub fn generate(
        &self,
        prompt: &[u32],
        n: usize,
        opts: &GenerateOptions,
        max_len: usize,
    ) -> Result<(Vec<u32>, DraftStats)> {
        if prompt.is_empty() {
            return Err(Error::op(OP, &[], "an empty prompt"));
        }
        let greedy = opts.sample.temperature == 0.0;
        let mut rng = Sampler::new(opts.seed);
        let mut out: Vec<u32> = Vec::with_capacity(n);
        // A distribution over the next token after the tokens generated and `extra` (drafts not yet kept).
        let dist = |logits: &[f32], out: &[u32], extra: &[u32]| -> Result<Vec<(u32, f32)>> {
            let mut previous = out.to_vec();
            previous.extend_from_slice(extra);
            sparse_probabilities(logits, &opts.sample, &previous).map_err(|m| Error::op(OP, &[], m))
        };
        let mut stats = DraftStats::default();
        let drafts = if self.mtp.is_some() { opts.mtp_drafts } else { 0 };
        if drafts == 0 {
            let mut state = self.state(max_len)?;
            let mut logits = self.forward(prompt, &mut state)?;
            while out.len() < n {
                let next = if greedy {
                    argmax(&logits)
                } else {
                    draw_sparse(&dist(&logits, &out, &[])?, rng.next_f64())
                };
                out.push(next);
                if out.len() < n {
                    logits = self.forward(&[next], &mut state)?;
                }
            }
            return Ok((out, stats));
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
        let first = if greedy {
            argmax(&logits)
        } else {
            draw_sparse(&dist(&logits, &out, &[])?, rng.next_f64())
        };
        out.push(first);
        // The pairs the block has yet to read: the main model's residuals and the tokens after them.
        let (mut pend_h, mut pend_t) = (prev, vec![first]);
        while out.len() < n {
            // 1. Drafts: the confirmed pairs, then a chain of the block's own residual; sampling, each drawn from the
            //    block's distribution, kept for the check.
            let (res, l) = self.mtp_forward(&pend_h, &pend_t, &mut mtp)?;
            // The chained drafts' rows go: the cache's length and the indexer's state back to the confirmed pairs'.
            let confirmed = mtp.attn.len;
            let confirmed_index = mtp.attn.index.clone();
            let mut drafted: Vec<u32> = Vec::with_capacity(drafts);
            let mut qs: Vec<Vec<(u32, f32)>> = Vec::with_capacity(drafts);
            let mut last = res.narrow(0, pend_t.len() - 1, 1).op(OP, &[("res", &res)])?;
            let mut l = l;
            loop {
                if greedy {
                    drafted.push(argmax_rows(&l)?[0]);
                } else {
                    let q = dist(&row(&l, 0)?, &out, &drafted)?;
                    drafted.push(draw_sparse(&q, rng.next_f64()));
                    qs.push(q);
                }
                if drafted.len() == drafts {
                    break;
                }
                let (res, next) = self.mtp_forward(&last, &drafted[drafted.len() - 1..], &mut mtp)?;
                last = res;
                l = next;
            }
            mtp.attn.len = confirmed;
            mtp.attn.index = confirmed_index;
            // 2. The check: the last token and the drafts.
            let mut batch = vec![*out.last().expect("a token")];
            batch.extend_from_slice(&drafted);
            let (h, l) = self.forward_checked(&batch, &mut state)?;
            // 3. The drafts kept, and the main model's token after them.
            let (kept, after) = if greedy {
                let chosen = argmax_rows(&l)?;
                let kept = drafted.iter().zip(&chosen).take_while(|(a, b)| a == b).count();
                (kept, chosen[kept])
            } else {
                let mut kept = 0;
                let mut after = None;
                for i in 0..drafts {
                    let p = dist(&row(&l, i)?, &out, &drafted[..i])?;
                    let (u, v) = (rng.next_f64(), rng.next_f64());
                    match speculate(&p, &qs[i], drafted[i], u, v) {
                        None => kept += 1,
                        Some(t) => {
                            after = Some(t);
                            break;
                        }
                    }
                }
                let after = match after {
                    Some(t) => t,
                    None => draw_sparse(&dist(&row(&l, drafts)?, &out, &drafted)?, rng.next_f64()),
                };
                (kept, after)
            };
            self.rollback(&mut state, kept + 1)?;
            out.extend_from_slice(&drafted[..kept]);
            out.push(after);
            stats.steps += 1;
            stats.drafted += drafted.len();
            stats.accepted += kept;
            pend_h = h.narrow(0, 0, kept + 1).op(OP, &[("h", &h)])?;
            pend_t = drafted[..kept].to_vec();
            pend_t.push(after);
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

/// Row `i` of `logits` `(rows, vocab)` on the host.
fn row(logits: &Tensor, i: usize) -> Result<Vec<f32>> {
    (|| logits.get(i)?.to_dtype(DType::F32)?.to_vec1::<f32>())().op(OP, &[("logits", logits)])
}

/// Each row's largest logit's index, on the logits' device.
fn argmax_rows(logits: &Tensor) -> Result<Vec<u32>> {
    let c = logits
        .as_candle()
        .ok_or_else(|| Error::op(OP, &[("logits", logits)], "needs candle's tensors"))?;
    (|| c.argmax(candle_core::D::Minus1)?.to_vec1::<u32>())().map_err(|e| Error::op(OP, &[("logits", logits)], e))
}
