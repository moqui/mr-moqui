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

//! The Burn arm against candle's CPU, on Flex or on the test device when it is Burn's (`MOQUI_ML_TEST_ENGINE=burn`,
//! `MOQUI_ML_TEST_DEVICE=vulkan`): the same answers, dtypes and errors, the explicit `broadcast_*` broadcasting where the
//! plain operations refuse two shapes, rank 0, views sharing their storage, and two engines refused in one operation.

use super::BurnDevice;
use crate::tensor::{DType, Device, Engine, Tensor, D};

fn flex() -> Device {
    Device::Burn(BurnDevice::flex())
}

/// The test device when it is Burn's, else Flex.
fn burn() -> Device {
    if crate::testdata::test_engine() == Engine::Burn {
        crate::testdata::test_device()
    } else {
        flex()
    }
}

/// The same values on candle's CPU and on [`burn`].
fn both(values: &[f32], dims: &[usize]) -> (Tensor, Tensor) {
    (
        Tensor::from_slice(values, dims, &Device::Cpu).unwrap(),
        Tensor::from_slice(values, dims, &burn()).unwrap(),
    )
}

fn flat(t: &Tensor) -> Vec<f32> {
    t.to_dtype(DType::F32)
        .unwrap()
        .flatten_all()
        .unwrap()
        .to_vec1()
        .unwrap()
}

/// `f` on both engines: the same dims, dtype and values.
fn same(what: &str, c: &Tensor, b: &Tensor, f: impl Fn(&Tensor) -> crate::tensor::Result<Tensor>) {
    let (rc, rb) = (f(c).unwrap(), f(b).unwrap());
    assert_eq!(rb.engine(), Engine::Burn, "{what}");
    assert_eq!(rc.dims(), rb.dims(), "{what}: dims");
    assert_eq!(rc.dtype(), rb.dtype(), "{what}: dtype");
    let (vc, vb) = (flat(&rc), flat(&rb));
    for (i, (x, y)) in vc.iter().zip(&vb).enumerate() {
        assert!(
            (x - y).abs() <= 1e-5 + 1e-5 * x.abs(),
            "{what}: element {i} is {y}, candle's {x}"
        );
    }
}

#[test]
fn operations_give_candles_answers() {
    let values = [1.0, -2.0, 3.5, -4.0, 0.5, 2.5];
    let (c, b) = both(&values, &[2, 3]);
    same("exp", &c, &b, Tensor::exp);
    same("gelu", &c, &b, Tensor::gelu);
    same("gelu_erf", &c, &b, Tensor::gelu_erf);
    same("silu", &c, &b, Tensor::silu);
    same("round", &c, &b, Tensor::round);
    same("affine", &c, &b, |t| t.affine(2.0, -1.0));
    same("elu", &c, &b, |t| t.elu(0.5));
    same("powf", &c, &b, |t| t.abs()?.powf(1.5));
    same("scalar ops", &c, &b, |t| ((t + 1.0)? * 3.0)? / 2.0);
    same("gt", &c, &b, |t| t.gt(0.0));
    same("maximum", &c, &b, |t| t.maximum(0.25));
    same("clamp", &c, &b, |t| t.clamp(-1.0, 1.0));
    same("sum_keepdim", &c, &b, |t| t.sum_keepdim(1));
    same("mean", &c, &b, |t| t.mean(0));
    same("max", &c, &b, |t| t.max(D::Minus1));
    same("argmax", &c, &b, |t| t.argmax_keepdim(1));
    same("cumsum", &c, &b, |t| t.cumsum(1));
    same("sum_all", &c, &b, Tensor::sum_all);
    same("transpose", &c, &b, |t| t.t()?.contiguous());
    same("narrow", &c, &b, |t| t.narrow(1, 1, 2));
    same("roll", &c, &b, |t| t.roll(-1, 1));
    same("pad", &c, &b, |t| t.pad_with_zeros(1, 1, 2));
    same("repeat", &c, &b, |t| t.repeat((2, 1)));
    same("flip", &c, &b, |t| t.flip(&[0, 1]));
    same("softmax", &c, &b, |t| crate::tensor::nn::softmax(t, 1));
    same("log_softmax", &c, &b, |t| crate::tensor::nn::log_softmax(t, 0));
    same("sigmoid", &c, &b, crate::tensor::nn::sigmoid);
    same("matmul", &c, &b, |t| t.matmul(&t.t()?));
    same("to_dtype", &c, &b, |t| t.to_dtype(DType::I64));
    same("where_cond", &c, &b, |t| t.gt(0.0)?.where_cond(t, &t.neg()?));
    let (ids_c, ids_b) = (
        Tensor::new(&[2u32, 0], &Device::Cpu).unwrap(),
        Tensor::new(&[2u32, 0], &burn()).unwrap(),
    );
    let (rc, rb) = (c.index_select(&ids_c, 1).unwrap(), b.index_select(&ids_b, 1).unwrap());
    assert_eq!(flat(&rc), flat(&rb));
    let w = [0.5f32, 1.0, 2.0];
    let (wc, wb) = (
        Tensor::from_slice(&w, 3, &Device::Cpu).unwrap(),
        Tensor::from_slice(&w, 3, &burn()).unwrap(),
    );
    let (rc, rb) = (
        crate::tensor::nn::rms_norm(&c, &wc, 1e-6).unwrap(),
        crate::tensor::nn::rms_norm(&b, &wb, 1e-6).unwrap(),
    );
    assert!(flat(&rc).iter().zip(flat(&rb)).all(|(x, y)| (x - y).abs() < 1e-5));
}

