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
//!
//! **A prompt in pieces.** A prompt given to [`Context::queue`] runs a piece at each [`Context::step_many`] in the same
//! call of the main model as the other contexts' tokens (plans/archive/Qwen4-Local.md §6, "A long prompt holds up the others'
//! replies"): a step's prompt rows are the model's prefill chunk less the others' rows, so the others keep getting a
//! token about every chunk's time, and a context alone runs its prompt in the chunks [`Context::prefill`] would.
//!
//! **Images.** A prompt's images come with it ([`Context::prefill_images`], [`Context::queue_images`]) and their
//! embeddings go once they have run; what is kept of one is its place, its layout and its hash ([`Context::images`]). What
//! a context holds is its tokens and those, so whether a prompt goes on from it is asked of it
//! ([`Context::common`]), never of its tokens alone. A piece may end inside an image, and nothing else may: a context
//! whose prompt was dropped there ([`Context::inside_image`]) goes no further and shares nothing.

use super::model::{MixerState, Qwen4, Qwen4State, Seq};
use super::mtp::{DraftStats, MtpSeq, MtpState};
use super::positions::{common_prefix, HeldImage, Images};
use super::vision::{check_held, check_spans, ImageSpan};
use crate::error::{Error, OpContext, Result};
use crate::ops::draft_count::DraftCount;
use crate::ops::sample::{
    draw_sparse, penalized, sparse_probabilities, sparse_probabilities_of, speculate, SampleOptions, Sampler,
};
use crate::tensor::{DType, Tensor};

const OP: &str = "qwen4.context";

/// Why a model takes no images at all.
pub const NO_IMAGES: &str = "the model's file has no image token or no sections for an image's positions, so it reads \
                             text only";

#[path = "park.rs"]
mod park;
pub use park::Parked;

/// The most tokens the block drafts a step.
pub const MAX_DRAFTS: usize = 8;

/// The unread pairs past which a run of single steps has the block read them, before the next pending token's is added:
/// that one stays unread, so that it can be dropped ([`Context::drop_pending`]).
const PAIRS_HELD: usize = 64;

/// The most candidates a row's top-k on the device gives (the top-k and the tokens the penalties count); past them the
/// row is read whole.
const MAX_CANDIDATES: usize = 4096;

/// What a context takes of a step ([`Context::step_many`]); a number alone is the most tokens the block drafts.
#[derive(Debug, Clone, Copy, Default)]
pub struct Take {
    /// The most tokens the block drafts.
    pub drafts: usize,
    /// The token that ends what the step decides, nothing kept after it: what follows is the caller's to choose, as a schema's
    /// reply is after a thought's end.
    pub until: Option<u32>,
    /// No token decided: the pending one run with the others', for the caller to choose the next from
    /// [`Context::logits`] and give it ([`Context::accept`]).
    pub logits: bool,
}

impl From<usize> for Take {
    fn from(drafts: usize) -> Self {
        Take {
            drafts,
            ..Take::default()
        }
    }
}

/// The drafts kept of `drafted` and the token after them, cut at the first `until` among them.
fn cut(drafted: &[u32], kept: usize, after: u32, until: Option<u32>) -> (usize, u32) {
    match drafted[..kept].iter().position(|t| Some(*t) == until) {
        Some(at) => (at, drafted[at]),
        None => (kept, after),
    }
}

/// A sequence's states, its tokens and the pending one.
#[derive(Debug, Clone)]
pub struct Context {
    state: Qwen4State,
    mtp: Option<MtpState>,
    tokens: Vec<u32>,
    /// The tokens decided since the last prompt (what the penalties count).
    generated: Vec<u32>,
    pending: Option<u32>,
    /// A prompt's tokens not run yet, after the pending token ([`Self::queue`]).
    queued: Vec<u32>,
    /// The images not run whole yet, by their places in the context.
    queued_images: Vec<ImageSpan>,
    /// The model's image token ([`Qwen4::image_token`]).
    image_token: Option<u32>,
    /// The model's width, an image's embeddings' too.
    d: usize,
    /// The next token's logits `(1, vocab)` on the device, once worked out: after a prompt, or the pending token run.
    logits: Option<Tensor>,
    /// The residual `(1, hc, d)` of the last token run.
    last_h: Option<Tensor>,
    pend_h: Vec<Tensor>,
    pend_t: Vec<u32>,
    rng: Sampler,
    max_len: usize,
    stats: DraftStats,
    /// How this reply's drafts fare.
    draft_count: DraftCount,
    /// Names the attention caches, which snapshots share ([`Parked`]).
    caches: u64,
}

