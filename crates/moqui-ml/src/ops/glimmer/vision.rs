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

//! Optional Muse Glimmer 1.5 vision projector. An image is encoded independently of the text
//! context. Its normalized rows replace the image patch placeholders at decoder layer zero.

use std::path::Path;

use candle_core::{quantized::QMatMul, DType, Device, Module, Result as CandleResult, Tensor};
use candle_nn::ops::{rms_norm, softmax_last_dim};
use candle_nn::LayerNorm;

use super::{weights::File, Turns};
use crate::ops::qwen4::vision::Pace;
use crate::{Error, Result};

const OP: &str = "glimmer.vision";
const DIM: usize = 1536;
const HEADS: usize = 16;
const WIDTH: usize = DIM / HEADS;
const HIDDEN: usize = 8960;
const OUTPUT: usize = 6656;
const PATCH: usize = 14;
const SIDE: usize = 32;
const DEPTH: usize = 50;
const MAX_TOKENS: usize = 1024;

/// The projector has its own quantized transformer and a three-layer adapter.
pub struct Vision {
    patch: Tensor,
    positions: Vec<f32>,
    pre: LayerNorm,
    blocks: Vec<Block>,
    post: LayerNorm,
    adapter: [QMatMul; 3],
    pace: Pace,
}

struct Linear(QMatMul, Tensor);

impl Linear {
    fn apply(&self, x: &Tensor) -> CandleResult<Tensor> {
        self.0.forward(x)?.broadcast_add(&self.1)
    }
}

/// The work of the projector's blocks for a token, four of its patches, in that of Qwen4's tower (27 blocks of 1,152 with
/// 4,304 between, four patches too): about 4.5. No image was timed on the reference box.
const WORK: f64 = {
    const fn blocks(depth: usize, dim: usize, hidden: usize) -> f64 {
        (depth * dim * (4 * dim + 2 * hidden)) as f64
    }
    blocks(DEPTH, DIM, HIDDEN) / blocks(27, 1152, 4304)
};

struct Block {
    before: LayerNorm,
    query: Linear,
    key: Linear,
    value: Linear,
    output: Linear,
    after: LayerNorm,
    up: Linear,
    down: Linear,
}

fn norm(file: &mut File, dev: &Device, name: &str) -> CandleResult<LayerNorm> {
    let w = file.dense(&format!("{name}.weight"), &[DIM], dev)?;
    let b = file.dense(&format!("{name}.bias"), &[DIM], dev)?;
    Ok(LayerNorm::new(w, b, 1e-5))
}

impl Vision {
    /// Load only the compatible Glimmer projector. The caller can keep the text model on failure.
    pub fn load(path: &Path, dev: &Device) -> Result<Self> {
        let mut file = File::open(path, dev, true)?;
        Self::read(&mut file, dev).map_err(|e| Error::format(path, e))
    }

    fn read(file: &mut File, dev: &Device) -> CandleResult<Self> {
        if file.value("clip.vision.projector_type")?.to_string()? != "muse-glimmer-1.5" {
            candle_core::bail!("expected the Muse Glimmer 1.5 vision projector")
        }
        for (key, n) in [
            ("embedding_length", DIM),
            ("block_count", DEPTH),
            ("attention.head_count", HEADS),
            ("patch_size", PATCH),
            ("spatial_merge_size", 2),
            ("projection_dim", OUTPUT),
        ] {
            if file.value(&format!("clip.vision.{key}"))?.to_u32()? as usize != n {
                candle_core::bail!("unexpected vision {key}")
            }
        }
        // The still-image path uses the first temporal slice of the patch convolution.
        let patch = file
            .dense("v.patch_embd.weight", &[DIM, 3, PATCH, PATCH], dev)?
            .flatten_from(1)?;
        let positions = file
            .dense("v.position_embd.weight", &[SIDE * SIDE, DIM], &Device::Cpu)?
            .flatten_all()?
            .to_vec1()?;
        let pre = norm(file, dev, "v.pre_ln")?;
        let post = norm(file, dev, "v.post_ln")?;
        let mut blocks = Vec::with_capacity(DEPTH);
        for i in 0..DEPTH {
            let prefix = format!("v.blk.{i}");
            let before = norm(file, dev, &format!("{prefix}.ln1"))?;
            let after = norm(file, dev, &format!("{prefix}.ln2"))?;
            let mut linear = |name: &str, out, input| -> CandleResult<Linear> {
                let w = file.linear(&format!("{prefix}.{name}.weight"), out, input, dev)?;
                let b = file.dense(&format!("{prefix}.{name}.bias"), &[out], dev)?;
                Ok(Linear(w, b))
            };
            blocks.push(Block {
                before,
                after,
                query: linear("attn_q", DIM, DIM)?,
                key: linear("attn_k", DIM, DIM)?,
                value: linear("attn_v", DIM, DIM)?,
                output: linear("attn_out", DIM, DIM)?,
                up: linear("ffn_up", HIDDEN, DIM)?,
                down: linear("ffn_down", DIM, HIDDEN)?,
            });
        }
        let adapter = [
            file.linear("mm.0.weight", 4096, 4 * DIM, dev)?,
            file.linear("mm.1.weight", 4096, 4096, dev)?,
            file.linear("mm.2.weight", OUTPUT, 4096, dev)?,
        ];
        Ok(Self {
            patch,
            positions,
            pre,
            blocks,
            post,
            adapter,
            pace: Pace::of(WORK),
        })
    }

