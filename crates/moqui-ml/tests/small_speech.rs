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

//! The small speech models' scripts (framework `ml/tinyasr.js`, `ml/phonon.js` and `ml/pocket_tts.js`) through the session
//! engine.
//!
//! - The regression tests put stand-ins in the place of the native models (`ec.ml.TinyAsr`, `ec.ml.PocketTts`), so they need
//!   neither files nor the `small-speech` feature: the language chosen, a transcript's and a stream's shape, how a text is cut
//!   and ended, and a callback that stops the speech.
//! - The opt-in tests run the catalog's models in runtime/models, print how long they take and what they hear:
//!   `cargo test -p moqui-ml --release --features small-speech --test small_speech -- --ignored --nocapture`.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use moqui_ml::device::DeviceKind;
use moqui_ml::session::{
    Chunk, Engine, EngineConfig, EngineHooks, ErrorKind, Event, Mode, ModelSpec, Pcm, Request, Response, Session,
    Transcript,
};
use moqui_ml::store::need::Need;
use serde_json::{json, Value};

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn ml_dir() -> PathBuf {
    crate_dir().join("../../runtime/components/base/framework/ml")
}

fn engine() -> Engine {
    let config = EngineConfig {
        max_concurrent: 1,
        device: DeviceKind::Cpu,
        call_timeout: Duration::from_secs(300),
        ..EngineConfig::default()
    };
    Engine::new(config, EngineHooks::default())
}

static OPENED: AtomicUsize = AtomicUsize::new(0);

/// An engine and the directory of its made-up model.
struct Bench {
    engine: Engine,
    dir: PathBuf,
}

