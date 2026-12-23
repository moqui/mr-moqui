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

//! What video would take on the built-in engine (plans/Image-Generation.md, phase 6): FastWan2.2-TI2V-5B as the script
//! `testdata/video/wan.js`, against what diffusers recorded and by the clock. Nothing of the product uses it.
//!
//! Opt-in, on a GPU: `cargo test --release -p moqui-ml --features cuda --test video_spike -- --ignored --nocapture`.
//! - `MOQUI_IMAGE_MODELS` is the directory of the models (`<publisher>/<repository>/`), `MOQUI_VIDEO_REF` a recording of
//!   `testdata/gen/fastwan.py`, `MOQUI_ML_TEST_DEVICE` the device (`cuda:0`).
//! - `MOQUI_VIDEO` is the clip, `832x480x81`; `MOQUI_VIDEO_PROMPT` its prompt; `MOQUI_VIDEO_TEXT` the encoder's file.
//! - `MOQUI_IMAGE_OUT` is where the clips go, as raw RGB frames: `ffmpeg -f rawvideo -pix_fmt rgb24 -s 832x480 -r 24 -i ...`.

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;

use moqui_ml::device::DeviceKind;
use moqui_ml::js::{install, MlEnv};
use quickjs_oxide::engine::api::core::{Context, Js, Runtime, RuntimeError, RuntimeOptions, SystemHost, Value};

fn env(name: &str, or: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| or.to_string())
}

/// A script's context with `ec` over the models and the recording.
fn context(runtime: &Runtime) -> Context {
    let kind = DeviceKind::parse(&env("MOQUI_ML_TEST_DEVICE", "cuda:0")).expect("MOQUI_ML_TEST_DEVICE");
    let mut context = runtime.context();
    let here = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let ml = MlEnv {
        root: Some(PathBuf::from(env("MOQUI_IMAGE_ROOT", "/mnt/bigdisk"))),
        device: moqui_ml::device::device(kind).expect("the test device"),
        logger: Arc::new(|_, text| println!("  {text}")),
        lib_roots: vec![
            here.join("../../runtime/components/base/framework/ml"),
            here.join("testdata/video"),
        ],
        map_weights: true,
        others: Vec::new(),
    };
    install(&mut context, ml).expect("ec.ml installs");
    context
}

fn eval(context: &mut Context, source: &str) -> Value {
    match context.eval(source) {
        Ok(value) => value,
        Err(RuntimeError::Exception(thrown)) => panic!("{}", context.print_value(&thrown).unwrap_or_default()),
        Err(e) => panic!("{e}"),
    }
}

fn json(context: &mut Context, source: &str) -> serde_json::Value {
    match eval(context, source) {
        Value::String(s) => serde_json::from_str(&s.to_utf8_lossy()).expect("the script's JSON"),
        other => panic!("not a string: {:?}", context.print_value(&other)),
    }
}

fn bytes_of(context: &mut Context, value: &Value) -> Vec<u8> {
    let object = value.as_object().expect("an array");
    let view = context
        .typed_array_view(object)
        .expect("a view")
        .expect("a typed array");
    let start = view.byte_offset;
    let length = view.length.expect("a length");
    context
        .with_array_buffer_bytes(&view.buffer, |bytes| bytes[start..start + length].to_vec())
        .expect("its bytes")
}