    /// The rows [`Vision::encode`] gives for an image, from its headers alone.
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    pub fn tokens(bytes: &[u8]) -> Result<usize> {
        let (width, height) = crate::ops::qwen4::vision::prepare::size_of(bytes)?;
        let (w, h) = grid_size(width, height);
        Ok(w * h / 4)
    }

    #[cfg(any(target_os = "android", target_os = "ios"))]
    pub fn tokens(_: &[u8]) -> Result<usize> {
        Err(Error::invalid(OP, "vision decoding is unavailable on this platform"))
    }

    /// One f32 row per 28 by 28 pixels, with the input RMS normalization used by the text decoder.
    pub fn encode(&self, bytes: &[u8]) -> Result<Tensor> {
        let started = std::time::Instant::now();
        let (pixels, w, h) = prepare(bytes)?;
        let grid = Grid::new(w, h);
        let rows = self.run(&grid, &pixels).map_err(|e| Error::invalid(OP, e))?;
        if self.on_cpu() {
            self.pace.took(w * h / 4, started.elapsed());
        }
        Ok(rows)
    }

    /// About how long an image of `tokens` takes where the projector runs on the CPU, by the last one it encoded here;
    /// `None` on a GPU, where it is a second or two.
    pub fn seconds(&self, tokens: usize) -> Option<f64> {
        self.on_cpu().then(|| self.pace.seconds(tokens))
    }

    fn on_cpu(&self) -> bool {
        self.patch.device().is_cpu()
    }

    fn run(&self, grid: &Grid, pixels: &[u8]) -> CandleResult<Tensor> {
        let dev = self.patch.device();
        let n = grid.order.len();
        let input = Tensor::from_vec(grid.patches(pixels), (n, 3 * PATCH * PATCH), dev)?;
        let pos = Tensor::from_vec(grid.positions(&self.positions), (n, DIM), dev)?;
        let mut hidden = self.pre.forward(&(input.matmul(&self.patch.t()?)? + pos)?)?;
        let turns = grid.turns(dev)?;
        for (i, block) in self.blocks.iter().enumerate() {
            let global = (i + 1) % 4 == 0 || i + 1 == DEPTH;
            let windows = if global {
                std::slice::from_ref(&n)
            } else {
                grid.windows.as_slice()
            };
            hidden = block.forward(&hidden, &turns, windows)?;
        }
        let shuffle = Tensor::from_slice(&grid.shuffle, n, dev)?;
        let x = self
            .post
            .forward(&hidden)?
            .index_select(&shuffle, 0)?
            .reshape((n / 4, 4, DIM))?
            .transpose(1, 2)?
            .contiguous()?
            .reshape((n / 4, 4 * DIM))?;
        let x = self.adapter[0].forward(&x)?.gelu_erf()?;
        let x = self.adapter[1].forward(&x)?.gelu_erf()?;
        let x = self.adapter[2].forward(&x)?;
        rms_norm(&x, &Tensor::ones(OUTPUT, DType::F32, dev)?, 1e-5)
    }
}

