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

//! The built-in engine through [`LocalEngine`], on a catalog and tiny plain JavaScript model scripts written here (no
//! weights: each model's one file is a small `config.json` listed with its real SHA-256).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use moqui_ml::session::EngineHooks;
use moqui_ml_meta::store::{Fetch, Sink};

use super::*;
use crate::local::Opened;
use crate::provider::CancelToken;

const CONFIG: &[u8] = br#"{"hidden_size": 4}"#;

const EMBED: &str = r"
function load(weights, conf) {
  if (!weights.files['config.json']) throw new Error('no config.json');
  return {dims: conf.dims};
}
function embed(model, texts, opts) {
  return texts.map((t) => {
    if (t === 'loop') for (;;) {}
    const v = new Float32Array(model.dims);
    for (let i = 0; i < t.length; i++) v[i % model.dims] += 1;
    if (opts.kind === 'query') v[0] += 100;
    v[1] += opts.scale || 0;
    return v;
  });
}
;({load, embed})
";

const CLASSIFY: &str = r"
const lib = ec.ml.require('lib/tiny_lib.js');
;({
  load(weights, conf) { return {}; },
  classify(model, text, opts) {
    const scores = {};
    for (const label of opts.labels) scores[label] = lib.score(text, label, opts.instruction);
    let best = opts.labels[0];
    for (const label of opts.labels) if (scores[label] > scores[best]) best = label;
    return {label: best, scores};
  },
})
";

const LIB: &str = r"
({
  score(text, label, instruction) {
    let s = text.toLowerCase().includes(label) ? 0.75 : 0.25;
    if (instruction && instruction.toLowerCase().includes(label)) s += 0.125;
    return s;
  },
})
";

const STT: &str = r"
;({
  load() { return {}; },
  transcribe(model, pcm, opts) {
    return {language: opts.language || 'en', segments: [{start: 0, end: pcm.length / 16000, text: 'heard ' + pcm.length,
      words: opts.timestamps ? [{start: 0, end: 0.5, text: 'heard'}] : []}]};
  },
  open(model, opts) {
    let n = 0;
    return {
      push(pcm) { n += pcm.length; return {text: 'so far ' + n}; },
      finish() { return {language: opts.language || 'en', text: 'total ' + n}; },
    };
  },
})
";

const TTS: &str = r"
;({
  load() { return {}; },
  voices() { return [{id: 'a', name: 'Voice A', language: 'en'}, 'b']; },
  speak(model, text, opts, onFrame) {
    for (let i = 0; i < 5; i++) {
      if (onFrame(new Float32Array(1920), [{start: i * 0.08, end: (i + 1) * 0.08, text: 'w' + i}]) === false) break;
    }
    return {};
  },
})
";

/// A chat script: it answers with the newest message's words, a token each, keeps per conversation (`cache`) how
/// many messages it has seen, and gives its context and tool format from its settings. To `deaf` it streams until it
/// is interrupted, whatever its callback answers.
const CHAT: &str = r"
;({
  load(weights, conf) { return {context: conf.max_tokens || 2048, seen: new Map()}; },
  info(model) { return {context: model.context, template: 'chatml', tool_format: 'llama3'}; },
  // the next caller gets the conversations it keeps
  reset(model) { return model; },
  generate(model, messages, opts, onToken) {
    const last = opts.seed === undefined ? messages[messages.length - 1].content : String(opts.seed);
    if (last === 'deaf') for (;;) onToken('x');
    const earlier = opts.cache ? model.seen.get(opts.cache) || 0 : 0;
    if (opts.cache) model.seen.set(opts.cache, messages.length);
    let text = '';
    for (const word of last.split(' ')) {
      const piece = (text ? ' ' : '') + word;
      text += piece;
      if (onToken(piece) === false) return {text, finish: 'stop', usage: {input: messages.length, cached: earlier, output: 1}};
    }
    return {text, finish: opts.max_tokens < 3 ? 'length' : 'stop', usage: {input: messages.length * 10, cached: earlier * 10,
      output: text.split(' ').length}, timings: {first_token_ms: 3}};
  },
})
";

/// A temporary directory with a framework component holding the catalog and the scripts, and a store.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let dir = std::env::temp_dir().join(format!("moqui-llm-engine-{name}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let scratch = Scratch(dir);
        let sha: String = Sha256::digest(CONFIG)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let entry = |id: &str, mode: &str, script: &str, extra: &str| {
            format!(
                r#"{{"id": "{id}", "mode": "{mode}", "script": "component://framework/ml/{script}", "settings": {{"dims": 4}},
                "files": [{{"path": "config.json", "url": "https://models.example/{id}/config.json", "sha256": "{sha}",
                "size": {size}}}], "licence": {{"code": "Apache-2.0", "weights": "Apache-2.0"}},
                "attribution": "Tiny test models", "working_memory_mb": 1{extra}}}"#,
                size = CONFIG.len()
            )
        };
        let catalog = format!(
            r#"{{"format": 1, "models": [{}, {}, {}, {}, {}]}}"#,
            entry("tiny-embed", "embed", "tiny_embed.js", r#", "embedding": {"dims": 4}"#),
            entry("tiny-classify", "classify", "tiny_classify.js", ""),
            entry("tiny-stt", "stt", "tiny_stt.js", ""),
            entry("tiny-tts", "tts", "tiny_tts.js", r#", "voices": [{"id": "c"}]"#),
            entry("tiny-chat", "chat", "tiny_chat.js", ""),
        );
        for (path, text) in [
            ("fw/ml/catalog.json", catalog.as_str()),
            ("fw/ml/tiny_embed.js", EMBED),
            ("fw/ml/tiny_classify.js", CLASSIFY),
            ("fw/ml/lib/tiny_lib.js", LIB),
            ("fw/ml/tiny_stt.js", STT),
            ("fw/ml/tiny_tts.js", TTS),
            ("fw/ml/tiny_chat.js", CHAT),
        ] {
            scratch.write(path, text.as_bytes());
        }
        scratch
    }

    fn write(&self, path: &str, bytes: &[u8]) {
        let file = self.0.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, bytes).unwrap();
    }

    /// Puts a model's file in the store, as a download would.
    fn downloaded(&self, id: &str) {
        self.write(&format!("models/{id}/config.json"), CONFIG);
    }

    fn engine(&self, download: &str, fetch: Arc<dyn Fetch + Send + Sync>) -> BuiltIn {
        self.engine_with(download, "3", "", move |_| fetch)
    }

    /// An engine of these settings; an empty `device` is `ml@device`'s default (auto: a GPU when the build and the
    /// machine have one).
    fn engine_with(
        &self,
        download: &str,
        max_concurrent: &str,
        device: &str,
        fetch: impl FnOnce(Arc<std::sync::atomic::AtomicBool>) -> Arc<dyn Fetch + Send + Sync>,
    ) -> BuiltIn {
        let dir = self.0.clone();
        let settings = MlSettings::read(&dir, |name| {
            match name {
                "download" => download,
                "max-concurrent" => max_concurrent,
                "device" => device,
                "threads" => "2",
                "idle-unload-minutes" => "1",
                _ => "",
            }
            .to_string()
        });
        let sources = Sources::new(&dir.join("fw"), &[], dir.join("tmp"));
        BuiltIn::new(
            &settings,
            sources,
            fetch,
            Some(crate::local::remote::in_process::in_process(EngineHooks::default())),
        )
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Serves files from memory, from the offset asked for, counting the requests.
#[derive(Default)]
struct MemoryFetch(HashMap<String, Vec<u8>>, std::sync::atomic::AtomicUsize);

impl Fetch for MemoryFetch {
    fn get(&self, url: &str, offset: u64, sink: &mut dyn Sink) -> Result<(), String> {
        self.1.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let bytes = self.0.get(url).ok_or_else(|| format!("{url} answered 404"))?;
        sink.begin(offset).map_err(|e| e.to_string())?;
        sink.write(&bytes[usize::try_from(offset).unwrap()..])
            .map_err(|e| e.to_string())
    }
}

fn model(id: &str, name: &str) -> ModelConf {
    ModelConf::new(id, "local", name)
}

fn within() -> Call<'static> {
    Call::within(Duration::from_secs(20))
}

#[test]
fn a_catalog_model_embeds_and_classifies_through_the_local_engine_and_says_how_it_stands() {
    let scratch = Scratch::new("calls");
    for id in ["tiny-embed", "tiny-classify"] {
        scratch.downloaded(id);
    }
    let engine = scratch.engine("ask", Arc::new(MemoryFetch::default()));
    let mut embedder = model("embed-model", "tiny-embed");
    embedder.api_config = Some(serde_json::json!({"scale": 2}));
    assert_eq!(
        engine.status(&embedder),
        ModelStatus {
            built_in: true,
            downloaded: true,
            loaded: false
        }
    );

    // a batch: one vector per text, the kind and the model's api-config reaching the script
    let texts = ["ab".to_string(), "abcde".to_string()];
    let documents = engine.embed(&embedder, &texts, EmbedKind::Document, &within()).unwrap();
    assert_eq!(documents, [vec![1.0, 3.0, 0.0, 0.0], vec![2.0, 3.0, 1.0, 1.0]]);
    let query = engine
        .embed(&embedder, &texts[..1], EmbedKind::Query, &within())
        .unwrap();
    assert_eq!(query, [vec![101.0, 3.0, 0.0, 0.0]]);
    assert!(engine.status(&embedder).loaded, "kept loaded for the next caller");
    assert!(engine
        .embed(&embedder, &[], EmbedKind::Query, &within())
        .unwrap()
        .is_empty());

    // a classification with the caller's labels and instruction, through a script library of the component's ml/
    let classifier = model("classify-model", "tiny-classify");
    let labels = ["billing".to_string(), "support".to_string()];
    let classified = engine
        .classify(
            &classifier,
            "A question for support",
            &labels,
            Some("Is it about billing?"),
            None,
            &within(),
        )
        .unwrap();
    assert_eq!(classified.label, "support");
    assert_eq!(
        classified.scores,
        [("billing".to_string(), 0.375), ("support".to_string(), 0.75)]
    );

    // a mode the model does not have, a name in no catalog, and a name that is no id
    let wrong = engine
        .classify(&embedder, "x", &labels, None, None, &within())
        .unwrap_err();
    assert_eq!(wrong.code(), "invalid", "{wrong}");
    assert!(wrong.message().contains("is a embed model, not classify"), "{wrong}");
    let unknown = engine
        .embed(&model("m", "no-such-model"), &texts, EmbedKind::Query, &within())
        .unwrap_err();
    assert_eq!(unknown.code(), "notBuiltIn", "{unknown}");
    assert!(unknown.message().contains("in no model catalog"), "{unknown}");
    assert_eq!(engine.status(&model("m", "no-such-model")), ModelStatus::default());
    engine.shutdown();
}

