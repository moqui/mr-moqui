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

//! Load Muse Glimmer weights from one GGUF, with the metadata and tensors read from the same file handle (GL1).
use super::{Config, Glimmer, Layer, Shape};
use crate::weights::gguf::Source;
use candle_core::quantized::{
    gguf_file::{Content, Value},
    QMatMul, QTensor,
};
use candle_core::{Device, Result, Tensor};
use std::path::Path;

pub(super) struct File {
    pub content: Content,
    source: Source,
}

impl File {
    pub fn open(path: &Path, device: &Device, map: bool) -> crate::Result<Self> {
        let (content, source) = Source::open(path, device, map)?;
        Ok(Self { content, source })
    }

    pub fn value(&self, name: &str) -> Result<&Value> {
        self.content
            .metadata
            .get(name)
            .ok_or_else(|| candle_core::Error::Msg(format!("missing metadata {name}")))
    }

    pub fn tensor(&mut self, name: &str, dims: &[usize], device: &Device) -> Result<QTensor> {
        let info = self
            .content
            .tensor_infos
            .get(name)
            .ok_or_else(|| candle_core::Error::Msg(format!("missing tensor {name}")))?;
        if info.shape.dims() != dims {
            candle_core::bail!("{name} has shape {:?}, expected {dims:?}", info.shape.dims())
        }
        self.source.read(info, self.content.tensor_data_offset, device)
    }

    pub fn linear(&mut self, name: &str, out: usize, input: usize, device: &Device) -> Result<QMatMul> {
        QMatMul::from_qtensor(self.tensor(name, &[out, input], device)?)
    }

    pub fn dense(&mut self, name: &str, dims: &[usize], device: &Device) -> Result<Tensor> {
        self.tensor(name, dims, device)?.dequantize(device)
    }

    pub fn target(&mut self, config: Config) -> Result<Glimmer> {
        if self.value("general.architecture")?.to_string()? != "muse-glimmer" {
            candle_core::bail!("expected a muse-glimmer GGUF")
        }
        let meta = |k: &str| self.value(&format!("muse-glimmer.{k}"));
        let integer = |k: &str| -> Result<usize> { Ok(meta(k)?.to_u32()? as usize) };
        let n = integer("block_count")?;
        let ff = integer("feed_forward_length")?;
        let s = Shape {
            d: integer("embedding_length")?,
            heads: integer("attention.head_count")?,
            kv: integer("attention.head_count_kv")?,
            width: integer("attention.key_length")?,
            eps: meta("attention.layer_norm_rms_epsilon")?.to_f32()?,
            theta: meta("rope.freq_base_swa")?.to_f32()?,
            window: integer("attention.sliding_window")?,
            vocab: integer("vocab_size")?,
            scale: meta("logit_scale")?.to_f32()? as f64,
            cap: meta("final_logit_softcapping")?.to_f32()? as f64,
        };
        let pattern = meta("attention.sliding_window_pattern")?
            .to_vec()?
            .iter()
            .map(Value::to_bool)
            .collect::<Result<Vec<_>>>()?;
        if n == 0
            || n > 256
            || pattern.len() != n
            || s.kv == 0
            || s.heads == 0
            || !s.heads.is_multiple_of(s.kv)
            || s.heads > 256
            || !matches!(s.width, 64 | 128 | 256)
            || s.width != integer("attention.value_length")?
            || s.width != integer("rope.dimension_count")?
            || s.window == 0
            || s.window > 1_048_576
            || [s.d, s.vocab, ff].iter().any(|&size| size == 0 || size > 1_048_576)
            || [s.eps as f64, s.theta as f64, s.scale, s.cap]
                .iter()
                .any(|v| !v.is_finite() || *v <= 0.0)
        {
            candle_core::bail!("invalid Glimmer model dimensions, window, or scales")
        }
        if config.context == 0
            || config.context > integer("context_length")?.min(1_048_576)
            || !(1..=4096).contains(&config.chunk)
            || config.second.as_ref().is_some_and(|(_, count)| *count >= n)
        {
            candle_core::bail!("invalid Glimmer context, chunk or split")
        }
        let (d, h, k, w) = (s.d, s.heads * s.width, s.kv * s.width, s.width);
        let mut layers = Vec::with_capacity(n);
        for (i, local) in pattern.into_iter().enumerate() {
            let dev = config
                .second
                .as_ref()
                .filter(|(_, count)| i < *count)
                .map_or(&config.device, |(dev, _)| dev);
            let p = |key: &str| format!("blk.{i}.{key}.weight");
            layers.push(Layer {
                local,
                device: dev.clone(),
                attn_norm: self.dense(&p("attn_norm"), &[d], dev)?,
                q: self.linear(&p("attn_q"), h, d, dev)?,
                k: self.linear(&p("attn_k"), k, d, dev)?,
                v: self.linear(&p("attn_v"), k, d, dev)?,
                gate: self.linear(&p("attn_gate"), h, d, dev)?,
                q_norm: self.dense(&p("attn_q_norm"), &[w], dev)?,
                k_norm: self.dense(&p("attn_k_norm"), &[w], dev)?,
                o: self.linear(&p("attn_output"), d, h, dev)?,
                post_attn: self.dense(&p("post_attention_norm"), &[d], dev)?,
                ffn_norm: self.dense(&p("ffn_norm"), &[d], dev)?,
                up: self.linear(&p("ffn_up"), ff, d, dev)?,
                ffn_gate: self.linear(&p("ffn_gate"), ff, d, dev)?,
                down: self.linear(&p("ffn_down"), d, ff, dev)?,
                post_ffn: self.dense(&p("post_ffw_norm"), &[d], dev)?,
            });
        }
        Ok(Glimmer {
            shape: s,
            draft: None,
            embed: self.linear("token_embd.weight", s.vocab, d, &layers[0].device)?,
            head: self.linear("output.weight", s.vocab, d, &config.device)?,
            norm: self.dense("output_norm.weight", &[d], &config.device)?,
            layers,
            config,
            metadata: std::mem::take(&mut self.content.metadata).into_iter().collect(),
        })
    }
}
