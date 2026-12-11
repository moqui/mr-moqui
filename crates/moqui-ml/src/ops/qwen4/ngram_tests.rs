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

use super::*;

/// Qwen4-35B-A3B's constants, from its GGUF's `qwen4exp.ple.*` metadata.
pub(crate) fn qwen4_hash() -> NgramHash {
    NgramHash {
        ngram_size: 3,
        heads_per_ngram: 8,
        multipliers: vec![23703573157769, 20109073645365, 8052911324071],
        head_offsets: vec![
            0, 10000019, 20000098, 30000201, 40000322, 50000461, 60000602, 70000771, 80000960, 90001183, 100001412,
            110001659, 120001912, 130002173, 140002444, 150002747,
        ],
        head_sizes: vec![
            10000019, 10000079, 10000103, 10000121, 10000139, 10000141, 10000169, 10000189, 10000223, 10000229,
            10000247, 10000253, 10000261, 10000271, 10000303, 10000339,
        ],
        eos: 248044,
    }
}

const TOKENS: [u32; 7] = [9707, 11, 1879, 248044, 3555, 374, 279];

/// The rows transformers' `Qwen4MoeTextNGramEmbedding` gives `TOKENS` with no cache, from its algorithm (the segment
/// starts after each end of sequence, the signed remainder) emulated outside torch; the end of sequence token in the
/// middle cuts the context of the two tokens after it.
const WANT: [[u64; 16]; 7] = [
    [
        3759915, 10772454, 21318655, 34880915, 41145073, 52748765, 67589494, 72350923, 87531061, 97761344, 107615620,
        117288475, 127746522, 135470464, 146917604, 150053842,
    ],
    [
        320016, 19666582, 25340825, 33572389, 43068975, 59758013, 65041150, 74974686, 85778204, 92765055, 101523920,
        113709963, 125313089, 138066346, 149137929, 154534283,
    ],
    [
        1493539, 13961334, 29850523, 39605645, 49650693, 51895832, 63703312, 76852533, 89714991, 98277137, 104443735,
        113326305, 121960922, 130454388, 147128418, 156109795,
    ],
    [
        2027728, 13371938, 25747361, 31717575, 45563674, 50551292, 69475066, 70531920, 81947796, 90294048, 100581766,
        115761041, 125879234, 136547379, 149237165, 159089301,
    ],
    [
        4525023, 15074477, 24187676, 30607211, 48813550, 51687510, 63127099, 78389058, 88436498, 99590655, 102831474,
        113838309, 126234484, 136637406, 148570835, 156990066,
    ],
    [
        3520869, 13529671, 26818719, 37267563, 48129597, 56028755, 67151169, 77136466, 82701446, 94284519, 107548059,
        114807569, 123361082, 135100808, 147157370, 151470168,
    ],
    [
        4839646, 18101518, 21484443, 31551036, 41642775, 56099152, 68518371, 73140695, 89348584, 99725955, 100984389,
        111446450, 122095383, 132959414, 146118885, 150392661,
    ],
];

#[test]
fn rows_match_the_reference() {
    let hash = qwen4_hash();
    hash.validate().unwrap();
    let rows = NgramHistory::new().rows(&hash, &TOKENS);
    assert_eq!(rows.len(), TOKENS.len() * 16);
    for (t, want) in WANT.iter().enumerate() {
        assert_eq!(&rows[t * 16..(t + 1) * 16], want, "token {t}");
    }
}

#[test]
fn one_token_at_a_time_matches_the_prompt() {
    let hash = qwen4_hash();
    let whole = NgramHistory::new().rows(&hash, &TOKENS);
    let mut history = NgramHistory::new();
    let mut stepped = history.rows(&hash, &TOKENS[..2]);
    for &t in &TOKENS[2..] {
        stepped.extend(history.rows(&hash, &[t]));
    }
    assert_eq!(stepped, whole);
}

#[test]
fn validate_names_a_mismatch() {
    let mut hash = qwen4_hash();
    hash.head_sizes.pop();
    assert!(hash.validate().unwrap_err().contains("16 heads"));
}
