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

//! Qwen4 beside the small models (speech, embedding, reranking) on the GPUs, on the real files of a model store
//! (opt-in: `MOQUI_ML_MODELS=<runtime/models> cargo test -p moqui-ml --release --features cuda --test qwen4_room --
//! --ignored --nocapture --test-threads 1 <name>`): what its contexts leave, what moving its layers' experts to RAM and
//! back costs, and whether speech stays live while it answers. `CUDA_VISIBLE_DEVICES=0` runs them on one GPU.

#![cfg(feature = "cuda")]

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use moqui_ml::catalog::Catalog;
use moqui_ml::device::{device, gpu_memory, DeviceKind};
use moqui_ml::ops::qwen4::{PlacementConfig, Qwen4};
use moqui_ml::session::{Chunk, Engine, EngineConfig, EngineHooks, Event, ModelSpec, Pcm, Request, Response, Session};
use moqui_ml::store::need::HeldOn;
use moqui_ml::store::Store;
use moqui_ml::tensor::{DType, Tensor};
use serde_json::{json, Value};

const GIB: f64 = (1u64 << 30) as f64;

fn env(name: &str, or: &str) -> String {
    std::env::var(name)
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| or.to_string())
}

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn ml_dir() -> PathBuf {
    crate_dir().join("../../runtime/components/base/framework/ml")
}

fn store() -> Store {
    Store::new(env("MOQUI_ML_MODELS", "runtime/models"), Vec::new())
}

/// The large model: `MOQUI_QWEN4_MODEL`, else the 3 bit one.
fn large() -> String {
    env("MOQUI_QWEN4_MODEL", "qwen4-35b-a3b-gsq-rco-iq3_s")
}

/// [`hashed_spec`], its files not hashed at the load.
fn spec(id: &str, settings: &Value) -> ModelSpec {
    ModelSpec {
        file_sha256: Vec::new(),
        ..hashed_spec(id, settings)
    }
}

/// Catalog model `id` of the store with `settings` over its own.
fn hashed_spec(id: &str, settings: &Value) -> ModelSpec {
    let text = std::fs::read_to_string(ml_dir().join("catalog.json")).expect("catalog.json");
    let catalog = Catalog::parse(&text, "framework").expect("the catalog parses");
    let entry = catalog.get(id).unwrap_or_else(|| panic!("no {id}"));
    let script = ml_dir().join(entry.script.rsplit('/').next().expect("a name"));
    let mut spec = ModelSpec::from_catalog(entry, &store(), script, HeldOn::Gpu).expect("a spec");
    spec.lib_roots = vec![ml_dir()];
    if let Some(more) = settings.as_object() {
        let own = spec.settings.as_object_mut().expect("settings");
        own.extend(more.clone());
    }
    spec
}

fn engine() -> Engine {
    Engine::new(
        EngineConfig {
            max_concurrent: 12,
            device: DeviceKind::Auto,
            call_timeout: Duration::from_secs(900),
            caller_session_share: 12,
            ..EngineConfig::default()
        },
        EngineHooks::default(),
    )
}

