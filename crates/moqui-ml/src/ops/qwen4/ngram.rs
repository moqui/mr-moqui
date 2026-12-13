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

//! The n-gram hash of Qwen4's per-layer embedding (PLE): each token reads `heads` rows of one large table (the
//! "engram"), half hashed from the token and the one before it, half from those and the one before that.
//!
//! As llama.cpp's `llm_graph_input_qwen4exp_ple::set_input` and transformers' `Qwen4MoeTextNGramEmbedding` compute it:
//! the context is the token and its predecessors, newest first; a predecessor that is missing (before the start) or an
//! end of sequence token turns itself and every older one into the end of sequence token, while the token's own end of
//! sequence does not cut its context. For each n-gram size `n` the first `n` context tokens are mixed as
//! `(t0 * m0) ^ (t1 * m1) ^ ...` in wrapping `u64` arithmetic, and each of that size's heads takes the mix modulo its own
//! prime and adds its offset into the table. The multipliers keep every product under 2^63, so the unsigned remainder
//! here and transformers' signed one agree.

/// The hash's constants, as a GGUF's `qwen4exp.ple.*` metadata gives them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NgramHash {
    /// The largest n-gram, so `ngram_size - 1` predecessors are read (3 in Qwen4-35B-A3B).
    pub ngram_size: usize,
    /// Heads per n-gram size; sizes 2..=ngram_size each have this many, in that order.
    pub heads_per_ngram: usize,
    /// One multiplier per context position, newest first (`ple.layer_multipliers`).
    pub multipliers: Vec<u64>,
    /// Each head's first row in the table (`ple.head_offsets`).
    pub head_offsets: Vec<u64>,
    /// Each head's row count, a prime (`ple.head_vocab_sizes`).
    pub head_sizes: Vec<u64>,
    /// The end of sequence token, which also stands for a missing predecessor.
    pub eos: u32,
}

impl NgramHash {
    /// The heads, and so the rows each token reads.
    pub fn heads(&self) -> usize {
        (self.ngram_size - 1) * self.heads_per_ngram
    }

    /// Checks that the constants fit together, naming the first that does not.
    pub fn validate(&self) -> Result<(), String> {
        if self.ngram_size < 2 {
            return Err(format!("ngram_size must be at least 2, got {}", self.ngram_size));
        }
        if self.multipliers.len() < self.ngram_size {
            return Err(format!(
                "{} multipliers for n-grams of {}",
                self.multipliers.len(),
                self.ngram_size
            ));
        }
        let heads = self.heads();
        if self.head_offsets.len() != heads || self.head_sizes.len() != heads {
            return Err(format!(
                "{heads} heads but {} offsets and {} sizes",
                self.head_offsets.len(),
                self.head_sizes.len()
            ));
        }
        if self.head_sizes.contains(&0) {
            return Err("a head has no rows".to_string());
        }
        Ok(())
    }

    /// The table rows of one token, given its context newest first (`context[0]` is the token itself, already cut at an
    /// end of sequence by [`NgramHistory`]), head by head.
    pub fn rows(&self, context: &[u32], out: &mut Vec<u64>) {
        for n in 2..=self.ngram_size {
            let mut mixed = 0u64;
            for (j, &t) in context.iter().take(n).enumerate() {
                mixed ^= (t as u64).wrapping_mul(self.multipliers[j]);
            }
            let base = (n - 2) * self.heads_per_ngram;
            for h in base..base + self.heads_per_ngram {
                out.push(mixed % self.head_sizes[h] + self.head_offsets[h]);
            }
        }
    }
}

/// The predecessors one sequence's next token hashes with, kept across calls so that decoding a token at a time gives
/// the rows a whole prompt at once does.
#[derive(Debug, Clone, Default)]
pub struct NgramHistory {
    /// The last tokens seen, oldest first, at most `ngram_size - 1`.
    recent: Vec<u32>,
}

impl NgramHistory {
    /// A history with no tokens: the first token's predecessors read as missing.
    pub fn new() -> Self {
        NgramHistory::default()
    }

    /// The table rows of each of `tokens`, in order, `hash.heads()` per token; the tokens join the history.
    pub fn rows(&mut self, hash: &NgramHash, tokens: &[u32]) -> Vec<u64> {
        let n_prev = hash.ngram_size - 1;
        let mut out = Vec::with_capacity(tokens.len() * hash.heads());
        let mut context = vec![0u32; hash.ngram_size];
        for &token in tokens {
            context[0] = token;
            let mut cut = false;
            for (s, slot) in context.iter_mut().enumerate().skip(1) {
                // `s` positions back: from the end of `recent`, or missing past its start.
                let prev = self.recent.len().checked_sub(s).map(|i| self.recent[i]);
                *slot = match prev {
                    Some(t) if !cut && t != hash.eos => t,
                    _ => {
                        cut = true;
                        hash.eos
                    }
                };
            }
            hash.rows(&context, &mut out);
            self.recent.push(token);
            if self.recent.len() > n_prev {
                self.recent.remove(0);
            }
        }
        out
    }
}

#[cfg(test)]
#[path = "ngram_tests.rs"]
mod tests;
