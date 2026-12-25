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

//! Qwen4's vision tower, from the `mmproj` GGUF beside the model's (`qwen3vl_merger` there): a vision transformer of 27
//! blocks over 16 pixel patches, and the merger that makes one token of the decoder's width of each 2 by 2 of them.
//!
//! As llama.cpp's `tools/mtmd/models/qwen3vl.cpp` and transformers' `Qwen4MoeVisionModel` compute it:
//! - a patch's 768 values through the two kernels of a pair of frames, which for a still image are the same frame, so
//!   the kernels are added once, at load;
//! - the learned 48 by 48 position table, interpolated to the image's grid with its corners kept;
//! - pre-norm blocks of full attention, with the rotary angles of a patch's row on the first half of a head's pairs and
//!   of its column on the second, and a GELU feed-forward (the tanh form);
//! - the norm after the blocks, four patches joined, and two layers with a GELU between (the exact one: see [`Tower`]).
//!
//! The patches go in the order of their tokens, the four of a token together. The weights are held at f16 on a GPU, which
//! loses nothing to speak of (3e-8 of them) and halves their memory. Attention runs at f16 there except on Metal
//! (see [`attention_layout`]). Everything else is f32: a product's matrix is widened for the product. With all of it at f16, a few
//! tokens of pages of small text came out far off (a cosine of 0.85), for a quarter less time on a large image
//! (plans/archive/Qwen4-Local.md §8).
//!
//! Attention runs a few hundred queries at a time, so that its scores take the same memory for any image: all of them
//! at once would be 4 GiB at f32 for 8,160 patches (a 1920 by 1080 screenshot), and 16 GiB for the largest image.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::Instant;

use candle_core::quantized::gguf_file::{Content, Value};
use rayon::prelude::*;

use super::body::{same_model, Body};
use super::prepare::{Prepared, MOST_TOKENS, TOKEN_SIDE};
use super::EncodedImage;
use crate::error::{Error, OpContext, Result};
use crate::ops::attention::{scaled_dot_product_attention, SdpaOptions};
use crate::ops::linear::Linear;
use crate::ops::norm::layer_norm;
use crate::ops::rope::{rope, CosSinLayout, RopeStyle};
use crate::tensor::{self, DType, Device, Tensor};

const OP: &str = "qwen4.vision";

/// The side of a patch in pixels, and of a token in patches.
const PATCH: usize = 16;
const MERGE: usize = TOKEN_SIDE / PATCH;
/// The patches of a token.
const MERGED: usize = MERGE * MERGE;
/// The values of a patch: its pixels' three channels.
const PATCH_VALUES: usize = 3 * PATCH * PATCH;
/// The base of the rotary angles.
const THETA: f64 = 10_000.0;
/// The most attention scores held at once on a GPU, of all heads: 64 MiB at f16.
const SCORES: usize = 32 << 20;

/// A layer norm with its weight and bias.
#[derive(Debug, Clone)]
pub struct Norm {
    pub weight: Tensor,
    pub bias: Tensor,
}

impl Norm {
    fn forward(&self, x: &Tensor, eps: f64) -> Result<Tensor> {
        layer_norm(x, Some(&self.weight), Some(&self.bias), eps)
    }
}

/// One block of the tower.
#[derive(Debug, Clone)]
pub struct Block {
    pub norm1: Norm,
    /// The queries, keys and values in one product: `(3 d, d)`.
    pub qkv: Linear,
    pub out: Linear,
    pub norm2: Norm,
    pub up: Linear,
    pub down: Linear,
}

/// The tower's weights and what it is.
///
/// The merger's activation is the exact GELU, as the published model has it (`nn.GELU()`); llama.cpp uses the tanh form
/// there too, so the outputs differ from its by that much (plans/archive/Qwen4-Local.md, Vision).
#[derive(Debug, Clone)]
pub struct Tower {
    /// The patch embedding's two kernels added: `(d, 768)`, a patch's values by channel, row and column.
    pub patch: Linear,
    /// The learned positions, `(side * side, d)`.
    pub positions: Tensor,
    pub blocks: Vec<Block>,
    pub post_norm: Norm,
    /// The merger's layers: `(4 d, 4 d)` and `(decoder's width, 4 d)`.
    pub merge_in: Linear,
    pub merge_out: Linear,
    pub heads: usize,
    pub eps: f64,
    /// What a pixel's channels are normalized by.
    pub mean: [f32; 3],
    pub std: [f32; 3],
    /// The tower's identity: its file's SHA-256.
    pub id: [u8; 32],
    /// The file, the model it says it is of (`general.name`), and the width of its output.
    pub path: PathBuf,
    pub name: Option<String>,
    pub width: usize,
    pub device: Device,
    /// The dtype the matrices are held at. Attention follows it except on Metal.
    pub dtype: DType,
}