/// Unloads model `id` once its last session has let it go.
fn unload(engine: &Engine, id: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while engine.unload(id) == 0 {
        assert!(Instant::now() < deadline, "{id} is let go");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Each GPU's free memory, in GiB.
fn free() -> Vec<f64> {
    (0..2)
        .filter_map(|n| device(DeviceKind::Cuda(n)).ok())
        .map(|d| {
            d.synchronize().expect("the GPU waits");
            gpu_memory(&d).and_then(|m| m.available_bytes).unwrap_or(0) as f64 / GIB
        })
        .collect()
}

fn load_average() -> String {
    let text = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
    text.split(' ').take(1).collect()
}

/// A reply's text and result.
fn reply(session: &Session, messages: Value, options: Value) -> (String, Value) {
    let mut text = String::new();
    for event in session.send(Request::Generate {
        messages,
        options,
        images: Vec::new(),
    }) {
        match event {
            Event::Chunk(Chunk::Token { token }) => text.push_str(token.as_str().unwrap_or("")),
            Event::Chunk(other) => panic!("{other:?}"),
            Event::Done(Ok(Response::Generated { result, .. })) => return (text, result),
            Event::Done(other) => panic!("{other:?}"),
        }
    }
    panic!("no response")
}

fn user(text: &str) -> Value {
    json!([{"role": "user", "content": text}])
}

/// A prompt of about `tokens` tokens ending in a question.
fn long(tokens: usize) -> Value {
    let lines: String = (0..tokens / 22)
        .map(|n| {
            format!(
                "Shelf {n} of the stock room holds bin {} and is counted on day {}.\n",
                n * 7 + 3,
                n % 28 + 1
            )
        })
        .collect();
    user(&format!(
        "{lines}\nWrite a long description of the stock room, shelf by shelf."
    ))
}

/// Decoded tokens a second of a result.
fn rate(result: &Value) -> f64 {
    result["usage"]["output"].as_f64().unwrap_or(0.0) * 1000.0 / result["timings"]["decode_ms"].as_f64().unwrap_or(1.0)
}

/// The large model at 131072 tokens with 1 to 4 contexts, with and without its vision tower: its plan, what is left of
/// each GPU once every context has run, and which of the small models load beside it on the first GPU and the second.
#[test]
#[ignore = "needs the models of a store and a GPU"]
fn contexts_leave_room_for_the_small_models_on_gpu() {
    let context: usize = env("MOQUI_QWEN4_CONTEXT", "131072").parse().expect("a number");
    let kv = env("MOQUI_QWEN4_KV", "fp8");
    for vision in [true, false] {
        for contexts in 1..=4usize {
            let engine = engine();
            println!(
                "== {} contexts of {context} ({kv}), vision {vision}; free {:.2?} GiB",
                contexts,
                free()
            );
            let model = spec(
                &large(),
                &json!({"max_tokens": context, "contexts": contexts, "vision": vision, "kv_cache": kv}),
            );
            let started = Instant::now();
            let session = match engine.open(&model, "qwen4", json!({})) {
                Ok(session) => session,
                Err(e) => {
                    println!("   refused: {e}");
                    continue;
                }
            };
            let Ok(Response::Info(info)) = session.call(Request::Info) else {
                panic!("info")
            };
            println!(
                "   loaded in {:.1} s: {}",
                started.elapsed().as_secs_f64(),
                info["plan"]
            );
            println!("   after its load: free {:.2?} GiB", free());
            // a step of every context
            let mut sessions = vec![session];
            for _ in 1..contexts {
                sessions.push(engine.open(&model, "qwen4", json!({})).expect("shares it"));
            }
            std::thread::scope(|scope| {
                for (n, session) in sessions.iter().enumerate() {
                    scope.spawn(move || {
                        let o = json!({"temperature": 0, "max_tokens": 64, "cache": format!("c{n}")});
                        let (_, result) = reply(session, long(3000), o);
                        println!("   context {n}: {:.0} tok/s, {}", rate(&result), result["timings"]);
                    });
                }
            });
            println!("   after a step of each: free {:.2?} GiB", free());
            for on in [0, 1] {
                if device(DeviceKind::Cuda(on)).is_err() {
                    continue;
                }
                let mut held = Vec::new();
                for id in [
                    "qwen3-asr-0.6b",
                    "qwen3-tts-0.6b-customvoice",
                    "qwen3-embedding-0.6b",
                    "qwen3-reranker-0.6b",
                ] {
                    let mut small = spec(id, &json!({}));
                    small.device = Some(DeviceKind::Cuda(on));
                    match engine.open(&small, id, json!({})) {
                        Ok(session) => {
                            held.push(session);
                            println!("   {id} on cuda:{on}: loads; free {:.2?} GiB", free());
                        }
                        Err(e) => println!("   {id} on cuda:{on}: {e}"),
                    }
                }
                drop(held);
                for id in [
                    "qwen3-asr-0.6b",
                    "qwen3-tts-0.6b-customvoice",
                    "qwen3-embedding-0.6b",
                    "qwen3-reranker-0.6b",
                ] {
                    engine.unload(id);
                }
            }
            drop(sessions);
            engine.shutdown();
        }
    }
}

/// What a layer's experts cost to move to RAM and back on each GPU, and the model's speeds with `0`, `1`, `2`, ... of
/// them in RAM: a prompt of 2,048 tokens and 128 greedy tokens, the best of three. The greedy reply stays the same model's.
#[test]
#[ignore = "needs the models of a store and a GPU"]
fn moving_layers_on_gpu() {
    use moqui_ml::ops::qwen4::KvCache;
    let files = spec(&large(), &json!({}));
    let file = |n: &str| {
        files
            .dir
            .join(files.files.iter().find(|f| f.contains(n)).expect("a file"))
    };
    let engram = files
        .files
        .iter()
        .find(|f| f.contains("ngram") || f.contains("00002-of"))
        .expect("the engram");
    let config = PlacementConfig {
        device: "cuda:0".to_string(),
        second_device: device(DeviceKind::Cuda(1)).is_ok().then(|| "cuda:1".to_string()),
        context: env("MOQUI_QWEN4_CONTEXT", "131072").parse().expect("a number"),
        kv_cache: KvCache::Fp8,
        mtp: env("MOQUI_QWEN4_MTP", "0") == "1",
        ..PlacementConfig::default()
    };
    let started = Instant::now();
    let (mut model, plan) =
        Qwen4::load_with(&file("-00001-of-00002"), Some(&files.dir.join(engram)), &config, true).expect("loads");
    println!(
        "loaded in {:.1} s: {}",
        started.elapsed().as_secs_f64(),
        plan.describe()
    );
    let prompt: Vec<u32> = (0..2048u32).map(|n| 1000 + (n * 7919) % 50000).collect();
    let drafts = if config.mtp { 2 } else { 0 };
    let greedy = moqui_ml::ops::SampleOptions {
        temperature: 0.0,
        ..Default::default()
    };
    let run = |model: &Qwen4| {
        let (mut prompts, mut decodes) = (f64::MAX, f64::MAX);
        let mut out = Vec::new();
        for _ in 0..3 {
            let mut context = model.context(config.context, 1).expect("a context");
            let started = Instant::now();
            context.prefill(model, &prompt).expect("the prompt");
            model.device.synchronize().expect("waits");
            prompts = prompts.min(started.elapsed().as_secs_f64());
            out = context.step(model, &greedy, drafts).expect("a step");
            let (started, mut tokens) = (Instant::now(), 0);
            while tokens < 128 {
                let step = context.step(model, &greedy, drafts).expect("a step");
                tokens += step.len();
                out.extend(step);
            }
            decodes = decodes.min(started.elapsed().as_secs_f64() / tokens as f64);
        }
        println!(
            "   {} aside: prompt {:.0} tok/s, decode {:.1} tok/s; free {:.2?} GiB; load {}",
            model.aside().len(),
            prompt.len() as f64 / prompts,
            1.0 / decodes,
            free(),
            load_average()
        );
        out
    };
    let before = run(&model);
    let planned = model.aside().len();
    let most: usize = env("MOQUI_QWEN4_LAYERS", "8").parse().expect("a number");
    for n in 0..2 {
        let Ok(gpu) = device(DeviceKind::Cuda(n)) else { continue };
        println!("== from cuda:{n}, {:.2} GiB movable", model.movable(&gpu) as f64 / GIB);
        for _ in 0..most {
            if model.movable(&gpu) == 0 {
                break;
            }
            let now = gpu_memory(&gpu).and_then(|m| m.available_bytes).expect("known");
            let started = Instant::now();
            let moved = model.make_room(&gpu, now + 1).expect("moves");
            let took = started.elapsed();
            println!("   {moved} layer to RAM in {:.0} ms", took.as_secs_f64() * 1000.0);
            run(&model);
        }
        while model.aside().len() > planned {
            let started = Instant::now();
            model.move_back(&gpu, 0).expect("moves back").expect("has the room");
            gpu.synchronize().expect("waits");
            println!("   a layer back in {:.0} ms", started.elapsed().as_secs_f64() * 1000.0);
        }
        assert_eq!(run(&model), before, "it answers as it did");
    }
}

/// `seconds` of the recording, repeated.
fn recording(seconds: f64) -> Vec<f32> {
    let bytes = std::fs::read(crate_dir().join("testdata/audio/fogg16k.wav")).expect("the recording");
    let pcm = moqui_audio::decode::decode_f32(&bytes, 16000, 600).expect("decodes");
    pcm.iter().copied().cycle().take((seconds * 16000.0) as usize).collect()
}

/// A turn heard as a call hears it, 100 ms pushed each 100 ms: the longest any push held the stream up past its time, and
/// what finishing it took, in ms.
fn hear(session: &Session) -> (f64, f64, f64) {
    match session.call(Request::OpenStream { options: json!({}) }) {
        Ok(Response::StreamOpened) => {}
        other => panic!("{other:?}"),
    }
    let pcm = recording(9.0);
    let started = Instant::now();
    let (mut late, mut worst) = (0f64, 0f64);
    for (n, piece) in pcm.chunks(1600).enumerate() {
        let due = Duration::from_millis(100 * (n as u64 + 1));
        std::thread::sleep(due.saturating_sub(started.elapsed()));
        let pushed = Instant::now();
        session
            .call(Request::Push {
                pcm: Pcm::F32(piece.to_vec()),
            })
            .expect("a push");
        worst = worst.max(pushed.elapsed().as_secs_f64() * 1000.0);
        late = late.max(started.elapsed().saturating_sub(due).as_secs_f64() * 1000.0);
    }
    let ended = Instant::now();
    session.call(Request::Finish).expect("finishes");
    (worst, late, ended.elapsed().as_secs_f64() * 1000.0)
}

/// A sentence spoken: its first sound in ms, its real-time factor, and how long a player that starts at the first sound
/// would have waited for more in all, in ms.
fn speak(session: &Session) -> (f64, f64, f64) {
    let text = "Hello, this is the built-in voice of the server. Your meeting starts in five minutes.";
    let started = Instant::now();
    let (mut first, mut samples, mut waited) = (None, 0usize, 0f64);
    for event in session.send(Request::Speak {
        text: text.to_string(),
        voice: Some("ryan".to_string()),
        rate: None,
    }) {
        match event {
            Event::Chunk(Chunk::Frame { pcm, .. }) => {
                let now = started.elapsed().as_secs_f64();
                let from = *first.get_or_insert(now);
                let played = from + waited + samples as f64 / 24000.0;
                waited += (now - played).max(0.0);
                samples += pcm.len();
            }
            Event::Chunk(other) => panic!("{other:?}"),
            Event::Done(result) => drop(result.expect("spoke")),
        }
    }
    let wall = started.elapsed().as_secs_f64();
    (
        first.unwrap_or(0.0) * 1000.0,
        wall / (samples as f64 / 24000.0),
        waited * 1000.0,
    )
}

/// The least and the most of a few values.
fn span(values: impl Iterator<Item = f64>) -> String {
    let values: Vec<f64> = values.collect();
    let least = values.iter().copied().fold(f64::MAX, f64::min);
    let most = values.iter().copied().fold(0.0, f64::max);
    if most < 10.0 {
        format!("{least:.2} to {most:.2}")
    } else {
        format!("{least:.0} to {most:.0}")
    }
}

/// A call's speech (`MOQUI_ASR_MODEL` and `MOQUI_TTS_MODEL`, the 0.6B ones) on a GPU (`MOQUI_SPEECH_DEVICE`, the first),
/// opened beside the loaded large model, which steps aside for it where no GPU has room: how long that takes, the speech's delays alone, while
/// the large model writes a reply and while it runs prompts, and the large model's own speeds. With the speech models
/// unloaded the layers go back, and the model answers as it did.
#[test]
#[ignore = "needs the models of a store and a GPU"]
fn speech_stays_live_beside_a_reply_on_gpu() {
    let (asr, tts) = (
        env("MOQUI_ASR_MODEL", "qwen3-asr-0.6b"),
        env("MOQUI_TTS_MODEL", "qwen3-tts-0.6b-customvoice"),
    );
    // `auto`: where there is room
    let on: DeviceKind = DeviceKind::parse(&env("MOQUI_SPEECH_DEVICE", "auto")).expect("a device");
    let engine = engine();
    let context: u64 = env("MOQUI_QWEN4_CONTEXT", "131072").parse().expect("a number");
    let model = spec(&large(), &json!({"max_tokens": context, "contexts": 1}));
    let qwen4 = engine.open(&model, "qwen4", json!({})).expect("Qwen4 opens");
    let Ok(Response::Info(info)) = qwen4.call(Request::Info) else {
        panic!("info")
    };
    println!("{}: {}; free {:.2?} GiB", large(), info["plan"], free());
    let held = || {
        let loaded = engine.loaded();
        let of = loaded.iter().find(|m| m.id == large()).expect("loaded");
        println!(
            "   it holds {:?}, aside {:?}; free {:.2?} GiB",
            of.gpus,
            of.aside,
            free()
        );
        of.aside.as_ref().map_or(0, |aside| aside.layers)
    };
    let greedy = |tokens: usize| json!({"temperature": 0, "max_tokens": tokens});
    let answers = |label: &str| {
        let (mut first, mut decode, mut text) = (f64::MAX, 0f64, String::new());
        for _ in 0..3 {
            let (said, r) = reply(&qwen4, long(2000), greedy(200));
            first = first.min(r["timings"]["first_token_ms"].as_f64().unwrap_or(0.0));
            decode = decode.max(rate(&r));
            text = said;
        }
        println!(
            "   {label}: a 2,000-token prompt in {first:.0} ms, {decode:.1} tok/s; load {}",
            load_average()
        );
        text
    };
    let planned = held();
    let before = answers("Qwen4 alone, as planned");
    let open = |id: &str| {
        let mut small = spec(id, &json!({}));
        small.device = Some(on).filter(|on| *on != DeviceKind::Auto);
        let started = Instant::now();
        let session = engine
            .open(&small, id, json!({"seed": 7}))
            .unwrap_or_else(|e| panic!("{id}: {e}"));
        println!("   {id} opened in {:.2} s", started.elapsed().as_secs_f64());
        session
    };
    let (hearing, speaking) = (open(&asr), open(&tts));
    if held() > planned {
        answers("Qwen4 alone, moved aside");
    }
    let rounds = |label: &str, n: usize| {
        let heard: Vec<_> = (0..n).map(|_| hear(&hearing)).collect();
        let spoken: Vec<_> = (0..n).map(|_| speak(&speaking)).collect();
        println!(
            "   speech {label}: heard with a push at worst {} ms late, finished in {} ms; spoken with the first sound in \
             {} ms, RTF {}, waited {} ms; load {}",
            span(heard.iter().map(|h| h.1)),
            span(heard.iter().map(|h| h.2)),
            span(spoken.iter().map(|s| s.0)),
            span(spoken.iter().map(|s| s.1)),
            span(spoken.iter().map(|s| s.2)),
            load_average()
        );
    };
    hear(&hearing);
    speak(&speaking);
    let n: usize = env("MOQUI_ROUNDS", "4").parse().expect("a number");
    rounds("alone", n);
    for (label, prompt, tokens) in [("beside a reply", 100, 4000), ("beside prompts", 4000, 8)] {
        let stop = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let (qwen4, stop, greedy) = (&qwen4, &stop, &greedy);
            let answering = scope.spawn(move || {
                let mut results = Vec::new();
                while !stop.load(Ordering::SeqCst) {
                    results.push(reply(qwen4, long(prompt), greedy(tokens)).1);
                }
                results
            });
            let least = scope.spawn(move || {
                let gpu = device(on).expect("the GPU");
                let mut least = u64::MAX;
                while !stop.load(Ordering::SeqCst) {
                    least = least.min(gpu_memory(&gpu).and_then(|m| m.available_bytes).unwrap_or(0));
                    std::thread::sleep(Duration::from_millis(5));
                }
                least as f64 / GIB
            });
            std::thread::sleep(Duration::from_millis(500));
            rounds(label, n);
            stop.store(true, Ordering::SeqCst);
            println!(
                "   the least free of {}: {:.2} GiB",
                on.name(),
                least.join().expect("reads")
            );
            let results = answering.join().expect("answers");
            let of = |r: &Value, key: &str| r["timings"][key].as_f64().unwrap_or(0.0);
            println!(
                "   Qwen4 beside it: prompts of {} tokens in {} ms, {} tok/s",
                results[0]["usage"]["input"],
                span(results.iter().map(|r| of(r, "first_token_ms"))),
                span(results.iter().map(rate))
            );
        });
    }
    drop((hearing, speaking));
    unload(&engine, &asr);
    unload(&engine, &tts);
    let started = Instant::now();
    let deadline = started + Duration::from_secs(180);
    let aside = || engine.loaded()[0].aside.as_ref().map_or(0, |aside| aside.layers);
    while aside() > planned {
        assert!(Instant::now() < deadline, "the layers go back: {:?}", engine.loaded());
        std::thread::sleep(Duration::from_millis(100));
    }
    println!(
        "   the layers were back {:.0} s after the unload",
        started.elapsed().as_secs_f64()
    );
    held();
    assert_eq!(answers("Qwen4 alone, its layers back"), before, "it answers as it did");
    drop(qwen4);
    engine.shutdown();
}

