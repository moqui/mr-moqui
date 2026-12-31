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

use candle_core::quantized::gguf_file::{self, Value};
use candle_core::quantized::{GgmlDType, QTensor};

use super::super::prepare::{prepare_rgb, ImageLimits};
use super::*;
use crate::ops::qwen4::test_util::{close, seq, tensor};
use crate::ops::qwen4::Layout;

const D: usize = 16;
const HEADS: usize = 2;
const FFN: usize = 12;
const WIDTH: usize = 5;
/// The position table's side.
const SIDE: usize = 3;
const BLOCKS: usize = 2;

/// Made-up weights by their names in an `mmproj`, each `(dims, values)`.
fn weights() -> Vec<(String, Vec<usize>, Vec<f32>)> {
    let mut out = Vec::new();
    let mut add = |name: &str, dims: &[usize], scale: f32| {
        let seed = out.len() as u64 + 1;
        let values = seq(dims.iter().product(), seed).iter().map(|v| v * scale).collect();
        out.push((name.to_string(), dims.to_vec(), values));
    };
    add("v.patch_embd.weight", &[D, 3, PATCH, PATCH], 0.05);
    add("v.patch_embd.weight.1", &[D, 3, PATCH, PATCH], 0.05);
    add("v.patch_embd.bias", &[D], 1.0);
    add("v.position_embd.weight", &[SIDE * SIDE, D], 1.0);
    for b in 0..BLOCKS {
        for (name, dims) in [
            ("ln1.weight", vec![D]),
            ("ln1.bias", vec![D]),
            ("attn_qkv.weight", vec![3 * D, D]),
            ("attn_qkv.bias", vec![3 * D]),
            ("attn_out.weight", vec![D, D]),
            ("attn_out.bias", vec![D]),
            ("ln2.weight", vec![D]),
            ("ln2.bias", vec![D]),
            ("ffn_up.weight", vec![FFN, D]),
            ("ffn_up.bias", vec![FFN]),
            ("ffn_down.weight", vec![D, FFN]),
            ("ffn_down.bias", vec![D]),
        ] {
            add(&format!("v.blk.{b}.{name}"), &dims, 0.5);
        }
    }
    add("v.post_ln.weight", &[D], 1.0);
    add("v.post_ln.bias", &[D], 1.0);
    add("mm.0.weight", &[4 * D, 4 * D], 0.3);
    add("mm.0.bias", &[4 * D], 0.3);
    add("mm.2.weight", &[WIDTH, 4 * D], 0.3);
    add("mm.2.bias", &[WIDTH], 0.3);
    out
}

/// An `mmproj` of [`weights`] in a file of its own, `change` made to its metadata first.
fn mmproj(name: &str, change: impl FnOnce(&mut Vec<(&str, Value)>)) -> PathBuf {
    let halves = || Value::Array(vec![Value::F32(0.5), Value::F32(0.4), Value::F32(0.25)]);
    let mut meta = vec![
        ("clip.projector_type", Value::String("qwen3vl_merger".into())),
        ("clip.vision.patch_size", Value::U32(16)),
        ("clip.vision.spatial_merge_size", Value::U32(2)),
        ("clip.vision.embedding_length", Value::U32(D as u32)),
        ("clip.vision.attention.head_count", Value::U32(HEADS as u32)),
        ("clip.vision.feed_forward_length", Value::U32(FFN as u32)),
        ("clip.vision.projection_dim", Value::U32(WIDTH as u32)),
        ("clip.vision.block_count", Value::U32(BLOCKS as u32)),
        ("clip.vision.attention.layer_norm_epsilon", Value::F32(1e-6)),
        ("clip.vision.image_mean", halves()),
        ("clip.vision.image_std", halves()),
        (
            "clip.vision.is_deepstack_layers",
            Value::Array(vec![Value::Bool(false); BLOCKS]),
        ),
    ];
    change(&mut meta);
    let cpu = candle_core::Device::Cpu;
    let tensors: Vec<(String, QTensor)> = weights()
        .into_iter()
        .map(|(name, dims, values)| {
            let t = candle_core::Tensor::from_vec(values, dims, &cpu).unwrap();
            (name, QTensor::quantize(&t, GgmlDType::F32).unwrap())
        })
        .collect();
    let meta: Vec<(&str, &Value)> = meta.iter().map(|(k, v)| (*k, v)).collect();
    let tensors: Vec<(&str, &QTensor)> = tensors.iter().map(|(n, t)| (n.as_str(), t)).collect();
    let path = std::env::temp_dir().join(format!("moqui-ml-vision-{}-{name}.gguf", std::process::id()));
    gguf_file::write(&mut File::create(&path).unwrap(), &meta, &tensors).unwrap();
    path
}

