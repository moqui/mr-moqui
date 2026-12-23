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

//! Attention against PyTorch's `F.scaled_dot_product_attention` (testdata/gen/ops.py); f32, within 1e-5 absolute and
//! relative.

use crate::tensor::{DType, Device, Tensor};

use super::*;
use crate::testdata::{assert_close, half_dtype, on_test_device, tensor, test_device};

fn t(name: &str) -> Tensor {
    tensor("ops", name)
}

fn sdpa(q: &str, k: &str, v: &str, opts: &SdpaOptions) -> Tensor {
    scaled_dot_product_attention(&t(q), &t(k), &t(v), opts).unwrap()
}

#[test]
fn matches_pytorch_plain_causal_and_scaled() {
    let plain = sdpa("sdpa_q", "sdpa_k", "sdpa_v", &SdpaOptions::default());
    assert_close(&plain, &t("sdpa_plain"), 1e-5, 1e-5, "plain");
    let causal = sdpa(
        "sdpa_q",
        "sdpa_k",
        "sdpa_v",
        &SdpaOptions {
            causal: Causal::TopLeft,
            ..Default::default()
        },
    );
    assert_close(&causal, &t("sdpa_causal"), 1e-5, 1e-5, "causal");
    let scaled = sdpa(
        "sdpa_q",
        "sdpa_k",
        "sdpa_v",
        &SdpaOptions {
            scale: Some(0.5),
            ..Default::default()
        },
    );
    assert_close(&scaled, &t("sdpa_scale"), 1e-5, 1e-5, "scale");
}

#[test]
fn matches_pytorch_grouped_query_and_masks() {
    let gqa = sdpa(
        "sdpa_q",
        "sdpa_kg",
        "sdpa_vg",
        &SdpaOptions {
            causal: Causal::TopLeft,
            ..Default::default()
        },
    );
    assert_close(&gqa, &t("sdpa_gqa_causal"), 1e-5, 1e-5, "grouped-query causal");
    let mask = t("sdpa_float_mask");
    let float = sdpa(
        "sdpa_q",
        "sdpa_k",
        "sdpa_v",
        &SdpaOptions {
            attn_mask: Some(&mask),
            ..Default::default()
        },
    );
    assert_close(&float, &t("sdpa_float"), 1e-5, 1e-5, "float mask");
    let bool_mask = t("sdpa_bool_mask").to_dtype(DType::U8).unwrap();
    let boolean = sdpa(
        "sdpa_q",
        "sdpa_k",
        "sdpa_v",
        &SdpaOptions {
            attn_mask: Some(&bool_mask),
            ..Default::default()
        },
    );
    assert_close(&boolean, &t("sdpa_bool"), 1e-5, 1e-5, "boolean mask");
    // Two queries at the end of six keys: the causal diagonal shifted by 4, as with a cache.
    let offset = sdpa(
        "sdpa_q2",
        "sdpa_k6",
        "sdpa_v6",
        &SdpaOptions {
            causal: Causal::BottomRight,
            ..Default::default()
        },
    );
    assert_close(&offset, &t("sdpa_offset"), 1e-5, 1e-5, "causal offset");
}

#[test]
fn takes_three_dims_and_half_precision() {
    let q = t("sdpa_q").squeeze(0).unwrap();
    let k = t("sdpa_k").squeeze(0).unwrap();
    let v = t("sdpa_v").squeeze(0).unwrap();
    let out = scaled_dot_product_attention(&q, &k, &v, &SdpaOptions::default()).unwrap();
    assert_close(&out, &t("sdpa_plain").squeeze(0).unwrap(), 1e-5, 1e-5, "3-d");
    let half = half_dtype(&q.device());
    let h = |x: &Tensor| x.to_dtype(half).unwrap();
    let out = scaled_dot_product_attention(&h(&q), &h(&k), &h(&v), &SdpaOptions::default()).unwrap();
    assert_eq!(out.dtype(), half);
    assert_close(&out, &t("sdpa_plain").squeeze(0).unwrap(), 3e-2, 3e-2, "half precision");
}

