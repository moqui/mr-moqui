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
        ..Default::default()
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
fn a_temperature_too_small_to_divide_by_is_greedy() {
    assert_eq!(
        [0.0, 1e-60, 1e-7, 0.01, 1.0].map(super::temperature),
        [0.0, 0.0, 0.0, 0.01, 1.0]
    );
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

/// Random logits of `n`, a few equal (for top-k's ties).
fn logits(n: usize, seed: u64) -> Vec<f32> {
    let mut rng = Sampler::new(seed);
    (0..n)
        .map(|_| ((rng.next_f64() * 16.0 - 8.0) * 4.0).round() as f32 / 4.0)
        .collect()
}

#[test]
fn the_sparse_distribution_is_the_dense_one() {
    let row = logits(5000, 7);
    let previous = [3u32, 17, 17, 4000];
    for opts in [
        SampleOptions {
            temperature: 1.0,
            top_k: Some(20),
            top_p: Some(0.95),
            ..Default::default()
        },
        SampleOptions {
            temperature: 0.7,
            top_k: Some(20),
            top_p: Some(0.8),
            presence_penalty: 1.5,
            ..Default::default()
        },
        SampleOptions {
            temperature: 0.6,
            top_k: None,
            top_p: Some(0.9),
            min_p: Some(0.05),
            repetition_penalty: 1.2,
            ..Default::default()
        },
    ] {
        let dense = probabilities(&row, &opts, &previous).unwrap();
        let sparse = sparse_probabilities(&row, &opts, &previous).unwrap();
        let kept: Vec<usize> = (0..dense.len()).filter(|&i| dense[i] > 0.0).collect();
        assert_eq!(kept.len(), sparse.len(), "{opts:?}");
        for &(t, q) in &sparse {
            assert!(
                (dense[t as usize] - q).abs() < 1e-5,
                "{opts:?}: token {t} {q} against {}",
                dense[t as usize]
            );
        }
        assert!(sparse.windows(2).all(|w| w[0].1 >= w[1].1), "most probable first");
    }
    let greedy = SampleOptions {
        temperature: 0.0,
        ..Default::default()
    };
    assert_eq!(
        sparse_probabilities(&row, &greedy, &[]).unwrap(),
        vec![(argmax(&row), 1.0)]
    );
}

/// A row's `k + n + 1` highest `(index, logit)` and the previous tokens' logits, as a top-k on the device gives them.
type Pairs = Vec<(u32, f32)>;

fn candidates(row: &[f32], k: usize, previous: &[u32]) -> (Pairs, Pairs) {
    let mut seen = previous.to_vec();
    seen.sort_unstable();
    seen.dedup();
    let mut order: Vec<u32> = (0..row.len() as u32).collect();
    order.sort_by(|&a, &b| row[b as usize].total_cmp(&row[a as usize]));
    let top = order[..k + seen.len() + 1]
        .iter()
        .map(|&i| (i, row[i as usize]))
        .collect();
    let extra = seen.iter().map(|&i| (i, row[i as usize])).collect();
    (top, extra)
}

#[test]
fn candidates_give_the_rows_distribution() {
    // Without ties; the previous tokens among the highest, so the penalties move them past the k-th and others in.
    let mut rng = Sampler::new(11);
    let row: Vec<f32> = (0..5000).map(|_| (rng.next_f64() * 16.0 - 8.0) as f32).collect();
    let mut order: Vec<u32> = (0..row.len() as u32).collect();
    order.sort_by(|&a, &b| row[b as usize].total_cmp(&row[a as usize]));
    let previous = vec![order[0], order[3], order[3], order[19], order[25], 4000, 7];
    for opts in [
        SampleOptions {
            temperature: 1.0,
            top_k: Some(20),
            top_p: Some(0.95),
            ..Default::default()
        },
        SampleOptions {
            temperature: 0.7,
            top_k: Some(20),
            top_p: Some(0.8),
            presence_penalty: 1.5,
            ..Default::default()
        },
        // a penalty that raises the previous tokens
        SampleOptions {
            temperature: 0.6,
            top_k: Some(5),
            min_p: Some(0.05),
            presence_penalty: -4.0,
            repetition_penalty: 0.8,
            ..Default::default()
        },
    ] {
        let k = opts.top_k.unwrap();
        let (top, extra) = candidates(&row, k, &previous);
        let got = sparse_probabilities_of(&top, &extra, &opts, &previous)
            .unwrap()
            .unwrap();
        let want = sparse_probabilities(&row, &opts, &previous).unwrap();
        assert_eq!(got.len(), want.len(), "{opts:?}");
        for (g, w) in got.iter().zip(&want) {
            assert_eq!(g.0, w.0, "{opts:?}");
            assert!((g.1 - w.1).abs() < 1e-6, "{opts:?}: {g:?} against {w:?}");
        }
    }
    // Too few candidates, or a previous token missing, is refused.
    let opts = SampleOptions {
        temperature: 1.0,
        top_k: Some(20),
        presence_penalty: 1.0,
        ..Default::default()
    };
    let (top, extra) = candidates(&row, 20, &previous);
    assert!(sparse_probabilities_of(&top[..top.len() - 1], &extra, &opts, &previous).is_err());
    assert!(sparse_probabilities_of(&top, &extra[1..], &opts, &previous).is_err());
    // Ties at the k-th that may reach past the candidates: the caller reads the row.
    let tied = vec![1.0f32; 100];
    let (top, extra) = candidates(&tied, 20, &[]);
    assert_eq!(sparse_probabilities_of(&top, &extra, &opts, &[]).unwrap(), None);
}

#[test]
fn speculating_draws_from_the_target() {
    // A target and a different draft distribution over 5 tokens: drafts drawn from q, kept or replaced, come out as p.
    let p = [(0u32, 0.4f32), (1, 0.3), (2, 0.2), (3, 0.1)];
    let q = [(1u32, 0.5f32), (0, 0.2), (4, 0.2), (2, 0.1)];
    let mut rng = Sampler::new(11);
    let trials = 200_000;
    let mut counts = [0usize; 5];
    for _ in 0..trials {
        let d = draw_sparse(&q, rng.next_f64());
        let (u, v) = (rng.next_f64(), rng.next_f64());
        let t = speculate(&p, &q, d, u, v).unwrap_or(d);
        counts[t as usize] += 1;
    }
    for &(t, want) in &p {
        let got = counts[t as usize] as f64 / trials as f64;
        assert!((got - f64::from(want)).abs() < 0.005, "token {t}: {got} against {want}");
    }
    assert_eq!(counts[4], 0, "a token p never draws");
}
