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

//! MiniCPM-o 5.5's eyes and ears (`ml/lib/minicpm_o.js`) against its makers' code, and the model that chats with them
//! (`ml/minicpm_o.js`). `testdata/gen/minicpm_o.py` makes `testdata/minicpm_o/media.json`.
//!
//! How a picture is cut and where its tokens lie needs no weights. The rest is opt-in, on the published files:
//! `MOQUI_MINICPM_O=<dir> MOQUI_ML_TEST_DEVICE=cuda:0 cargo test --release -p moqui-ml --features cuda --test minicpm_o --
//! --ignored --nocapture` (`vulkan:0`; `cpu` for the encoders alone).

mod common;

use std::path::{Path, PathBuf};

use common::js::{runtime_of, Js_, TempDir};
use moqui_ml::device::DeviceKind;
use serde_json::{json, Value};

fn testdata(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata").join(name)
}

fn reference() -> Value {
    serde_json::from_slice(&std::fs::read(testdata("minicpm_o/media.json")).unwrap()).unwrap()
}

fn runtime(root: &Path, device: DeviceKind) -> Js_ {
    let js = runtime_of(root, common::device(device), 6000);
    js.json("globalThis.M = ec.ml.require('lib/minicpm_o.js'); return 1");
    js
}

/// The size a picture is seen at, the slices it is cut in, and each token's position on the canvas they share, for
/// pictures of many shapes: the makers' own.
#[test]
fn pictures_are_cut_and_laid_out_as_the_makers_do() {
    let dir = TempDir::new("minicpm-o");
    let js = runtime(&dir.0, DeviceKind::Cpu);
    let reference = reference();
    let cases = reference["layouts"].as_array().unwrap();
    assert!(cases.len() >= 12);
    let mut sliced = 0;
    for case in cases {
        let got = js.json(&format!(
            "const p = M.plan({}, {}, {}); const cells = s => s && [s[1] / 56, s[0] / 56]; const c = M.canvas(cells(p.whole), \
             p.grid, cells(p.slice)); return {{...p, ...c}}",
            case["size"][0], case["size"][1], case["slices"]
        ));
        for part in ["whole", "grid", "slice", "advance"] {
            assert_eq!(got[part], case[part], "{part} of {}", case["size"]);
        }
        sliced += usize::from(!got["grid"].is_null());
        // theirs from the picture's base, time, rows and columns apart
        let at = |i: usize, axis: usize| got["positions"][3 * i + axis].as_i64().unwrap();
        for axis in 0..3 {
            let want = case["positions"][axis].as_array().unwrap();
            assert_eq!(got["positions"].as_array().unwrap().len(), 3 * want.len());
            for (i, want) in want.iter().enumerate() {
                assert_eq!(at(i, axis), want.as_i64().unwrap(), "token {i} of {}", case["size"]);
            }
        }
    }
    assert!(
        sliced >= 6 && sliced < cases.len(),
        "{sliced} of {} sliced",
        cases.len()
    );
    for case in reference["sounds"].as_array().unwrap() {
        let got = js.json(&format!("return M.tokens_of({})", case[0]));
        assert_eq!(got, case[1], "{} samples", case[0]);
    }
}

fn weights() -> PathBuf {
    PathBuf::from(std::env::var_os("MOQUI_MINICPM_O").expect("MOQUI_MINICPM_O"))
}

fn device() -> DeviceKind {
    DeviceKind::parse(&std::env::var("MOQUI_ML_TEST_DEVICE").expect("MOQUI_ML_TEST_DEVICE")).unwrap()
}

const VISION: &str = "vision/MiniCPM-o-5_5-vision-F16.gguf";
const AUDIO: &str = "audio/MiniCPM-o-5_5-audio-F16.gguf";
const BODY: &str = "MiniCPM-o-5_5-Q4_K_M.gguf";

fn picture() -> Vec<u8> {
    std::fs::read(testdata("minicpm_o/page.png")).unwrap()
}

fn speech() -> Vec<u8> {
    std::fs::read(testdata("audio/fogg16k.wav")).unwrap()
}