/// How to load a tower.
#[derive(Debug, Clone)]
pub struct TowerOptions {
    pub device: Device,
    /// The dtype of the matrices held: f32 or f16; `None` is f32 on the CPU and f16 on a GPU.
    pub dtype: Option<DType>,
}

impl TowerOptions {
    /// The tower on `device`, at the dtype that suits it.
    pub fn on(device: &Device) -> Self {
        TowerOptions {
            device: device.clone(),
            dtype: None,
        }
    }
}

/// An image part way through a tower ([`Tower::begin`]).
pub struct Encoding {
    x: Tensor,
    angles: (Tensor, Tensor),
    /// The blocks run.
    ran: usize,
    grid: (usize, usize),
    hash: [u8; 32],
}

/// Called after each part of the tower with its name and output; an error from it ends the encoding (a caller that gave
/// up, on a CPU, where a large image takes seconds).
pub type Watch<'a> = &'a mut dyn FnMut(&str, &Tensor) -> Result<()>;

/// [`Tower::check_body`] for the tower of the file `mmproj`, called `name`, its output `width` wide.
fn of_body(mmproj: &Path, name: Option<&str>, width: usize, body: &Body) -> Result<()> {
    let called = |name: Option<&str>| name.map_or("of no name".to_string(), |n| format!("of {n}"));
    let unnamed = name.is_none() || body.names.is_empty();
    let matches = |tower: &str| body.names.iter().any(|name| same_model(tower, name));
    if width == body.width && (unnamed || name.is_some_and(matches)) {
        return Ok(());
    }
    let message = format!(
        "{} is the vision tower {} ({} wide), not of the model {}, {} ({} wide)",
        mmproj.display(),
        called(name),
        width,
        body.path.display(),
        called(body.names.first().map(String::as_str)),
        body.width
    );
    Err(Error::invalid(OP, message))
}

/// [`Tower::room`] for a tower at `dtype`, which a plan needs before it loads one.
pub fn room(tokens: usize, dtype: DType) -> u64 {
    let scores = (SCORES * dtype.size_in_bytes() * 2) as u64;
    scores + (128 << 20) + tokens as u64 * (256 << 10)
}

/// On Metal, rounding attention to f16 took block 26 beyond the error bound against llama.cpp
/// (`qwen4_vision::agrees_with_llama_cpp`). Keep the projections at f32 and fit the wider scores in the
/// same number of bytes that [`room`] set aside for them.
fn attention_layout(dtype: DType, metal: bool) -> (DType, usize) {
    if metal && dtype == DType::F16 {
        (DType::F32, SCORES / 2)
    } else {
        (dtype, SCORES)
    }
}