impl Block {
    fn forward(&self, x: &Tensor, turns: &Turns, windows: &[usize]) -> CandleResult<Tensor> {
        let n = x.dim(0)?;
        let input = self.before.forward(x)?;
        let heads = |w: &Linear| w.apply(&input)?.reshape((n, HEADS, WIDTH));
        let q = turns.apply(&heads(&self.query)?)?;
        let k = turns.apply(&heads(&self.key)?)?;
        let v = heads(&self.value)?;
        let mut from = 0;
        let mut attended = Vec::new();
        for &len in windows {
            let window = |t: &Tensor| t.narrow(0, from, len)?.transpose(0, 1)?.contiguous();
            let key = window(&k)?.t()?;
            let value = window(&v)?;
            // Query slices keep the largest score buffer under 32 MiB, even for global layers.
            for j in (0..len).step_by(64) {
                let rows = (len - j).min(64);
                let query = q.narrow(0, from + j, rows)?.transpose(0, 1)?.contiguous()?;
                let scores = query.matmul(&key)?.affine(1.0 / (WIDTH as f64).sqrt(), 0.0)?;
                let out = softmax_last_dim(&scores)?
                    .matmul(&value)?
                    .transpose(0, 1)?
                    .contiguous()?;
                attended.push(out.reshape((rows, DIM))?);
            }
            from += len;
        }
        let h = (x + self.output.apply(&Tensor::cat(&attended, 0)?)?)?;
        let ff = self.after.forward(&h)?;
        &h + self.down.apply(&self.up.apply(&ff)?.gelu_erf()?)?
    }
}

/// Patches in window order throughout the transformer. The final gather restores
/// spatial order and groups each two-by-two tile, with channels outermost.
struct Grid {
    width: usize,
    height: usize,
    order: Vec<usize>,
    windows: Vec<usize>,
    shuffle: Vec<u32>,
}

impl Grid {
    fn new(width: usize, height: usize) -> Self {
        let mut order = Vec::with_capacity(width * height);
        let mut inverse = vec![0; width * height];
        let mut windows = Vec::new();
        for top in (0..height).step_by(SIDE) {
            for left in (0..width).step_by(SIDE) {
                let start = order.len();
                for y in top..height.min(top + SIDE) {
                    for x in left..width.min(left + SIDE) {
                        let index = y * width + x;
                        inverse[index] = order.len() as u32;
                        order.push(index);
                    }
                }
                windows.push(order.len() - start);
            }
        }
        let mut shuffle = Vec::with_capacity(order.len());
        for y in (0..height).step_by(2) {
            for x in (0..width).step_by(2) {
                let i = y * width + x;
                for index in [i, i + 1, i + width, i + width + 1] {
                    shuffle.push(inverse[index]);
                }
            }
        }
        Self {
            width,
            height,
            order,
            windows,
            shuffle,
        }
    }

    fn patches(&self, rgb: &[u8]) -> Vec<f32> {
        let mut data = Vec::with_capacity(rgb.len());
        for &i in &self.order {
            let base = ((i / self.width) * PATCH * self.width + i % self.width) * PATCH;
            for channel in 0..3 {
                for row in 0..PATCH {
                    for column in 0..PATCH {
                        let p = base + row * self.width * PATCH + column;
                        data.push(f32::from(rgb[3 * p + channel]) / 127.5 - 1.0);
                    }
                }
            }
        }
        data
    }

    fn turns(&self, dev: &Device) -> CandleResult<Turns> {
        let n = self.order.len();
        let mut angles = Vec::with_capacity(n * WIDTH / 2);
        for &i in &self.order {
            for axis in [i % self.width, i / self.width] {
                for j in 0..WIDTH / 4 {
                    angles.push((axis + 1) as f32 * 10000_f32.powf(-4.0 * j as f32 / WIDTH as f32));
                }
            }
        }
        let angles = Tensor::from_vec(angles, (n, WIDTH / 2), dev)?;
        Ok(Turns {
            cos: angles.cos()?,
            sin: angles.sin()?,
        })
    }

    // The trained position grid interpolates to (height, width) in that order,
    // then flattens with height as the fast dimension.
    fn positions(&self, table: &[f32]) -> Vec<f32> {
        let sample = |i: usize, n: usize| {
            let coordinate = ((i as f32 + 0.5) * SIDE as f32 / n as f32 - 0.5).clamp(0., (SIDE - 1) as f32);
            let first = coordinate as usize;
            (first, (first + 1).min(SIDE - 1), coordinate - first as f32)
        };
        let mut output = Vec::with_capacity(self.order.len() * DIM);
        for &i in &self.order {
            let (x, x1, dx) = sample(i % self.height, self.height);
            let (y, y1, dy) = sample(i / self.height, self.width);
            for c in 0..DIM {
                let at = |x: usize, y: usize| table[(y * SIDE + x) * DIM + c];
                output.push(
                    (at(x, y) * (1. - dx) + at(x1, y) * dx) * (1. - dy)
                        + (at(x, y1) * (1. - dx) + at(x1, y1) * dx) * dy,
                );
            }
        }
        output
    }
}

