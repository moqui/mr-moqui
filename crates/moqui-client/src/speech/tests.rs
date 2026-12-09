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

//! Speech on the device with fake model scripts (fixed text for audio, a tone for text) run by the real engine, a fake
//! fetch for the downloads, and, opt-in, the framework's Qwen3 speech models from runtime/models timed as the desktop
//! app in client mode runs them.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use moqui_ml::catalog::Mode;
use moqui_ml::session::{EngineConfig, EngineHooks};
use moqui_ml::store::{Fetch, Sink};
use sha2::{Digest, Sha256};

use super::fetch::{range_start, redirected};
use super::*;

/// A directory of its own under the system's temporary directory, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("moqui-client-speech-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch");
        Scratch(dir)
    }

    fn write(&self, rel: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(rel);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
        std::fs::write(&path, bytes).expect("write");
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Fixed text for audio: the samples it was given and their first sample's sign, so a test sees what crossed.
const STT: &str = r"
({
  load() { return {}; },
  transcribe(model, pcm, opts) {
    if (pcm.length === 3) throw new Error('three samples are not speech');
    return {language: opts.language || 'English', text: ' heard ' + pcm.length + (pcm[0] < 0 ? ' negative ' : ' ')};
  },
})
";

/// A tone for text: one 80 ms frame (1,920 samples at 24 kHz) a word, the voice's name in the first sample.
const TTS: &str = r"
({
  load() { return {}; },
  voices() { return [{id: 'ryan'}, {id: 'serena'}]; },
  speak(model, text, opts, onFrame) {
    const words = text.split(/\s+/).length;
    for (let i = 0; i < words; i++) {
      const frame = new Float32Array(1920).fill(0.25);
      frame[0] = opts.voice === 'serena' ? -0.5 : 0.5;
      if (onFrame(frame, {index: i}) === false) return;
    }
  },
})
";

/// The weight file each fake model lists.
const WEIGHTS: &[u8] = b"{\"fake\": true}";

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

fn entry(id: &str, mode: &str, script: &str, voices: &str) -> String {
    format!(
        r#"{{"id": "{id}", "mode": "{mode}", "name": "Fake {id}", "script": "{script}",
            "files": [{{"path": "config.json", "url": "https://models.example/{id}/config.json", "sha256": "{}", "size": {}}}],
            "licence": {{"code": "Apache-2.0", "weights": "Apache-2.0"}}, "attribution": "Fake {id} by the tests",
            "languages": ["en"], "voices": [{voices}], "working_memory_mb": 1}}"#,
        sha256(WEIGHTS),
        WEIGHTS.len()
    )
}

/// The scripts directory (the framework's `ml/` as the app carries it), with a speech to text and a text to speech
/// model, and two the device leaves out: an embedder, and a script of another component.
fn scripts(scratch: &Scratch) -> PathBuf {
    scratch.write("ml/fake_stt.js", STT.as_bytes());
    scratch.write("ml/fake_tts.js", TTS.as_bytes());
    scratch.write("ml/fake_embed.js", b"({load() { return {}; }})");
    let catalog = format!(
        r#"{{"format": 1, "models": [{}, {}, {}, {}]}}"#,
        entry("fake-stt", "stt", "component://framework/ml/fake_stt.js", ""),
        entry(
            "fake-tts",
            "tts",
            "component://framework/ml/fake_tts.js",
            r#"{"id": "ryan"}, {"id": "serena"}"#
        ),
        entry("fake-embed", "embed", "component://framework/ml/fake_embed.js", "").replace(
            r#""working_memory_mb""#,
            r#""embedding": {"dims": 4}, "working_memory_mb""#
        ),
        entry("other-stt", "stt", "component://other/ml/fake_stt.js", ""),
    );
    scratch.write("ml/catalog.json", catalog.as_bytes());
    scratch.0.join("ml")
}

fn config(models: &Path) -> EngineConfig {
    EngineConfig {
        max_concurrent: 2,
        threads: 2,
        call_timeout: Duration::from_secs(10),
        stop_grace: Duration::from_millis(100),
        heap_floor_mb: 64,
        ..device_config(models)
    }
}