/// The time from the engine's start (its first load checks the files' SHA-256) and from an unload of the large model to
/// its next answer, and what a conversation it had costs to run again.
#[test]
#[ignore = "needs the models of a store and a GPU"]
fn an_unload_and_the_next_answer_on_gpu() {
    let started = Instant::now();
    let engine = engine();
    let settings = json!({"max_tokens": 131072, "contexts": 1, "parked_mb": 8192});
    let model = spec(&large(), &settings);
    let ask = |session: &Session, tokens: usize| {
        let o = json!({"temperature": 0, "max_tokens": 8, "cache": format!("c{tokens}")});
        reply(session, long(tokens), o).1
    };
    let session = engine
        .open(&hashed_spec(&large(), &settings), "qwen4", json!({}))
        .expect("opens");
    ask(&session, 20);
    println!(
        "the first answer {:.1} s after the engine's start; load {}",
        started.elapsed().as_secs_f64(),
        load_average()
    );
    drop(session);
    unload(&engine, &large());
    for round in 0..3 {
        let started = Instant::now();
        let session = engine.open(&model, "qwen4", json!({})).expect("opens");
        let loaded = started.elapsed().as_secs_f64();
        ask(&session, 20);
        println!(
            "round {round}: loaded in {loaded:.1} s, the first answer by {:.1} s; load {}",
            started.elapsed().as_secs_f64(),
            load_average()
        );
        if round == 2 {
            for tokens in [5000, 20000, 60000, 110000] {
                let whole = ask(&session, tokens);
                // another conversation takes its place, so it is parked; its next turn resumes it
                let other = ask(&session, 40);
                let Ok(Response::Info(info)) = session.call(Request::Info) else {
                    panic!("info")
                };
                println!(
                    "   {} tokens: run in {} ms, parked in {} ms, {:.0} MiB with those before",
                    whole["usage"]["input"],
                    whole["timings"]["first_token_ms"],
                    other["timings"]["park_ms"],
                    info["caches"]["bytes"].as_f64().unwrap_or(0.0) / (1 << 20) as f64
                );
            }
        }
        drop(session);
        let started = Instant::now();
        unload(&engine, &large());
        println!(
            "   unloaded in {:.2} s; free {:.2?} GiB",
            started.elapsed().as_secs_f64(),
            free()
        );
    }
    engine.shutdown();
}

