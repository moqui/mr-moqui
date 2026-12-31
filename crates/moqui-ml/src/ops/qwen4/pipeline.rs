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

//! Text prefill across a contiguous Vulkan layer split. Only the worker touches the
//! prefix caches. The caller runs the suffix while the worker prepares the next chunk.

use super::{no_engram, DType, Device, Error, OpContext, Qwen4, Qwen4State, Result, Segment, Tensor, Turns, OP};
use std::{sync::mpsc::sync_channel, thread};

struct Handoff {
    residual: Tensor,
    engram: Option<Tensor>,
}

impl Qwen4 {
    /// Leave short prompts, a single device and non-Vulkan backends on the ordinary path.
    pub(crate) fn pipeline_split(&self, rows: usize) -> Option<usize> {
        if self.prefill_chunk == 0 || rows <= self.prefill_chunk || !self.device.is_vulkan() {
            return None;
        }
        let first = &self.layers.first()?.device;
        if !first.is_vulkan() || first.same_device(&self.device) {
            return None;
        }
        let split = self.layers.iter().take_while(|l| l.device.same_device(first)).count();
        (split < self.layers.len() && self.layers[split..].iter().all(|l| l.device.same_device(&self.device)))
            .then_some(split)
    }

    /// Run complete original chunks and a possible partial tail. A failed stage leaves
    /// the state unusable, since the two devices may have advanced by different amounts.
    pub(crate) fn pipeline(&self, ids: &[u32], state: &mut Qwen4State, split: usize) -> Result<Tensor> {
        self.pipeline_with(ids, state, split, |_, _, _| Ok(()))
    }

    /// Consume the suffix's residual on the primary before releasing each chunk.
    pub(crate) fn pipeline_with(
        &self,
        ids: &[u32],
        state: &mut Qwen4State,
        split: usize,
        mut consume: impl FnMut(&[u32], &Tensor, &super::Images) -> Result<()>,
    ) -> Result<Tensor> {
        if state.mixers.len() != self.layers.len() || state.ple.len() != self.layers.len() {
            return Err(Error::invalid(OP, "incomplete decoder state"));
        }
        state.images.enter(&[], state.len, ids.len())?;
        // A previous verification trail cannot rewind partially advanced layers.
        state.checkpoint = None;
        let mut mixers = std::mem::take(&mut state.mixers);
        let mut ple = std::mem::take(&mut state.ple);
        let (early, late) = mixers.split_at_mut(split);
        let (early_ple, late_ple) = ple.split_at_mut(split);
        let history = &mut state.history;
        let images = &state.images;
        let chunk = self.prefill_chunk;
        let res = thread::scope(|scope| -> Result<Tensor> {
            // A rendezvous bounds the extra memory to one handoff. On any suffix
            // error the receiver drops before scope joins the worker, unblocking it.
            let (send, recv) = sync_channel(0);
            let worker = thread::Builder::new()
                .name("qwen4-prefill".into())
                .spawn_scoped(scope, move || -> Result<()> {
                    for tokens in ids.chunks(chunk) {
                        let rows: Vec<_> = tokens.iter().copied().map(u64::from).collect();
                        let emb = self.embed.gather(&rows, &self.layers[0].device)?;
                        let res = self.initial(&emb, tokens.len())?;
                        let engram = match &self.engram {
                            Some(e) => Some(e.table.gather(&history.rows(&e.hash, tokens), &Device::Cpu)?),
                            None => None,
                        };
                        let mut batch = [Segment {
                            start: 0,
                            len: tokens.len(),
                            turns: Turns::new(&self.rope, images),
                            mixers: early,
                            ple: early_ple,
                            check: None,
                        }];
                        let h = self.run_layers(
                            &mut batch,
                            0,
                            res,
                            || Ok((engram.clone().ok_or_else(no_engram)?, None)),
                            &mut |_, _| {},
                        )?;
                        let residual = (|| h.to_dtype(DType::F16)?.to_device(&Device::Cpu))().op(OP, &[("res", &h)])?;
                        if send.send(Handoff { residual, engram }).is_err() {
                            break;
                        }
                    }
                    Ok(())
                })
                .map_err(|e| Error::invalid(OP, e))?;
            let mut last = None;
            for (Handoff { residual, engram }, tokens) in recv.into_iter().zip(ids.chunks(chunk)) {
                let res =
                    (|| residual.to_device(&self.device)?.to_dtype(DType::F32))().op(OP, &[("res", &residual)])?;
                let len = res.dim(0).op(OP, &[("res", &res)])?;
                let mut batch = [Segment {
                    start: 0,
                    len,
                    turns: Turns::new(&self.rope, images),
                    mixers: late,
                    ple: late_ple,
                    check: None,
                }];
                let h = self.run_layers(
                    &mut batch,
                    split,
                    res,
                    || Ok((engram.clone().ok_or_else(no_engram)?, None)),
                    &mut |_, _| {},
                )?;
                consume(tokens, &h, images)?;
                last = Some(h);
            }
            worker
                .join()
                .map_err(|_| Error::invalid(OP, "prefill worker panicked"))??;
            last.ok_or_else(|| Error::invalid(OP, "empty pipeline"))
        })?;
        let n = res.dim(0).op(OP, &[("res", &res)])?;
        let row = res.narrow(0, n - 1, 1).op(OP, &[("res", &res)])?;
        let logits = self.output.forward(&self.head_hc.mix(&row)?.mixed)?;
        state.mixers = mixers;
        state.ple = ple;
        state.len += ids.len();
        Ok(logits)
    }
}
