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

//! Muse Glimmer's DFlash2 head (plans/Remaining-Work.md GL3). The target's five residual streams are projected
//! once per chunk and immediately become keys and values. A block holds an anchor and up to 15 masked positions,
//! all visible to each other. The next verified target rows replace the scratch block at the same absolute position.

use super::{Cache, File, Glimmer, Turns};
use crate::ops::sample::{draw_sparse, sparse_probabilities, SampleOptions, Sampler};
use candle_core::{
    quantized::{gguf_file::Value, QMatMul},
    DType, Device, Module, Result, Tensor,
};
use candle_nn::ops::{rms_norm, softmax_last_dim};

pub(super) const TAPS: [usize; 5] = [2, 14, 26, 38, 50];
const RANK: usize = 256;
const K: usize = 16;
const KV: usize = 8;
const WINDOW: usize = 2048;

pub(super) struct Draft {
    mask: u32,
    project: QMatMul,
    norm: Tensor,
    layers: Vec<Block>,
    output_norm: Tensor,
    hidden: Tensor,
    // The CPU samples the chain in order. Index only the selected predecessor
    // and the K candidate successors, without a round trip through the GPU.
    predecessor: Vec<f32>,
    successor: Vec<f32>,
}

struct Convolution {
    norm: Tensor,
    base: Tensor,
    proj: Tensor,
}

struct Block {
    attn: Convolution,
    q: QMatMul,
    k: QMatMul,
    v: QMatMul,
    q_norm: Tensor,
    k_norm: Tensor,
    output: QMatMul,
    ffn: Convolution,
    gate: QMatMul,
    up: QMatMul,
    down: QMatMul,
}

impl Convolution {
    fn read(f: &mut File, prefix: &str, d: usize, dev: &Device) -> Result<Self> {
        Ok(Self {
            norm: f.dense(&format!("{prefix}_norm.weight"), &[d], dev)?,
            base: f.dense(&format!("{prefix}_conv_base"), &[2, 2, d], dev)?,
            proj: f.dense(&format!("{prefix}_conv_proj.weight"), &[d / 4, d], dev)?,
        })
    }

    // Each pair of input and output filters shares its dynamic coefficients across groups of 16 channels.
    fn apply(&self, x: &Tensor, coeff: &Tensor, side: usize) -> Result<Tensor> {
        let (n, d) = x.dims2()?;
        let weights = coeff
            .narrow(1, side, 1)?
            .reshape((n, 2, d / 16, 1))?
            .broadcast_add(&self.base.get(side)?.reshape((1, 2, d / 16, 16))?)?
            .reshape((n, 2, d))?;
        let previous = x.narrow(0, 0, n - 1)?.pad_with_zeros(0, 1, 0)?;
        (x * weights.narrow(1, 0, 1)?.squeeze(1)?)? + (previous * weights.narrow(1, 1, 1)?.squeeze(1)?)?
    }

    fn input(&self, h: &Tensor) -> Result<(Tensor, Tensor)> {
        let (n, d) = h.dims2()?;
        let x = rms_norm(h, &self.norm, 1e-5)?;
        let coeff = x.matmul(&self.proj.t()?)?.reshape((n, 2, 2, d / 16))?;
        Ok((self.apply(&x, &coeff, 0)?, coeff))
    }
}

fn turn(x: &Tensor, norm: &Tensor, heads: usize, t: &Turns) -> Result<Tensor> {
    let head = rms_norm(&x.reshape((x.dim(0)?, heads, 128))?, norm, 1e-5)?;
    // The drafter stores split-half rotations, unlike the target.
    candle_nn::rotary_emb::rope_thd(&head.unsqueeze(0)?, &t.cos, &t.sin)?.squeeze(0)
}

impl Block {
    fn write(&self, x: &Tensor, t: &Turns, c: &mut Cache, pos: usize) -> Result<usize> {
        let k = turn(&self.k.forward(x)?, &self.k_norm, KV, t)?;
        let v = self.v.forward(x)?.reshape((x.dim(0)?, KV, 128))?;
        c.write(pos, &k, &v)
    }

