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

//! A sequence being decoded ([`Context`]): the main model's state and the MTP block's, so a caller (a model script)
//! runs a prompt in and takes tokens out a step at a time: a step decides one token, or with the MTP block the drafts
//! the main model keeps and the token after them ([`Context::step`]). A caller that chooses a token itself (a grammar
//! held to) takes the next token's logits ([`Context::logits`]) and gives its choice ([`Context::accept`]).
//!
//! **The pending token.** A step's last token is decided, not run: the next step runs it with its drafts, so a step
//! is one call of the main model. [`Context::tokens`] are the tokens run, [`Context::pending`] the one after them.
//!
//! **The block's pairs.** The block reads pairs: the main model's residual of a token and the token after it. A
//! token's pair is known once it is decided, before the main model runs it, so the context keeps the pairs the block
//! has yet to read (`pend_h`, `pend_t`) and reads them when it drafts, or when a prompt has been run.
//!
//! **Snapshots.** [`Context::snapshot`] is a context as this one stands. The two share the attention caches (written in
//! place at the positions past their lengths) and the indexers' block keys; the recurrent states are each their own.
//! So of a context and its snapshots only one goes on at a time: going on with one writes over what the others hold
//! past the point they share. A context made once for a model's whole context length, and a snapshot of it for each
//! sequence, allocates the caches once.
//!
//! **Parking.** [`Context::park`] copies a context to host memory, so its caches can hold another's;
//! [`Parked::resume`] writes it back into a context's caches (see the `park` module).

use super::model::{MixerState, Qwen4, Qwen4State};
use super::mtp::{DraftStats, MtpState};
use crate::error::{Error, OpContext, Result};
use crate::ops::sample::{
    draw_sparse, penalized, sparse_probabilities, sparse_probabilities_of, speculate, SampleOptions, Sampler,
};
use crate::tensor::{DType, Tensor};

const OP: &str = "qwen4.context";

#[path = "park.rs"]
mod park;
pub use park::Parked;

/// The most tokens the block drafts a step.
pub const MAX_DRAFTS: usize = 8;

/// The unread pairs past which a run of single steps has the block read them.
const PAIRS_HELD: usize = 64;

/// The most candidates a row's top-k on the device gives (the top-k and the tokens the penalties count); past them the
/// row is read whole.
const MAX_CANDIDATES: usize = 4096;

/// A sequence's states, its tokens and the pending one.
#[derive(Debug, Clone)]
pub struct Context {
    state: Qwen4State,
    mtp: Option<MtpState>,
    tokens: Vec<u32>,
    /// The tokens decided since the last prompt (what the penalties count).
    generated: Vec<u32>,
    pending: Option<u32>,
    /// The next token's logits `(1, vocab)` on the device, once worked out: after a prompt, or the pending token run.
    logits: Option<Tensor>,
    /// The residual `(1, hc, d)` of the last token run, with the block.
    last_h: Option<Tensor>,
    pend_h: Vec<Tensor>,
    pend_t: Vec<u32>,
    rng: Sampler,
    max_len: usize,
    stats: DraftStats,
    /// Names the attention caches, which snapshots share ([`Parked`]).
    caches: u64,
}

impl Qwen4 {
    /// A context before any token, for at most `max_len` positions, its draws seeded by `seed`.
    pub fn context(&self, max_len: usize, seed: u64) -> Result<Context> {
        let mtp = match &self.mtp {
            // room for a step's chained drafts past the confirmed pairs
            Some(_) => Some(self.mtp_state(max_len + MAX_DRAFTS)?),
            None => None,
        };
        Ok(Context {
            state: self.state(max_len)?,
            mtp,
            tokens: Vec::new(),
            generated: Vec::new(),
            pending: None,
            logits: None,
            last_h: None,
            pend_h: Vec::new(),
            pend_t: Vec::new(),
            rng: Sampler::new(seed),
            max_len,
            stats: DraftStats::default(),
            caches: park::new_caches(),
        })
    }
}

impl Context {
    /// The tokens the main model has run.
    pub fn tokens(&self) -> &[u32] {
        &self.tokens
    }

    /// The token decided after them, not yet run.
    pub fn pending(&self) -> Option<u32> {
        self.pending
    }

