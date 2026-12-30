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

//! Opt-in (plans/ML-Helper-Initial.md, LC2): AmphionLive 1.0 4B on the built-in engine, as the server runs it: the
//! framework's catalog entry and `ml/amphionlive.js`, the files in the main checkout's `runtime/models/amphionlive-1.0-4b`.
//! It hears the recording `MOQUI_LIVE_WAV` names (16 kHz or any WAV: somebody asking for something to be looked up),
//! first as the Built-in page's Try, then with a tool whose answer it says. `MOQUI_LIVE_DEVICE` is `ml@device` (`cuda:0`).
//! `MOQUI_LIVE_WAV=.. cargo test -p moqui-llm --release --features ml,moqui-ml/cuda,moqui-ml/small-speech --lib
//! local::engine::real_live -- --ignored --nocapture`.

use std::sync::Arc;
use std::time::Instant;

use super::real_chat::{runtime_with_models, NoFetch};
use super::{BuiltIn, MlSettings, Sources};
use crate::local::admin::{model_conf_for, try_model, TryInput};
use crate::local::live::{LiveEvent, LiveNote, LiveOptions, LiveRole};
use crate::local::{Call, LocalEngine};
use crate::registry::Registry;
use moqui_ml::session::EngineHooks;
use moqui_ml_meta::store::Fetch;
use serde_json::json;

const MODEL: &str = "amphionlive-1.0-4b";

#[test]
#[ignore = "needs runtime/models/amphionlive-1.0-4b, a recording and a GPU build (opt-in, release)"]
fn amphionlive_talks_and_uses_its_tool() {
    let audio = std::fs::read(std::env::var("MOQUI_LIVE_WAV").expect("MOQUI_LIVE_WAV")).expect("the recording");
    let device = std::env::var("MOQUI_LIVE_DEVICE").unwrap_or_else(|_| "cuda:0".to_string());
    let settings = MlSettings::read(&runtime_with_models(), |name| {
        match name {
            "models-location" => "models",
            "download" => "never",
            "device" => device.as_str(),
            "max-concurrent" => "2",
            "idle-unload-minutes" => "5",
            _ => "",
        }
        .to_string()
    });
    let scratch = std::env::temp_dir().join(format!("moqui-llm-real-live-{}", std::process::id()));
    let sources = Sources::new(&moqui_core::context::framework_dir(), &[], scratch);
    let fetch: Arc<dyn Fetch + Send + Sync> = Arc::new(NoFetch);
    let engine = BuiltIn::new(
        &settings,
        sources,
        move |_| fetch,
        Some(crate::local::remote::in_process::in_process(EngineHooks::default())),
    );
    let model = model_conf_for(&Registry::default(), "local", MODEL);
    let within = Call::within(std::time::Duration::from_secs(120));

    let input = TryInput {
        text: String::new(),
        labels: Vec::new(),
        audio: Some(audio.clone()),
    };
    let started = Instant::now();
    let tried = try_model(&engine, &model, "live", &input, &within).expect("tries");
    println!("in {:?}: {}", started.elapsed(), tried.summary);
    assert!(!tried.reply.unwrap_or_default().is_empty(), "it said nothing");
    for loaded in engine.engine.loaded() {
        println!("{} holds {} MiB, {:?}", loaded.id, loaded.bytes >> 20, loaded.gpus);
    }

    let ask = json!({"type": "function", "function": {"name": "delegate",
        "description": "Hand the user's request to the assistant, which can look things up. text is the user's own words.",
        "parameters": {"type": "object", "required": ["text", "kind"], "properties": {"text": {"type": "string"},
            "kind": {"type": "string", "enum": ["task", "interrupt", "cancel"]}}}}});
    let options = LiveOptions {
        instructions: "You are the voice of an assistant. Use delegate for looking things up.".to_string(),
        tools: vec![ask],
    };
    let mut live = engine.open_live(&model, &options, &within).expect("opens");
    let mut pcm = crate::local::pcm16k(&audio, 60).expect("a recording");
    pcm.resize(pcm.len() + 16_000 * 8, 0.0);
    let (mut notes, mut said, mut calls) = (Vec::new(), String::new(), 0);
    for (at, block) in pcm.chunks(1280).enumerate() {
        for event in live.hear(block, &std::mem::take(&mut notes), &within).expect("hears") {
            match event {
                LiveEvent::Text { delta, .. } => said.push_str(&delta),
                LiveEvent::Written { reply } => {
                    said.push('\n');
                    notes.push(LiveNote::Heard { heard: reply });
                }
                LiveEvent::ToolCall { name, arguments } => {
                    println!("{:.1} s: {name} {arguments}", at as f64 * 0.08);
                    calls += 1;
                    notes.push(LiveNote::Message {
                        from: LiveRole::Tool,
                        text: "result done\nThe answer is: seventy three.".to_string(),
                    });
                }
                _ => {}
            }
        }
    }
    println!("{said}{}", live.pace().text());
    assert!(calls > 0, "it did not call its tool");
    let said = said.to_lowercase();
    assert!(
        said.contains("seventy") || said.contains("73"),
        "it did not say the result"
    );
    assert!(live.pace().load() < 1.0, "it does not keep up");
}