#[test]
fn errors_name_the_operation_shapes_and_dtypes() {
    let q = Tensor::zeros((1, 3, 5, 8), DType::F32, &test_device()).unwrap();
    let k = Tensor::zeros((1, 2, 5, 8), DType::F32, &test_device()).unwrap();
    let err = scaled_dot_product_attention(&q, &k, &k, &SdpaOptions::default())
        .unwrap_err()
        .to_string();
    assert!(
        err.starts_with("scaled_dot_product_attention (query [1, 3, 5, 8] f32, key [1, 2, 5, 8] f32"),
        "{err}"
    );
    assert!(err.contains("not a multiple"), "{err}");
}

#[test]
fn integer_masks_are_boolean_and_offsets_match_bottom_right() {
    for dtype in [DType::I64, DType::U32] {
        let mask = t("sdpa_bool_mask").to_dtype(dtype).unwrap();
        let out = sdpa(
            "sdpa_q",
            "sdpa_k",
            "sdpa_v",
            &SdpaOptions {
                attn_mask: Some(&mask),
                ..Default::default()
            },
        );
        assert_close(&out, &t("sdpa_bool"), 1e-5, 1e-5, "integer mask");
    }
    let opts = SdpaOptions {
        causal: Causal::Offset(4),
        ..Default::default()
    };
    assert_close(
        &sdpa("sdpa_q2", "sdpa_k6", "sdpa_v6", &opts),
        &t("sdpa_offset"),
        1e-5,
        1e-5,
        "offset 4",
    );
    assert_eq!(Causal::BottomRight.diagonal(2, 6), Some(4));
    assert_eq!(Causal::TopLeft.diagonal(2, 6), Some(0));
}

/// A left-padded batch with a causal and a padding mask: the padded rows have every key masked. Two attention calls
/// stay finite, and the real rows give what the same sequence gives alone.
#[test]
fn a_left_padded_batch_stays_finite_through_two_layers() {
    let dev = test_device();
    let x = Tensor::randn(0f32, 1.0, (2, 2, 4, 8), &dev).unwrap();
    // Batch 0 has two padding positions on the left; batch 1 none.
    let pad = Tensor::new(&[[0u8, 0, 1, 1], [1, 1, 1, 1]], &dev)
        .unwrap()
        .reshape((2, 1, 1, 4))
        .unwrap();
    let opts = SdpaOptions {
        attn_mask: Some(&pad),
        causal: Causal::TopLeft,
        ..Default::default()
    };
    let one = scaled_dot_product_attention(&x, &x, &x, &opts).unwrap();
    let two = scaled_dot_product_attention(&one, &one, &one, &opts).unwrap();
    let all: Vec<f32> = two.flatten_all().unwrap().to_vec1().unwrap();
    assert!(
        all.iter().all(|v| v.is_finite()),
        "a padded row spread non-finite values"
    );

    let real = x.narrow(0, 0, 1).unwrap().narrow(2, 2, 2).unwrap();
    let causal = SdpaOptions {
        causal: Causal::TopLeft,
        ..Default::default()
    };
    let alone_one = scaled_dot_product_attention(&real, &real, &real, &causal).unwrap();
    let alone_two = scaled_dot_product_attention(&alone_one, &alone_one, &alone_one, &causal).unwrap();
    let padded_real = two.narrow(0, 0, 1).unwrap().narrow(2, 2, 2).unwrap();
    assert_close(&padded_real, &alone_two, 1e-5, 1e-5, "real rows of the padded batch");
}

fn random(shape: &[usize], seed: u64) -> Tensor {
    crate::ops::randn(shape, &mut crate::ops::Sampler::new(seed), DType::F32, &Device::Cpu).unwrap()
}

