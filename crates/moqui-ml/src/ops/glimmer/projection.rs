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

//! Packed Q4_K attention projections for Muse Glimmer on Vulkan.

use super::{rms_norm, Device, File, Layer, Module, QMatMul, Shape, Tensor, Turns};
use candle_core::quantized::{ggml_file::qtensor_from_ggml, GgmlDType};
use candle_core::Result;

pub(super) enum Projections {
    Separate {
        q: QMatMul,
        k: QMatMul,
        v: QMatMul,
        gate: QMatMul,
    },
    // Keep both projections at or below the Vulkan 8192-row decode threshold.
    // [Q0, gate0, ...] and [K, V] as two <= 8192-row matrices.
    Packed {
        qg: QMatMul,
        kv: QMatMul,
    },
}

impl Projections {
    pub(super) fn load(file: &mut File, shape: Shape, dev: &Device, name: &impl Fn(&str) -> String) -> Result<Self> {
        let (h, k, d) = (shape.heads * shape.width, shape.kv * shape.width, shape.d);
        let [q, g, key, v] = ["attn_q", "attn_gate", "attn_k", "attn_v"].map(name);
        let ty = GgmlDType::Q4K;
        if !dev.is_vulkan()
            || (shape.heads, shape.kv, shape.width, d) != (32, 2, 128, 6656)
            || ![&q, &g, &key, &v].iter().all(|n| {
                file.content
                    .tensor_infos
                    .get(*n)
                    .is_some_and(|info| info.ggml_dtype == ty)
            })
        {
            return Ok(Self::Separate {
                q: file.linear(&q, h, d, dev)?,
                k: file.linear(&key, k, d, dev)?,
                v: file.linear(&v, k, d, dev)?,
                gate: file.linear(&g, h, d, dev)?,
            });
        }
        // Each row contains an integral number of Q4_K superblocks. Read through
        // the GGUF loader for its shape and extent checks; never re-quantize or
        // upload the individual source matrices to the GPU.
        let row_bytes = d / ty.block_size() * ty.type_size();
        let mut packed = Vec::with_capacity(2 * h * row_bytes);
        {
            let query = file.tensor(&q, &[h, d], &Device::Cpu)?;
            let gate = file.tensor(&g, &[h, d], &Device::Cpu)?;
            let head_bytes = shape.width * row_bytes;
            let query = query.data()?;
            let gate = gate.data()?;
            if query.len() != h * row_bytes || gate.len() != h * row_bytes {
                candle_core::bail!("unexpected Glimmer Q4_K query or gate length")
            }
            for (a, b) in query.chunks_exact(head_bytes).zip(gate.chunks_exact(head_bytes)) {
                packed.extend_from_slice(a);
                packed.extend_from_slice(b);
            }
        }
        let upload =
            |bytes: &[u8], rows: usize| QMatMul::from_qtensor(qtensor_from_ggml(ty, bytes, vec![rows, d], dev)?);
        let qg = upload(&packed, 2 * h)?;
        packed.clear();
        for n in [&key, &v] {
            let weights = file.tensor(n, &[k, d], &Device::Cpu)?;
            packed.extend_from_slice(&weights.data()?);
        }
        Ok(Self::Packed {
            qg,
            kv: upload(&packed, 2 * k)?,
        })
    }
}

impl Layer {
    pub(super) fn project(
        &self,
        input: &Tensor,
        shape: Shape,
        turns: &Turns,
    ) -> Result<(Tensor, Tensor, Tensor, Tensor)> {
        let (rows, heads, kv, d) = (input.dim(0)?, shape.heads, shape.kv, shape.width);
        let norm = |proj: Tensor, norm: &Tensor| -> Result<Tensor> {
            let values = rms_norm(&proj, norm, shape.eps)?;
            if self.local {
                turns.apply(&values)
            } else {
                Ok(values)
            }
        };
        match &self.projections {
            Projections::Separate { q, k, v, gate } => {
                let q = norm(q.forward(input)?.reshape((rows, heads, d))?, &self.q_norm)?;
                let k = norm(k.forward(input)?.reshape((rows, kv, d))?, &self.k_norm)?;
                let v = v.forward(input)?.reshape((rows, kv, d))?;
                let gate = gate.forward(input)?.reshape((rows, heads, d))?;
                let qg = Tensor::cat(&[&q, &gate], 2)?.reshape((rows, heads * 2 * d))?;
                Ok((q, k, v, qg))
            }
            Projections::Packed { qg, kv: kv_weight } => {
                let qg = qg.forward(input)?;
                let both = kv_weight.forward(input)?;
                // Gated attention reads Q separately and only the second half
                // of each head in qg. Keep raw Q there to avoid another cat.
                let q = qg.reshape((rows, heads, 2 * d))?.narrow(2, 0, d)?.contiguous()?;
                let q = norm(q, &self.q_norm)?;
                let part = |i| both.narrow(1, i, kv * d)?.reshape((rows, kv, d));
                let k = norm(part(0)?, &self.k_norm)?;
                Ok((q, k, part(kv * d)?, qg))
            }
        }
    }
}
