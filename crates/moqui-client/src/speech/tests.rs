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
// the TLS file server of the download tests, which needs the TLS proofs' certificates (crate::tls_tests, not on Android)
#[cfg(not(target_os = "android"))]
use std::io::{Read as _, Write as _};
#[cfg(not(target_os = "android"))]
use std::net::{TcpListener, TcpStream};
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

/// A tone for text: one 80 ms frame (1,920 samples at 24 kHz) a word, the voice's name in the first sample; `slowly`
/// takes 600 ms, so a test sees the model in use.
const TTS: &str = r"
({
  load() { return {}; },
  voices() { return [{id: 'ryan'}, {id: 'serena'}]; },
  speak(model, text, opts, onFrame) {
    if (text === 'slowly') { const end = Date.now() + 600; while (Date.now() < end) {} }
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

// Distinct hashes keep the download tests on the network even when the other model is installed.
const TTS_WEIGHTS: &[u8] = br#"{"says": true}"#;

fn weights(id: &str) -> &'static [u8] {
    if id == "fake-tts" {
        TTS_WEIGHTS
    } else {
        WEIGHTS
    }
}

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

fn entry(id: &str, mode: &str, script: &str, voices: &str) -> String {
    format!(
        r#"{{"id": "{id}", "mode": "{mode}", "name": "Fake {id}", "script": "{script}",
            "files": [{{"path": "config.json", "url": "https://models.example/{id}/config.json", "sha256": "{}", "size": {}}}],
            "licence": {{"code": "Apache-2.0", "weights": "Apache-2.0"}}, "attribution": "Fake {id} by the tests",
            "languages": ["en"], "voices": [{voices}], "working_memory_mb": 1}}"#,
        sha256(weights(id)),
        weights(id).len()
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
    /// The offset each request asked from.
    offsets: Mutex<Vec<u64>>,
    /// Waits this long before each body, so a test can see a download under way.
    delay: Duration,
    /// Failures the next requests answer, in order, before any answers the file.
    failures: Mutex<Vec<String>>,
    /// Writes the body a byte at a time, waiting this long before each, so a test can change the network mid-file.
    trickle: Duration,
    /// The network a failure answered by `cut` makes metered first: Wi-Fi gone, the request cut with it.
    cut_network: Option<Arc<FakeNetwork>>,
    cut: std::sync::atomic::AtomicUsize,
}

impl Fetch for FakeFetch {
    fn get(&self, url: &str, offset: u64, sink: &mut dyn Sink) -> Result<(), String> {
        self.asked.lock().expect("asked").push(url.to_string());
        self.offsets.lock().expect("offsets").push(offset);
        std::thread::sleep(self.delay);
        if let Some(network) = &self.cut_network {
            if self.cut.load(Ordering::SeqCst) > 0 {
                self.cut.fetch_sub(1, Ordering::SeqCst);
                network.0.store(true, Ordering::SeqCst);
                return Err(format!("{url} stopped: connection reset"));
            }
        }
        {
            let mut failures = self.failures.lock().expect("failures");
            if !failures.is_empty() {
                return Err(failures.remove(0));
            }
        }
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
        if self.trickle.is_zero() {
            return sink.write(&body[from..]).map_err(|error| error.to_string());
        }
        for byte in &body[from..] {
            std::thread::sleep(self.trickle);
            sink.write(std::slice::from_ref(byte))
                .map_err(|error| error.to_string())?;
        }
        Ok(())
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
    scratch.write(&format!("models/{id}/config.json"), weights(id));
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
        (Mode::Tts, "missing", TTS_WEIGHTS.len() as u64)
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

    // as it is made: each frame given as it comes, the answer's pcm empty; a false stops the model there
    let mut frames = Vec::new();
    let streamed = speech
        .speak_frames("Hello there, reader", Some("serena"), &mut |frame| {
            frames.push(frame.len());
            true
        })
        .expect("spoken");
    assert_eq!(
        (frames.len(), frames.iter().sum::<usize>()),
        (3, 3 * 1920),
        "a frame a word, each as it came"
    );
    assert!(streamed.pcm.is_empty() && streamed.first_millis.is_some());
    let mut given = 0;
    let _ = speech.speak_frames("one two three four five", None, &mut |_| {
        given += 1;
        given < 2
    });
    assert_eq!(given, 2, "nothing given after the stop");
    // the page's audio as it is made: 16-bit little-endian samples in base64
    let piece = pcm16_le_base64(&[0.5, -1.0, 2.0]);
    assert_eq!(pcm16_base64(&piece).unwrap().len(), 3);
    assert_eq!(
        pcm16_le(&base64_bytes(&piece)),
        vec![16384.0 / 32768.0, -32767.0 / 32768.0, 32767.0 / 32768.0]
    );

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
        TTS_WEIGHTS.to_vec(),
    ));
    let speech = speech(&scratch, Arc::clone(&fetch));
    assert!(speech.download("nothing-such", false).is_err());
    speech.download("fake-tts", false).expect("started");
    assert_eq!(state_of(&speech, "fake-tts").state, "downloading");
    speech.download("fake-tts", false).expect("one under way goes on");
    wait_for(&speech, "fake-tts", "present");
    assert_eq!(fetch.asked.lock().expect("asked").len(), 1, "fetched once");
    assert!(speech.speak("one", None).is_ok());

    // a file whose hash is not the catalog's is removed and refused
    fetch.files.lock().expect("files").push((
        "https://models.example/fake-stt/config.json".to_string(),
        b"{\"fake\": nope}".to_vec(),
    ));
    speech.download("fake-stt", false).expect("started");
    let failed = wait_for(&speech, "fake-stt", "failed");
    assert!(
        failed.message.as_deref().is_some_and(|why| why.contains("SHA-256")),
        "{failed:?}"
    );
    assert!(speech.ready(Mode::Stt).is_none());

    // not while a reading by it is under way: the model stays whole
    let reading = {
        let speech = Arc::clone(&speech);
        std::thread::spawn(move || speech.speak("slowly", None))
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while !in_use(&speech, "fake-tts") {
        assert!(Instant::now() < deadline, "the reading never started");
        std::thread::sleep(Duration::from_millis(5));
    }
    let busy = speech.remove("fake-tts").expect_err("in use");
    assert!(busy.contains("in use"), "{busy}");
    assert!(reading.join().expect("joined").is_ok());
    assert_eq!(state_of(&speech, "fake-tts").state, "present");

    speech.remove("fake-tts").expect("removed");
    assert_eq!(state_of(&speech, "fake-tts").state, "missing");
    assert!(!scratch.0.join("models/fake-tts").exists());
    assert_eq!(removed_dirs(&scratch), 0, "moved aside, then deleted");
    assert!(speech.speak("one", None).is_err());
}

/// Whether a session of `id` is held by a call now.
fn in_use(speech: &DeviceSpeech, id: &str) -> bool {
    moqui_lib::sync::lock(&speech.engine)
        .as_ref()
        .is_some_and(|engine| engine.loaded().iter().any(|model| model.id == id && model.busy > 0))
}

/// The removed models' directories left in the store.
fn removed_dirs(scratch: &Scratch) -> usize {
    std::fs::read_dir(scratch.0.join("models")).map_or(0, |entries| {
        entries
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().starts_with(REMOVED_PREFIX))
            .count()
    })
}