#[test]
fn comparisons_are_u8_and_indexes_u32_as_candles() {
    let (_, b) = both(&[1.0, -2.0, 3.0, 0.0], &[2, 2]);
    assert_eq!(b.ge(0.0).unwrap().dtype(), DType::U8);
    assert_eq!(b.ge(0.0).unwrap().to_vec2::<u8>().unwrap(), [[1, 0], [1, 1]]);
    assert_eq!(b.argmax(1).unwrap().dtype(), DType::U32);
    let rank0 = b.sum_all().unwrap();
    assert_eq!(rank0.dims(), [] as [usize; 0]);
    assert_eq!(rank0.to_scalar::<f32>().unwrap(), 2.0);
    assert_eq!(rank0.unsqueeze(0).unwrap().dims(), [1]);
    for dtype in [
        DType::U8,
        DType::U32,
        DType::I16,
        DType::I32,
        DType::I64,
        DType::F16,
        DType::BF16,
        DType::F64,
    ] {
        // a dtype the device lacks (bf16 on NVIDIA's Vulkan) is refused, never made of misread bytes
        if b.device().supports_dtype(dtype) {
            let there = b.to_dtype(dtype).unwrap();
            assert_eq!(there.dtype(), dtype, "{dtype}");
            let unsigned = matches!(dtype, DType::U8 | DType::U32);
            let expected = [1.0f32, -2.0, 3.0, 0.0].map(|v| if unsigned { v.max(0.0) } else { v });
            assert_eq!(flat(&there), expected, "{dtype}");
        } else {
            let refused = b.to_dtype(dtype).unwrap_err().to_string();
            assert!(refused.contains("does not compute in"), "{dtype}: {refused}");
        }
    }
    assert!(b
        .to_dtype(DType::F8E4M3)
        .unwrap_err()
        .to_string()
        .contains("not on burn yet"));
}

#[test]
fn broadcast_broadcasts_and_plain_operations_keep_candles_check() {
    let (c3, b3) = both(&[1.0, 2.0, 3.0], &[3]);
    let (c2, b2) = both(&[10.0, 20.0], &[2, 1]);
    let sum = b2.broadcast_add(&b3).unwrap();
    assert_eq!(sum.dims(), [2, 3]);
    assert_eq!(sum.to_vec2::<f32>().unwrap(), [[11.0, 12.0, 13.0], [21.0, 22.0, 23.0]]);
    assert_eq!(
        b3.add(&b2).unwrap_err().to_string(),
        c3.add(&c2).unwrap_err().to_string(),
        "a plain add of two shapes is refused with candle's text"
    );
    assert_eq!(
        b3.narrow(0, 2, 5).unwrap_err().to_string(),
        c3.narrow(0, 2, 5).unwrap_err().to_string()
    );
    assert_eq!(
        b2.matmul(&b2).unwrap_err().to_string(),
        c2.matmul(&c2).unwrap_err().to_string()
    );
    let ids = Tensor::new(&[0u32, 7], &burn()).unwrap();
    let wrong = b3.index_select(&ids, 0).unwrap_err().to_string();
    assert!(wrong.contains("invalid index 7"), "{wrong}");
}

