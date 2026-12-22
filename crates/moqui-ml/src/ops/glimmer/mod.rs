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

//! Muse Glimmer 1.5 (plans/Remaining-Work.md GL1). Keep the GGUF's quantized weights compressed, with whole decoder
//! layers on the second GPU where needed. Local layers use interleaved rotary positions, global layers use none.
//! The GGUF has already folded the offsets and the query/key scaling into the norm weights.

mod cache;
mod dflash;
mod pipeline;
pub(crate) mod placement;
mod projection;
pub mod vision;
mod weights;

use candle_core::quantized::{gguf_file::Value, QMatMul};
use candle_core::{DType, Device, Module, Result as CandleResult, Tensor};
use candle_nn::ops::rms_norm;
use std::collections::BTreeMap;
use std::path::Path;

use crate::error::{Error, Result};
use cache::{Cache, Scratch};
use projection::Projections;
use weights::File;

const OP: &str = "Glimmer";

/// Only the full-context target layers use this precision. Rolling windows keep their
/// native dtype, including the drafter's cache.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GlobalCache {
    #[default]
    Native,
    Fp8,
    Int4,
}

/// The whole layers on the second GPU come first, so the residual changes devices only once.
pub struct Config {
    pub device: Device,
    pub second: Option<(Device, usize)>,
    pub context: usize,
    pub chunk: usize,
    pub map_weights: bool,
    pub global_cache: GlobalCache,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            device: Device::Cpu,
            second: None,
            context: 8192,
            chunk: 512,
            map_weights: true,
            global_cache: GlobalCache::Native,
        }
    }
}

/// The geometry in the target GGUF.
#[derive(Clone, Copy)]
struct Shape {
    d: usize,
    heads: usize,
    kv: usize,
    width: usize,
    eps: f32,
    theta: f32,
    window: usize,
    scale: f64,
    cap: f64,
    vocab: usize,
}

struct Layer {
    device: Device,
    local: bool,
    attn_norm: Tensor,
    projections: Projections,
    q_norm: Tensor,
    k_norm: Tensor,
    o: QMatMul,
    post_attn: Tensor,
    ffn_norm: Tensor,
    up: QMatMul,
    ffn_gate: QMatMul,
    down: QMatMul,
    post_ffn: Tensor,
}

pub struct Glimmer {
    shape: Shape,
    config: Config,
    embed: QMatMul,
    layers: Vec<Layer>,
    norm: Tensor,
    head: QMatMul,
    draft: Option<dflash::Draft>,
    pub metadata: BTreeMap<String, Value>,
}

/// One sequence, whose cache can rewind at most to the beginning of its last step.
pub struct Context {
    caches: Vec<Cache>,
    draft: Vec<Cache>,
    position: usize,
    before: usize,
}

impl Context {
    pub fn position(&self) -> usize {
        self.position
    }

    pub(crate) fn snapshot(&self) -> Result<Self> {
        let copy = |layers: &[Cache]| {
            layers
                .iter()
                .map(|c| c.snapshot(self.position))
                .collect::<CandleResult<Vec<_>>>()
                .map_err(|e| Error::invalid(OP, e))
        };
        Ok(Self {
            caches: copy(&self.caches)?,
            draft: copy(&self.draft)?,
            position: self.position,
            before: self.position,
        })
    }

    pub fn park(&mut self) -> Result<usize> {
        let mut bytes = 0;
        for cache in self.caches.iter_mut().chain(&mut self.draft) {
            cache.park(self.position).map_err(|e| Error::invalid(OP, e))?;
            bytes += cache.bytes();
        }
        Ok(bytes)
    }

    pub fn rollback(&mut self, to: usize) -> Result<()> {
        if !(self.before..=self.position).contains(&to) {
            return Err(Error::invalid(
                OP,
                format!("cannot roll back to {to} outside {}..{}", self.before, self.position),
            ));
        }
        self.position = to;
        Ok(())
    }
}

/// Rotary pairs are adjacent in this GGUF. Angles follow absolute positions even after the window slides.
struct Turns {
    cos: Tensor,
    sin: Tensor,
}

impl Turns {
    fn new(position: usize, rows: usize, shape: Shape, device: &Device) -> CandleResult<Self> {
        Self::at(position..position + rows, rows, shape, device)
    }

