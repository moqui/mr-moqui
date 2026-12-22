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

//! Keep routed CPU matrices in their shard's read-only mapping. Tensor offsets
//! are relative to the data section of their own shard.
use crate::weights::gguf::Source;
use candle_core::{
    quantized::{
        gguf_file::{Content, TensorInfo, Value},
        GgmlDType, QMatMul, QTensor,
    },
    Device, Result, Tensor,
};
use std::path::Path;

pub(super) struct Weights<'a> {
    // CPU experts requantize their input. Even a few ulps of projection
    // drift can put a value across a rounding boundary during verification.
    pub single_rows: bool,
    pub shards: Vec<(Content, Source)>,
    experts: GgmlDType,
    pub device: &'a Device,
}

fn integer(value: Option<&Value>) -> Option<usize> {
    match value? {
        Value::U32(v) => Some(*v as usize),
        Value::U16(v) => Some(*v as usize),
        Value::I32(v) => usize::try_from(*v).ok(),
        _ => None,
    }
}

impl<'a> Weights<'a> {
    pub fn open(paths: &[&Path], device: &'a Device, experts: GgmlDType, map: bool) -> Result<Self> {
        let load = |p: &Path| Source::open(p, &Device::Cpu, map).map_err(|e| candle_core::Error::Msg(e.to_string()));
        if !(1..=2).contains(&paths.len()) {
            candle_core::bail!("expected one or two NemoChonk GGUF files")
        }
        let shards = paths.iter().map(|p| load(p)).collect::<Result<Vec<_>>>()?;
        // A failed mapping must not silently copy tens of GiB beyond
        // the private-memory reservation made by the engine.
        if crate::weights::gguf::maps(map) && shards.iter().any(|(_, src)| matches!(src, Source::Read(_))) {
            candle_core::bail!("could not map NemoChonk weights for the CPU experts")
        }
        let total = shards.iter().map(|(c, _)| c.tensor_infos.len()).sum::<usize>();
        for (i, (c, _)) in shards.iter().enumerate() {
            let get = |k: &str| integer(c.metadata.get(k));
            if shards.len() == 1 && !c.metadata.keys().any(|k| k.starts_with("split.")) {
                continue;
            }
            if get("split.no") != Some(i)
                || get("split.count") != Some(shards.len())
                || get("split.tensors.count") != Some(total)
            {
                candle_core::bail!(
                    "expected NemoChonk GGUF shard {} of {}, with {total} tensors in total",
                    i + 1,
                    shards.len()
                )
            }
        }
        if let Some(key) = shards.get(1).and_then(|(other, _)| {
            shards[0]
                .0
                .tensor_infos
                .keys()
                .find(|k| other.tensor_infos.contains_key(*k))
        }) {
            candle_core::bail!("duplicate tensor {key} across NemoChonk shards")
        }
        let meta = &shards[0].0.metadata;
        let field = |key: &str| meta.get(&format!("nemochonk.{key}"));
        if meta
            .get("general.architecture")
            .and_then(|v| v.to_string().ok().map(String::as_str))
            != Some("nemochonk")
            || field("router_bias_space").and_then(|v| v.to_string().ok().map(String::as_str)) != Some("score")
            || field("expert_weights_norm").and_then(|v| v.to_bool().ok()) != Some(true)
            || field("expert_weights_scale").and_then(|v| v.to_f32().ok()) != Some(3.16)
            || field("attention.layer_norm_rms_epsilon").and_then(|v| v.to_f32().ok()) != Some(1e-5)
            || field("attention.layer_norm_epsilon").and_then(|v| v.to_f32().ok()) != Some(1e-6)
            || field("ssm.decay_min").is_some()
        {
            candle_core::bail!("unsupported NemoChonk architecture, routing or normalization")
        }
        for (key, expected) in [
            ("block_count", 41),
            ("nextn_predict_layers", 1),
            ("embedding_length", 3072),
            ("vocab_size", 262144),
            ("expert_count", 512),
            ("expert_used_count", 10),
            ("expert_shared_count", 1),
            ("expert_gating_func", 2),
            ("moe_latent_size", 768),
            ("hyper_connection.count", 3),
            ("attention.head_count", 16),
            ("attention.key_length", 256),
            ("attention.value_length", 256),
            ("attention.indexer.head_count", 4),
            ("attention.indexer.key_length", 128),
            ("attention.indexer.top_k", 2048),
            ("ssm.group_count", 24),
            ("ssm.time_step_rank", 24),
            ("ssm.inner_size", 1536),
            ("ssm.state_size", 128),
            ("ssm.conv_kernel", 4),
        ] {
            if integer(field(key)) != Some(expected) {
                candle_core::bail!("expected nemochonk.{key} = {expected}")
            }
        }
        for (key, pattern) in [
            ("feed_forward_length", super::dense as fn(usize) -> usize),
            ("expert_feed_forward_length", super::routed),
            ("attention.head_count_kv", super::heads),
        ] {
            let Some(Value::Array(values)) = field(key) else {
                candle_core::bail!("missing nemochonk.{key}")
            };
            if values.len() != 41
                || values
                    .iter()
                    .enumerate()
                    .any(|(i, v)| integer(Some(v)) != Some(pattern(i)))
            {
                candle_core::bail!("unsupported nemochonk.{key} layout")
            }
        }
        Ok(Self {
            single_rows: false,
            shards,
            device,
            experts,
        })
    }

    pub fn get(&mut self, name: &str, device: &Device) -> Result<QTensor> {
        let Some((c, src)) = self.shards.iter_mut().find(|(c, _)| c.tensor_infos.contains_key(name)) else {
            candle_core::bail!("missing NemoChonk tensor {name}")
        };
        let info = &c.tensor_infos[name];
        let mut dims = info.shape.dims();
        while let [1, rest @ ..] = dims {
            dims = rest;
        }
        let expected = if name.ends_with("_exps.weight") {
            // Both distributions retain the original precision in the prediction block.
            if name.starts_with("blk.40.") {
                GgmlDType::MXFP4
            } else {
                self.experts
            }
        } else if name.ends_with("_mix.weight") {
            GgmlDType::F16
        } else if dims.len() == 1 || name.ends_with("ssm_conv1d.weight") || name.ends_with("ffn_gate_inp.weight") {
            GgmlDType::F32
        } else {
            GgmlDType::Q8_0
        };
        if info.ggml_dtype != expected || dims.is_empty() || dims.contains(&0) {
            candle_core::bail!("unexpected type or shape for {name}, expected {expected:?}")
        }
        let view = TensorInfo {
            shape: dims.into(),
            ggml_dtype: expected,
            offset: info.offset,
        };
        src.read(&view, c.tensor_data_offset, device)
    }
    pub fn tensor(&mut self, name: &str) -> Result<Tensor> {
        self.get(name, self.device)?.dequantize(self.device)
    }
    pub fn matrix(&mut self, name: &str, shape: &[usize], device: &Device) -> Result<QMatMul> {
        let q = self.get(name, device)?;
        if q.shape().dims() != shape {
            candle_core::bail!("{name} has shape {:?}, expected {shape:?}", q.shape())
        }
        let q = if self.single_rows && q.dtype() == GgmlDType::Q8_0 {
            q.with_vulkan_q8_single_rows()
        } else {
            q
        };
        QMatMul::from_qtensor(q)
    }
}
