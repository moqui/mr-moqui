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

//! Qwen4's decoder with images against llama.cpp's, on the real files (opt-in, 36 GB; plans/archive/Assist-Upgrades.md part F):
//! `MOQUI_QWEN4_GGUF=<dir> cargo test -p moqui-ml --release --features cuda --test qwen4_images -- --ignored --nocapture`.
//! The image's embeddings are llama.cpp's, so this checks the decoder alone.
//!
//! `testdata/qwen4/image_small.{json,f16}` is a recording of a 320 by 224 picture of three lines of text: the prompt,
//! the embeddings, some layers' outputs, the first step's best tokens and the greedy answer.
//! `MOQUI_QWEN4_IMAGES=<dir>` names a whole recording in its place (`testdata/gen/qwen4_images.cpp` makes both).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use moqui_ml::ops::qwen4::vision::{EncodedImage, ImageSpan};
use moqui_ml::ops::qwen4::{Context, HeldImage, Images, Placement, PlacementConfig, Qwen4};
use moqui_ml::ops::SampleOptions;
use moqui_ml::tensor::{DType, Device, Tensor};

const IMAGE: u32 = 248056;

struct Recording {
    tokens: Vec<u32>,
    images: Vec<ImageSpan>,
    /// Each token's position: time, row, column.
    positions: Vec<[usize; 3]>,
    /// Some layers' outputs: the layer, and the first values of every token's.
    layers: Vec<(usize, Vec<Vec<f32>>)>,
    /// The five best tokens and their log probabilities at each step of the greedy answer.
    steps: Vec<Vec<(u32, f32)>>,
    generated: Vec<u32>,
}

fn testdata() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/qwen4")
}

fn floats(bytes: &[u8]) -> Vec<f32> {
    bytes.as_chunks().0.iter().map(|b| f32::from_le_bytes(*b)).collect()
}

impl Recording {
    /// The whole recording `MOQUI_QWEN4_IMAGES` names, else the committed one.
    fn read() -> Recording {
        match std::env::var_os("MOQUI_QWEN4_IMAGES") {
            Some(dir) => Self::whole(Path::new(&dir)),
            None => Self::committed(),
        }
    }

    fn committed() -> Recording {
        let json = read_json(&testdata().join("image_small.json"));
        let halves = std::fs::read(testdata().join("image_small.f16")).unwrap();
        let (f16, cpu) = (candle_core::DType::F16, candle_core::Device::Cpu);
        let values = candle_core::Tensor::from_raw_buffer(&halves, f16, &[halves.len() / 2], &cpu)
            .and_then(|t| t.to_dtype(candle_core::DType::F32)?.to_vec1())
            .unwrap();
        let mut recording = Self::of(&json, vec![values]);
        recording.layers = json["layers"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(layer, rows)| (layer.parse().unwrap(), serde_json::from_value(rows.clone()).unwrap()))
            .collect();
        recording
    }

    fn whole(dir: &Path) -> Recording {
        let json = read_json(&dir.join("meta.json"));
        let images = (0..)
            .map_while(|n| std::fs::read(dir.join(format!("image{n}.f32"))).ok())
            .map(|b| floats(&b))
            .collect();
        let mut recording = Self::of(&json, images);
        let t = recording.tokens.len();
        for layer in 0..40 {
            if let Ok(b) = std::fs::read(dir.join(format!("l_last-{layer}.f32"))) {
                let v = floats(&b);
                if v.len().is_multiple_of(t) {
                    let rows = v.chunks_exact(v.len() / t).map(<[f32]>::to_vec).collect();
                    recording.layers.push((layer, rows));
                }
            }
        }
        recording
    }