#[test]
fn what_a_removal_could_not_delete_is_deleted_at_the_next_start() {
    let scratch = Scratch::new("sweep");
    install(&scratch, "fake-stt");
    // as Windows leaves a removed model whose file a session still mapped
    scratch.write("models/.removed-fake-tts-1/model.safetensors", WEIGHTS);
    scratch.write("models/.hidden-other/kept", WEIGHTS);
    let speech = speech(&scratch, Arc::default());
    assert_eq!(removed_dirs(&scratch), 0);
    assert!(
        scratch.0.join("models/.hidden-other/kept").exists(),
        "only a removed model's"
    );
    assert_eq!(state_of(&speech, "fake-stt").state, "present");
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
    speech.download("fake-stt", false).expect("started");
    assert!(speech.cancel("fake-stt"));
    let stopping = speech
        .download("fake-stt", false)
        .expect_err("the cancelled one is still stopping");
    assert!(stopping.contains("still stopping"), "{stopping}");
    wait_for(&speech, "fake-stt", "cancelled");
    assert!(!speech.cancel("fake-stt"), "none under way");

    install(&scratch, "fake-tts");
    assert!(speech.speak("before", None).is_ok());
    speech.shutdown();
    assert!(speech.speak("after", None).expect_err("stopped").contains("stopped"));
}

/// The phone's network in a test: metered until told otherwise.
struct FakeNetwork(std::sync::atomic::AtomicBool);