fn load(path: &Path) -> Result<Tower> {
    let tower = Tower::load(path, &TowerOptions::on(&Device::Cpu));
    std::fs::remove_file(path).unwrap();
    tower
}

/// The tower by its definition, a value at a time in f64, for `rows` by `cols` tokens of `rgb`.
fn by_hand(rgb: &[u8], rows: usize, cols: usize) -> Vec<f32> {
    type Rows = Vec<Vec<f64>>;
    let all = weights();
    let w = |name: &str| -> Vec<f64> {
        let found = all.iter().find(|(n, _, _)| n == name).unwrap();
        found.2.iter().map(|v| f64::from(*v)).collect()
    };
    let linear = |x: &Rows, name: &str| -> Rows {
        let (weight, bias) = (w(&format!("{name}.weight")), w(&format!("{name}.bias")));
        let dot = |row: &[f64], a: &[f64]| row.iter().zip(a).map(|(x, y)| x * y).sum::<f64>();
        let one = |row: &Vec<f64>| {
            weight
                .chunks(row.len())
                .zip(&bias)
                .map(|(a, b)| dot(row, a) + b)
                .collect()
        };
        x.iter().map(one).collect()
    };
    let norm = |x: &Rows, name: &str| -> Rows {
        let (weight, bias) = (w(&format!("{name}.weight")), w(&format!("{name}.bias")));
        let one = |row: &Vec<f64>| {
            let mean = row.iter().sum::<f64>() / row.len() as f64;
            let variance = row.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / row.len() as f64;
            let scaled = row.iter().map(|v| (v - mean) / (variance + 1e-6f32 as f64).sqrt());
            scaled
                .zip(weight.iter().zip(&bias))
                .map(|(v, (a, b))| v * a + b)
                .collect()
        };
        x.iter().map(one).collect()
    };
    let add = |x: &Rows, y: &Rows| -> Rows {
        x.iter()
            .zip(y)
            .map(|(a, b)| a.iter().zip(b).map(|(a, b)| a + b).collect())
            .collect()
    };

    // the patches in the order of their tokens
    let mut places = Vec::new();
    for token in 0..rows * cols {
        for (y, x) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
            places.push((token / cols * 2 + y, token % cols * 2 + x));
        }
    }
    let (first, second) = (w("v.patch_embd.weight"), w("v.patch_embd.weight.1"));
    let (bias, table) = (w("v.patch_embd.bias"), w("v.position_embd.weight"));
    let halves = [0.5, f64::from(0.4f32), 0.25];
    let embed = |&(row, col): &(usize, usize)| -> Vec<f64> {
        let value = |d: usize| {
            let mut sum = bias[d];
            for (c, half) in halves.iter().enumerate() {
                for y in 0..16 {
                    for x in 0..16 {
                        let at = ((row * 16 + y) * cols * 32 + col * 16 + x) * 3 + c;
                        let v = (f64::from(rgb[at]) / 255.0 - half) / half;
                        let k = ((d * 3 + c) * 16 + y) * 16 + x;
                        sum += v * first[k] + v * second[k];
                    }
                }
            }
            // the position table between its four nearest entries, the corners of the two grids together
            let across = |i: usize, n: usize| i as f64 * (SIDE - 1) as f64 / (n - 1) as f64;
            let (ty, tx) = (across(row, rows * 2), across(col, cols * 2));
            for y in 0..SIDE {
                for x in 0..SIDE {
                    let near = |a: f64, b: usize| (1.0 - (a - b as f64).abs()).max(0.0);
                    sum += near(ty, y) * near(tx, x) * table[(y * SIDE + x) * D + d];
                }
            }
            sum
        };
        (0..D).map(value).collect()
    };
    let mut x: Rows = places.iter().map(embed).collect();

    let head = D / HEADS;
    let pairs = head / 2;
    // a head's value `i` after rotation by its place: the first half of the pairs by the row, the second by the column
    let rotated = |v: &[f64], (row, col): (usize, usize)| -> Vec<f64> {
        let mut out = v.to_vec();
        for i in 0..pairs {
            let (at, j) = if i < pairs / 2 { (row, i) } else { (col, i - pairs / 2) };
            let angle = at as f64 / 10_000f64.powf(j as f64 / (pairs / 2) as f64);
            out[i] = v[i] * angle.cos() - v[i + pairs] * angle.sin();
            out[i + pairs] = v[i + pairs] * angle.cos() + v[i] * angle.sin();
        }
        out
    };
    for b in 0..BLOCKS {
        let qkv = linear(&norm(&x, &format!("v.blk.{b}.ln1")), &format!("v.blk.{b}.attn_qkv"));
        let mut attended = vec![vec![0.0; D]; x.len()];
        for h in 0..HEADS {
            let part = |i: usize, n: usize| qkv[i][n * D + h * head..n * D + (h + 1) * head].to_vec();
            for (i, out) in attended.iter_mut().enumerate() {
                let q = rotated(&part(i, 0), places[i]);
                let score = |j: usize| {
                    let k = rotated(&part(j, 1), places[j]);
                    (q.iter().zip(&k).map(|(a, b)| a * b).sum::<f64>() / (head as f64).sqrt()).exp()
                };
                let scores: Vec<f64> = (0..x.len()).map(score).collect();
                let sum: f64 = scores.iter().sum();
                for (j, s) in scores.iter().enumerate() {
                    for (o, v) in out[h * head..].iter_mut().zip(part(j, 2)) {
                        *o += s / sum * v;
                    }
                }
            }
        }
        x = add(&x, &linear(&attended, &format!("v.blk.{b}.attn_out")));
        let tanh =
            |v: &f64| 0.5 * v * (1.0 + ((2.0 / std::f64::consts::PI).sqrt() * (v + 0.044715 * v.powi(3))).tanh());
        let up = linear(&norm(&x, &format!("v.blk.{b}.ln2")), &format!("v.blk.{b}.ffn_up"));
        let up: Rows = up.iter().map(|row| row.iter().map(tanh).collect()).collect();
        x = add(&x, &linear(&up, &format!("v.blk.{b}.ffn_down")));
    }
    let joined: Rows = norm(&x, "v.post_ln").chunks(4).map(<[Vec<f64>]>::concat).collect();
    // the exact GELU, by the normal distribution's integral
    let normal = |v: f64| {
        let steps = 2000;
        let density = |t: f64| (-t * t / 2.0).exp() / (2.0 * std::f64::consts::PI).sqrt();
        let width = v / f64::from(steps);
        (0..steps)
            .map(|i| density((f64::from(i) + 0.5) * width) * width)
            .sum::<f64>()
            + 0.5
    };
    let inner: Rows = linear(&joined, "mm.0")
        .iter()
        .map(|row| row.iter().map(|v| v * normal(*v)).collect())
        .collect();
    linear(&inner, "mm.2").concat().iter().map(|v| *v as f32).collect()
}