    fn of(json: &serde_json::Value, mut embeds: Vec<Vec<f32>>) -> Recording {
        let (mut tokens, mut images, mut positions) = (Vec::new(), Vec::new(), Vec::new());
        for chunk in json["chunks"].as_array().unwrap() {
            if let Some(text) = chunk["tokens"].as_array() {
                let first = chunk["pos"].as_u64().unwrap() as usize;
                positions.extend((first..first + text.len()).map(|p| [p; 3]));
                tokens.extend(text.iter().map(|t| t.as_u64().unwrap() as u32));
                continue;
            }
            let n = images.len();
            let grid = (
                chunk["rows"].as_u64().unwrap() as usize,
                chunk["cols"].as_u64().unwrap() as usize,
            );
            let values = std::mem::take(&mut embeds[n]);
            let rows = grid.0 * grid.1;
            let d = values.len() / rows;
            let embeds = Tensor::from_vec(values, (rows, d), &Device::Cpu).unwrap();
            images.push(ImageSpan {
                start: tokens.len(),
                image: Arc::new(EncodedImage::new([n as u8 + 1; 32], grid, embeds).unwrap()),
            });
            tokens.extend(std::iter::repeat_n(IMAGE, rows));
            positions.extend(serde_json::from_value::<Vec<[usize; 3]>>(chunk["thw"].clone()).unwrap());
        }
        Recording {
            tokens,
            images,
            positions,
            layers: Vec::new(),
            steps: serde_json::from_value(json["steps"].clone()).unwrap(),
            generated: serde_json::from_value(json["generated"].clone()).unwrap(),
        }
    }
}

fn read_json(path: &Path) -> serde_json::Value {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap()
}

/// Every token's position as llama.cpp gives it, the question's after the image too (no model needed).
#[test]
fn positions_are_llama_cpps() {
    let recording = Recording::read();
    let mut images = Images::default();
    for span in &recording.images {
        images.push(HeldImage::from(span)).unwrap();
    }
    let ours: Vec<[usize; 3]> = (0..recording.tokens.len()).map(|place| images.at(place)).collect();
    assert_eq!(ours, recording.positions);
}

/// The model by its own plan, over two CUDA GPUs or the device of `MOQUI_QWEN4_DEVICE`.
fn load() -> Qwen4 {
    let dir = std::env::var("MOQUI_QWEN4_GGUF").unwrap_or("/mnt/bigdisk/models/unsloth/Qwen4-35B-A3B-GGUF".into());
    let shard = |n| Path::new(&dir).join(format!("Qwen4-35B-A3B-UD-Q4_K_XL-0000{n}-of-00002.gguf"));
    let device =
        std::env::var("MOQUI_QWEN4_DEVICE").unwrap_or(if cfg!(feature = "cuda") { "cuda:0" } else { "cpu" }.into());
    if device == "cpu" {
        return Qwen4::load_on(
            &shard(1),
            Some(&shard(2)),
            &Placement {
                mtp: true,
                ..Placement::cpu()
            },
        )
        .unwrap();
    }
    let config = PlacementConfig {
        second_device: device.starts_with("cuda").then(|| "cuda:1".to_string()),
        device,
        context: 8192,
        contexts: Some(2),
        mtp: true,
        reserve_others: 0,
        ..PlacementConfig::default()
    };
    let (model, plan) = Qwen4::load_with(&shard(1), Some(&shard(2)), &config, true).unwrap();
    println!("{}", plan.describe());
    model
}

fn log_softmax(logits: &[f32]) -> Vec<f32> {
    let max = logits.iter().cloned().fold(f32::MIN, f32::max);
    let sum: f64 = logits.iter().map(|l| ((l - max) as f64).exp()).sum();
    logits.iter().map(|l| l - max - sum.ln() as f32).collect()
}

fn greedy() -> SampleOptions {
    SampleOptions {
        temperature: 0.0,
        ..SampleOptions::default()
    }
}

/// The greedy answer of `context` after its prompt, to an end of turn or `n` tokens.
fn answer(model: &Qwen4, context: &mut Context, n: usize, drafts: usize) -> Vec<u32> {
    let mut out: Vec<u32> = Vec::new();
    while out.len() < n {
        out.extend(context.step(model, &greedy(), drafts).unwrap());
        if let Some(end) = out
            .iter()
            .position(|&t| t == model.engram.as_ref().expect("Qwen4's").hash.eos || t == 248046)
        {
            out.truncate(end + 1);
            break;
        }
    }
    out.truncate(n);
    out
}