/// A catalog model's row with a files location of its own: its files are read there in place of the store, and the
/// helper is configured to read it (started again when it changes). One refused (a disk not mounted yet, the system's)
/// leaves the model with no files, never the store's, and nothing is downloaded for it; it is checked again at each
/// use, so the directory appearing is taken at the next, and saving the same text again works. Cleared, it is the
/// store's directory again.
#[test]
fn a_catalog_models_own_files_location_is_read_and_given_to_the_helper() {
    let scratch = Scratch::new("own-files");
    let disk = Scratch::new("own-files-disk");
    crate::local::models::allow_test_root(&disk.0);
    scratch.downloaded("tiny-embed");
    let own = disk.0.canonicalize().unwrap().join("tiny-embed");
    let own_text = own.display().to_string();
    let location: Arc<std::sync::Mutex<Option<String>>> = Arc::new(std::sync::Mutex::new(Some(own_text.clone())));
    let rows_location = Arc::clone(&location);
    let fetch = Arc::new(MemoryFetch::default());
    let engine = scratch
        .engine("auto", Arc::clone(&fetch) as Arc<dyn Fetch + Send + Sync>)
        .with_rows(Arc::new(move |name| {
            (name == "tiny-embed").then(|| LocalModelRow {
                id: name.to_string(),
                files_location: rows_location.lock().unwrap().clone(),
                ..LocalModelRow::default()
            })
        }));
    let embedder = model("embed-model", "tiny-embed");
    let texts = ["ab".to_string()];
    let embed = |engine: &BuiltIn| engine.embed(&embedder, &texts, EmbedKind::Document, &within());
    // not there yet (a disk not mounted): no files at all, not the store's, and no download with ml@download auto
    engine.apply_files_locations();
    assert!(engine.engine().files_locations().is_empty());
    let refused = embed(&engine).unwrap_err();
    assert_eq!(refused.code(), "notDownloaded", "{refused}");
    // the caller is told no path; the Built-in page says why
    assert!(refused.message().contains("has no files to read") && !refused.message().contains(&own_text));
    assert!(engine
        .store()
        .files_refused("tiny-embed")
        .unwrap()
        .contains("is not there"));
    assert!(
        !engine.status(&embedder).downloaded,
        "the store's files are not read in its place"
    );
    let download = engine.start_download("tiny-embed").unwrap_err();
    assert!(download.contains("refused"), "{download}");
    assert_eq!(fetch.1.load(std::sync::atomic::Ordering::SeqCst), 0, "nothing fetched");
    // the disk mounted: taken at the next use
    disk.write("tiny-embed/config.json", CONFIG);
    assert_eq!(embed(&engine).unwrap(), [vec![1.0, 1.0, 0.0, 0.0]]);
    assert_eq!(
        engine.engine().files_locations(),
        std::slice::from_ref(&own),
        "the helper reads it"
    );
    // the row changed elsewhere to the system's: taken at the next use, and refused
    *location.lock().unwrap() = Some("/etc".to_string());
    let refused = embed(&engine).unwrap_err();
    // named as resolved (macOS's /etc is /private/etc)
    let etc = format!("system's {}", std::fs::canonicalize("/etc").unwrap().display());
    assert!(
        refused.message().contains("has no files to read") && !refused.message().contains(&etc),
        "{refused}"
    );
    let why = engine.store().files_refused("tiny-embed").unwrap();
    assert!(why.contains(&etc), "{why}");
    assert!(
        engine.engine().files_locations().is_empty(),
        "nothing more for the helper to read"
    );
    // its own refused once, then given again by the Built-in page with the same text: read at once
    *location.lock().unwrap() = Some(own_text.clone());
    std::fs::rename(&own, disk.0.join("away")).unwrap();
    assert!(embed(&engine).is_err());
    std::fs::rename(disk.0.join("away"), &own).unwrap();
    let saved = LocalModelRow {
        id: "tiny-embed".to_string(),
        files_location: Some(own_text.clone()),
        ..LocalModelRow::default()
    };
    assert!(engine.apply_files_location("tiny-embed", Some(&saved)));
    assert!(engine.status(&embedder).downloaded);
    assert_eq!(engine.engine().files_locations(), std::slice::from_ref(&own));
    // set as another disk's mount point, and nothing mounted on it now: refused, never written beneath
    let mounted = LocalModelRow {
        files_mounted: Some(true),
        ..saved.clone()
    };
    assert!(engine.apply_files_location("tiny-embed", Some(&mounted)));
    let unmounted = engine.store().files_refused("tiny-embed").expect("refused");
    assert!(unmounted.contains("nothing is mounted"), "{unmounted}");
    assert!(engine.apply_files_location("tiny-embed", Some(&saved)));
    // cleared: the store's directory
    *location.lock().unwrap() = None;
    assert!(engine.status(&embedder).downloaded, "the store's files");
    assert!(engine.engine().files_locations().is_empty());
    engine.shutdown();
}

/// A row that records nothing of its mount (a data load): a mount point found at its location, at the first take or
/// later, is kept for the run, and once nothing is mounted there the location is refused, not read beneath; mounted
/// again, it is read again.
#[test]
fn an_unrecorded_mount_is_found_and_then_refused_while_unmounted() {
    use crate::local::models::set_test_mount;
    let scratch = Scratch::new("own-mount");
    let disk = Scratch::new("own-mount-disk");
    crate::local::models::allow_test_root(&disk.0);
    disk.write("tiny-embed/config.json", CONFIG);
    let own = disk.0.canonicalize().unwrap().join("tiny-embed");
    let row = LocalModelRow {
        id: "tiny-embed".to_string(),
        files_location: Some(own.display().to_string()),
        files_mounted: None,
        ..LocalModelRow::default()
    };
    let rows_row = row.clone();
    let engine = scratch
        .engine("never", Arc::new(MemoryFetch::default()))
        .with_rows(Arc::new(move |name| (name == "tiny-embed").then(|| rows_row.clone())));
    let embedder = model("embed-model", "tiny-embed");
    // not a mount at the first take: taken as it is
    engine.apply_files_locations();
    assert!(engine.status(&embedder).downloaded);
    assert!(!engine.store().own_location("tiny-embed").unwrap().mount);
    // the disk mounted later: found at the next use and kept
    set_test_mount(&own, true);
    assert!(engine.status(&embedder).downloaded);
    assert!(engine.store().own_location("tiny-embed").unwrap().mount, "found");
    // unmounted: refused at the next use, never read beneath
    set_test_mount(&own, false);
    assert!(!engine.status(&embedder).downloaded);
    let why = engine.store().files_refused("tiny-embed").expect("refused");
    assert!(why.contains("nothing is mounted"), "{why}");
    // mounted again: read again
    set_test_mount(&own, true);
    assert!(engine.status(&embedder).downloaded);
    set_test_mount(&own, false);
    engine.shutdown();
}

#[test]
fn a_chat_model_streams_its_reply_keeps_a_conversation_and_reports_its_context() {
    let scratch = Scratch::new("chat");
    scratch.downloaded("tiny-chat");
    let engine = scratch.engine("ask", Arc::new(MemoryFetch::default()));
    let chat = model("chat-model", "tiny-chat");
    assert_eq!(engine.context(&chat, &within()), Some(2048), "the script's info");
    let request = |messages: serde_json::Value, cache: Option<&str>| ChatRequest {
        messages,
        options: serde_json::json!({"max_tokens": 64, "cache": cache}),
        images: Vec::new(),
        affinity: cache.map(str::to_string),
        caller: Some("user-1".to_string()),
    };
    let mut pieces = Vec::new();
    let first = request(
        serde_json::json!([{"role": "user", "content": "one two three"}]),
        Some("c1"),
    );
    let reply = engine
        .chat(
            &chat,
            &first,
            &mut |text| {
                pieces.push(text.to_string());
                true
            },
            &within(),
        )
        .unwrap();
    assert_eq!(pieces, ["one", " two", " three"]);
    assert_eq!(
        (
            reply.text.as_str(),
            reply.finish.as_str(),
            reply.input,
            reply.cached,
            reply.output,
            reply.first_token_ms
        ),
        ("one two three", "stop", 10, 0, 3, Some(3))
    );
    // the conversation's next turn goes to the session that kept it
    let second = request(
        serde_json::json!([{"role": "user", "content": "one two three"}, {"role": "assistant", "content": "one two three"},
            {"role": "user", "content": "four"}]),
        Some("c1"),
    );
    let reply = engine.chat(&chat, &second, &mut |_| true, &within()).unwrap();
    assert_eq!((reply.input, reply.cached), (30, 10));
    // The evaluation updates the model row between runs. A warm script sees each
    // new session seed even if the request reuses the same conversation.
    for seed in [7, 8, 0, 7] {
        let mut seeded = chat.clone();
        seeded.api_config = Some(serde_json::json!({"seed": seed}));
        let reply = engine.chat(&seeded, &second, &mut |_| true, &within()).unwrap();
        assert_eq!(reply.cached, 30);
        assert_eq!(reply.text, seed.to_string());
    }
    // a caller that stops it ends the call well
    let mut got = 0;
    let reply = engine
        .chat(
            &chat,
            &first,
            &mut |_| {
                got += 1;
                got < 2
            },
            &within(),
        )
        .unwrap();
    // the script ends the call itself and reports its use
    assert_eq!((got, reply.finish.as_str()), (2, "stop"));
    assert!(reply.input > 0 && reply.output > 0 && !reply.estimated, "{reply:?}");
    // one that does not is interrupted at the deadline: its use counted from what streamed, estimated
    let mut got = 0;
    let deaf = request(serde_json::json!([{"role": "user", "content": "deaf"}]), None);
    let reply = engine
        .chat(
            &chat,
            &deaf,
            &mut |_| {
                got += 1;
                got < 3
            },
            &Call::within(Duration::from_millis(600)),
        )
        .unwrap();
    assert_eq!((reply.finish.as_str(), reply.text.as_str()), ("stop", "xxx"));
    assert!(reply.estimated && reply.output >= 3 && reply.input > 0, "{reply:?}");
    // the tool format the script's info says
    assert_eq!(engine.tool_format(&chat, &first, &within()).as_deref(), Some("llama3"));
    // a model of another mode does not chat
    scratch.downloaded("tiny-embed");
    let error = engine
        .chat(&model("e", "tiny-embed"), &first, &mut |_| true, &within())
        .unwrap_err();
    assert_eq!(error.code(), "invalid", "{error}");
}

