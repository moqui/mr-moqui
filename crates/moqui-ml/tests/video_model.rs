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

//! FastWan2.2-TI2V-5B (`wan_video.js`, plans/archive/Image-Generation.md) on the real weights, against diffusers' tensors and as a clip,
//! opt-in since the files are over 9 GB:
//! `cargo test -p moqui-ml --release --features cuda --test video_model -- --ignored --nocapture --test-threads 1`.
//!
//! - `MOQUI_IMAGE_MODELS` is the directory of the models (`<publisher>/<repository>/`), `MOQUI_VIDEO_REF` a recording of
//!   `testdata/gen/fastwan.py`, `MOQUI_VIDEO_GGUF` the transformer's file (`FastWan2.2-TI2V-5B-q8_0.gguf`).
//! - `MOQUI_ML_TEST_DEVICE` is the device (`cuda:0`).
//! - `MOQUI_VIDEO` is the clip's size (`832x480x81`), `MOQUI_VIDEO_PROMPT` its prompt, and `MOQUI_IMAGE_OUT` where its frames
//!   go, as raw RGB: `ffmpeg -f rawvideo -pix_fmt rgb24 -s 832x480 -r 24 -i <file> clip.webm`.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use moqui_ml::device::DeviceKind;
use moqui_ml::js::{install, MlEnv};
use quickjs_oxide::engine::api::core::{
    FunctionOptions, JsString, PropertyKey, Runtime, RuntimeError, RuntimeOptions, Scope, SystemHost, Value,
};

fn env(name: &str, or: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| or.to_string())
}

/// The value of `source` as JSON, with the script `Z`, its model `m`, and `take(bytes)`, whose bytes come back beside it.
fn run(source: &str) -> (serde_json::Value, Vec<u8>) {
    let kind = DeviceKind::parse(&env("MOQUI_ML_TEST_DEVICE", "cuda:0")).expect("MOQUI_ML_TEST_DEVICE");
    let runtime = Runtime::with_host(SystemHost, RuntimeOptions::default());
    let mut context = runtime.context();
    let ml = MlEnv {
        root: Some(PathBuf::from(env("MOQUI_IMAGE_ROOT", "/mnt/bigdisk"))),
        device: moqui_ml::device::device(kind).expect("the test device"),
        logger: Arc::new(|_, text| println!("  {text}")),
        lib_roots: vec![PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework/ml")],
        map_weights: true,
        others: Vec::new(),
    };
    install(&mut context, ml).expect("ec.ml installs");
    let taken = Rc::new(RefCell::new(Vec::new()));
    let kept = Rc::clone(&taken);
    let take = context
        .new_function(FunctionOptions::new("take").length(1), move |scope: &mut Scope<'_>| {
            let array = scope.arg(0);
            let object = array.as_object().expect("an array");
            let view = scope.typed_array_view(object).expect("a view").expect("a typed array");
            let bytes = scope.with_array_buffer_bytes(&view.buffer, <[u8]>::to_vec);
            kept.borrow_mut().extend(bytes.expect("its bytes"));
            Ok(Value::Undefined)
        })
        .expect("a function");
    let global = context.global_object().expect("the global object");
    let name = PropertyKey::from_js_string(JsString::from_static("take"));
    context
        .set_property(&global, &name, Value::Object(take.into_object()))
        .expect("take");
    let models = env("MOQUI_IMAGE_MODELS", "/mnt/bigdisk/models");
    let gguf = env("MOQUI_VIDEO_GGUF", "FastWan2.2-TI2V-5B-q8_0.gguf");
    let source = format!(
        r#"
const Z = ec.ml.require("wan_video.js")
const started = Date.now()
const m = Z.load({{files: {{}}}}, {{
    encoder_file: "{models}/city96/umt5-xxl-encoder-gguf/umt5-xxl-encoder-Q4_K_M.gguf", encoder_device: "cpu",
    tokenizer_file: "{models}/FastVideo/FastWan2.2-TI2V-5B-FullAttn-Diffusers/tokenizer/tokenizer.json",
    transformer_file: "{models}/Green-Sky/FastWan2.2-TI2V-5B-FullAttn-GGUF/{gguf}",
    decoder_file: "{models}/YiYiXu/taew2_2-diffusers/diffusion_pytorch_model.safetensors"
}})
ec.logger.info(`loaded in ${{Date.now() - started}} ms`)
{source}
"#
    );
    let json = match context.eval(&source) {
        Ok(Value::String(s)) => serde_json::from_str(&s.to_utf8_lossy()).expect("the script's JSON"),
        Ok(other) => panic!("not a string: {:?}", context.print_value(&other)),
        Err(RuntimeError::Exception(thrown)) => panic!("{}", context.print_value(&thrown).unwrap_or_default()),
        Err(e) => panic!("{e}"),
    };
    let bytes = taken.take();
    (json, bytes)
}

