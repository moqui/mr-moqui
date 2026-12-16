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

//! A context parked in host memory ([`Parked`]), so its caches on the device can hold another: its recurrent states,
//! pending pairs and logits copied down, and its attention caches (the main model's and the block's, with their
//! indexers' block keys) to its length. [`Parked::resume`] writes them into the caches of a context on the device and
//! gives a context as the parked one stood, sharing those caches (as a snapshot does: of a context and the snapshots
//! and resumed contexts that share its caches only one goes on).
//!
//! A conversation's contexts share caches (a snapshot where its messages end and the whole of it), so a context that
//! shares a parked one's caches and lies within them takes that copy rather than its own ([`Context::park`]).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use super::{Context, HeldImage, ImageSpan, OP};
use crate::error::{Error, OpContext, Result};
use crate::ops::qwen4::attention::AttentionState;
use crate::ops::qwen4::model::{Mixer, MixerState, Qwen4};
use crate::tensor::Tensor;

/// Names a context's caches, which its snapshots and the contexts resumed into them share.
static CACHES: AtomicU64 = AtomicU64::new(1);

/// A new name for caches just allocated.
pub(super) fn new_caches() -> u64 {
    CACHES.fetch_add(1, Ordering::Relaxed)
}

/// An attention layer's cache on the host: its first `len` positions `(2, kv_heads, len, head_dim)` and its indexer's
/// complete blocks `(len / block, dim)`.
#[derive(Debug)]
struct HostCache {
    cache: candle_core::Tensor,
    blocks: Option<candle_core::Tensor>,
    len: usize,
}

/// The attention caches of a parked context, which others of its conversation may share.
#[derive(Debug)]
struct HostCaches {
    /// The caches they were copied from.
    from: u64,
    /// Per main layer, for those with attention.
    layers: Vec<Option<HostCache>>,
    mtp: Option<HostCache>,
    bytes: u64,
}

/// A context parked in host memory (see the module's notes).
#[derive(Debug, Clone)]
pub struct Parked {
    /// The context with its tensors on the host, its attention caches and block keys left out (in `caches`).
    context: Context,
    caches: Arc<HostCaches>,
    /// The devices of the context's tensors, in [`each_tensor`]'s order.
    devices: Vec<candle_core::Device>,
    bytes: u64,
}

fn candle_of(t: &Tensor) -> Result<&candle_core::Tensor> {
    t.as_candle()
        .ok_or_else(|| Error::op(OP, &[("t", t)], "parking needs candle's tensors"))
}

fn fail(e: candle_core::Error) -> Error {
    Error::op(OP, &[], e)
}

fn wrap(t: candle_core::Tensor) -> Result<Tensor> {
    Tensor::from_candle(t).op(OP, &[])
}

fn bytes_of(t: &candle_core::Tensor) -> u64 {
    (t.elem_count() * t.dtype().size_in_bytes()) as u64
}

/// A compact copy of `t` on the host.
fn to_host(t: &candle_core::Tensor) -> Result<candle_core::Tensor> {
    t.force_contiguous()
        .and_then(|c| c.to_device(&candle_core::Device::Cpu))
        .map_err(fail)
}

/// A copy of host tensor `t` on `device` (its own storage on the CPU too, which a decode step updates in place).
fn to_device(t: &candle_core::Tensor, device: &candle_core::Device) -> Result<candle_core::Tensor> {
    if device.is_cpu() {
        t.force_contiguous().map_err(fail)
    } else {
        t.to_device(device).map_err(fail)
    }
}

/// An empty tensor where a parked context's cache was.
fn left_out() -> Result<Tensor> {
    wrap(candle_core::Tensor::zeros(0, candle_core::DType::F32, &candle_core::Device::Cpu).map_err(fail)?)
}

/// The context's tensors that are its own (not its caches), in an order parking and resuming share.
fn each_tensor(c: &mut Context, f: &mut dyn FnMut(&mut Tensor) -> Result<()>) -> Result<()> {
    for mixer in &mut c.state.mixers {
        match mixer {
            MixerState::Linear(d) => {
                f(&mut d.conv)?;
                f(&mut d.s)?;
            }
            MixerState::Full(a) => {
                if let Some(ix) = &mut a.index {
                    f(&mut ix.tail)?;
                }
            }
        }
    }
    for ple in c.state.ple.iter_mut().flatten() {
        f(&mut ple.0)?;
    }
    if let Some(ix) = c.mtp.as_mut().and_then(|m| m.attn.index.as_mut()) {
        f(&mut ix.tail)?;
    }
    if let Some(l) = &mut c.logits {
        f(l)?;
    }
    if let Some(h) = &mut c.last_h {
        f(h)?;
    }
    for h in &mut c.pend_h {
        f(h)?;
    }
    Ok(())
}