impl Tower {
    /// Loads the tower of the `mmproj` GGUF at `path`.
    pub fn load(path: &Path, options: &TowerOptions) -> Result<Tower> {
        let device = options.device.clone();
        let default = if device.is_cpu() { DType::F32 } else { DType::F16 };
        let dtype = options.dtype.unwrap_or(default);
        if !matches!(dtype, DType::F32 | DType::F16) {
            return Err(Error::invalid(
                OP,
                format!("the tower runs at f32 or f16, not {}", dtype.as_str()),
            ));
        }
        // the metadata first: a wrong file is refused before its gigabytes are read
        let mut file = Mmproj::open(path, &device, dtype)?;
        let kind = file
            .meta("clip.projector_type")?
            .to_string()
            .map_err(|e| file.fail(e))?;
        if kind != "qwen3vl_merger" {
            return Err(file.fail(format!("its projector is '{kind}', not Qwen4's 'qwen3vl_merger'")));
        }
        let (patch, merge) = (file.usize("patch_size")?, file.usize("spatial_merge_size")?);
        if (patch, merge) != (PATCH, MERGE) {
            return Err(file.fail(format!("patches of {patch} merged by {merge}, not {PATCH} and {MERGE}")));
        }
        if file.any("clip.vision.is_deepstack_layers") {
            return Err(file.fail("it has deepstack layers, which Qwen4's has not"));
        }
        let d = file.usize("embedding_length")?;
        let heads = file.usize("attention.head_count")?;
        // a head's pairs are halved between the rows and the columns
        if heads == 0 || d == 0 || !d.is_multiple_of(heads * 4) {
            return Err(file.fail(format!("{heads} heads do not divide a width of {d} in fours")));
        }
        let ffn = file.usize("feed_forward_length")?;
        let width = file.usize("projection_dim")?;
        let count = file.usize("block_count")?;
        let channels = |values: Vec<f32>, name: &str, file: &Mmproj| -> Result<[f32; 3]> {
            <[f32; 3]>::try_from(values).map_err(|v| file.fail(format!("{name} has {} values, not 3", v.len())))
        };
        let mean = channels(file.f32s("image_mean")?, "image_mean", &file)?;
        let std = channels(file.f32s("image_std")?, "image_std", &file)?;
        let eps = f64::from(file.f32("attention.layer_norm_epsilon")?);
        if mean.iter().any(|v| !v.is_finite()) || std.iter().any(|v| !v.is_finite() || *v <= 0.0) {
            return Err(file.fail(format!(
                "pixels cannot be normalized by a mean of {mean:?} and a deviation of {std:?}"
            )));
        }
        if !eps.is_finite() || eps < 0.0 {
            return Err(file.fail(format!("a layer norm's epsilon of {eps}")));
        }
        let name = file.name();
        let id = crate::weights::file_sha256(path)?;

        let kernel = |file: &mut Mmproj, name: &str| file.dense(name, &[d, 3, PATCH, PATCH]);
        let (first, second) = (
            kernel(&mut file, "v.patch_embd.weight")?,
            kernel(&mut file, "v.patch_embd.weight.1")?,
        );
        let pair = (|| (&first + &second)?.reshape((d, PATCH_VALUES)))().op(OP, &[("kernel", &first)])?;
        let patch = Linear::dense(pair, Some(file.dense("v.patch_embd.bias", &[d])?));
        let positions = file.table("v.position_embd.weight", d)?;
        let mut blocks = Vec::new();
        for i in 0..count {
            let b = format!("v.blk.{i}");
            blocks.push(Block {
                norm1: file.norm(&format!("{b}.ln1"), d)?,
                qkv: file.linear(&format!("{b}.attn_qkv"), 3 * d, d)?,
                out: file.linear(&format!("{b}.attn_out"), d, d)?,
                norm2: file.norm(&format!("{b}.ln2"), d)?,
                up: file.linear(&format!("{b}.ffn_up"), ffn, d)?,
                down: file.linear(&format!("{b}.ffn_down"), d, ffn)?,
            });
        }
        Ok(Tower {
            patch,
            positions,
            blocks,
            post_norm: file.norm("v.post_ln", d)?,
            merge_in: file.linear("mm.0", MERGED * d, MERGED * d)?,
            merge_out: file.linear("mm.2", width, MERGED * d)?,
            heads,
            eps,
            mean,
            std,
            id,
            path: path.to_path_buf(),
            name,
            width,
            device,
            dtype,
        })
    }

    /// The same tower with its weights copied to `device`, at the dtype it has: one kept in RAM at f16, for an image.
    pub fn copied_to(&self, device: &Device) -> Result<Tower> {
        let copy = |t: &Tensor| t.to_device(device).op(OP, &[("weight", t)]);
        let linear = |l: &Linear| -> Result<Linear> {
            let weight = l
                .dense_weight()
                .ok_or_else(|| Error::op(OP, &[], "a quantized weight"))?;
            Ok(Linear::dense(copy(weight)?, l.bias.as_ref().map(copy).transpose()?))
        };
        let norm = |n: &Norm| -> Result<Norm> {
            Ok(Norm {
                weight: copy(&n.weight)?,
                bias: copy(&n.bias)?,
            })
        };
        let block = |b: &Block| -> Result<Block> {
            Ok(Block {
                norm1: norm(&b.norm1)?,
                qkv: linear(&b.qkv)?,
                out: linear(&b.out)?,
                norm2: norm(&b.norm2)?,
                up: linear(&b.up)?,
                down: linear(&b.down)?,
            })
        };
        Ok(Tower {
            patch: linear(&self.patch)?,
            positions: copy(&self.positions)?,
            blocks: self.blocks.iter().map(block).collect::<Result<_>>()?,
            post_norm: norm(&self.post_norm)?,
            merge_in: linear(&self.merge_in)?,
            merge_out: linear(&self.merge_out)?,
            device: device.clone(),
            ..self.clone()
        })
    }