    fn forward(&self, h: &Tensor, t: &Turns, c: &mut Cache, pos: usize) -> Result<Tensor> {
        let n = h.dim(0)?;
        let (x, coeff) = self.attn.input(h)?;
        let q = turn(&self.q.forward(&x)?, &self.q_norm, 32, t)?;
        let at = self.write(&x, t, c, pos)?;
        let past = at.min(WINDOW - 1);
        let len = past + n;
        let kv = c.kv.narrow(2, at - past, len)?.to_dtype(DType::F32)?;
        let q = q.transpose(0, 1)?.contiguous()?.reshape((KV, 4 * n, 128))?;
        let scores = (q.matmul(&kv.get(0)?.t()?)? / (128f64).sqrt())?;
        let scores = if len > WINDOW {
            let mask: Vec<f32> = (0..n)
                .flat_map(|i| (0..len).map(move |j| if j + WINDOW <= past + i { f32::NEG_INFINITY } else { 0.0 }))
                .collect();
            let mask = Tensor::from_vec(mask, (n, len), h.device())?;
            scores
                .reshape((KV, 4, n, len))?
                .broadcast_add(&mask)?
                .reshape((KV, 4 * n, len))?
        } else {
            scores
        };
        let y = softmax_last_dim(&scores)?
            .matmul(&kv.get(1)?)?
            .reshape((32, n, 128))?
            .transpose(0, 1)?
            .contiguous()?
            .reshape((n, 4096))?;
        let h = (h + self.attn.apply(&self.output.forward(&y)?, &coeff, 1)?)?;
        let (x, coeff) = self.ffn.input(&h)?;
        let mid = candle_nn::fused::silu_mul(&self.gate.forward(&x)?, &self.up.forward(&x)?)?;
        let out = self.down.forward(&mid)?;
        h + self.ffn.apply(&out, &coeff, 1)?
    }
}

pub(super) type Proposal = (u32, Vec<(u32, f32)>);

impl Draft {
    pub(super) fn read(f: &mut File, target: &Glimmer) -> Result<Self> {
        let s = target.shape;
        let d = s.d;
        let dev = &target.config.device;
        let taps = f
            .value("dflash.target_layers")?
            .to_vec()?
            .iter()
            .map(|v| v.to_i32().map(|n| n as usize))
            .collect::<Result<Vec<_>>>()?;
        let mask = f.value("tokenizer.ggml.mask_token_id")?.to_u32()?;
        if f.value("general.architecture")?.to_string()? != "dflash"
            || taps != TAPS
            || target.layers.len() != 52
            || s.width != 128
            || s.heads != 32
            || s.d != 6656
            || mask as usize >= s.vocab
            || f.value("dflash.attention.causal")?.to_bool()?
        {
            candle_core::bail!("DFlash2 head does not match the Glimmer target")
        }
        for (key, n) in [
            ("block_size", 16),
            ("block_count", 5),
            ("conv_kernel_size", 2),
            ("conv_group_size", 16),
            ("selector_rank", RANK),
            ("selector_top_k", K),
            ("embedding_length", d),
            ("attention.head_count_kv", KV),
            ("attention.sliding_window", WINDOW),
            ("attention.key_length", 128),
            ("attention.head_count", 32),
        ] {
            if f.value(&format!("dflash.{key}"))?.to_u32()? as usize != n {
                candle_core::bail!("expected dflash.{key} = {n}")
            }
        }
        let draft = f.value("tokenizer.ggml.tokens")?.to_vec()?;
        let Some(Value::Array(vocab)) = target.metadata.get("tokenizer.ggml.tokens") else {
            candle_core::bail!("missing target vocabulary")
        };
        if draft.len() != s.vocab
            || vocab.len() != draft.len()
            || draft
                .iter()
                .zip(vocab)
                .any(|(a, b)| a.to_string().ok() != b.to_string().ok())
        {
            candle_core::bail!("DFlash2 vocabulary does not match target")
        }
        let mut layers = Vec::new();
        for i in 0..5 {
            let path = |name: &str| format!("blk.{i}.{name}.weight");
            layers.push(Block {
                attn: Convolution::read(f, &format!("blk.{i}.attn"), d, dev)?,
                q: f.linear(&path("attn_q"), 4096, d, dev)?,
                k: f.linear(&path("attn_k"), 1024, d, dev)?,
                v: f.linear(&path("attn_v"), 1024, d, dev)?,
                q_norm: f.dense(&path("attn_q_norm"), &[128], dev)?,
                k_norm: f.dense(&path("attn_k_norm"), &[128], dev)?,
                output: f.linear(&path("attn_output"), d, 4096, dev)?,
                ffn: Convolution::read(f, &format!("blk.{i}.ffn"), d, dev)?,
                gate: f.linear(&path("ffn_gate"), 3 * d, d, dev)?,
                up: f.linear(&path("ffn_up"), 3 * d, d, dev)?,
                down: f.linear(&path("ffn_down"), d, 3 * d, dev)?,
            });
        }
        Ok(Self {
            layers,
            mask,
            project: f.linear("fc.weight", d, 5 * d, dev)?,
            norm: f.dense("enc.output_norm.weight", &[d], dev)?,
            output_norm: f.dense("output_norm.weight", &[d], dev)?,
            hidden: f.dense("selector_hidden.weight", &[RANK, d], dev)?,
            predecessor: f
                .dense("selector_predecessor.weight", &[s.vocab, RANK], &Device::Cpu)?
                .flatten_all()?
                .to_vec1::<f32>()?,
            successor: f
                .dense("selector_successor.weight", &[s.vocab, RANK], &Device::Cpu)?
                .flatten_all()?
                .to_vec1::<f32>()?,
        })
    }