#[test]
fn speech_models_transcribe_whole_and_streamed_and_speak_until_the_caller_stops() {
    let scratch = Scratch::new("speech");
    for id in ["tiny-stt", "tiny-tts"] {
        scratch.downloaded(id);
    }
    let engine = scratch.engine("ask", Arc::new(MemoryFetch::default()));
    let stt = model("stt-model", "tiny-stt");
    let options = TranscribeOptions {
        language: Some("de".to_string()),
        timestamps: true,
    };
    let heard = engine.transcribe(&stt, &[0.0; 8000], &options, &within()).unwrap();
    assert_eq!(heard.language.as_deref(), Some("de"));
    assert_eq!(heard.text(), "heard 8000");
    assert_eq!((heard.segments[0].end, heard.segments[0].words.len()), (0.5, 1));

    let mut stream = engine
        .open_transcribe(&stt, &TranscribeOptions::default(), &within())
        .unwrap();
    assert_eq!(
        stream.push(&[0.0; 1600], &within()).unwrap().as_deref(),
        Some("so far 1600")
    );
    assert_eq!(
        stream.push(&[0.0; 1600], &within()).unwrap().as_deref(),
        Some("so far 3200")
    );
    let total = stream.finish(&within()).unwrap();
    assert_eq!(
        (total.text(), total.language.as_deref()),
        ("total 3200".to_string(), Some("en"))
    );

    let tts = model("tts-model", "tiny-tts");
    let voices = engine.voices(&tts, &within()).unwrap();
    assert_eq!(
        voices
            .iter()
            .map(|v| (v.id.as_str(), v.name.as_str()))
            .collect::<Vec<_>>(),
        [("a", "Voice A"), ("b", "b")]
    );
    let mut frames = Vec::new();
    engine
        .speak(
            &tts,
            "Hello there",
            &SpeakOptions::default(),
            &mut |pcm, timings| {
                frames.push((pcm.len(), timings[0].text.clone()));
                frames.len() < 2
            },
            &within(),
        )
        .unwrap();
    assert_eq!(
        frames,
        [(1920, "w0".to_string()), (1920, "w1".to_string())],
        "the second frame refused"
    );
    let mut all = 0;
    engine
        .speak(
            &tts,
            "Hi",
            &SpeakOptions::default(),
            &mut |_, _| {
                all += 1;
                true
            },
            &within(),
        )
        .unwrap();
    assert_eq!(all, 5);
    engine.shutdown();
}

#[test]
fn a_model_not_downloaded_says_how_its_files_arrive_and_auto_fetches_it_in_the_background() {
    let scratch = Scratch::new("download");
    let embedder = model("embed-model", "tiny-embed");
    let texts = ["ab".to_string()];

    let ask = scratch.engine("ask", Arc::new(MemoryFetch::default()));
    assert_eq!(
        ask.status(&embedder),
        ModelStatus {
            built_in: true,
            downloaded: false,
            loaded: false
        }
    );
    let refused = ask.embed(&embedder, &texts, EmbedKind::Query, &within()).unwrap_err();
    assert_eq!(refused.code(), "notDownloaded", "{refused}");
    assert!(refused.message().contains("moqui models fetch tiny-embed"), "{refused}");
    assert!(
        refused.to_provider().code.as_deref() == Some("notDownloaded"),
        "callers see it as a refusal, not configured"
    );
    ask.shutdown();

    let never = scratch.engine("never", Arc::new(MemoryFetch::default()));
    let refused = never.embed(&embedder, &texts, EmbedKind::Query, &within()).unwrap_err();
    assert!(refused.message().contains("copies its files into"), "{refused}");
    never.shutdown();

    let mut served = MemoryFetch::default();
    served.0.insert(
        "https://models.example/tiny-embed/config.json".to_string(),
        CONFIG.to_vec(),
    );
    let auto = scratch.engine("auto", Arc::new(served));
    let started = auto.embed(&embedder, &texts, EmbedKind::Query, &within()).unwrap_err();
    assert_eq!(started.code(), "notDownloaded", "{started}");
    assert!(started.message().contains("being downloaded"), "{started}");
    let until = Instant::now() + Duration::from_secs(10);
    while !auto.status(&embedder).downloaded {
        assert!(Instant::now() < until, "the background fetch did not finish");
        std::thread::sleep(Duration::from_millis(10));
    }
    let vectors = auto.embed(&embedder, &texts, EmbedKind::Query, &within()).unwrap();
    assert_eq!(vectors, [vec![101.0, 1.0, 0.0, 0.0]]);

    auto.shutdown();

    // The tiny models share CONFIG. Use a fresh store so verified file reuse cannot satisfy
    // the classifier's request. A failed fetch is reported and not tried again at once.
    let empty = Scratch::new("missing-download");
    let auto = empty.engine("auto", Arc::new(MemoryFetch::default()));
    let classifier = model("classify-model", "tiny-classify");
    let first = auto
        .classify(&classifier, "x", &["a".to_string()], None, None, &within())
        .unwrap_err();
    assert!(first.message().contains("being downloaded"), "{first}");
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let again = auto
            .classify(&classifier, "x", &["a".to_string()], None, None, &within())
            .unwrap_err();
        if again.message().contains("its download failed") {
            // why is on the Built-in page
            let Some(FetchState::Failed {
                message,
                retry_in: Some(_),
            }) = auto.fetch_state("tiny-classify")
            else {
                panic!("the fetch failed, to be tried again");
            };
            assert!(message.contains("404"), "{message}");
            break;
        }
        assert!(Instant::now() < until, "the failed fetch was not reported: {again}");
        std::thread::sleep(Duration::from_millis(10));
    }
    auto.shutdown();
}

#[test]
fn a_call_past_its_deadline_times_out_and_a_canceled_one_is_canceled() {
    let scratch = Scratch::new("bounds");
    scratch.downloaded("tiny-embed");
    let engine = scratch.engine("ask", Arc::new(MemoryFetch::default()));
    let embedder = model("embed-model", "tiny-embed");
    let looping = ["loop".to_string()];

    let started = Instant::now();
    let late = engine
        .embed(
            &embedder,
            &looping,
            EmbedKind::Query,
            &Call::within(Duration::from_millis(300)),
        )
        .unwrap_err();
    assert_eq!(late.code(), "timeout", "{late}");
    assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());

    let token = CancelToken::new();
    let cancel = token.clone();
    let canceler = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        cancel.cancel();
    });
    let call = Call::new(Some(Instant::now() + Duration::from_secs(30)), Some(&token));
    let canceled = engine.embed(&embedder, &looping, EmbedKind::Query, &call).unwrap_err();
    canceler.join().unwrap();
    assert_eq!(canceled.code(), "canceled", "{canceled}");

    // a call already past its deadline is not started
    let past = Call::new(Some(Instant::now()), None);
    assert_eq!(
        engine
            .embed(&embedder, &["ab".to_string()], EmbedKind::Query, &past)
            .unwrap_err()
            .code(),
        "timeout"
    );
    // and the engine goes on
    let vectors = engine
        .embed(&embedder, &["ab".to_string()], EmbedKind::Document, &within())
        .unwrap();
    assert_eq!(vectors, [vec![1.0, 1.0, 0.0, 0.0]]);
    engine.shutdown();
}

#[test]
fn without_an_engine_in_the_process_a_local_model_is_not_built_in() {
    // nothing installed in this test process: the dispatcher answers why
    let error = Dispatch
        .embed(
            &model("m", "tiny-embed"),
            &["x".to_string()],
            EmbedKind::Query,
            &within(),
        )
        .unwrap_err();
    assert_eq!(error.code(), "notBuiltIn", "{error}");
    assert_eq!(Dispatch.status(&model("m", "tiny-embed")), ModelStatus::default());
}

#[test]
fn a_call_waiting_for_a_session_thread_ends_at_its_deadline_or_cancel() {
    let scratch = Scratch::new("queue");
    scratch.downloaded("tiny-embed");
    scratch.downloaded("tiny-stt");
    // one session thread, held by an open transcription stream
    let engine = scratch.engine_with("ask", "1", "", |_| Arc::new(MemoryFetch::default()));
    let stream = engine
        .open_transcribe(
            &model("stt-model", "tiny-stt"),
            &TranscribeOptions::default(),
            &within(),
        )
        .unwrap();
    let embedder = model("embed-model", "tiny-embed");
    let texts = ["ab".to_string()];

    let started = Instant::now();
    let late = engine
        .embed(
            &embedder,
            &texts,
            EmbedKind::Query,
            &Call::within(Duration::from_millis(300)),
        )
        .unwrap_err();
    assert_eq!(late.code(), "timeout", "{late}");
    assert!(late.message().contains("ran out of time"), "{late}");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "not the 60 s queue timeout: {:?}",
        started.elapsed()
    );

    let token = CancelToken::new();
    let cancel = token.clone();
    let canceler = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        cancel.cancel();
    });
    let started = Instant::now();
    let call = Call::new(Some(Instant::now() + Duration::from_secs(30)), Some(&token));
    let canceled = engine.embed(&embedder, &texts, EmbedKind::Query, &call).unwrap_err();
    canceler.join().unwrap();
    assert_eq!(canceled.code(), "canceled", "{canceled}");
    assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());

    // once the stream lets its thread go, the model is served
    drop(stream);
    let vectors = engine.embed(&embedder, &texts, EmbedKind::Document, &within()).unwrap();
    assert_eq!(vectors, [vec![1.0, 1.0, 0.0, 0.0]]);
    engine.shutdown();
}

