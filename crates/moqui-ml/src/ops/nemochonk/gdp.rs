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

//! NemoChonk GDP. Each token decays a head's state once, writes three key/value
//! pairs and reads the result once. Only 64 value columns of the 128-wide
//! square state used by ggml can be nonzero. Keep just those columns.

use super::Weights;
use candle_core::{quantized::QMatMul, DType, Device, Module, Result, Tensor};
use rayon::prelude::*;
use std::sync::Arc;

const HEADS: usize = 24;
const KEY: usize = 128;
const VALUE: usize = 64;
const WRITES: usize = 3;
const QUERY: usize = HEADS * KEY;
const INNER: usize = HEADS * VALUE;
const CHANNELS: usize = QUERY + WRITES * (QUERY + INNER);
const TAPS: usize = 4;
const ROW: usize = CHANNELS + (1 + WRITES) * HEADS;
type Values = [f32; VALUE];

pub(super) struct Gdp {
    q: QMatMul,
    k: QMatMul,
    v: QMatMul,
    alpha: QMatMul,
    beta: QMatMul,
    gate: QMatMul,
    output: QMatMul,
    conv: Tensor,
    rule: Rule,
    unit: Tensor,
    norm: Tensor,
}

struct Rule {
    a: Vec<f32>,
    dt: Vec<f32>,
    #[cfg(feature = "vulkan")]
    params: Option<Tensor>,
}

/// Clones share both histories until a branch advances. The convolution returns
/// a new tensor and the recurrent update takes a private copy only when needed.
#[derive(Clone, Default)]
pub(super) struct State {
    conv: Option<Tensor>,
    rows: Arc<Vec<Values>>,
    // Column-major on Vulkan. The next dispatch writes a fresh buffer,
    // so an outstanding snapshot keeps precisely its own prefix.
    #[cfg(feature = "vulkan")]
    columns: Option<Tensor>,
}

/// Verification history is short (anchor plus at most three guesses).
/// Only the accepted prefix is retained in the live context.
#[derive(Default)]
pub(super) struct Steps(Vec<State>);

impl Steps {
    pub(super) fn commit(self, length: usize) -> Result<State> {
        let mut state = self.0.into_iter().nth(length - 1).expect("verified prefix");
        // A narrow view would keep the whole checkpoint buffer alive
        // in every parked conversation.
        state.conv = state.conv.map(|c| c.force_contiguous()).transpose()?;
        #[cfg(feature = "vulkan")]
        if let Some(c) = state.columns.take() {
            state.columns = Some(c.force_contiguous()?);
        }
        Ok(state)
    }
}

impl Gdp {
    pub(super) fn load(w: &mut Weights<'_>, i: usize) -> Result<Self> {
        let norm = w.tensor(&format!("blk.{i}.ssm_norm.weight"))?.reshape(INNER)?;
        let mut linear = |name: &str, rows, cols| w.matrix(&format!("blk.{i}.{name}.weight"), &[rows, cols], w.device);
        Ok(Self {
            q: linear("attn_q", QUERY, 3072)?,
            k: linear("attn_k", WRITES * QUERY, 3072)?,
            v: linear("attn_v", WRITES * INNER, 3072)?,
            alpha: linear("ssm_alpha", HEADS, 3072)?,
            beta: linear("ssm_beta", WRITES * HEADS, 3072)?,
            gate: linear("attn_gate", INNER, 3072)?,
            output: linear("attn_output", 3072, INNER)?,
            conv: w.tensor(&format!("blk.{i}.ssm_conv1d.weight"))?,
            rule: Rule::new(
                w.tensor(&format!("blk.{i}.ssm_a.weight"))?.reshape(HEADS)?,
                w.tensor(&format!("blk.{i}.ssm_dt.bias"))?.reshape(HEADS)?,
            )?,
            unit: Tensor::ones(VALUE, DType::F32, norm.device())?,
            norm,
        })
    }

    pub(super) fn forward(&self, x: &Tensor, state: &mut State) -> Result<Tensor> {
        self.apply(x, state, None)
    }

    pub(super) fn verify(&self, x: &Tensor, state: &State) -> Result<(Tensor, Steps)> {
        let mut steps = Steps::default();
        let out = self.apply(x, &mut state.clone(), Some(&mut steps))?;
        Ok((out, steps))
    }

    fn apply(&self, x: &Tensor, state: &mut State, steps: Option<&mut Steps>) -> Result<Tensor> {
        let (tokens, _) = x.dims2()?;
        if tokens == 0 {
            candle_core::bail!("GDP needs at least one token")
        }
        let qkv = Tensor::cat(&[self.q.forward(x)?, self.k.forward(x)?, self.v.forward(x)?], 1)?;
        let initial;
        let history = match &state.conv {
            Some(t) => t,
            None => {
                initial = Tensor::zeros((TAPS - 1, CHANNELS), DType::F32, x.device())?;
                &initial
            }
        };
        let (mixed, conv) = candle_nn::fused::causal_conv1d(&qkv, history, &self.conv, 1, true)?;
        let alpha = self.alpha.forward(x)?;
        let beta = self.beta.forward(x)?;
        let gate = self.gate.forward(x)?;
        let read = if let Some(steps) = steps {
            let history = Tensor::cat(&[history, &qkv], 0)?;
            let read = self.rule.verify(&mixed, &alpha, &beta, state, steps)?;
            for (i, s) in steps.0.iter_mut().enumerate() {
                s.conv = Some(history.narrow(0, i + 1, TAPS - 1)?);
            }
            read
        } else {
            self.rule.update(&mixed, &alpha, &beta, state)?
        };
        // GDP applies SiLU before RMS normalization, independently per head.
        let gated = candle_nn::fused::silu_mul(&gate, &read)?.reshape((tokens * HEADS, VALUE))?;
        let normalized = candle_nn::ops::rms_norm(&gated, &self.unit, 1e-5)?;
        let out = self
            .output
            .forward(&normalized.reshape((tokens, INNER))?.broadcast_mul(&self.norm)?)?;
        state.conv = Some(conv);
        Ok(out)
    }
}