/// A decode's steps: one query against a growing number of keys, past four times the queries, and eight queries against
/// a few keys, on the test device as on candle's CPU.
#[test]
fn a_decodes_growing_keys_match_the_cpu_at_every_step() {
    let q = random(&[1, 2, 1, 16], 4);
    let k_all = random(&[1, 2, 9, 16], 5);
    let v_all = random(&[1, 2, 9, 16], 6);
    let q_d = on_test_device(&q);
    for n in 1..=9 {
        let (k, v) = (k_all.narrow(2, 0, n).unwrap(), v_all.narrow(2, 0, n).unwrap());
        let (k_d, v_d) = (on_test_device(&k), on_test_device(&v));
        for causal in [Causal::None, Causal::BottomRight] {
            let opts = SdpaOptions {
                causal,
                ..Default::default()
            };
            let expected = scaled_dot_product_attention(&q, &k, &v, &opts).unwrap();
            let got = scaled_dot_product_attention(&q_d, &k_d, &v_d, &opts).unwrap();
            assert_close(
                &got,
                &on_test_device(&expected),
                1e-5,
                1e-5,
                &format!("{n} keys, {causal:?}"),
            );
        }
    }
    // eight queries against fewer keys than a quarter of them, and then more (no causal mask: each query sees them all)
    let q = random(&[1, 2, 8, 16], 7);
    let q_d = on_test_device(&q);
    for n in 1..=3 {
        let (k, v) = (k_all.narrow(2, 0, n).unwrap(), v_all.narrow(2, 0, n).unwrap());
        let opts = SdpaOptions::default();
        let expected = scaled_dot_product_attention(&q, &k, &v, &opts).unwrap();
        let got = scaled_dot_product_attention(&q_d, &on_test_device(&k), &on_test_device(&v), &opts).unwrap();
        assert_close(
            &got,
            &on_test_device(&expected),
            1e-5,
            1e-5,
            &format!("8 queries, {n} keys"),
        );
    }
}

/// On candle's CPU the direct path against the general one; on another device, the device's attention against the
/// general path on candle's CPU.
#[test]
fn the_direct_path_for_a_few_queries_matches_the_general_one() {
    // keys and values as a cache's view: the first 7 of a buffer of 12 positions, not contiguous
    let k_buf = random(&[2, 2, 12, 16], 1);
    let v_buf = random(&[2, 2, 12, 8], 2);
    let k = k_buf.narrow(2, 0, 7).unwrap();
    let v = v_buf.narrow(2, 0, 7).unwrap();
    // a left-padded row: the second batch row's first three keys are padding
    let mask = Tensor::new(&[[1u32, 1, 1, 1, 1, 1, 1], [0, 0, 0, 1, 1, 1, 1]], &Device::Cpu)
        .unwrap()
        .reshape((2, 1, 1, 7))
        .unwrap();
    let float_mask = random(&[2, 1, 1, 7], 3);
    let (mask_d, float_mask_d) = (on_test_device(&mask), on_test_device(&float_mask));
    let (k_d, v_d) = (on_test_device(&k), on_test_device(&v));
    fn cases<'a>(mask: &'a Tensor, float_mask: &'a Tensor, sq: usize) -> [(&'static str, SdpaOptions<'a>); 5] {
        [
            ("plain", SdpaOptions::default()),
            (
                "causal below the cache",
                SdpaOptions {
                    causal: Causal::BottomRight,
                    ..Default::default()
                },
            ),
            (
                "padding mask, causal",
                SdpaOptions {
                    attn_mask: Some(mask),
                    causal: Causal::Offset(7 - sq as isize),
                    ..Default::default()
                },
            ),
            (
                "float mask, scale",
                SdpaOptions {
                    attn_mask: Some(float_mask),
                    scale: Some(0.3),
                    ..Default::default()
                },
            ),
            (
                "every key masked for the first query",
                SdpaOptions {
                    causal: Causal::Offset(-1),
                    ..Default::default()
                },
            ),
        ]
    }
    for sq in 1..=FEW_QUERIES {
        let q = random(&[2, 4, sq, 16], 4 + sq as u64);
        let q_d = on_test_device(&q);
        for ((what, opts), (_, opts_d)) in
            cases(&mask, &float_mask, sq)
                .into_iter()
                .zip(cases(&mask_d, &float_mask_d, sq))
        {
            let got = scaled_dot_product_attention(&q_d, &k_d, &v_d, &opts_d).unwrap();
            let want = general_path(&q, &k, &v, &opts).unwrap();
            assert_eq!(got.dims(), &[2, 4, sq, 8]);
            assert_close(&got, &want, 1e-5, 1e-5, &format!("{what}, {sq} queries"));
        }
    }
    // without the batch dim
    let q3 = random(&[4, 1, 16], 9);
    let (k3, v3) = (k.get(0).unwrap(), v.get(0).unwrap());
    let got = scaled_dot_product_attention(
        &on_test_device(&q3),
        &on_test_device(&k3),
        &on_test_device(&v3),
        &SdpaOptions::default(),
    )
    .unwrap();
    let want = general_path(&q3, &k3, &v3, &SdpaOptions::default()).unwrap();
    assert_close(&got, &want, 1e-5, 1e-5, "(h, s, d)");
}