/// The draft state is disjoint from the main caches that the pipeline borrows.
struct PromptPairs<'a> {
    mtp: &'a mut MtpState,
    last: &'a mut Option<Tensor>,
    h: &'a mut Vec<Tensor>,
    tokens: &'a mut Vec<u32>,
    images: &'a [ImageSpan],
}

impl PromptPairs<'_> {
    /// Pair each token with the preceding main residual. A pending token already
    /// has a pair, possibly after earlier decisions the block has yet to read.
    fn append(&mut self, model: &Qwen4, piece: &[u32], pending: bool, h: &Tensor, held: &Images) -> Result<()> {
        if !pending {
            self.h.push(before(model, self.last)?);
        }
        self.tokens.extend_from_slice(&piece[usize::from(pending)..]);
        let last = piece.len() - 1;
        if last > 0 {
            self.h.push(h.narrow(0, 0, last).op(OP, &[("h", h)])?);
        }
        *self.last = Some(last_row(h)?);
        self.read(model, held)
    }

    fn read(&mut self, model: &Qwen4, held: &Images) -> Result<()> {
        let h = Tensor::cat(self.h.as_slice(), 0).op(OP, &[])?;
        model.mtp_cache(MtpSeq {
            h,
            tokens: std::mem::take(self.tokens),
            images: self.images,
            held,
            state: self.mtp,
        })?;
        self.h.clear();
        Ok(())
    }
}

/// The residual before the next token, zeros before any.
fn before(model: &Qwen4, last: &Option<Tensor>) -> Result<Tensor> {
    match last {
        Some(h) => Ok(h.clone()),
        None => {
            let device = model.mtp.as_ref().map_or(&model.device, |m| &m.layer.device);
            Tensor::zeros((1, model.hc, model.d), DType::F32, device).op(OP, &[])
        }
    }
}

impl Qwen4 {
    /// Sets the token that stands for an embedding ([`Self::image_token`]), for a file that does not name one.
    ///
    /// # Errors
    ///
    /// The file has no sections for an image's positions.
    pub fn set_image_token(&mut self, token: u32) -> Result<()> {
        if !self.turns_images {
            return Err(Error::op(OP, &[], NO_IMAGES));
        }
        self.image_token = Some(token);
        Ok(())
    }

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
            queued: Vec::new(),
            queued_images: Vec::new(),
            image_token: self.image_token,
            d: self.d,
            logits: None,
            last_h: None,
            pend_h: Vec::new(),
            pend_t: Vec::new(),
            rng: Sampler::new(seed),
            max_len,
            stats: DraftStats::default(),
            draft_count: DraftCount::default(),
            caches: park::new_caches(),
        })
    }
}

impl Context {
    /// The tokens the main model has run.
    pub fn tokens(&self) -> &[u32] {
        &self.tokens
    }

    /// The images among them; the last one's tokens may not all have run ([`Self::inside_image`]).
    pub fn images(&self) -> &[HeldImage] {
        self.state.images.as_slice()
    }

    /// Whether the context stopped inside an image: nothing can go on from it.
    pub fn inside_image(&self) -> bool {
        self.state.images.splits(self.tokens.len())
    }

    /// The tokens it has run that the prompt `tokens` with `images` starts with, no image of the two's in part. A prompt
    /// goes on from this context when that is all of them.
    pub fn common(&self, tokens: &[u32], images: &[ImageSpan]) -> usize {
        let images: Vec<HeldImage> = images.iter().map(HeldImage::from).collect();
        common_prefix(&self.tokens, self.images(), tokens, &images)
    }

    /// [`Self::common`] for a prompt whose images are named and not encoded.
    pub fn common_held(&self, tokens: &[u32], images: &[HeldImage]) -> usize {
        common_prefix(&self.tokens, self.images(), tokens, images)
    }

    /// Whether `other` is a beginning of this context, images and all.
    fn begins_with(&self, other: &Context) -> bool {
        common_prefix(&other.tokens, other.images(), &self.tokens, self.images()) == other.tokens.len()
    }

    /// The token decided after them, not yet run.
    pub fn pending(&self) -> Option<u32> {
        self.pending
    }

    /// The tokens run and the pending one (not the queued).
    pub fn len(&self) -> usize {
        self.tokens.len() + usize::from(self.pending.is_some())
    }

    /// The prompt's tokens queued and not run yet.
    pub fn queued(&self) -> usize {
        self.queued.len()
    }

