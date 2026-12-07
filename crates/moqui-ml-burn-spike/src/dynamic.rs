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

//! Whether `ec.ml` could sit on Burn with no per-rank code: a tensor whose rank is known only at run time, as a
//! script's is, held as Burn's dispatch primitive (`DispatchTensor`, under the typed `Tensor<D>`) and worked by the
//! dispatch backend's ops, which take run-time shapes. One chain of ops at ranks 2 to 5, against candle's.

use burn_backend::ops::{ActivationOps, FloatTensorOps};
use burn_backend::{Shape, Slice, TensorData, TensorMetadata};
use burn_dispatch::{Dispatch, DispatchDevice, DispatchTensor};
use moqui_ml::candle_core::{Device as CDevice, Tensor as CTensor, D};

/// A float tensor of any rank on any Burn device, as an `ec.ml` tensor object would hold it.
#[derive(Clone)]
struct Dyn(DispatchTensor);

impl Dyn {
    fn new(values: Vec<f32>, dims: &[usize], device: &DispatchDevice) -> Self {
        Dyn(Dispatch::float_from_data(
            TensorData::new(values, dims.to_vec()),
            device,
        ))
    }
    fn dims(&self) -> Vec<usize> {
        self.0.shape().to_vec()
    }
    fn rank(&self) -> usize {
        self.dims().len()
    }
    fn matmul(&self, other: &Dyn) -> Dyn {
        Dyn(Dispatch::float_matmul(self.0.clone(), other.0.clone()))
    }
    fn add(&self, other: &Dyn) -> Dyn {
        Dyn(Dispatch::float_add(self.0.clone(), other.0.clone()))
    }
    fn exp(&self) -> Dyn {
        Dyn(Dispatch::float_exp(self.0.clone()))
    }
    fn softmax(&self, dim: usize) -> Dyn {
        Dyn(<Dispatch as ActivationOps<Dispatch>>::softmax(self.0.clone(), dim))
    }
    fn swap_dims(&self, a: usize, b: usize) -> Dyn {
        Dyn(Dispatch::float_swap_dims(self.0.clone(), a, b))
    }
    fn reshape(&self, dims: &[usize]) -> Dyn {
        Dyn(Dispatch::float_reshape(self.0.clone(), Shape::from(dims.to_vec())))
    }
    /// `narrow(dim, start, len)`: a slice of one dim, the others whole.
    fn narrow(&self, dim: usize, start: usize, len: usize) -> Dyn {
        let slices: Vec<Slice> = (0..self.rank())
            .map(|d| {
                if d == dim {
                    Slice::new(start as isize, Some((start + len) as isize), 1)
                } else {
                    Slice::full()
                }
            })
            .collect();
        Dyn(Dispatch::float_slice(self.0.clone(), &slices))
    }
    fn cat(parts: &[Dyn], dim: usize) -> Dyn {
        Dyn(Dispatch::float_cat(parts.iter().map(|p| p.0.clone()).collect(), dim))
    }
    /// The sum over `dim`, kept as a dim of 1 (Burn's sum_dim always keeps it).
    fn sum_keepdim(&self, dim: usize) -> Dyn {
        Dyn(Dispatch::float_sum_dim(self.0.clone(), dim))
    }
    fn to_vec(&self) -> Vec<f32> {
        let data = burn_std::future::block_on(Dispatch::float_into_data(self.0.clone())).expect("read");
        data.convert::<f32>().try_into_vec::<f32>().expect("f32")
    }
}

fn values(count: usize, salt: u64) -> Vec<f32> {
    (0..count as u64)
        .map(|i| ((((i + salt) * 2_654_435_761) & 0xffff) as f32 / 65_536.0 - 0.5) * 0.8)
        .collect()
}

