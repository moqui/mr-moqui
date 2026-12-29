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

//! `ml/z_image.js` and `ml/flux2_klein.js` through the session engine, on made-up weights of their real shapes' kind: a
//! small prompt encoder, a transformer 32 wide with one block of each sort, and an autoencoder with one doubling. Their
//! images mean nothing. That the scripts do what diffusers does is `image_models.rs`, on the real weights.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use candle_core::quantized::gguf_file::Value as G;
use candle_core::quantized::GgmlDType;
use candle_core::{Device, Tensor};
use moqui_ml::session::{
    Chunk, Engine, EngineConfig, EngineHooks, Event, Mode, ModelSpec, Request, Response, Session, SessionError,
};
use moqui_ml::store::need::Need;
use serde_json::{json, Value};

mod common;
#[allow(dead_code)]
#[path = "common/qwen4.rs"]
mod tiny;

const Z_IMAGE: &str = "z_image.js";
const KLEIN: &str = "flux2_klein.js";
const ENCODER: &str = "encoder.gguf";
const TRANSFORMER: &str = "transformer.gguf";
const VAE: &str = "vae.safetensors";
const VAE_CONFIG: &str = "vae.json";
/// The encoder's width, the transformer's, and the width of its time.
const E: usize = 32;
const D: usize = 32;
const T: usize = 32;
const LATENT: usize = 8;

fn write_encoder(path: &Path, layers: usize) {
    let f32 = GgmlDType::F32;
    let vocab = 263;
    let mut t = vec![
        tiny::tensor("token_embd.weight", &[vocab, E], f32),
        tiny::tensor("output_norm.weight", &[E], f32),
    ];
    for il in 0..layers {
        let mut add = |name: &str, dims: &[usize]| t.push(tiny::tensor(&format!("blk.{il}.{name}"), dims, f32));
        for part in ["attn_q", "attn_k", "attn_v", "attn_output"] {
            add(&format!("{part}.weight"), &[E, E]);
        }
        for part in ["attn_q_norm", "attn_k_norm"] {
            add(&format!("{part}.weight"), &[16]);
        }
        for part in ["attn_norm", "ffn_norm"] {
            add(&format!("{part}.weight"), &[E]);
        }
        for part in ["ffn_gate", "ffn_up"] {
            add(&format!("{part}.weight"), &[64, E]);
        }
        add("ffn_down.weight", &[E, 64]);
    }
    let mut meta = vec![("general.architecture".to_string(), G::String("qwen3".to_string()))];
    for (key, n) in [
        ("block_count", layers),
        ("context_length", 512),
        ("embedding_length", E),
        ("feed_forward_length", 64),
        ("attention.head_count", 2),
        ("attention.head_count_kv", 2),
        ("attention.key_length", 16),
        ("attention.value_length", 16),
    ] {
        meta.push((format!("qwen3.{key}"), G::U32(n as u32)));
    }
    meta.push(("qwen3.attention.layer_norm_rms_epsilon".into(), G::F32(1e-6)));
    meta.push(("qwen3.rope.freq_base".into(), G::F32(1e6)));
    meta.extend(tiny::tokenizer("qwen2"));
    tiny::write(path, &meta, &t);
}

