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
//! temperature of 0 is greedy (the first highest logit, as `argmax`). vLLM's presence penalty (subtracted from the
//! logit of each previous token, before the temperature) and min-p (after top-p: a token goes when its probability is
//! under `min_p` times the highest) are the steps llama.cpp and vLLM add.
//!
//! [`sparse_probabilities`] gives the same distribution as its tokens with any probability, for a model's sampling
//! loop that only reads those (with a top-k, a linear selection in place of a sort of the vocabulary), and
//! [`speculate`] checks a drafted token against it, as speculative sampling does.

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
    /// vLLM's presence penalty: subtracted from the logit of each token among the previous ones; 0 is none.
    pub presence_penalty: f64,
    /// Drop a token whose probability (after top-p) is under `min_p` times the highest; `None` or 0 keeps all.
    pub min_p: Option<f64>,
}

/// The least temperature that is not greedy: under it the logits over it are no longer numbers, and the highest had all of
/// the probability well before.
const LEAST_TEMPERATURE: f64 = 1e-6;

/// The temperature asked for as [`SampleOptions`] takes it: 0, greedy, for one too small to divide by.
pub fn temperature(asked: f64) -> f64 {
    if asked > 0.0 && asked < LEAST_TEMPERATURE {
        0.0
    } else {
        asked
    }
}