    /// Refuses the tower of another model than `body`'s: one of another width cannot be its tower, and one of the same
    /// width (Qwen3.6-35B-A3B's is) would encode images into something the model does not read.
    pub fn check_body(&self, body: &Body) -> Result<()> {
        of_body(&self.path, self.name.as_deref(), self.width, body)
    }

    /// [`Self::check_body`] of the tower in the GGUF `mmproj`, from its header alone: for one that loads later.
    pub fn check_file(mmproj: &Path, body: &Body) -> Result<()> {
        let file = Mmproj::open(mmproj, &Device::Cpu, DType::F32)?;
        of_body(mmproj, file.name().as_deref(), file.usize("projection_dim")?, body)
    }

    /// The image's identity, known before it is encoded: the key to look an encoded one up by. A tower at f16 does not
    /// give quite what it gives at f32, so the two do not share it.
    pub fn hash(&self, image: &Prepared) -> [u8; 32] {
        image.hash(&self.id, self.dtype)
    }

    /// Encodes an image.
    pub fn encode(&self, image: &Prepared) -> Result<EncodedImage> {
        self.encode_watched(image, &mut |_, _| Ok(()))
    }

    /// [`Self::encode`], each part's output shown to `watch`: `pixels` (a row for each patch), `patch`, `positioned`,
    /// `block.<n>`, `post_norm` and `output`.
    pub fn encode_watched(&self, image: &Prepared, watch: Watch) -> Result<EncodedImage> {
        let mut encoding = self.begin(image, watch)?;
        loop {
            if let Some(image) = self.go_on(&mut encoding, None, watch)? {
                return Ok(image);
            }
        }
    }

    /// An image's encoding begun: what comes before the blocks, for [`Self::go_on`].
    pub fn begin(&self, image: &Prepared, watch: Watch) -> Result<Encoding> {
        let (rows, cols) = image.grid();
        if rows * cols == 0 || rows * cols > MOST_TOKENS {
            let message = format!("{rows} by {cols} tokens; an image has 1 to {MOST_TOKENS}");
            return Err(Error::invalid(OP, message));
        }
        let pixels = self.patches(image)?;
        watch("pixels", &pixels)?;
        let x = self.patch.forward(&pixels)?;
        drop(pixels);
        watch("patch", &x)?;
        let places = places(rows, cols);
        let positions = self.positions_at(&places, rows * MERGE, cols * MERGE)?;
        let x = (&x + &positions).op(OP, &[("patches", &x), ("positions", &positions)])?;
        drop(positions);
        watch("positioned", &x)?;
        Ok(Encoding {
            x,
            angles: self.angles(&places)?,
            ran: 0,
            grid: (rows, cols),
            hash: self.hash(image),
        })
    }

    /// Runs blocks of `encoding` until `until` has passed (one at the least), or all of them: the image, once it is done,
    /// `None` before. The device has run them then, so the time is that of the work.
    pub fn go_on(&self, encoding: &mut Encoding, until: Option<Instant>, watch: Watch) -> Result<Option<EncodedImage>> {
        let (rows, cols) = encoding.grid;
        while let Some(block) = self.blocks.get(encoding.ran) {
            encoding.x = self.block(block, encoding.x.clone(), &encoding.angles)?;
            free_dropped(&self.device)?;
            watch(&format!("block.{}", encoding.ran), &encoding.x)?;
            encoding.ran += 1;
            if let Some(until) = until {
                self.device.synchronize().op(OP, &[])?;
                if Instant::now() >= until {
                    return Ok(None);
                }
            }
        }
        let x = encoding.x.clone();
        let x = self.post_norm.forward(&x, self.eps)?;
        watch("post_norm", &x)?;
        let joined = x.reshape((rows * cols, ())).op(OP, &[("patches", &x)])?;
        let x = product(&self.merge_in, &joined)?;
        let x = x.gelu_erf().op(OP, &[("merged", &x)])?;
        let x = product(&self.merge_out, &x)?;
        // one value not finite makes the sum so: bad weights, or a device that failed without saying
        let sum = x
            .sum_all()
            .and_then(|sum| sum.to_scalar::<f32>())
            .op(OP, &[("output", &x)])?;
        if !sum.is_finite() {
            let message = format!("{} gave values that are not numbers", self.path.display());
            return Err(Error::op(OP, &[("output", &x)], message));
        }
        watch("output", &x)?;
        EncodedImage::new(encoding.hash, (rows, cols), x).map(Some)
    }