    fn at(positions: impl Iterator<Item = usize>, rows: usize, shape: Shape, device: &Device) -> CandleResult<Self> {
        let freqs = (0..shape.width / 2)
            .map(|pair| shape.theta.powf(-(2.0 * pair as f32) / shape.width as f32))
            .collect::<Vec<_>>();
        let mut angles = Vec::with_capacity(rows * freqs.len());
        for p in positions {
            angles.extend(freqs.iter().map(|f| p as f32 * f));
        }
        let angles = Tensor::from_vec(angles, (rows, shape.width / 2), device)?;
        Ok(Self {
            cos: angles.cos()?,
            sin: angles.sin()?,
        })
    }

    fn apply(&self, x: &Tensor) -> CandleResult<Tensor> {
        // rope_i supports a separate set of angles per batch element. Treat each token as
        // a one-position sequence to keep the native (token, head, width) order throughout.
        candle_nn::rotary_emb::rope_i(&x.unsqueeze(2)?, &self.cos.unsqueeze(1)?, &self.sin.unsqueeze(1)?)?.squeeze(2)
    }
}

/// A contiguous run of rows in a target pass. Attention and its rotary positions stay sequence-specific.
struct Segment<'a> {
    ctx: &'a mut Context,
    start: usize,
    rows: usize,
    selection: Option<Tensor>,
}

pub(crate) struct Decode<'a> {
    pub ctx: &'a mut Context,
    pub anchor: u32,
    pub drafts: usize,
    pub opts: &'a crate::ops::SampleOptions,
    pub history: &'a [u32],
    pub rng: &'a mut crate::ops::Sampler,
}

impl Layer {
    fn forward(
        &self,
        h: &Tensor,
        shape: Shape,
        index: usize,
        turns: &Turns,
        batch: &mut [Segment<'_>],
        scratch: &mut Scratch,
    ) -> CandleResult<Tensor> {
        let input = rms_norm(h, &self.attn_norm, shape.eps)?;
        let (q, k, v, qg) = self.project(&input, shape, turns)?;
        let mut outputs = Vec::with_capacity(batch.len());
        for seg in batch {
            let chunk = |t: &Tensor| t.narrow(0, seg.start, seg.rows)?.contiguous();
            let cache = &mut seg.ctx.caches[index];
            let at = cache.write(seg.ctx.position, &chunk(&k)?, &chunk(&v)?)?;
            if self.local && seg.selection.is_none() {
                seg.selection = cache.selection(at, seg.rows)?;
            }
            let selected = if self.local { seg.selection.as_ref() } else { None };
            outputs.push(candle_nn::fused::attention_gated_selected(
                &chunk(&q)?,
                &cache.attention_in(at + seg.rows, scratch)?,
                &chunk(&qg)?,
                at,
                1.0 / (shape.width as f32).sqrt(),
                selected,
                1,
            )?);
        }
        let attn = if outputs.len() == 1 {
            outputs.remove(0)
        } else {
            Tensor::cat(&outputs, 0)?
        };
        let projected = self.o.forward(&attn)?;
        let h = (h + rms_norm(&projected, &self.post_attn, 1e-8)?)?;
        let input = rms_norm(&h, &self.ffn_norm, shape.eps)?;
        let mid = candle_nn::fused::silu_mul(&self.ffn_gate.forward(&input)?, &self.up.forward(&input)?)?;
        let result = self.down.forward(&mid)?;
        h + rms_norm(&result, &self.post_ffn, 1e-8)?
    }
}

impl Glimmer {
    pub fn load(path: &Path, config: Config) -> Result<Self> {
        let mut file = File::open(path, &config.device, config.map_weights)?;
        file.target(config, path).map_err(|e| Error::format(path, e))
    }

