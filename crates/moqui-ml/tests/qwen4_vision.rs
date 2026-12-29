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

//! Qwen4's vision tower on the real `mmproj` file against llama.cpp's (plans/archive/Qwen4-Local.md, Vision), opt-in since the
//! file is 1.8 GB: `cargo test -p moqui-ml --release --test qwen4_vision -- --ignored --nocapture`, with
//! `--features cuda` for CUDA or `--features metal,accelerate` with `MOQUI_QWEN4_VISION_DEVICES=metal` on a Mac.
//! `MOQUI_QWEN4_MMPROJ` names the file.
//!
//! `testdata/qwen4/vision_small.*` is an image and llama.cpp's recording of it, what `agrees_with_llama_cpp` checks;
//! `testdata/gen/qwen4_vision.*` make it, and larger ones for `trace_against_llama_cpp`: every part against the recording
//! in `MOQUI_QWEN4_VISION_REC` of the image `MOQUI_QWEN4_VISION_IMAGE`.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use moqui_ml::ops::qwen4::vision::prepare::target_grid;
use moqui_ml::ops::qwen4::vision::{prepare, prepare_rgb, Body, ImageLimits, Prepared, Tower, TowerOptions};
use moqui_ml::tensor::{DType, Device, Tensor};
use moqui_ml::weights::{load, LoadOptions};

fn mmproj() -> PathBuf {
    let default = "/mnt/bigdisk/models/unsloth/Qwen4-35B-A3B-GGUF/mmproj-F32.gguf";
    std::env::var("MOQUI_QWEN4_MMPROJ").map_or_else(|_| default.into(), PathBuf::from)
}

/// The devices to test: the CPU, and in a CUDA build the GPU `MOQUI_QWEN4_CUDA` (0).
fn devices() -> Vec<Device> {
    let names = std::env::var("MOQUI_QWEN4_VISION_DEVICES").unwrap_or_else(|_| {
        let gpu = std::env::var("MOQUI_QWEN4_CUDA").unwrap_or("0".into());
        if cfg!(feature = "cuda") {
            format!("cpu,cuda:{gpu}")
        } else {
            "cpu".into()
        }
    });
    let open = |n: &str| moqui_ml::device::device(moqui_ml::device::DeviceKind::parse(n).unwrap()).unwrap();
    names.split(',').map(open).collect()
}

/// Each device at each dtype (`MOQUI_QWEN4_VISION_DTYPES`, else f32 on the CPU and both on a GPU).
fn towers() -> impl Iterator<Item = (String, Tower)> {
    let each = devices().into_iter().flat_map(|device| {
        let dtypes = match std::env::var("MOQUI_QWEN4_VISION_DTYPES").as_deref() {
            Ok("f16") => vec![DType::F16],
            Ok("f32") => vec![DType::F32],
            _ if device.is_cpu() => vec![DType::F32],
            _ => vec![DType::F32, DType::F16],
        };
        dtypes.into_iter().map(move |dtype| (device.clone(), dtype))
    });
    each.map(|(device, dtype)| {
        let name = format!("{} {}", moqui_ml::device::device_name(&device), dtype.as_str());
        let dtype = Some(dtype);
        let start = Instant::now();
        let tower = Tower::load(
            &mmproj(),
            &TowerOptions {
                device: device.clone(),
                dtype,
            },
        )
        .unwrap();
        device.synchronize().unwrap();
        println!(
            "{name}: loaded {:.2} GiB in {:.2?}",
            tower.bytes() as f64 / (1u64 << 30) as f64,
            start.elapsed()
        );
        (name, tower)
    })
}

fn floats(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect()
}

fn host(t: &Tensor) -> Vec<f32> {
    let t = t.to_dtype(DType::F32).unwrap().to_device(&Device::Cpu).unwrap();
    t.flatten(0, 1).unwrap().to_vec1().unwrap()
}