/// The median and the largest of the tokens' relative errors.
fn errors(ours: &[Vec<f32>], theirs: &[Vec<f32>]) -> (f32, f32, usize) {
    let norm = |v: &mut dyn Iterator<Item = f32>| v.map(|x| x * x).sum::<f32>().sqrt();
    let mut each: Vec<(f32, usize)> = ours
        .iter()
        .zip(theirs)
        .enumerate()
        .map(|(i, (a, b))| {
            let off = norm(&mut a.iter().zip(b).map(|(a, b)| a - b));
            (off / norm(&mut b.iter().copied()), i)
        })
        .collect();
    each.sort_by(|a, b| a.0.total_cmp(&b.0));
    let last = each[each.len() - 1];
    (each[each.len() / 2].0, last.0, last.1)
}

/// The decoder's layers over a prompt with an image, the logits after it and the answer, against llama.cpp's; then the
/// same answer with the prompt in pieces that cut the image, with drafts, queued beside another conversation, and from
/// a context parked and resumed.
#[test]
#[ignore = "needs the Qwen4 GGUFs (36 GB), and a GPU or about 35 GB of memory"]
fn an_image_answers_as_llama_cpps_does() {
    let recording = Recording::read();
    let mut model = load();
    assert_eq!(model.image_token, Some(IMAGE));
    let (tokens, images) = (&recording.tokens, &recording.images);

    let mut outputs = std::collections::BTreeMap::new();
    let mut state = model.state(tokens.len() + 256).unwrap();
    let logits = {
        let mut trace = |name: &str, t: &Tensor| {
            if let Some(layer) = name.strip_prefix("l_last-").and_then(|l| l.parse::<usize>().ok()) {
                if let Some((_, theirs)) = recording.layers.iter().find(|(l, _)| *l == layer) {
                    let rows = t.flatten(1, 2).unwrap().narrow(1, 0, theirs[0].len()).unwrap();
                    outputs.insert(layer, rows.to_dtype(DType::F32).unwrap().to_vec2::<f32>().unwrap());
                }
            }
        };
        model
            .forward_images_traced(tokens, images, &mut state, &mut trace)
            .unwrap()
    };
    for (layer, theirs) in &recording.layers {
        let (median, most, at) = errors(&outputs[layer], theirs);
        println!("layer {layer:2}: {median:.5} off at the median, {most:.4} at most (token {at})");
        // further down, a router's near tie sends a token to other experts in one of the two and not the other, as two
        // runs of llama.cpp with other batches do
        if *layer <= 3 {
            assert!(median < 0.02, "layer {layer}: {median}");
        }
    }
    let lp = log_softmax(&logits);
    for &(token, theirs) in &recording.steps[0] {
        println!("  {token}: {:.3}, llama.cpp {theirs:.3}", lp[token as usize]);
    }
    let best = (0..lp.len()).max_by(|&a, &b| lp[a].total_cmp(&lp[b])).unwrap() as u32;
    assert_eq!(best, recording.steps[0][0].0);

    // llama.cpp's answer fed in: its tokens against ours at each step
    let (mut lp, mut sum, mut far) = (lp, 0f32, 0f32);
    for (&token, theirs) in recording.generated.iter().zip(&recording.steps) {
        let most = lp.iter().cloned().fold(f32::MIN, f32::max);
        far = far.max(most - lp[token as usize]);
        sum += (lp[token as usize] - theirs[0].1).abs();
        lp = log_softmax(&model.forward(&[token], &mut state).unwrap());
    }
    let n = recording.generated.len();
    println!(
        "llama.cpp's {n} tokens: {:.4} off on average, {far:.3} below our best at most",
        sum / n as f32
    );
    assert!(far < 0.5, "a token of llama.cpp's is {far} below our best");

    // Our own answer: whole, in pieces, drafted.
    let run = |model: &Qwen4, drafts: usize| {
        let mut context = model.context(tokens.len() + 256, 0).unwrap();
        let started = std::time::Instant::now();
        context.prefill_images(model, tokens, images).unwrap();
        let first = context.logits(model).unwrap();
        let prompt = started.elapsed().as_secs_f32();
        let started = std::time::Instant::now();
        let out = answer(model, &mut context, n + 20, drafts);
        let stats = context.stats();
        println!(
            "chunk {}, {drafts} drafts: prompt {:.0} tok/s, answer {:.1} tok/s, {} of {} drafts kept{}",
            model.prefill_chunk,
            tokens.len() as f32 / prompt,
            out.len() as f32 / started.elapsed().as_secs_f32(),
            stats.accepted,
            stats.drafted,
            if out == recording.generated {
                ", llama.cpp's answer"
            } else {
                ""
            }
        );
        // The block's guesses hold after an image. It says no more than that: a block that reads no image rows keeps as
        // many here, so ops/qwen4/context_tests.rs is what checks those.
        assert!(stats.accepted * 2 >= stats.drafted, "{stats:?}");
        (out, first, context)
    };
    model.prefill_chunk = 0;
    let whole = run(&model, 0).0;
    model.prefill_chunk = 512.min(tokens.len() / 2);
    let pieces = run(&model, 0).0;
    let (drafted, _, context) = run(&model, 2);
    for (name, out) in [("whole", &whole), ("in pieces", &pieces), ("drafted", &drafted)] {
        let same = out.iter().zip(&recording.generated).take_while(|(a, b)| a == b).count();
        println!("{name}: the first {same} of {n} as llama.cpp's: {out:?}");
        assert!(same * 2 > n || same == n, "{name} parts from llama.cpp's at {same}");
    }
    assert_eq!(context.images().len(), images.len());

    // Queued beside another conversation that decodes, and the images' places kept apart from its.
    let mut other = model.context(512, 0).unwrap();
    other.prefill(&model, &[760, 6511, 314, 9338, 369]).unwrap();
    let mut queued = model.context(tokens.len() + 256, 0).unwrap();
    queued.queue_images(tokens, images).unwrap();
    let mut beside = Vec::new();
    while queued.queued() > 0 {
        let opts = greedy();
        let out = Context::step_many(&model, &mut [(&mut queued, &opts, 0), (&mut other, &opts, 2)]).unwrap();
        assert!(out[0].is_empty() && !out[1].is_empty());
        beside.extend(out[1].clone());
    }
    let together = answer(&model, &mut queued, n + 20, 2);
    println!("queued beside {} tokens of another: {together:?}", beside.len());
    let same = together.iter().zip(&drafted).take_while(|(a, b)| a == b).count();
    assert!(same * 2 > n || same == together.len(), "parts at {same}");

    // Parked at the prompt's end and resumed into another's caches: to the token.
    let mut first = model.context(tokens.len() + 256, 0).unwrap();
    first.prefill_images(&model, tokens, images).unwrap();
    let parked = first.park(&model, None).unwrap();
    let on = answer(&model, &mut first, n + 20, 2);
    let mut resumed = parked.resume(&model, &queued).unwrap();
    assert_eq!(resumed.common(tokens, images), tokens.len());
    assert_eq!(answer(&model, &mut resumed, n + 20, 2), on);
}

