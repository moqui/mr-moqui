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

//! Mistral 5 Nano Preview text trunk. Three residual streams, interleaved
//! GDP and indexed multi-query attention, and latent MXFP4 experts. Layer
//! 40 is a next-token draft, separate from the forty target layers.
mod gdp;
mod moe;
mod mqa;
pub(crate) mod placement;
#[cfg(test)]
mod tests;
mod weights;

use crate::error::{Error, Result};
use candle_core::{
    quantized::{gguf_file::Value, QMatMul},
    Device, Module, Result as CandleResult, Tensor,
};
use candle_nn::ops::rms_norm;
use std::{collections::BTreeMap, path::Path};
use weights::Weights;

const OP: &str = "NemoChonk";
fn dense(i: usize) -> usize {
    if matches!(i, 0 | 1 | 38 | 39) {
        12288
    } else {
        0
    }
}
fn routed(i: usize) -> usize {
    if matches!(i,3..=5|7..=10|12..=15|17..=20|22..=25|27..=30|32..=34|36|37|40) {
        4096
    } else {
        0
    }
}
fn heads(i: usize) -> usize {
    usize::from(matches!(i, 3 | 7 | 12 | 17 | 22 | 27 | 32 | 36 | 40))
}

struct Read {
    projection: Tensor,
    norm: Tensor,
}
impl Read {
    fn load(w: &mut Weights<'_>, i: usize, branch: &str, norm: &str) -> CandleResult<Self> {
        Ok(Self {
            projection: w.tensor(&format!("blk.{i}.hc_{branch}_read.weight"))?.reshape((3, 1))?,
            norm: w.tensor(&format!("blk.{i}.{norm}_norm.weight"))?.reshape(3072)?,
        })
    }
    fn apply(&self, streams: &Tensor) -> CandleResult<Tensor> {
        let x = streams.matmul(&self.projection)?.reshape(((), 3072))?;
        rms_norm(&x, &self.norm, 1e-5)
    }
}

struct Residual {
    read: Read,
    mix: Tensor,
    write: Tensor,
}
impl Residual {
    fn load(w: &mut Weights<'_>, i: usize, branch: &str) -> CandleResult<Self> {
        Ok(Self {
            read: Read::load(w, i, branch, branch)?,
            mix: w
                .tensor(&format!("blk.{i}.hc_{branch}_mix.weight"))?
                .reshape((3, 3))?
                .t()?
                .contiguous()?,
            write: w
                .tensor(&format!("blk.{i}.hc_{branch}_write.weight"))?
                .reshape((1, 3))?,
        })
    }
    fn update(&self, streams: &Tensor, x: &Tensor) -> CandleResult<Tensor> {
        streams.matmul(&self.mix)? + x.reshape(((), 1))?.broadcast_mul(&self.write)?
    }
}

enum Attention {
    Gdp(Box<gdp::Gdp>),
    Mqa(Box<mqa::Mqa>),
}
struct Ffn {
    residual: Residual,
    dense: moe::Dense,
    routed: Option<moe::Routed>,
}
struct Layer {
    residual: Residual,
    attn: Attention,
    ffn: Option<Ffn>,
}
#[derive(Clone)]
enum Memory {
    Gdp(gdp::State),
    Mqa(mqa::State),
}

impl Layer {
    fn forward(&self, streams: &Tensor, cache: &mut Memory) -> CandleResult<Tensor> {
        let x = self.residual.read.apply(streams)?;
        let update = match (&self.attn, cache) {
            (Attention::Gdp(g), Memory::Gdp(s)) => g.forward(&x, s)?,
            (Attention::Mqa(a), Memory::Mqa(s)) => a.forward(&x, s)?,
            _ => candle_core::bail!("inconsistent NemoChonk attention state"),
        };
        let after = self.residual.update(streams, &update)?;
        let Some(ffn) = &self.ffn else { return Ok(after) };
        let x = ffn.residual.read.apply(&after)?;
        let mut y = ffn.dense.forward(&x)?;
        if let Some(r) = &ffn.routed {
            y = (y + r.forward(&r.read.apply(streams)?)?)?;
        }
        ffn.residual.update(&after, &y)
    }
}

pub(crate) struct NemoChonk {
    pub metadata: BTreeMap<String, Value>,
    embedding: QMatMul,
    layers: Vec<Layer>,
    head: Read,
    output: QMatMul,
    device: Device,
    context: usize,
    chunk: usize,
}

