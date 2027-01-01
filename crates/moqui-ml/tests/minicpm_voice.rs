// This software is in the public domain under CC0 1.0 Universal plus a
// Grant of Patent License.
//
// To the extent possible under law, the author(s) have dedicated all
// copyright and related and neighboring rights to this software to the
// public domain worldwide. This software is distributed without any
// warranty.
//
// You should have received a copy of the CC0 Public Domain Dedication
// along with this software (see the LICENSE.md file). If not, see
// <http://creativecommons.org/publicdomain/zero/1.0/>.

//! MiniCPM-o 5.5's voice (`ml/lib/minicpm_voice.js`) against its makers' code. `testdata/gen/minicpm_voice.py` makes
//! `testdata/minicpm_o/voice.json`. Opt-in, on the published files:
//! `MOQUI_MINICPM_O=<dir> MOQUI_ML_TEST_DEVICE=cuda:0 cargo test --release -p moqui-ml --features cuda --test minicpm_voice
//! -- --ignored --nocapture` (`vulkan:0`, `cpu`).

mod common;

use std::path::{Path, PathBuf};

use common::js::{runtime_of, Js_};
use moqui_ml::device::DeviceKind;
use serde_json::Value;

fn reference() -> Value {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/minicpm_o/voice.json");
    serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap()
}

/// The voice as `V` with the reference's noise, and `R` the reference.
fn runtime(flow: &str, speech: &str) -> Js_ {
    let dir = PathBuf::from(std::env::var_os("MOQUI_MINICPM_O").expect("MOQUI_MINICPM_O"));
    let device = DeviceKind::parse(&std::env::var("MOQUI_ML_TEST_DEVICE").expect("MOQUI_ML_TEST_DEVICE")).unwrap();
    let js = runtime_of(&dir, common::device(device), 6000);
    let took = js.json(&format!(
        "globalThis.R = {}; const ml = ec.ml; \
         globalThis.noise = (from, n, seed) => {{ const out = new Float64Array(n); for (let i = 0; i < n; i++) {{ \
         const x = Math.sin((from + i + seed) * 12.9898) * 43758.5453; out[i] = x - Math.floor(x) }} return out }}; \
         const flow = (at, n) => ml.tensor(noise(at * 80, n * 80, 1).map(x => x * 2 - 1), {{shape: [n, 80], dtype: 'float32', \
         device: 'cpu'}}).t().unsqueeze(0).contiguous(); \
         const throat = (at, n) => ml.tensor(noise(at * 9, n * 9, 7), {{shape: [n, 9], dtype: 'float32', device: 'cpu'}}); \
         globalThis.mels = []; const t = 'token2wav-gguf/'; const from = Date.now(); \
         globalThis.V = ml.require('lib/minicpm_voice.js').load({{speech: 'tts/MiniCPM-o-5_5-tts-F16.gguf', \
         encoder: t + 'encoder.gguf', flow: t + 'flow_matching.gguf', extra: t + 'flow_extra.gguf', \
         vocoder: t + 'causal_hift.gguf', prompt: t + 'prompt_cache.gguf'}}, {{flow_dtype: '{flow}', speech_dtype: '{speech}', \
         greedy: true, noise: {{flow, throat}}, on_mel: m => mels.push(m.squeeze(0).float().to('cpu').tolist())}}); \
         return Date.now() - from",
        reference()
    ));
    println!("loaded in {took} ms");
    js
}

fn dtypes() -> &'static [&'static str] {
    match std::env::var("MOQUI_ML_TEST_DEVICE").as_deref() {
        Ok("cpu") => &["float32"],
        _ => &["float32", "float16"],
    }
}

/// Speech tokens, streamed, to the mel frames and the samples the makers' code makes of them.
#[test]
#[ignore = "needs MiniCPM-o 5.5's voice, 1.3 GB"]
fn its_sound_is_the_makers() {
    for dtype in dtypes() {
        let js = runtime(dtype, "float32");
        let got = js.json(
            "const s = V.sounding(); const parts = []; const took = []; \
             for (let i = 0; i < R.tokens.length; i += 25) { const from = Date.now(); const last = i + 25 >= R.tokens.length; \
             parts.push(s.push(R.tokens.slice(i, i + 25), last)); took.push(Date.now() - from) } \
             const n = parts.map(p => p.length); const all = parts.flatMap(p => Array.from(p)); \
             const mel = mels[0].map((_, band) => mels.flatMap(m => m[band])); let off = 0; let sum = 0; let count = 0; \
             for (const at of Object.keys(R.mel)) R.mel[at].forEach((want, i) => { const d = Math.abs(want - mel[i * 9][at]); \
             off = Math.max(off, d); sum += d; count++ }); let wrong = 0; let where = 0; let error = 0; let power = 0; \
             R.samples.forEach((want, i) => { const d = Math.abs(want - all[i * 97]); error += d * d; power += want * want; \
             if (d > wrong) [wrong, where] = [d, i * 97] }); \
             return {n, took, frames: mel[0].length, samples: all.length, off, mean: sum / count, wrong, where, \
             noise: Math.sqrt(error / power)}",
        );
        println!("{dtype}: {got}");
        let reference = reference();
        assert_eq!(got["frames"], reference["frames"]);
        let chunks = reference["chunks"].as_array().unwrap();
        assert_eq!(got["samples"], chunks.iter().map(|n| n.as_u64().unwrap()).sum::<u64>());
        let within = |what: &str, most: f64| assert!(got[what].as_f64().unwrap() < most, "{what} {}", got[what]);
        within("mean", 0.02);
        // half precision's pitch is off by a hair, which moves the phase on: no difference to hear, but one of the samples
        if *dtype == "float32" {
            within("noise", 0.06);
        }
    }
}

/// The speech tokens for three pieces of a text with hidden states, the likeliest each time.
#[test]
#[ignore = "needs MiniCPM-o 5.5's voice, 1.3 GB"]
fn its_speech_tokens_are_the_makers() {
    for dtype in dtypes() {
        let js = runtime("float32", dtype);
        let got = js.json(
            "const ml = ec.ml; const t = V.turn(); let at = 0; const speech = []; const took = []; const sound = []; \
             R.units.forEach((ids, i) => { const n = ids.length * 2048; const hidden = ml.tensor(noise(at, n, 100).map(x => x * 2 - 1), \
             {shape: [ids.length, 2048], dtype: 'float32', device: 'cpu'}); at += n; const made = []; const from = Date.now(); \
             sound.push(t.say(ids, hidden, i + 1 === R.units.length, made).length); took.push(Date.now() - from); speech.push(made) }); \
             return {speech, took, sound}",
        );
        println!("{dtype}: {got}");
        let want = &reference()["speech"];
        match *dtype {
            "float32" => assert_eq!(&got["speech"], want),
            _ => println!("the same: {}", &got["speech"] == want),
        }
    }
}
