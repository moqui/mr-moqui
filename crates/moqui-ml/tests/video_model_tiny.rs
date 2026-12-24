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

//! `ml/wan_video.js` through the session engine, on made-up weights of its real shapes' kind: a small UMT5, a transformer 128
//! wide with one block, and a decoder 4 wide. Its videos mean nothing. That the script does what diffusers does is
//! `video_model.rs`, on the real weights.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use candle_core::quantized::GgmlDType;
use candle_core::{Device, Tensor};
use moqui_ml::session::{Chunk, Engine, EngineConfig, EngineHooks, Event, Mode, ModelSpec, Request, Response, Session};
use moqui_ml::store::need::Need;
use serde_json::{json, Value};

mod common;
#[allow(dead_code)]
#[path = "common/qwen4.rs"]
mod tiny;

const ENCODER: &str = "encoder.gguf";
const TRANSFORMER: &str = "transformer.gguf";
const DECODER: &str = "decoder.safetensors";
const TOKENIZER: &str = "tokenizer.json";
const WORDS: [&str; 6] = ["<unk>", "</s>", "a", "fox", "runs", "sleeps"];
/// The encoder's width, the transformer's (one head's), and the decoder's.
const E: usize = 32;
const D: usize = 128;
const C: usize = 4;

fn write_encoder(path: &Path) {
    let mut t = Vec::new();
    let mut add = |name: &str, dims: &[usize]| t.push(tiny::tensor(name, dims, GgmlDType::F32));
    add("token_embd.weight", &[WORDS.len(), E]);
    add("enc.output_norm.weight", &[E]);
    for part in ["attn_q", "attn_k", "attn_v", "attn_o", "ffn_gate", "ffn_up", "ffn_down"] {
        add(&format!("enc.blk.0.{part}.weight"), &[E, E]);
    }
    add("enc.blk.0.attn_norm.weight", &[E]);
    add("enc.blk.0.ffn_norm.weight", &[E]);
    add("enc.blk.0.attn_rel_b.weight", &[32, 2]);
    tiny::write(path, &[], &t);
}

fn write_transformer(path: &Path) {
    let mut t = Vec::new();
    let mut add = |name: &str, dims: &[usize]| t.push(tiny::tensor(name, dims, GgmlDType::F32));
    let mut linear = |name: &str, out: usize, inputs: usize| {
        add(&format!("{name}.weight"), &[out, inputs]);
        add(&format!("{name}.bias"), &[out]);
    };
    linear("time_embedding.0", D, 256);
    linear("time_embedding.2", D, D);
    linear("time_projection.1", 6 * D, D);
    linear("text_embedding.0", D, E);
    linear("text_embedding.2", D, D);
    linear("head.head", 48 * 4, D);
    linear("blocks.0.ffn.0", 2 * D, D);
    linear("blocks.0.ffn.2", D, 2 * D);
    for attention in ["self_attn", "cross_attn"] {
        for part in ["q", "k", "v", "o"] {
            linear(&format!("blocks.0.{attention}.{part}"), D, D);
        }
    }
    for attention in ["self_attn", "cross_attn"] {
        for part in ["norm_q", "norm_k"] {
            add(&format!("blocks.0.{attention}.{part}.weight"), &[D]);
        }
    }
    add("blocks.0.norm3.weight", &[D]);
    add("blocks.0.norm3.bias", &[D]);
    add("blocks.0.modulation", &[1, 6, D]);
    add("head.modulation", &[1, 2, D]);
    add("patch_embedding.weight", &[D, 48, 2, 2]);
    add("patch_embedding.bias", &[D]);
    tiny::write(path, &[], &t);
}

fn write_decoder(path: &Path) {
    let mut t = HashMap::new();
    let mut conv = |name: &str, out: usize, inputs: usize, size: usize, bias: bool| {
        let mut add = |name: String, dims: Vec<usize>| {
            let values = tiny::values(&name, dims.iter().product());
            t.insert(name, Tensor::from_vec(values, dims, &Device::Cpu).unwrap());
        };
        add(format!("decoder.{name}.weight"), vec![out, inputs, size, size]);
        if bias {
            add(format!("decoder.{name}.bias"), vec![out]);
        }
    };
    conv("conv_in", C, 48, 3, true);
    conv("conv_out", 12, C, 3, true);
    // a latent frame is four of the video's: the last two blocks double them
    for (block, times) in [1, 2, 2].into_iter().enumerate() {
        for mem in 0..3 {
            conv(&format!("blocks.{block}.mem_blocks.{mem}.conv1"), C, 2 * C, 3, true);
            conv(&format!("blocks.{block}.mem_blocks.{mem}.conv2"), C, C, 3, true);
            conv(&format!("blocks.{block}.mem_blocks.{mem}.conv3"), C, C, 3, true);
        }
        conv(&format!("blocks.{block}.time_grow"), times * C, C, 1, false);
        conv(&format!("blocks.{block}.conv_out"), C, C, 3, false);
    }
    candle_core::safetensors::save(&t, path).unwrap();
}

fn write_tokenizer(path: &Path) {
    let vocab: serde_json::Map<String, Value> = WORDS.iter().zip(0..).map(|(w, i)| (w.to_string(), json!(i))).collect();
    let json = json!({"version": "1.0", "truncation": null, "padding": null, "added_tokens": [], "normalizer": null,
        "pre_tokenizer": {"type": "Whitespace"}, "post_processor": null, "decoder": null,
        "model": {"type": "WordLevel", "vocab": vocab, "unk_token": "<unk>"}});
    std::fs::write(path, json.to_string()).unwrap();
}