/// How `got` differs from `want`, both rows of `d`.
struct Difference {
    /// The largest difference of a value, and the largest value.
    most: f32,
    largest: f32,
    /// The root of the mean square of the differences over that of the values.
    relative: f64,
    /// The lowest cosine of a row with its reference.
    cosine: f64,
}

impl std::fmt::Display for Difference {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Difference {
            most,
            largest,
            relative,
            cosine,
        } = self;
        write!(
            f,
            "largest difference {most:.2e} of {largest:.1}, relative {relative:.1e}, least cosine {cosine:.7}"
        )
    }
}

fn difference(got: &[f32], want: &[f32], d: usize) -> Difference {
    assert_eq!(got.len(), want.len());
    let pairs = || got.iter().zip(want);
    let dot = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(x, y)| f64::from(*x) * f64::from(*y)).sum::<f64>();
    let cosine = |(a, b): (&[f32], &[f32])| dot(a, b) / (dot(a, a) * dot(b, b)).sqrt();
    let square: f64 = pairs().map(|(g, w)| f64::from(g - w).powi(2)).sum();
    Difference {
        most: pairs().map(|(g, w)| (g - w).abs()).fold(0.0, f32::max),
        largest: want.iter().fold(0.0, |m, w| m.max(w.abs())),
        relative: (square / dot(want, want)).sqrt(),
        cosine: got
            .chunks(d)
            .zip(want.chunks(d))
            .map(cosine)
            .fold(f64::INFINITY, f64::min),
    }
}

/// llama.cpp's input, planes of a whole image, as our rows of patches in the order of their tokens.
fn patched(planes: &[f32], image: &Prepared) -> Vec<f32> {
    let (width, height, _) = image.rgb();
    let mut out = Vec::with_capacity(planes.len());
    for at in 0..width * height / 256 {
        let (token, part) = (at / 4, at % 4);
        let x0 = (token % (width / 32) * 2 + part % 2) * 16;
        let y0 = (token / (width / 32) * 2 + part / 2) * 16;
        for c in 0..3 {
            for y in y0..y0 + 16 {
                let row = (c * height + y) * width;
                out.extend_from_slice(&planes[row + x0..row + x0 + 16]);
            }
        }
    }
    out
}

/// Every part of the tower on one small image. The pixels are llama.cpp's to the bit. At f32 ours is the published
/// arithmetic to 1e-5 (the generator's `exact`), so the differences there are the recording's own: it rounds the pixels
/// to f16 for the patches, and its merger has the tanh GELU where the model's is exact, which is most of the output's.
#[test]
#[ignore = "needs the mmproj file"]
fn agrees_with_llama_cpp() {
    let testdata = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/qwen4");
    let image = std::fs::read(testdata.join("vision_small.png")).unwrap();
    let image = prepare(&image, &ImageLimits::default()).unwrap();
    assert_eq!(image.grid(), (4, 6));
    let recorded = load(&[testdata.join("vision_small.safetensors")], &LoadOptions::default()).unwrap();
    for (name, tower) in towers() {
        let wide = tower.dtype == DType::F32;
        tower
            .encode_watched(&image, &mut |part, t| {
                if !recorded.has(part) {
                    return Ok(());
                }
                let (d, got) = (t.dim(1).unwrap(), host(t));
                // three rows are recorded of each part but the output
                let got = match part {
                    "output" => got,
                    _ => [0, 37, 95]
                        .iter()
                        .flat_map(|r| &got[r * d..(r + 1) * d])
                        .copied()
                        .collect(),
                };
                let found = difference(&got, &host(&recorded.get(part).unwrap()), d);
                println!("{name} {part:<10} {found}");
                let (relative, cosine) = match part {
                    "pixels" => (0.0, 1.0 - 1e-12),
                    "output" => (8e-3, 0.9998),
                    _ if wide => (6e-3, 0.9998),
                    _ => (8e-3, 0.9998),
                };
                assert!(
                    found.relative <= relative && found.cosine >= cosine,
                    "{name} {part}: {found}"
                );
                Ok(())
            })
            .unwrap();
    }
}

