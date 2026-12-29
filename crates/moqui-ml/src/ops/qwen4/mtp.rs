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
//! that to `d`. At an image's token the token's embedding is the image's, as llama.cpp's `draft-mtp` feeds it. A
//! full-attention layer with its own experts follows, with its own cache at the main model's places and positions,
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
use super::positions::{write_embeds, Images, Turns};
use super::vision::ImageSpan;
use super::AttentionState;
use crate::error::{Error, OpContext, Result};
use crate::ops::linear::Linear;
use crate::ops::sample::SampleOptions;
use crate::tensor::{nn, Tensor};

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

/// One context of a batched draft ([`Qwen4::mtp_forward_many`]): the main model's residuals `(T, hc, d)` of the tokens
/// before `tokens`, and the context's block state.
pub struct MtpSeq<'a> {
    pub h: Tensor,
    pub tokens: Vec<u32>,
    /// The images among `tokens`, by their places in the sequence.
    pub images: &'a [ImageSpan],
    /// The images the context holds, those of `tokens` too.
    pub held: &'a Images,
    pub state: &'a mut MtpState,
}

/// The block's state: its attention cache, at the main model's places.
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

    /// The block over several contexts' pairs at the next places of their caches (a batched draft, or one's prompt):
    /// through the block together, each through its own cache. Gives each its residual and its last pair's logits `(1, vocab)`.
    pub fn mtp_forward_many(&self, seqs: &mut [MtpSeq<'_>]) -> Result<Vec<(Tensor, Tensor)>> {
        self.mtp_run(seqs, false)
    }

    /// Prompt pairs are already decided. Only the single draft layer's attention
    /// state survives into the first draft, so omit its readout, experts and head.
    pub(super) fn mtp_cache(&self, seq: MtpSeq<'_>) -> Result<()> {
        self.mtp_run(&mut [seq], true)?;
        Ok(())
    }

    fn mtp_run(&self, seqs: &mut [MtpSeq<'_>], cache_only: bool) -> Result<Vec<(Tensor, Tensor)>> {
        let mtp = self.mtp_block()?;
        let n = seqs.len();
        let mut lens = Vec::with_capacity(n);
        let mut hc_d = None;
        for s in seqs.iter() {
            let (t, hc, d) = s.h.dims3().op(OP, &[("h", &s.h)])?;
            if t != s.tokens.len() || t == 0 {
                return Err(Error::op(
                    OP,
                    &[("h", &s.h)],
                    format!("{t} residuals for {} tokens", s.tokens.len()),
                ));
            }
            lens.push(t);
            hc_d = Some((hc, d));
        }
        let (hc, d) = hc_d.ok_or_else(|| Error::op(OP, &[], "a draft of no contexts"))?;
        let starts: Vec<usize> = lens
            .iter()
            .scan(0, |at, &len| {
                let start = *at;
                *at += len;
                Some(start)
            })
            .collect();
        let t: usize = lens.iter().sum();
        let part = |x: &Tensor, i: usize| -> Result<Tensor> {
            if n == 1 {
                Ok(x.clone())
            } else {
                x.narrow(0, starts[i], lens[i]).op(OP, &[("x", x)])
            }
        };
        let join = |parts: Vec<Tensor>| -> Result<Tensor> {
            if parts.len() == 1 {
                Ok(parts.into_iter().next().expect("one"))
            } else {
                Tensor::cat(&parts, 0).op(OP, &[])
            }
        };
        let h = join(seqs.iter().map(|s| s.h.clone()).collect())?;
        let eps = mtp.eps as f32;
        let ids: Vec<u64> = seqs.iter().flat_map(|s| s.tokens.iter().map(|&t| t as u64)).collect();
        let emb = self.embed.gather(&ids, &mtp.layer.device)?;
        for (i, s) in seqs.iter().enumerate() {
            write_embeds(&emb, starts[i], s.state.attn.len, lens[i], s.images)?;
        }
        let mut res = (|| -> crate::tensor::Result<Tensor> {
            let hn = nn::rms_norm(&h.reshape((t, hc * d))?, &mtp.hnorm, eps)?.reshape((t, hc, d))?;
            let en = nn::rms_norm(&emb, &mtp.enorm, eps)?
                .unsqueeze(1)?
                .broadcast_as((t, hc, d))?
                .contiguous()?;
            Tensor::cat(&[&en, &hn], 2)?.reshape((t * hc, 2 * d))
        })()
        .op(OP, &[("h", &h), ("embed", &emb)])
        .and_then(|eh| mtp.eh_proj.forward(&eh))
        .and_then(|r| r.reshape((t, hc, d)).op(OP, &[("eh_proj", &r)]))?;
        let layer = &mtp.layer;
        let mix = layer.mixer_hc.mix(&res)?;
        let Mixer::Full(attn) = &layer.mixer else {
            return Err(Error::op(OP, &[], "the MTP layer is not full attention"));
        };
        let mut outs = Vec::with_capacity(n);
        for (i, s) in seqs.iter_mut().enumerate() {
            let turns = Turns::new(&self.rope, s.held);
            let x = part(&mix.mixed, i)?;
            if cache_only {
                attn.cache(&x, &mut s.state.attn, &turns)?;
            } else {
                outs.push(attn.forward(&x, &mut s.state.attn, &turns)?);
            }
        }
        if cache_only {
            return Ok(Vec::new());
        }
        res = combine(&res, &join(outs)?, injection(&mix.inject)?)?;
        let mix = layer.ffn_hc.mix(&res)?;
        let out = layer.moe.forward(&mix.mixed)?;
        res = combine(&res, &out, injection(&mix.inject)?)?;
        let mut last = Vec::with_capacity(n);
        for i in 0..n {
            last.push(res.narrow(0, starts[i] + lens[i] - 1, 1).op(OP, &[("res", &res)])?);
        }
        let mixed = mtp.head_hc.mix(&join(last)?)?.mixed;
        let logits = self.output.forward(&mixed)?;
        let mut got = Vec::with_capacity(n);
        for i in 0..n {
            let l = if n == 1 {
                logits.clone()
            } else {
                logits.narrow(0, i, 1).op(OP, &[("logits", &logits)])?
            };
            got.push((part(&res, i)?, l));
        }
        Ok(got)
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
        let mut context = self.context(max_len, opts.seed)?;
        context.prefill(self, prompt)?;
        let mut out: Vec<u32> = Vec::with_capacity(n + super::context::MAX_DRAFTS);
        while out.len() < n {
            out.extend(context.step(self, &opts.sample, opts.mtp_drafts)?);
        }
        out.truncate(n);
        Ok((out, context.stats()))
    }
}

fn injection(inject: &Option<Tensor>) -> Result<&Tensor> {
    inject
        .as_ref()
        .ok_or_else(|| Error::op(OP, &[], "the MTP layer's mix has no injection weights"))
}