fn write_transformer(path: &Path) {
    let (f32, q8) = (GgmlDType::F32, GgmlDType::Q8_0);
    let mut t = vec![
        tiny::tensor("x_pad_token", &[1, D], f32),
        tiny::tensor("cap_pad_token", &[1, D], f32),
        tiny::tensor("cap_embedder.0.weight", &[E], f32),
    ];
    // a layer's weight, in the file's own bits, and its bias
    let mut linear = |name: &str, out: usize, inputs: usize, bias: bool| {
        t.push(tiny::tensor(&format!("{name}.weight"), &[out, inputs], q8));
        if bias {
            t.push(tiny::tensor(&format!("{name}.bias"), &[out], f32));
        }
    };
    linear("t_embedder.mlp.0", 64, 256, true);
    linear("t_embedder.mlp.2", T, 64, true);
    linear("cap_embedder.1", D, E, true);
    linear("x_embedder", D, LATENT * 4, true);
    linear("final_layer.adaLN_modulation.1", D, T, true);
    linear("final_layer.linear", LATENT * 4, D, true);
    for (block, timed) in [
        ("noise_refiner.0", true),
        ("context_refiner.0", false),
        ("layers.0", true),
    ] {
        linear(&format!("{block}.attention.qkv"), 3 * D, D, false);
        linear(&format!("{block}.attention.out"), D, D, false);
        linear(&format!("{block}.feed_forward.w1"), 64, D, false);
        linear(&format!("{block}.feed_forward.w2"), D, 64, false);
        linear(&format!("{block}.feed_forward.w3"), 64, D, false);
        if timed {
            linear(&format!("{block}.adaLN_modulation.0"), 4 * D, T, true);
        }
    }
    for block in ["noise_refiner.0", "context_refiner.0", "layers.0"] {
        for (norm, width) in [
            ("attention.q_norm", 16),
            ("attention.k_norm", 16),
            ("attention_norm1", D),
            ("attention_norm2", D),
            ("ffn_norm1", D),
            ("ffn_norm2", D),
        ] {
            t.push(tiny::tensor(&format!("{block}.{norm}.weight"), &[width], f32));
        }
    }
    let meta = [("general.architecture".to_string(), G::String("lumina2".to_string()))];
    tiny::write(path, &meta, &t);
}

/// klein's: 8 a head, an axis of 2 each, over a latent of four times the autoencoder's channels.
fn write_klein(path: &Path) {
    let (f32, q8) = (GgmlDType::F32, GgmlDType::Q8_0);
    let mut t = Vec::new();
    for at in [
        "double_blocks.0.img_attn.norm",
        "double_blocks.0.txt_attn.norm",
        "single_blocks.0.norm",
    ] {
        for part in ["query_norm", "key_norm"] {
            t.push(tiny::tensor(&format!("{at}.{part}.scale"), &[8], f32));
        }
    }
    let mut linear = |name: &str, out: usize, inputs: usize| {
        t.push(tiny::tensor(&format!("{name}.weight"), &[out, inputs], q8));
    };
    linear("time_in.in_layer", D, 256);
    linear("time_in.out_layer", D, D);
    linear("txt_in", D, 3 * E);
    linear("img_in", D, 4 * LATENT);
    linear("double_stream_modulation_img.lin", 6 * D, D);
    linear("double_stream_modulation_txt.lin", 6 * D, D);
    linear("single_stream_modulation.lin", 3 * D, D);
    for part in ["img", "txt"] {
        linear(&format!("double_blocks.0.{part}_attn.qkv"), 3 * D, D);
        linear(&format!("double_blocks.0.{part}_attn.proj"), D, D);
        linear(&format!("double_blocks.0.{part}_mlp.0"), 4 * D, D);
        linear(&format!("double_blocks.0.{part}_mlp.2"), D, 2 * D);
    }
    linear("single_blocks.0.linear1", 7 * D, D);
    linear("single_blocks.0.linear2", D, 3 * D);
    linear("final_layer.adaLN_modulation.1", 2 * D, D);
    linear("final_layer.linear", 4 * LATENT, D);
    let meta = [("general.architecture".to_string(), G::String("flux".to_string()))];
    tiny::write(path, &meta, &t);
}