/// The index checks that read back so far on this thread.
fn reads() -> usize {
    super::ops::INDEX_READS.with(|n| n.get())
}

/// An index tensor's known range spares the read back (BE8) and never changes the answer: made from host data or by
/// an `argmax` (made i64 as scripts do) it is taken without a read; out of range, made by an operation, or a narrowed
/// view whose range is wider than its values, the read decides as candle would.
#[test]
fn indexes_are_checked_by_their_known_range_or_read() {
    let (_, b3) = both(&[1.0, 2.0, 3.0], &[3]);
    let Tensor::Burn(host) = Tensor::new(&[0u32, 2], &burn()).unwrap() else {
        panic!("burn")
    };
    assert_eq!(host.range(), Some((0, 2)));
    let before = reads();
    assert_eq!(
        b3.index_select(&Tensor::Burn(host.clone()), 0)
            .unwrap()
            .to_vec1::<f32>()
            .unwrap(),
        [1.0, 3.0]
    );
    assert_eq!(reads(), before, "host data: no read");
    // a negative index: refused (as index 0; candle's message names it as a usize)
    let negative = Tensor::new(&[-1i64], &burn()).unwrap();
    assert!(b3
        .index_select(&negative, 0)
        .unwrap_err()
        .to_string()
        .contains("invalid index 0"));
    // made by an operation: no range, so read
    let shifted = Tensor::new(&[0u32, 1], &burn()).unwrap().affine(1.0, 2.0).unwrap();
    let Tensor::Burn(s) = &shifted else { panic!("burn") };
    assert_eq!(s.range(), None);
    assert!(b3
        .index_select(&shifted, 0)
        .unwrap_err()
        .to_string()
        .contains("invalid index 3"));
    // an argmax's range is its dim, kept through a cast to i64 and a move, dropped by a cast that cannot hold it
    let (_, m) = both(&[0.0, 9.0, 1.0, 7.0, 2.0, 3.0], &[2, 3]);
    let arg = m.argmax(1).unwrap().to_dtype(DType::I64).unwrap();
    let Tensor::Burn(a) = &arg else { panic!("burn") };
    assert_eq!(a.range(), Some((0, 2)));
    let Tensor::Burn(moved) = arg.to_device(&flex()).unwrap() else {
        panic!("burn")
    };
    assert_eq!(moved.range(), Some((0, 2)));
    let before = reads();
    assert_eq!(b3.index_select(&arg, 0).unwrap().to_vec1::<f32>().unwrap(), [2.0, 1.0]);
    assert_eq!(reads(), before, "an argmax: no read");
    let Tensor::Burn(big) = Tensor::new(&[0i64, 300], &burn()).unwrap() else {
        panic!("burn")
    };
    let Tensor::Burn(narrowed) = Tensor::Burn(big).to_dtype(DType::U8).unwrap() else {
        panic!("burn")
    };
    assert_eq!(narrowed.range(), None, "300 is not a u8");
    // an all-NaN row's argmax is still inside its dim on this device
    let (_, nan) = both(&[f32::NAN, f32::NAN, f32::NAN], &[1, 3]);
    let i = nan.argmax(1).unwrap();
    assert!(i.to_vec1::<u32>().unwrap()[0] < 3);
    assert!(b3.index_select(&i, 0).is_ok());
    // a narrowed view keeps its base's range, wider than its own values: the read takes the index in range
    let wide = Tensor::new(&[0u32, 7], &burn()).unwrap();
    let first = wide.narrow(0, 0, 1).unwrap();
    let before = reads();
    assert_eq!(b3.index_select(&first, 0).unwrap().to_vec1::<f32>().unwrap(), [1.0]);
    assert_eq!(reads(), before + 1, "a range out of bounds: the read decides");
    assert!(b3
        .index_select(&wide, 0)
        .unwrap_err()
        .to_string()
        .contains("invalid index 7"));
}