/// Our sizes against llama.cpp's for many images: `MOQUI_QWEN4_VISION_SIZES` is a file of lines with a width, a height,
/// and the rows and columns of its tokens.
#[test]
#[ignore = "needs a file of llama.cpp's sizes"]
fn sizes_against_llama_cpp() {
    let file = std::fs::read_to_string(std::env::var("MOQUI_QWEN4_VISION_SIZES").unwrap()).unwrap();
    let mut compared = 0;
    for line in file.lines() {
        let n: Vec<usize> = line.split_whitespace().filter_map(|v| v.parse().ok()).collect();
        let [width, height, rows, cols] = n[..] else {
            panic!("{line}")
        };
        let ours = target_grid(width, height, &ImageLimits::default());
        assert!(
            ours == (rows, cols) || rows * cols > 2116,
            "{width} by {height}: {ours:?}, not {rows} by {cols}"
        );
        compared += usize::from(ours == (rows, cols));
    }
    println!("{compared} sizes agree of {}", file.lines().count());
}

#[test]
#[ignore = "needs the mmproj file and a recording of llama.cpp's tower"]
fn trace_against_llama_cpp() {
    let rec = PathBuf::from(std::env::var("MOQUI_QWEN4_VISION_REC").expect("MOQUI_QWEN4_VISION_REC"));
    let image = std::fs::read(std::env::var("MOQUI_QWEN4_VISION_IMAGE").expect("MOQUI_QWEN4_VISION_IMAGE")).unwrap();
    let image = prepare(&image, &ImageLimits::default()).unwrap();
    let recorded = |part: &str| -> Option<Vec<f32>> {
        let name = match part.split_once('.') {
            Some((_, n)) => format!("layer_out-{n}"),
            None => match part {
                "pixels" => "inp_raw",
                "patch" => "patch_bias",
                "positioned" => "inp_pos_emb",
                "post_norm" => "norm_b-27",
                other => other,
            }
            .to_string(),
        };
        std::fs::read(rec.join(format!("{name}.f32"))).ok().map(|b| floats(&b))
    };
    for (name, tower) in towers() {
        tower
            .encode_watched(&image, &mut |part, t| {
                let exact = std::fs::read(rec.join(format!("exact_{part}.f32")))
                    .ok()
                    .map(|b| floats(&b));
                for (from, want) in [("llama.cpp", recorded(part)), ("exact", exact)] {
                    let Some(want) = want else { continue };
                    let want = if part == "pixels" { patched(&want, &image) } else { want };
                    let found = difference(&host(t), &want, t.dim(1).unwrap());
                    println!("{name} {part:<10} from {from:<9} {found}");
                }
                Ok(())
            })
            .unwrap();
    }
}

/// The memory this process has in use: a GPU's, by its driver, or its own.
fn used(device: &Device) -> u64 {
    if device.is_cpu() {
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        let rss = status.lines().find_map(|l| l.strip_prefix("VmRSS:")).unwrap();
        return rss.split_whitespace().next().unwrap().parse::<u64>().unwrap() << 10;
    }
    let memory = moqui_ml::device::gpu_memory(device).unwrap();
    memory.total_bytes.unwrap() - memory.available_bytes.unwrap()
}

/// What `run` gives, and the most memory it had in use beyond what was before it, looked at every half a millisecond.
fn peak<R>(device: &Device, run: impl FnOnce() -> R) -> (R, f64) {
    device.synchronize().unwrap();
    let before = used(device);
    let done = AtomicBool::new(false);
    std::thread::scope(|s| {
        let watcher = s.spawn(|| {
            let mut most = before;
            while !done.load(Ordering::Relaxed) {
                most = most.max(used(device));
                std::thread::sleep(Duration::from_micros(500));
            }
            most
        });
        let out = run();
        done.store(true, Ordering::Relaxed);
        (out, (watcher.join().unwrap() - before) as f64 / (1 << 20) as f64)
    })
}