fn noise(rows: usize, cols: usize) -> Vec<u8> {
    let values = seq(rows * cols * TOKEN_SIDE * TOKEN_SIDE * 3, 99);
    values.iter().map(|v| ((v + 1.0) * 127.5) as u8).collect()
}

#[test]
fn the_tower_is_its_definition() {
    let tower = load(&mmproj("definition", |_| ())).unwrap();
    // wider than high, and larger than the table, so that rows and columns cannot change places unseen
    let (rows, cols) = (2, 5);
    let rgb = noise(rows, cols);
    let image = prepare_rgb(
        rgb.clone(),
        cols * TOKEN_SIDE,
        rows * TOKEN_SIDE,
        &ImageLimits::default(),
    )
    .unwrap();
    let mut seen = Vec::new();
    let encoded = tower
        .encode_watched(&image, &mut |part, t| {
            seen.push((part.to_string(), t.dims().to_vec()));
            Ok(())
        })
        .unwrap();
    let grid = Layout::Grid(rows, cols);
    assert_eq!((encoded.layout, encoded.embeds.dims()), (grid, &[10, WIDTH][..]));
    assert_eq!(encoded.hash, tower.hash(&image));
    close(
        &encoded.embeds.flatten(0, 1).unwrap().to_vec1::<f32>().unwrap(),
        &by_hand(&rgb, rows, cols),
        2e-5,
    );
    let parts: Vec<&str> = seen.iter().map(|(part, _)| part.as_str()).collect();
    assert_eq!(
        parts,
        [
            "pixels",
            "patch",
            "positioned",
            "block.0",
            "block.1",
            "post_norm",
            "output"
        ]
    );

    // a caller that gave up stops it
    let stopped = tower.encode_watched(&image, &mut |part, _| match part {
        "block.0" => Err(Error::invalid(OP, "stopped")),
        "block.1" => panic!("it went on"),
        _ => Ok(()),
    });
    assert!(stopped.unwrap_err().to_string().contains("stopped"));
}