/// The decoder, and with `both` klein's: the encoder too, and the convolutions and the norm between them.
fn write_vae(dir: &Path, both: bool) {
    let mut t = HashMap::new();
    write_half(&mut t, "decoder", LATENT);
    if both {
        write_half(&mut t, "encoder", 2 * LATENT);
        for (name, size) in [("post_quant_conv", LATENT), ("quant_conv", 2 * LATENT)] {
            for (part, dims) in [("weight", vec![size, size, 1, 1]), ("bias", vec![size])] {
                let name = format!("{name}.{part}");
                let values = tiny::values(&name, dims.iter().product());
                t.insert(name, Tensor::from_vec(values, dims, &Device::Cpu).unwrap());
            }
        }
        for name in ["bn.running_mean", "bn.running_var"] {
            let values = tiny::values(name, 4 * LATENT);
            let values: Vec<f32> = values.iter().map(|x| x.abs() + 0.5).collect();
            t.insert(
                name.to_string(),
                Tensor::from_vec(values, 4 * LATENT, &Device::Cpu).unwrap(),
            );
        }
    }
    candle_core::safetensors::save(&t, dir.join(VAE)).unwrap();
    let config = json!({"block_out_channels": [8, 16], "layers_per_block": 1, "norm_num_groups": 4,
        "latent_channels": LATENT, "scaling_factor": 0.5, "shift_factor": 0.1, "batch_norm_eps": 1e-4});
    std::fs::write(dir.join(VAE_CONFIG), config.to_string()).unwrap();
}

/// One half of the autoencoder, `latent` the channels it has on the latent's side.
fn write_half(t: &mut HashMap<String, Tensor>, half: &str, latent: usize) {
    let mut add = |name: &str, dims: &[usize]| {
        let mut values = tiny::values(name, dims.iter().product());
        if !name.contains("norm") {
            values.iter_mut().for_each(|x| *x *= 0.3);
        }
        let tensor = Tensor::from_vec(values, dims, &Device::Cpu).unwrap();
        t.insert(format!("{half}.{name}"), tensor);
    };
    let mut conv = |name: &str, out: usize, inputs: usize, size: usize| {
        add(&format!("{name}.weight"), &[out, inputs, size, size]);
        add(&format!("{name}.bias"), &[out]);
    };
    let mut blocks = vec![("mid_block.resnets.0", 16, 16), ("mid_block.resnets.1", 16, 16)];
    let last = if half == "decoder" {
        conv("conv_in", 16, latent, 3);
        conv("conv_out", 3, 8, 3);
        conv("up_blocks.0.upsamplers.0.conv", 16, 16, 3);
        conv("up_blocks.1.resnets.0.conv_shortcut", 8, 16, 1);
        blocks.extend([
            ("up_blocks.0.resnets.0", 16, 16),
            ("up_blocks.0.resnets.1", 16, 16),
            ("up_blocks.1.resnets.0", 16, 8),
            ("up_blocks.1.resnets.1", 8, 8),
        ]);
        8
    } else {
        conv("conv_in", 8, 3, 3);
        conv("conv_out", latent, 16, 3);
        conv("down_blocks.0.downsamplers.0.conv", 8, 8, 3);
        conv("down_blocks.1.resnets.0.conv_shortcut", 16, 8, 1);
        blocks.extend([("down_blocks.0.resnets.0", 8, 8), ("down_blocks.1.resnets.0", 8, 16)]);
        16
    };
    for &(name, inputs, out) in &blocks {
        conv(&format!("{name}.conv1"), out, inputs, 3);
        conv(&format!("{name}.conv2"), out, out, 3);
    }
    let mut norm = |name: &str, width: usize| {
        add(&format!("{name}.weight"), &[width]);
        add(&format!("{name}.bias"), &[width]);
    };
    for &(name, inputs, out) in &blocks {
        norm(&format!("{name}.norm1"), inputs);
        norm(&format!("{name}.norm2"), out);
    }
    norm("conv_norm_out", last);
    norm("mid_block.attentions.0.group_norm", 16);
    for part in ["to_q", "to_k", "to_v", "to_out.0"] {
        add(&format!("mid_block.attentions.0.{part}.weight"), &[16, 16]);
        add(&format!("mid_block.attentions.0.{part}.bias"), &[16]);
    }
}

