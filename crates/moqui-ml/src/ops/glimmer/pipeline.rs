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

//! Split-device prompt processing for Muse Glimmer (plans/archive/Vulkan-Glimmer.md).
//! Each stage owns all the caches for its layers and visits the original chunks in order.
//! The residual and early DFlash taps cross the host once, as in Candle's Vulkan-to-Vulkan copy.

use super::{CandleResult, Context, Device, Error, Glimmer, GlobalCache, Result, Segment, Tensor, OP};
use std::sync::mpsc::sync_channel;
use std::thread;

struct Handoff {
    hidden: Tensor,
    taps: Vec<Tensor>,
}

// Divide only full 512-row chunks into complete projection tiles. INT4 must retain its page boundaries.
fn pipeline_width(chunk: usize, rows: usize, cache: GlobalCache) -> usize {
    if chunk == 512 && rows >= chunk && cache != GlobalCache::Int4 {
        if rows < 1024 {
            128
        } else {
            256
        }
    } else {
        chunk
    }
}

/// Each piece starts with a logical chunk length (zero for continuations). Never divide a partial
/// tail or split an FP8 chunk across the packed-conversion limit, which could change its kernel.
fn pieces(
    ids: &[u32],
    start: usize,
    chunk: usize,
    width: usize,
    cache: GlobalCache,
) -> impl Iterator<Item = (&[u32], usize)> {
    ids.chunks(chunk).enumerate().flat_map(move |(i, full)| {
        let at = start + i * chunk;
        let limit = super::placement::VULKAN_FP8_POSITIONS;
        let crossing = cache == GlobalCache::Fp8 && at < limit && at + full.len() > limit;
        let step = if full.len() == chunk && !crossing { width } else { chunk };
        full.chunks(step)
            .enumerate()
            .map(move |(index, p)| (p, if index == 0 { full.len() } else { 0 }))
    })
}

impl Context {
    /// Compact once at the logical chunk boundary, even if several pipeline steps will write it.
    /// Otherwise a rollover mid-chunk could drop keys needed to rewind the entire logical chunk.
    fn reserve_chunk(&mut self, rows: usize) -> CandleResult<()> {
        for cache in self.caches.iter_mut().chain(&mut self.draft) {
            cache.prepare(self.position, rows)?;
        }
        Ok(())
    }
}

impl Glimmer {
    pub(crate) fn pipeline_split(&self) -> Option<usize> {
        let (other, split) = self.config.second.as_ref()?;
        (*split > 0 && other.is_vulkan() && self.config.device.is_vulkan() && !other.same_device(&self.config.device))
            .then_some(*split)
    }

    /// Append a text span using the model's configured chunk boundaries. Only the last logits are returned.
    /// Poll on the calling thread before each chunk. An interrupt returns None. Discard the context after
    /// interruption or a device error: a rolling window may already have advanced on one device.
    pub(crate) fn prefill(
        &self,
        ctx: &mut Context,
        ids: &[u32],
        mut interrupted: impl FnMut() -> bool,
    ) -> Result<Option<Tensor>> {
        let chunk = self.config.chunk;
        if ids.is_empty()
            || ids.len() > self.config.context.saturating_sub(ctx.position)
            || ids.iter().any(|&id| id as usize >= self.shape.vocab)
            || ctx.caches.len() != self.layers.len()
            || chunk == 0
        {
            return Err(Error::invalid(OP, "invalid prompt, context length, or token id"));
        }
        if interrupted() {
            return Ok(None);
        }
        let width = pipeline_width(chunk, ids.len(), self.config.global_cache);
        if let Some(split) = self
            .pipeline_split()
            .filter(|_| ids.len() > chunk || (ids.len() == chunk && width < chunk))
        {
            return self
                .pipeline(ctx, ids, split, width, interrupted)
                .map_err(|e| Error::invalid(OP, e));
        }
        let mut last = None;
        for piece in ids.chunks(chunk) {
            if last.is_some() && interrupted() {
                ctx.caches.clear();
                return Ok(None);
            }
            last = Some(self.forward(ctx, piece, false)?);
        }
        Ok(last)
    }

    fn pipeline(
        &self,
        ctx: &mut Context,
        ids: &[u32],
        split: usize,
        width: usize,
        mut interrupted: impl FnMut() -> bool,
    ) -> CandleResult<Option<Tensor>> {
        // Leave the original context invalid until both stages finish. A split or partially overwritten
        // cache must not be usable, including after a panic. There is no second copy of any layer's KV.
        let mut early = Context {
            caches: std::mem::take(&mut ctx.caches),
            draft: Vec::new(),
            position: ctx.position,
            before: ctx.position,
        };
        let mut late = Context {
            caches: early.caches.split_off(split),
            draft: std::mem::take(&mut ctx.draft),
            position: ctx.position,
            before: ctx.position,
        };
        let chunk = self.config.chunk;
        let start = ctx.position;
        let pieces = || pieces(ids, start, chunk, width, self.config.global_cache);
        let done = thread::scope(|scope| {
            // No queued chunks. While the caller runs the suffix, the producer prepares just the next
            // prefix. Dropping the receiver on cancellation or an error always unblocks a waiting send.
            let (send, recv) = sync_channel(0);
            let prefix = &mut early;
            let worker = thread::Builder::new().name("glimmer-prefill".into()).spawn_scoped(
                scope,
                move || -> CandleResult<()> {
                    for (piece, original) in pieces() {
                        if original > piece.len() {
                            prefix.reserve_chunk(original)?;
                        }
                        let h = self.embeddings(piece)?;
                        let mut taps = Vec::new();
                        let mut batch = [Segment {
                            ctx: prefix,
                            start: 0,
                            rows: piece.len(),
                            selection: None,
                        }];
                        let (h, _) = self.run_layers(&mut batch, h, 0..split, &mut taps, &Device::Cpu)?;
                        let hidden = h.to_device(&Device::Cpu)?;
                        prefix.position += piece.len();
                        if send.send(Handoff { hidden, taps }).is_err() {
                            break;
                        }
                    }
                    Ok(())
                },
            )?;
            let result = (|| {
                let device = &self.config.device;
                for (piece, original) in pieces() {
                    if original > 0 && late.position != start && interrupted() {
                        return Ok(None);
                    }
                    let Ok(Handoff { hidden, mut taps }) = recv.recv() else {
                        // Propagate the producer's error after joining.
                        break;
                    };
                    if original > 0 {
                        late.before = late.position;
                        if original > piece.len() {
                            late.reserve_chunk(original)?;
                        }
                    }
                    let h = hidden.to_device(device)?;
                    for t in &mut taps {
                        *t = t.to_device(device)?;
                    }
                    let mut batch = [Segment {
                        ctx: &mut late,
                        start: 0,
                        rows: piece.len(),
                        selection: None,
                    }];
                    let (h, turns) = self.run_layers(&mut batch, h, split..self.layers.len(), &mut taps, device)?;
                    self.inject(&mut batch, &taps, &turns)?;
                    late.position += piece.len();
                    if late.position == ctx.position + ids.len() {
                        return self.logits(h, false).map(Some);
                    }
                }
                Ok(None)
            })();
            drop(recv);
            worker
                .join()
                .map_err(|_| candle_core::Error::Msg("Glimmer prefix worker panicked".into()))??;
            result
        })?;
        if done.is_some() {
            early.caches.append(&mut late.caches);
            late.caches = early.caches;
            *ctx = late;
        }
        Ok(done)
    }
}

#[cfg(test)]
#[path = "pipeline_tests.rs"]
mod tests;