#[test]
fn a_failed_automatic_fetch_backs_off_and_a_hash_mismatch_is_not_fetched_again() {
    assert_eq!(retry_after(1), Duration::from_secs(60));
    assert_eq!(retry_after(2), Duration::from_secs(120));
    assert_eq!(retry_after(4), Duration::from_secs(480));
    assert_eq!(retry_after(9), Duration::from_secs(15_360));
    assert_eq!(retry_after(10), FETCH_RETRY_MAX);
    assert_eq!(retry_after(u32::MAX), FETCH_RETRY_MAX);

    let scratch = Scratch::new("mismatch");
    let mut served = MemoryFetch::default();
    // the right size, other bytes: the store removes it and refuses the model
    let wrong = vec![b'x'; CONFIG.len()];
    served
        .0
        .insert("https://models.example/tiny-embed/config.json".to_string(), wrong);
    let served = Arc::new(served);
    let fetch: Arc<dyn Fetch + Send + Sync> = Arc::clone(&served) as Arc<dyn Fetch + Send + Sync>;
    let engine = scratch.engine("auto", fetch);
    let embedder = model("embed-model", "tiny-embed");
    let texts = ["ab".to_string()];
    let first = engine
        .embed(&embedder, &texts, EmbedKind::Query, &within())
        .unwrap_err();
    assert!(first.message().contains("being downloaded"), "{first}");
    let until = Instant::now() + Duration::from_secs(10);
    let refused = loop {
        let again = engine
            .embed(&embedder, &texts, EmbedKind::Query, &within())
            .unwrap_err();
        if again.message().contains("its download failed") {
            break again;
        }
        assert!(Instant::now() < until, "the fetch did not fail: {again}");
        std::thread::sleep(Duration::from_millis(10));
    };
    assert!(refused.message().contains("not tried again until"), "{refused}");
    // why is on the Built-in page
    let Some(FetchState::Failed {
        message,
        retry_in: None,
    }) = engine.fetch_state("tiny-embed")
    else {
        panic!("the fetch failed for good");
    };
    assert!(message.contains("SHA-256"), "{message}");
    for _ in 0..3 {
        let _ = engine.embed(&embedder, &texts, EmbedKind::Query, &within());
    }
    assert_eq!(served.1.load(std::sync::atomic::Ordering::SeqCst), 1, "fetched once");
    // an administrator's action lets it be tried again
    engine.retry_fetch("tiny-embed");
    let retried = engine
        .embed(&embedder, &texts, EmbedKind::Query, &within())
        .unwrap_err();
    assert!(retried.message().contains("being downloaded"), "{retried}");
    engine.shutdown();
}

/// A download that brings nothing until its stop flag is set.
struct StallFetch(Arc<std::sync::atomic::AtomicBool>);

impl Fetch for StallFetch {
    fn get(&self, _url: &str, _offset: u64, _sink: &mut dyn Sink) -> Result<(), String> {
        while !self.0.load(std::sync::atomic::Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(5));
        }
        Err("stopped".to_string())
    }
}

#[test]
fn a_stalled_automatic_fetch_stops_at_shutdown_and_lets_its_locks_go() {
    let scratch = Scratch::new("stall");
    let engine = scratch.engine_with("auto", "3", "", |stop| Arc::new(StallFetch(stop)));
    let embedder = model("embed-model", "tiny-embed");
    let started = engine
        .embed(&embedder, &["ab".to_string()], EmbedKind::Query, &within())
        .unwrap_err();
    assert!(started.message().contains("being downloaded"), "{started}");
    std::thread::sleep(Duration::from_millis(50));
    let store = engine.store().clone();
    let entry = engine.catalog().get("tiny-embed").unwrap().clone();
    engine.shutdown();
    // the fetch ends, its process lock and OS lock with it: another fetch of the model may run
    let mut served = MemoryFetch::default();
    served.0.insert(
        "https://models.example/tiny-embed/config.json".to_string(),
        CONFIG.to_vec(),
    );
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        match store.fetch(&entry, &served, &mut |_| true) {
            Ok(()) => break,
            Err(moqui_ml_meta::store::StoreError::Busy { .. }) if Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => panic!("the stalled fetch did not let go: {error}"),
        }
    }
}

#[test]
fn the_engine_stopping_is_not_built_in_its_helper_ending_a_failure_and_a_queue_wait_past_the_deadline_a_timeout() {
    let error = |kind| SessionError {
        model: "m".to_string(),
        mode: Mode::Embed,
        kind,
    };
    let call = within();
    // the helper ended (a crash, killed as hung, not started in time): a failure the caller may try again
    let closed = local_error(
        &error(ErrorKind::Closed("the ML helper ended during the call".into())),
        &call,
        false,
    );
    assert_eq!(closed.code(), "failed", "{closed}");
    assert_eq!(closed.to_provider().class, crate::provider::ErrorClass::Server);
    // not installed, refused, the engine off: not built in, not tried again
    let missing = local_error(
        &error(ErrorKind::Config("the ML helper moqui-ml-helper was not found".into())),
        &call,
        false,
    );
    assert_eq!(missing.code(), "notBuiltIn", "{missing}");
    let interrupted = local_error(&error(ErrorKind::Interrupted("stopped".into())), &call, true);
    assert_eq!(interrupted.code(), "notBuiltIn", "{interrupted}");
    assert_eq!(
        local_error(&error(ErrorKind::Interrupted("deadline".into())), &call, false).code(),
        "timeout"
    );
    let past = Call::new(Some(Instant::now()), None);
    assert_eq!(
        local_error(&error(ErrorKind::Busy("waited".into())), &past, false).code(),
        "timeout"
    );
    // that it waited in the queue is on the Built-in page
    assert!(last_failure("m").unwrap().contains("waited"));
    assert_eq!(
        local_error(&error(ErrorKind::Busy("full".into())), &call, false).code(),
        "failed"
    );
}

#[test]
fn a_models_failure_is_a_plain_sentence_for_its_caller_and_its_detail_is_kept_for_the_built_in_page() {
    let call = within();
    let of = |model: &str, kind| {
        let error = SessionError {
            model: model.to_string(),
            mode: Mode::Embed,
            kind,
        };
        local_error(&error, &call, false).message().to_string()
    };
    let stack = "TypeError: x is null\n    at embed (/srv/moqui/ml/told-embed.js:12)";
    assert_eq!(
        of("told-script", ErrorKind::Script(stack.into())),
        "model told-script failed"
    );
    let load = of(
        "told-load",
        ErrorKind::Load("/srv/moqui/runtime/models/a.gguf: no such file".into()),
    );
    assert_eq!(load, "model told-load did not load");
    let closed = of(
        "told-closed",
        ErrorKind::Closed("it ended (its last log lines: a | b)".into()),
    );
    assert!(
        closed.contains("try again") && !closed.contains("log lines"),
        "{closed}"
    );
    assert!(last_failure("told-script").unwrap().contains("told-embed.js:12"));
    assert!(last_failure("told-load").unwrap().contains("a.gguf"));
    assert_eq!(last_failure("told-nothing"), None);
    // a refusal of what was asked, and a queue that is full, say why
    let refused = format!("Error: {}not a PNG\n    at a.js:1", moqui_ml_proto::image::REFUSED);
    let refused = of("told-image", ErrorKind::Script(refused));
    assert_eq!(moqui_ml_proto::image::refusal(&refused), Some("not a PNG"));
    assert!(of("told-busy", ErrorKind::Busy("4 calls wait".into())).contains("4 calls wait"));
    assert_eq!(last_failure("told-image"), None);
    let refused = format!(
        "Error: {}the model has no voice 'x' (the voices are a, b)\n    at a.js:1",
        moqui_ml_proto::types::REQUEST_REFUSED
    );
    let error = |kind| SessionError {
        model: "told-voice".to_string(),
        mode: Mode::Tts,
        kind,
    };
    let told = local_error(&error(ErrorKind::Script(refused.clone())), &call, false);
    assert_eq!(
        (told.code(), told.message()),
        ("invalid", "the model has no voice 'x' (the voices are a, b)")
    );
    assert_eq!(last_failure("told-voice"), None);
    // the same words among the last lines of a helper's log are no refusal
    let ended = local_error(&error(ErrorKind::Closed(format!("it ended: {refused}"))), &call, false);
    assert!(
        ended.message().contains("the built-in engine's helper ended"),
        "{ended}"
    );
}

#[test]
fn a_rows_settings_go_over_the_catalogs_and_its_context_length_and_dtype_over_both() {
    let base = serde_json::json!({"task": "catalog", "max_tokens": 8192, "batch_tokens": 4096});
    let row = LocalModelRow {
        id: "m".to_string(),
        settings: Some(serde_json::json!({"task": "row", "max_tokens": 100, "extra": true})),
        context_length: Some(512),
        dtype: Some("bf16".to_string()),
        ..LocalModelRow::default()
    };
    assert_eq!(
        merged_settings(&base, &row),
        serde_json::json!({"task": "row", "max_tokens": 512, "batch_tokens": 4096, "extra": true, "dtype": "bf16"})
    );
    // a row with no settings of its own leaves the catalog's as they are
    assert_eq!(merged_settings(&base, &LocalModelRow::default()), base);
}

/// A safetensors file of one bf16 matrix, 4 rows of 64: 512 bytes on disk, 1024 at f32, 272 at q8_0.
fn one_matrix() -> Vec<u8> {
    let header =
        br#"{"model.layers.0.mlp.up_proj.weight": {"dtype": "BF16", "shape": [4, 64], "data_offsets": [0, 512]}}"#;
    let mut bytes = (header.len() as u64).to_le_bytes().to_vec();
    bytes.extend_from_slice(header);
    bytes.extend_from_slice(&[0u8; 512]);
    bytes
}

