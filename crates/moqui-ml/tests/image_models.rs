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

//! Z-Image-Turbo (`z_image.js`) and FLUX.2 klein 4B (`flux2_klein.js`, plans/archive/Image-Generation.md) on the real weights
//! against diffusers' tensors, opt-in since the files are over 9 GB:
//! `cargo test -p moqui-ml --release --features cuda --test image_models -- --ignored --nocapture --test-threads 1`.
//!
//! - `MOQUI_IMAGE_MODELS` is the directory of the models (`<publisher>/<repository>/`), `MOQUI_IMAGE_REF` a recording
//!   of `testdata/gen/z_image.py` (noise, the prompt's state, each step's velocity, the latent and the image) and
//!   `MOQUI_IMAGE_GGUF` the transformer's file (`z-image-turbo-Q8_0.gguf`).
//! - klein's are `MOQUI_KLEIN_REF` (`testdata/gen/flux2_klein.py`) and `MOQUI_KLEIN_GGUF` (`flux-2-klein-4b-Q8_0.gguf`).
//! - `MOQUI_ML_TEST_DEVICE` is the device (`cuda:0`), `MOQUI_IMAGE_CONF` more settings of the script as JSON
//!   (`{"encoder_device": "cpu", "vae_tile": 512}`), `MOQUI_IMAGE_OUT` where the images go.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use moqui_ml::device::DeviceKind;
use moqui_ml::js::{install, MlEnv};
use quickjs_oxide::engine::api::core::{Runtime, RuntimeError, RuntimeOptions, SystemHost, Value};

const PROMPT: &str =
    "A red fox reading a newspaper at a small cafe table in the rain, a sign behind it says \\\"OPEN LATE\\\", \
                      film photograph";

fn env(name: &str, or: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| or.to_string())
}

fn ml_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework/ml")
}

/// The value of `source` as JSON, run with `ec` over the files under `root`.
fn run(root: &Path, source: &str) -> serde_json::Value {
    let kind = DeviceKind::parse(&env("MOQUI_ML_TEST_DEVICE", "cuda:0")).expect("MOQUI_ML_TEST_DEVICE");
    let runtime = Runtime::with_host(SystemHost, RuntimeOptions::default());
    let mut context = runtime.context();
    let ml = MlEnv {
        root: Some(root.to_path_buf()),
        device: moqui_ml::device::device(kind).expect("the test device"),
        logger: Arc::new(|_, text| println!("  {text}")),
        lib_roots: vec![ml_dir()],
        map_weights: true,
        others: Vec::new(),
    };
    install(&mut context, ml).expect("ec.ml installs");
    match context.eval(source) {
        Ok(Value::String(s)) => serde_json::from_str(&s.to_utf8_lossy()).expect("the script's JSON"),
        Ok(other) => panic!("not a string: {:?}", context.print_value(&other)),
        Err(RuntimeError::Exception(thrown)) => panic!("{}", context.print_value(&thrown).unwrap_or_default()),
        Err(e) => panic!("{e}"),
    }
}

/// The script's start: the model `m`, the recording `ref`, and `differ(name, got)` between them.
fn prelude(models: &Path) -> String {
    let gguf = env("MOQUI_IMAGE_GGUF", "z-image-turbo-Q8_0.gguf");
    prelude_with(models, &models.join("unsloth/Z-Image-Turbo-GGUF").join(gguf))
}

/// [`prelude`] with the transformer of a file.
fn prelude_with(models: &Path, transformer: &Path) -> String {
    let (models, transformer) = (models.display(), transformer.display());
    prelude_of(
        "z_image.js",
        &format!(
            r#"{{
    encoder_file: "{models}/Qwen/Qwen3-4B-GGUF/Qwen3-4B-Q4_K_M.gguf",
    transformer_file: "{transformer}",
    vae_file: "{models}/Tongyi-MAI/Z-Image-Turbo/vae/diffusion_pytorch_model.safetensors",
    vae_config: "{models}/Tongyi-MAI/Z-Image-Turbo/vae/config.json"
}}"#
        ),
    )
}

/// klein's.
fn klein_prelude(models: &Path) -> String {
    let gguf = env("MOQUI_KLEIN_GGUF", "flux-2-klein-4b-Q8_0.gguf");
    let models = models.display();
    prelude_of(
        "flux2_klein.js",
        &format!(
            r#"{{
    encoder_file: "{models}/Qwen/Qwen3-4B-GGUF/Qwen3-4B-Q4_K_M.gguf",
    transformer_file: "{models}/unsloth/FLUX.2-klein-4B-GGUF/{gguf}",
    vae_file: "{models}/black-forest-labs/FLUX.2-klein-4B/vae/diffusion_pytorch_model.safetensors",
    vae_config: "{models}/black-forest-labs/FLUX.2-klein-4B/vae/config.json"
}}"#
        ),
    )
}