/// Choose a whole number of merged patches per axis. Of the four neighboring
/// grids under the token budget prefer the closest aspect ratio, then the largest.
fn grid_size(width: usize, height: usize) -> (usize, usize) {
    let side = (PATCH * 2) as f64;
    let mut cols = width as f64 / side;
    let mut rows = height as f64 / side;
    let aspect = rows / cols;
    if cols * rows > MAX_TOKENS as f64 {
        cols = (MAX_TOKENS as f64 / aspect).sqrt();
        rows = cols * aspect;
    }
    let mut best = f64::INFINITY;
    let mut chosen = (1, 1);
    for h in [rows.floor() as usize, rows.ceil() as usize] {
        for w in [cols.floor() as usize, cols.ceil() as usize] {
            if w == 0 || h == 0 || w * h > MAX_TOKENS {
                continue;
            }
            let distance = (h as f64 / w as f64 - aspect).abs();
            if distance < best || (distance == best && w * h > chosen.0 * chosen.1) {
                best = distance;
                chosen = (w, h);
            }
        }
    }
    if !best.is_finite() {
        chosen = if width > height {
            (MAX_TOKENS, 1)
        } else {
            (1, MAX_TOKENS)
        };
    }
    (chosen.0 * 2, chosen.1 * 2)
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn prepare(bytes: &[u8]) -> Result<(Vec<u8>, usize, usize)> {
    use image::{imageops, RgbImage};
    // the pixels, the first pass in 32 bit floats of four channels, and the resized image
    let resampling = |width: usize, height: usize| {
        let (w, h) = grid_size(width, height);
        let (width, height, w, h) = (width as u64, height as u64, (w * PATCH) as u64, (h * PATCH) as u64);
        3 * width * height + 16 * width * h + 3 * w * h
    };
    crate::ops::qwen4::vision::prepare::with_decoded(bytes, resampling, |rgb, width, height| {
        let (w, h) = grid_size(width, height);
        let image = RgbImage::from_raw(width as u32, height as u32, rgb)
            .ok_or_else(|| Error::invalid(OP, "invalid RGB frame"))?;
        let image = imageops::resize(
            &image,
            (w * PATCH) as u32,
            (h * PATCH) as u32,
            imageops::FilterType::Lanczos3,
        );
        Ok((image.into_raw(), w, h))
    })
}

#[cfg(any(target_os = "android", target_os = "ios"))]
fn prepare(_: &[u8]) -> Result<(Vec<u8>, usize, usize)> {
    Err(Error::invalid(OP, "vision decoding is unavailable on this platform"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_sizes_are_bounded_and_preserve_the_aspect_ratio() {
        assert_eq!(grid_size(1, 1), (2, 2));
        assert_eq!(grid_size(896, 896), (64, 64));
        assert_eq!(grid_size(56, 28), (4, 2));
        assert_eq!(grid_size(2048, 2048), (64, 64));
        for (w, h) in [(1, 16384), (16384, 1), (1920, 1080), (100, 101)] {
            let (x, y) = grid_size(w, h);
            assert!(x > 0 && y > 0 && x * y <= MAX_TOKENS * 4 && x % 2 == 0 && y % 2 == 0);
        }
    }

    #[test]
    fn window_order_and_pixel_shuffle_round_trip_non_square_grids() {
        let grid = Grid::new(34, 36);
        assert_eq!(grid.windows, [1024, 64, 128, 8]);
        let mut gathered = grid.shuffle.iter().map(|i| grid.order[*i as usize]);
        for y in (0..36).step_by(2) {
            for x in (0..34).step_by(2) {
                let i = y * 34 + x;
                assert_eq!(
                    gathered.by_ref().take(4).collect::<Vec<_>>(),
                    [i, i + 1, i + 34, i + 35]
                );
            }
        }
        assert!(gathered.next().is_none());
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    #[test]
    fn an_images_tokens_are_known_from_its_headers() {
        use image::{codecs::png::PngEncoder, ExtendedColorType, ImageEncoder};
        for (w, h) in [(56_u32, 84_u32), (30, 200)] {
            let mut png = Vec::new();
            PngEncoder::new(&mut png)
                .write_image(&vec![200; (w * h * 3) as usize], w, h, ExtendedColorType::Rgb8)
                .unwrap();
            let (_, columns, rows) = prepare(&png).unwrap();
            assert_eq!(Vision::tokens(&png).unwrap(), columns * rows / 4);
        }
        assert!(Vision::tokens(b"not an image").is_err());
    }

    #[test]
    fn invalid_images_fail_before_encoding() {
        assert!(prepare(b"not an image").is_err());
        let grid = Grid::new(2, 2);
        let rgb = [255, 0, 255].repeat(28 * 28);
        let patches = grid.patches(&rgb);
        assert_eq!(patches.len(), rgb.len());
        assert_eq!(patches[0], 1.0);
        assert_eq!(patches[PATCH * PATCH], -1.0);
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    #[test]
    #[ignore = "requires the external INT4 or BF16 Glimmer projector"]
    fn real_glimmer_projector() {
        use candle_core::quantized::GgmlDType;
        use image::{codecs::png::PngEncoder, ExtendedColorType, ImageEncoder};
        let path = std::env::var("GLIMMER_PROJECTOR").expect("set GLIMMER_PROJECTOR");
        let mut file = File::open(Path::new(&path), &Device::Cpu, true).unwrap();
        // Both projectors have BF16 adapters. Identify the tower by its attention weights.
        let dtype = file.content.tensor_infos["v.blk.0.attn_q.weight"].ggml_dtype;
        let tower = Vision::read(&mut file, &Device::Cpu).unwrap();
        // First 12 coordinates after input normalization. Measured with llama.cpp mtmd
        // on CPU (projector metadata alias "muse-glimmer", same tensor bytes). The two
        // rows of the non-square image distinguish height-fast and width-fast positions.
        let (reference, minimum_cosine) = match dtype {
            GgmlDType::Q4_1 => (
                [
                    [
                        0.12850, 1.52875, 0.38196, 0.31865, 0.60618, 0.15737, 1.62107, -0.29511, -1.41638, -0.18970,
                        2.24598, 0.55092,
                    ],
                    [
                        -0.21575, 0.36716, 0.98449, -1.60092, 0.96866, 0.60164, 0.74353, -0.51202, -0.74174, -0.05635,
                        1.69067, -0.49723,
                    ],
                    [
                        -0.75926, 0.13301, 0.56370, -0.60728, 0.59876, -0.29720, 0.04574, -0.01168, -0.98230, 0.15376,
                        1.54294, -1.48878,
                    ],
                ],
                0.95,
            ),
            GgmlDType::BF16 => (
                [
                    [
                        -0.02089, 1.68624, 0.19531, 0.47111, 0.44123, 0.18211, 1.61862, -0.25241, -1.47762, -0.15449,
                        2.16197, 0.64531,
                    ],
                    [
                        -0.43645, 0.62943, 1.30980, -1.43861, 1.11704, 0.60743, 0.68878, -0.07277, -1.05113, -0.10310,
                        1.75248, -0.60914,
                    ],
                    [
                        -0.62401, 0.20701, 0.24199, -0.11833, 0.44016, -0.17995, 0.35080, -0.11850, -2.00154, -0.03413,
                        2.06842, -1.30822,
                    ],
                ],
                0.99,
            ),
            other => panic!("no llama.cpp reference for Glimmer projector with {other:?} attention"),
        };
        for tiles in 1..=2 {
            let mut bytes = Vec::new();
            let width = 28 * tiles;
            let rgb: Vec<u8> = (0..(28 * width))
                .flat_map(|i| if i % width < 28 { [255, 0, 0] } else { [0, 0, 255] })
                .collect();
            PngEncoder::new(&mut bytes)
                .write_image(&rgb, width as u32, 28, ExtendedColorType::Rgb8)
                .unwrap();
            let out = tower.encode(&bytes).unwrap();
            assert_eq!(out.dims(), [tiles, OUTPUT]);
            for (i, row) in out.to_vec2::<f32>().unwrap().iter().enumerate() {
                let norm = row.iter().map(|x| x * x).sum::<f32>() / OUTPUT as f32;
                let expected = reference[tiles - 1 + i];
                let dot = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>();
                let actual = &row[..expected.len()];
                let cosine = dot(actual, &expected) / (dot(actual, actual) * dot(&expected, &expected)).sqrt();
                eprintln!("Glimmer {width}x28 row {i}, cosine {cosine}, mean square {norm}, first twelve {actual:?}");
                assert!((norm - 1.0).abs() < 0.02 && cosine > minimum_cosine);
            }
        }
    }
}