    /// The bytes of the tower's weights.
    pub fn bytes(&self) -> u64 {
        let of = |t: &Tensor| (t.elem_count() * t.dtype().size_in_bytes()) as u64;
        let linear = |l: &Linear| l.dense_weight().map_or(0, of) + l.bias.as_ref().map_or(0, of);
        let norm = |n: &Norm| of(&n.weight) + of(&n.bias);
        let block = |b: &Block| {
            [&b.qkv, &b.out, &b.up, &b.down].map(linear).iter().sum::<u64>() + norm(&b.norm1) + norm(&b.norm2)
        };
        let blocks: u64 = self.blocks.iter().map(block).sum();
        let ends: u64 = [&self.patch, &self.merge_in, &self.merge_out].map(linear).iter().sum();
        blocks + ends + of(&self.positions) + norm(&self.post_norm)
    }

    /// The memory to have free on a GPU to encode an image of `tokens` tokens, beyond the weights: what was found to be
    /// enough on CUDA, at f16 and at f32 (160 MiB for 300 tokens, 592 for 2,116 and 1,000 for 4,096 at f16;
    /// `room_is_enough` of tests/qwen4_vision.rs), and about a third more.
    pub fn room(&self, tokens: usize) -> u64 {
        room(tokens, self.dtype)
    }

    /// The image's patches, a row of normalized values each, in the order of their tokens: `(patches, 768)`.
    fn patches(&self, image: &Prepared) -> Result<Tensor> {
        let (rows, cols) = image.grid();
        let (width, _, rgb) = image.rgb();
        let scale = |c: usize| {
            let one = |v: usize| (v as f32 / 255.0 - self.mean[c]) / self.std[c];
            std::array::from_fn::<f32, 256, _>(one)
        };
        let scales = [scale(0), scale(1), scale(2)];
        let mut values = Vec::with_capacity(rows * cols * MERGED * PATCH_VALUES);
        for (row, col) in places(rows, cols) {
            for (c, scale) in scales.iter().enumerate() {
                for y in 0..PATCH {
                    let at = ((row * PATCH + y) * width + col * PATCH) * 3;
                    let line = rgb[at..at + PATCH * 3].iter().skip(c).step_by(3);
                    values.extend(line.map(|v| scale[usize::from(*v)]));
                }
            }
        }
        Tensor::from_vec(values, (rows * cols * MERGED, PATCH_VALUES), &self.device).op(OP, &[])
    }

    /// The position table at each of `places` in a grid of `rows` by `cols` patches, `(patches, d)`: linear between the
    /// table's four nearest entries, its corners at the grid's.
    fn positions_at(&self, places: &[(usize, usize)], rows: usize, cols: usize) -> Result<Tensor> {
        let side = self.positions.dim(0).op(OP, &[])?.isqrt();
        // where a row or column falls in the table: the entry before it, the entry after, and how far past the first
        let along = |i: usize, n: usize| {
            let x = i as f32 * (side - 1) as f32 / (n.max(2) - 1) as f32;
            let before = (x as usize).min(side - 1);
            (before, (before + 1).min(side - 1), x - before as f32)
        };
        let (down, across): (Vec<_>, Vec<_>) = places.iter().map(|&(y, x)| (along(y, rows), along(x, cols))).unzip();
        let corner = |lower: bool, right: bool| -> Result<Tensor> {
            let pick = |(before, after, past): (usize, usize, f32), far: bool| {
                if far {
                    (after, past)
                } else {
                    (before, 1.0 - past)
                }
            };
            let (mut index, mut weight) = (Vec::new(), Vec::new());
            for (y, x) in down.iter().zip(&across) {
                let ((row, wy), (col, wx)) = (pick(*y, lower), pick(*x, right));
                index.push((row * side + col) as u32);
                weight.push(wy * wx);
            }
            let n = places.len();
            (|| {
                let index = Tensor::from_vec(index, n, &self.device)?;
                let weight = Tensor::from_vec(weight, (n, 1), &self.device)?;
                self.positions.index_select(&index, 0)?.broadcast_mul(&weight)
            })()
            .op(OP, &[("positions", &self.positions)])
        };
        let mut sum = corner(false, false)?;
        for (lower, right) in [(false, true), (true, false), (true, true)] {
            let next = corner(lower, right)?;
            sum = (&sum + &next).op(OP, &[("positions", &sum)])?;
        }
        Ok(sum)
    }