/// The time and the memory of each step for `MOQUI_QWEN4_VISION_IMAGES` (files, by commas), at
/// `MOQUI_QWEN4_VISION_MAX_TOKENS`.
#[test]
#[ignore = "needs the mmproj file; prints timings"]
fn time_and_memory() {
    let files = std::env::var("MOQUI_QWEN4_VISION_IMAGES").expect("MOQUI_QWEN4_VISION_IMAGES");
    let mut limits = ImageLimits::default();
    if let Ok(most) = std::env::var("MOQUI_QWEN4_VISION_MAX_TOKENS") {
        limits.max_tokens = most.parse().unwrap();
    }
    for (name, tower) in towers() {
        for file in files.split(',') {
            let bytes = std::fs::read(file).unwrap();
            let start = Instant::now();
            let image = prepare(&bytes, &limits).unwrap();
            let prepared = start.elapsed();
            let runs = if tower.device.is_cpu() { 2 } else { 5 };
            let run = || {
                let start = Instant::now();
                let out = tower.encode(&image).unwrap();
                tower.device.synchronize().unwrap();
                (start.elapsed(), out)
            };
            let first = run().0;
            let best = (1..runs).map(|_| run().0).min().unwrap();
            let (_, most) = peak(&tower.device, run);
            let (rows, cols) = image.grid();
            println!(
                "{name} {file}: {rows} by {cols} tokens, prepared in {prepared:.1?}, encoded in {best:.1?} (first \
                 {first:.1?}), {most:.0} MiB beyond the weights"
            );
        }
        load_again(name, tower);
    }
}

/// Which of the bodies `MOQUI_QWEN4_BODIES` the tower goes with, and how soon each is refused as a tower itself.
#[test]
#[ignore = "needs the mmproj file and models' bodies"]
fn goes_with_its_body() {
    let tower = Tower::load(&mmproj(), &TowerOptions::on(&Device::Cpu)).unwrap();
    for file in std::env::var("MOQUI_QWEN4_BODIES")
        .expect("MOQUI_QWEN4_BODIES")
        .split(',')
    {
        let found = tower.check_body(&Body::read(file.as_ref()).unwrap());
        println!(
            "{file}: {}",
            found.map_or_else(|e| e.to_string(), |()| "its own".to_string())
        );
        let start = Instant::now();
        let error = Tower::load(file.as_ref(), &TowerOptions::on(&Device::Cpu)).unwrap_err();
        println!("  as a tower, after {:.1?}: {error}", start.elapsed());
    }
}

/// How near a GPU's tower with f16 weights is to the one at f32 (which is the published arithmetic to
/// 1e-5) over the tokens of `MOQUI_QWEN4_VISION_IMAGES`: pages of small text are the hard ones.
#[test]
#[ignore = "needs the mmproj file, a GPU and images"]
fn f16_is_near_f32() {
    let files = std::env::var("MOQUI_QWEN4_VISION_IMAGES").expect("MOQUI_QWEN4_VISION_IMAGES");
    let device = devices().into_iter().find(|d| !d.is_cpu()).expect("a GPU");
    let load = |dtype| {
        Tower::load(
            &mmproj(),
            &TowerOptions {
                device: device.clone(),
                dtype: Some(dtype),
            },
        )
        .unwrap()
    };
    let (wide, half) = (load(DType::F32), load(DType::F16));
    let (mut cosines, mut relative) = (Vec::new(), Vec::new());
    for file in files.split(',') {
        let image = prepare(&std::fs::read(file).unwrap(), &ImageLimits::default()).unwrap();
        let (got, want) = (
            host(&half.encode(&image).unwrap().embeds),
            host(&wide.encode(&image).unwrap().embeds),
        );
        let tokens = got.chunks(2048).zip(want.chunks(2048)).enumerate();
        cosines.extend(tokens.map(|(i, (g, w))| (difference(g, w, 2048).cosine, i, file)));
        relative.push(difference(&got, &want, 2048).relative);
    }
    cosines.sort_by(|a, b| a.0.total_cmp(&b.0));
    relative.sort_by(f64::total_cmp);
    let below = |c: f64| cosines.iter().filter(|v| v.0 < c).count();
    println!(
        "{} tokens of {} images: cosine below 0.99 {}, below 0.999 {}; relative {:.1e} to {:.1e}, median {:.1e}; least {:?}",
        cosines.len(),
        relative.len(),
        below(0.99),
        below(0.999),
        relative[0],
        relative[relative.len() - 1],
        relative[relative.len() / 2],
        &cosines[..3]
    );
    assert!(
        below(0.999) * 1000 <= cosines.len(),
        "more than one token in a thousand is far off"
    );
}