fn prelude_of(script: &str, files: &str) -> String {
    let conf = env("MOQUI_IMAGE_CONF", "{}");
    format!(
        r#"
const Z = ec.ml.require("{script}")
const V = ec.ml.require("lib/autoencoder_kl.js")
const conf = Object.assign({files}, {conf})
let ref = null
const started = Date.now()
const m = Z.load({{files: {{}}}}, conf)
ec.logger.info(`loaded in ${{Date.now() - started}} ms`)
const seen = {{}}
const differ = (name, got) => ec.ml.scope(() => {{
    const a = got.float().to("cpu").reshape(-1)
    const b = ref.get(name).float().reshape(-1)
    if (a.numel() !== b.numel()) throw new Error(`${{name}}: ${{got.shape}} for ${{ref.shape(name)}}`)
    const relative = a.sub(b).square().sum().sqrt().item() / b.square().sum().sqrt().item()
    const cosine = a.mul(b).sum().item() / Math.sqrt(a.square().sum().item() * b.square().sum().item())
    seen[name] = {{relative, cosine}}
    ec.logger.info(`${{name}}: relative ${{relative.toExponential(2)}}, cosine ${{cosine.toFixed(6)}}`)
}})
const stats = (name, x) => ec.ml.scope(() => {{
    const f = x.float()
    ec.logger.info(`${{name}} ${{x.shape}}: mean ${{f.mean().item().toFixed(4)}}, deviation ${{f.std().item().toFixed(4)}}`)
}})
const on = name => ref.get(name).to(m.device)
"#
    )
}

fn files() -> (PathBuf, PathBuf, PathBuf) {
    let models = PathBuf::from(env("MOQUI_IMAGE_MODELS", "/mnt/bigdisk/models"));
    let reference = PathBuf::from(env(
        "MOQUI_IMAGE_REF",
        "/mnt/bigdisk/worktrees/image-ref/out/zimage-Q8_0-512-f32.safetensors",
    ));
    // the nearest directory that has both
    let root = models
        .ancestors()
        .find(|a| reference.starts_with(a))
        .expect("a common directory")
        .to_path_buf();
    (root, models, reference)
}

/// Each part fed the reference's own input: the encoder's state, one step from the reference's noise and text, and the
/// decoder on the reference's latent.
#[test]
#[ignore = "needs the real weights"]
fn agrees_with_diffusers() {
    let (root, models, reference) = files();
    let source = prelude(&models)
        + &format!(
            r#"
ref = ec.ml.load("{}", {{device: "cpu"}})
const size = ref.shape("image")[2]
Z.generate_image(m, "{PROMPT}", {{width: size, height: size, on_tensor: (n, x) => n === "text" && differ(n, x)}}, () => false)
Z.generate_image(m, "{PROMPT}", {{
    width: size, height: size, text: on("text").unsqueeze(0), noise: on("noise"),
    on_tensor: (n, x) => n !== "text" && differ(n, x)
}})
ec.ml.scope(() => differ("image", V.decode(m.vae, on("latent").div(m.vae_scale).add(m.vae_shift))))
JSON.stringify(seen)
"#,
            reference.display()
        );
    let seen = run(&root, &source);
    let cosine = |name: &str| seen[name]["cosine"].as_f64().expect("a cosine");
    assert!(cosine("velocity0") > 0.999, "the first step: {}", seen["velocity0"]);
    assert!(cosine("image") > 0.9999, "the decoder: {}", seen["image"]);
}

/// Writes a result's image to `path`, and gives what the result says beside it. A flat one fails.
fn save(result: &serde_json::Value, size: u32, path: &Path) -> String {
    let mut shown = result.clone();
    shown.as_object_mut().expect("an object").remove("pixels");
    let pixels: Vec<u8> = result["pixels"]
        .as_str()
        .expect("pixels")
        .chars()
        .map(|c| (c as u32 - 256) as u8)
        .collect();
    let mean = pixels.iter().map(|p| f64::from(*p)).sum::<f64>() / pixels.len() as f64;
    let square = pixels.iter().map(|p| (f64::from(*p) - mean).powi(2)).sum::<f64>() / pixels.len() as f64;
    image::save_buffer(path, &pixels, size, size, image::ExtendedColorType::Rgb8).expect("the image is saved");
    let deviation = square.sqrt();
    assert!(
        deviation > 10.0,
        "a flat image: mean {mean:.1}, deviation {deviation:.1}"
    );
    format!("{shown} in {}", path.display())
}

/// An image of `MOQUI_IMAGE_SIZE` (1024) from the prompt alone, its times printed and the image kept to look at.
#[test]
#[ignore = "needs the real weights"]
fn makes_an_image() {
    let (root, models, _) = files();
    let size: u32 = env("MOQUI_IMAGE_SIZE", "1024").parse().expect("MOQUI_IMAGE_SIZE");
    let out = PathBuf::from(env("MOQUI_IMAGE_OUT", env!("CARGO_TARGET_TMPDIR")));
    let source = prelude(&models)
        + &format!(
            r#"
const results = []
for (let i = 0; i < 2; i++) {{
    const r = Z.generate_image(m, "{PROMPT}", {{width: {size}, height: {size}, seed: 42, on_tensor: i === 0 ? stats : null}})
    r.pixels = Array.from(r.pixels, b => String.fromCharCode(b + 256)).join("")
    results.push(r)
}}
JSON.stringify(results)
"#
        );
    let started = Instant::now();
    let results = run(&root, &source);
    println!("both in {:.1?}", started.elapsed());
    for (i, r) in results.as_array().expect("two results").iter().enumerate() {
        println!("{i}: {}", save(r, size, &out.join(format!("z_image-{size}-{i}.png"))));
    }
    assert_eq!(results[0]["pixels"], results[1]["pixels"], "one seed gives one image");
}

