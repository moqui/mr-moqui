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

//! The routed path reads the residual before attention, the shared path after.
//! Score bias chooses experts but does not enter the normalized mixture.
use super::Weights;
use candle_core::{quantized::QMatMul, Device, Module, Result, Tensor};
use candle_nn::ops::rms_norm;

fn activate(x: &Tensor) -> Result<Tensor> {
    // Each token expands into ten 4096-element expert rows. Keep the
    // clamp, soft cap and square in one pass over the CPU projection.
    // tanh is monotone and zero at zero, so nonpositive inputs need no tanh.
    // Retain the original vector tanh and its rounding on Accelerate and MKL.
    if x.device().is_cpu()
        && x.is_contiguous()
        && x.dtype() == candle_core::DType::F32
        && !candle_core::utils::has_accelerate()
        && !candle_core::utils::has_mkl()
    {
        use rayon::prelude::*;
        let (storage, layout) = x.storage_and_layout();
        if let candle_core::Storage::Cpu(cpu) = &*storage {
            let values = &cpu.as_slice::<f32>()?[layout.start_offset()..][..x.elem_count()];
            let cap = |&v: &f32| {
                if v > 0. {
                    let y = (v / 16.).tanh() * 16.;
                    y * y
                } else {
                    0.
                }
            };
            let out: Vec<_> = if values.len() >= 65536 {
                values.par_iter().with_min_len(8192).map(cap).collect()
            } else {
                values.iter().map(cap).collect()
            };
            return Tensor::from_vec(out, x.shape(), x.device());
        }
    }
    (x.affine(1. / 16., 0.)?.tanh()?.relu()? * 16.)?.sqr()
}
pub(super) struct Dense {
    up: QMatMul,
    down: QMatMul,
}

impl Dense {
    pub fn load(w: &mut Weights<'_>, i: usize, shared: bool) -> Result<Self> {
        let (suffix, d) = if shared { ("_shexp", 4096) } else { ("", 12288) };
        Ok(Self {
            up: w.matrix(&format!("blk.{i}.ffn_up{suffix}.weight"), &[d, 3072], w.device)?,
            down: w.matrix(&format!("blk.{i}.ffn_down{suffix}.weight"), &[3072, d], w.device)?,
        })
    }
    pub fn forward(&self, x: &Tensor) -> Result<Tensor> {
        self.down.forward(&activate(&self.up.forward(x)?)?)
    }
}

pub(super) struct Routed {
    router: Tensor,
    bias: Vec<f32>,
    latent_down: QMatMul,
    latent_up: QMatMul,
    norm: Tensor,
    up: QMatMul,
    down: QMatMul,
    device: Device,
}

fn routes(logits: &[f32], bias: &[f32], device: &Device) -> Result<(Tensor, Tensor)> {
    let mut ids = Vec::new();
    let mut weights = Vec::new();
    for row in logits.as_chunks::<512>().0 {
        let mut scores: [(usize, f32); 512] = std::array::from_fn(|i| (i, 1. / (1. + (-row[i]).exp())));
        let compare =
            |&(a, x): &(usize, f32), &(b, y): &(usize, f32)| (y + bias[b]).total_cmp(&(x + bias[a])).then(a.cmp(&b));
        scores.select_nth_unstable_by(10, compare);
        let top = &mut scores[..10];
        top.sort_unstable_by(compare);
        let sum = top.iter().map(|v| v.1).sum::<f32>().max(1.0 / 16384.0);
        for &(id, p) in top.iter() {
            ids.push(id as u32);
            weights.push(p / sum * 3.16);
        }
    }
    let shape = (logits.len() / 512, 10);
    Ok((
        Tensor::from_vec(ids, shape, &Device::Cpu)?,
        Tensor::from_vec(weights, shape, device)?,
    ))
}
pub(super) struct Routes {
    input: Tensor,
    ids: Tensor,
    weights: Tensor,
}

impl Routed {
    pub fn load(w: &mut Weights<'_>, i: usize, device: &Device) -> Result<Self> {
        let p = |key: &str| format!("blk.{i}.{key}.weight");
        Ok(Self {
            router: w.tensor(&p("ffn_gate_inp"))?.reshape((512, 3072))?.t()?.contiguous()?,
            bias: w
                .tensor(&format!("blk.{i}.exp_probs_b.bias"))?
                .reshape(512)?
                .to_vec1()?,
            latent_down: w.matrix(&p("ffn_latent_down"), &[768, 3072], w.device)?,
            latent_up: w.matrix(&p("ffn_latent_up"), &[3072, 768], w.device)?,
            norm: w.tensor(&p("ffn_routed_norm"))?.reshape(768)?,
            up: w.matrix(&p("ffn_up_exps"), &[512, 4096, 768], device)?,
            down: w.matrix(&p("ffn_down_exps"), &[512, 768, 4096], device)?,
            device: device.clone(),
        })
    }
    pub fn forward(&self, x: &Tensor) -> Result<Tensor> {
        self.finish(self.prepare(x)?, x.device())
    }