impl Default for SampleOptions {
    fn default() -> Self {
        SampleOptions {
            temperature: 1.0,
            top_k: None,
            top_p: None,
            repetition_penalty: 1.0,
            presence_penalty: 0.0,
            min_p: None,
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

/// The distribution one row of logits is sampled from, after the repetition and presence penalties, temperature,
/// top-k, top-p and min-p; for a temperature of 0, all on the highest logit. Logits with a NaN, or with no finite value,
/// are refused.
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
    penalize(&mut row, opts, previous);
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
        // the k-th highest, the vocabulary not sorted for it
        let kth = *row.clone().select_nth_unstable_by(k - 1, |a, b| b.total_cmp(a)).1;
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
        // (those with no probability, a top-k's rest or a mask's, would come first and change nothing)
        let mut order: Vec<usize> = (0..probs.len()).filter(|&i| probs[i] != 0.0).collect();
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
    if let Some(m) = opts.min_p.filter(|&m| m > 0.0) {
        let floor = m as f32 * probs.iter().copied().fold(0.0, f32::max);
        for q in probs.iter_mut() {
            if *q < floor {
                *q = 0.0;
            }
        }
        let total: f32 = probs.iter().sum();
        for q in probs.iter_mut() {
            *q /= total;
        }
    }
    Ok(probs)
}

/// The repetition and presence penalties on the previous tokens' logits (each token once).
fn penalize(row: &mut [f32], opts: &SampleOptions, previous: &[u32]) {
    if !penalized(opts) {
        return;
    }
    let (p, presence) = (opts.repetition_penalty as f32, opts.presence_penalty as f32);
    let mut seen = previous.to_vec();
    seen.sort_unstable();
    seen.dedup();
    for &t in &seen {
        if let Some(l) = row.get_mut(t as usize) {
            if p != 1.0 {
                *l = if *l < 0.0 { *l * p } else { *l / p };
            }
            *l -= presence;
        }
    }
}

/// [`probabilities`] as the tokens with any probability and their probabilities, the most probable first. With a
/// top-k the vocabulary is not sorted: its `k` highest are selected in place (and any equal to the `k`th), the rest
/// of the steps run over those.
pub fn sparse_probabilities(
    logits: &[f32],
    opts: &SampleOptions,
    previous: &[u32],
) -> std::result::Result<Vec<(u32, f32)>, String> {
    if logits.is_empty() {
        return Err("no logits".to_string());
    }
    if logits.iter().any(|l| l.is_nan() || *l == f32::INFINITY) {
        return Err("the logits hold NaN or +inf".to_string());
    }
    let mut row = logits.to_vec();
    penalize(&mut row, opts, previous);
    if opts.temperature == 0.0 {
        return Ok(vec![(argmax(&row), 1.0)]);
    }
    let mut cand: Vec<u32> = (0..row.len() as u32).collect();
    if let Some(k) = opts.top_k.filter(|&k| k > 0 && k < row.len()) {
        cand.select_nth_unstable_by(k - 1, |&a, &b| row[b as usize].total_cmp(&row[a as usize]));
        let kth = row[cand[k - 1] as usize];
        // Any beyond the k-th that equal it stay, as the dense form keeps them.
        let ties: Vec<u32> = cand[k..].iter().copied().filter(|&i| row[i as usize] == kth).collect();
        cand.truncate(k);
        cand.extend(ties);
    }
    let cand: Vec<(u32, f32)> = cand.into_iter().map(|i| (i, row[i as usize])).collect();
    finish(cand, opts)
}

/// [`sparse_probabilities`] from a row's candidates, as a top-k on the device gives them (`candle_nn::fused::top_k`):
/// `top`, the row's `k + n + 1` highest logits (or more) as `(index, logit)` (`k` the top-k, `n` the previous tokens,
/// each once), and `extra`, the logits of the previous tokens and maybe others. A token not among them is unpenalized
/// and no higher than any of `top`, so the distribution is the full row's, unless the `k`th highest after the penalties
/// equals the lowest of `top` (others outside may equal it, and the full row keeps those ties): then `None`, for the
/// caller to read the row. Needs a top-k and a temperature above 0.
pub fn sparse_probabilities_of(
    top: &[(u32, f32)],
    extra: &[(u32, f32)],
    opts: &SampleOptions,
    previous: &[u32],
) -> std::result::Result<Option<Vec<(u32, f32)>>, String> {
    let Some(k) = opts.top_k.filter(|&k| k > 0) else {
        return Err("candidates need a top-k".to_string());
    };
    if opts.temperature == 0.0 {
        return Err("candidates need a temperature above 0".to_string());
    }
    if top.iter().chain(extra).any(|(_, l)| l.is_nan() || *l == f32::INFINITY) {
        return Err("the logits hold NaN or +inf".to_string());
    }
    let mut seen = if penalized(opts) { previous.to_vec() } else { Vec::new() };
    seen.sort_unstable();
    seen.dedup();
    if top.len() <= k.saturating_add(seen.len()) {
        return Err(format!(
            "{} candidates for a top-k of {k} after {} previous tokens",
            top.len(),
            seen.len()
        ));
    }
    let floor = top.iter().map(|&(_, l)| l).fold(f32::INFINITY, f32::min);
    let mut cand: Vec<(u32, f32)> = top.iter().chain(extra).copied().collect();
    cand.sort_unstable_by_key(|&(i, _)| i);
    cand.dedup_by_key(|&mut (i, _)| i);
    if let Some(t) = seen
        .iter()
        .find(|t| cand.binary_search_by_key(*t, |&(i, _)| i).is_err())
    {
        return Err(format!("previous token {t} is not among the candidates"));
    }
    let (p, presence) = (opts.repetition_penalty as f32, opts.presence_penalty as f32);
    for (i, l) in cand.iter_mut() {
        if seen.binary_search(i).is_ok() {
            if p != 1.0 {
                *l = if *l < 0.0 { *l * p } else { *l / p };
            }
            *l -= presence;
        }
    }
    cand.sort_by(|a, b| b.1.total_cmp(&a.1).then(b.0.cmp(&a.0)));
    let kth = cand[k - 1].1;
    if kth <= floor {
        return Ok(None);
    }
    cand.retain(|&(_, l)| l >= kth);
    finish(cand, opts).map(Some)
}

/// Whether the repetition or presence penalty changes any logit.
pub(crate) fn penalized(opts: &SampleOptions) -> bool {
    opts.repetition_penalty != 1.0 || opts.presence_penalty != 0.0
}

/// The steps after the top-k, over its candidates `(index, logit)` with the penalties applied: the softmax at the
/// temperature, top-p and min-p; the most probable first.
fn finish(mut cand: Vec<(u32, f32)>, opts: &SampleOptions) -> std::result::Result<Vec<(u32, f32)>, String> {
    cand.retain(|&(_, l)| l.is_finite());
    if cand.is_empty() {
        return Err("no logit is finite".to_string());
    }
    // Most probable first; among equals the higher index first, so top-p drops the lower index first, as the dense
    // form's ascending stable order does.
    cand.sort_by(|a, b| b.1.total_cmp(&a.1).then(b.0.cmp(&a.0)));
    let t = opts.temperature as f32;
    let max = cand[0].1 / t;
    let exps: Vec<f32> = cand.iter().map(|&(_, l)| (l / t - max).exp()).collect();
    let total: f32 = exps.iter().sum();
    let mut probs: Vec<(u32, f32)> = cand.iter().zip(exps).map(|(&(i, _), e)| (i, e / total)).collect();
    if let Some(p) = opts.top_p.filter(|&p| p < 1.0) {
        // As the dense form: from the least probable, a token goes while the probability up to and including it is at
        // most 1 - p; the most probable always stays.
        let mut cum = 0.0f64;
        let mut keep = probs.len();
        for (rank, &(_, q)) in probs.iter().enumerate().rev() {
            cum += f64::from(q);
            if cum <= 1.0 - p && rank > 0 {
                keep = rank;
            } else {
                break;
            }
        }
        probs.truncate(keep);
        let total: f32 = probs.iter().map(|&(_, q)| q).sum();
        for (_, q) in probs.iter_mut() {
            *q /= total;
        }
    }
    if let Some(m) = opts.min_p.filter(|&m| m > 0.0) {
        let floor = m as f32 * probs[0].1;
        probs.retain(|&(_, q)| q >= floor);
        let total: f32 = probs.iter().map(|&(_, q)| q).sum();
        for (_, q) in probs.iter_mut() {
            *q /= total;
        }
    }
    Ok(probs)
}

/// A token drawn from a sparse distribution with a uniform number in `[0, 1)`.
pub fn draw_sparse(probs: &[(u32, f32)], u: f64) -> u32 {
    let mut cum = 0.0f64;
    for &(t, q) in probs {
        cum += f64::from(q);
        if u < cum {
            return t;
        }
    }
    probs.last().map_or(0, |&(t, _)| t)
}

/// Speculative sampling's check of a drafted token `draft`, drawn from `q`, against the target distribution `p` (both
/// from [`sparse_probabilities`]): kept with probability `min(1, p(d) / q(d))` (`None`), else a token drawn from what
/// `p` has over `q` (`max(0, p - q)`, normalized), which then follows in its place. `u` and `v` are uniform numbers in
/// `[0, 1)`. The tokens that come out are distributed as `p` alone would draw them (Leviathan et al., 2023).
pub fn speculate(p: &[(u32, f32)], q: &[(u32, f32)], draft: u32, u: f64, v: f64) -> Option<u32> {
    let at = |d: &[(u32, f32)], t: u32| d.iter().find(|&&(i, _)| i == t).map_or(0.0, |&(_, x)| x);
    let (pd, qd) = (at(p, draft), at(q, draft));
    if qd > 0.0 && u < f64::from((pd / qd).min(1.0)) {
        return None;
    }
    let residual: Vec<(u32, f32)> = p
        .iter()
        .map(|&(t, x)| (t, (x - at(q, t)).max(0.0)))
        .filter(|&(_, x)| x > 0.0)
        .collect();
    let total: f32 = residual.iter().map(|&(_, x)| x).sum();
    if total <= 0.0 {
        // p is q where q drew from (rounding): p itself.
        return Some(draw_sparse(p, v));
    }
    let residual: Vec<(u32, f32)> = residual.into_iter().map(|(t, x)| (t, x / total)).collect();
    Some(draw_sparse(&residual, v))
}

/// One token for each row of `logits` with a new sampler seeded by `seed` (see [`Sampler::sample`]).
pub fn sample(logits: &Tensor, opts: &SampleOptions, history: &[&[u32]], seed: u64) -> Result<Vec<u32>> {
    Sampler::new(seed).sample(logits, opts, history)
}

pub(crate) fn check(opts: &SampleOptions) -> Result<()> {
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
    if let Some(m) = opts.min_p {
        if m.is_nan() || !(0.0..=1.0).contains(&m) {
            return Err(Error::invalid(OP, format!("min_p {m} must be in [0, 1]")));
        }
    }
    if !opts.presence_penalty.is_finite() {
        return Err(Error::invalid(
            OP,
            format!("presence_penalty {} must be finite", opts.presence_penalty),
        ));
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