#[test]
fn no_queries_or_no_value_width_give_an_empty_result() {
    let d = |t: Tensor| on_test_device(&t);
    let k = d(random(&[1, 2, 3, 4], 20));
    let none = scaled_dot_product_attention(&d(random(&[1, 2, 0, 4], 21)), &k, &k, &SdpaOptions::default()).unwrap();
    assert_eq!(none.dims(), &[1, 2, 0, 4]);
    let v = Tensor::zeros((1, 2, 3, 0), DType::F32, &test_device()).unwrap();
    let narrow = scaled_dot_product_attention(&d(random(&[1, 2, 1, 4], 22)), &k, &v, &SdpaOptions::default()).unwrap();
    assert_eq!(narrow.dims(), &[1, 2, 1, 0]);
}

#[test]
fn queries_in_blocks_match_all_of_them_at_once() {
    let (b, hq, hkv, sq, skv, d) = (2, 4, 2, 23, 29, 16);
    let q = on_test_device(&random(&[b, hq, sq, d], 1));
    let k = on_test_device(&random(&[b, hkv, skv, d], 2));
    let v = on_test_device(&random(&[b, hkv, skv, d], 3));
    let per_query = on_test_device(&random(&[1, 1, sq, skv], 4));
    let per_key = on_test_device(&random(&[b, 1, 1, skv], 5));
    let cases = [
        ("plain", None, Causal::None),
        ("causal", None, Causal::TopLeft),
        ("over a cache", None, Causal::BottomRight),
        ("a mask by query", Some(&per_query), Causal::TopLeft),
        ("a mask by key", Some(&per_key), Causal::None),
    ];
    for (what, attn_mask, causal) in cases {
        let opts = SdpaOptions {
            attn_mask,
            causal,
            scale: None,
            half: false,
        };
        let whole = general_path(&q, &k, &v, &opts).unwrap();
        // room for five queries' scores, then for less than one's
        for bytes in [b * hq * skv * 4 * 5, 1] {
            let blocks = general_path_within(&q, &k, &v, &opts, bytes).unwrap();
            assert_close(&blocks, &whole, 1e-5, 1e-5, what);
        }
    }
    let three = general_path_within(
        &q.get(0).unwrap(),
        &k.get(0).unwrap(),
        &v.get(0).unwrap(),
        &SdpaOptions::default(),
        1,
    )
    .unwrap();
    assert_eq!(three.dims(), [hq, sq, d]);
}

#[test]
fn half_products_match_the_general_path() {
    let (b, hq, hkv, sq, skv, d) = (2, 4, 2, 70, 41, 64);
    let q = on_test_device(&random(&[b, hq, sq, d], 1));
    let k = on_test_device(&random(&[b, hkv, skv, d], 2));
    let v = on_test_device(&random(&[b, hkv, skv, d], 3));
    for causal in [Causal::None, Causal::TopLeft, Causal::BottomRight, Causal::Offset(3)] {
        let whole = SdpaOptions {
            causal,
            ..Default::default()
        };
        let half = SdpaOptions { half: true, ..whole };
        let want = general_path(&q, &k, &v, &whole).unwrap();
        let got = scaled_dot_product_attention(&q, &k, &v, &half).unwrap();
        assert_close(&got, &want, 5e-3, 5e-3, &format!("{causal:?}"));
    }
}