#[test]
fn two_engines_in_one_operation_are_refused_naming_both() {
    let c = Tensor::from_slice(&[1f32, 2.0], 2, &Device::Cpu).unwrap();
    let b = Tensor::from_slice(&[1f32, 2.0], 2, &flex()).unwrap();
    let e = c.add(&b).unwrap_err().to_string();
    assert!(e.contains("candle") && e.contains("burn"), "{e}");
    let e = Tensor::cat(&[&c, &b], 0).unwrap_err().to_string();
    assert!(e.contains("cat") && e.contains("candle") && e.contains("burn"), "{e}");
    assert!(b.to_device(&Device::Cpu).is_err());
    assert!(b.on_device(&flex()) && !b.on_device(&Device::Cpu));
    assert!(b.is_cpu() && b.device().is_cpu() && b.device().host().same_device(&flex()));
    assert!(b.as_candle().is_none() && flex().as_candle().is_none());
}

#[test]
fn views_share_their_storage_and_new_tensors_have_their_own() {
    let (_, b) = both(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0], &[2, 3]);
    let Tensor::Burn(base) = &b else {
        unreachable!("a flex tensor")
    };
    for view in [
        b.t().unwrap(),
        b.narrow(1, 0, 2).unwrap(),
        b.reshape(6).unwrap(),
        b.broadcast_left(4).unwrap(),
    ] {
        let Tensor::Burn(v) = &view else {
            unreachable!("a flex tensor")
        };
        assert_eq!(v.storage(), base.storage());
    }
    let Tensor::Burn(made) = (&b + 1.0).unwrap() else {
        unreachable!("a flex tensor")
    };
    assert_ne!(made.storage().0, base.storage().0);
    assert_eq!(made.storage().1, 6 * 4);
}

/// An operation of one tensor, for a table of them.
type Op = fn(&Tensor) -> crate::tensor::Result<Tensor>;

/// A scalar an integer dtype cannot hold is cast as candle casts it (saturating), not a panic of Burn's.
#[test]
fn scalars_cast_to_integer_dtypes_as_candles() {
    let values = [1u32, 2, 3];
    let c = Tensor::from_slice(&values, 3, &Device::Cpu).unwrap();
    let b = Tensor::from_slice(&values, 3, &burn()).unwrap();
    let pairs: [(&str, Op); 4] = [
        ("affine", |t| t.affine(1.0, -1.0)),
        ("sub", |t| t - 5.0),
        ("eq", |t| t.eq(-1.0)),
        ("maximum", |t| t.maximum(-1.0)),
    ];
    for (what, f) in pairs {
        let (rc, rb) = (f(&c).unwrap(), f(&b).unwrap());
        assert_eq!(rc.dtype(), rb.dtype(), "{what}");
        assert_eq!(flat(&rc), flat(&rb), "{what}");
    }
    assert_eq!(
        Tensor::full(-1i64, 2, &burn()).unwrap().to_vec1::<i64>().unwrap(),
        [-1, -1]
    );
}