/// A fetch that answers each URL from a table, counting its requests.
#[derive(Default)]
struct FakeFetch {
    files: Mutex<Vec<(String, Vec<u8>)>>,
    asked: Mutex<Vec<String>>,
    /// Waits this long before each body, so a test can see a download under way.
    delay: Duration,
}

impl Fetch for FakeFetch {
    fn get(&self, url: &str, offset: u64, sink: &mut dyn Sink) -> Result<(), String> {
        self.asked.lock().expect("asked").push(url.to_string());
        std::thread::sleep(self.delay);
        let body = self
            .files
            .lock()
            .expect("files")
            .iter()
            .find(|(known, _)| known == url)
            .map(|(_, body)| body.clone())
            .ok_or_else(|| format!("{url} answered 404"))?;
        let from = usize::try_from(offset).expect("offset").min(body.len());
        sink.begin(offset).map_err(|error: io::Error| error.to_string())?;
        sink.write(&body[from..]).map_err(|error| error.to_string())
    }
}

fn speech(scratch: &Scratch, fetch: Arc<FakeFetch>) -> Arc<DeviceSpeech> {
    let scripts = scripts(scratch);
    Arc::new(DeviceSpeech::with(
        &scripts,
        config(&scratch.0.join("models")),
        EngineHooks::default(),
        fetch,
    ))
}

/// The model's files put in the store, as a download leaves them.
fn install(scratch: &Scratch, id: &str) {
    scratch.write(&format!("models/{id}/config.json"), WEIGHTS);
}

fn state_of(speech: &DeviceSpeech, id: &str) -> ModelInfo {
    speech
        .models()
        .into_iter()
        .find(|model| model.id == id)
        .unwrap_or_else(|| panic!("no model {id}"))
}

