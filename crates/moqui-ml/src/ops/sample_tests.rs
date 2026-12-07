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

//! Sampling: the distribution against transformers' processors in generate's order (testdata/gen/ops.py, within 1e-5),
//! greedy, and a seed's repeatability.

use crate::tensor::Tensor;

use super::*;
use crate::testdata::test_device;
use crate::testdata::{array, manifest};

fn previous() -> Vec<u32> {
    manifest("ops")["sample_previous"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap() as u32)
        .collect()
}

#[test]
fn the_distribution_matches_transformers() {
    let (logits, _) = array("ops", "sample_logits");
    let (expected, _) = array("ops", "sample_probs");
    let opts = SampleOptions {
        temperature: 0.7,
        top_k: Some(10),
        top_p: Some(0.8),
        repetition_penalty: 1.3,
    };
    let probs = probabilities(&logits, &opts, &previous()).unwrap();
    for (i, (p, e)) in probs.iter().zip(&expected).enumerate() {
        assert!((p - e).abs() < 1e-5, "token {i}: {p} against {e}");
    }
}

#[test]
fn greedy_takes_the_highest_after_the_penalty() {
    let (logits, _) = array("ops", "sample_logits");
    let greedy = manifest("ops")["sample_greedy"].as_u64().unwrap() as u32;
    let t = Tensor::from_vec(logits, 32, &test_device()).unwrap();
    let opts = SampleOptions {
        temperature: 0.0,
        repetition_penalty: 1.3,
        ..Default::default()
    };
    assert_eq!(sample(&t, &opts, &[&previous()], 7).unwrap(), vec![greedy]);
}

#[test]
fn a_seed_repeats_and_draws_follow_the_distribution() {
    let logits = Tensor::new(&[[0.0f32, 1.0, 2.0, 3.0], [3.0, 2.0, 1.0, 0.0]], &test_device()).unwrap();
    let opts = SampleOptions::default();
    let mut a = Sampler::new(42);
    let mut b = Sampler::new(42);
    let first: Vec<Vec<u32>> = (0..20).map(|_| a.sample(&logits, &opts, &[]).unwrap()).collect();
    let second: Vec<Vec<u32>> = (0..20).map(|_| b.sample(&logits, &opts, &[]).unwrap()).collect();
    assert_eq!(first, second);
    let mut counts = [0usize; 4];
    let mut s = Sampler::new(1);
    let row = Tensor::new(&[0.0f32, 1.0, 2.0, 3.0], &test_device()).unwrap();
    for _ in 0..4000 {
        counts[s.sample(&row, &opts, &[]).unwrap()[0] as usize] += 1;
    }
    // softmax([0, 1, 2, 3]) = 0.032, 0.087, 0.237, 0.644
    assert!(counts[3] > 2400 && counts[3] < 2750 && counts[0] < 200, "{counts:?}");
    let top1 = SampleOptions {
        top_k: Some(1),
        ..Default::default()
    };
    assert_eq!(s.sample(&row, &top1, &[]).unwrap(), vec![3]);
}

#[test]
fn bad_options_are_refused() {
    let row = Tensor::new(&[0.0f32, 1.0], &test_device()).unwrap();
    let bad = SampleOptions {
        top_p: Some(1.5),
        ..Default::default()
    };
    assert!(sample(&row, &bad, &[], 0)
        .unwrap_err()
        .to_string()
        .contains("top_p 1.5"));
    let bad = SampleOptions {
        temperature: -1.0,
        ..Default::default()
    };
    assert!(sample(&row, &bad, &[], 0).is_err());
}

#[test]
fn nan_and_infinite_logits_are_refused() {
    let opts = SampleOptions::default();
    for row in [
        [0.0f32, f32::NAN, 1.0],
        [f32::NEG_INFINITY; 3],
        [0.0, f32::INFINITY, 1.0],
    ] {
        let t = Tensor::new(&row, &test_device()).unwrap();
        let err = sample(&t, &opts, &[], 0).unwrap_err().to_string();
        assert!(err.starts_with("sample (logits [3] f32): row 0:"), "{err}");
    }
    let greedy = SampleOptions {
        temperature: 0.0,
        ..Default::default()
    };
    let t = Tensor::new(&[f32::NEG_INFINITY; 3], &test_device()).unwrap();
    assert!(sample(&t, &greedy, &[], 0).is_err(), "greedy too");
}

#[test]
fn each_row_has_its_own_history() {
    let logits = Tensor::new(&[[2.0f32, 1.9], [2.0, 1.9]], &test_device()).unwrap();
    let opts = SampleOptions {
        temperature: 0.0,
        repetition_penalty: 2.0,
        ..Default::default()
    };
    // Row 0 has said token 0 before, so its penalty turns it to token 1; row 1 has not.
    assert_eq!(sample(&logits, &opts, &[&[0], &[]], 0).unwrap(), vec![1, 0]);
    let err = sample(&logits, &opts, &[&[0]], 0).unwrap_err().to_string();
    assert!(err.contains("1 histories for 2 rows"), "{err}");
}