impl Bench {
    fn new(name: &str) -> Bench {
        let dir = std::env::temp_dir().join(format!("moqui-ml-small-speech-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a directory");
        Bench { engine: engine(), dir }
    }

    /// A session of the framework's `script` with `stand_in` run before it, over the (empty) `files`.
    fn open(&self, script: &str, mode: Mode, stand_in: &str, files: &[&str], settings: Value) -> Session {
        self.open_probe(&format!("{stand_in}\nec.ml.require('{script}')"), mode, files, settings)
    }

    /// A session of the script `source`.
    fn open_probe(&self, source: &str, mode: Mode, files: &[&str], settings: Value) -> Session {
        // a name of its own each time, or the engine would hand out the idle session of the one before
        let id = format!("stand-in-{}", OPENED.fetch_add(1, Ordering::Relaxed));
        let probe = self.dir.join(format!("{id}.js"));
        std::fs::write(&probe, source).expect("the probe");
        for file in files {
            let path = self.dir.join(file);
            std::fs::create_dir_all(path.parent().expect("a parent")).expect("a directory");
            std::fs::write(path, "x").expect("a file");
        }
        let spec = ModelSpec {
            id,
            mode,
            script: probe,
            script_sha256: None,
            settings,
            dir: self.dir.clone(),
            files: files.iter().map(|f| (*f).to_string()).collect(),
            file_sha256: Vec::new(),
            file_loads: Vec::new(),
            need: Need {
                weights_bytes: 0,
                working_bytes: 64 << 20,
                exact: true,
            },
            dtype: None,
            device: None,
            lib_roots: vec![ml_dir()],
        };
        self.engine.open(&spec, "test", json!({})).expect("opens")
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        self.engine.shutdown();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn transcribe(session: &Session, pcm: &[f32], language: Option<&str>) -> Result<Transcript, ErrorKind> {
    let request = Request::Transcribe {
        pcm: Pcm::F32(pcm.to_vec()),
        language: language.map(str::to_string),
        timestamps: true,
    };
    match session.call(request) {
        Ok(Response::Transcript(t)) => Ok(t),
        Ok(other) => panic!("not a transcript: {other:?}"),
        Err(e) => Err(e.kind),
    }
}

fn push(session: &Session, pcm: &[f32]) -> Option<String> {
    let request = Request::Push {
        pcm: Pcm::F32(pcm.to_vec()),
    };
    match session.call(request) {
        Ok(Response::Transcript(t)) => t.text,
        other => panic!("not a partial: {other:?}"),
    }
}

fn finish(session: &Session) -> Transcript {
    match session.call(Request::Finish) {
        Ok(Response::Transcript(t)) => t,
        other => panic!("not a transcript: {other:?}"),
    }
}

fn open_stream(session: &Session, options: Value) {
    match session.call(Request::OpenStream { options }) {
        Ok(Response::StreamOpened) => {}
        other => panic!("no stream: {other:?}"),
    }
}

/// Says `text`, stopping after `most` frames: the samples, and the response.
fn speak(session: &Session, text: &str, voice: Option<&str>, most: usize) -> (Vec<f32>, Response) {
    let mut pending = session.send(Request::Speak {
        text: text.to_string(),
        voice: voice.map(str::to_string),
        rate: None,
    });
    let (mut samples, mut frames) = (Vec::new(), 0);
    loop {
        match pending.next().expect("an event") {
            Event::Chunk(Chunk::Frame { pcm, .. }) => {
                samples.extend(pcm);
                frames += 1;
                if frames == most {
                    pending.stop();
                }
            }
            Event::Chunk(other) => panic!("{other:?}"),
            Event::Done(result) => return (samples, result.expect("spoke")),
        }
    }
}

// ---- TinyASR on a stand-in -----------------------------------------------------------------------------------------

/// A recognizer whose words say what it was asked: a recording is two pieces; a live one commits a word at each second
/// it is given and has one open. The language is told from the first sample: over 0.5 `es` surely, over 0.1 `it`
/// unsurely, else there is no speech.
const ASR: &str = r#"
const word = (text, start, join) => ({text, start, end: start + 0.5, join: !!join})
ec.ml.TinyAsr = class {
    constructor(files) { this.files = files; this.languages = ["en", "es", "it", "pt-BR"] }
    detect(pcm) {
        const loud = Math.max(pcm[0], pcm[pcm.length - 1])
        return loud > 0.5 ? {language: "es", probability: 0.9} : loud > 0.1 ? {language: "it", probability: 0.3} : null
    }
    transcribe(pcm, how, onPiece) {
        onPiece([word(how.language, 0), word("beam" + how.beam, 0.5), word("!", 1, true)])
        onPiece([])
        onPiece([word("Phrases:" + how.phrases.join("+"), 2)])
    }
    open(how) {
        let seconds = 0
        return {
            push(pcm) {
                const from = seconds
                seconds += pcm.length / 16000
                const committed = []
                for (let at = Math.floor(from); at + 1 <= seconds; at++) committed.push([word(how.language + at, at)])
                return {committed, open: committed.length ? [word("open", seconds)] : null}
            },
            finish: () => ({committed: [[word("last", seconds)]], open: []})
        }
    }
}
"#;

const ASR_FILES: [&str; 3] = [
    "models/en-es-it-pt.tzf.gz",
    "models/silero_vad.onnx.gz",
    "models/tinylid.bin.gz",
];

#[test]
fn a_transcript_has_a_segment_a_piece_with_its_words_in_the_language_asked_or_told() {
    let bench = Bench::new("transcribe");
    let settings = json!({"beam": 2, "phrases": ["Moqui", "Biziwork"]});
    let session = bench.open("tinyasr.js", Mode::Stt, ASR, &ASR_FILES, settings);

    let t = transcribe(&session, &[0.0; 16000], Some("en-US")).expect("a transcript");
    assert_eq!(t.language.as_deref(), Some("en"));
    assert_eq!(t.text.as_deref(), Some("en beam2! Phrases:Moqui+Biziwork"));
    assert_eq!(t.segments.len(), 2, "a piece with no words is none: {t:?}");
    assert_eq!((t.segments[0].start, t.segments[0].end), (0.0, 1.5));
    let words: Vec<&str> = t.segments[0].words.iter().map(|w| w.text.as_str()).collect();
    assert_eq!(words, ["en", "beam2", "!"]);

    // a language by its name, and one whose code in the pack has a region
    for (asked, code) in [
        ("Spanish", "es"),
        ("pt", "pt-BR"),
        ("portuguese", "pt-BR"),
        ("pt_br", "pt-BR"),
    ] {
        let t = transcribe(&session, &[0.0; 16000], Some(asked)).expect("a transcript");
        assert_eq!(t.language.as_deref(), Some(code), "{asked}");
    }
    let refused = transcribe(&session, &[0.0; 16000], Some("de")).expect_err("a language it does not have");
    assert!(
        format!("{refused:?}").contains("does not know the language 'de'"),
        "{refused:?}"
    );

    // none asked for: told from the speech, and nothing said where there is none
    let told = transcribe(&session, &[0.9; 16000], None).expect("a transcript");
    assert_eq!(told.language.as_deref(), Some("es"));
    let silence = transcribe(&session, &[0.0; 16000], None).expect("a transcript");
    assert!(silence.segments.is_empty() && silence.language.is_none(), "{silence:?}");
}

#[test]
fn a_stream_commits_sentences_and_holds_the_audio_until_it_can_tell_the_language() {
    let bench = Bench::new("stream");
    let session = bench.open("tinyasr.js", Mode::Stt, ASR, &ASR_FILES, json!({}));

    // a language given: heard from the first push, a partial only when something changed
    open_stream(&session, json!({"language": "en"}));
    assert_eq!(push(&session, &[0.0; 8000]), None);
    assert_eq!(push(&session, &[0.0; 8000]).as_deref(), Some("en0 open"));
    assert_eq!(push(&session, &[0.0; 1600]), None);
    assert_eq!(
        push(&session, &[]).as_deref(),
        Some("en0 open"),
        "a push of nothing asks for the text now"
    );
    let t = finish(&session);
    assert_eq!(
        (t.text.as_deref(), t.language.as_deref()),
        (Some("en0 last"), Some("en"))
    );
    assert_eq!(t.segments[1].start, 1.1);

    // none given: told once two seconds are held, which are then all heard
    open_stream(&session, json!({}));
    assert_eq!(push(&session, &[0.9; 16000]), None);
    assert_eq!(push(&session, &[0.9; 16000]).as_deref(), Some("es0 es1 open"));
    assert_eq!(finish(&session).text.as_deref(), Some("es0 es1 last"));

    // an unsure answer is taken at the third try
    open_stream(&session, json!({}));
    for _ in 0..2 {
        assert_eq!(push(&session, &[0.2; 32000]), None);
    }
    let text = push(&session, &[0.2; 32000]).expect("heard");
    assert!(text.starts_with("it0 it1") && text.ends_with("it5 open"), "{text}");
    finish(&session);

    // a long silence is let go but for its end, and the times still count from the stream's start
    open_stream(&session, json!({}));
    for _ in 0..16 {
        assert_eq!(push(&session, &[0.0; 32000]), None);
    }
    assert!(push(&session, &[0.9; 32000]).is_some());
    let t = finish(&session);
    assert_eq!(t.segments[0].start, 30.0, "{t:?}");

    // silence alone is no transcript
    open_stream(&session, json!({}));
    push(&session, &[0.0; 8000]);
    let t = finish(&session);
    assert!(t.segments.is_empty() && t.language.is_none(), "{t:?}");
}

// ---- numbers in words -----------------------------------------------------------------------------------------------

/// What `lib/spoken_numbers.js` makes of each `(language, text)`.
fn spoken(cases: &[(&str, &str)]) -> Vec<String> {
    let bench = Bench::new("numbers");
    let probe = format!(
        "const N = ec.ml.require('lib/spoken_numbers.js');
        ({{load: () => null, voices: () => {}.map(([language, text]) => ({{id: N.spoken(text, language)}}))}})",
        json!(cases)
    );
    let session = bench.open_probe(&probe, Mode::Tts, &[], json!({}));
    let Ok(Response::Voices(list)) = session.call(Request::Voices) else {
        panic!("no answer");
    };
    list.iter()
        .map(|v| v["id"].as_str().expect("a text").to_string())
        .collect()
}

#[test]
fn numbers_are_put_in_the_words_each_language_says() {
    let cases = [
        // whole numbers, at the forms each language has of its own
        ("en", "4512 45,678 7 100 1,000,001", "four thousand five hundred twelve forty-five thousand six hundred seventy-eight seven one hundred one million one"),
        ("fr", "71, 80, 81, 95, 200, 281, 4 512, 80 000, 1 000 000", "soixante et onze, quatre-vingts, quatre-vingt-un, quatre-vingt-quinze, deux cents, deux cent quatre-vingt-un, quatre mille cinq cent douze, quatre-vingt mille, un million"),
        ("de", "1 21 101 4512 1.000.000 2.000.016", "eins einundzwanzig einhunderteins viertausendfünfhundertzwölf eine Million zwei Millionen sechzehn"),
        ("es", "21 100 101 4512 21.000 2.000.000", "veintiuno cien ciento uno cuatro mil quinientos doce veintiún mil dos millones"),
        ("it", "23 28 108 1000 4512 1.000.000", "ventitré ventotto centootto mille quattromilacinquecentododici un milione"),
        ("pt", "100 123 1200 1250 2025 4512", "cem cento e vinte e três mil e duzentos mil duzentos e cinquenta dois mil e vinte e cinco quatro mil quinhentos e doze"),
        // decimals, money and percentages
        ("en", "$1,250.75, 3.14, 25%", "one thousand two hundred fifty dollars and seventy-five cents, three point one four, twenty-five percent"),
        ("fr", "1 250,75 €, 25 %", "mille deux cent cinquante euros et soixante-quinze centimes, vingt-cinq pour cent"),
        ("de", "1.250,75 €, 1 €, 2,5 %", "eintausendzweihundertfünfzig Euro und fünfundsiebzig Cent, ein Euro, zwei Komma fünf Prozent"),
        ("es", "€21, $0,50, 1,05", "veintiún euros, cincuenta centavos, uno coma cero cinco"),
        ("it", "1 € e 3,5%", "un euro e tre virgola cinque per cento"),
        ("pt", "R$ 1.250,75", "mil duzentos e cinquenta reais e setenta e cinco centavos"),
        // dates and times
        ("en", "12/31/2026 at 9:05, March 3rd, 1872, 2026-01-22", "December thirty-first, twenty twenty-six at nine oh five, March third, eighteen seventy-two, January twenty-second, twenty twenty-six"),
        ("fr", "le 01/12/2026 à 9 h 30, le 21e", "le premier décembre deux mille vingt-six à neuf heures trente, le vingt et unième"),
        ("de", "am 3. März um 9:30 Uhr, 31.12.1999", "am dritten März um neun Uhr dreißig, einunddreißigsten Dezember neunzehnhundertneunundneunzig"),
        ("es", "31/12/2026 a las 9:30 y a la 1:15", "treinta y uno de diciembre de dos mil veintiséis a las nueve y treinta y a la una y quince"),
        ("it", "31/12/2026 alle 9:30", "trentuno dicembre duemilaventisei alle nove e trenta"),
        ("pt", "às 2:00 de 01/05/2026", "às duas de primeiro de maio de dois mil e vinte e seis"),
        // a digit at a time, and a number beside a letter
        ("en", "Call 555-0142 or 5550142, code 007, size A4.", "Call five five five zero one four two or five five five zero one four two, code zero zero seven, size A four."),
        ("nl", "Bestelling 45", "Bestelling 45"),
    ];
    let asked: Vec<(&str, &str)> = cases.iter().map(|(language, text, _)| (*language, *text)).collect();
    for ((language, text, want), got) in cases.iter().zip(spoken(&asked)) {
        assert_eq!(&got, want, "{language}: {text}");
    }
}

// ---- Pocket TTS on a stand-in --------------------------------------------------------------------------------------

/// A speaker whose tokens are the text's words. It gives two frames a text, the first sample the number of its tokens;
/// one that starts with `Sans fin` goes on until it is stopped.
const TTS: &str = r#"
ec.ml.PocketTts = class {
    constructor(o) { this.sample_rate = 24000; this.voices = []; if (o.config.flow_lm.d_model !== 1024) throw new Error("config") }
    add_voice(name) { if (this.voices.includes(name)) throw new Error("added twice"); this.voices.push(name) }
    count_tokens(text) { return text.split(" ").length }
    speak(text, how, onFrame) {
        if (!this.voices.includes(how.voice)) throw new Error("no voice")
        const pcm = new Float32Array(1920)
        pcm[0] = this.count_tokens(text)
        for (let i = 0; i < 2 || text.startsWith("Sans fin"); i++) if (onFrame(pcm) === false) return "stopped"
        return "end"
    }
}
"#;

const TTS_FILES: [&str; 4] = [
    "languages/french/model.safetensors",
    "languages/french/tokenizer.json",
    "languages/french/embeddings/estelle.safetensors",
    "languages/french/embeddings/alba.safetensors",
];

/// What `pocket_tts.js` cuts `text` into, `most` words a piece.
fn pieces(bench: &Bench, language: &str, text: &str, most: usize) -> Vec<String> {
    let probe = format!(
        "{TTS}
        const inner = ec.ml.require('pocket_tts.js');
        ({{load: () => ({{}}), voices: () => inner.pieces(new ec.ml.PocketTts({{config: {{flow_lm: {{d_model: 1024}}}}}}), {}, '{language}', {most}).map((id) => ({{id}}))}})",
        json!(text)
    );
    let session = bench.open_probe(&probe, Mode::Tts, &[], json!({}));
    let Ok(Response::Voices(list)) = session.call(Request::Voices) else {
        panic!("no pieces");
    };
    list.iter()
        .map(|v| v["id"].as_str().expect("a piece").to_string())
        .collect()
}

#[test]
fn a_text_is_cut_into_whole_sentences_that_start_and_end_as_the_model_was_taught() {
    let bench = Bench::new("pieces");
    let cut = |language: &str, text: &str, most| pieces(&bench, language, text, most);
    assert_eq!(cut("en", "hello there", 50), ["Hello there."]);
    assert_eq!(cut("it", "ordine 45", 50), ["Ordine quarantacinque."]);
    assert_eq!(
        cut("en", "It costs much, says Dr. Who. Is it?  Yes!", 50),
        ["It costs much, says Dr. Who. Is it? Yes!"]
    );
    // no more than the most tokens a piece, by whole sentences, neither a title nor a number ending one
    assert_eq!(
        cut("en", "It costs much, says Dr. Who. Is it?  Yes!", 6),
        ["It costs much, says Dr. Who.", "Is it? Yes!"]
    );
    // a longer sentence at its commas, then between words
    assert_eq!(
        cut("en", "one two three, four five six seven eight nine", 4),
        ["One two three.", "Four five six seven.", "Eight nine."]
    );
    // paragraphs apart, a heading ended, a quote kept with its sentence
    assert_eq!(
        cut("en", "Order 45\n\n“ready” he said –\n", 4),
        ["Order forty-five.", "\"Ready\" he said."]
    );
    // the characters each language's model never saw
    assert_eq!(
        cut("fr", "« Oui ? », dit-elle : l’heure", 50),
        ["Oui ? dit-elle , l'heure."]
    );
    assert_eq!(cut("es", "¿Qué tal? ¡Bien!", 50), ["Qué tal? Bien!"]);
    assert!(cut("en", " \n … -", 50).is_empty(), "nothing to say");
}

#[test]
fn a_speech_names_its_voices_loads_each_once_and_stops_when_told() {
    let bench = Bench::new("speak");
    let settings = json!({"model_language": "fr", "voice": "estelle", "max_tokens": 3});
    let session = bench.open("pocket_tts.js", Mode::Tts, TTS, &TTS_FILES, settings);
    let Ok(Response::Voices(voices)) = session.call(Request::Voices) else {
        panic!("no voices");
    };
    let estelle = voices.iter().find(|v| v["id"] == "estelle").expect("estelle");
    assert_eq!(
        (&estelle["language"], &estelle["languages"]),
        (&json!("fr"), &json!(["fr"]))
    );
    assert_eq!(voices.len(), 2);

    for _ in 0..2 {
        let (samples, response) = speak(&session, "Un deux trois. Quatre cinq.", None, usize::MAX);
        assert_eq!(
            (samples.len(), samples[0], samples[3840]),
            (4 * 1920, 3.0, 2.0),
            "two pieces of two frames"
        );
        assert!(
            matches!(
                response,
                Response::Spoken {
                    frames: 4,
                    stopped: false
                }
            ),
            "{response:?}"
        );
    }
    let (_, response) = speak(&session, "Sans fin. Quatre cinq.", Some("alba"), 1);
    assert!(
        matches!(response, Response::Spoken { stopped: true, .. }),
        "{response:?}"
    );
    let nobody = session.call(Request::Speak {
        text: "Un.".to_string(),
        voice: Some("cosette".to_string()),
        rate: None,
    });
    assert!(format!("{nobody:?}").contains("has no voice 'cosette'"), "{nobody:?}");
}

// ---- the real models (opt-in) --------------------------------------------------------------------------------------

#[cfg(feature = "small-speech")]
mod real {
    use super::*;
    use moqui_ml::catalog::Catalog;
    use moqui_ml::store::need::HeldOn;
    use moqui_ml::store::Store;
    use std::path::Path;
    use std::time::Instant;

    fn catalog() -> Catalog {
        let text = std::fs::read_to_string(ml_dir().join("catalog.json")).expect("the catalog");
        Catalog::parse(&text, "framework").expect("a catalog")
    }

    /// `runtime/models` of this checkout or of a directory above it that has `id`.
    fn store(id: &str) -> Store {
        let models = crate_dir()
            .ancestors()
            .map(|dir| dir.join("runtime/models"))
            .find(|dir| dir.join(id).is_dir())
            .unwrap_or_else(|| panic!("needs runtime/models/{id}"));
        Store::new(models, Vec::new())
    }

    fn open(engine: &Engine, id: &str) -> Session {
        let catalog = catalog();
        let entry = catalog.get(id).unwrap_or_else(|| panic!("{id} in the catalog"));
        let script = ml_dir().join(Path::new(&entry.script).file_name().expect("a script"));
        let mut spec = ModelSpec::from_catalog(entry, &store(id), script, HeldOn::Cpu).expect("a spec");
        spec.lib_roots = vec![ml_dir()];
        engine
            .open(&spec, "test", json!({}))
            .unwrap_or_else(|e| panic!("{id}: {e:?}"))
    }

    fn words(text: &str) -> Vec<String> {
        text.to_lowercase()
            .split_whitespace()
            .map(|w| w.chars().filter(|c| c.is_alphanumeric()).collect::<String>())
            .filter(|w| !w.is_empty())
            .collect()
    }

    /// The share of `want`'s words that `got` has, in order.
    fn heard(got: &str, want: &str) -> f64 {
        let (got, want) = (words(got), words(want));
        let mut row = vec![0usize; got.len() + 1];
        for w in &want {
            let mut diagonal = 0;
            for (i, g) in got.iter().enumerate() {
                let above = row[i + 1];
                row[i + 1] = if w == g { diagonal + 1 } else { above.max(row[i]) };
                diagonal = above;
            }
        }
        row[got.len()] as f64 / want.len() as f64
    }

    fn recording(name: &str) -> Vec<f32> {
        let bytes = std::fs::read(crate_dir().join("testdata/audio").join(name)).expect("a recording");
        moqui_audio::decode::decode_f32(&bytes, 16000, 600).expect("decodes")
    }

    const FOGG: &str =
        "Mr. Phileas Fogg lived, in 1872, at number 7, Saville Row, Burlington Gardens, the house in which \
                        Sheridan died in 1814.";

    #[test]
    #[ignore = "needs runtime/models/tinyasr-en-es-it-pt"]
    fn the_real_recognizer_hears_a_recording_whole_and_as_it_comes() {
        let engine = engine();
        let session = open(&engine, "tinyasr-en-es-it-pt");
        let pcm = recording("fogg16k.wav");
        let seconds = pcm.len() as f64 / 16000.0;
        let started = Instant::now();
        let t = transcribe(&session, &pcm, None).expect("a transcript");
        let rtf = started.elapsed().as_secs_f64() / seconds;
        println!("{seconds:.1} s, language told: RTF {rtf:.3}: {:?}", t.text);
        assert_eq!(t.language.as_deref(), Some("en"));
        assert!(
            t.segments.iter().all(|s| !s.words.is_empty() && s.end <= seconds + 0.5),
            "{t:?}"
        );
        let whole = t.text.expect("text");
        assert!(heard(&whole, FOGG) > 0.6, "{whole}");

        for language in [None, Some("en")] {
            open_stream(&session, language.map_or(json!({}), |l| json!({"language": l})));
            let (mut partials, mut worst, started) = (0, Duration::ZERO, Instant::now());
            for piece in pcm.chunks(1600) {
                let at = Instant::now();
                partials += usize::from(push(&session, piece).is_some());
                worst = worst.max(at.elapsed());
            }
            let t = finish(&session);
            let rtf = started.elapsed().as_secs_f64() / seconds;
            println!(
                "live, {language:?}: RTF {rtf:.3}, {partials} partials, worst push {worst:?}: {:?}",
                t.text
            );
            assert_eq!(t.language.as_deref(), Some("en"));
            assert!(partials > 3 && heard(&t.text.expect("text"), FOGG) > 0.6);
        }
        engine.shutdown();
    }

    /// Says `text` with `voice` of `id`, and what the recognizer hears of it.
    fn say(engine: &Engine, id: &str, voice: Option<&str>, language: &str, text: &str) -> f64 {
        let session = open(engine, id);
        speak(&session, "Hi.", voice, usize::MAX);
        let started = Instant::now();
        let (samples, response) = speak(&session, text, voice, usize::MAX);
        let (took, seconds) = (started.elapsed().as_secs_f64(), samples.len() as f64 / 24000.0);
        assert!(
            matches!(response, Response::Spoken { stopped: false, .. }),
            "{response:?}"
        );
        // a stop ends it within a frame or two
        let (cut, response) = speak(&session, text, voice, 1);
        assert!(
            matches!(response, Response::Spoken { stopped: true, .. }),
            "{response:?}"
        );
        assert!(
            cut.len() < samples.len() / 2,
            "{} of {} samples",
            cut.len(),
            samples.len()
        );
        let pcm: Vec<i16> = samples.iter().map(|&s| moqui_audio::to_i16(s)).collect();
        let pcm = moqui_audio::resample::resample(&pcm, 24000, 16000);
        let pcm: Vec<f32> = pcm.iter().map(|&s| f32::from(s) / 32768.0).collect();
        drop(session);
        let ears = open(engine, "tinyasr-en-es-it-pt");
        let got = transcribe(&ears, &pcm, Some(language))
            .expect("a transcript")
            .text
            .unwrap_or_default();
        let share = heard(&got, text);
        println!(
            "{id} {voice:?}: {seconds:.1} s, RTF {:.3}, heard {share:.2}: {got}",
            took / seconds
        );
        share
    }

    const ENGLISH: &str =
        "Good morning. The order for the new office chairs is ready, and it leaves the warehouse on Monday. \
                           Please call us before then if the address has changed.";

    #[test]
    #[ignore = "needs runtime/models/phonon-31m-en and tinyasr-en-es-it-pt"]
    fn the_real_phonon_is_understood() {
        let engine = engine();
        for voice in [None, Some("zoey"), Some("maeve")] {
            assert!(say(&engine, "phonon-31m-en", voice, "en", ENGLISH) > 0.8);
        }
        engine.shutdown();
    }

    #[test]
    #[ignore = "needs runtime/models/pocket-tts-en, -es, -it, -pt and tinyasr-en-es-it-pt"]
    fn the_real_pocket_tts_is_understood_in_the_languages_the_recognizer_has() {
        let engine = engine();
        for (id, voice, language, text) in [
            ("pocket-tts-en", None, "en", ENGLISH),
            ("pocket-tts-en", Some("peter_yearsley"), "en", ENGLISH),
            (
                "pocket-tts-es",
                None,
                "es",
                "Buenos días. El pedido de las sillas nuevas está listo y sale del almacén el lunes por la mañana.",
            ),
            (
                "pocket-tts-it",
                None,
                "it",
                "Buongiorno. L'ordine delle sedie nuove è pronto e parte dal magazzino lunedì mattina.",
            ),
            (
                "pocket-tts-pt",
                None,
                "pt",
                "Bom dia. O pedido das cadeiras novas está pronto e sai do armazém na segunda-feira de manhã.",
            ),
        ] {
            assert!(say(&engine, id, voice, language, text) > 0.7, "{id}");
        }
        engine.shutdown();
    }
}