/// Two replies at once, each of 300 tokens: their tokens a second.
fn two_replies(sessions: &[Session; 2]) -> [f64; 2] {
    let best = std::sync::Mutex::new([0f64; 2]);
    for _ in 0..3 {
        std::thread::scope(|scope| {
            for (n, session) in sessions.iter().enumerate() {
                let best = &best;
                scope.spawn(move || {
                    let (_, r) = reply(session, long(200), json!({"temperature": 0, "max_tokens": 300}));
                    let mut best = best.lock().expect("no panic");
                    best[n] = best[n].max(rate(&r));
                });
            }
        });
    }
    best.into_inner().expect("no panic")
}

/// Two contexts, two callers at once: their speeds as loaded, while a speech model has the room of some layers, and once
/// it is unloaded, when every layer the plan had on the GPU is back.
#[test]
#[ignore = "needs the models of a store and a GPU"]
fn two_callers_have_their_speed_back_on_gpu() {
    let engine = engine();
    let model = spec(&large(), &json!({"max_tokens": 131072, "contexts": 2}));
    let sessions = [0, 1].map(|_| engine.open(&model, "qwen4", json!({})).expect("opens"));
    let aside = || {
        let loaded = engine.loaded();
        let of = loaded.iter().find(|m| m.id == large()).expect("loaded");
        (of.aside.as_ref().map_or(0, |aside| aside.layers), of.gpus.clone())
    };
    let said = |label: &str| println!("   {label}: {} layers in RAM, free {:.2?} GiB", aside().0, free());
    said("as loaded");
    let before = two_replies(&sessions);
    said(&format!("two replies at {before:.0?} tok/s"));
    let planned = aside().0;
    let small = ["qwen3-asr-0.6b", "qwen3-tts-0.6b-customvoice"].map(|id| {
        let mut small = spec(id, &json!({}));
        small.device = Some(DeviceKind::Cuda(0));
        small
    });
    let [hearing, speaking] = small
        .each_ref()
        .map(|small| engine.open(small, &small.id, json!({"seed": 7})).expect("opens"));
    said("the speech models loaded");
    println!("   two replies at {:.0?} tok/s", two_replies(&sessions));
    hear(&hearing);
    speak(&speaking);
    // a prompt of many pieces on each context, its experts copied up
    std::thread::scope(|scope| {
        for session in &sessions {
            scope.spawn(|| reply(session, long(6000), json!({"temperature": 0, "max_tokens": 8})));
        }
    });
    said("they heard and spoke, and two prompts ran");
    drop((hearing, speaking));
    small.iter().for_each(|small| unload(&engine, &small.id));
    said("they are unloaded");
    let deadline = Instant::now() + Duration::from_secs(150);
    while aside().0 > planned && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(200));
    }
    said("after a while");
    println!("   {:?}", aside().1);
    println!(
        "   two replies at {:.0?} tok/s; load {}",
        two_replies(&sessions),
        load_average()
    );
    assert_eq!(aside().0, planned, "the layers are back");
    drop(sessions);
    engine.shutdown();
}