fn wait_for(speech: &DeviceSpeech, id: &str, state: &str) -> ModelInfo {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let model = state_of(speech, id);
        if model.state == state {
            return model;
        }
        assert!(Instant::now() < deadline, "{id} stayed {model:?}, not {state}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn only_the_frameworks_speech_models_are_offered_each_with_how_it_stands() {
    let scratch = Scratch::new("offered");
    let speech = speech(&scratch, Arc::default());
    let models = speech.models();
    let ids: Vec<&str> = models.iter().map(|model| model.id.as_str()).collect();
    assert_eq!(
        ids,
        ["fake-stt", "fake-tts"],
        "no embedder, no other component's script"
    );
    let tts = &models[1];
    assert_eq!(
        (tts.mode, tts.state, tts.bytes),
        (Mode::Tts, "missing", WEIGHTS.len() as u64)
    );
    assert_eq!(tts.licence.weights, "Apache-2.0");
    assert_eq!(tts.attribution, "Fake fake-tts by the tests");
    assert_eq!(tts.voices.len(), 2);
    assert!(speech.ready(Mode::Stt).is_none());

    install(&scratch, "fake-stt");
    assert_eq!(state_of(&speech, "fake-stt").state, "present");
    assert_eq!(speech.ready(Mode::Stt).map(|entry| entry.id.as_str()), Some("fake-stt"));
    // the page never sees a path
    let json = serde_json::to_string(&speech.models()).expect("json");
    assert!(!json.contains(&scratch.0.display().to_string()), "{json}");
}

#[test]
fn a_recording_is_transcribed_on_the_device_once_a_model_is_there() {
    let scratch = Scratch::new("transcribe");
    let speech = speech(&scratch, Arc::default());
    let refused = speech.transcribe(vec![0.1; 1600], None).expect_err("no model yet");
    assert!(refused.contains("No speech to text model"), "{refused}");

    install(&scratch, "fake-stt");
    let heard = speech
        .transcribe(pcm16_le(&(-1000i16).to_le_bytes().repeat(8000)), Some("en".to_string()))
        .expect("transcribed");
    assert_eq!(heard.text, "heard 8000 negative");
    assert_eq!(
        (heard.model.as_str(), heard.language.as_deref(), heard.audio_ms),
        ("fake-stt", Some("en"), 500)
    );
    let thrown = speech.transcribe(vec![0.0; 3], None).expect_err("the script throws");
    assert!(thrown.contains("three samples are not speech"), "{thrown}");
    assert!(speech.transcribe(vec![0.2; 16], None).is_ok(), "the session goes on");
    assert!(speech.transcribe(Vec::new(), None).is_err(), "empty");
    let long = vec![0.0; (MAX_TRANSCRIBE_SECONDS + 1) * TRANSCRIBE_RATE as usize];
    assert!(speech
        .transcribe(long, None)
        .expect_err("too long")
        .contains("longer than"));
    assert!(
        state_of(&speech, "fake-stt").loaded,
        "kept loaded for the next dictation"
    );
}

#[test]
fn a_text_is_spoken_on_the_device_in_a_voice_of_the_models() {
    let scratch = Scratch::new("speak");
    let speech = speech(&scratch, Arc::default());
    assert!(speech
        .speak("Hello there", None)
        .expect_err("no model yet")
        .contains("No text to speech model"));
    install(&scratch, "fake-tts");
    let spoken = speech.speak("  Hello there, reader  ", Some("serena")).expect("spoken");
    assert_eq!(spoken.model, "fake-tts");
    assert_eq!(spoken.pcm.len(), 3 * 1920, "a frame a word");
    assert!((spoken.pcm[0] + 0.5).abs() < 1e-6, "the voice asked for");
    assert!(spoken.first_millis.is_some_and(|first| first <= spoken.millis));
    assert!(speech
        .speak("Hi", Some("nobody"))
        .expect_err("not a voice of the model")
        .contains("no voice nobody"));
    assert!(speech.speak("   ", None).is_err());
    assert!(speech.speak(&"a".repeat(MAX_SPEAK_CHARS + 1), None).is_err());

    let wav = wav16(&spoken.pcm, SPEAK_RATE);
    assert_eq!(&wav[0..4], b"RIFF");
    assert_eq!(&wav[8..16], b"WAVEfmt ");
    assert_eq!(u32::from_le_bytes([wav[24], wav[25], wav[26], wav[27]]), 24_000);
    assert_eq!(wav.len(), 44 + 2 * 3 * 1920);
    assert_eq!(i16::from_le_bytes([wav[44], wav[45]]), -16384);
}

#[test]
fn a_model_is_downloaded_when_asked_checked_and_removed() {
    let scratch = Scratch::new("download");
    let fetch = Arc::new(FakeFetch {
        delay: Duration::from_millis(150),
        ..FakeFetch::default()
    });
    fetch.files.lock().expect("files").push((
        "https://models.example/fake-tts/config.json".to_string(),
        WEIGHTS.to_vec(),
    ));
    let speech = speech(&scratch, Arc::clone(&fetch));
    assert!(speech.download("nothing-such").is_err());
    speech.download("fake-tts").expect("started");
    assert_eq!(state_of(&speech, "fake-tts").state, "downloading");
    speech.download("fake-tts").expect("one under way goes on");
    wait_for(&speech, "fake-tts", "present");
    assert_eq!(fetch.asked.lock().expect("asked").len(), 1, "fetched once");
    assert!(speech.speak("one", None).is_ok());

    // a file whose hash is not the catalog's is removed and refused
    fetch.files.lock().expect("files").push((
        "https://models.example/fake-stt/config.json".to_string(),
        b"{\"fake\": nope}".to_vec(),
    ));
    speech.download("fake-stt").expect("started");
    let failed = wait_for(&speech, "fake-stt", "failed");
    assert!(
        failed.message.as_deref().is_some_and(|why| why.contains("SHA-256")),
        "{failed:?}"
    );
    assert!(speech.ready(Mode::Stt).is_none());

    speech.remove("fake-tts").expect("removed");
    assert_eq!(state_of(&speech, "fake-tts").state, "missing");
    assert!(!scratch.0.join("models/fake-tts").exists());
    assert!(speech.speak("one", None).is_err());
}

#[test]
fn a_download_stops_when_cancelled_and_at_shutdown_and_nothing_runs_after() {
    let scratch = Scratch::new("cancel");
    let fetch = Arc::new(FakeFetch {
        delay: Duration::from_millis(300),
        ..FakeFetch::default()
    });
    fetch.files.lock().expect("files").push((
        "https://models.example/fake-stt/config.json".to_string(),
        WEIGHTS.to_vec(),
    ));
    let speech = speech(&scratch, fetch);
    speech.download("fake-stt").expect("started");
    assert!(speech.cancel("fake-stt"));
    wait_for(&speech, "fake-stt", "cancelled");
    assert!(!speech.cancel("fake-stt"), "none under way");

    install(&scratch, "fake-tts");
    assert!(speech.speak("before", None).is_ok());
    speech.shutdown();
    assert!(speech.speak("after", None).expect_err("stopped").contains("stopped"));
}

#[test]
fn the_fetch_follows_https_redirects_and_resumes_by_range() {
    assert_eq!(range_start(Some("bytes 100-199/200")), Some(100));
    assert_eq!(range_start(Some("bytes */200")), None);
    assert_eq!(range_start(None), None);
    assert_eq!(
        redirected("https://huggingface.co/a/resolve/b/c", "https://cdn.example/x?sig=1").expect("https"),
        "https://cdn.example/x?sig=1"
    );
    assert_eq!(
        redirected("https://huggingface.co/a/resolve/b/c", "/d").expect("relative"),
        "https://huggingface.co/d"
    );
    assert!(redirected("https://huggingface.co/a", "http://cdn.example/x").is_err());
    assert_eq!(pcm16_le(&[0x00, 0x80, 0xff, 0x7f, 0x01]), vec![-1.0, 32767.0 / 32768.0]);
}

/// The repository's `rel`, looked for from this crate up (a worktree's checkout is under the main one).
fn find_up(rel: &str) -> Option<PathBuf> {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .map(|dir| dir.join(rel))
        .find(|path| path.exists())
}

/// 16 kHz 16-bit mono WAV samples (the test recording).
fn wav_samples(path: &Path) -> Vec<f32> {
    let bytes = std::fs::read(path).expect("wav");
    let at = bytes
        .windows(4)
        .position(|window| window == b"data")
        .expect("a data chunk");
    pcm16_le(&bytes[at + 8..])
}

/// M9 on the desktop as a client: one dictation and one read-aloud by the framework's Qwen3-ASR and Qwen3-TTS with
/// the catalog's settings (q8_0 on candle's CPU), as `speech_transcribe` and `speech_speak` run them, timed.
#[test]
#[ignore = "M9 timing: needs runtime/models/qwen3-asr-0.6b and qwen3-tts-0.6b-customvoice"]
fn the_desktop_dictates_and_reads_aloud_with_the_real_models() {
    let models = find_up("runtime/models/qwen3-asr-0.6b")
        .and_then(|dir| dir.parent().map(Path::to_path_buf))
        .expect("needs runtime/models/qwen3-asr-0.6b");
    let scripts = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework/ml");
    let recording = Path::new(env!("CARGO_MANIFEST_DIR")).join("../moqui-ml/testdata/audio/fogg16k.wav");
    let speech = DeviceSpeech::open(&scripts, &models);
    let present: Vec<String> = speech
        .models()
        .into_iter()
        .map(|model| format!("{} {}", model.id, model.state))
        .collect();
    println!("models: {present:?}");
    let pcm = wav_samples(&recording);
    for round in 1..=2 {
        let heard = speech.transcribe(pcm.clone(), None).expect("transcribed");
        println!(
            "dictation {round}: {:.1} s of audio in {} ms (RTF {:.3}), {}: {}",
            heard.audio_ms as f64 / 1000.0,
            heard.millis,
            heard.millis as f64 / heard.audio_ms as f64,
            heard.model,
            heard.text
        );
        assert!(heard.text.to_lowercase().contains("fogg"), "{}", heard.text);
    }
    let text = "Your message was sent. Phileas Fogg will read it when he is back from the Reform Club.";
    for round in 1..=2 {
        let spoken = speech.speak(text, None).expect("spoken");
        let audio_ms = spoken.pcm.len() as u64 * 1000 / u64::from(SPEAK_RATE);
        println!(
            "read-aloud {round}: {:.1} s of speech in {} ms (RTF {:.3}), first audio {} ms, {}",
            audio_ms as f64 / 1000.0,
            spoken.millis,
            spoken.millis as f64 / audio_ms as f64,
            spoken.first_millis.unwrap_or_default(),
            spoken.model
        );
        assert!(audio_ms > 2000);
    }
    speech.shutdown();
}