/// The files, and `timed(name, fn)`, which logs the seconds of `fn` with its device's work done.
fn prelude() -> String {
    let models = env("MOQUI_IMAGE_MODELS", "/mnt/bigdisk/models");
    let text = env("MOQUI_VIDEO_TEXT", "umt5-xxl-encoder-Q4_K_M.gguf");
    format!(
        r#"
const W = ec.ml.require("wan.js")
const M = "{models}/"
const HF = M + "FastVideo/FastWan2.2-TI2V-5B-FullAttn-Diffusers/"
const files = {{
    text: M + "city96/umt5-xxl-encoder-gguf/{text}",
    tokens: HF + "tokenizer/tokenizer.json",
    transformer: M + "Green-Sky/FastWan2.2-TI2V-5B-FullAttn-GGUF/FastWan2.2-TI2V-5B-q8_0.gguf",
    vae: HF + "vae/diffusion_pytorch_model.safetensors", vae_config: HF + "vae/config.json",
    tiny: M + "YiYiXu/taew2_2-diffusers/diffusion_pytorch_model.safetensors"
}}
const device = ec.ml.devices().find(d => d.default).name
const spent = {{}}
const timed = (name, fn) => {{
    const at = Date.now()
    const got = fn()
    ec.ml.synchronize()
    spent[name] = (spent[name] || 0) + (Date.now() - at) / 1000
    return got
}}
const load_text = () => W.load_text(ec.ml.load(files.text, {{device: "cpu"}}))
const load_vae = dtype => W.load_decoder(ec.ml.load(files.vae, {{dtype}}), ec.ml.read_json(files.vae_config))
"#
    )
}

/// The cosines of `source`'s parts to the recording's, in a session of its own, which holds what it loads.
fn compare(source: &str) -> serde_json::Value {
    let reference = env(
        "MOQUI_VIDEO_REF",
        "/mnt/bigdisk/worktrees/image-ref/out/fastwan-480.safetensors",
    );
    let runtime = Runtime::with_host(SystemHost, RuntimeOptions::default());
    let mut context = context(&runtime);
    let source = prelude()
        + &format!(
            r#"
const ref = ec.ml.load("{reference}", {{device: "cpu"}})
const on = name => ref.get(name).to(device)
const seen = {{}}
const differ = (name, got, want) => ec.ml.scope(() => {{
    const a = got.float().to("cpu").reshape(-1)
    const b = (want || ref.get(name)).float().to("cpu").reshape(-1)
    if (a.numel() !== b.numel()) throw new Error(`${{name}}: ${{got.shape}} for ${{ref.shape(name)}}`)
    const relative = a.sub(b).square().sum().sqrt().item() / b.square().sum().sqrt().item()
    seen[name] = a.mul(b).sum().item() / Math.sqrt(a.square().sum().item() * b.square().sum().item())
    ec.logger.info(`${{name}}: relative ${{relative.toExponential(2)}}, cosine ${{seen[name].toFixed(6)}}`)
}})
const decoded = (frame, m) => ec.ml.scope(() => {{
    const latent = on("latent")
    const cache = {{}}
    const out = []
    for (let i = 0; i < latent.shape[0]; i++) out.push(frame(m, latent.narrow(0, i, 1), cache, i === 0))
    ec.ml.dispose(Object.values(cache))
    return ec.ml.cat(out, 0)
}})
{source}
JSON.stringify(seen)
"#
        );
    json(&mut context, &source)
}