    /// The tokens run and the pending one.
    pub fn len(&self) -> usize {
        self.tokens.len() + usize::from(self.pending.is_some())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn max_len(&self) -> usize {
        self.max_len
    }

    /// The block's drafting since the context was made.
    pub fn stats(&self) -> DraftStats {
        self.stats
    }

    /// The draws from here on seeded by `seed`.
    pub fn reseed(&mut self, seed: u64) {
        self.rng = Sampler::new(seed);
    }

    /// This context as it stands, to go on from later (see the module's notes: only one of them goes on at a time).
    /// A state the CPU updates in place (the delta rule's, a token at a time) is copied.
    pub fn snapshot(&self) -> Result<Context> {
        let mut copy = self.clone();
        for mixer in &mut copy.state.mixers {
            if let MixerState::Linear(s) = mixer {
                if s.s.is_cpu() {
                    s.s = s.s.copy().op(OP, &[])?;
                }
            }
        }
        copy.state.checkpoint = None;
        Ok(copy)
    }

    /// The pending token dropped (a caller going on with other text): its pair goes too.
    pub fn drop_pending(&mut self) {
        if self.pending.take().is_some() {
            self.generated.pop();
            if self.mtp.is_some() {
                self.pend_h.pop();
                self.pend_t.pop();
            }
        }
    }

    fn full(&self, more: usize) -> Result<()> {
        if self.tokens.len() + more > self.max_len {
            return Err(Error::op(
                OP,
                &[],
                format!(
                    "{more} more tokens after {} pass the context of {}",
                    self.tokens.len(),
                    self.max_len
                ),
            ));
        }
        Ok(())
    }

    /// The residual before the next token: the last run's, zeros before any.
    fn before(&self, model: &Qwen4) -> Result<Tensor> {
        match &self.last_h {
            Some(h) => Ok(h.clone()),
            None => {
                let device = model.mtp.as_ref().map_or(&model.device, |m| &m.layer.device);
                Tensor::zeros((1, model.hc, model.d), DType::F32, device).op(OP, &[])
            }
        }
    }

    /// The block reads the unread pairs.
    fn read_pairs(&mut self, model: &Qwen4) -> Result<()> {
        let Some(mtp) = self.mtp.as_mut() else {
            return Ok(());
        };
        if self.pend_t.is_empty() {
            return Ok(());
        }
        let rows = Tensor::cat(&self.pend_h, 0).op(OP, &[])?;
        model.mtp_forward(&rows, &self.pend_t, mtp)?;
        self.pend_h.clear();
        self.pend_t.clear();
        Ok(())
    }

    /// Runs `tokens` after the context's (the pending token first), a piece of the model's prefill chunk at a time,
    /// the block reading their pairs after each. The penalties count from here.
    pub fn prefill(&mut self, model: &Qwen4, tokens: &[u32]) -> Result<()> {
        let pending = self.pending;
        let mut run: Vec<u32> = pending.into_iter().collect();
        run.extend_from_slice(tokens);
        if run.is_empty() {
            return Ok(());
        }
        self.full(run.len())?;
        self.pending = None;
        let chunk = if model.prefill_chunk == 0 {
            run.len()
        } else {
            model.prefill_chunk
        };
        let mut before = match self.mtp {
            Some(_) => Some(self.before(model)?),
            None => None,
        };
        for (n, piece) in run.chunks(chunk).enumerate() {
            let (h, logits) = model.forward_hidden(piece, &mut self.state)?;
            if let Some(before) = before.as_mut() {
                for (i, &token) in piece.iter().enumerate() {
                    // the pending token's pair was taken when it was decided
                    if !(n == 0 && i == 0 && pending.is_some()) {
                        self.pend_h.push(before.clone());
                        self.pend_t.push(token);
                    }
                    *before = h.narrow(0, i, 1).op(OP, &[("h", &h)])?;
                }
                self.read_pairs(model)?;
            }
            self.tokens.extend_from_slice(piece);
            self.logits = Some(logits);
        }
        self.last_h = before;
        self.generated.clear();
        Ok(())
    }

    /// The next token's logits (the pending token run first), for a caller choosing the token itself.
    pub fn logits(&mut self, model: &Qwen4) -> Result<Vec<f32>> {
        row(&self.next_logits(model)?, 0)
    }

    /// The next token's logits `(1, vocab)` on the device, the pending token run first.
    fn next_logits(&mut self, model: &Qwen4) -> Result<Tensor> {
        if let Some(token) = self.pending {
            self.full(1)?;
            let (h, logits) = model.forward_hidden(&[token], &mut self.state)?;
            self.pending = None;
            self.tokens.push(token);
            if self.mtp.is_some() {
                self.last_h = Some(h);
            }
            self.logits = Some(logits);
        }
        self.logits
            .clone()
            .ok_or_else(|| Error::op(OP, &[], "no token yet: run a prompt first"))
    }

    /// The caller's choice of the next token, after [`Self::logits`]; it is pending.
    pub fn accept(&mut self, model: &Qwen4, token: u32) -> Result<()> {
        if self.pending.is_some() || self.logits.is_none() {
            return Err(Error::op(OP, &[], "accept follows logits"));
        }
        self.decide(model, token)
    }

    /// `token` decided after the last token run: its pair taken, it pending.
    fn decide(&mut self, model: &Qwen4, token: u32) -> Result<()> {
        if self.mtp.is_some() {
            self.pend_h.push(self.before(model)?);
            self.pend_t.push(token);
        }
        self.pending = Some(token);
        self.logits = None;
        self.generated.push(token);
        if self.pend_t.len() >= PAIRS_HELD {
            self.read_pairs(model)?;
        }
        Ok(())
    }

    /// A step with `opts` (greedy at temperature 0), the penalties over the tokens decided since the prompt: the
    /// tokens it decides, in order. With the block and `drafts` (at most [`MAX_DRAFTS`], and the room left), the block
    /// drafts that many, the main model checks them in one call with the pending token, and the drafts it keeps come
    /// out with the token after them (by speculative sampling when sampling, so they follow the main model's
    /// distribution); otherwise one token.
    pub fn step(&mut self, model: &Qwen4, opts: &SampleOptions, drafts: usize) -> Result<Vec<u32>> {
        let greedy = opts.temperature == 0.0;
        let room = self.max_len.saturating_sub(self.tokens.len() + 1);
        let drafts = drafts.min(MAX_DRAFTS).min(room);
        let Some(pending) = self.pending.filter(|_| self.mtp.is_some() && drafts > 0) else {
            let logits = self.next_logits(model)?;
            let token = if greedy {
                argmax_rows(&logits)?[0]
            } else {
                let p = Dists::new(&logits, opts, &self.generated, &[])?.row(0, &[])?;
                draw_sparse(&p, self.rng.next_f64())
            };
            self.decide(model, token)?;
            return Ok(vec![token]);
        };
        let mtp = self.mtp.as_mut().expect("the block");
        // 1. Drafts: the unread pairs, then a chain of the block's own residual, its rows dropped after.
        let rows = Tensor::cat(&self.pend_h, 0).op(OP, &[])?;
        let (res, l) = model.mtp_forward(&rows, &self.pend_t, mtp)?;
        let (confirmed, confirmed_index) = (mtp.attn.len, mtp.attn.index.clone());
        let mut drafted: Vec<u32> = Vec::with_capacity(drafts);
        let mut qs: Vec<Vec<(u32, f32)>> = Vec::with_capacity(drafts);
        let mut last = res.narrow(0, self.pend_t.len() - 1, 1).op(OP, &[("res", &res)])?;
        let mut l = l;
        loop {
            if greedy {
                drafted.push(argmax_rows(&l)?[0]);
            } else {
                let q = Dists::new(&l, opts, &self.generated, &drafted)?.row(0, &drafted)?;
                drafted.push(draw_sparse(&q, self.rng.next_f64()));
                qs.push(q);
            }
            if drafted.len() == drafts {
                break;
            }
            let (res, next) = model.mtp_forward(&last, &drafted[drafted.len() - 1..], mtp)?;
            last = res;
            l = next;
        }
        mtp.attn.len = confirmed;
        mtp.attn.index = confirmed_index;
        self.pend_h.clear();
        self.pend_t.clear();
        // 2. The check: the pending token and the drafts.
        let mut batch = vec![pending];
        batch.extend_from_slice(&drafted);
        let (h, l) = model.forward_checked(&batch, &mut self.state)?;
        // 3. The drafts kept, and the main model's token after them.
        let (kept, after) = if greedy {
            let chosen = argmax_rows(&l)?;
            let kept = drafted.iter().zip(&chosen).take_while(|(a, b)| a == b).count();
            (kept, chosen[kept])
        } else {
            let ps = Dists::new(&l, opts, &self.generated, &drafted)?;
            let mut kept = 0;
            let mut after = None;
            for i in 0..drafts {
                let p = ps.row(i, &drafted[..i])?;
                let (u, v) = (self.rng.next_f64(), self.rng.next_f64());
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
                None => draw_sparse(&ps.row(drafts, &drafted)?, self.rng.next_f64()),
            };
            (kept, after)
        };
        model.rollback(&mut self.state, kept + 1)?;
        self.stats.steps += 1;
        self.stats.drafted += drafts;
        self.stats.accepted += kept;
        self.tokens.push(pending);
        self.tokens.extend_from_slice(&drafted[..kept]);
        // Each decided token's pair: the residual of the token before it (the pending token's for the first).
        let mut out = drafted[..kept].to_vec();
        out.push(after);
        for (i, &token) in out.iter().enumerate() {
            self.pend_h.push(h.narrow(0, i, 1).op(OP, &[("h", &h)])?);
            self.pend_t.push(token);
        }
        self.last_h = Some(h.narrow(0, kept, 1).op(OP, &[("h", &h)])?);
        self.generated.extend_from_slice(&out);
        self.pending = Some(after);
        self.logits = None;
        Ok(out)
    }
}

/// Tokens and their logits or probabilities.
type Pairs = Vec<(u32, f32)>;

/// The distributions of rows of logits `(rows, vocab)` to sample from, after the tokens decided (`generated`) and
/// each row's drafts not yet kept. With a top-k, on a GPU, a top-k there gives each row's candidates (the top-k and the
/// tokens the penalties count) in one small copy; otherwise, or where those cannot decide (ties at the k-th), a row is
/// read whole.
struct Dists<'a> {
    logits: &'a Tensor,
    opts: &'a SampleOptions,
    generated: &'a [u32],
    /// Each row's highest and the penalized tokens' `(index, logit)`.
    candidates: Option<Vec<[Pairs; 2]>>,
}