/// A picture seen whole and in slices, and speech, encoded as the makers' towers do.
#[test]
#[ignore = "needs MiniCPM-o 5.5's encoders, 1.7 GB"]
fn the_encoders_give_the_makers_embeddings() {
    let device = device();
    let js = runtime(&weights(), device);
    let reference = reference();
    let dtypes: &[(&str, f64)] = match device {
        DeviceKind::Cpu => &[("float32", 1e-4)],
        _ => &[("float32", 1e-3), ("float16", 0.01)],
    };
    for (dtype, within) in dtypes {
        js.json(&format!(
            "globalThis.S = M.load({{vision: '{VISION}', audio: '{AUDIO}'}}, {{vision_dtype: '{dtype}', audio_dtype: '{dtype}'}}); \
             return 1"
        ));
        for case in reference["embeddings"].as_array().unwrap() {
            let slices = &case["slices"];
            let (bytes, made) = match slices.is_null() {
                true => (speech(), "S.sound(new Uint8Array(b))".to_string()),
                false => (picture(), format!("S.picture(new Uint8Array(b), {{slices: {slices}}})")),
            };
            let bytes: Vec<f32> = bytes.iter().map(|b| f32::from(*b)).collect();
            let got = js.call_json(
                "b",
                &format!(
                    "const p = {made}; const from = Date.now(); let turns = 1; while (!p.run(0)) turns++; const [s] = p.spans; \
                     return {{ms: Date.now() - from, turns, tokens: s.rows.shape[0], rows: s.rows.narrow(1, 0, 8).tolist()}}"
                ),
                &[&bytes],
            );
            assert_eq!(got["tokens"], case["tokens"]);
            let mut most = 0f64;
            for (nth, want) in case["rows"].as_object().unwrap() {
                let got = &got["rows"][nth.parse::<usize>().unwrap()];
                for (i, want) in want.as_array().unwrap().iter().enumerate() {
                    most = most.max((got[i].as_f64().unwrap() - want.as_f64().unwrap()).abs());
                }
            }
            println!(
                "{device:?} {dtype}: {} tokens (slices {slices}) in {} ms, {} turns, {most:.5} off at most",
                got["tokens"], got["ms"], got["turns"]
            );
            assert!(most < *within, "{most} off");
        }
    }
}

/// Speech heard a second at a time, past the half minute the encoder can hold, as the makers hear it.
#[test]
#[ignore = "needs MiniCPM-o 5.5's encoders, 1.7 GB"]
fn it_hears_a_live_sound_as_the_makers_do() {
    let device = device();
    let js = runtime(&weights(), device);
    let live = &reference()["live"];
    let dtypes: &[(&str, f64)] = match device {
        DeviceKind::Cpu => &[("float32", 1e-3)],
        _ => &[("float32", 1e-3), ("float16", 0.02)],
    };
    let bytes: Vec<f32> = speech().iter().map(|b| f32::from(*b)).collect();
    for (dtype, within) in dtypes {
        let got = js.call_json(
            "b",
            &format!(
                "const pcm = ec.ml.audio.decode(new Uint8Array(b), {{rate: 16000}}).to_array(); const s = M.load({{audio: '{AUDIO}'}}, {{audio_dtype: '{dtype}'}}); const ear = s.listen(); let off = 0; const took = []; \
                 const want = new Map({live}); let checked = 0; for (let i = 0; i < 34; i++) {{ const now = Float32Array.from({{length: \
                 16000}}, (_, at) => pcm[(i * 16000 + at) % pcm.length]); const from = Date.now(); const rows = ear.hear(now); \
                 took.push(Date.now() - from); if (want.has(i)) [0, 5, 9].forEach((t, nth) => rows.narrow(0, t, 1).narrow(1, 0, \
                 8).tolist()[0].forEach((v, at) => {{ checked++; off = Math.max(off, Math.abs(v - want.get(i)[nth][at])) }})); rows.dispose() }} \
                 ear.end(); return {{off, checked, first: took[0], last: took.slice(-3)}}"
            ),
            &[&bytes],
        );
        println!("{device:?} {dtype}: {got}");
        assert_eq!(got["checked"], 8 * 3 * live.as_array().unwrap().len());
        assert!(got["off"].as_f64().unwrap() < *within);
    }
}