    pub fn context(&self) -> Result<Context> {
        let (cfg, s) = (&self.config, self.shape);
        let caches = self
            .layers
            .iter()
            .map(|l| match (l.local, cfg.global_cache) {
                (false, GlobalCache::Int4) => Cache::compact(&l.device, s.kv, s.width, cfg.chunk),
                (false, GlobalCache::Fp8) => Cache::fp8(&l.device, s.kv, s.width, cfg.context),
                _ => Cache::new(
                    &l.device,
                    s.kv,
                    s.width,
                    cfg.context,
                    l.local.then_some(s.window),
                    cfg.chunk,
                ),
            })
            .collect::<CandleResult<_>>()
            .map_err(|e| Error::invalid(OP, e))?;
        let draft = self
            .draft
            .as_ref()
            .map(|d| d.caches(self))
            .transpose()
            .map_err(|e| Error::invalid(OP, e))?
            .unwrap_or_default();
        Ok(Context {
            caches,
            draft,
            position: 0,
            before: 0,
        })
    }

    pub fn resume(&self, ctx: &mut Context) -> Result<()> {
        for (cache, layer) in ctx.caches.iter_mut().zip(&self.layers) {
            cache.move_to(&layer.device).map_err(|e| Error::invalid(OP, e))?;
        }
        for cache in &mut ctx.draft {
            cache.move_to(&self.config.device).map_err(|e| Error::invalid(OP, e))?;
        }
        Ok(())
    }

    pub fn with_draft(mut self, path: &Path) -> Result<Self> {
        let mut f = File::open(path, &self.config.device, self.config.map_weights)?;
        self.draft = Some(dflash::Draft::read(&mut f, &self).map_err(|e| Error::format(path, e))?);
        Ok(self)
    }

    /// Run the pending anchor and any DFlash2 proposals. Only the accepted prefix enters the sequence. The last
    /// token returned is the next pending anchor, sampled from the target or the residual distribution.
    pub fn step(
        &self,
        ctx: &mut Context,
        anchor: u32,
        drafts: usize,
        opts: &crate::ops::SampleOptions,
        history: &[u32],
        rng: &mut crate::ops::Sampler,
    ) -> Result<Vec<u32>> {
        let mut jobs = [Decode {
            ctx,
            anchor,
            drafts,
            opts,
            history,
            rng,
        }];
        Ok(self.step_many(&mut jobs)?.remove(0))
    }

