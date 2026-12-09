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

//! Sampling the next token (plans/archive/Machine-Learning.md §2.1.1; §2.1.2, `sample`): the steps of transformers'
//! `generate` in its order (repetition penalty, temperature, top-k, top-p) on one row of logits, then a draw from a
//! seeded generator of our own (SplitMix64), so a seed gives the same tokens on every platform and release. A
//! temperature of 0 is greedy (the first highest logit, as `argmax`).

use crate::tensor::{DType, Tensor};

use crate::error::{Error, OpContext, Result};

const OP: &str = "sample";

/// The options of [`sample`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SampleOptions {
    /// 0 for greedy; the logits are divided by it otherwise.
    pub temperature: f64,
    /// Keep only the `k` highest logits (and any equal to the `k`th); `None` or 0 keeps all.
    pub top_k: Option<usize>,
    /// Keep the smallest set of tokens whose probability reaches `p`; `None` or 1 keeps all.
    pub top_p: Option<f64>,
    /// transformers' repetition penalty over the previous tokens: a positive logit divided by it, a negative one
    /// multiplied; 1 is none.
    pub repetition_penalty: f64,
}

impl Default for SampleOptions {
    fn default() -> Self {
        SampleOptions {
            temperature: 1.0,
            top_k: None,
            top_p: None,
            repetition_penalty: 1.0,
        }
    }
}

/// A seeded sampler: one per decoding loop, so each step draws a new number.
#[derive(Debug, Clone)]
pub struct Sampler {
    state: u64,
}

impl Sampler {
    pub fn new(seed: u64) -> Self {
        Sampler { state: seed }
    }

    /// SplitMix64's next number.
    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A uniform number in `[0, 1)`.
    pub fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 * (1.0 / (1u64 << 53) as f64)
    }

    /// One token for each row of `logits` (`(vocab,)` gives one, `(batch, vocab)` one per row). `history` holds each
    /// row's tokens so far, for the repetition penalty: one slice per row, or none at all.
    pub fn sample(&mut self, logits: &Tensor, opts: &SampleOptions, history: &[&[u32]]) -> Result<Vec<u32>> {
        check(opts)?;
        let operands = [("logits", logits)];
        let rows: Vec<Vec<f32>> = match logits.rank() {
            1 => vec![logits
                .to_dtype(DType::F32)
                .and_then(|t| t.to_vec1())
                .op(OP, &operands)?],
            2 => logits
                .to_dtype(DType::F32)
                .and_then(|t| t.to_vec2())
                .op(OP, &operands)?,
            _ => return Err(Error::op(OP, &operands, "logits must be (vocab,) or (batch, vocab)")),
        };
        if !history.is_empty() && history.len() != rows.len() {
            return Err(Error::op(
                OP,
                &operands,
                format!(
                    "{} histories for {} rows: give one per row, or none",
                    history.len(),
                    rows.len()
                ),
            ));
        }
        let mut out = Vec::with_capacity(rows.len());
        for (i, row) in rows.iter().enumerate() {
            let previous = history.get(i).copied().unwrap_or(&[]);
            let probs =
                probabilities(row, opts, previous).map_err(|m| Error::op(OP, &operands, format!("row {i}: {m}")))?;
            out.push(self.draw(&probs, opts));
        }
        Ok(out)
    }

    fn draw(&mut self, probs: &[f32], opts: &SampleOptions) -> u32 {
        if opts.temperature == 0.0 {
            return argmax(probs);
        }
        let u = self.next_f64();
        let mut cum = 0.0f64;
        for (i, &q) in probs.iter().enumerate() {
            cum += f64::from(q);
            if u < cum {
                return i as u32;
            }
        }
        // Rounding left the sum under u: the last token with any probability.
        probs.iter().rposition(|&q| q > 0.0).unwrap_or(0) as u32
    }
}

