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

//! What a model's files repack to, against candle's own figure for each matrix (its test holds that to the tiles it
//! builds). On a CPU without repack kernels every figure is 0.

use std::path::PathBuf;

use candle_core::quantized::gguf_file;
use candle_core::quantized::QTensor;
use candle_core::{DType, Device, Tensor};

use super::*;

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("moqui-ml-repack-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }

    fn gguf(&self, name: &str, tensors: &[(&str, &[usize], GgmlDType)]) -> PathBuf {
        let path = self.0.join(name);
        let made: Vec<(&str, QTensor)> = tensors
            .iter()
            .map(|(name, shape, dtype)| {
                let zeros = Tensor::zeros(*shape, DType::F32, &Device::Cpu).unwrap();
                (*name, QTensor::quantize(&zeros, *dtype).unwrap())
            })
            .collect();
        let tensors: Vec<(&str, &QTensor)> = made.iter().map(|(name, t)| (*name, t)).collect();
        gguf_file::write(&mut File::create(&path).unwrap(), &[], &tensors).unwrap();
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn sum(matrices: &[(GgmlDType, usize, usize)]) -> Repacked {
    let mut all = Repacked::default();
    for &(dtype, n, k) in matrices {
        let blocks = n * k / dtype.block_size() * dtype.type_size();
        all.add(dtype, n as u64, k as u64, blocks as u64);
    }
    all
}

#[test]
fn a_ggufs_matrices_are_repacked_and_its_tables_and_experts_are_not() {
    use GgmlDType::{Q3K, Q4K, Q6K, Q8_0};
    let dir = Scratch::new("gguf");
    let body = dir.gguf(
        "body.gguf",
        &[
            ("token_embd.weight", &[32, 256], Q4K),
            ("blk.0.attn_q.weight", &[16, 512], Q4K),
            ("blk.0.attn_v.weight", &[16, 256], Q6K),
            ("blk.0.ffn_up.weight", &[32, 256], Q8_0),
            ("blk.0.ffn_gate.weight", &[32, 256], Q3K),
            ("blk.0.ffn_up_exps.weight", &[4, 16, 256], Q4K),
            ("per_layer_token_embd.weight", &[64, 256], Q8_0),
            ("blk.0.attn_norm.weight", &[256], GgmlDType::F32),
        ],
    );
    let head = dir.gguf("head.gguf", &[("output.weight", &[32, 256], Q4K)]);
    let rows = dir.gguf("rows.gguf", &[("output.weight", &[32, 256], Q6K)]);
    let own = [(Q4K, 16, 512), (Q6K, 16, 256), (Q8_0, 32, 256)];
    let with_head = [&own[..], &[(Q4K, 32, 256)]].concat();
    let absent = dir.0.join("absent.gguf");
    let of = |files: &[&PathBuf], tied| of_ggufs(files.iter().map(|f| f.as_path()), tied);
    assert_eq!(of(&[&body], false), sum(&own));
    // the token table is the head where there is no other, in whichever file that is
    assert_eq!(of(&[&body], true), sum(&with_head));
    assert_eq!(of(&[&body, &absent, &head], true), sum(&with_head));
    // x86 multiplies single rows by Q6_K from its blocks, and a head sees no more
    let of_rows = if cfg!(target_arch = "x86_64") {
        Repacked::default()
    } else {
        sum(&[(Q6K, 32, 256)])
    };
    assert_eq!(of(&[&rows], true), of_rows);
}

#[test]
fn a_quantized_checkpoints_matrices_are_repacked_at_q8_0() {
    let dir = Scratch::new("safetensors");
    let path = dir.0.join("model.safetensors");
    let zeros = |shape: &[usize]| Tensor::zeros(shape, DType::BF16, &Device::Cpu).unwrap();
    let tensors = std::collections::HashMap::from([
        ("a.q_proj.weight", zeros(&[32, 256])),
        ("b.q_proj.weight", zeros(&[16, 512])),
        ("a.embed_tokens.weight", zeros(&[64, 256])),
        ("a.conv.weight", zeros(&[16, 4, 256])),
        ("a.narrow.weight", zeros(&[16, 250])),
    ]);
    candle_core::safetensors::save(&tensors, &path).unwrap();
    let tiles = |matrices: &[(GgmlDType, usize, usize)]| sum(matrices).tiles;
    let (a, b) = ((GgmlDType::Q8_0, 32, 256), (GgmlDType::Q8_0, 16, 512));
    assert_eq!(of_quantized(&path, None), tiles(&[a, b]));
    assert_eq!(of_quantized(&path, Some("a.")), tiles(&[a]));
}
