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

//! How many tokens a prediction block drafts a step (Qwen4's and Nano's `mtp_drafts` is the most): the count at which a
//! reply's drafts pay, from how many of them the main model kept lately.
//!
//! A step with `n` drafts gives the drafts kept and one token more, `1 + p + .. + p^n` on average where the model keeps a
//! draft that follows kept ones with probability `p`, and takes `1 + n * COST` plain steps' time. The count grows while
//! the next draft adds more tokens for its time than the step gives so far. It goes by the tokens alone, never by a
//! clock, and starts anew with each reply, so a seed gives the same reply whatever else runs.

/// A draft's time, making and checking it, in plain steps: 0.47 to 0.50 on Nano's two files and 0.34 to 0.49 on Qwen4,
/// at one to three drafts (two Vulkan GPUs, plans/ML-Helper-Initial.md).
const COST: f32 = 0.48;

/// What is taken of a reply before its drafts are seen: two drafts tried, three quarters kept, which drafts one.
const FIRST_TRIED: f32 = 2.0;
const FIRST_KEPT: f32 = 1.5;

/// What a step leaves of the count of those before it, some 20 steps' worth. A reply whose drafts stopped paying is tried
/// again as its count fades.
const FADE: f32 = 0.95;

/// A reply's drafts as they fared, the older ones counted less.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DraftCount {
    tried: f32,
    kept: f32,
}

impl DraftCount {
    /// The drafts for the next step, at most `most`.
    pub fn next(&self, most: usize) -> usize {
        let p = (self.kept + FIRST_KEPT) / (self.tried + FIRST_TRIED);
        let (mut tokens, mut time, mut add) = (1.0, 1.0, 1.0);
        for n in 0..most {
            add *= p;
            if add * time <= tokens * COST {
                return n;
            }
            tokens += add;
            time += COST;
        }
        most
    }

    /// A step's drafts and how many of them the main model kept; a step without any counts too.
    pub fn saw(&mut self, drafted: usize, kept: usize) {
        // the drafts after the first refused one were not tried
        let tried = drafted.min(kept + 1);
        self.tried = self.tried * FADE + tried as f32;
        self.kept = self.kept * FADE + kept as f32;
    }
}

#[cfg(test)]
#[path = "draft_count_tests.rs"]
mod tests;