    pub(super) fn caches(&self, model: &Glimmer) -> Result<Vec<Cache>> {
        let cfg = &model.config;
        self.layers
            .iter()
            .map(|_| Cache::new(&cfg.device, KV, 128, cfg.context, Some(WINDOW), cfg.chunk))
            .collect()
    }

    pub(super) fn inject(&self, taps: &[Tensor], turns: &Turns, caches: &mut [Cache], pos: usize) -> Result<()> {
        let features = Tensor::cat(taps, 1)?;
        let x = rms_norm(&self.project.forward(&features)?, &self.norm, 1e-5)?;
        for (block, c) in self.layers.iter().zip(caches) {
            block.write(&x, turns, c, pos)?;
        }
        Ok(())
    }

    pub(super) fn propose(
        &self,
        model: &Glimmer,
        ctx: &mut super::Context,
        anchor: u32,
        count: usize,
        temp: f64,
        rng: &mut Sampler,
    ) -> Result<Vec<Proposal>> {
        let n = count + 1;
        let mut tokens = vec![self.mask; n];
        tokens[0] = anchor;
        let dev = &model.config.device;
        let ids = Tensor::from_vec(tokens, n, &model.layers[0].device)?;
        let mut h = model.embed.embedding(&ids)?.to_device(dev)?;
        let turns = Turns::new(ctx.position, n, model.shape, dev)?;
        for (block, cache) in self.layers.iter().zip(&mut ctx.draft) {
            h = block.forward(&h, &turns, cache, ctx.position)?;
        }
        let state = rms_norm(&h.narrow(0, 1, count)?, &self.output_norm, 1e-5)?;
        let logits = model.head.forward(&state)?;
        let gate = state.matmul(&self.hidden.t()?)?;
        let candidates = candle_nn::fused::top_k(&logits, K, &[])?.to_vec2::<u32>()?;
        let gate = gate.to_vec2::<f32>()?;
        let mut prev = anchor;
        let mut result = Vec::new();
        let opts = SampleOptions {
            temperature: temp,
            ..Default::default()
        };
        for (i, row) in candidates.iter().enumerate() {
            let scores = selector_scores(&self.predecessor, &self.successor, prev, &gate[i], row)?;
            let probs = sparse_probabilities(&scores, &opts, &[]).map_err(candle_core::Error::Msg)?;
            let index = draw_sparse(&probs, rng.next_f64()) as usize;
            prev = row[index];
            result.push((
                row[index],
                probs.into_iter().map(|(idx, p)| (row[idx as usize], p)).collect(),
            ));
        }
        Ok(result)
    }
}

fn selector_scores(pred: &[f32], succ: &[f32], previous: u32, gate: &[f32], row: &[u32]) -> Result<[f32; K]> {
    fn lookup(table: &[f32], token: u32) -> Result<&[f32; RANK]> {
        table
            .as_chunks::<RANK>()
            .0
            .get(token as usize)
            .ok_or_else(|| candle_core::Error::Msg("invalid DFlash selector token".into()))
    }
    let p = lookup(pred, previous)?;
    let weighted: [f32; RANK] = std::array::from_fn(|i| p[i] * gate[i]);
    let mut scores = [0.0; K];
    for (j, score) in scores.iter_mut().enumerate() {
        let next = lookup(succ, row[j])?;
        let bias: f32 = weighted.iter().zip(next).map(|(v, s)| v * s).sum();
        *score = f32::from_bits(row[K + j]) + bias;
    }
    Ok(scores)
}

#[test]
fn selector_uses_chosen_predecessor_and_packed_candidate_order() -> Result<()> {
    let mut pred = [0.; 2 * RANK];
    pred[RANK + 3] = 0.5;
    let mut succ = [0.; K * RANK];
    let mut row = [0; 2 * K];
    for j in 0..K {
        succ[j * RANK + 3] = j as f32;
        row[j] = (K - 1 - j) as u32;
        row[K + j] = (j as f32 * 2.0).to_bits();
    }
    let scores = selector_scores(&pred, &succ, 1, &[2.; RANK], &row)?;
    assert_eq!(scores, std::array::from_fn(|j| (K - 1 + j) as f32));
    assert!(selector_scores(&pred, &succ, 2, &[2.; RANK], &row).is_err());
    Ok(())
}