/// A call's speech models and the large model opened within a moment: all load, and then speak, hear and run a long
/// prompt, none short of memory.
#[test]
#[ignore = "needs the models of a store and a GPU"]
fn a_call_and_its_model_open_at_once_on_gpu() {
    for after in [60, 0] {
        let engine = engine();
        let model = spec(&large(), &json!({"max_tokens": 131072, "contexts": 1}));
        let (asr, tts, qwen4) = std::thread::scope(|scope| {
            let small = |id: &'static str| {
                let engine = &engine;
                scope.spawn(move || engine.open(&spec(id, &json!({})), id, json!({"seed": 7})))
            };
            let (asr, tts) = (small("qwen3-asr-0.6b"), small("qwen3-tts-0.6b-customvoice"));
            std::thread::sleep(Duration::from_millis(after));
            let qwen4 = engine.open(&model, "qwen4", json!({})).expect("Qwen4 opens");
            let opened = |thread: std::thread::ScopedJoinHandle<'_, _>| -> Session {
                let open: Result<Session, _> = thread.join().expect("ends");
                open.unwrap_or_else(|e| panic!("{e}"))
            };
            (opened(asr), opened(tts), qwen4)
        });
        for model in engine.loaded() {
            println!("   {}: {:?}, aside {:?}", model.id, model.gpus, model.aside);
        }
        println!("   Qwen4 {after} ms after the others: free {:.2?} GiB", free());
        std::thread::scope(|scope| {
            let talks = scope.spawn(|| reply(&qwen4, long(12000), json!({"temperature": 0, "max_tokens": 100})).1);
            let (heard, spoken) = (hear(&asr), speak(&tts));
            println!("   heard {heard:.0?}, spoken {spoken:.2?}");
            println!("   {}", talks.join().expect("answers")["timings"]);
        });
        println!("   then free {:.2?} GiB", free());
        drop((asr, tts, qwen4));
        engine.shutdown();
    }
}