/// The parts, each from the recording's own input: the text's state, each step's velocity, and the decoder's frames.
#[test]
#[ignore = "needs the real weights"]
fn agrees_with_diffusers() {
    let text = compare(
        r#"
const want = Array.from(ref.get("ids").to("int32").tolist())
differ("text", W.encode_text(load_text(), want))"#,
    );
    let steps = compare(
        r#"
const m = W.load_transformer(ec.ml.load(files.transformer))
const noises = [0, 1, 2].map(i => on(`noise${i}`))
const theirs = (name, x) => { differ(name, x); return on(name) }
W.sample(m, on("text"), ref.shape("noise0"), {noises, on_tensor: theirs})"#,
    );
    let decoder = compare(r#"differ("video", decoded(W.decode_frame, load_vae("float32")))"#);
    let half = compare(
        r#"
differ("video", decoded(W.decode_frame, load_vae("float16")))
differ("tiny", decoded(W.tiny_frame, W.load_tiny(ec.ml.load(files.tiny))), ref.get("video"))"#,
    );
    let checks = [
        (&text, "text", 0.98),
        (&steps, "velocity0", 0.999),
        // diffusers' own with its weights rounded to 8 bits has 0.958 and 0.988 here
        (&steps, "velocity1", 0.93),
        (&steps, "velocity2", 0.96),
        (&decoder, "video", 0.9999),
        (&half, "video", 0.999),
    ];
    for (seen, name, least) in checks {
        assert!(seen[name].as_f64().expect("a cosine") > least, "{name}: {seen}");
    }
}

/// A clip from a prompt, its times printed and its frames kept, by the whole decoder and the tiny one.
#[test]
#[ignore = "needs the real weights"]
fn makes_a_clip() {
    let size = env("MOQUI_VIDEO", "832x480x81");
    let prompt = env(
        "MOQUI_VIDEO_PROMPT",
        "A red fox trots through fresh snow at the edge of a pine forest, morning light, the camera follows from the side",
    );
    let decoders = env("MOQUI_VIDEO_DECODERS", "tiny,full");
    let out = PathBuf::from(env("MOQUI_IMAGE_OUT", env!("CARGO_TARGET_TMPDIR")));
    let sides: Vec<u32> = size.split('x').map(|n| n.parse().expect("MOQUI_VIDEO")).collect();
    let [width, height, frames] = sides[..] else {
        panic!("MOQUI_VIDEO: {size}")
    };
    let runtime = Runtime::with_host(SystemHost, RuntimeOptions::default());
    let mut context = context(&runtime);
    let source = prelude()
        + &format!(
            r#"
const shape = [({frames} - 1) / 4 + 1, 48, {height} / 16, {width} / 16]
const sampled = () => {{
const state = ec.ml.keep(ec.ml.scope(() => {{
    const m = timed("load text", load_text)
    const ids = Array.from(ec.ml.tokenizer(files.tokens).encode({prompt}))
    if (ids[ids.length - 1] !== 1) ids.push(1)
    return timed("text", () => W.encode_text(m, ids)).to(device)
}}))
const transformer = timed("load transformer", () => W.load_transformer(ec.ml.load(files.transformer)))
return timed("steps", () => W.sample(transformer, state, shape, {{seed: 42}}))
}}
const latent = ec.ml.keep({alone} ? ec.ml.randn(...shape, {{seed: 1}}) : sampled())
const decoders = {{full: [W.decode_frame, () => load_vae("float16")], tiny: [W.tiny_frame, () => W.load_tiny(ec.ml.load(files.tiny, {{dtype: "float16"}}))]}}
let cache = {{}}
let current = null
const start = name => {{
    ec.ml.dispose(Object.values(cache))
    cache = {{}}
    current = [name, decoders[name][0], timed("load " + name, decoders[name][1])]
}}
const next = i => ec.ml.scope(() => {{
    const y = timed(current[0], () => current[1](current[2], latent.narrow(0, i, 1), cache, i === 0))
    const bytes = y.add(1).mul(127.5).round().clamp(0, 255).to("uint8").permute(0, 2, 3, 1).contiguous().to("cpu")
    return bytes.reshape(-1).to_array()
}})
JSON.stringify(shape)
"#,
            prompt = serde_json::Value::from(prompt),
            // the decoders without the transformer beside them, on noise: only the time and the memory mean anything
            alone = std::env::var("MOQUI_VIDEO_ALONE").is_ok(),
        );
    let latent = json(&mut context, &source)[0].as_u64().expect("latent frames");
    for name in decoders.split(',') {
        eval(&mut context, &format!("start({name:?})"));
        let path = out.join(format!("fastwan-{size}-{name}.rgb"));
        let mut file = std::fs::File::create(&path).expect("the clip's file");
        let mut written = 0;
        for i in 0..latent {
            let array = eval(&mut context, &format!("next({i})"));
            let bytes = bytes_of(&mut context, &array);
            written += bytes.len();
            file.write_all(&bytes).expect("the clip is written");
        }
        assert_eq!(written as u32, width * height * 3 * frames, "{name}");
        println!("{}", path.display());
    }
    println!("{}", json(&mut context, "JSON.stringify(spent)"));
}