/// Where Burn's own would differ, candle's answer: round's ties and near-ties, pow of a negative base (NaN), an
/// integer mean_all, an empty mean_all (NaN), and a float condition refused.
#[test]
fn edge_cases_give_candles_answers() {
    let (c, b) = both(&[0.49999997, -0.5, 2.5, -1.5, 0.5], &[5]);
    assert_eq!(flat(&b.round().unwrap()), flat(&c.round().unwrap()));
    let (cb, bb) = both(&[-2.0, 2.0], &[2]);
    let (ce, be) = both(&[2.0, 2.0], &[2]);
    let (pc, pb) = (flat(&cb.pow(&ce).unwrap()), flat(&bb.pow(&be).unwrap()));
    assert!(
        pc[0].is_nan() && pb[0].is_nan() && (pb[1] - pc[1]).abs() < 1e-5,
        "{pc:?} {pb:?}"
    );
    let ints = [1u32, 2, 3];
    let mean = |d: &Device| {
        Tensor::from_slice(&ints, 3, d)
            .unwrap()
            .mean_all()
            .unwrap()
            .to_scalar::<u32>()
            .unwrap()
    };
    assert_eq!(mean(&burn()), mean(&Device::Cpu));
    let empty = |d: &Device| {
        Tensor::zeros(0, DType::F32, d)
            .unwrap()
            .mean_all()
            .unwrap()
            .to_scalar::<f32>()
            .unwrap()
    };
    assert!(empty(&burn()).is_nan() && empty(&Device::Cpu).is_nan());
    // an empty sum is 0 (Burn's fusion would leave a full after a [0]-shaped op unset on Vulkan)
    assert_eq!(
        Tensor::zeros(0, DType::F32, &burn())
            .unwrap()
            .sum_all()
            .unwrap()
            .to_scalar::<f32>()
            .unwrap(),
        0.0
    );
    assert_eq!(
        Tensor::zeros(0, DType::U32, &burn())
            .unwrap()
            .sum_all()
            .unwrap()
            .to_scalar::<u32>()
            .unwrap(),
        0
    );
    // powf of an exponent Burn's scalar power cannot take as an i64
    let (cp, bp) = both(&[1.0, 2.0, 3.5, 0.5, -1.0, -2.0, 0.0], &[7]);
    for e in [f64::INFINITY, f64::NEG_INFINITY, 1e19, -1e19, f64::NAN] {
        let (rc, rb) = (flat(&cp.powf(e).unwrap()), flat(&bp.powf(e).unwrap()));
        let same = rc.iter().zip(&rb).all(|(x, y)| x == y || (x.is_nan() && y.is_nan()));
        assert!(same, "powf({e}): candle {rc:?}, burn {rb:?}");
    }
    // an exponent past the dtype's largest is its infinity, as candle takes it (f16's 1e5)
    if burn().supports_dtype(DType::F16) {
        let (ch, bh) = both(&[1.0, -1.0, -2.0, -0.5, f32::NEG_INFINITY], &[5]);
        let (ch, bh) = (ch.to_dtype(DType::F16).unwrap(), bh.to_dtype(DType::F16).unwrap());
        for e in [1e5, 100001.0, -100001.0] {
            let (rc, rb) = (flat(&ch.powf(e).unwrap()), flat(&bh.powf(e).unwrap()));
            let same = rc.iter().zip(&rb).all(|(x, y)| x == y || (x.is_nan() && y.is_nan()));
            assert!(same, "f16 powf({e}): candle {rc:?}, burn {rb:?}");
        }
    }
    let odd = Tensor::full(f32::NAN, 2, &burn()).unwrap().to_vec1::<f32>().unwrap();
    assert!(odd.iter().all(|v| v.is_nan()), "{odd:?}");
    let inf = Tensor::full(f32::NEG_INFINITY, 2, &burn())
        .unwrap()
        .to_vec1::<f32>()
        .unwrap();
    assert_eq!(inf, [f32::NEG_INFINITY; 2]);
    let refused = |t: &Tensor| t.where_cond(t, t).unwrap_err().to_string();
    assert_eq!(refused(&b), refused(&c));
    // the values' dtypes before the condition's, with candle's text
    let (cm, bm) = (c.gt(0.0).unwrap(), b.gt(0.0).unwrap());
    let (ch, bh) = (c.to_dtype(DType::F16).unwrap(), b.to_dtype(DType::F16).unwrap());
    let (ce, be) = (
        cm.where_cond(&c, &ch).unwrap_err().to_string(),
        bm.where_cond(&b, &bh).unwrap_err().to_string(),
    );
    assert_eq!(be, ce);
    assert!(be.contains("dtype mismatch in where"), "{be}");
    // the shapes are checked before the condition's dtype, as candle's
    let (c2, b2) = both(&[1.0, 2.0], &[2]);
    let mismatch = |x: &Tensor, y: &Tensor| x.where_cond(y, y).unwrap_err().to_string();
    assert_eq!(mismatch(&b, &b2), mismatch(&c, &c2));
}