/// The distribution one row of logits is sampled from, after the repetition penalty, temperature, top-k and top-p;
/// for a temperature of 0, all on the highest logit. Logits with a NaN, or with no finite value, are refused.
pub fn probabilities(logits: &[f32], opts: &SampleOptions, previous: &[u32]) -> std::result::Result<Vec<f32>, String> {
    if logits.is_empty() {
        return Err("no logits".to_string());
    }
    if logits.iter().any(|l| l.is_nan() || *l == f32::INFINITY) {
        return Err("the logits hold NaN or +inf".to_string());
    }
    if !logits.iter().any(|l| l.is_finite()) {
        return Err("no logit is finite".to_string());
    }
    let mut row = logits.to_vec();
    if opts.repetition_penalty != 1.0 {
        let p = opts.repetition_penalty as f32;
        let mut seen = previous.to_vec();
        seen.sort_unstable();
        seen.dedup();
        for &t in &seen {
            if let Some(l) = row.get_mut(t as usize) {
                *l = if *l < 0.0 { *l * p } else { *l / p };
            }
        }
    }
    if opts.temperature == 0.0 {
        let mut one = vec![0.0; row.len()];
        if let Some(slot) = one.get_mut(argmax(&row) as usize) {
            *slot = 1.0;
        }
        return Ok(one);
    }
    let t = opts.temperature as f32;
    for l in row.iter_mut() {
        *l /= t;
    }
    if let Some(k) = opts.top_k.filter(|&k| k > 0 && k < row.len()) {
        let mut sorted = row.clone();
        sorted.sort_unstable_by(|a, b| b.total_cmp(a));
        let kth = sorted[k - 1];
        for l in row.iter_mut() {
            if *l < kth {
                *l = f32::NEG_INFINITY;
            }
        }
    }
    let mut probs = softmax(&row);
    if let Some(p) = opts.top_p.filter(|&p| p < 1.0) {
        // transformers' order: ascending, a token goes while the probability up to and including it is at most
        // 1 - p, and the highest always stays.
        let mut order: Vec<usize> = (0..probs.len()).collect();
        order.sort_by(|&a, &b| probs[a].total_cmp(&probs[b]));
        let mut cum = 0.0f64;
        let last = order.len().saturating_sub(1);
        for (rank, &i) in order.iter().enumerate() {
            cum += f64::from(probs[i]);
            if cum <= 1.0 - p && rank < last {
                probs[i] = 0.0;
            } else {
                break;
            }
        }
        let total: f32 = probs.iter().sum();
        for q in probs.iter_mut() {
            *q /= total;
        }
    }
    Ok(probs)
}

/// One token for each row of `logits` with a new sampler seeded by `seed` (see [`Sampler::sample`]).
pub fn sample(logits: &Tensor, opts: &SampleOptions, history: &[&[u32]], seed: u64) -> Result<Vec<u32>> {
    Sampler::new(seed).sample(logits, opts, history)
}

fn check(opts: &SampleOptions) -> Result<()> {
    if !opts.temperature.is_finite() || opts.temperature < 0.0 {
        return Err(Error::invalid(
            OP,
            format!("temperature {} must be 0 or more", opts.temperature),
        ));
    }
    if let Some(p) = opts.top_p {
        if p.is_nan() || p <= 0.0 || p > 1.0 {
            return Err(Error::invalid(OP, format!("top_p {p} must be in (0, 1]")));
        }
    }
    if opts.repetition_penalty.is_nan() || opts.repetition_penalty <= 0.0 {
        return Err(Error::invalid(
            OP,
            format!("repetition_penalty {} must be positive", opts.repetition_penalty),
        ));
    }
    Ok(())
}

fn argmax(row: &[f32]) -> u32 {
    let mut best = 0usize;
    for (i, &v) in row.iter().enumerate() {
        if v > row[best] {
            best = i;
        }
    }
    best as u32
}

fn softmax(row: &[f32]) -> Vec<f32> {
    let max = row.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let exps: Vec<f32> = row.iter().map(|&l| (l - max).exp()).collect();
    let total: f32 = exps.iter().sum();
    exps.into_iter().map(|e| e / total).collect()
}

#[cfg(test)]
#[path = "sample_tests.rs"]
mod tests;