impl<'a> Dists<'a> {
    /// `logits`' rows, their drafts among `drafts`.
    fn new(logits: &'a Tensor, opts: &'a SampleOptions, generated: &'a [u32], drafts: &[u32]) -> Result<Self> {
        let mut dists = Dists {
            logits,
            opts,
            generated,
            candidates: None,
        };
        let Some(c) = logits.as_candle().filter(|c| c.device().is_cuda()) else {
            return Ok(dists);
        };
        let Some(k) = opts.top_k.filter(|&k| k > 0 && opts.temperature > 0.0) else {
            return Ok(dists);
        };
        let mut seen: Vec<u32> = if penalized(opts) {
            generated.iter().chain(drafts).copied().collect()
        } else {
            Vec::new()
        };
        seen.sort_unstable();
        seen.dedup();
        let (rows, vocab) = c.dims2().op(OP, &[("logits", logits)])?;
        // one past the top-k and the penalized, to tell the k-th from a tie with those outside
        let (n, m) = (k + seen.len() + 1, seen.len());
        if n >= vocab || n > MAX_CANDIDATES {
            return Ok(dists);
        }
        let got = (|| candle_nn::fused::top_k(&c.to_dtype(candle_core::DType::F32)?, n, &seen)?.to_vec2::<u32>())()
            .map_err(|e| Error::op(OP, &[("logits", logits)], e))?;
        let pairs = |r: &[u32], from: usize, len: usize| -> Vec<(u32, f32)> {
            (from..from + len)
                .map(|j| (r[j], f32::from_bits(r[n + m + j])))
                .collect()
        };
        dists.candidates = Some(
            got.iter()
                .take(rows)
                .map(|r| [pairs(r, 0, n), pairs(r, n, m)])
                .collect(),
        );
        Ok(dists)
    }

    /// Row `i`'s distribution, its drafts `extra`.
    fn row(&self, i: usize, extra: &[u32]) -> Result<Vec<(u32, f32)>> {
        let mut previous = self.generated.to_vec();
        previous.extend_from_slice(extra);
        if let Some([top, pen]) = self.candidates.as_ref().and_then(|c| c.get(i)) {
            if let Some(p) =
                sparse_probabilities_of(top, pen, self.opts, &previous).map_err(|m| Error::op(OP, &[], m))?
            {
                return Ok(p);
            }
        }
        sparse_probabilities(&row(self.logits, i)?, self.opts, &previous).map_err(|m| Error::op(OP, &[], m))
    }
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