/// How long another call's long prompt and speech at once hold up a reply being written: its longest wait between two
/// tokens, and the long prompt's time.
#[test]
#[ignore = "needs the models of a store and a GPU"]
fn a_reply_goes_on_beside_a_prompt_and_speech_on_gpu() {
    let engine = engine();
    let model = spec(&large(), &json!({"max_tokens": 131072, "contexts": 2}));
    let sessions = [0, 1].map(|_| engine.open(&model, "qwen4", json!({})).expect("opens"));
    let mut small = spec("qwen3-tts-0.6b-customvoice", &json!({}));
    small.device = Some(DeviceKind::Cuda(0));
    let speaking = engine.open(&small, "tts", json!({"seed": 7})).expect("opens");
    let tokens: usize = env("MOQUI_LONG_PROMPT", "20000").parse().expect("a number");
    for (label, prompts, speaks) in [
        ("alone", false, false),
        ("beside a prompt", true, false),
        ("beside speech", false, true),
        ("beside both", true, true),
    ] {
        let stop = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let (stop, sessions, speaking) = (&stop, &sessions, &speaking);
            if speaks {
                scope.spawn(move || {
                    while !stop.load(Ordering::SeqCst) {
                        let (first, rtf, waited) = speak(speaking);
                        println!("      spoken: first sound {first:.0} ms, RTF {rtf:.2}, waited {waited:.0} ms");
                    }
                });
            }
            let prompt = prompts.then(|| {
                scope.spawn(move || {
                    let started = Instant::now();
                    reply(&sessions[1], long(tokens), json!({"temperature": 0, "max_tokens": 1}));
                    started.elapsed().as_secs_f64()
                })
            });
            let (mut last, mut longest, mut count) = (None::<Instant>, 0f64, 0);
            let started = Instant::now();
            let o = json!({"temperature": 0, "max_tokens": 400});
            for event in sessions[0].send(Request::Generate {
                messages: long(100),
                options: o,
                images: Vec::new(),
            }) {
                if let Event::Chunk(_) = event {
                    if let Some(last) = last {
                        longest = longest.max(Instant::now().duration_since(last).as_secs_f64());
                    }
                    (last, count) = (Some(Instant::now()), count + 1);
                }
            }
            let took = started.elapsed().as_secs_f64();
            let prompt = prompt.map(|prompt| prompt.join().expect("answers"));
            stop.store(true, Ordering::SeqCst);
            println!(
                "   a reply {label}: {count} pieces in {took:.1} s, the longest wait {longest:.2} s; the prompt {prompt:.1?} s; \
                 load {}",
                load_average()
            );
        });
    }
    drop((sessions, speaking));
    engine.shutdown();
}