    /// The cosines and sines of each patch's rotary angles, `(patches, head / 2)`: the row's, then the column's.
    fn angles(&self, places: &[(usize, usize)]) -> Result<(Tensor, Tensor)> {
        let d = self.positions.dim(1).op(OP, &[])?;
        let pairs = d / self.heads / 2;
        let each = pairs / 2;
        let inverse: Vec<f32> = (0..each)
            .map(|i| (1.0 / THETA.powf(i as f64 / each as f64)) as f32)
            .collect();
        let (mut cos, mut sin) = (Vec::new(), Vec::new());
        for &(row, col) in places {
            for at in [row, col] {
                let angles = inverse.iter().map(|f| at as f32 * f);
                for angle in angles {
                    cos.push(angle.cos());
                    sin.push(angle.sin());
                }
            }
        }
        let shape = (places.len(), pairs);
        let on_device = |v: Vec<f32>| Tensor::from_vec(v, shape, &self.device).op(OP, &[]);
        Ok((on_device(cos)?, on_device(sin)?))
    }

    fn block(&self, b: &Block, x: Tensor, angles: &(Tensor, Tensor)) -> Result<Tensor> {
        let add = |x: Tensor, y: Tensor| (&x + &y).op(OP, &[("residual", &x), ("output", &y)]);
        let attended = self.attention(b, &b.norm1.forward(&x, self.eps)?, angles)?;
        let x = add(x, attended)?;
        let y = product(&b.up, &b.norm2.forward(&x, self.eps)?)?;
        let y = y.gelu().op(OP, &[("up", &y)])?;
        add(x, product(&b.down, &y)?)
    }

    /// Every patch attending to every patch, `x` `(patches, d)`.
    fn attention(&self, b: &Block, x: &Tensor, angles: &(Tensor, Tensor)) -> Result<Tensor> {
        let (n, d) = x.dims2().op(OP, &[("x", x)])?;
        let (heads, head) = (self.heads, d / self.heads);
        let qkv = product(&b.qkv, x)?;
        let part = |i: usize| -> tensor::Result<Tensor> {
            qkv.narrow(1, i * d, d)?
                .reshape((1, n, heads, head))?
                .transpose(1, 2)?
                .contiguous()
        };
        let part = |i: usize| part(i).op(OP, &[("qkv", &qkv)]);
        let (dtype, scores) = attention_layout(self.dtype, self.device.is_metal());
        let cast = |t: Tensor| t.to_dtype(dtype).op(OP, &[("x", &t)]);
        let rotated = |t: Tensor| cast(rope(&t, &angles.0, &angles.1, RopeStyle::Half, CosSinLayout::Pairs)?);
        let (q, k, v) = (rotated(part(0)?)?, rotated(part(1)?)?, cast(part(2)?)?);
        drop(qkv);
        let out = if self.device.is_cpu() {
            attend_on_cpu(&q, &k, &v)?
        } else {
            attend_in_steps(&q, &k, &v, scores)?
        };
        let out =
            (|| out.transpose(1, 2)?.contiguous()?.reshape((n, d))?.to_dtype(DType::F32))().op(OP, &[("out", &out)])?;
        product(&b.out, &out)
    }
}