/// The chain on Burn: matmul, softmax over the last dim, exp, add, swap the last two dims, flatten to 2-D, rows 1..5,
/// cat them twice, sum each row.
fn chain_burn(a: &Dyn, b: &Dyn) -> (Vec<usize>, Vec<f32>) {
    let r = a.rank();
    let c = a.matmul(b);
    let s = c.softmax(r - 1);
    let f = s.exp().add(&s);
    let g = f.swap_dims(r - 1, r - 2);
    let dims = g.dims();
    let last = dims[r - 1];
    let rows: usize = dims.iter().product::<usize>() / last;
    let h = g.reshape(&[rows, last]);
    let i = h.narrow(0, 1, 4);
    let j = Dyn::cat(&[i.clone(), i], 0);
    let k = j.sum_keepdim(1);
    (k.dims(), k.to_vec())
}

fn chain_candle(a: &CTensor, b: &CTensor) -> (Vec<usize>, Vec<f32>) {
    let r = a.rank();
    // candle's matmul takes at most one batch dim's worth of strides: the batch dims flattened, as moqui-ml's does
    let (ad, bd) = (a.dims().to_vec(), b.dims().to_vec());
    let batch: usize = ad[..r - 2].iter().product();
    let a3 = a.reshape((batch, ad[r - 2], ad[r - 1])).expect("a3");
    let b3 = b.reshape((batch, bd[r - 2], bd[r - 1])).expect("b3");
    let mut out_dims = ad[..r - 2].to_vec();
    out_dims.extend([ad[r - 2], bd[r - 1]]);
    let c = a3
        .matmul(&b3)
        .and_then(|t| t.reshape(out_dims.as_slice()))
        .expect("matmul");
    let s = moqui_ml::candle_core::Tensor::exp(&c.broadcast_sub(&c.max_keepdim(D::Minus1).expect("max")).expect("sub"))
        .expect("exp");
    let s = s.broadcast_div(&s.sum_keepdim(D::Minus1).expect("sum")).expect("div");
    let f = (s.exp().expect("exp") + &s).expect("add");
    let g = f.transpose(r - 1, r - 2).expect("t").contiguous().expect("c");
    let dims = g.dims().to_vec();
    let last = dims[r - 1];
    let rows: usize = dims.iter().product::<usize>() / last;
    let h = g.reshape((rows, last)).expect("reshape");
    let i = h.narrow(0, 1, 4).expect("narrow");
    let j = CTensor::cat(&[&i, &i], 0).expect("cat");
    let k = j.sum_keepdim(1).expect("sum");
    (
        k.dims().to_vec(),
        k.flatten_all().and_then(|t| t.to_vec1()).expect("vec"),
    )
}

pub fn run(device: &burn::tensor::Device) {
    let dispatch = device.as_dispatch();
    // the ranks come from a run-time list, as a script's shapes do
    let ranks: Vec<usize> = std::env::var("MOQUI_SPIKE_RANKS")
        .unwrap_or_else(|_| "2,3,4,5".into())
        .split(',')
        .map(|r| r.trim().parse().expect("rank"))
        .collect();
    for r in ranks {
        let batch = vec![2usize; r - 2];
        let a_dims: Vec<usize> = batch.iter().copied().chain([4, 8]).collect();
        let b_dims: Vec<usize> = batch.iter().copied().chain([8, 6]).collect();
        let n = |d: &[usize]| d.iter().product::<usize>();
        let (av, bv) = (values(n(&a_dims), 1), values(n(&b_dims), 7));
        let (bd, bvals) = chain_burn(
            &Dyn::new(av.clone(), &a_dims, dispatch),
            &Dyn::new(bv.clone(), &b_dims, dispatch),
        );
        let ca = CTensor::from_vec(av, a_dims.as_slice(), &CDevice::Cpu).expect("a");
        let cb = CTensor::from_vec(bv, b_dims.as_slice(), &CDevice::Cpu).expect("b");
        let (cd, cvals) = chain_candle(&ca, &cb);
        let max_diff = bvals
            .iter()
            .zip(&cvals)
            .map(|(x, y)| (x - y).abs())
            .fold(0.0f32, f32::max);
        println!(
            "DYN rank {r}: burn {:?} candle {:?}, max diff {max_diff:.2e}{}",
            bd,
            cd,
            if bd == cd && max_diff < 1e-4 {
                " ok"
            } else {
                " MISMATCH"
            }
        );
    }
}