/// The most memory each speech model takes of a GPU, over a minute heard or a long text spoken, beside what is counted for it
/// there (its settings' `gpu_working_mb` beyond its weights).
#[test]
#[ignore = "needs the models of a store and a GPU"]
fn what_speech_takes_on_gpu() {
    let gpu = device(DeviceKind::Cuda(0)).expect("the GPU");
    let free = || gpu_memory(&gpu).and_then(|m| m.available_bytes).expect("known");
    for id in [
        "qwen3-asr-0.6b",
        "qwen3-asr-1.7b",
        "qwen3-tts-0.6b-customvoice",
        "qwen3-tts-1.7b-customvoice",
    ] {
        let engine = engine();
        let mut model = spec(id, &json!({}));
        model.device = Some(DeviceKind::Cuda(0));
        gpu.synchronize().expect("waits");
        let before = free();
        let session = engine.open(&model, id, json!({"seed": 7})).expect("opens");
        let held = engine.loaded()[0].gpus[0].bytes;
        gpu.synchronize().expect("waits");
        let loaded = free();
        let stop = AtomicBool::new(false);
        let least = std::thread::scope(|scope| {
            let sampled = scope.spawn(|| {
                let mut least = u64::MAX;
                while !stop.load(Ordering::SeqCst) {
                    least = least.min(free());
                    std::thread::sleep(Duration::from_millis(2));
                }
                least
            });
            if id.contains("asr") {
                session
                    .call(Request::Transcribe {
                        pcm: Pcm::F32(recording(65.0)),
                        language: None,
                        timestamps: false,
                    })
                    .expect("hears");
            } else {
                session
                    .call(Request::Speak {
                        text: "The meeting of the board starts at nine, and the papers are on the table. ".repeat(12),
                        voice: Some("ryan".to_string()),
                        rate: None,
                    })
                    .expect("speaks");
            }
            stop.store(true, Ordering::SeqCst);
            sampled.join().expect("reads")
        });
        let gib = |b: u64| b as f64 / GIB;
        println!(
            "{id}: {:.2} GiB as loaded, {:.2} at the most, {:.2} counted",
            gib(before - loaded),
            gib(before - least),
            gib(held),
        );
        assert!(before - least <= held, "more than is counted");
        drop(session);
        engine.shutdown();
    }
}