/// The block an attention layer's indexer pools, where it has one.
fn block_of(mixer: &Mixer) -> Option<usize> {
    match mixer {
        Mixer::Full(a) => a.indexer.as_ref().map(|ix| ix.block),
        Mixer::Linear(_) => None,
    }
}

impl HostCache {
    /// `a`'s cache to its length on the host, and its indexer's complete blocks (of `block` positions).
    fn of(a: &AttentionState, block: Option<usize>) -> Result<HostCache> {
        let cache = candle_of(&a.cache)?;
        let cache = to_host(&cache.narrow(2, 0, a.len).map_err(fail)?)?;
        let blocks = match (&a.index, block) {
            (Some(ix), Some(block)) => {
                let blocks = candle_of(&ix.blocks)?;
                Some(to_host(&blocks.narrow(0, 0, ix.len / block).map_err(fail)?)?)
            }
            _ => None,
        };
        Ok(HostCache {
            cache,
            blocks,
            len: a.len,
        })
    }

    fn bytes(&self) -> u64 {
        bytes_of(&self.cache) + self.blocks.as_ref().map_or(0, bytes_of)
    }

    /// Whether it holds `a`'s positions.
    fn holds(&self, a: &AttentionState) -> bool {
        a.len <= self.len
    }

    /// Writes the first positions of `a` (a parked context's state) into `slot`'s cache and block keys, which `a`
    /// then shares.
    fn write(&self, a: &mut AttentionState, slot: &AttentionState, block: Option<usize>) -> Result<()> {
        let into = candle_of(&slot.cache)?;
        if a.len > into.dim(2).map_err(fail)? {
            return Err(Error::op(
                OP,
                &[],
                "the cache resumed into is shorter than the parked context",
            ));
        }
        if a.len > 0 {
            let part = self
                .cache
                .narrow(2, 0, a.len)
                .and_then(|p| p.contiguous())
                .map_err(fail)?;
            into.slice_set(&to_device(&part, into.device())?, 2, 0).map_err(fail)?;
        }
        a.cache = slot.cache.clone();
        if let (Some(ix), Some(into_ix), Some(blocks), Some(block)) = (&mut a.index, &slot.index, &self.blocks, block) {
            let into = candle_of(&into_ix.blocks)?;
            let n = ix.len / block;
            if n > 0 {
                let part = blocks.narrow(0, 0, n).map_err(fail)?;
                into.slice_set(&to_device(&part, into.device())?, 0, 0).map_err(fail)?;
            }
            ix.blocks = into_ix.blocks.clone();
        }
        Ok(())
    }
}

impl HostCaches {
    fn of(model: &Qwen4, c: &Context) -> Result<HostCaches> {
        let mut layers = Vec::with_capacity(c.state.mixers.len());
        for (mixer, layer) in c.state.mixers.iter().zip(&model.layers) {
            layers.push(match mixer {
                MixerState::Full(a) => Some(HostCache::of(a, block_of(&layer.mixer))?),
                MixerState::Linear(_) => None,
            });
        }
        let mtp = match (&c.mtp, &model.mtp) {
            (Some(m), Some(block)) => Some(HostCache::of(&m.attn, block_of(&block.layer.mixer))?),
            _ => None,
        };
        let bytes = layers.iter().flatten().chain(&mtp).map(HostCache::bytes).sum();
        Ok(HostCaches {
            from: c.caches,
            layers,
            mtp,
            bytes,
        })
    }

    /// Whether these hold `c`'s positions: copied from its caches, as far as it goes.
    fn hold(&self, c: &Context) -> bool {
        let layers = c.state.mixers.iter().zip(&self.layers).all(|(m, h)| match (m, h) {
            (MixerState::Full(a), Some(h)) => h.holds(a),
            (MixerState::Linear(_), None) => true,
            _ => false,
        });
        let mtp = match (&c.mtp, &self.mtp) {
            (Some(m), Some(h)) => h.holds(&m.attn),
            (None, None) => true,
            _ => false,
        };
        self.from == c.caches && self.layers.len() == c.state.mixers.len() && layers && mtp
    }
}