/// A row that names a device or a dtype measures the need again as the store measures the catalog's own: the
/// entry's `quantize` holds a linear weight at q8_0 on candle's CPU, not dense at f32.
#[test]
fn a_rows_device_or_dtype_keeps_the_models_quantize_in_its_need() {
    let scratch = Scratch::new("row-quantize");
    let weights = one_matrix();
    let sha: String = Sha256::digest(&weights)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let catalog = format!(
        r#"{{"format": 1, "models": [{{"id": "tiny-q", "mode": "embed", "script": "component://framework/ml/tiny_embed.js",
        "settings": {{"dims": 4, "quantize": "q8_0"}}, "embedding": {{"dims": 4}},
        "files": [{{"path": "model.safetensors", "url": "https://models.example/tiny-q/model.safetensors",
        "sha256": "{sha}", "size": {size}}}], "licence": {{"code": "Apache-2.0", "weights": "Apache-2.0"}},
        "attribution": "Tiny test models", "working_memory_mb": 1}}]}}"#,
        size = weights.len()
    );
    scratch.write("fw/ml/catalog.json", catalog.as_bytes());
    scratch.write("models/tiny-q/model.safetensors", &weights);
    let q8 = 256 / 32 * 34;
    for (device, dtype) in [(Some("cpu"), None), (None, Some("f16")), (Some("cpu"), Some("bf16"))] {
        let row = LocalModelRow {
            id: "tiny-q".to_string(),
            device: device.map(str::to_string),
            dtype: dtype.map(str::to_string),
            ..LocalModelRow::default()
        };
        let given = row.clone();
        // the engine's own device is the CPU (ml@device cpu, whatever GPU the build and the machine have): candle's,
        // which quantizes
        let engine = scratch
            .engine_with("ask", "3", "cpu", |_| Arc::new(MemoryFetch::default()))
            .with_rows(Arc::new(move |name| (name == "tiny-q").then(|| given.clone())));
        assert_eq!(engine.held_on_for(None), HeldOn::Cpu);
        let spec = engine.spec(&model("q", "tiny-q"), Mode::Embed).expect("a spec");
        assert_eq!(spec.need.weights_bytes, q8, "{device:?} {dtype:?}");
        assert_eq!(spec.need.working_bytes, 1 << 20);
        let need = need_for(&engine.store, &engine.catalog, "tiny-q", Some(&row), &|kind| {
            engine.held_on_for(kind)
        })
        .expect("a need");
        assert_eq!(need.weights_bytes, q8, "{device:?} {dtype:?}");
        // a row whose own settings turn quantize off holds it dense: at f32 on the CPU, or the row's dtype
        let dense_bytes = if dtype.is_some() { 256 * 2 } else { 256 * 4 };
        let dense = LocalModelRow {
            settings: Some(serde_json::json!({"quantize": false})),
            ..row
        };
        let need = need_for(&engine.store, &engine.catalog, "tiny-q", Some(&dense), &|kind| {
            engine.held_on_for(kind)
        })
        .expect("a need");
        assert_eq!(need.weights_bytes, dense_bytes, "{device:?} {dtype:?}");
        engine.shutdown();
    }
}

/// The scratch's catalog with a family of two speech variants (plans/archive/ML-Helper.md H-6): `tiny-tts` for a CPU
/// and a GPU,
/// `tiny-tts-gpu` for a GPU alone, both run by the tiny speech script.
fn family_catalog(scratch: &Scratch) {
    family_catalog_of(scratch, &["tiny-tts", "tiny-tts-gpu"]);
}

/// [`family_catalog`] with only `downloaded` of its variants downloaded.
fn family_catalog_of(scratch: &Scratch, downloaded: &[&str]) {
    let sha: String = Sha256::digest(CONFIG)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let entry = |id: &str, devices: &str| {
        format!(
            r#"{{"id": "{id}", "mode": "tts", "script": "component://framework/ml/tiny_tts.js", "family": "tiny-voice",
            "devices": {devices}, "files": [{{"path": "config.json", "url": "https://models.example/{id}/config.json",
            "sha256": "{sha}", "size": {size}}}], "licence": {{"code": "Apache-2.0", "weights": "Apache-2.0"}},
            "attribution": "Tiny test models", "working_memory_mb": 1}}"#,
            size = CONFIG.len()
        )
    };
    // a chat model of no family, its working memory a call agent's conversation cache (never opened here)
    let chat = format!(
        r#"{{"id": "tiny-chat", "mode": "chat", "script": "component://framework/ml/tiny_tts.js",
        "devices": ["cpu", "gpu"], "files": [{{"path": "config.json", "url": "https://models.example/c/config.json",
        "sha256": "{sha}", "size": {size}}}], "licence": {{"code": "Apache-2.0", "weights": "Apache-2.0"}},
        "attribution": "Tiny test models", "working_memory_mb": 8192}}"#,
        size = CONFIG.len()
    );
    let catalog = format!(
        r#"{{"format": 1, "models": [{}, {}, {chat}]}}"#,
        entry("tiny-tts", r#"["cpu", "gpu"]"#),
        entry("tiny-tts-gpu", r#"["gpu"]"#)
    );
    scratch.write("fw/ml/catalog.json", catalog.as_bytes());
    for id in downloaded {
        scratch.downloaded(id);
    }
}

/// A GPU a test's helper claims in its hello.
fn claimed_gpu(total: u64) -> moqui_ml_proto::message::DeviceInfo {
    moqui_ml_proto::message::DeviceInfo {
        kind: DeviceKind::Cuda(0).into(),
        name: "a claimed GPU".to_string(),
        total_bytes: Some(total),
        free_bytes: Some(total),
        bf16: Some(true),
        integrated: None,
        beats_cpu: None,
    }
}

/// An engine whose in-process helper names `gpus` after its CPU.
fn engine_claiming(scratch: &Scratch, device: &str, gpus: Vec<moqui_ml_proto::message::DeviceInfo>) -> BuiltIn {
    let dir = scratch.0.clone();
    let settings = MlSettings::read(&dir, |name| {
        match name {
            "device" => device,
            "threads" => "2",
            "idle-unload-minutes" => "1",
            _ => "",
        }
        .to_string()
    });
    let sources = Sources::new(&dir.join("fw"), &[], dir.join("tmp"));
    BuiltIn::new(
        &settings,
        sources,
        |_| Arc::new(MemoryFetch::default()) as Arc<dyn Fetch + Send + Sync>,
        Some(crate::local::remote::in_process::in_process_with(
            EngineHooks::default(),
            gpus,
        )),
    )
}

fn speak_all(engine: &BuiltIn, model: &ModelConf) -> Result<usize, LocalError> {
    speak_noting(engine, model, &Opened::default())
}

/// [`speak_all`], the model it opens told to `opened`.
fn speak_noting(engine: &BuiltIn, model: &ModelConf, opened: &Opened) -> Result<usize, LocalError> {
    let mut frames = 0;
    engine.speak(
        model,
        "Hi",
        &SpeakOptions::default(),
        &mut |_, _| {
            frames += 1;
            true
        },
        &within().noting(opened),
    )?;
    Ok(frames)
}

/// The order a family's variants are tried in: with a GPU those for a GPU (alone first) on it, then those for a CPU on
/// the CPU; without one, those for a CPU, or every variant when none is.
#[test]
fn a_familys_variants_are_tried_gpu_first_then_cpu() {
    let catalog = Catalog::parse(
        &serde_json::json!({"format": 1, "models": [
            {"id": "small", "mode": "stt", "script": "s.js", "family": "f", "devices": ["cpu", "gpu"],
             "files": [{"path": "config.json", "url": "https://x/c", "sha256": "0".repeat(64), "size": 1}],
             "licence": {"code": "c", "weights": "w"}, "attribution": "a"},
            {"id": "large", "mode": "stt", "script": "s.js", "family": "f", "devices": ["gpu"],
             "files": [{"path": "config.json", "url": "https://x/c", "sha256": "0".repeat(64), "size": 1}],
             "licence": {"code": "c", "weights": "w"}, "attribution": "a"},
            {"id": "cpu-only", "mode": "stt", "script": "s.js", "family": "f", "devices": ["cpu"],
             "files": [{"path": "config.json", "url": "https://x/c", "sha256": "0".repeat(64), "size": 1}],
             "licence": {"code": "c", "weights": "w"}, "attribution": "a"},
            {"id": "gpu-alone", "mode": "stt", "script": "s.js", "family": "g", "devices": ["gpu"],
             "files": [{"path": "config.json", "url": "https://x/c", "sha256": "0".repeat(64), "size": 1}],
             "licence": {"code": "c", "weights": "w"}, "attribution": "a"}
        ]})
        .to_string(),
        "test",
    )
    .unwrap();
    let names = |order: Vec<(&CatalogEntry, DeviceKind)>| -> Vec<String> {
        order
            .into_iter()
            .map(|(entry, device)| format!("{} {}", entry.id, device.name()))
            .collect()
    };
    let f = catalog.family("f");
    assert_eq!(
        names(family_order(&f, Some(DeviceKind::Cuda(0)), false)),
        ["large cuda:0", "small cuda:0", "small cpu", "cpu-only cpu"]
    );
    assert_eq!(names(family_order(&f, None, false)), ["small cpu", "cpu-only cpu"]);
    let g = catalog.family("g");
    assert_eq!(
        names(family_order(&g, None, false)),
        ["gpu-alone cpu"],
        "a family always has a CPU try"
    );
}

/// The framework's speech families (plans/archive/ML-Helper.md H3, H7): on CUDA and Vulkan the 1.7B variants first
/// (plans/archive/Candle-Vulkan.md V5); on an integrated GPU, where neither 1.7B keeps up, the smaller; with no GPU, the 0.6B
/// on the CPU.
#[test]
fn a_family_passes_over_a_variant_on_a_device_it_does_not_keep_up_on() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../runtime/components/base/framework/ml/catalog.json");
    let catalog = Catalog::parse(
        &std::fs::read_to_string(&path).expect("the framework's catalog"),
        "framework",
    )
    .expect("parses");
    assert!(catalog.problems.is_empty(), "{:?}", catalog.problems);
    let names = |order: Vec<(&CatalogEntry, DeviceKind)>| -> Vec<String> {
        order
            .into_iter()
            .map(|(entry, device)| format!("{} {}", entry.id, device.name()))
            .collect()
    };
    let (asr, tts) = (catalog.family("qwen3-asr"), catalog.family("qwen3-tts"));
    let cuda = Some(DeviceKind::Cuda(0));
    let vulkan = Some(DeviceKind::Vulkan(0));
    assert_eq!(
        names(family_order(&asr, cuda, false)),
        ["qwen3-asr-1.7b cuda:0", "qwen3-asr-0.6b cuda:0", "qwen3-asr-0.6b cpu"]
    );
    assert_eq!(
        names(family_order(&tts, cuda, false)),
        [
            "qwen3-tts-1.7b-customvoice cuda:0",
            "qwen3-tts-0.6b-customvoice cuda:0",
            "qwen3-tts-0.6b-customvoice cpu"
        ]
    );
    assert_eq!(
        names(family_order(&tts, vulkan, false)),
        [
            "qwen3-tts-1.7b-customvoice vulkan:0",
            "qwen3-tts-0.6b-customvoice vulkan:0",
            "qwen3-tts-0.6b-customvoice cpu"
        ]
    );
    // an integrated GPU on candle (vulkan-integrated), where neither 1.7B keeps up (the Ryzen 9900X's: Qwen3-ASR-1.7B
    // at RTF 1.6, Qwen3-TTS's 0.6B at 2.9): text to speech on the CPU, speech to text the 0.6B on the GPU (RTF 0.40)
    assert_eq!(
        names(family_order(&tts, vulkan, true)),
        ["qwen3-tts-0.6b-customvoice cpu"]
    );
    assert_eq!(
        names(family_order(&asr, vulkan, true)),
        ["qwen3-asr-0.6b vulkan:0", "qwen3-asr-0.6b cpu"]
    );
    assert_eq!(
        names(family_order(&tts, None, false)),
        ["qwen3-tts-0.6b-customvoice cpu"]
    );
}