/// The whole model by its script: a picture, a word said to it, both kept in a conversation that goes on, a video of
/// frames with sound, and what it refuses.
#[test]
#[ignore = "needs MiniCPM-o 5.5's files, 23 GB, and a GPU"]
fn it_chats_about_what_it_sees_and_hears() {
    use moqui_ml::session::{Engine, EngineConfig, EngineHooks, Mode, ModelSpec, Request, Response};

    let dir = weights();
    let scripts = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework/ml");
    let files = [BODY, VISION, AUDIO];
    // `none` for one card alone
    let second = std::env::var("MOQUI_QWEN4_SECOND_DEVICE").unwrap_or("auto".to_string());
    let size = |name: &&str| std::fs::metadata(dir.join(name)).unwrap().len();
    let spec = ModelSpec {
        id: "minicpm-o".to_string(),
        mode: Mode::Chat,
        script: scripts.join("minicpm_o.js"),
        script_sha256: None,
        settings: json!({"places_itself": true, "max_tokens": 16384, "contexts": 1, "batches": true, "second_device": second}),
        dir: dir.clone(),
        files: files.map(str::to_string).to_vec(),
        file_sha256: Vec::new(),
        file_loads: Vec::new(),
        need: moqui_ml::store::need::Need {
            weights_bytes: files.iter().map(size).sum(),
            working_bytes: 8 << 30,
            exact: true,
        },
        dtype: None,
        device: None,
        lib_roots: vec![scripts],
    };
    let config = EngineConfig {
        max_concurrent: 1,
        device: device(),
        ..EngineConfig::default()
    };
    let engine = Engine::new(config, EngineHooks::default());
    let from = std::time::Instant::now();
    let session = engine.open(&spec, "test", json!({})).expect("opens");
    println!("open in {:.1?}", from.elapsed());
    match session.call(Request::Info) {
        Ok(Response::Info(info)) => println!("{info}"),
        other => panic!("{other:?}"),
    }
    let ask = |messages: Value, files: &[Vec<u8>], cache: &str| {
        let request = Request::Generate {
            messages,
            options: json!({"temperature": 0, "max_tokens": 200, "cache": cache, "enable_thinking": false}),
            images: files.to_vec(),
        };
        match session.call(request) {
            Ok(Response::Generated { result, .. }) => {
                println!("{}\n  {} {}", result["text"], result["usage"], result["timings"]);
                Ok(result)
            }
            Err(error) => Err(error.to_string()),
            other => panic!("{other:?}"),
        }
    };
    let text = |answer: &Value| answer["text"].as_str().unwrap().to_lowercase();

    let mut talk = vec![json!({"role": "user", "content": [{"type": "image", "image": 0},
        {"type": "text", "text": "Copy the text in this picture."}]})];
    let first = ask(json!(talk), &[picture()], "talk").unwrap();
    for part in ["4711", "92.85", "march 14", "paid in part"] {
        assert!(text(&first).contains(part), "{part}: {first}");
    }
    talk.push(json!({"role": "assistant", "content": first["text"]}));
    talk.push(json!({"role": "user", "content": [{"type": "audio", "audio": 1},
        {"type": "text", "text": "Write down what this voice says, word for word."}]}));
    let second = ask(json!(talk), &[picture(), speech()], "talk").unwrap();
    assert!(text(&second).contains("phileas fogg"), "{second}");
    assert!(!text(&second).contains("<|"), "a mark in the text: {second}");
    // the picture was in the kept conversation, by its name and not by its tokens alone
    assert!(second["usage"]["cached"].as_u64().unwrap() > 300, "{second}");

    let video = json!([{"role": "user", "content": [{"type": "video", "frames": [0, 0, 0], "audio": 1},
        {"type": "text", "text": "Who is spoken of in this video? Answer with the name."}]}]);
    let third = ask(video, &[picture(), speech()], "video").unwrap();
    assert!(text(&third).contains("fogg"), "{third}");

    let part = |part: Value| json!([{"role": "user", "content": [part]}]);
    let why = ask(part(json!({"type": "image", "image": 0})), &[vec![1, 2, 3]], "no").unwrap_err();
    assert!(why.contains("image refused: image 1: "), "{why}");
    let why = ask(part(json!({"type": "audio", "audio": 0})), &[vec![1, 2, 3]], "no").unwrap_err();
    assert!(why.contains("request refused: a sound: "), "{why}");
    let after = ask(json!([{"role": "user", "content": "Say hello."}]), &[], "no").unwrap();
    assert!(text(&after).contains("hello"), "{after}");
}