impl Context {
    /// This context parked in host memory. With `sharing`, a context of the same caches parked with it (the whole of
    /// a conversation, this its snapshot where the messages end), its copy of the caches is taken where it holds this
    /// context's places, tokens and images, rather than a copy of its own.
    pub fn park(&self, model: &Qwen4, sharing: Option<&Parked>) -> Result<Parked> {
        let shared = sharing.filter(|p| p.caches.hold(self) && p.context.begins_with(self));
        let caches = match shared {
            Some(p) => Arc::clone(&p.caches),
            None => Arc::new(HostCaches::of(model, self)?),
        };
        let mut context = self.clone();
        context.state.checkpoint = None;
        for mixer in &mut context.state.mixers {
            if let MixerState::Full(a) = mixer {
                leave_out(a)?;
            }
        }
        if let Some(m) = &mut context.mtp {
            leave_out(&mut m.attn)?;
        }
        let mut devices = Vec::new();
        let mut bytes = 0;
        each_tensor(&mut context, &mut |t| {
            let c = candle_of(t)?;
            devices.push(c.device().clone());
            let host = to_host(c)?;
            bytes += bytes_of(&host);
            *t = wrap(host)?;
            Ok(())
        })?;
        Ok(Parked {
            context,
            caches,
            devices,
            bytes,
        })
    }
}

fn leave_out(a: &mut AttentionState) -> Result<()> {
    a.cache = left_out()?;
    if let Some(ix) = &mut a.index {
        ix.blocks = left_out()?;
    }
    Ok(())
}

impl Parked {
    /// The tokens the parked context had run.
    pub fn tokens(&self) -> &[u32] {
        self.context.tokens()
    }

    /// The images among them ([`Context::images`]).
    pub fn images(&self) -> &[HeldImage] {
        self.context.images()
    }

    /// [`Context::common`] of the parked context.
    pub fn common(&self, tokens: &[u32], images: &[ImageSpan]) -> usize {
        self.context.common(tokens, images)
    }

    /// [`Context::common_held`] of the parked context.
    pub fn common_held(&self, tokens: &[u32], images: &[HeldImage]) -> usize {
        self.context.common_held(tokens, images)
    }

    /// The token it had decided after them.
    pub fn pending(&self) -> Option<u32> {
        self.context.pending()
    }

    pub fn len(&self) -> usize {
        self.context.len()
    }

    pub fn is_empty(&self) -> bool {
        self.context.is_empty()
    }

    /// Host bytes of its own: its recurrent states, pending pairs and logits.
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// Host bytes of its copy of the caches, which others parked with it may share.
    pub fn cache_bytes(&self) -> u64 {
        self.caches.bytes
    }

    /// Whether this and `other` share their copy of the caches.
    pub fn shares_caches(&self, other: &Parked) -> bool {
        Arc::ptr_eq(&self.caches, &other.caches)
    }

    /// The parked context back on the device, in `slot`'s caches (a context of `model`'s, or a snapshot of one): its
    /// positions written into them, its states copied up. It shares `slot`'s caches, and holds them; `slot` and the
    /// others sharing them are not to go on.
    pub fn resume(&self, model: &Qwen4, slot: &Context) -> Result<Context> {
        if slot.max_len < self.context.len() {
            return Err(Error::op(
                OP,
                &[],
                format!(
                    "a parked context of {} tokens does not fit a context of {}",
                    self.context.len(),
                    slot.max_len
                ),
            ));
        }
        if slot.state.mixers.len() != self.context.state.mixers.len()
            || slot.mtp.is_some() != self.context.mtp.is_some()
        {
            return Err(Error::op(OP, &[], "the parked context is another model's"));
        }
        let mut context = self.context.clone();
        for (i, (mixer, into)) in context.state.mixers.iter_mut().zip(&slot.state.mixers).enumerate() {
            match (mixer, into, &self.caches.layers[i]) {
                (MixerState::Full(a), MixerState::Full(into), Some(host)) => {
                    host.write(a, into, block_of(&model.layers[i].mixer))?
                }
                (MixerState::Linear(_), MixerState::Linear(_), None) => {}
                _ => return Err(Error::op(OP, &[], "the parked context is another model's")),
            }
        }
        if let (Some(m), Some(into), Some(host), Some(block)) =
            (&mut context.mtp, &slot.mtp, &self.caches.mtp, &model.mtp)
        {
            host.write(&mut m.attn, &into.attn, block_of(&block.layer.mixer))?;
        }
        let mut devices = self.devices.iter();
        each_tensor(&mut context, &mut |t| {
            let device = devices
                .next()
                .ok_or_else(|| Error::op(OP, &[], "the parked context's tensors changed"))?;
            *t = wrap(to_device(candle_of(t)?, device)?)?;
            Ok(())
        })?;
        context.max_len = slot.max_len;
        context.caches = slot.caches;
        Ok(context)
    }
}