/// `ml/qwen4.js` with its tower through the session engine, with the catalog's settings (and `MOQUI_QWEN4_SETTINGS`, a JSON
/// object, over them): where the plan puts the tower, what a text reply's speed is with no tower, with one, and after an
/// image, and how long an image takes. `MOQUI_QWEN4_PICTURE` names the picture (the repository's small one), and
/// `MOQUI_QWEN4_ASK` the question.
#[test]
#[ignore = "needs the Qwen4 GGUFs and its mmproj (38 GB), and a GPU"]
fn sees_through_the_script_on_gpu() {
    use moqui_ml::session::{Engine, EngineConfig, EngineHooks, Event, Mode, ModelSpec, Request, Response, Session};
    use moqui_ml::store::need::Need;
    use serde_json::{json, Value};
    use std::time::Duration;

    let ml_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework/ml");
    let dir = std::env::var("MOQUI_QWEN4_GGUF").unwrap_or("/mnt/bigdisk/models/unsloth/Qwen4-35B-A3B-GGUF".into());
    let picture = std::env::var_os("MOQUI_QWEN4_PICTURE").map_or(testdata().join("vision_small.png"), PathBuf::from);
    let picture = std::fs::read(picture).unwrap();
    let ask = std::env::var("MOQUI_QWEN4_ASK").unwrap_or("What does this picture show? One short sentence.".into());
    let over: Value = std::env::var("MOQUI_QWEN4_SETTINGS").map_or(json!({}), |s| serde_json::from_str(&s).unwrap());
    let device = std::env::var("MOQUI_QWEN4_DEVICE").unwrap_or("cuda:0".into());
    let shard = |n| format!("Qwen4-35B-A3B-UD-Q4_K_XL-0000{n}-of-00002.gguf");
    let reply = |session: &Session, content: Value, images: Vec<Vec<u8>>| -> Value {
        let request = Request::Generate {
            messages: json!([{"role": "user", "content": content}]),
            options: json!({"temperature": 0, "max_tokens": 200}),
            images,
        };
        match session.send(request).last() {
            Some(Event::Done(Ok(Response::Generated { result, .. }))) => result,
            other => panic!("{other:?}"),
        }
    };
    let speed =
        |r: &Value| r["usage"]["output"].as_f64().unwrap() * 1000.0 / r["timings"]["decode_ms"].as_f64().unwrap();
    let text = |session: &Session, when: &str| {
        let story = json!("Write two paragraphs about the sea and the people who work on it.");
        let best = (0..4).map(|_| speed(&reply(session, story.clone(), Vec::new())));
        println!("  text {when}: {:.1} tok/s", best.fold(0.0, f64::max));
    };
    // one a process: `MOQUI_QWEN4_VISION` 0 for no tower
    let vision = std::env::var("MOQUI_QWEN4_VISION").as_deref() != Ok("0");
    {
        let mut settings = json!({"places_itself": true, "max_tokens": 131_072, "mtp_drafts": 2, "vision": vision,
            "enable_thinking": false, "batches": true});
        for (key, value) in over.as_object().unwrap() {
            settings[key] = value.clone();
        }
        let spec = ModelSpec {
            id: "qwen4".to_string(),
            mode: Mode::Chat,
            script: ml_dir.join("qwen4.js"),
            script_sha256: None,
            settings,
            dir: PathBuf::from(&dir),
            files: vec![shard(1), shard(2), "mmproj-F32.gguf".to_string()],
            file_sha256: Vec::new(),
            file_loads: Vec::new(),
            need: Need {
                weights_bytes: 36 << 30,
                working_bytes: 8 << 30,
                exact: true,
            },
            dtype: None,
            device: None,
            lib_roots: vec![ml_dir.clone()],
        };
        let logger = |_: &str, _: moqui_ml::js::LogLevel, text: &str| println!("  log: {text}");
        let engine = Engine::new(
            EngineConfig {
                max_concurrent: 1,
                device: moqui_ml::device::DeviceKind::parse(&device).unwrap(),
                call_timeout: Duration::from_secs(600),
                ..EngineConfig::default()
            },
            EngineHooks {
                logger: Arc::new(logger),
                ..EngineHooks::default()
            },
        );
        let session = engine.open(&spec, "test", json!({})).expect("open");
        let Ok(Response::Info(info)) = session.call(Request::Info) else {
            panic!("info")
        };
        println!("vision {vision}: {}\n  {}", info["vision"], info["plan"]);
        reply(&session, json!("Hello."), Vec::new());
        text(&session, "before any image");
        for _ in 0..2 * u8::from(vision) {
            let started = std::time::Instant::now();
            let content = json!([{"type": "image", "image": 0}, {"type": "text", "text": ask}]);
            let r = reply(&session, content, vec![picture.clone()]);
            println!(
                "  image: {:.2} s in all, first token {} ms, usage {}: {}",
                started.elapsed().as_secs_f32(),
                r["timings"]["first_token_ms"],
                r["usage"],
                r["text"]
            );
        }
        if vision {
            text(&session, "after an image");
        }
    }
}