fn session(script: &str, settings: Value) -> (Engine, Session) {
    let klein = script == KLEIN;
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{script}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // klein reads the states of three layers, the last the 27th
    write_encoder(&dir.join(ENCODER), if klein { 27 } else { 2 });
    if klein {
        write_klein(&dir.join(TRANSFORMER));
    } else {
        write_transformer(&dir.join(TRANSFORMER));
    }
    write_vae(&dir, klein);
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
    let mut all = json!({"encoder_file": ENCODER, "transformer_file": TRANSFORMER, "vae_file": VAE,
        "vae_config": VAE_CONFIG, "encoder_device": "cpu", "steps": 2});
    all.as_object_mut()
        .unwrap()
        .extend(settings.as_object().unwrap().clone());
    let spec = ModelSpec {
        id: format!("tiny-{script}"),
        mode: Mode::Image,
        script: ml_dir.join(script),
        script_sha256: None,
        settings: all,
        dir,
        files: [ENCODER, TRANSFORMER, VAE, VAE_CONFIG].map(String::from).to_vec(),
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
    pixels: Vec<u8>,
    size: (u32, u32),
    steps: Vec<u64>,
    stopped: bool,
    result: Value,
}

/// The image of `prompt`, stopped once `stop_at` steps are told.
fn make(session: &Session, prompt: &str, options: Value, stop_at: Option<u64>) -> Made {
    let mut sized = json!({"width": 64, "height": 96});
    sized
        .as_object_mut()
        .unwrap()
        .extend(options.as_object().unwrap().clone());
    edit(session, prompt, sized, stop_at, Vec::new()).expect("an image")
}

/// [`make`] of `images`, with no size but what `options` say.
fn edit(
    session: &Session,
    prompt: &str,
    options: Value,
    stop_at: Option<u64>,
    images: Vec<Vec<u8>>,
) -> Result<Made, SessionError> {
    let mut pending = session.send(Request::GenerateImage {
        prompt: prompt.to_string(),
        options,
        images,
    });
    let mut steps = Vec::new();
    loop {
        match pending.next().expect("an event") {
            Event::Chunk(Chunk::Step { step }) => {
                steps.push(step["step"].as_u64().unwrap());
                if stop_at.is_some_and(|at| steps.last() >= Some(&at)) {
                    pending.stop();
                }
            }
            Event::Chunk(other) => panic!("{other:?}"),
            Event::Done(done) => match done? {
                Response::Image {
                    pixels,
                    width,
                    height,
                    stopped,
                    result,
                } => {
                    return Ok(Made {
                        pixels,
                        size: (width, height),
                        steps,
                        stopped,
                        result,
                    })
                }
                other => panic!("{other:?}"),
            },
        }
    }
}

/// How many of the bytes differ by more than `by`, of a hundred.
fn differing(a: &[u8], b: &[u8], by: u8) -> usize {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).filter(|(a, b)| a.abs_diff(**b) > by).count() * 100 / a.len()
}

#[test]
fn an_image_follows_its_prompt_its_seed_and_its_size() {
    // a latent row is two pixels here, where the real decoder has eight
    let (_engine, session) = session(Z_IMAGE, json!({}));
    let fox = make(&session, "a red fox", json!({"seed": 7}), None);
    assert_eq!(
        (fox.size, fox.pixels.len(), fox.stopped),
        ((64, 96), 64 * 96 * 3, false)
    );
    assert!(fox.steps.contains(&2), "{:?}", fox.steps);
    assert_eq!((&fox.result["seed"], &fox.result["steps"]), (&json!(7), &json!(2)));
    let (low, high) = (fox.pixels.iter().min().unwrap(), fox.pixels.iter().max().unwrap());
    assert!(high - low > 20, "a flat image: {low} to {high}");

    let again = make(&session, "a red fox", json!({"seed": 7}), None);
    assert_eq!(again.pixels, fox.pixels);
    for (prompt, options) in [("a blue owl", json!({"seed": 7})), ("a red fox", json!({"seed": 8}))] {
        let other = make(&session, prompt, options, None);
        assert_ne!(other.pixels, fox.pixels, "{prompt}");
    }
    let wide = make(
        &session,
        "a red fox",
        json!({"seed": 7, "width": 160, "height": 64}),
        None,
    );
    assert_eq!((wide.size, wide.pixels.len()), ((160, 64), 160 * 64 * 3));

    // decoded in tiles, the same image but for what the tiles' own norms change
    let tiled = make(&session, "a red fox", json!({"seed": 7, "vae_tile": 48}), None);
    let changed = differing(&tiled.pixels, &fox.pixels, 40);
    assert!(changed < 25, "{changed} of a hundred differ much");
    assert_ne!(tiled.pixels, wide.pixels);

    // stopped, there is no image, and the next is right
    let stopped = make(&session, "a red fox", json!({"seed": 7, "steps": 50}), Some(1));
    assert!(stopped.stopped && stopped.pixels.is_empty());
    let after = make(&session, "a red fox", json!({"seed": 7}), None);
    assert_eq!(after.pixels, fox.pixels);

    // longer than the encoder reads
    let long = make(&session, &"fox ".repeat(600), json!({"seed": 7}), None);
    assert_eq!(long.result["truncated"], true);
}