impl Network for FakeNetwork {
    fn metered(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// plans/archive/Machine-Learning.md §2.10, as the map packages on the phone: a download the person keeps to unmetered
/// networks waits while the network is metered and goes on when it is not; one not kept to them, or a cancel, does not
/// wait.
#[test]
fn a_download_kept_to_unmetered_networks_waits_while_the_network_is_metered() {
    let scratch = Scratch::new("unmetered");
    let fetch = Arc::new(FakeFetch::default());
    for id in ["fake-stt", "fake-tts"] {
        fetch
            .files
            .lock()
            .expect("files")
            .push((format!("https://models.example/{id}/config.json"), weights(id).to_vec()));
    }
    let speech = speech(&scratch, Arc::clone(&fetch));
    let network = Arc::new(FakeNetwork(std::sync::atomic::AtomicBool::new(true)));
    speech.set_network(Arc::clone(&network) as Arc<dyn Network>);

    speech.download("fake-tts", true).expect("started");
    wait_for(&speech, "fake-tts", "waiting");
    assert!(speech.ready(Mode::Tts).is_none());
    std::thread::sleep(NETWORK_CHECK * 2);
    assert_eq!(state_of(&speech, "fake-tts").state, "waiting", "still metered");
    assert!(
        fetch.asked.lock().expect("asked").is_empty(),
        "nothing fetched on a metered network"
    );
    speech.download("fake-tts", true).expect("one waiting goes on");

    // the person did not keep this one to unmetered networks: it goes now
    speech.download("fake-stt", false).expect("started");
    wait_for(&speech, "fake-stt", "present");

    network.0.store(false, Ordering::SeqCst);
    wait_for(&speech, "fake-tts", "present");
    assert_eq!(fetch.asked.lock().expect("asked").len(), 2);

    // a cancel ends a waiting download
    speech.remove("fake-tts").expect("removed");
    network.0.store(true, Ordering::SeqCst);
    speech.download("fake-tts", true).expect("started");
    wait_for(&speech, "fake-tts", "waiting");
    assert!(speech.cancel("fake-tts"));
    wait_for(&speech, "fake-tts", "cancelled");
}

/// plans/archive/Machine-Learning.md §2.10: on the phone the models run while the app is in front. In the background an
/// idle model unloads, a reading under way stops and its model unloads as it ends, and calls are refused until the app
/// is in front again.
#[test]
fn in_the_background_the_models_unload_and_calls_are_refused() {
    let scratch = Scratch::new("background");
    let speech = speech(&scratch, Arc::default());
    install(&scratch, "fake-stt");
    install(&scratch, "fake-tts");
    assert!(speech.transcribe(vec![0.1; 160], None).is_ok());
    assert!(state_of(&speech, "fake-stt").loaded);

    let reading = {
        let speech = Arc::clone(&speech);
        std::thread::spawn(move || speech.speak("slowly", None))
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while !in_use(&speech, "fake-tts") {
        assert!(Instant::now() < deadline, "the reading never started");
        std::thread::sleep(Duration::from_millis(5));
    }
    speech.set_foreground(false);
    assert!(!state_of(&speech, "fake-stt").loaded, "the idle model unloads at once");
    let stopped = reading.join().expect("joined").expect_err("the reading is interrupted");
    assert!(stopped.contains("only while the app is open"), "{stopped}");
    assert!(!state_of(&speech, "fake-tts").loaded, "the reading's model unloads");
    let refused = speech.speak("hello", None).expect_err("in the background");
    assert!(refused.contains("only while the app is open"), "{refused}");
    assert!(speech.transcribe(vec![0.1; 160], None).is_err());

    speech.set_foreground(true);
    assert!(speech.speak("hello", None).is_ok());
    assert!(speech.transcribe(vec![0.1; 160], None).is_ok());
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

/// What a fetch wrote: where it began and the bytes (the TLS file server's tests, not on Android).
#[cfg(not(target_os = "android"))]
#[derive(Default)]
struct Collected {
    from: Option<u64>,
    bytes: Vec<u8>,
}

#[cfg(not(target_os = "android"))]
impl Sink for Collected {
    fn begin(&mut self, from: u64) -> io::Result<()> {
        self.from = Some(from);
        self.bytes.clear();
        Ok(())
    }

    fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }
}

/// A TLS server on loopback for [`HttpFetch`], its certificate for `localhost` from the test authority
/// (`tls_tests::issued`): `/hops/<n>` redirects to `/hops/<n - 1>` and `/hops/0` answers [`WEIGHTS`]; `/plain`
/// redirects to plain http; `/stall` sends its head and a part of its body, then nothing for two seconds. The client
/// trusts the authority and waits at most 500 ms for each answer and read.
#[cfg(not(target_os = "android"))]
fn file_server() -> (u16, HttpFetch) {
    let (root, identity) = crate::tls_tests::issued();
    let config = Arc::new(
        rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .expect("versions")
            .with_no_client_auth()
            .with_single_cert(identity.chain, identity.key)
            .expect("certificate"),
    );
    let listener = TcpListener::bind("127.0.0.1:0").expect("bound");
    let port = listener.local_addr().expect("address").port();
    std::thread::spawn(move || {
        for tcp in listener.incoming() {
            let Ok(tcp) = tcp else { return };
            let config = Arc::clone(&config);
            std::thread::spawn(move || answer_file(config, tcp));
        }
    });
    let client = reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_millis(500))
        .tls_certs_merge([reqwest::Certificate::from_der(&root).expect("root")])
        .build()
        .expect("client");
    (port, HttpFetch::with_client(client))
}

#[cfg(not(target_os = "android"))]
fn answer_file(config: Arc<rustls::ServerConfig>, tcp: TcpStream) {
    let _ = tcp.set_read_timeout(Some(Duration::from_secs(5)));
    let Ok(connection) = rustls::ServerConnection::new(config) else {
        return;
    };
    let mut tls = rustls::StreamOwned::new(connection, tcp);
    let mut head = Vec::new();
    let mut buffer = [0_u8; 4096];
    while !head.windows(4).any(|end| end == b"\r\n\r\n") {
        match tls.read(&mut buffer) {
            Ok(0) | Err(_) => return,
            Ok(read) => head.extend_from_slice(&buffer[..read]),
        }
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let path = head.split_whitespace().nth(1).unwrap_or("").to_string();
    let redirect =
        |to: &str| format!("HTTP/1.1 302 Found\r\nlocation: {to}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
    let reply = match path.strip_prefix("/hops/").and_then(|n| n.parse::<u32>().ok()) {
        Some(0) => {
            let mut reply = format!(
                "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                WEIGHTS.len()
            )
            .into_bytes();
            reply.extend_from_slice(WEIGHTS);
            reply
        }
        Some(n) => redirect(&format!("/hops/{}", n - 1)).into_bytes(),
        None if path == "/plain" => redirect("http://localhost/hops/0").into_bytes(),
        None if path == "/stall" => {
            let _ = tls.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 100\r\nconnection: close\r\n\r\nten bytes.");
            let _ = tls.flush();
            std::thread::sleep(Duration::from_secs(2));
            return;
        }
        None => b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n".to_vec(),
    };
    let _ = tls.write_all(&reply);
    tls.conn.send_close_notify();
    let _ = tls.flush();
}

#[test]
#[cfg(not(target_os = "android"))]
fn the_download_follows_at_most_five_redirects_https_only_and_ends_when_the_server_stalls() {
    let (port, fetch) = file_server();
    let at = |path: &str| format!("https://localhost:{port}{path}");

    let mut sink = Collected::default();
    fetch.get(&at("/hops/5"), 0, &mut sink).expect("five redirects");
    assert_eq!((sink.from, sink.bytes.as_slice()), (Some(0), WEIGHTS));

    let mut sink = Collected::default();
    let refused = fetch.get(&at("/hops/6"), 0, &mut sink).expect_err("six redirects");
    assert!(refused.contains("redirected more than 5 times"), "{refused}");
    assert_eq!(sink.from, None, "nothing written");

    let plain = fetch
        .get(&at("/plain"), 0, &mut Collected::default())
        .expect_err("http");
    assert!(plain.contains("not https"), "{plain}");
    let missing = fetch
        .get(&at("/nothing"), 0, &mut Collected::default())
        .expect_err("404");
    assert!(missing.contains("answered 404"), "{missing}");

    let started = Instant::now();
    let mut sink = Collected::default();
    let stalled = fetch.get(&at("/stall"), 0, &mut sink).expect_err("stalled");
    assert!(stalled.contains("stopped"), "{stalled}");
    assert!(
        started.elapsed() < Duration::from_millis(1800),
        "ended by the idle timeout, not the server"
    );
    assert_eq!(sink.bytes, b"ten bytes.", "what arrived was written, for a resume");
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

/// B2 of the Android review (plans/archive/Machine-Learning.md §2.10): a model still loading when the app goes to the
/// background is interrupted with its engine, not loaded there, and the call is refused; in front again the next call
/// makes a new engine.
#[test]
fn a_load_under_way_when_the_app_goes_to_the_background_is_interrupted() {
    let scratch = Scratch::new("pause-load");
    let speech = speech(&scratch, Arc::default());
    install(&scratch, "fake-stt");
    // a load of five seconds, unless interrupted
    scratch.write(
        "ml/fake_stt.js",
        STT.replace(
            "load() { return {}; }",
            "load() { const end = Date.now() + 5000; while (Date.now() < end) {} return {}; }",
        )
        .as_bytes(),
    );
    let started = Instant::now();
    let dictation = {
        let speech = Arc::clone(&speech);
        std::thread::spawn(move || speech.transcribe(vec![0.1; 160], None))
    };
    let deadline = Instant::now() + Duration::from_secs(4);
    while !in_use(&speech, "fake-stt") {
        assert!(Instant::now() < deadline, "the load never started");
        std::thread::sleep(Duration::from_millis(5));
    }
    speech.set_foreground(false);
    let refused = dictation.join().expect("joined").expect_err("in the background");
    assert!(refused.contains("only while the app is open"), "{refused}");
    speech.wait_stopped();
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "the load was interrupted, not run to its end: {:?}",
        started.elapsed()
    );
    assert!(
        moqui_lib::sync::lock(&speech.engine).is_none(),
        "no engine in the background"
    );
    assert!(
        speech.transcribe(vec![0.1; 160], None).is_err(),
        "refused in the background"
    );

    scratch.write("ml/fake_stt.js", STT.as_bytes());
    speech.set_foreground(true);
    assert!(speech.transcribe(vec![0.1; 160], None).is_ok(), "a new engine in front");
}

/// A download kept to unmetered networks pauses when the network turns metered mid-file, keeping what arrived, and goes
/// on from there when it is not.
#[test]
fn a_download_pauses_when_the_network_turns_metered_and_goes_on_from_there() {
    let scratch = Scratch::new("metered-mid");
    let fetch = Arc::new(FakeFetch {
        trickle: Duration::from_millis(60),
        ..FakeFetch::default()
    });
    fetch.files.lock().expect("files").push((
        "https://models.example/fake-tts/config.json".to_string(),
        TTS_WEIGHTS.to_vec(),
    ));
    let speech = speech(&scratch, Arc::clone(&fetch));
    let network = Arc::new(FakeNetwork(std::sync::atomic::AtomicBool::new(false)));
    speech.set_network(Arc::clone(&network) as Arc<dyn Network>);
    speech.download("fake-tts", true).expect("started");
    std::thread::sleep(Duration::from_millis(250));
    network.0.store(true, Ordering::SeqCst);
    let waiting = wait_for(&speech, "fake-tts", "waiting");
    assert!(
        waiting.done > 0 && waiting.done < TTS_WEIGHTS.len() as u64,
        "{waiting:?}"
    );
    network.0.store(false, Ordering::SeqCst);
    wait_for(&speech, "fake-tts", "present");
    let offsets = fetch.offsets.lock().expect("offsets").clone();
    assert_eq!(offsets.len(), 2, "{offsets:?}");
    assert!(offsets[1] > 0, "resumed where it paused: {offsets:?}");
}

/// A request cut as Wi-Fi goes (a fetch error with the network metered now) waits as the pause does, not failed and
/// not counted as a retry.
#[test]
fn a_fetch_cut_as_the_network_turns_metered_waits_and_goes_on() {
    let scratch = Scratch::new("cut");
    let network = Arc::new(FakeNetwork(std::sync::atomic::AtomicBool::new(false)));
    let fetch = Arc::new(FakeFetch {
        cut_network: Some(Arc::clone(&network)),
        cut: std::sync::atomic::AtomicUsize::new(1),
        ..FakeFetch::default()
    });
    fetch.files.lock().expect("files").push((
        "https://models.example/fake-stt/config.json".to_string(),
        WEIGHTS.to_vec(),
    ));
    let speech = speech(&scratch, Arc::clone(&fetch));
    speech.set_network(Arc::clone(&network) as Arc<dyn Network>);
    speech.download("fake-stt", true).expect("started");
    wait_for(&speech, "fake-stt", "waiting");
    network.0.store(false, Ordering::SeqCst);
    wait_for(&speech, "fake-stt", "present");
    assert_eq!(fetch.asked.lock().expect("asked").len(), 2);
}

/// A download that fails on the network goes on by range a few times, waiting longer each time (a frozen app's comes
/// back to a dead connection); a server's refusal is not asked again, and one that keeps failing is failed.
#[test]
fn a_download_failed_on_the_network_is_retried_a_few_times_but_not_a_refusal() {
    let scratch = Scratch::new("retry");
    let fetch = Arc::new(FakeFetch::default());
    fetch.files.lock().expect("files").push((
        "https://models.example/fake-stt/config.json".to_string(),
        WEIGHTS.to_vec(),
    ));
    *fetch.failures.lock().expect("failures") = vec![
        "models.example stopped: connection reset".to_string(),
        "models.example answered 503".to_string(),
    ];
    let speech = speech(&scratch, Arc::clone(&fetch));
    speech.download("fake-stt", false).expect("started");
    wait_for(&speech, "fake-stt", "present");
    assert_eq!(fetch.asked.lock().expect("asked").len(), 3, "two retries");

    // not there: refused at once
    speech.download("fake-tts", false).expect("started");
    let failed = wait_for(&speech, "fake-tts", "failed");
    assert!(
        failed.message.as_deref().is_some_and(|why| why.contains("404")),
        "{failed:?}"
    );
    assert_eq!(fetch.asked.lock().expect("asked").len(), 4, "a 404 is not asked again");

    // failing every time: failed after the retries
    fetch.asked.lock().expect("asked").clear();
    *fetch.failures.lock().expect("failures") =
        vec!["models.example stopped: timed out".to_string(); DOWNLOAD_RETRIES + 1];
    speech.remove("fake-stt").expect("removed");
    speech.download("fake-stt", false).expect("started");
    wait_for(&speech, "fake-stt", "failed");
    assert_eq!(fetch.asked.lock().expect("asked").len(), DOWNLOAD_RETRIES + 1);

    assert!(super::fetch::refused("models.example answered 404"));
    assert!(!super::fetch::refused("models.example answered 429"));
    assert!(!super::fetch::refused("models.example answered 502"));
    assert!(!super::fetch::refused("models.example stopped: connection reset"));
}

/// A download waiting for an unmetered network goes now when the person says so (download again, not kept to them).
#[test]
fn a_waiting_download_goes_now_when_asked() {
    let scratch = Scratch::new("now");
    let fetch = Arc::new(FakeFetch::default());
    fetch.files.lock().expect("files").push((
        "https://models.example/fake-tts/config.json".to_string(),
        TTS_WEIGHTS.to_vec(),
    ));
    let speech = speech(&scratch, Arc::clone(&fetch));
    let network = Arc::new(FakeNetwork(std::sync::atomic::AtomicBool::new(true)));
    speech.set_network(Arc::clone(&network) as Arc<dyn Network>);
    speech.download("fake-tts", true).expect("started");
    wait_for(&speech, "fake-tts", "waiting");
    speech.download("fake-tts", false).expect("now");
    wait_for(&speech, "fake-tts", "present");
    assert!(network.metered(), "on the metered network");
}

/// The phone unloads a model sooner than the desktop.
const _: () = assert!(PHONE_IDLE_UNLOAD_MINUTES < IDLE_UNLOAD_MINUTES);

/// The phone's engine: one model at a time, within a share of its memory, unloaded sooner than the desktop's.
#[test]
fn the_phone_holds_one_model_within_a_share_of_its_memory() {
    let config = phone_config(Path::new("models"));
    assert_eq!(config.max_concurrent, 1);
    assert_eq!(config.idle_unload_minutes, PHONE_IDLE_UNLOAD_MINUTES);
    assert_eq!(config.device, moqui_ml::device::DeviceKind::Cpu);
    assert_eq!(phone_memory_mb(Some(6 * 1024 * 1024 * 1024)), 3686);
    assert_eq!(
        phone_memory_mb(None),
        0,
        "no limit beyond the free memory when not known"
    );
}

fn base64_bytes(text: &str) -> Vec<u8> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.decode(text).unwrap()
}