/// `x @ w.T + b` at f32, the weight widened when it is held at f16.
fn product(l: &Linear, x: &Tensor) -> Result<Tensor> {
    let Some(weight) = l.dense_weight().filter(|w| w.dtype() != DType::F32) else {
        return l.forward(x);
    };
    let wide = |t: &Tensor| t.to_dtype(DType::F32).op(OP, &[("weight", t)]);
    Linear::dense(wide(weight)?, l.bias.as_ref().map(wide).transpose()?).forward(x)
}

/// Has the GPU free the tensors dropped so far: Vulkan and Metal hold them until the GPU is waited for, 14 GiB over a
/// large image; CUDA frees them as it goes.
fn free_dropped(device: &Device) -> Result<()> {
    if device.is_vulkan() || device.is_metal() {
        device.synchronize().op(OP, &[])?;
    }
    Ok(())
}

/// [`attend`] a few queries at a time, at most `scores` of their scores at once.
fn attend_in_steps(q: &Tensor, k: &Tensor, v: &Tensor, scores: usize) -> Result<Tensor> {
    let (_, heads, n, _) = q.dims4().op(OP, &[("query", q)])?;
    let step = (scores / (heads * n)).max(1);
    let mut outs = Vec::with_capacity(n.div_ceil(step));
    for start in (0..n).step_by(step) {
        let q = q.narrow(2, start, step.min(n - start)).op(OP, &[("query", q)])?;
        outs.push(attend(&q, k, v)?);
        free_dropped(&q.device())?;
    }
    Tensor::cat(&outs, 2).op(OP, &[("value", v)])
}

/// [`attend`] with a task of the compute pool for each head's few queries: their scores stay in a core's cache, which
/// is about twice as fast as a product of all the heads at once, and takes a hundredth of its memory.
fn attend_on_cpu(q: &Tensor, k: &Tensor, v: &Tensor) -> Result<Tensor> {
    const QUERIES: usize = 64;
    let (_, heads, n, _) = q.dims4().op(OP, &[("query", q)])?;
    let tasks: Vec<(usize, usize)> = (0..heads)
        .flat_map(|head| (0..n).step_by(QUERIES).map(move |start| (head, start)))
        .collect();
    let one = |(head, start): (usize, usize)| -> Result<Tensor> {
        let of = |t: &Tensor| t.narrow(1, head, 1).op(OP, &[("head", t)]);
        let some = of(q)?
            .narrow(2, start, QUERIES.min(n - start))
            .op(OP, &[("query", q)])?;
        scaled_dot_product_attention(&some, &of(k)?, &of(v)?, &SdpaOptions::default())
    };
    let outs = tasks.into_par_iter().map(one).collect::<Result<Vec<Tensor>>>()?;
    let joined = || -> tensor::Result<Tensor> {
        let heads = outs.chunks(n.div_ceil(QUERIES)).map(|head| Tensor::cat(head, 2));
        Tensor::cat(&heads.collect::<tensor::Result<Vec<Tensor>>>()?, 1)
    };
    joined().op(OP, &[("value", v)])
}

/// `softmax(q k^T / sqrt(d)) v`, with every key seen.
fn attend(q: &Tensor, k: &Tensor, v: &Tensor) -> Result<Tensor> {
    // CUDA's softmax sums f16 scores in f32, so they need not be widened first: three passes over the scores where the
    // general way takes six, and no f32 copy of them.
    if q.dtype() == DType::F16 && q.device().is_cuda() {
        let direct = || -> tensor::Result<Tensor> {
            let scale = 1.0 / (q.dim(3)? as f64).sqrt();
            let scores = (q * scale)?.matmul(&k.transpose(2, 3)?)?;
            tensor::nn::softmax_last_dim(&scores)?.matmul(v)
        };
        return direct().op(OP, &[("query", q), ("key", k), ("value", v)]);
    }
    scaled_dot_product_attention(q, k, v, &SdpaOptions::default())
}

/// The row and column of each patch of `rows` by `cols` tokens, in the order of the tokens, a token's four together.
fn places(rows: usize, cols: usize) -> Vec<(usize, usize)> {
    let token = |row: usize, col: usize| (0..MERGED).map(move |i| (row * MERGE + i / MERGE, col * MERGE + i % MERGE));
    (0..rows)
        .flat_map(|row| (0..cols).flat_map(move |col| token(row, col)))
        .collect()
}