/// A PNG whose red grows to the right, over `green`.
fn picture(width: u32, height: u32, green: u8) -> Vec<u8> {
    let image = image::RgbImage::from_fn(width, height, |x, _| image::Rgb([(x * 2) as u8, green, 60]));
    let mut file = std::io::Cursor::new(Vec::new());
    image.write_to(&mut file, image::ImageFormat::Png).unwrap();
    file.into_inner()
}

#[test]
fn an_edit_follows_its_images_and_takes_the_shape_of_the_first() {
    let (_engine, session) = session(KLEIN, json!({"max_images": 2}));
    let seed = json!({"seed": 7});
    let new = make(&session, "a red fox", seed.clone(), None);
    assert_eq!((new.size, new.pixels.len()), ((64, 96), 64 * 96 * 3));
    let (low, high) = (new.pixels.iter().min().unwrap(), new.pixels.iter().max().unwrap());
    assert!(high - low > 20, "a flat image: {low} to {high}");
    assert_ne!(make(&session, "a blue owl", seed.clone(), None).pixels, new.pixels);

    let sized = json!({"seed": 7, "width": 64, "height": 96});
    let of = |images: Vec<Vec<u8>>| edit(&session, "a red fox", sized.clone(), None, images).unwrap();
    let (one, other) = (picture(100, 60, 10), picture(64, 64, 200));
    let edited = of(vec![one.clone()]);
    assert_ne!(edited.pixels, new.pixels);
    assert_eq!(of(vec![one.clone()]).pixels, edited.pixels);
    let two = of(vec![one.clone(), other.clone()]);
    assert_ne!(two.pixels, edited.pixels);
    assert_ne!(
        of(vec![other.clone(), one.clone()]).pixels,
        two.pixels,
        "their order counts"
    );
    // the images are read, so they count: a token here is 4 by 4 pixels
    let tokens = |made: &Made| made.result["tokens"].as_u64().unwrap();
    assert_eq!(tokens(&edited) - tokens(&new), 96 * 48 / 16);

    // no size asked: the first image's shape, no side under 256
    let shaped = edit(
        &session,
        "a red fox",
        json!({"seed": 7, "steps": 1}),
        Some(0),
        vec![one.clone()],
    )
    .unwrap();
    assert_eq!(shaped.size, (512, 256));

    // the caller's mistakes, said as those
    let refused = |images| {
        let error = edit(&session, "a red fox", sized.clone(), None, images)
            .err()
            .expect("refused");
        error.to_string()
    };
    let three = refused(vec![one.clone(), one.clone(), other]);
    assert!(moqui_ml_proto::image::making_refusal(&three).is_some(), "{three}");
    let broken = refused(vec![one[..one.len() / 2].to_vec()]);
    assert!(moqui_ml_proto::image::refusal(&broken).is_some(), "{broken}");
}