fn session() -> (Engine, Session) {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("wan-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    write_encoder(&dir.join(ENCODER));
    write_transformer(&dir.join(TRANSFORMER));
    write_decoder(&dir.join(DECODER));
    write_tokenizer(&dir.join(TOKENIZER));
    let ml_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework/ml");
    let engine = Engine::new(
        EngineConfig {
            max_concurrent: 1,
            device: common::tiny_device(),
            heap_floor_mb: 64,
            ..EngineConfig::default()
        },
        EngineHooks::default(),
    );
    let spec = ModelSpec {
        id: "tiny-wan".to_string(),
        mode: Mode::Video,
        script: ml_dir.join("wan_video.js"),
        script_sha256: None,
        settings: json!({"encoder_file": ENCODER, "transformer_file": TRANSFORMER, "decoder_file": DECODER,
            "tokenizer_file": TOKENIZER, "encoder_device": "cpu", "max_frames": 9, "max_text_tokens": 4}),
        dir,
        files: [ENCODER, TRANSFORMER, DECODER, TOKENIZER].map(String::from).to_vec(),
        file_sha256: Vec::new(),
        file_loads: Vec::new(),
        need: Need {
            weights_bytes: 1 << 20,
            working_bytes: 256 << 20,
            exact: true,
        },
        dtype: None,
        device: None,
        lib_roots: vec![ml_dir],
    };
    let session = engine.open(&spec, "test", json!({})).expect("open");
    (engine, session)
}

struct Made {
    /// The frames of each part, and their pixels together.
    parts: Vec<u32>,
    pixels: Vec<u8>,
    steps: Vec<u64>,
    stopped: bool,
    result: Value,
}

/// The video of `prompt`, stopped once `stop_at` chunks came.
fn make(session: &Session, prompt: &str, frames: u32, seed: u32, stop_at: usize) -> Result<Made, String> {
    let mut pending = session.send(Request::GenerateVideo {
        prompt: prompt.to_string(),
        options: json!({"width": 256, "height": 320, "frames": frames, "seed": seed}),
    });
    let (mut parts, mut all, mut steps) = (Vec::new(), Vec::new(), Vec::new());
    loop {
        match pending.next().expect("an event") {
            Event::Chunk(Chunk::Step { step }) => steps.push(step["step"].as_u64().unwrap()),
            Event::Chunk(Chunk::Pictures {
                pixels,
                frames,
                width,
                height,
            }) => {
                assert_eq!((width, height), (256, 320));
                assert_eq!(pixels.len(), (frames * width * height * 3) as usize);
                parts.push(frames);
                all.extend(pixels);
            }
            Event::Chunk(other) => panic!("{other:?}"),
            Event::Done(Ok(Response::Video { stopped, result })) => {
                return Ok(Made {
                    parts,
                    pixels: all,
                    steps,
                    stopped,
                    result,
                })
            }
            Event::Done(Ok(other)) => panic!("{other:?}"),
            Event::Done(Err(error)) => return Err(error.to_string()),
        }
        if parts.len() + steps.len() == stop_at {
            pending.stop();
        }
    }
}

#[test]
fn a_video_follows_its_prompt_and_its_seed_and_comes_a_latent_frame_at_a_time() {
    let (_engine, session) = session();
    let first = make(&session, "a fox runs", 9, 7, usize::MAX).unwrap();
    assert_eq!(
        (&first.parts[..], &first.steps[..]),
        (&[1, 4, 4][..], &[0, 1, 2, 3][..])
    );
    assert!(!first.stopped);
    let said = |name: &str| first.result[name].clone();
    assert_eq!(
        (
            said("frames"),
            said("fps"),
            said("seed"),
            said("tokens"),
            said("truncated")
        ),
        (json!(9), json!(24), json!(7), json!(4), json!(false)),
        "three words and the end"
    );
    let again = make(&session, "a fox runs", 9, 7, usize::MAX).unwrap();
    assert!(first.pixels == again.pixels, "a seed makes it again");
    let other = make(&session, "a fox runs", 9, 8, usize::MAX).unwrap();
    assert!(first.pixels != other.pixels, "another seed makes another");
    let sleeping = make(&session, "a fox sleeps", 9, 7, usize::MAX).unwrap();
    assert!(first.pixels != sleeping.pixels, "another prompt makes another");
    let long = make(&session, "a fox runs a fox", 5, 7, usize::MAX).unwrap();
    assert_eq!(
        (long.result["truncated"].clone(), &long.parts[..]),
        (json!(true), &[1, 4][..])
    );
    let stopped = make(&session, "a fox runs", 9, 7, 2).unwrap();
    assert!(stopped.stopped && stopped.parts.is_empty(), "{:?}", stopped.steps);
    let error = make(&session, "a fox runs", 13, 7, usize::MAX).err().unwrap();
    assert!(moqui_ml_proto::image::making_refusal(&error).is_some(), "{error}");
    let error = make(&session, "a fox runs", 8, 7, usize::MAX).err().unwrap();
    assert!(error.contains("4n + 1"), "{error}");
}