/// The least a GPU must have free for an image of so many tokens to be encoded, found by filling the GPU up to less and
/// less, and that [`Tower::room`] asks for more than that.
#[test]
#[ignore = "needs the mmproj file and a GPU with nothing else on it"]
fn room_is_enough() {
    let device = devices().into_iter().find(|d| !d.is_cpu()).expect("a GPU");
    let dtype = std::env::var("MOQUI_QWEN4_VISION_DTYPES")
        .is_ok_and(|v| v == "f32")
        .then_some(DType::F32);
    let tower = Tower::load(
        &mmproj(),
        &TowerOptions {
            device: device.clone(),
            dtype,
        },
    )
    .unwrap();
    for (width, height) in [
        (640, 480),
        (1280, 800),
        (1920, 1080),
        (1472, 1472),
        (2048, 1472),
        (2048, 2048),
    ] {
        let limits = ImageLimits {
            max_tokens: 4096,
            ..ImageLimits::default()
        };
        let image = prepare_rgb(vec![77; width * height * 3], width, height, &limits).unwrap();
        // what other sizes made the device keep is in use from here on
        tower.encode(&image).unwrap();
        let works = |mib: u64| {
            let mut ballast = Vec::new();
            loop {
                device.synchronize().unwrap();
                let free = moqui_ml::device::gpu_memory(&device).unwrap().available_bytes.unwrap() >> 20;
                let more = free.saturating_sub(mib).min(1024) as usize;
                let Some(Ok(more)) = (more >= 2).then(|| Tensor::zeros((more, 1 << 18), DType::F32, &device)) else {
                    break;
                };
                ballast.push(more);
            }
            tower.encode(&image).is_ok()
        };
        let (mut fails, mut enough) = (0, 2048);
        assert!(works(enough));
        while enough - fails > 8 {
            let middle = (fails + enough) / 2;
            if works(middle) {
                enough = middle;
            } else {
                fails = middle;
            }
        }
        let room = tower.room(image.tokens()) >> 20;
        println!(
            "{} tokens: {enough} MiB free is enough, room says {room}",
            image.tokens()
        );
        assert!(room > enough);
    }
}

/// What letting the tower go costs: its load again, its file in the page cache and its SHA-256 known, or only its copy
/// from the host's memory to the GPU.
fn load_again(name: String, tower: Tower) {
    let (device, dtype) = (tower.device.clone(), Some(tower.dtype));
    let bytes = tower.bytes();
    drop(tower);
    let options = TowerOptions {
        device: device.clone(),
        dtype,
    };
    let start = Instant::now();
    let (again, most) = peak(&device, || Tower::load(&mmproj(), &options).unwrap());
    device.synchronize().unwrap();
    println!("{name}: loaded again in {:.0?}, {most:.0} MiB at most", start.elapsed());
    drop(again);
    if !device.is_cpu() {
        let piece = |_| Tensor::ones((4096, 4096), DType::F32, &Device::Cpu).unwrap();
        let host: Vec<Tensor> = (0..bytes >> 26).map(piece).collect();
        let start = Instant::now();
        let there: Vec<Tensor> = host.iter().map(|t| t.to_device(&device).unwrap()).collect();
        device.synchronize().unwrap();
        println!(
            "{name}: {} MiB copied from the host in {:.0?}",
            host.len() * 64,
            start.elapsed()
        );
        drop(there);
    }
}