    /// Verify all scheduled drafts in one target pass. Weight projections run on the concatenated rows.
    /// Each request owns its own random stream, cache, and accepted prefix.
    pub(crate) fn step_many(&self, jobs: &mut [Decode<'_>]) -> Result<Vec<Vec<u32>>> {
        if jobs.is_empty() {
            return Ok(vec![]);
        }
        for j in jobs.iter() {
            crate::ops::sample::check(j.opts)?;
            if j.ctx.caches.len() != self.layers.len()
                || j.ctx.position >= self.config.context
                || j.anchor as usize >= self.shape.vocab
            {
                return Err(Error::invalid(OP, "invalid anchor or full context"));
            }
        }
        let mut proposals = Vec::with_capacity(jobs.len());
        let mut ids = Vec::new();
        let mut batch = Vec::with_capacity(jobs.len());
        for j in jobs.iter_mut() {
            let count = j.drafts.min(15).min(self.config.context - j.ctx.position - 1);
            let proposed = match &self.draft {
                Some(d) if count > 0 => d
                    .propose(self, j.ctx, j.anchor, count, j.opts.temperature, j.rng)
                    .map_err(|e| {
                        j.ctx.caches.clear();
                        Error::invalid(OP, e)
                    })?,
                _ => vec![],
            };
            let start = ids.len();
            ids.push(j.anchor);
            ids.extend(proposed.iter().map(|p| p.0));
            proposals.push(proposed);
            batch.push(Segment {
                ctx: j.ctx,
                start,
                rows: ids.len() - start,
                selection: None,
            });
        }
        let logits = self.run(&mut batch, &ids, true, None).map_err(|e| {
            for seg in &mut batch {
                seg.ctx.caches.clear()
            }
            Error::invalid(OP, e)
        })?;
        drop(batch);
        self.verify(jobs, &ids, logits, proposals).inspect_err(|_| {
            // The verifier may fail while reading an individual row. No caller may then continue
            // with full-block writes but only a partially updated cursor.
            for job in jobs {
                job.ctx.caches.clear();
            }
        })
    }

    fn verify(
        &self,
        jobs: &mut [Decode<'_>],
        ids: &[u32],
        logits: Tensor,
        proposals: Vec<Vec<dflash::Proposal>>,
    ) -> Result<Vec<Vec<u32>>> {
        let mut start = 0;
        let mut outputs = Vec::with_capacity(jobs.len());
        for (j, proposals) in jobs.iter_mut().zip(proposals) {
            let rows = 1 + proposals.len();
            j.ctx.before = j.ctx.position;
            j.ctx.position += rows;
            let selected = logits
                .narrow(0, start, rows)
                .and_then(|t| t.contiguous())
                .map_err(|e| Error::invalid(OP, e))?;
            let selected = crate::tensor::Tensor::from_candle(selected).map_err(|e| Error::invalid(OP, e))?;
            outputs.push(self.choose(j, selected, &ids[start..start + rows], &proposals)?);
            start += rows;
        }
        Ok(outputs)
    }

    fn choose(
        &self,
        j: &mut Decode<'_>,
        logits: crate::tensor::Tensor,
        tokens: &[u32],
        proposals: &[dflash::Proposal],
    ) -> Result<Vec<u32>> {
        use crate::ops::sample::{draw_sparse, penalized, speculate};
        let (ctx, rng, opts, history) = (&mut j.ctx, &mut j.rng, j.opts, j.history);
        let before = ctx.before;
        // Reuse Qwen4's device-side argmax and sparse top-k including any penalized tokens. Its fallback
        // reads the full row when tied boundary candidates could affect the distribution.
        use crate::ops::qwen4::context::{argmax_rows, Dists};
        let mut accepted = Vec::with_capacity(tokens.len());
        let terminal = |id: u32| {
            ["tokenizer.ggml.eot_token_id", "tokenizer.ggml.eos_token_id"]
                .iter()
                .any(|key| self.metadata.get(*key).and_then(|v| v.to_u32().ok()) == Some(id))
        };
        if opts.temperature == 0.0 && !penalized(opts) {
            for (i, id) in argmax_rows(&logits)?.into_iter().enumerate() {
                accepted.push(id);
                if terminal(id) || tokens.get(i + 1) != Some(&id) {
                    break;
                }
            }
        } else {
            let rows = Dists::new(&logits, opts, history, &tokens[1..])?;
            for (i, (draft, q)) in proposals.iter().enumerate() {
                let p = rows.row(i, &accepted)?;
                if let Some(next) = speculate(&p, q, *draft, rng.next_f64(), rng.next_f64()) {
                    accepted.push(next);
                    ctx.rollback(before + accepted.len())?;
                    return Ok(accepted);
                }
                accepted.push(*draft);
                if terminal(*draft) {
                    ctx.rollback(before + accepted.len())?;
                    return Ok(accepted);
                }
            }
            let p = rows.row(proposals.len(), &accepted)?;
            accepted.push(draw_sparse(&p, rng.next_f64()));
        }
        ctx.rollback(before + accepted.len())?;
        Ok(accepted)
    }

    /// Run one chunk. During speculative verification each row's logits are needed, in prefill only the last.
    pub fn forward(&self, ctx: &mut Context, ids: &[u32], all: bool) -> Result<Tensor> {
        self.forward_with(ctx, ids, all, None)
    }

    /// Feed a homogeneous segment of ordinary text or pre-normalized vision embeddings.
    pub(crate) fn forward_with(
        &self,
        ctx: &mut Context,
        ids: &[u32],
        all: bool,
        images: Option<&Tensor>,
    ) -> Result<Tensor> {
        if let Some(rows) = images {
            if rows.dims() != [ids.len(), self.shape.d]
                || rows.dtype() != DType::F32
                || ids.iter().any(|&id| id != 200092)
            {
                return Err(Error::invalid(OP, "invalid patch tokens or vision embeddings"));
            }
        }
        if ids.is_empty()
            || ids.len() > self.config.chunk.max(16)
            || ctx.position + ids.len() > self.config.context
            || ids.iter().any(|&id| id as usize >= self.shape.vocab)
            || ctx.caches.len() != self.layers.len()
        {
            return Err(Error::invalid(OP, "invalid chunk, context length, or token id"));
        }
        ctx.before = ctx.position;
        let logits = self
            .run(
                &mut [Segment {
                    ctx,
                    start: 0,
                    rows: ids.len(),
                    selection: None,
                }],
                ids,
                all,
                images,
            )
            .map_err(|e| {
                // A backend failure can leave some layers compacted. Refuse any further use of this context.
                ctx.caches.clear();
                Error::invalid(OP, e)
            })?;
        ctx.position += ids.len();
        Ok(logits)
    }

    fn run(&self, batch: &mut [Segment<'_>], ids: &[u32], all: bool, images: Option<&Tensor>) -> CandleResult<Tensor> {
        let h = if let Some(images) = images {
            images.contiguous()?.to_device(&self.layers[0].device)?
        } else {
            self.embeddings(ids)?
        };
        let mut taps = Vec::new();
        let (h, turns) = self.run_layers(batch, h, 0..self.layers.len(), &mut taps, &self.config.device)?;
        self.inject(batch, &taps, &turns)?;
        self.logits(h, all)
    }

    fn token_rows(&self, ids: &[u32], device: &Device) -> CandleResult<Tensor> {
        let source = match &self.embed {
            QMatMul::QTensor(t) => t.device(),
            QMatMul::Tensor(t) | QMatMul::TensorF16(t) => t.device().clone(),
        };
        let tokens = Tensor::from_slice(ids, ids.len(), &source)?;
        self.embed.embedding(&tokens)?.to_device(device)
    }

    fn embeddings(&self, ids: &[u32]) -> CandleResult<Tensor> {
        let first = &self.layers[0].device;
        let x = self.token_rows(ids, first)?;
        rms_norm(&x, &Tensor::ones(self.shape.d, DType::F32, first)?, self.shape.eps)
    }

    /// Each segment owns the stage's contiguous slice of layer caches. Draft taps use absolute layer numbers.
    fn run_layers(
        &self,
        batch: &mut [Segment<'_>],
        mut h: Tensor,
        range: std::ops::Range<usize>,
        taps: &mut Vec<Tensor>,
        destination: &Device,
    ) -> CandleResult<(Tensor, Turns)> {
        let shape = self.shape;
        let rows = h.dim(0)?;
        let turns_on = |batch: &[Segment<'_>], dev: &Device| {
            Turns::at(
                batch.iter().flat_map(|s| s.ctx.position..s.ctx.position + s.rows),
                rows,
                shape,
                dev,
            )
        };
        let mut turns = turns_on(batch, h.device())?;
        let longest = batch.iter().map(|s| s.ctx.position + s.rows).max().unwrap_or(0);
        let mut scratch = Scratch::new(longest);
        let base = range.start;
        for (i, layer) in self.layers[range].iter().enumerate() {
            if !h.device().same_device(&layer.device) {
                h = h.to_device(&layer.device)?;
                turns = turns_on(batch, &layer.device)?;
                scratch = Scratch::new(longest);
                for seg in batch.iter_mut() {
                    seg.selection = None;
                }
            }
            if self.draft.is_some() && dflash::TAPS.contains(&(base + i)) {
                taps.push(h.to_device(destination)?);
            }
            h = layer.forward(&h, shape, i, &turns, batch, &mut scratch)?;
        }
        Ok((h, turns))
    }

    fn inject(&self, batch: &mut [Segment<'_>], taps: &[Tensor], turns: &Turns) -> CandleResult<()> {
        if let Some(d) = &self.draft {
            for seg in batch.iter_mut() {
                let part = |t: &Tensor| t.narrow(0, seg.start, seg.rows)?.contiguous();
                let features = taps.iter().map(part).collect::<CandleResult<Vec<_>>>()?;
                let angles = Turns {
                    cos: part(&turns.cos)?,
                    sin: part(&turns.sin)?,
                };
                d.inject(&features, &angles, &mut seg.ctx.draft, seg.ctx.position)?;
            }
        }
        Ok(())
    }

    fn logits(&self, mut h: Tensor, all: bool) -> CandleResult<Tensor> {
        let shape = self.shape;
        if !all {
            h = h.narrow(0, h.dim(0)? - 1, 1)?;
        }
        let h = rms_norm(&h, &self.norm, shape.eps)?;
        let logits = self.head.forward(&h)?;
        (logits * (shape.scale / shape.cap))?.tanh()? * shape.cap
    }
}

#[cfg(test)]
mod tests;