/// Cycles of the 1.7B speech models on the large model's GPU, with 300 MiB of it another's: each time its layers step aside
/// and all come back, and then a prompt of some 120,000 tokens runs in what is left.
#[test]
#[ignore = "needs the models of a store and a GPU"]
fn cycles_of_speech_leave_no_layer_in_ram_on_gpu() {
    let engine = engine();
    let model = spec(&large(), &json!({"max_tokens": 131072, "contexts": 1}));
    let qwen4 = engine.open(&model, "qwen4", json!({})).expect("opens");
    let answer = || drop(reply(&qwen4, long(3000), json!({"temperature": 0, "max_tokens": 40})));
    let layers = || {
        let loaded = engine.loaded();
        let of = loaded.iter().find(|m| m.id == large()).expect("loaded");
        (of.aside.as_ref().map_or(0, |aside| aside.layers), of.gpus[0].clone())
    };
    let said = |label: &str| {
        let (aside, held) = layers();
        println!(
            "   {label}: {aside} in RAM, {} MiB for the next, free {:.2?} GiB",
            held.back >> 20,
            free()
        );
    };
    let gpu = device(DeviceKind::Cuda(0)).expect("the GPU");
    let others = Tensor::ones(75 << 20, DType::F32, &gpu).expect("300 MiB");
    answer();
    said("as loaded");
    let planned = layers().0;
    let cycles: [&[&str]; 3] = [
        &["qwen3-asr-1.7b"],
        &["qwen3-asr-1.7b", "qwen3-tts-1.7b-customvoice"],
        &["qwen3-tts-1.7b-customvoice"],
    ];
    for ids in cycles {
        let small: Vec<(ModelSpec, Session)> = ids
            .iter()
            .map(|id| {
                let mut small = spec(id, &json!({}));
                small.device = Some(DeviceKind::Cuda(0));
                let session = engine.open(&small, id, json!({"seed": 7})).expect("opens");
                (small, session)
            })
            .collect();
        said("stepped aside");
        for (small, session) in &small {
            if small.id.contains("asr") {
                hear(session);
            } else {
                speak(session);
            }
        }
        answer();
        for (small, session) in small {
            drop(session);
            unload(&engine, &small.id);
        }
        said("unloaded");
        let deadline = Instant::now() + Duration::from_secs(125);
        while layers().0 > planned && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(200));
        }
        said(&format!("after {ids:?}"));
        answer();
        said("and a reply");
    }
    assert_eq!(layers().0, planned, "every layer is back");
    let (_, long) = reply(&qwen4, long(95_000), json!({"temperature": 0, "max_tokens": 8}));
    println!(
        "   {} tokens in {} ms",
        long["usage"]["input"], long["timings"]["first_token_ms"]
    );
    drop((qwen4, others));
    engine.shutdown();
}