#[test]
fn a_file_that_is_not_the_tower_is_refused() {
    let refused = |name: &str, key: &'static str, value: Value| {
        let path = mmproj(name, |meta| {
            meta.retain(|(k, _)| *k != key);
            meta.push((key, value));
        });
        load(&path).unwrap_err().to_string()
    };
    let deep = Value::Array(vec![Value::Bool(false), Value::Bool(true)]);
    assert!(refused("kind", "clip.projector_type", Value::String("mlp".into())).contains("its projector is 'mlp'"));
    assert!(refused("deep", "clip.vision.is_deepstack_layers", deep).contains("deepstack"));
    assert!(refused("patch", "clip.vision.patch_size", Value::U32(14)).contains("patches of 14"));
    assert!(refused("heads", "clip.vision.attention.head_count", Value::U32(0)).contains("0 heads"));
    assert!(refused("ffn", "clip.vision.feed_forward_length", Value::U32(13)).contains("not [13, 16]"));
    let three = |v: f32| Value::Array(vec![Value::F32(0.5), Value::F32(v), Value::F32(0.5)]);
    assert!(refused("std", "clip.vision.image_std", three(0.0)).contains("cannot be normalized"));
    assert!(refused("mean", "clip.vision.image_mean", three(f32::NAN)).contains("cannot be normalized"));
    assert!(refused("eps", "clip.vision.attention.layer_norm_epsilon", Value::F32(f32::NAN)).contains("epsilon"));
    assert!(refused("blocks", "clip.vision.block_count", Value::U32(3)).contains("v.blk.2"));
}

/// A model's body given by mistake names itself in the error, and is refused before all of it is read for its hash.
#[test]
fn a_body_is_not_a_tower() {
    let path = mmproj("body", |meta| meta.clear());
    let name = path.display().to_string();
    let error = load(&path).unwrap_err().to_string();
    assert!(error.contains(&name) && error.contains("not a vision tower"), "{error}");
}