    /// `tokens` queued after the context's (the pending token first), a prompt a step runs a piece of
    /// ([`Self::step_many`]); a step of a context with tokens queued decides none. [`Self::prefill`] and
    /// [`Self::logits`] run what is queued first.
    pub fn queue(&mut self, tokens: &[u32]) -> Result<()> {
        self.queue_images(tokens, &[])
    }

    /// [`Self::queue`] of tokens with `images` among them, by their places in `tokens`. Refuses an image token that is
    /// no image's, and an image whose tokens are not there ([`check_spans`]).
    pub fn queue_images(&mut self, tokens: &[u32], images: &[ImageSpan]) -> Result<()> {
        let before = usize::from(self.pending.is_some()) + self.queued.len();
        self.full(before + tokens.len())?;
        self.whole()?;
        match self.image_token {
            Some(image) => check_spans(tokens, images, image)?,
            None if images.is_empty() => {}
            None => return Err(Error::op(OP, &[], NO_IMAGES)),
        }
        // said here, not by a step that runs others' tokens too
        for image in images {
            let embeds = &image.image.embeds;
            if embeds.dims() != [image.image.layout.embedded(), self.d] {
                let message = format!("an image's embeddings do not fit the decoder's {}", self.d);
                return Err(Error::op(OP, &[("embeds", embeds)], message));
            }
        }
        let first = self.tokens.len() + before;
        self.queued.extend_from_slice(tokens);
        self.queued_images.extend(images.iter().map(|i| ImageSpan {
            start: first + i.start,
            image: i.image.clone(),
        }));
        Ok(())
    }

    /// The queued tokens dropped (a call stopped in its prompt): the context stands where its last piece left it, which
    /// may be inside an image ([`Self::inside_image`]).
    pub fn drop_queued(&mut self) {
        self.queued.clear();
        self.queued_images.clear();
    }

    /// What [`Self::queue_images`] would refuse of a whole prompt, its images by their names: for a caller that queues
    /// it in pieces, before the first.
    pub fn check_prompt(&self, tokens: &[u32], images: &[HeldImage]) -> Result<()> {
        match self.image_token {
            Some(image) => check_held(tokens, images, image),
            None if images.is_empty() => Ok(()),
            None => Err(Error::op(OP, &[], NO_IMAGES)),
        }
    }

    /// Refuses to go on from inside an image whose rest is not queued.
    fn whole(&self) -> Result<()> {
        if self.queued.is_empty() && self.inside_image() {
            return Err(Error::op(OP, &[], "the context stopped inside an image"));
        }
        Ok(())
    }