/// plans/archive/ML-Helper.md H3: where no variant keeps up live, the family does not take its biggest and slowest
/// first but its smaller variants as before `keeps_up_on`: the smaller on the GPU, then on the CPU.
#[test]
fn a_family_that_keeps_up_nowhere_passes_over_its_variants_for_a_gpu_alone() {
    let entry = |id: &str, devices: serde_json::Value| {
        serde_json::json!({"id": id, "mode": "tts", "script": "s.js", "family": "t", "devices": devices,
            "keeps_up_on": ["cuda"],
            "files": [{"path": "config.json", "url": "https://x/c", "sha256": "0".repeat(64), "size": 1}],
            "licence": {"code": "c", "weights": "w"}, "attribution": "a"})
    };
    let catalog = Catalog::parse(
        &serde_json::json!({"models": [
            entry("big", serde_json::json!(["gpu"])),
            entry("small", serde_json::json!(["gpu", "cpu"]))
        ]})
        .to_string(),
        "test",
    )
    .unwrap();
    let names = |order: Vec<(&CatalogEntry, DeviceKind)>| -> Vec<String> {
        order
            .into_iter()
            .map(|(entry, device)| format!("{} {}", entry.id, device.name()))
            .collect()
    };
    let t = catalog.family("t");
    assert_eq!(
        names(family_order(&t, Some(DeviceKind::Vulkan(0)), false)),
        ["small vulkan:0", "small cpu"]
    );
    assert_eq!(names(family_order(&t, None, false)), ["small cpu"]);
    // where its variants keep up it keeps its whole order, the bigger on the GPU first
    assert_eq!(
        names(family_order(&t, Some(DeviceKind::Cuda(0)), false)),
        ["big cuda:0", "small cuda:0"]
    );
}

/// Without a GPU a family resolves to its CPU variant, on the CPU; what it resolved to is kept, and its status, voices
/// and LlmCall name are that variant's.
#[test]
fn a_family_resolves_to_its_cpu_variant_without_a_gpu() {
    let scratch = Scratch::new("family-cpu");
    family_catalog(&scratch);
    let engine = engine_claiming(&scratch, "", Vec::new());
    let voice = model("voice", "tiny-voice");
    assert!(engine.status(&voice).built_in && engine.status(&voice).downloaded);
    assert_eq!(engine.resolved("tiny-voice"), None, "no session yet");
    assert_eq!(speak_all(&engine, &voice).unwrap(), 5);
    assert_eq!(
        engine.resolution("tiny-voice"),
        Some(Resolved {
            model: "tiny-tts".to_string(),
            device: DeviceKind::Cpu,
            fallback: None
        })
    );
    assert_eq!(engine.resolved("tiny-voice").as_deref(), Some("tiny-tts"));
    assert_eq!(
        engine.resolved("tiny-tts"),
        None,
        "a model's own id resolves to nothing else"
    );
    assert!(engine.status(&voice).loaded);
    let voices = engine.voices(&voice, &within()).unwrap();
    assert_eq!(voices[0].id, "a");
    engine.shutdown();
}

/// A family whose GPU variant cannot open (the helper names a GPU this CPU build cannot open) opens its CPU variant,
/// the fallback logged once per model; the GPU-alone variant's failure skips the other variants on that GPU.
#[test]
fn a_family_whose_gpu_does_not_open_falls_back_to_its_cpu_variant() {
    let scratch = Scratch::new("family-gpu");
    family_catalog(&scratch);
    let engine = engine_claiming(&scratch, "", vec![claimed_gpu(16 << 30)]);
    let voice = model("voice", "tiny-voice");
    assert_eq!(speak_all(&engine, &voice).unwrap(), 5);
    let resolved = engine.resolution("tiny-voice").expect("resolved");
    assert_eq!(
        (resolved.model.as_str(), resolved.device),
        ("tiny-tts", DeviceKind::Cpu)
    );
    let why = resolved.fallback.expect("a fallback");
    assert!(why.starts_with("tiny-tts-gpu on cuda:0"), "{why}");
    assert!(why.contains("does not open here"), "{why}");
    assert_eq!(speak_all(&engine, &voice).unwrap(), 5);
    assert_eq!(
        lock(&engine.fell_back).iter().cloned().collect::<Vec<_>>(),
        ["tiny-tts-gpu".to_string()],
        "said once, for the variant on the GPU"
    );
    // the fit with no helper's answer for it: the GPU the hello named, its budget
    let report = engine.fit_report("tiny-voice").expect("a report");
    assert_eq!(report.fit, ml::Fit::Fits);
    engine.shutdown();
}

/// Offline (`moqui models list`), a family resolves to its GPU variant where the GPU has the memory, else to its CPU
/// variant.
#[test]
fn a_familys_choice_follows_the_gpus_memory() {
    let scratch = Scratch::new("family-choice");
    family_catalog(&scratch);
    let engine = engine_claiming(&scratch, "", Vec::new());
    let members = engine.catalog().family("tiny-voice");
    let choice = |gpu: Option<&moqui_ml_proto::message::DeviceInfo>| {
        family_choice(&members, engine.store(), gpu).map(|(entry, device)| format!("{} {}", entry.id, device.name()))
    };
    assert_eq!(
        choice(Some(&claimed_gpu(16 << 30))).as_deref(),
        Some("tiny-tts-gpu cuda:0")
    );
    assert_eq!(
        choice(Some(&claimed_gpu(1 << 30))).as_deref(),
        Some("tiny-tts-gpu cuda:0")
    );
    // a GPU with less memory than the variant needs (its working memory alone is 1 MiB)
    assert_eq!(choice(Some(&claimed_gpu(512 << 10))).as_deref(), Some("tiny-tts cpu"));
    assert_eq!(choice(None).as_deref(), Some("tiny-tts cpu"));
    engine.shutdown();
}

/// Held by the tests that fail `tiny-tts` on its device: the last failure of a model is the process's.
static TTS_FAILURE: Mutex<()> = Mutex::new(());

/// A model named plainly, set to a device that does not open, stays an error, and the Built-in page names the device and
/// the setting.
#[test]
fn a_plain_model_on_a_device_that_does_not_open_is_an_error_saying_so() {
    let _held = lock(&TTS_FAILURE);
    let scratch = Scratch::new("family-plain");
    family_catalog(&scratch);
    let engine = engine_claiming(&scratch, "cuda", Vec::new());
    let error = speak_all(&engine, &model("plain", "tiny-tts")).unwrap_err();
    assert_eq!(error.code(), "notBuiltIn", "{error}");
    let why = last_failure("tiny-tts").unwrap();
    assert!(
        why.contains("set to run on cuda:0 (ml@device), which does not open here"),
        "{why}"
    );
    engine.shutdown();
}

/// A GPU variant's failure gives way to the next variant when it is the GPU's (admission, a device that does not open,
/// the driver out of memory or the device lost), and answers the call otherwise: a busy engine is busy on the CPU too,
/// and a script's own error would be the CPU variant's as well.
#[test]
fn a_gpu_variants_failure_gives_way_by_its_kind() {
    let refusal = moqui_ml_proto::types::Refusal {
        need: moqui_ml_meta::store::need::Need::default(),
        need_now: 0,
        available: None,
        limit: None,
        held: 0,
        gpu: None,
    };
    assert_eq!(fallback_of(&ErrorKind::Admission(refusal)), Fallback::Next);
    assert_eq!(
        fallback_of(&ErrorKind::Config("does not open here".to_string())),
        Fallback::DeviceOut
    );
    for oom in [
        "loading w.weight: DriverError(CUDA_ERROR_OUT_OF_MEMORY, \"out of memory\")",
        "Error: OutOfMemory allocating a buffer",
        "the device ran out of memory",
    ] {
        assert_eq!(fallback_of(&ErrorKind::Load(oom.to_string())), Fallback::Next, "{oom}");
    }
    assert_eq!(
        fallback_of(&ErrorKind::Panic(
            "wgpu: Parent device is lost (DeviceLost)".to_string()
        )),
        Fallback::DeviceOut
    );
    assert_eq!(
        fallback_of(&ErrorKind::Load("model.js:3: TypeError: x is undefined".to_string())),
        Fallback::Answer
    );
    assert_eq!(
        fallback_of(&ErrorKind::Busy("waited 2.0 s in the tts queue".to_string())),
        Fallback::Answer
    );
    assert_eq!(
        fallback_of(&ErrorKind::Script("out of memory".to_string())),
        Fallback::Answer,
        "a call's error, not a load's"
    );
}