fn normalized(x: &[f32]) -> [f32; KEY] {
    let scale = (x.iter().map(|v| v * v).sum::<f32>() + 1e-6).sqrt().recip();
    std::array::from_fn(|i| x[i] * scale)
}

impl Rule {
    fn new(a: Tensor, dt: Tensor) -> Result<Self> {
        Ok(Self {
            #[cfg(feature = "vulkan")]
            params: if a.device().is_vulkan() {
                Some(Tensor::stack(&[&a, &dt], 0)?)
            } else {
                None
            },
            a: a.to_vec1()?,
            dt: dt.to_vec1()?,
        })
    }

    fn verify(
        &self,
        mixed: &Tensor,
        alpha: &Tensor,
        beta: &Tensor,
        state: &mut State,
        steps: &mut Steps,
    ) -> Result<Tensor> {
        let n = mixed.dim(0)?;
        #[cfg(feature = "vulkan")]
        if let (Some(params), Some(columns)) = (&self.params, &state.columns) {
            if let Some((read, states)) =
                candle_core::vulkan::gated_delta_product_steps(mixed, alpha, beta, params, columns)?
            {
                for i in 0..n {
                    steps.0.push(State {
                        columns: Some(states.get(i)?),
                        ..Default::default()
                    });
                }
                return Ok(read);
            }
        }
        let mut rows = Vec::with_capacity(n);
        for i in 0..n {
            let row = |x: &Tensor| x.narrow(0, i, 1);
            rows.push(self.update(&row(mixed)?, &row(alpha)?, &row(beta)?, state)?);
            steps.0.push(state.clone());
        }
        Tensor::cat(&rows, 0)
    }

    fn update(&self, mixed: &Tensor, alpha: &Tensor, beta: &Tensor, state: &mut State) -> Result<Tensor> {
        #[cfg(feature = "vulkan")]
        if let Some(params) = &self.params {
            // If this device did not support the rule on the first
            // chunk, continue the same CPU history on later chunks.
            if state.rows.is_empty() {
                let initial;
                let columns = match &state.columns {
                    Some(c) => c,
                    None => {
                        initial = Tensor::zeros((HEADS, VALUE, KEY), DType::F32, mixed.device())?;
                        &initial
                    }
                };
                if let Some((out, next)) =
                    candle_core::vulkan::gated_delta_product(mixed, alpha, beta, params, columns)?
                {
                    state.columns = Some(next);
                    return Ok(out);
                }
                if state.columns.is_some() {
                    candle_core::bail!("GDP input layout changed during Vulkan inference")
                }
            }
        }
        let packed = Tensor::cat(&[mixed, alpha, beta], 1)?;
        let rows = packed.flatten_all()?.to_vec1::<f32>()?;
        self.run(&rows, state)?.to_device(mixed.device())
    }

    fn run(&self, rows: &[f32], state: &mut State) -> Result<Tensor> {
        let (rows, tail) = rows.as_chunks::<ROW>();
        if rows.is_empty() || !tail.is_empty() {
            candle_core::bail!("invalid GDP input rows")
        }
        let tokens = rows.len();
        let s = Arc::make_mut(&mut state.rows);
        s.resize(QUERY, [0.; VALUE]);
        let mut output = vec![[0.; VALUE]; HEADS * tokens];
        s.par_chunks_mut(KEY)
            .zip(output.par_chunks_mut(tokens))
            .enumerate()
            .for_each(|(head, (s, out))| {
                for (row, values) in rows.iter().zip(out) {
                    let alpha = row[CHANNELS + head] + self.dt[head];
                    let softplus = if alpha > 20. { alpha } else { alpha.exp().ln_1p() };
                    let decay = (softplus * self.a[head]).exp();
                    let q = normalized(&row[head * KEY..][..KEY]);
                    for step in 0..WRITES {
                        // The projection layout is [step, head, channel].
                        let h = step * HEADS + head;
                        let k = normalized(&row[QUERY + h * KEY..][..KEY]);
                        let v = &row[(1 + WRITES) * QUERY + h * VALUE..][..VALUE];
                        let beta = 1. / (1. + (-row[CHANNELS + HEADS + h]).exp());
                        let mut prediction = [0.; VALUE];
                        for (weights, &key) in s.iter_mut().zip(&k) {
                            for j in 0..VALUE {
                                if step == 0 {
                                    weights[j] *= decay;
                                }
                                prediction[j] += weights[j] * key;
                            }
                        }
                        let delta: Values = std::array::from_fn(|j| (v[j] - prediction[j]) * beta);
                        for ((weights, &key), &query) in s.iter_mut().zip(&k).zip(&q) {
                            for j in 0..VALUE {
                                weights[j] += key * delta[j];
                                if step == WRITES - 1 {
                                    values[j] += weights[j] * query;
                                }
                            }
                        }
                    }
                    let scale = (KEY as f32).sqrt().recip();
                    for z in values {
                        *z *= scale;
                    }
                }
            });
        Tensor::from_vec(output.into_flattened(), (HEADS, tokens, VALUE), &Device::Cpu)?
            .transpose(0, 1)?
            .reshape((tokens, INNER))
    }
}

#[cfg(test)]
#[path = "gdp_tests.rs"]
mod tests;