/// The script's arithmetic without the rounding of quantized weights: the first step of the model cut to its first
/// layers in f32 (`testdata/gen/z_image_cut.py`, whose two files are in `MOQUI_IMAGE_CUT`).
#[test]
#[ignore = "needs the real weights"]
fn a_dense_cut_agrees_with_diffusers() {
    let cut = PathBuf::from(env("MOQUI_IMAGE_CUT", "/mnt/bigdisk/worktrees/image-ref/out"));
    let (root, models, _) = files();
    let source = prelude_with(&models, &cut.join("cut4.safetensors"))
        + &format!(
            r#"
ref = ec.ml.load("{}", {{device: "cpu"}})
Z.generate_image(m, "A red fox", {{
    width: 512, height: 512, text: on("text").unsqueeze(0), noise: on("noise"),
    on_tensor: (n, x) => n === "velocity0" && differ(n, x)
}}, ({{step}}) => step < 1)
JSON.stringify(seen)
"#,
            cut.join("cut4-ref.safetensors").display()
        );
    let seen = run(&root, &source);
    let relative = seen["velocity0"]["relative"].as_f64().expect("a difference");
    assert!(relative < 1e-4, "{seen}");
}

/// klein's first step, and an edit's, from the reference's own noise and text; the image to edit is the reference's.
#[test]
#[ignore = "needs the real weights"]
fn klein_agrees_with_diffusers() {
    let (root, models, _) = files();
    let reference = env(
        "MOQUI_KLEIN_REF",
        "/mnt/bigdisk/worktrees/image-ref/out/klein-Q8_0-512.safetensors",
    );
    let source = klein_prelude(&models)
        + &format!(
            r#"
ref = ec.ml.load("{reference}", {{device: "cpu"}})
const size = ref.shape("image")[2]
const asked = (prefix, more) => Object.assign({{
    width: size, height: size, text: on(prefix + "text").unsqueeze(0), noise: on("noise"),
    on_tensor: (n, x) => n !== "text" && differ(prefix + n.replace("reference0", "reference"), x)
}}, more)
Z.generate_image(m, "", asked("", {{}}))
Z.generate_image(m, "", asked("edit.", {{images: [on("image").clamp(-1, 1)]}}))
JSON.stringify(seen)
"#
        );
    let seen = run(&root, &source);
    let cosine = |name: &str| seen[name]["cosine"].as_f64().expect("a cosine");
    for name in ["velocity0", "edit.reference", "edit.velocity0", "edit.image"] {
        assert!(cosine(name) > 0.999, "{name}: {}", seen[name]);
    }
}

/// An image of 1024 by 1024, then an edit of it, their times printed and both kept to look at.
#[test]
#[ignore = "needs the real weights"]
fn klein_makes_and_edits_an_image() {
    let (root, models, _) = files();
    let size: u32 = env("MOQUI_IMAGE_SIZE", "1024").parse().expect("MOQUI_IMAGE_SIZE");
    // how many times the image is given, to see what the most images take
    let given: u32 = env("MOQUI_KLEIN_IMAGES", "1").parse().expect("MOQUI_KLEIN_IMAGES");
    let out = PathBuf::from(env("MOQUI_IMAGE_OUT", env!("CARGO_TARGET_TMPDIR")));
    let source = klein_prelude(&models)
        + &format!(
            r#"
const results = []
const keep = r => {{
    r.pixels = Array.from(r.pixels, b => String.fromCharCode(b + 256)).join("")
    results.push(r)
}}
let made = null
const first = {{width: {size}, height: {size}, seed: 42, on_tensor: (n, x) => {{ if (n === "image") made = ec.ml.keep(x.float().to("cpu").clamp(-1, 1)) }}}}
ec.ml.scope(() => {{
    keep(Z.generate_image(m, "{PROMPT}", first))
    const images = Array(4).fill(made).slice(0, {given})
    keep(Z.generate_image(m, "Make it a sunny day and change the sign to say \"OPEN EARLY\"", {{width: {size}, height: {size}, seed: 42, images}}))
}})
JSON.stringify(results)
"#
        );
    let results = run(&root, &source);
    for (r, name) in results.as_array().expect("two results").iter().zip(["made", "edited"]) {
        let path = out.join(format!("klein-{size}-{name}.png"));
        println!("{name}: {}", save(r, size, &path));
    }
}