/// The `mmproj` GGUF being read, a tensor at a time.
struct Mmproj {
    path: PathBuf,
    file: File,
    content: Content,
    device: Device,
    dtype: DType,
}

impl Mmproj {
    fn open(path: &Path, device: &Device, dtype: DType) -> Result<Self> {
        let mut file = File::open(path).map_err(|e| Error::io(path, e))?;
        let content = Content::read(&mut file).map_err(|e| Error::format(path, e))?;
        Ok(Mmproj {
            path: path.to_path_buf(),
            file,
            content,
            device: device.clone(),
            dtype,
        })
    }

    fn fail(&self, e: impl std::fmt::Display) -> Error {
        Error::format(&self.path, e)
    }

    fn meta(&self, key: &str) -> Result<&Value> {
        let found = self.content.metadata.get(key);
        found.ok_or_else(|| self.fail(format!("no '{key}': it is not a vision tower's file")))
    }

    fn vision(&self, key: &str) -> Result<&Value> {
        self.meta(&format!("clip.vision.{key}"))
    }

    fn usize(&self, key: &str) -> Result<usize> {
        self.vision(key)?.to_u32().map(|n| n as usize).map_err(|e| self.fail(e))
    }

    fn f32(&self, key: &str) -> Result<f32> {
        self.vision(key)?.to_f32().map_err(|e| self.fail(e))
    }

    fn f32s(&self, key: &str) -> Result<Vec<f32>> {
        let values = self.vision(key)?.to_vec().map_err(|e| self.fail(e))?;
        values.iter().map(|v| v.to_f32().map_err(|e| self.fail(e))).collect()
    }

    /// Whether the list `key` of booleans, if it is there, has a true one.
    fn any(&self, key: &str) -> bool {
        let values = self.content.metadata.get(key).and_then(|v| v.to_vec().ok());
        values.is_some_and(|v| v.iter().any(|b| b.to_bool().unwrap_or(false)))
    }

    /// The model it says it is of.
    fn name(&self) -> Option<String> {
        let name = self.content.metadata.get("general.name")?;
        name.to_string().ok().cloned()
    }

    /// The tensor `name`, of `dims`, at `dtype` on the tower's device; converted there, where that is quick.
    fn tensor(&mut self, name: &str, dims: &[usize], dtype: DType) -> Result<Tensor> {
        let fail = |path: &Path, e: &dyn std::fmt::Display| Error::format(path, format!("{name}: {e}"));
        let host = candle_core::Device::Cpu;
        let read = self
            .content
            .tensor(&mut self.file, name, &host)
            .and_then(|q| q.dequantize(&host));
        let t = read.map_err(|e| fail(&self.path, &e))?;
        if t.dims() != dims {
            return Err(fail(&self.path, &format!("{:?}, not {dims:?}", t.dims())));
        }
        (|| Tensor::from_candle(t)?.to_device(&self.device)?.to_dtype(dtype))().map_err(|e| fail(&self.path, &e))
    }

    fn dense(&mut self, name: &str, dims: &[usize]) -> Result<Tensor> {
        self.tensor(name, dims, DType::F32)
    }

    /// The position table: a square of rows of `d`.
    fn table(&mut self, name: &str, d: usize) -> Result<Tensor> {
        let entries = self
            .content
            .tensor_infos
            .get(name)
            .map_or(0, |t| t.shape.elem_count() / d);
        if entries < 4 || entries.isqrt().pow(2) != entries {
            return Err(self.fail(format!("{name}: {entries} positions are not a square")));
        }
        self.dense(name, &[entries, d])
    }

    fn norm(&mut self, name: &str, d: usize) -> Result<Norm> {
        Ok(Norm {
            weight: self.dense(&format!("{name}.weight"), &[d])?,
            bias: self.dense(&format!("{name}.bias"), &[d])?,
        })
    }

    fn linear(&mut self, name: &str, out: usize, inputs: usize) -> Result<Linear> {
        let weight = self.tensor(&format!("{name}.weight"), &[out, inputs], self.dtype)?;
        let bias = self.tensor(&format!("{name}.bias"), &[out], self.dtype)?;
        Ok(Linear::dense(weight, Some(bias)))
    }
}

#[cfg(test)]
#[path = "tower_tests.rs"]
mod tests;