/// A dtype the test device does not compute in (bf16 on NVIDIA's Vulkan), made on the host, is refused on its way
/// there rather than misread; a device that has them all (Flex) has nothing to check.
#[test]
fn a_dtype_the_device_lacks_is_refused_on_the_way_to_it() {
    let device = burn();
    for dtype in [DType::BF16, DType::F16, DType::F64] {
        let host = Tensor::from_slice(&[1.5f32, -2.25, 3.0], 3, &flex())
            .unwrap()
            .to_dtype(dtype)
            .unwrap();
        if device.supports_dtype(dtype) {
            assert_eq!(flat(&host.to_device(&device).unwrap()), [1.5, -2.25, 3.0], "{dtype}");
        } else {
            let refused = host.to_device(&device).unwrap_err().to_string();
            assert!(refused.contains("does not compute in"), "{dtype}: {refused}");
        }
    }
}

/// A one-element fill after an operation over no elements reads what it was filled with: Burn's fusion (on Vulkan)
/// would run the pair on no threads and leave it unset or stale.
#[test]
fn one_element_fills_after_an_empty_operation_read_back() {
    let device = burn();
    let check = |before: &dyn Fn()| {
        before();
        assert_eq!(
            Tensor::zeros(1, DType::F32, &device).unwrap().to_vec1::<f32>().unwrap(),
            [0.0]
        );
        before();
        assert_eq!(Tensor::full(5f32, 1, &device).unwrap().to_vec1::<f32>().unwrap(), [5.0]);
        before();
        assert_eq!(Tensor::full(7u32, 1, &device).unwrap().to_vec1::<u32>().unwrap(), [7]);
        before();
        assert_eq!(
            Tensor::zeros((), DType::F32, &device)
                .unwrap()
                .to_scalar::<f32>()
                .unwrap(),
            0.0
        );
        before();
        let f = Tensor::full(5f64, 1, &device).and_then(|t| t.to_dtype(DType::F32));
        if device.supports_dtype(DType::F64) {
            assert_eq!(f.unwrap().to_vec1::<f32>().unwrap(), [5.0]);
        }
    };
    let empty = || {
        let _ = Tensor::zeros(0, DType::F32, &device).unwrap();
    };
    let x = Tensor::from_slice(&[5f32, 6.0], 2, &device).unwrap();
    let narrowed = || {
        let _ = (x.narrow(0, 0, 0).unwrap() * 3.0).unwrap();
    };
    check(&empty);
    check(&narrowed);
}

/// A fill with a dim of 1 after an operation of its rank over no elements reads what it was filled with (Burn's
/// fusion, on Vulkan, would leave it stale): read with to_vec2/to_vec3, as a flatten first would hide it.
#[test]
fn fills_with_a_dim_of_one_after_an_empty_operation_read_back() {
    let device = burn();
    let m = Tensor::from_slice(&[1f32, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0], (2, 4), &device).unwrap();
    let rows = || {
        let _ = (m.narrow(0, 0, 0).unwrap() * 3.0).unwrap();
    };
    let cols = || {
        let _ = (m.narrow(1, 0, 0).unwrap() * 3.0).unwrap();
    };
    rows();
    assert_eq!(
        Tensor::full(5f32, (1, 4), &device).unwrap().to_vec2::<f32>().unwrap(),
        [[5.0; 4]]
    );
    rows();
    assert_eq!(
        Tensor::zeros((1, 4), DType::F32, &device)
            .unwrap()
            .to_vec2::<f32>()
            .unwrap(),
        [[0.0; 4]]
    );
    rows();
    assert_eq!(
        Tensor::ones((1, 4), DType::F32, &device)
            .unwrap()
            .to_vec2::<f32>()
            .unwrap(),
        [[1.0; 4]]
    );
    rows();
    assert_eq!(
        Tensor::ones((1, 4), DType::U32, &device)
            .unwrap()
            .to_vec2::<u32>()
            .unwrap(),
        [[1; 4]]
    );
    cols();
    assert_eq!(
        Tensor::full(5f32, (2, 1), &device).unwrap().to_vec2::<f32>().unwrap(),
        [[5.0], [5.0]]
    );
    let cube = Tensor::from_slice(&[1f32; 24], (3, 2, 4), &device).unwrap();
    let _ = (cube.narrow(1, 0, 0).unwrap() * 3.0).unwrap();
    assert_eq!(
        Tensor::full(5f32, (3, 1, 4), &device)
            .unwrap()
            .to_vec3::<f32>()
            .unwrap(),
        [[[5.0; 4]]; 3]
    );
    rows();
    let like = m.narrow(0, 0, 1).unwrap().zeros_like().unwrap();
    let sum = (&like + &Tensor::ones((1, 4), DType::F32, &device).unwrap()).unwrap();
    assert_eq!(sum.to_vec2::<f32>().unwrap(), [[1.0; 4]]);
}