/// Each part from the recording's own input: the text's state, each step's velocity, and the small decoder's frames against the
/// whole decoder's.
#[test]
#[ignore = "needs the real weights"]
fn agrees_with_diffusers() {
    let reference = env(
        "MOQUI_VIDEO_REF",
        "/mnt/bigdisk/worktrees/image-ref/out/fastwan-480.safetensors",
    );
    let (seen, _) = run(&format!(
        r#"
const ref = ec.ml.load("{reference}", {{device: "cpu"}})
const seen = {{}}
const differ = (name, got, want) => ec.ml.scope(() => {{
    const a = got.float().to("cpu").reshape(-1)
    const b = want.float().to("cpu").reshape(-1)
    if (a.numel() !== b.numel()) throw new Error(`${{name}}: ${{got.shape}} for ${{want.shape}}`)
    seen[name] = a.mul(b).sum().item() / Math.sqrt(a.square().sum().item() * b.square().sum().item())
    ec.logger.info(`${{name}}: cosine ${{seen[name].toFixed(6)}}`)
}})
const theirs = (name, x) => {{ differ(name, x, ref.get(name)); return name === "latent" ? null : ref.get(name).to(x.device) }}
const [latents, , h, w] = ref.shape("noise0")
const frames = []
Z.generate_video(m, {prompt}, {{
    width: w * 16, height: h * 16, frames: (latents - 1) * 4 + 1, on_tensor: theirs, noises: [0, 1, 2].map(i => ref.get(`noise${{i}}`).to(m.device))
}}, part => {{ if (part.pixels) frames.push(ec.ml.keep(ec.ml.tensor(part.pixels, {{device: "cpu", shape: [part.frames, h * 16, w * 16, 3]}}))) }})
differ("frames", ec.ml.cat(frames, 0).permute(0, 3, 1, 2).float().div(127.5).sub(1), ref.get("video"))
JSON.stringify(seen)
"#,
        prompt = serde_json::Value::from(PROMPT)
    ));
    let checks = [
        ("text", 0.98),
        ("velocity0", 0.999),
        // diffusers' own with its weights rounded to 8 bits has 0.958 and 0.988 here
        ("velocity1", 0.93),
        ("velocity2", 0.96),
        ("latent", 0.99),
        // the small decoder's to the whole one's
        ("frames", 0.98),
    ];
    for (name, least) in checks {
        assert!(seen[name].as_f64().expect("a cosine") > least, "{name}: {seen}");
    }
}

/// The recording's prompt.
const PROMPT: &str =
    "A red fox trots through fresh snow at the edge of a pine forest, morning light, the camera follows from the side";

/// A clip from a prompt, its times printed and its frames kept.
#[test]
#[ignore = "needs the real weights"]
fn makes_a_clip() {
    let size = env("MOQUI_VIDEO", "832x480x81");
    let sides: Vec<usize> = size.split('x').map(|n| n.parse().expect("MOQUI_VIDEO")).collect();
    let [width, height, frames] = sides[..] else {
        panic!("MOQUI_VIDEO: {size}")
    };
    let (made, pixels) = run(&format!(
        r#"
JSON.stringify(Z.generate_video(m, {prompt}, {{width: {width}, height: {height}, frames: {frames}, seed: 42}},
    part => {{ if (part.pixels) take(part.pixels); else ec.logger.info(JSON.stringify(part)) }}))
"#,
        prompt = serde_json::Value::from(env("MOQUI_VIDEO_PROMPT", PROMPT)),
    ));
    println!("{made}");
    assert_eq!(pixels.len(), width * height * 3 * frames);
    let out = PathBuf::from(env("MOQUI_IMAGE_OUT", env!("CARGO_TARGET_TMPDIR"))).join(format!("fastwan-{size}.rgb"));
    std::fs::write(&out, pixels).expect("the clip is written");
    println!("{}", out.display());
}