/// A variant's own device (its row's) goes over the family's: one set to `cpu` is not tried on the GPU, one set to a
/// GPU is tried there (and not again on the CPU), `auto` is the family's.
#[test]
fn a_familys_plan_takes_each_variants_own_device() {
    let scratch = Scratch::new("family-plan");
    family_catalog(&scratch);
    let engine = engine_claiming(&scratch, "", Vec::new());
    let members = engine.catalog().family("tiny-voice");
    let order = family_order(&members, Some(DeviceKind::Cuda(0)), false);
    let plan = |own: &dyn Fn(&str) -> Option<DeviceKind>| -> Vec<String> {
        family_plan(&order, |entry| own(&entry.id))
            .into_iter()
            .map(|(entry, device)| format!("{} {}", entry.id, device.name()))
            .collect()
    };
    assert_eq!(
        plan(&|_| None),
        ["tiny-tts-gpu cuda:0", "tiny-tts cuda:0", "tiny-tts cpu"]
    );
    assert_eq!(plan(&|_| Some(DeviceKind::Auto)), plan(&|_| None));
    assert_eq!(
        plan(&|id| (id == "tiny-tts-gpu").then_some(DeviceKind::Cpu)),
        ["tiny-tts cuda:0", "tiny-tts cpu"],
        "a GPU variant set to the CPU is not tried on the GPU"
    );
    assert_eq!(
        plan(&|id| (id == "tiny-tts").then_some(DeviceKind::Cuda(1))),
        ["tiny-tts-gpu cuda:0", "tiny-tts cuda:1"],
        "set to a GPU: tried there, and not moved to the CPU"
    );
    assert_eq!(
        plan(&|id| (id == "tiny-tts").then_some(DeviceKind::Cpu)),
        ["tiny-tts-gpu cuda:0", "tiny-tts cpu"]
    );
    engine.shutdown();
}

/// End to end: a GPU variant whose row says `cpu` is passed over on the GPU, so the fallback is the next variant's.
#[test]
fn a_variant_whose_row_says_cpu_is_not_tried_on_the_gpu() {
    let _held = lock(&TTS_FAILURE);
    let scratch = Scratch::new("family-row-cpu");
    family_catalog(&scratch);
    let row = LocalModelRow {
        id: "tiny-tts-gpu".to_string(),
        device: Some("cpu".to_string()),
        ..LocalModelRow::default()
    };
    let engine = engine_claiming(&scratch, "", vec![claimed_gpu(16 << 30)])
        .with_rows(Arc::new(move |name| (name == "tiny-tts-gpu").then(|| row.clone())));
    let voice = model("voice", "tiny-voice");
    assert_eq!(speak_all(&engine, &voice).unwrap(), 5);
    let resolved = engine.resolution("tiny-voice").expect("resolved");
    assert_eq!(
        (resolved.model.as_str(), resolved.device),
        ("tiny-tts", DeviceKind::Cpu)
    );
    let why = resolved.fallback.expect("a fallback");
    assert!(why.starts_with("tiny-tts on cuda:0"), "{why}");
    engine.shutdown();
}

/// A call tells its caller the model it opened, so its `LlmCall` row names the family's variant that answered it, not
/// the family or what another call resolved to last.
#[test]
fn a_call_names_the_variant_it_opened() {
    let scratch = Scratch::new("family-opened");
    family_catalog(&scratch);
    let engine = engine_claiming(&scratch, "", vec![claimed_gpu(16 << 30)]);
    let opened = Opened::default();
    assert_eq!(opened.model(), None);
    assert_eq!(
        speak_noting(&engine, &model("voice", "tiny-voice"), &opened).unwrap(),
        5
    );
    assert_eq!(opened.model().as_deref(), Some("tiny-tts"));
    let mut record = crate::usage::CallRecord {
        provider_model: "tiny-voice".to_string(),
        ..crate::usage::CallRecord::default()
    };
    record.opened(&opened);
    assert_eq!(record.provider_model, "tiny-tts");
    // a model named plainly is its own
    let plain = Opened::default();
    assert_eq!(speak_noting(&engine, &model("plain", "tiny-tts"), &plain).unwrap(), 5);
    assert_eq!(plain.model().as_deref(), Some("tiny-tts"));
    // a call that opened nothing leaves the row's name as bound
    let mut record = crate::usage::CallRecord {
        provider_model: "tiny-voice".to_string(),
        ..crate::usage::CallRecord::default()
    };
    record.opened(&Opened::default());
    assert_eq!(record.provider_model, "tiny-voice");
    engine.shutdown();
}

/// A family none of whose variants opens answers the last failure: here the CPU variant's, not downloaded, rather than
/// the first variant's.
#[test]
fn a_family_none_of_whose_variants_opens_answers_the_last_failure() {
    let scratch = Scratch::new("family-none");
    family_catalog_of(&scratch, &[]);
    let engine = engine_claiming(&scratch, "", vec![claimed_gpu(16 << 30)]);
    let error = speak_all(&engine, &model("voice", "tiny-voice")).unwrap_err();
    assert_eq!(error.code(), "notDownloaded", "{error}");
    assert!(error.message().contains("(tiny-tts)"), "{error}");
    assert!(!error.message().contains("tiny-tts-gpu"), "{error}");
    engine.shutdown();
}

/// `auto` legs: two per 16 GB of the GPU, fewer when the call agent's chat model on that GPU takes a conversation's
/// cache per leg; worked out once for a GPU and chat model and kept.
#[test]
fn auto_legs_count_the_agents_chat_model_and_are_kept() {
    let scratch = Scratch::new("family-legs");
    family_catalog(&scratch);
    let engine = engine_claiming(&scratch, "", vec![claimed_gpu(32 << 30)]);
    assert_eq!(engine.auto_legs(None), 4, "two per 16 GB");
    let kept = lock(&engine.auto).clone();
    assert_eq!(kept, Some((("cuda:0".to_string(), Some(32 << 30), None), 4)));
    // 90% of 32 GiB over each leg's 8 GiB of chat cache and its speech
    assert_eq!(engine.auto_legs(Some("tiny-chat")), 3);
    assert_eq!(engine.auto_legs(Some("tiny-chat")), 3, "kept");
    // a chat model set to the CPU is not on the GPU
    let row = LocalModelRow {
        id: "tiny-chat".to_string(),
        device: Some("cpu".to_string()),
        ..LocalModelRow::default()
    };
    let engine = engine.with_rows(Arc::new(move |name| (name == "tiny-chat").then(|| row.clone())));
    *lock(&engine.auto) = None;
    assert_eq!(engine.auto_legs(Some("tiny-chat")), 4);
    // no GPU: one
    let cpu = engine_claiming(&scratch, "", Vec::new());
    assert_eq!(cpu.auto_legs(Some("tiny-chat")), 1);
    engine.shutdown();
    cpu.shutdown();
}

/// A family's GPU variant passed over for a fit too large says why: a variant that places itself (Qwen4), its plan's
/// refusal at its settings; another, its need against the GPU's free memory.
#[test]
fn a_variant_too_large_says_its_plans_refusal_or_its_need() {
    let report = |plan: Option<ml::PlanReport>| ml::FitReport {
        fit: ml::Fit::TooLarge,
        device: Some("cuda:0".to_string()),
        need: Need {
            weights_bytes: 2 << 30,
            working_bytes: 0,
            exact: true,
        },
        free: Some(1 << 30),
        total: Some(16 << 30),
        note: None,
        plan,
    };
    let plain = too_large("asr", DeviceKind::Cuda(0), &report(None));
    assert!(plain.contains("2048.0 MiB needed, 1024.0 MiB free"), "{plain}");
    let refused = ml::PlanReport {
        refused: Some("Qwen4's dense weights, cache and working area need 9.0 GB of the device's memory".to_string()),
        ..ml::PlanReport::default()
    };
    let planned = too_large("qwen4", DeviceKind::Cuda(0), &report(Some(refused)));
    assert_eq!(
        planned,
        "qwen4 does not fit cuda:0 at its settings: Qwen4's dense weights, cache and working area need 9.0 GB of the \
         device's memory"
    );
}

/// Says how many images it was given and their bytes, and refuses one that begins with `!`.
const EYES: &str = r"
;({
  load(weights, conf) { return {vision: weights.files['mmproj.gguf'] && !conf.broken ? 'here' : null}; },
  info(model) { return {context: 2048, template: 'plain', tool_format: null, vision: model.vision}; },
  generate(model, messages, opts, onToken) {
    const images = opts.images || [];
    if (images.length && !model.vision) throw new Error('image refused: the model was loaded with no vision tower');
    if (opts.slow) while (onToken('.') !== false);
    if (images.some(i => i[0] === 33)) throw new Error('image refused: image 1: no picture');
    const text = images.map(i => Array.from(i).join(' ')).join(', ');
    return {text, finish: 'stop', usage: {input: 1, cached: 0, output: 1}};
  },
})
";