/// Any operation with a dim of 1 after an operation of its rank over no elements reads right (Burn's fusion, on
/// Vulkan, would join it to the empty block and never write it): read with to_vec2, as a flatten first would hide it.
#[test]
fn element_wise_operations_after_an_empty_operation_read_back() {
    let device = burn();
    let m = Tensor::from_slice(&[1f32, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0], (2, 4), &device).unwrap();
    let a = Tensor::from_slice(&[1f32, 2.0, 3.0, 4.0], (1, 4), &device).unwrap();
    let trigger = || {
        let _ = (m.narrow(0, 0, 0).unwrap() * 3.0).unwrap();
    };
    trigger();
    assert_eq!((&a * 2.0).unwrap().to_vec2::<f32>().unwrap(), [[2.0, 4.0, 6.0, 8.0]]);
    trigger();
    assert_eq!((&a * 2.0).unwrap().to_vec2::<f32>().unwrap(), [[2.0, 4.0, 6.0, 8.0]]);
    trigger();
    assert_eq!((&a + &a).unwrap().to_vec2::<f32>().unwrap(), [[2.0, 4.0, 6.0, 8.0]]);
    trigger();
    let round_trip = a.exp().unwrap().log().unwrap().to_vec2::<f32>().unwrap();
    assert!(
        round_trip[0]
            .iter()
            .zip([1.0, 2.0, 3.0, 4.0])
            .all(|(x, y)| (x - y).abs() < 1e-4),
        "{round_trip:?}"
    );
    trigger();
    let zero_row = (m.narrow(0, 0, 1).unwrap() * 0.0).unwrap();
    let sum = (&Tensor::full(5f32, (1, 4), &device).unwrap() + &zero_row).unwrap();
    assert_eq!(sum.to_vec2::<f32>().unwrap(), [[5.0; 4]]);
}

/// Operations with an operand of no elements give candle's answers, empty or not: a reduction over an empty dim, cat
/// with an empty part, a product over an inner dim of 0, an empty index, a reduction candle refuses.
#[test]
fn operations_over_no_elements_give_candles_answers() {
    let on = |d: &Device| -> Vec<Tensor> {
        let e = Tensor::zeros((3, 0), DType::F32, d).unwrap();
        let x = Tensor::from_slice(&[1f32, 2.0, 3.0], (3, 1), d).unwrap();
        let k = Tensor::zeros((0, 2), DType::F32, d).unwrap();
        let ids = Tensor::zeros(0, DType::U32, d).unwrap();
        vec![
            e.sum(1).unwrap(),
            e.sum_keepdim(1).unwrap(),
            e.mean(1).unwrap(),
            Tensor::cat(&[&e, &x], 1).unwrap(),
            e.matmul(&k).unwrap(),
            x.index_select(&ids, 0).unwrap(),
            (&e * 2.0).unwrap().exp().unwrap(),
            x.narrow(1, 0, 0).unwrap().broadcast_add(&e).unwrap(),
            e.reshape((0, 3)).unwrap().t().unwrap(),
            x.repeat((0, 2)).unwrap(),
            x.broadcast_as((3, 0)).unwrap(),
            Tensor::stack(&[&e, &e], 0).unwrap(),
        ]
    };
    let (c, b) = (on(&Device::Cpu), on(&burn()));
    for (i, (c, b)) in c.iter().zip(&b).enumerate() {
        assert_eq!(b.engine(), Engine::Burn, "{i}");
        assert_eq!((c.dims(), c.dtype()), (b.dims(), b.dtype()), "{i}");
        let (vc, vb) = (flat(c), flat(b));
        let same = vc.iter().zip(&vb).all(|(x, y)| x == y || (x.is_nan() && y.is_nan()));
        assert!(same && vc.len() == vb.len(), "{i}: candle {vc:?}, burn {vb:?}");
    }
    let refused = |d: &Device| {
        Tensor::zeros((3, 0), DType::F32, d)
            .unwrap()
            .max(1)
            .unwrap_err()
            .to_string()
    };
    assert_eq!(refused(&burn()), refused(&Device::Cpu));
}