    /// Lets go of all it holds, its caches' tensors and its states; it takes no token after.
    pub fn release(&mut self) {
        self.drop_queued();
        self.state.mixers.clear();
        self.state.ple.clear();
        self.state.checkpoint = None;
        self.mtp = None;
        self.logits = None;
        self.last_h = None;
        self.pend_h.clear();
        self.pend_t.clear();
        self.pending = None;
        self.tokens = Vec::new();
        self.generated = Vec::new();
        self.max_len = 0;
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

    /// The drafts for the next step that pay, at most `most` ([`DraftCount`]).
    pub fn drafts(&self, most: usize) -> usize {
        self.draft_count.next(most)
    }

    /// A new reply, its draws seeded by `seed`.
    pub fn reseed(&mut self, seed: u64) {
        self.rng = Sampler::new(seed);
        self.draft_count = DraftCount::default();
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
            for image in &mut self.queued_images {
                image.start -= 1;
            }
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

    fn prompt_parts(&mut self) -> (&mut Qwen4State, Option<PromptPairs<'_>>) {
        let pairs = self.mtp.as_mut().map(|mtp| PromptPairs {
            mtp,
            last: &mut self.last_h,
            h: &mut self.pend_h,
            tokens: &mut self.pend_t,
            images: &self.queued_images,
        });
        (&mut self.state, pairs)
    }

    /// Runs `tokens` after the context's (the pending token and the queued first), a piece of the model's prefill chunk
    /// at a time, the block reading their pairs after each. The penalties count from here.
    pub fn prefill(&mut self, model: &Qwen4, tokens: &[u32]) -> Result<()> {
        self.prefill_images(model, tokens, &[])
    }

    /// [`Self::prefill`] of tokens with `images` among them, as [`Self::queue_images`] takes them.
    pub fn prefill_images(&mut self, model: &Qwen4, tokens: &[u32], images: &[ImageSpan]) -> Result<()> {
        self.queue_images(tokens, images)?;
        if self.pending.is_none() && self.queued.is_empty() {
            return Ok(());
        }
        let chunk = if model.prefill_chunk == 0 {
            usize::MAX
        } else {
            model.prefill_chunk
        };
        while self.pending.is_some() || !self.queued.is_empty() {
            if self.prompt_group(model)? {
                continue;
            }
            let (piece, pending) = self.take_piece(chunk);
            let (h, logits) = model.forward_hidden(&piece, &self.queued_images, &mut self.state)?;
            self.ran(model, &piece, pending, &h, logits)?;
        }
        self.generated.clear();
        Ok(())
    }

    /// One bounded step on a model with only one active slot. The script queues
    /// a segment only up to its next snapshot. Leave images on the ordinary
    /// path. Poll for stops between groups.
    pub(crate) fn prompt_group(&mut self, model: &Qwen4) -> Result<bool> {
        if !self.queued_images.is_empty() || self.queued.is_empty() {
            return Ok(false);
        }
        let rows = self.queued.len() + usize::from(self.pending.is_some());
        let Some(split) = model.pipeline_split(rows) else {
            return Ok(false);
        };
        self.pipeline_group(model, split)?;
        Ok(true)
    }

    fn pipeline_group(&mut self, model: &Qwen4, split: usize) -> Result<()> {
        let (piece, mut pending) = self.take_piece(model.prefill_chunk.saturating_mul(4));
        self.full(piece.len())?;
        let (state, mut pairs) = self.prompt_parts();
        let mut last = None;
        let logits = match model.pipeline_with(&piece, state, split, |tokens, h, held| {
            if let Some(pairs) = pairs.as_mut() {
                pairs.append(model, tokens, pending, h, held)?;
                pending = false;
            } else {
                last = Some(last_row(h)?);
            }
            Ok(())
        }) {
            Ok(logits) => logits,
            Err(e) => {
                self.release();
                return Err(e);
            }
        };
        self.pending = None;
        if last.is_some() {
            self.last_h = last;
        }
        self.tokens.extend_from_slice(&piece);
        self.logits = Some(logits);
        if self.queued.is_empty() {
            self.generated.clear();
        }
        Ok(())
    }

    /// The next piece of the queued prompt, at most `most` tokens (the pending token first): its tokens, and whether
    /// the pending token leads them. Taken off the queue; [`Self::ran`] records them once run.
    fn take_piece(&mut self, most: usize) -> (Vec<u32>, bool) {
        let pending = self.pending.is_some();
        let mut run: Vec<u32> = self.pending.into_iter().collect();
        let n = most.saturating_sub(run.len()).min(self.queued.len());
        run.extend(self.queued.drain(..n));
        (run, pending)
    }

    /// A prompt's piece run (`piece`, its residual `h` `(T, hc, d)` and the last token's logits): the block's pairs
    /// for its tokens (the pending token's was taken when it was decided), read now, and the tokens run.
    fn ran(&mut self, model: &Qwen4, piece: &[u32], pending: bool, h: &Tensor, logits: Tensor) -> Result<()> {
        if pending {
            self.pending = None;
        }
        match self.prompt_parts() {
            (state, Some(mut pairs)) => pairs.append(model, piece, pending, h, &state.images)?,
            _ => self.last_h = Some(last_row(h)?),
        }
        self.tokens.extend_from_slice(piece);
        // an image run whole needs its embeddings no more
        let ran = self.tokens.len();
        self.queued_images.retain(|i| i.range().end > ran);
        self.logits = Some(logits);
        Ok(())
    }

    /// The next token's logits (the pending token run first), for a caller choosing the token itself.
    pub fn logits(&mut self, model: &Qwen4) -> Result<Vec<f32>> {
        row(&self.next_logits(model)?, 0)
    }

    /// The state `(1, d)` of the last token run, as the output head reads it: after the last norm (or mix).
    pub fn hidden(&self, model: &Qwen4) -> Result<Tensor> {
        let last = self
            .last_h
            .as_ref()
            .ok_or_else(|| Error::op(OP, &[], "no token yet: run a prompt first"))?;
        Ok(model.head_hc.mix(last)?.mixed)
    }

    /// The next token's logits `(1, vocab)` on the device, the pending token run first.
    fn next_logits(&mut self, model: &Qwen4) -> Result<Tensor> {
        if !self.queued.is_empty() {
            self.prefill(model, &[])?;
        }
        self.whole()?;
        if let Some(token) = self.pending {
            self.full(1)?;
            let (h, logits) = model.forward_hidden(&[token], &[], &mut self.state)?;
            self.pending = None;
            self.tokens.push(token);
            self.last_h = Some(h);
            self.logits = Some(logits);
        }
        self.logits
            .clone()
            .ok_or_else(|| Error::op(OP, &[], "no token yet: run a prompt first"))
    }

    /// The caller's choice of the next token, after [`Self::logits`]; it is pending.
    pub fn accept(&mut self, model: &Qwen4, token: u32) -> Result<()> {
        if self.pending.is_some() || self.logits.is_none() || !self.queued.is_empty() {
            return Err(Error::op(OP, &[], "accept follows logits"));
        }
        self.decide(model, token)
    }

    /// `token` decided after the last token run: its pair taken, it pending.
    fn decide(&mut self, model: &Qwen4, token: u32) -> Result<()> {
        if self.pend_t.len() >= PAIRS_HELD {
            if let (state, Some(mut pairs)) = self.prompt_parts() {
                pairs.read(model, &state.images)?;
            }
        }
        if self.mtp.is_some() {
            self.pend_h.push(before(model, &self.last_h)?);
            self.pend_t.push(token);
        }
        self.pending = Some(token);
        self.logits = None;
        self.generated.push(token);
        Ok(())
    }

    /// A step with `opts` (greedy at temperature 0), the penalties over the tokens decided since the prompt: the
    /// tokens it decides, in order. With the block and `drafts` (at most [`MAX_DRAFTS`], and the room left), the block
    /// drafts that many, the main model checks them in one call with the pending token, and the drafts it keeps come
    /// out with the token after them (by speculative sampling when sampling, so they follow the main model's
    /// distribution); otherwise one token.
    pub fn step(&mut self, model: &Qwen4, opts: &SampleOptions, drafts: usize) -> Result<Vec<u32>> {
        let mut out = Self::step_many(model, &mut [(self, opts, drafts)])?;
        Ok(out.remove(0))
    }

    /// A step of each of several contexts (each with its options and drafts, as [`Self::step`]), the main model run
    /// once over all of their tokens (a batched step: the weights read once for all of them). The contexts must not
    /// share caches (snapshots of one another). Each one's tokens, in order.
    ///
    /// A context with a prompt queued ([`Self::queue`]) runs a piece of it in the same call and decides no token (its
    /// tokens are empty): the step's prompt rows are the model's prefill chunk less the other contexts' rows (at least
    /// half the chunk), given to the shortest prompts first. Its first token comes at the step after its prompt's last
    /// piece, as after [`Self::prefill`]. What each takes of the step is its [`Take`].
    pub fn step_many<T: Copy + Into<Take>>(
        model: &Qwen4,
        steps: &mut [(&mut Context, &SampleOptions, T)],
    ) -> Result<Vec<Vec<u32>>> {
        let mut steps: Vec<Step<'_>> = steps
            .iter_mut()
            .map(|(c, opts, take)| (&mut **c, *opts, (*take).into()))
            .collect();
        Self::step_all(model, &mut steps)
    }

    fn step_all(model: &Qwen4, steps: &mut [Step<'_>]) -> Result<Vec<Vec<u32>>> {
        // What each runs the main model on; the drafting ones' drafts made a round at a time for all of them at once.
        let mut calls: Vec<Option<Call>> = Vec::with_capacity(steps.len());
        let mut drafting: Vec<Drafting> = Vec::new();
        let mut prompting: Vec<usize> = Vec::new();
        for (at, (c, _, take)) in steps.iter_mut().enumerate() {
            if !c.queued.is_empty() {
                prompting.push(at);
                calls.push(Some(Call::Waiting));
                continue;
            }
            c.whole()?;
            let room = c.max_len.saturating_sub(c.tokens.len() + 1);
            let want = if take.logits {
                0
            } else {
                take.drafts.min(MAX_DRAFTS).min(room)
            };
            match (c.pending, c.mtp.as_ref()) {
                (Some(pending), Some(_)) if want > 0 => {
                    drafting.push(Drafting {
                        at,
                        pending,
                        want,
                        drafted: Vec::with_capacity(want),
                        qs: Vec::with_capacity(want),
                        last: None,
                        confirmed: None,
                    });
                    calls.push(None);
                }
                (Some(token), _) => calls.push(Some(Call::Pending(token))),
                (None, _) if c.logits.is_some() => calls.push(Some(Call::Ready)),
                (None, _) => return Err(Error::op(OP, &[], "no token yet: run a prompt first")),
            }
        }
        for (i, (c, _, _)) in steps.iter().enumerate() {
            let shared = steps[..i].iter().any(|(o, _, _)| o.caches == c.caches);
            if shared && !matches!(calls[i], Some(Call::Ready)) {
                return Err(Error::op(OP, &[], "two contexts of one step share their caches"));
            }
        }
        if !drafting.is_empty() {
            Self::draft(model, steps, &mut drafting)?;
        }
        for d in drafting {
            calls[d.at] = Some(Call::Check {
                pending: d.pending,
                drafted: d.drafted,
                qs: d.qs,
            });
        }
        if !prompting.is_empty() {
            // the step's rows held to the working area the plan sized: a prefill chunk and every context's pending token
            // and drafts beside it
            let others: usize = calls.iter().flatten().map(Call::rows).sum();
            let chunk = model.prefill_chunk;
            let mut left = if chunk == 0 {
                usize::MAX
            } else {
                chunk.saturating_sub(others).max(chunk.div_ceil(2))
            };
            // a short prompt through first: a call's first token waits on no one's long prompt
            prompting.sort_by_key(|&at| steps[at].0.queued.len());
            for at in prompting {
                if left == 0 {
                    break;
                }
                let (run, pending) = steps[at].0.take_piece(left);
                left -= run.len();
                calls[at] = Some(Call::Prompt { run, pending });
            }
        }
        let calls: Vec<Call> = calls.into_iter().map(|c| c.expect("each step's call")).collect();
        let tokens: Vec<Option<Vec<u32>>> = calls.iter().map(Call::tokens).collect();
        let mut seqs = Vec::with_capacity(steps.len());
        for ((c, _, _), (call, tokens)) in steps.iter_mut().zip(calls.iter().zip(&tokens)) {
            if let Some(tokens) = tokens {
                c.full(tokens.len())?;
                // a check can step back and wants every row's logits; a pending token or a prompt's piece the last's
                let check = matches!(call, Call::Check { .. });
                let c: &mut Context = c;
                seqs.push(Seq {
                    tokens,
                    images: &c.queued_images,
                    state: &mut c.state,
                    record: check,
                    all: check,
                });
            }
        }
        let mut ran = if seqs.is_empty() {
            Vec::new()
        } else {
            model.forward_many(&mut seqs)?
        }
        .into_iter();
        drop(seqs);
        let mut out = Vec::with_capacity(steps.len());
        for (((c, opts, take), call), tokens) in steps.iter_mut().zip(calls).zip(&tokens) {
            let pass = if tokens.is_some() { ran.next() } else { None };
            out.push(c.finish(model, opts, *take, call, pass)?);
        }
        Ok(out)
    }

    /// The drafting contexts' drafts: the block over each one's unread pairs, then over its last residual and draft
    /// while it wants more, a round for all of them at once; its cache's rows for the drafts dropped after.
    fn draft(model: &Qwen4, steps: &mut [Step<'_>], drafting: &mut [Drafting]) -> Result<()> {
        let mut first = true;
        loop {
            let active: Vec<usize> = (0..drafting.len())
                .filter(|&j| drafting[j].drafted.len() < drafting[j].want)
                .collect();
            if active.is_empty() {
                break;
            }
            let mut inputs = Vec::with_capacity(active.len());
            for &j in &active {
                let d = &drafting[j];
                let c = &steps[d.at].0;
                inputs.push(if first {
                    (Tensor::cat(&c.pend_h, 0).op(OP, &[])?, c.pend_t.clone())
                } else {
                    let last = d.last.clone().expect("a residual after the first round");
                    (last, vec![*d.drafted.last().expect("a draft after the first round")])
                });
            }
            let outs = {
                let ats: Vec<usize> = active.iter().map(|&j| drafting[j].at).collect();
                let mut inputs = inputs.into_iter();
                let mut seqs: Vec<MtpSeq<'_>> = Vec::with_capacity(ats.len());
                for (at, (c, _, _)) in steps.iter_mut().enumerate() {
                    if ats.contains(&at) {
                        let (h, tokens) = inputs.next().expect("an input a context");
                        let c: &mut Context = c;
                        // pairs of decided tokens and drafts: an image's were read with its prompt
                        seqs.push(MtpSeq {
                            h,
                            tokens,
                            images: &[],
                            held: &c.state.images,
                            state: c.mtp.as_mut().expect("the block"),
                        });
                    }
                }
                model.mtp_forward_many(&mut seqs)?
            };
            // `active` is in the order of `steps`, as the block's inputs were
            for (&j, (res, l)) in active.iter().zip(outs) {
                let d = &mut drafting[j];
                let (c, opts, _) = &mut steps[d.at];
                if first {
                    // the unread pairs are the context's own: the drafts' rows go after them
                    let mtp = c.mtp.as_ref().expect("the block");
                    d.confirmed = Some((mtp.attn.len, mtp.attn.index.clone()));
                }
                let rows = res.dim(0).op(OP, &[("res", &res)])?;
                d.last = Some(res.narrow(0, rows - 1, 1).op(OP, &[("res", &res)])?);
                if opts.temperature == 0.0 {
                    d.drafted.push(argmax_rows(&l)?[0]);
                } else {
                    let q = Dists::new(&l, opts, &c.generated, &d.drafted)?.row(0, &d.drafted)?;
                    d.drafted.push(draw_sparse(&q, c.rng.next_f64()));
                    d.qs.push(q);
                }
            }
            first = false;
        }
        for d in drafting.iter() {
            let c = &mut steps[d.at].0;
            let mtp = c.mtp.as_mut().expect("the block");
            let (len, index) = d.confirmed.clone().expect("the first round");
            mtp.attn.len = len;
            mtp.attn.index = index;
            c.pend_h.clear();
            c.pend_t.clear();
        }
        Ok(())
    }

    /// The step after the main model's call (`pass`, its residual and logits, for a call that ran it): the tokens
    /// decided.
    fn finish(
        &mut self,
        model: &Qwen4,
        opts: &SampleOptions,
        take: Take,
        call: Call,
        pass: Option<(Tensor, Tensor)>,
    ) -> Result<Vec<u32>> {
        let greedy = opts.temperature == 0.0;
        let (pending, drafted, qs) = match call {
            Call::Check { pending, drafted, qs } => (pending, drafted, qs),
            Call::Waiting => return Ok(Vec::new()),
            Call::Prompt { run, pending } => {
                let (h, logits) =
                    pass.ok_or_else(|| Error::op(OP, &[], "a prompt's piece without the model's call"))?;
                self.ran(model, &run, pending, &h, logits)?;
                if self.queued.is_empty() {
                    // the penalties count from the prompt's end
                    self.generated.clear();
                }
                return Ok(Vec::new());
            }
            Call::Ready | Call::Pending(_) => {
                if let (Call::Pending(token), Some((h, logits))) = (&call, pass) {
                    self.pending = None;
                    self.tokens.push(*token);
                    self.last_h = Some(last_row(&h)?);
                    self.logits = Some(logits);
                }
                if take.logits {
                    return Ok(Vec::new());
                }
                let logits = self
                    .logits
                    .clone()
                    .ok_or_else(|| Error::op(OP, &[], "no token yet: run a prompt first"))?;
                let token = if greedy {
                    argmax_rows(&logits)?[0]
                } else {
                    let p = Dists::new(&logits, opts, &self.generated, &[])?.row(0, &[])?;
                    draw_sparse(&p, self.rng.next_f64())
                };
                self.decide(model, token)?;
                self.draft_count.saw(0, 0);
                return Ok(vec![token]);
            }
        };
        let (h, l) = pass.ok_or_else(|| Error::op(OP, &[], "a check without the model's call"))?;
        // the rows kept below are of these few, not of a step with the others' tokens
        let h = h.copy().op(OP, &[("h", &h)])?;
        let drafts = drafted.len();
        // The drafts kept, and the main model's token after them.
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
        let (kept, after) = cut(&drafted, kept, after, take.until);
        model.rollback(&mut self.state, kept + 1)?;
        self.stats.steps += 1;
        self.stats.drafted += drafts;
        self.stats.accepted += kept;
        self.draft_count.saw(drafts, kept);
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

/// The last of the rows, in memory of its own: a view would hold all of a piece's.
fn last_row(h: &Tensor) -> Result<Tensor> {
    (|| h.narrow(0, h.dim(0)? - 1, 1)?.copy())().op(OP, &[("h", h)])
}

/// A context of a step, its options and what it takes.
type Step<'a> = (&'a mut Context, &'a SampleOptions, Take);

/// A drafting context's part of a batched draft ([`Context::draft`]).
struct Drafting {
    /// Its place among the step's contexts.
    at: usize,
    pending: u32,
    want: usize,
    drafted: Vec<u32>,
    /// The drafts' distributions, when sampling.
    qs: Vec<Pairs>,
    /// The block's residual of its last draft.
    last: Option<Tensor>,
    /// The block's cache length and indexer after the unread pairs, before the drafts.
    confirmed: Option<(usize, Option<super::qsa::IndexerState>)>,
}

/// What a step runs the main model on.
enum Call {
    /// Nothing: the next token's logits are at hand (after a prompt).
    Ready,
    /// Nothing: a prompt queued that the step's rows left no room for.
    Waiting,
    /// A piece of the queued prompt (the pending token first, when `pending`).
    Prompt { run: Vec<u32>, pending: bool },
    /// The pending token, for the next one's logits.
    Pending(u32),
    /// The pending token and the block's drafts, to check them; the drafts' distributions when sampling.
    Check {
        pending: u32,
        drafted: Vec<u32>,
        qs: Vec<Pairs>,
    },
}

impl Call {
    /// The tokens the main model runs, if any.
    fn tokens(&self) -> Option<Vec<u32>> {
        match self {
            Call::Ready | Call::Waiting => None,
            Call::Prompt { run, .. } => Some(run.clone()),
            Call::Pending(t) => Some(vec![*t]),
            Call::Check { pending, drafted, .. } => {
                let mut batch = vec![*pending];
                batch.extend_from_slice(drafted);
                Some(batch)
            }
        }
    }

    /// The rows it adds to the main model's call.
    fn rows(&self) -> usize {
        match self {
            Call::Ready | Call::Waiting => 0,
            Call::Prompt { run, .. } => run.len(),
            Call::Pending(_) => 1,
            Call::Check { drafted, .. } => 1 + drafted.len(),
        }
    }
}

/// Tokens and their logits or probabilities.
type Pairs = Vec<(u32, f32)>;

/// The distributions of rows of logits `(rows, vocab)` to sample from, after the tokens decided (`generated`) and
/// each row's drafts not yet kept. With a top-k, on a GPU, a top-k there gives each row's candidates (the top-k and the
/// tokens the penalties count) in one small copy; otherwise, or where those cannot decide (ties at the k-th), a row is
/// read whole.
pub(crate) struct Dists<'a> {
    logits: &'a Tensor,
    opts: &'a SampleOptions,
    generated: &'a [u32],
    /// Each row's highest and the penalized tokens' `(index, logit)`.
    candidates: Option<Vec<[Pairs; 2]>>,
}

impl<'a> Dists<'a> {
    /// `logits`' rows, their drafts among `drafts`.
    pub(crate) fn new(
        logits: &'a Tensor,
        opts: &'a SampleOptions,
        generated: &'a [u32],
        drafts: &[u32],
    ) -> Result<Self> {
        let mut dists = Dists {
            logits,
            opts,
            generated,
            candidates: None,
        };
        let Some(c) = logits.as_candle().filter(|c| !c.device().is_cpu()) else {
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
        let (n, m) = (k.saturating_add(seen.len() + 1), seen.len());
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
    pub(crate) fn row(&self, i: usize, extra: &[u32]) -> Result<Vec<(u32, f32)>> {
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

/// Each row's largest logit's index (of equal ones the first), on the logits' device: on a GPU from each row's 4
/// highest (`candle_nn::fused::top_k`, a quarter of `argmax`'s time over a vocabulary), the full argmax where those
/// all tie.
pub(crate) fn argmax_rows(logits: &Tensor) -> Result<Vec<u32>> {
    let c = logits
        .as_candle()
        .ok_or_else(|| Error::op(OP, &[("logits", logits)], "needs candle's tensors"))?;
    let fail = |e| Error::op(OP, &[("logits", logits)], e);
    let k = 4;
    let vocab = c.dims2().map_err(fail)?.1;
    if !c.device().is_cpu() && vocab > k {
        let top = (|| candle_nn::fused::top_k(&c.to_dtype(candle_core::DType::F32)?, k, &[])?.to_vec2::<u32>())()
            .map_err(fail)?;
        let mut out = Vec::with_capacity(top.len());
        for row in &top {
            let pairs: Vec<(u32, f32)> = (0..k).map(|j| (row[j], f32::from_bits(row[k + j]))).collect();
            let max = pairs.iter().map(|&(_, v)| v).fold(f32::NEG_INFINITY, f32::max);
            let tied: Vec<u32> = pairs.iter().filter(|&&(_, v)| v == max).map(|&(i, _)| i).collect();
            if tied.len() == k || max.is_nan() {
                return (|| c.argmax(candle_core::D::Minus1)?.to_vec1::<u32>())().map_err(fail);
            }
            out.push(*tied.iter().min().expect("the highest"));
        }
        return Ok(out);
    }
    (|| c.argmax(candle_core::D::Minus1)?.to_vec1::<u32>())().map_err(fail)
}

#[cfg(test)]
#[path = "context_tests.rs"]
mod tests;