#[test]
fn another_models_tower_is_refused() {
    let named = |name: &str| {
        load(&mmproj("named", |m| {
            m.push(("general.name", Value::String(name.into())))
        }))
        .unwrap()
    };
    let body = |names: &[&str], width: usize| Body {
        path: "/models/body.gguf".into(),
        names: names.iter().map(|n| n.to_string()).collect(),
        width,
    };
    let tower = named("Qwen4-35B-A3B");
    for names in [
        &["Qwen4-35B-A3B"][..],
        &["Qwen4 35B A3B GSQ-RCO"],
        &["Tuned", "Qwen4 35B A3B"],
        &[],
    ] {
        tower.check_body(&body(names, WIDTH)).unwrap();
    }
    let other = named("Qwen3.6-35B-A3B");
    let error = other
        .check_body(&body(&["Qwen4-35B-A3B"], WIDTH))
        .unwrap_err()
        .to_string();
    assert!(
        error.contains(&other.path.display().to_string()) && error.contains("/models/body.gguf"),
        "{error}"
    );
    assert!(
        error.contains("of Qwen3.6-35B-A3B (5 wide), not of the model"),
        "{error}"
    );
    // and from the file's header alone
    let file = mmproj("header", |m| {
        m.push(("general.name", Value::String("Qwen3.6-35B-A3B".into())))
    });
    Tower::check_file(&file, &body(&["Qwen3.6-35B-A3B"], WIDTH)).unwrap();
    assert!(Tower::check_file(&file, &body(&["Qwen4-35B-A3B"], WIDTH)).is_err());
    assert!(
        tower.check_body(&body(&["Qwen4-35B-A3B"], WIDTH + 1)).is_err(),
        "another width"
    );
}

/// A weight that is not a number is in no metadata, so the output says it.
#[test]
fn an_output_that_is_not_numbers_is_an_error() {
    let mut tower = load(&mmproj("nan", |_| ())).unwrap();
    let image = prepare_rgb(
        noise(2, 2),
        2 * TOKEN_SIDE,
        2 * TOKEN_SIDE,
        &ImageLimits {
            min_tokens: 1,
            ..Default::default()
        },
    );
    let image = image.unwrap();
    assert!(tower.encode(&image).is_ok());
    let mut values = vec![0.5; D];
    values[3] = f32::NAN;
    tower.blocks[1].norm2.bias = tensor(&values, &[D]);
    assert!(tower.encode(&image).unwrap_err().to_string().contains("not numbers"));
}

/// The weights of the CPU's f32 tower held at f16, which is how a GPU has them, give nearly the same.
#[test]
fn a_tower_at_f16_is_nearly_the_one_at_f32() {
    let at = |name: &str, dtype: DType| {
        let path = mmproj(name, |_| ());
        let options = TowerOptions {
            device: Device::Cpu,
            dtype: Some(dtype),
        };
        let tower = Tower::load(&path, &options);
        std::fs::remove_file(&path).unwrap();
        tower.unwrap()
    };
    let (wide, half) = (at("wide", DType::F32), at("half", DType::F16));
    let image = prepare_rgb(noise(2, 5), 5 * TOKEN_SIDE, 2 * TOKEN_SIDE, &ImageLimits::default()).unwrap();
    let of = |t: &Tower| {
        t.encode(&image)
            .unwrap()
            .embeds
            .flatten(0, 1)
            .unwrap()
            .to_vec1::<f32>()
            .unwrap()
    };
    close(&of(&half), &of(&wide), 4e-3);
    assert!(half.bytes() < wide.bytes());
    assert_ne!(half.hash(&image), wide.hash(&image));
}

/// Metal needs f32 attention even with half-size weights, within the score budget of the loaded tower.
#[test]
fn metal_attention_keeps_precision_within_the_score_budget() {
    for held in [DType::F16, DType::F32] {
        let (work, count) = attention_layout(held, true);
        assert_eq!(work, DType::F32);
        assert_eq!(count * work.size_in_bytes(), SCORES * held.size_in_bytes());
        assert_eq!(attention_layout(held, false), (held, SCORES));
    }
}

/// However the queries are divided, the attention is that of all of them at once.
#[test]
fn attention_in_steps_is_attention() {
    let n = 150;
    let of = |seed: u64| tensor(&seq(HEADS * n * 8, seed), &[1, HEADS, n, 8]);
    let (q, k, v) = (of(1), of(2), of(3));
    let flat = |t: Tensor| t.flatten(0, 3).unwrap().to_vec1::<f32>().unwrap();
    let whole = flat(attend(&q, &k, &v).unwrap());
    close(&flat(attend_on_cpu(&q, &k, &v).unwrap()), &whole, 1e-6);
    close(
        &flat(attend_in_steps(&q, &k, &v, HEADS * n * 40).unwrap()),
        &whole,
        1e-6,
    );
    close(&flat(attend_in_steps(&q, &k, &v, 1).unwrap()), &whole, 1e-6);
}