/// A convolution whose dilated kernel is longer than its padded input, or a transposed one whose padding leaves no
/// output, is an error naming it (Burn would underflow its output size and panic).
#[test]
fn a_convolution_with_no_output_is_an_error() {
    let device = burn();
    let x = Tensor::ones((1, 2, 3), DType::F32, &device).unwrap();
    let long = Tensor::ones((2, 2, 5), DType::F32, &device).unwrap();
    let e = x.conv1d(&long, 0, 1, 1, 1).unwrap_err().to_string();
    assert!(
        e.contains("conv1d: the kernel (5, dilation 1) is longer than the input (3)"),
        "{e}"
    );
    assert!(x.conv1d(&long, 1, 1, 1, 1).is_ok());
    let image = Tensor::ones((1, 1, 2, 2), DType::F32, &device).unwrap();
    let k3 = Tensor::ones((1, 1, 3, 3), DType::F32, &device).unwrap();
    assert!(image
        .conv2d(&k3, 0, 1, 1, 1)
        .unwrap_err()
        .to_string()
        .contains("conv2d: the kernel"));
    let one = Tensor::ones((1, 2, 1), DType::F32, &device).unwrap();
    let k1 = Tensor::ones((2, 2, 1), DType::F32, &device).unwrap();
    let e = one.conv_transpose1d(&k1, 1, 0, 1, 1, 1).unwrap_err().to_string();
    assert!(e.contains("leaves no output"), "{e}");
}

/// An operation over no elements still refuses operands of two engines, as one over elements does.
#[test]
fn an_empty_operation_refuses_another_engines_operand() {
    let device = burn();
    let empty = Tensor::zeros((0, 2), DType::F32, &device).unwrap();
    let ids = Tensor::zeros((0, 2), DType::U32, &Device::Cpu).unwrap();
    let src = Tensor::zeros((0, 2), DType::F32, &device).unwrap();
    let e = empty.scatter_add(&ids, &src, 0).unwrap_err().to_string();
    assert!(e.contains("tensors of two engines do not mix"), "{e}");
    let candle = Tensor::zeros((0, 2), DType::F32, &Device::Cpu).unwrap();
    assert!((&empty + &candle).is_err());
}

/// A product of a batch of 1 with a transposed rhs (a weight), at f32 and half precision, gives candle's answer: Burn's
/// main panics on it at half precision on CUDA's TMA routines (tracel-ai/cubek#1310), where the arm multiplies it at
/// rank 2.
#[test]
fn a_product_of_one_batch_with_a_transposed_rhs_runs() {
    let device = burn();
    let (m, k, n) = (32, 32, 64);
    let a: Vec<f32> = (0..m * k).map(|i| ((i * 7 % 23) as f32 - 11.0) / 16.0).collect();
    let w: Vec<f32> = (0..n * k).map(|i| ((i * 5 % 19) as f32 - 9.0) / 16.0).collect();
    for dtype in [DType::F32, crate::testdata::half_dtype(&device)] {
        let on = |d: &Device| {
            let x = Tensor::from_slice(&a, (1, m, k), d).unwrap().to_dtype(dtype).unwrap();
            let y = Tensor::from_slice(&w, (1, n, k), d).unwrap().to_dtype(dtype).unwrap();
            x.matmul(&y.transpose(1, 2).unwrap()).unwrap()
        };
        let (want, got) = (on(&Device::Cpu), on(&device));
        assert_eq!(got.dims(), &[1, m, n]);
        let bound = if dtype == DType::F32 { 1e-2 } else { 0.25 };
        for (x, y) in flat(&want).iter().zip(&flat(&got)) {
            assert!((x - y).abs() <= bound, "{dtype:?}: {y}, candle's {x}");
        }
    }
}
