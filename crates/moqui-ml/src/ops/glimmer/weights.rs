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
use super::{Config, Glimmer, Layer, Projections, Shape};
use crate::weights::gguf::Source;
use candle_core::quantized::{
    gguf_file::{Content, TensorInfo, Value},
    GgmlDType, QMatMul, QTensor,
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
        // Some DFlash exports pad every GGML shape to four dimensions. GGUF dimensions
        // are reversed on read, so only leading singleton dimensions can be omitted.
        let shape = info.shape.dims();
        if !shape.ends_with(dims) || !shape[..shape.len() - dims.len()].iter().all(|&d| d == 1) {
            candle_core::bail!("{name} has shape {shape:?}, expected {dims:?}")
        }
        let view = TensorInfo {
            shape: dims.into(),
            ggml_dtype: info.ggml_dtype,
            offset: info.offset,
        };
        self.source.read(&view, self.content.tensor_data_offset, device)
    }

    pub fn linear(&mut self, name: &str, out: usize, input: usize, device: &Device) -> Result<QMatMul> {
        QMatMul::from_qtensor(self.tensor(name, &[out, input], device)?)
    }

    pub fn dense(&mut self, name: &str, dims: &[usize], device: &Device) -> Result<Tensor> {
        self.tensor(name, dims, device)?.dequantize(device)
    }

    fn geometry(&self) -> Result<(Shape, usize, Vec<bool>)> {
        if self.value("general.architecture")?.to_string()? != "muse-glimmer" {
            candle_core::bail!("expected a muse-glimmer GGUF")
        }
        let meta = |k: &str| self.value(&format!("muse-glimmer.{k}"));
        let integer = |k: &str| -> Result<usize> { Ok(meta(k)?.to_u32()? as usize) };
        let n = integer("block_count")?;
        let ff = integer("feed_forward_length")?;
        // Some GGUF writers omit derived dimensions and use the common rope base
        // for sliding-window layers. Only default absent fields, never malformed ones.
        let optional = |k: &str| self.content.metadata.get(&format!("muse-glimmer.{k}"));
        let s = Shape {
            d: integer("embedding_length")?,
            heads: integer("attention.head_count")?,
            kv: integer("attention.head_count_kv")?,
            width: integer("attention.key_length")?,
            eps: meta("attention.layer_norm_rms_epsilon")?.to_f32()?,
            theta: optional("rope.freq_base_swa")
                .map_or_else(|| meta("rope.freq_base"), Ok)?
                .to_f32()?,
            window: integer("attention.sliding_window")?,
            vocab: match optional("vocab_size") {
                Some(v) => v.to_u32()? as usize,
                None => self
                    .content
                    .tensor_infos
                    .get("token_embd.weight")
                    .and_then(|t| t.shape.dims2().ok())
                    .map_or(0, |(rows, _)| rows),
            },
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
            || optional("rope.dimension_count")
                .map(Value::to_u32)
                .transpose()?
                .is_some_and(|d| d as usize != s.width)
            || s.window == 0
            || s.window > 1_048_576
            || [s.d, s.vocab, ff].iter().any(|&size| size == 0 || size > 1_048_576)
            || [s.eps as f64, s.theta as f64, s.scale, s.cap]
                .iter()
                .any(|v| !v.is_finite() || *v <= 0.0)
        {
            candle_core::bail!("invalid Glimmer model dimensions, window, or scales")
        }
        Ok((s, ff, pattern))
    }

    pub fn target(&mut self, config: Config, path: &Path) -> Result<Glimmer> {
        let (s, ff, pattern) = self.geometry()?;
        let n = pattern.len();
        if config.context == 0
            || config.context > (self.value("muse-glimmer.context_length")?.to_u32()? as usize).min(1_048_576)
            || !(1..=4096).contains(&config.chunk)
            || config.second.as_ref().is_some_and(|(_, count)| *count >= n)
        {
            candle_core::bail!("invalid Glimmer context, chunk or split")
        }
        let (d, h, w) = (s.d, s.heads * s.width, s.width);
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
                projections: Projections::load(self, s, dev, &p)?,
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
        let head = self.linear("output.weight", s.vocab, d, &config.device)?;
        let norm = self.dense("output_norm.weight", &[d], &config.device)?;
        // The DASLab BF16 table would take over 5 GiB expanded to f32. Keep its
        // blocks on the CPU and widen only the requested rows, including for DFlash.
        let name = "token_embd.weight";
        let embed = if self
            .content
            .tensor_infos
            .get(name)
            .is_some_and(|t| t.ggml_dtype == GgmlDType::BF16)
        {
            if let Source::Read(file) = &self.source {
                if let Some(map) = crate::weights::gguf::map_for(path, file, config.map_weights) {
                    self.source = Source::Mapped(map);
                }
            }
            QMatMul::QTensor(self.tensor(name, &[s.vocab, d], &Device::Cpu)?.into())
        } else {
            self.linear(name, s.vocab, d, &layers[0].device)?
        };
        Ok(Glimmer {
            shape: s,
            draft: None,
            embed,
            head,
            norm,
            layers,
            config,
            metadata: std::mem::take(&mut self.content.metadata).into_iter().collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use candle_core::quantized::gguf_file;
    use candle_core::{DType, Tensor};

    #[test]
    fn derived_geometry_and_draft_padding() -> std::result::Result<(), Box<dyn std::error::Error>> {
        let path = std::env::temp_dir().join(format!("moqui-ml-glimmer-geometry-{}.gguf", std::process::id()));
        let q = |dims| QTensor::quantize(&Tensor::ones(dims, DType::F32, &Device::Cpu)?, GgmlDType::BF16);
        let table = QTensor::quantize(&Tensor::ones((5, 64), DType::F32, &Device::Cpu)?, GgmlDType::BF16)?;
        let padded = q((1, 1, 2, 64))?;
        let invalid = q((1, 2, 2, 64))?;
        gguf_file::write(
            &mut std::fs::File::create(&path)?,
            &[
                ("general.architecture", &Value::String("muse-glimmer".into())),
                ("muse-glimmer.block_count", &Value::U32(1)),
                ("muse-glimmer.feed_forward_length", &Value::U32(128)),
                ("muse-glimmer.embedding_length", &Value::U32(64)),
                ("muse-glimmer.attention.head_count", &Value::U32(1)),
                ("muse-glimmer.attention.head_count_kv", &Value::U32(1)),
                ("muse-glimmer.attention.key_length", &Value::U32(64)),
                ("muse-glimmer.attention.value_length", &Value::U32(64)),
                ("muse-glimmer.attention.layer_norm_rms_epsilon", &Value::F32(1e-5)),
                ("muse-glimmer.attention.sliding_window", &Value::U32(8)),
                (
                    "muse-glimmer.attention.sliding_window_pattern",
                    &Value::Array(vec![Value::Bool(true)]),
                ),
                ("muse-glimmer.logit_scale", &Value::F32(1.)),
                ("muse-glimmer.final_logit_softcapping", &Value::F32(20.)),
                ("muse-glimmer.rope.freq_base", &Value::F32(500000.)),
            ],
            &[
                ("token_embd.weight", &table),
                ("padded", &padded),
                ("invalid", &invalid),
            ],
        )?;
        let mut file = File::open(&path, &Device::Cpu, false)?;
        let (s, _, _) = file.geometry()?;
        assert_eq!((s.vocab, s.theta, s.width), (5, 500000., 64));
        for key in ["vocab_size", "rope.freq_base_swa", "rope.dimension_count"] {
            let key = format!("muse-glimmer.{key}");
            file.content.metadata.insert(key.clone(), Value::Bool(true));
            assert!(file.geometry().is_err());
            file.content.metadata.remove(&key);
        }
        file.content
            .metadata
            .insert("muse-glimmer.rope.freq_base_swa".into(), Value::F32(10000.));
        assert_eq!(file.geometry()?.0.theta, 10000.);
        assert_eq!(file.tensor("padded", &[2, 64], &Device::Cpu)?.shape().dims(), [2, 64]);
        assert!(file.tensor("invalid", &[2, 64], &Device::Cpu).is_err());
        assert!(file.tensor("padded", &[64, 2], &Device::Cpu).is_err());
        drop(file);
        std::fs::remove_file(path)?;
        Ok(())
    }
}