#[derive(Clone)]
pub(crate) struct Context {
    pub position: usize,
    states: Vec<Memory>,
}

impl Context {
    pub fn bytes(&self) -> u64 {
        placement::cache_bytes(self.position)
    }
}

impl NemoChonk {
    pub fn load(paths: [&Path; 2], config: placement::Config, map: bool) -> Result<Self> {
        Self::build(paths, config, map).map_err(|e| Error::invalid(OP, e))
    }
    fn build(paths: [&Path; 2], config: placement::Config, map: bool) -> CandleResult<Self> {
        let mut w = Weights::open(paths, &config.device, map)?;
        let embedding = w.matrix("token_embd.weight", &[262144, 3072], &Device::Cpu)?;
        let output = w.matrix("output.weight", &[262144, 3072], &config.device)?;
        let head = Read {
            projection: w.tensor("hc_head_read.weight")?.reshape((3, 1))?,
            norm: w.tensor("output_norm.weight")?.reshape(3072)?,
        };
        let mut layers = Vec::new();
        let mut expert = 0;
        for i in 0..40 {
            let residual = Residual::load(&mut w, i, "attn")?;
            let attn = if heads(i) == 1 {
                Attention::Mqa(Box::new(mqa::Mqa::load(&mut w, i)?))
            } else {
                Attention::Gdp(Box::new(gdp::Gdp::load(&mut w, i)?))
            };
            let ffn = if dense(i) > 0 || routed(i) > 0 {
                let path = if routed(i) > 0 {
                    let device = config.expert_device(expert);
                    expert += 1;
                    Some(moe::Routed::load(&mut w, i, device)?)
                } else {
                    None
                };
                Some(Ffn {
                    residual: Residual::load(&mut w, i, "ffn")?,
                    dense: moe::Dense::load(&mut w, i, path.is_some())?,
                    routed: path,
                })
            } else {
                None
            };
            layers.push(Layer { residual, attn, ffn });
        }
        let [(first, _), _] = w.shards;
        Ok(Self {
            metadata: first.metadata.into_iter().collect(),
            embedding,
            layers,
            head,
            output,
            device: config.device,
            context: config.context,
            chunk: config.chunk,
        })
    }
    pub fn context(&self) -> Context {
        Context {
            position: 0,
            states: self
                .layers
                .iter()
                .map(|l| match &l.attn {
                    Attention::Gdp(_) => Memory::Gdp(Default::default()),
                    Attention::Mqa(_) => Memory::Mqa(Default::default()),
                })
                .collect(),
        }
    }

    fn forward(&self, ctx: &mut Context, ids: &[u32], poll: &mut impl FnMut() -> bool) -> CandleResult<Option<Tensor>> {
        let emb = self
            .embedding
            .embedding(&Tensor::new(ids, &Device::Cpu)?)?
            .to_device(&self.device)?;
        let mut streams = emb.reshape(((), 1))?.repeat((1, 3))?;
        for (l, state) in self.layers.iter().zip(&mut ctx.states) {
            if poll() {
                return Ok(None);
            }
            streams = l.forward(&streams, state)?;
        }
        ctx.position += ids.len();
        let last = streams.narrow(0, (ids.len() - 1) * 3072, 3072)?.contiguous()?;
        self.output.forward(&self.head.apply(&last)?).map(Some)
    }
    pub fn prefill(&self, ctx: &mut Context, ids: &[u32], mut poll: impl FnMut() -> bool) -> Result<Option<Tensor>> {
        if ctx.states.len() != self.layers.len()
            || ids.is_empty()
            || ids.len() > self.context.saturating_sub(ctx.position)
            || ids.iter().any(|&v| v >= 262144)
        {
            return Err(Error::invalid(OP, "invalid token, context or prompt length"));
        }
        let mut out = None;
        for chunk in ids.chunks(self.chunk) {
            match self.forward(ctx, chunk, &mut poll) {
                Ok(Some(t)) => out = Some(t),
                res => {
                    // A partial recurrence cannot be resumed. Invalidate the
                    // interrupted context without changing any snapshots.
                    ctx.states.clear();
                    return res.map_err(|e| Error::invalid(OP, e));
                }
            }
        }
        Ok(out)
    }
}