/// A model sees once its vision file is here too (which no other download brings) and its setting does not say no; its
/// images reach the script as bytes, one it refuses is the request's fault, and a helper of before them is named.
#[test]
fn a_model_sees_images_once_its_vision_file_is_here() {
    let scratch = Scratch::new("eyes");
    let sha: String = Sha256::digest(CONFIG)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let file = |path: &str| serde_json::json!({"path": path, "url": format!("https://models.example/{path}"), "sha256": sha, "size": CONFIG.len()});
    let catalog = serde_json::json!({"format": 1, "models": [{"id": "eyes", "mode": "chat",
        "script": "component://framework/ml/eyes.js", "files": [file("config.json")], "vision": file("mmproj.gguf"),
        "licence": {"code": "MIT", "weights": "MIT"}, "attribution": "Tiny test models", "working_memory_mb": 1}]});
    scratch.write("fw/ml/catalog.json", catalog.to_string().as_bytes());
    scratch.write("fw/ml/eyes.js", EYES.as_bytes());
    scratch.downloaded("eyes");
    let fetch = MemoryFetch(
        HashMap::from([("https://models.example/mmproj.gguf".to_string(), CONFIG.to_vec())]),
        std::sync::atomic::AtomicUsize::new(0),
    );
    let set: Arc<Mutex<Option<serde_json::Value>>> = Arc::default();
    let row_set = Arc::clone(&set);
    let engine = scratch.engine("auto", Arc::new(fetch)).with_rows(Arc::new(move |name| {
        (name == "eyes").then(|| LocalModelRow {
            id: "eyes".to_string(),
            settings: lock(&row_set).clone(),
            ..LocalModelRow::default()
        })
    }));
    let eyes = model("eyes", "eyes");
    let ask = |images: Vec<Vec<u8>>| {
        let request = ChatRequest {
            messages: serde_json::json!([{"role": "user",
                "content": (0..images.len()).map(moqui_ml_proto::image::part).collect::<Vec<_>>()}]),
            options: serde_json::json!({"max_tokens": 8}),
            images,
            ..ChatRequest::default()
        };
        engine.chat(&eyes, &request, &mut |_| true, &within())
    };
    assert_eq!(ask(Vec::new()).unwrap().text, "");
    let why = engine.blind(&eyes).expect("blind");
    assert!(why.contains("moqui models fetch eyes --vision"), "{why}");
    // it comes while a call runs on the loaded model: said so, and used once that call is over
    let (running, stop) = (AtomicBool::new(false), AtomicBool::new(false));
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let request = ChatRequest {
                messages: serde_json::json!([{"role": "user", "content": "x"}]),
                options: serde_json::json!({"slow": true}),
                ..ChatRequest::default()
            };
            let on_text = &mut |_: &str| {
                running.store(true, Ordering::SeqCst);
                !stop.load(Ordering::SeqCst)
            };
            engine.chat(&eyes, &request, on_text, &within()).unwrap();
        });
        let until = |what: &dyn Fn() -> bool| {
            let end = Instant::now() + Duration::from_secs(10);
            while !what() && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(what());
        };
        until(&|| running.load(Ordering::SeqCst));
        engine.start_vision_download("eyes").unwrap();
        until(&|| {
            engine
                .blind(&eyes)
                .is_some_and(|why| why.contains("while the model is in use"))
        });
        stop.store(true, Ordering::SeqCst);
        until(&|| engine.blind(&eyes).is_none());
    });
    // loaded without it by the text call above, it is loaded again with it
    assert_eq!(ask(vec![vec![1, 2], vec![255]]).unwrap().text, "1 2, 255");
    match ask(vec![b"!".to_vec()]) {
        Err(LocalError::Invalid(why)) => assert!(why.contains("image 1: no picture"), "{why}"),
        other => panic!("{other:?}"),
    }
    // a tower that its load leaves out: the model sees nothing as it is loaded
    *lock(&set) = Some(serde_json::json!({"broken": true}));
    engine.forget("eyes");
    // what each chat asks first
    assert_eq!(engine.context(&eyes, &within()), Some(2048));
    let why = engine.blind(&eyes).expect("blind");
    assert!(why.contains("did not load"), "{why}");
    *lock(&set) = Some(serde_json::json!({"vision": false}));
    assert!(engine.blind(&eyes).unwrap().contains("setting is off"));
    engine.shutdown();

    let mut hello = moqui_ml_proto::message::Hello::new("0.1.0");
    assert_eq!(takes_no_images(&hello), None);
    hello.protocol.1 = moqui_ml_proto::IMAGES - 1;
    assert!(takes_no_images(&hello).unwrap().contains("./moq build"));
    assert!(holds_no_conversation(&hello).unwrap().contains("./moq build"));
    hello.protocol.1 = moqui_ml_proto::LIVE;
    assert_eq!(holds_no_conversation(&hello), None);
}

/// A family's variant on the GPU `auto` takes may go to another that has room; one tried on the CPU, set to a device by its
/// row, or under an `ml@device` that names one, may not.
#[test]
fn a_familys_variant_may_go_to_another_gpu_unless_one_is_set() {
    let scratch = Scratch::new("family-other-gpus");
    family_catalog(&scratch);
    let engine = engine_claiming(&scratch, "", vec![claimed_gpu(16 << 30)]);
    let may = |own: Option<DeviceKind>, ml_device: DeviceKind, device: DeviceKind| {
        let mut spec = engine.spec_named("tiny-tts").expect("a spec");
        spec.device = own;
        try_on(&mut spec, ml_device, device);
        assert_eq!(spec.device, Some(device));
        spec.settings["other_gpus"] == true
    };
    let (auto, gpu) = (DeviceKind::Auto, DeviceKind::Cuda(0));
    assert!(may(None, auto, gpu) && may(Some(auto), auto, gpu));
    assert!(!may(None, auto, DeviceKind::Cpu) && !may(None, gpu, gpu));
    assert!(!may(Some(DeviceKind::Cuda(1)), auto, DeviceKind::Cuda(1)));
}

/// The files of a model that were found to be the catalog's are not read whole again, by the next server either, while they
/// are the files they were; Check the files reads them anew and names one that is not the catalog's.
#[test]
fn files_found_to_be_the_catalogs_are_not_read_again() {
    use moqui_ml_meta::store::checked::Checks;
    let scratch = Scratch::new("checked");
    scratch.downloaded("tiny-embed");
    let record = scratch.0.join("db/ml-checked.json");
    let engine = || {
        let checks = Checks::with_settled(record.clone(), Duration::ZERO);
        scratch
            .engine("ask", Arc::new(MemoryFetch::default()))
            .with_checks(checks)
    };
    let embedder = model("embed-model", "tiny-embed");
    let first = engine();
    assert_eq!(first.files_checked("tiny-embed"), None);
    first
        .embed(&embedder, &["a".to_string()], EmbedKind::Document, &within())
        .unwrap();
    let Some(checked) = first.files_checked("tiny-embed") else {
        // a file system that tells no identity: every file is checked at each load
        return;
    };
    let next = engine();
    assert_eq!(
        next.files_checked("tiny-embed"),
        Some(checked),
        "kept for the next server"
    );
    let spec = next.spec(&embedder, Mode::Embed).unwrap();
    assert_eq!(next.checked_files(&spec).len(), 1);
    assert_eq!(next.check_files("tiny-embed", &within()).unwrap(), Vec::<String>::new());
    assert!(next.files_checked("tiny-embed").unwrap() > checked, "read anew");
    // other bytes in its place
    scratch.write("models/tiny-embed/config.json", b"{\"hidden_size\": 5}");
    assert!(next.checked_files(&spec).is_empty());
    assert_eq!(next.check_files("tiny-embed", &within()).unwrap(), ["config.json"]);
    assert_eq!(next.files_checked("tiny-embed"), None);
}

/// A model that is loaded ahead is loaded once: those who ask for it again, and a call that comes meanwhile, wait for that load.
#[test]
fn a_load_ahead_is_one_for_all_who_wait_for_it() {
    let scratch = Scratch::new("ahead");
    scratch.downloaded("tiny-embed");
    let begins = "function load(weights, conf) {";
    let slow = EMBED.replacen(
        begins,
        &format!("{begins} const until = Date.now() + 700; while (Date.now() < until) {{}}"),
        1,
    );
    assert_ne!(slow, EMBED);
    scratch.write("fw/ml/tiny_embed.js", slow.as_bytes());
    let engine = scratch.engine("ask", Arc::new(MemoryFetch::default()));
    let embedder = model("embed-model", "tiny-embed");
    assert!(!engine.in_memory(&embedder));
    std::thread::scope(|scope| {
        for _ in 0..3 {
            scope.spawn(|| engine.load(&embedder, &within()).unwrap());
        }
        while lock(&engine.loads).is_empty() && !engine.in_memory(&embedder) {
            std::thread::sleep(Duration::from_millis(1));
        }
        let texts = ["a".to_string()];
        assert_eq!(
            engine
                .embed(&embedder, &texts, EmbedKind::Document, &within())
                .unwrap()
                .len(),
            1
        );
    });
    let loaded = engine.engine().loaded();
    assert_eq!((loaded.len(), loaded[0].busy + loaded[0].idle), (1, 1), "{loaded:?}");
    assert!(engine.in_memory(&embedder) && lock(&engine.loads).is_empty());
    while !engine.idle("tiny-embed") {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(engine.unload("tiny-embed"), 1);
    std::thread::sleep(JUST_OPENED + Duration::from_millis(600));
    assert!(!engine.in_memory(&embedder), "it was unloaded");
    // a plain call loads it again: it is not in memory until that is done
    engine
        .embed(&embedder, &["a".to_string()], EmbedKind::Document, &within())
        .unwrap();
    while !engine.idle("tiny-embed") {
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(JUST_OPENED);
    assert_eq!(engine.unload("tiny-embed"), 1);
    std::thread::sleep(Duration::from_millis(600));
    std::thread::scope(|scope| {
        scope.spawn(|| {
            engine
                .embed(&embedder, &["a".to_string()], EmbedKind::Document, &within())
                .unwrap()
        });
        while lock(&engine.opens)["tiny-embed"].opening == 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
        std::thread::sleep(Duration::from_millis(200));
        assert!(!engine.in_memory(&embedder), "a call loads it");
    });
    let missing = model("m", "tiny-classify");
    assert!(matches!(
        engine.load(&missing, &within()),
        Err(LocalError::NotDownloaded(_))
    ));
    assert!(lock(&engine.loads).is_empty());
}