    pub(super) fn off_device(&self, dev: &Device) -> bool {
        !self.device.same_device(dev)
    }

    pub(super) fn prepare(&self, x: &Tensor) -> Result<Routes> {
        let logits = x.matmul(&self.router)?;
        let input = self.latent_down.forward(x)?;
        if x.device().is_cpu() || !self.off_device(x.device()) {
            let (ids, weights) = routes(&logits.flatten_all()?.to_vec1::<f32>()?, &self.bias, &self.device)?;
            let input = input.to_device(&self.device)?;
            return Ok(Routes { input, ids, weights });
        }
        // Both go through the host: one read, as each read waits for the GPU.
        let (rows, scores, width) = (x.dim(0)?, logits.dim(1)?, input.dim(1)?);
        let both = Tensor::cat(&[&logits, &input], 1)?.flatten_all()?.to_vec1::<f32>()?;
        let (mut logits, mut input) = (Vec::with_capacity(rows * scores), Vec::with_capacity(rows * width));
        for row in both.chunks_exact(scores + width) {
            logits.extend_from_slice(&row[..scores]);
            input.extend_from_slice(&row[scores..]);
        }
        let (ids, weights) = routes(&logits, &self.bias, &self.device)?;
        let input = Tensor::from_vec(input, (rows, width), &self.device)?;
        Ok(Routes { input, ids, weights })
    }

    pub(super) fn finish(&self, routes: Routes, device: &Device) -> Result<Tensor> {
        let Routes { input, ids, weights } = routes;
        let y = self.experts(&input, &ids)?;
        let out = candle_nn::fused::weighted_sum(&y, &weights)?.to_device(device)?;
        self.latent_up.forward(&rms_norm(&out, &self.norm, 1e-5)?)
    }
    fn experts(&self, x: &Tensor, ids: &Tensor) -> Result<Tensor> {
        #[cfg(feature = "vulkan")]
        if let (Device::Vulkan(device), QMatMul::QTensor(up), QMatMul::QTensor(down)) =
            (&self.device, &self.up, &self.down)
        {
            let tokens = x.dim(0)?;
            if tokens >= 64 {
                // The router already has the IDs on the host. Reuse one
                // grouping across both products for all 512 experts.
                let groups =
                    candle_core::vulkan::MoeTiles::new(device, &ids.flatten_all()?.to_vec1::<u32>()?, tokens, 10, 512)?;
                if let Some(h) = up.moe_mmq_forward_grouped(x, &groups)? {
                    let h = activate(&h)?.flatten(0, 1)?;
                    if let Some(y) = down.moe_mmq_forward_grouped(&h, &groups)? {
                        return Ok(y);
                    }
                }
            }
        }
        let ids = ids.to_device(&self.device)?;
        let h = self.up.indexed_moe_forward(&x.unsqueeze(1)?, &ids)?;
        self.down.indexed_moe_forward(&activate(&h)?, &ids)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cpu_activation_matches_unfused_on_one_and_many_tokens() -> Result<()> {
        for rows in [10, 30] {
            let data: Vec<_> = (0..(rows + 1) * 4096)
                .map(|i| (i as f32 % 4096. - 2048.) / 37.)
                .collect();
            let x = Tensor::from_vec(data, (rows + 1, 4096), &Device::Cpu)?.narrow(0, 1, rows)?;
            let expected = (x.affine(1. / 16., 0.)?.tanh()?.relu()? * 16.)?.sqr()?;
            let actual = activate(&x)?;
            assert_eq!(actual.dims(), expected.dims());
            let a = actual.flatten_all()?.to_vec1::<f32>()?;
            let b = expected.flatten_all()?.to_vec1::<f32>()?;
            assert!(a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits()));
        }
        Ok(())
    }

    #[test]
    fn small_scores_use_the_half_normal_floor() -> Result<()> {
        let (_, w) = routes(&[-16.; 512], &[0.; 512], &Device::Cpu)?;
        let expected = 3.16 * 16384. / (1. + 16f32.exp());
        assert!((w.to_vec2::<f32>()?[0][0] - expected).abs() < 1e-7);
        Ok(())
    }

    #[test]
    fn bias_selects_but_does_not_reweight() -> Result<()> {
        let mut bias = [0.; 512];
        bias[500] = 2.;
        let (ids, w) = routes(&[0.; 512], &bias, &Device::Cpu)?;
        assert_eq!(ids.to_vec2::<u32>()?[0], [500, 0, 1, 2, 3, 4, 5, 6, 7, 8]);
        assert!(w.to_vec2::<f32>()?[0].iter().all(|v| (*v - 0.316).abs() < 1e-6));
        Ok(())
    }
}
