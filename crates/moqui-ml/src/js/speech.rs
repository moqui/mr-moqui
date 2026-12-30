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

//! `ec.ml.TinyAsr`, `ec.ml.Phonon`, `ec.ml.PocketTts` and `ec.ml.VoiceDetector`: the small speech models of
//! [`crate::speech`], which hold their own weights on the CPU. A session's stop and its deadline reach them through the callback each long call takes.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use quickjs_oxide::engine::api::core::{CallableRef, Context, Js, JsResult, ObjectRef, Scope, TypedArrayKind, Value};
use serde_json::{json, Value as Json};
use tinyasr::Word;

use super::convert::{arg_string, get, get_bool, get_num, get_string, is_nullish, json_to_js, opts_at};
use super::{class, func, getter, weights, Fail, Ml, Res};
use crate::session::convert::{f32s_to_js, js_to_json};
use crate::speech::phonon::{self, Phonon};
use crate::speech::pocket::{self, Ended, Pocket};
use crate::speech::recognizer::{Heard, Hearing, Live, Recognizer};
use crate::speech::voice::{self, Detector};

/// The seed of a speech that names none, so that a text sounds the same each time.
const SEED: u64 = 42;

/// A file of the model's directory a script names.
fn file(ml: &Ml, name: &str) -> Res<PathBuf> {
    weights::inside(ml, &weights::resolve(ml, name))
}

/// The file the option `name` names.
fn file_of(s: &mut Scope<'_>, ml: &Ml, o: Option<&ObjectRef>, what: &str, name: &str) -> Res<PathBuf> {
    let path = get_string(s, o, name)?.ok_or_else(|| Fail::Type(format!("{what}: give {{{name}}}")))?;
    file(ml, &path)
}

fn this<T: 'static>(s: &mut Scope<'_>, what: &str) -> Res<Rc<T>> {
    s.this_host_data::<T>()?
        .ok_or_else(|| Fail::Type(format!("expected an ec.ml.{what}")))
}

/// Argument `i` as 16 kHz samples: a `Float32Array`, or an `Int16Array` brought to `[-1, 1)`. A sample that is not
/// finite is silence.
fn samples(s: &mut Scope<'_>, i: usize, what: &str) -> Res<Vec<f32>> {
    let wrong = || {
        Fail::Type(format!(
            "{what}: argument {} must be a Float32Array or an Int16Array",
            i + 1
        ))
    };
    let Value::Object(object) = s.arg(i) else {
        return Err(wrong());
    };
    let view = s.typed_array_view(&object)?.ok_or_else(wrong)?;
    let size = match view.kind {
        TypedArrayKind::Float32 => 4,
        TypedArrayKind::Int16 => 2,
        _ => return Err(wrong()),
    };
    let from = view.byte_offset;
    let to = from + view.length.ok_or_else(wrong)? * size;
    s.with_array_buffer_bytes(&view.buffer, |bytes| {
        let bytes = bytes.get(from..to)?;
        Some(if size == 4 {
            let samples = bytes.as_chunks::<4>().0.iter().map(|b| f32::from_ne_bytes(*b));
            samples.map(|v| if v.is_finite() { v } else { 0.0 }).collect()
        } else {
            let samples = bytes.as_chunks::<2>().0.iter().map(|b| i16::from_ne_bytes(*b));
            samples.map(|v| f32::from(v) / 32768.0).collect()
        })
    })?
    .ok_or_else(wrong)
}

/// The function at argument `i`.
fn callback(s: &mut Scope<'_>, i: usize, what: &str) -> Res<CallableRef> {
    match s.arg(i) {
        Value::Object(o) => s.as_callable(&o)?,
        _ => None,
    }
    .ok_or_else(|| Fail::Type(format!("{what}: argument {} must be a function", i + 1)))
}

/// Calls `callback` for each part of a long call: `false` from it, or a throw (kept in `thrown`), ends the call.
fn goes_on(s: &mut Scope<'_>, callback: &CallableRef, part: Result<Value, String>, thrown: &mut Option<Fail>) -> bool {
    let answer = match part {
        Ok(value) => s.call(callback, Value::Undefined, &[value]).map_err(Fail::Js),
        Err(why) => Err(Fail::Error(why)),
    };
    match answer {
        Ok(answer) => !matches!(answer, Value::Bool(false)),
        Err(fail) => {
            *thrown = Some(fail);
            false
        }
    }
}

fn whole(n: Option<f64>, name: &str, range: std::ops::RangeInclusive<u32>) -> Res<Option<u32>> {
    let Some(n) = n else { return Ok(None) };
    if n.fract() != 0.0 || !(f64::from(*range.start())..=f64::from(*range.end())).contains(&n) {
        return Err(Fail::Range(format!(
            "{name} {n}: a whole number from {} to {}",
            range.start(),
            range.end()
        )));
    }
    Ok(Some(n as u32))
}

fn temperature(s: &mut Scope<'_>, o: Option<&ObjectRef>) -> Res<Option<f32>> {
    let Some(t) = get_num(s, o, "temperature")? else {
        return Ok(None);
    };
    if !(0.0..=2.0).contains(&t) {
        return Err(Fail::Range(format!("temperature {t}: from 0 to 2")));
    }
    Ok(Some(t as f32))
}

fn hearing(s: &mut Scope<'_>, i: usize) -> Res<(Hearing, bool)> {
    let o = opts_at(s, i)?;
    let o = o.as_ref();
    let language = get_string(s, o, "language")?.ok_or_else(|| Fail::Type("TinyAsr: give {language}".to_string()))?;
    let beam = whole(get_num(s, o, "beam")?, "beam", 1..=32)?.map_or(tinyasr::DEFAULT_BEAM, |beam| beam as usize);
    let phrases = get(s, o, "phrases")?;
    let phrases = if is_nullish(&phrases) {
        Vec::new()
    } else {
        let list = js_to_json(s, &phrases).map_err(Fail::Type)?;
        serde_json::from_value(list).map_err(|_| Fail::Type("phrases: a list of texts".to_string()))?
    };
    let how = Hearing {
        language,
        beam,
        phrases,
    };
    Ok((how, get_bool(s, o, "low_cpu", false)?))
}

fn words(words: &[Word]) -> Json {
    let word = |w: &Word| json!({"text": w.text, "start": w.start, "end": w.end, "join": w.join});
    Json::Array(words.iter().map(word).collect())
}

fn heard(s: &mut Scope<'_>, heard: &Heard) -> Res<Value> {
    let committed: Vec<Json> = heard.committed.iter().map(|piece| words(piece)).collect();
    let open = heard.open.as_deref().map(words);
    json_to_js(s, &json!({"committed": committed, "open": open}))
}

/// A `TinyAsr`'s live transcription; none once it is finished or disposed.
struct Stream(RefCell<Option<Live>>);

impl Stream {
    fn end(&self) -> Option<Live> {
        self.0.borrow_mut().take()
    }
}

fn install_recognizer(context: &mut Context, ml: &Rc<Ml>, target: &ObjectRef) -> JsResult<()> {
    let object = context.object_prototype()?;
    let proto = context.new_object_with_prototype(Some(&object))?;
    let made = proto.clone();
    class(context, ml, target, "TinyAsr", 1, &proto, move |s, ml| {
        let o = opts_at(s, 0)?;
        let o = o.as_ref();
        let recognizer = file_of(s, ml, o, "TinyAsr", "recognizer")?;
        let vad = file_of(s, ml, o, "TinyAsr", "vad")?;
        let detector = get_string(s, o, "detector")?.map(|name| file(ml, &name)).transpose()?;
        let model = Recognizer::load(&recognizer, &vad, detector.as_deref())?;
        Ok(Value::Object(s.new_host_object_sized(model, Some(&made), 0)?))
    })?;
    getter(context, ml, &proto, "languages", |s, _| {
        let model = this::<Recognizer>(s, "TinyAsr")?;
        json_to_js(s, &json!(model.languages()))
    })?;
    func(context, ml, &proto, "detect", 1, |s, _| {
        let model = this::<Recognizer>(s, "TinyAsr")?;
        let pcm = samples(s, 0, "TinyAsr.detect")?;
        match model.detect(&pcm) {
            Some((language, probability)) => json_to_js(s, &json!({"language": language, "probability": probability})),
            None => Ok(Value::Null),
        }
    })?;
    func(context, ml, &proto, "transcribe", 3, |s, _| {
        let model = this::<Recognizer>(s, "TinyAsr")?;
        let pcm = samples(s, 0, "TinyAsr.transcribe")?;
        let (how, _) = hearing(s, 1)?;
        let on_piece = callback(s, 2, "TinyAsr.transcribe")?;
        let mut thrown = None;
        model.transcribe(&pcm, &how, |piece| {
            let part = json_to_js(s, &words(&piece)).map_err(|_| "the words of a piece".to_string());
            goes_on(s, &on_piece, part, &mut thrown)
        })?;
        thrown.map_or(Ok(Value::Undefined), Err)
    })?;
    let live = context.new_object_with_prototype(Some(&object))?;
    let made = live.clone();
    func(context, ml, &proto, "open", 1, move |s, _| {
        let model = this::<Recognizer>(s, "TinyAsr")?;
        let (how, low_cpu) = hearing(s, 0)?;
        let stream = Stream(RefCell::new(Some(Live::open(model, &how, low_cpu)?)));
        Ok(Value::Object(s.new_host_object_sized(stream, Some(&made), 0)?))
    })?;
    func(context, ml, &live, "push", 1, |s, _| {
        let stream = this::<Stream>(s, "TinyAsr stream")?;
        let pcm = samples(s, 0, "TinyAsr stream.push")?;
        let changed = stream.0.borrow_mut().as_mut().map(|live| live.push(&pcm));
        let changed = changed.ok_or_else(|| Fail::Error("the TinyAsr stream has ended".to_string()))?;
        heard(s, &changed)
    })?;
    func(context, ml, &live, "finish", 0, |s, _| {
        let mut live = this::<Stream>(s, "TinyAsr stream")?
            .end()
            .ok_or_else(|| Fail::Error("the TinyAsr stream has ended".to_string()))?;
        heard(s, &live.finish())
    })?;
    func(context, ml, &live, "dispose", 0, |s, _| {
        this::<Stream>(s, "TinyAsr stream")?.end();
        Ok(Value::Undefined)
    })
}

/// `new ec.ml.VoiceDetector({file})`, whose `open()` gives a sound's `push(pcm16k)`.
fn install_voice(context: &mut Context, ml: &Rc<Ml>, target: &ObjectRef) -> JsResult<()> {
    let object = context.object_prototype()?;
    let proto = context.new_object_with_prototype(Some(&object))?;
    let made = proto.clone();
    class(context, ml, target, "VoiceDetector", 1, &proto, move |s, ml| {
        let o = opts_at(s, 0)?;
        let path = file_of(s, ml, o.as_ref(), "VoiceDetector", "file")?;
        Ok(Value::Object(s.new_host_object_sized(
            voice::load(&path)?,
            Some(&made),
            0,
        )?))
    })?;
    let heard = context.new_object_with_prototype(Some(&object))?;
    let made = heard.clone();
    func(context, ml, &proto, "open", 0, move |s, _| {
        let vad = this::<Rc<tinyasr::Vad>>(s, "VoiceDetector")?;
        let detector = RefCell::new(Detector::new(Rc::clone(&vad)));
        Ok(Value::Object(s.new_host_object_sized(detector, Some(&made), 0)?))
    })?;
    func(context, ml, &heard, "push", 1, |s, _| {
        let detector = this::<RefCell<Detector>>(s, "VoiceDetector sound")?;
        let pcm = samples(s, 0, "VoiceDetector sound.push")?;
        let voice = detector.borrow_mut().push(&pcm);
        Ok(voice.map_or(Value::Null, |voice| Value::from(f64::from(voice))))
    })
}

/// A voice to add: its name and its file, the first two arguments.
fn voice_at(s: &mut Scope<'_>, ml: &Ml, what: &str) -> Res<(String, PathBuf)> {
    let name = arg_string(s, 0, what)?;
    let path = arg_string(s, 1, what)?;
    Ok((name, file(ml, &path)?))
}

fn install_phonon(context: &mut Context, ml: &Rc<Ml>, target: &ObjectRef) -> JsResult<()> {
    let object = context.object_prototype()?;
    let proto = context.new_object_with_prototype(Some(&object))?;
    let made = proto.clone();
    class(context, ml, target, "Phonon", 1, &proto, move |s, ml| {
        let o = opts_at(s, 0)?;
        let o = o.as_ref();
        let parts = phonon::Parts {
            config: &file_of(s, ml, o, "Phonon", "config")?,
            weights: &file_of(s, ml, o, "Phonon", "weights")?,
            tokenizer: &file_of(s, ml, o, "Phonon", "tokenizer")?,
        };
        let language = get_string(s, o, "language")?.unwrap_or_else(|| "en".to_string());
        let model = Phonon::load(parts, &language, quantized(s, o)?)?;
        Ok(Value::Object(s.new_host_object_sized(
            RefCell::new(model),
            Some(&made),
            0,
        )?))
    })?;
    getter(context, ml, &proto, "sample_rate", |s, _| {
        let model = this::<RefCell<Phonon>>(s, "Phonon")?;
        let rate = model.borrow().sample_rate();
        Ok(Value::from(f64::from(rate)))
    })?;
    func(context, ml, &proto, "add_voice", 2, |s, ml| {
        let model = this::<RefCell<Phonon>>(s, "Phonon")?;
        let (name, path) = voice_at(s, ml, "Phonon.add_voice")?;
        model
            .try_borrow_mut()
            .map_err(|_| speaking())?
            .add_voice(&name, &path)?;
        Ok(Value::Undefined)
    })?;
    func(context, ml, &proto, "speak", 3, |s, _| {
        let model = this::<RefCell<Phonon>>(s, "Phonon")?;
        let text = arg_string(s, 0, "Phonon.speak")?;
        let o = opts_at(s, 1)?;
        let o = o.as_ref();
        let how = phonon::Saying {
            voice: get_string(s, o, "voice")?,
            temperature: temperature(s, o)?,
            seed: Some(whole(get_num(s, o, "seed")?, "seed", 0..=u32::MAX)?.map_or(SEED, u64::from)),
            max_tokens: whole(get_num(s, o, "max_tokens")?, "max_tokens", 1..=200)?.map(|n| n as usize),
        };
        let on_audio = callback(s, 2, "Phonon.speak")?;
        let mut thrown = None;
        let stopped = model.borrow().speak(&text, &how, |pcm| {
            let part = f32s_to_js(s, pcm);
            goes_on(s, &on_audio, part, &mut thrown)
        })?;
        thrown.map_or(Ok(Value::Bool(!stopped)), Err)
    })
}

/// Whether the option `quantize` asks for 8 bit weights, by `ec.ml.load`'s name for it.
fn quantized(s: &mut Scope<'_>, o: Option<&ObjectRef>) -> Res<bool> {
    match get_string(s, o, "quantize")?.as_deref() {
        None => Ok(false),
        Some("q8_0") => Ok(true),
        Some(other) => Err(Fail::Type(format!("quantize {other:?}: only \"q8_0\""))),
    }
}

fn speaking() -> Fail {
    Fail::Error("the model is speaking".to_string())
}

fn install_pocket(context: &mut Context, ml: &Rc<Ml>, target: &ObjectRef) -> JsResult<()> {
    let object = context.object_prototype()?;
    let proto = context.new_object_with_prototype(Some(&object))?;
    let made = proto.clone();
    class(context, ml, target, "PocketTts", 1, &proto, move |s, ml| {
        let o = opts_at(s, 0)?;
        let o = o.as_ref();
        let weights = file_of(s, ml, o, "PocketTts", "weights")?;
        let tokenizer = file_of(s, ml, o, "PocketTts", "tokenizer")?;
        let config = get(s, o, "config")?;
        let config = js_to_json(s, &config).map_err(Fail::Type)?;
        let model = Pocket::load(&weights, &tokenizer, &config, quantized(s, o)?)?;
        Ok(Value::Object(s.new_host_object_sized(
            RefCell::new(model),
            Some(&made),
            0,
        )?))
    })?;
    getter(context, ml, &proto, "sample_rate", |s, _| {
        let model = this::<RefCell<Pocket>>(s, "PocketTts")?;
        let rate = model.borrow().sample_rate();
        Ok(Value::from(rate as f64))
    })?;
    func(context, ml, &proto, "add_voice", 2, |s, ml| {
        let model = this::<RefCell<Pocket>>(s, "PocketTts")?;
        let (name, path) = voice_at(s, ml, "PocketTts.add_voice")?;
        model
            .try_borrow_mut()
            .map_err(|_| speaking())?
            .add_voice(&name, &path)?;
        Ok(Value::Undefined)
    })?;
    func(context, ml, &proto, "count_tokens", 1, |s, _| {
        let model = this::<RefCell<Pocket>>(s, "PocketTts")?;
        let text = arg_string(s, 0, "PocketTts.count_tokens")?;
        let count = model.borrow().count_tokens(&text)?;
        Ok(Value::from(count as f64))
    })?;
    func(context, ml, &proto, "speak", 3, |s, _| {
        let model = this::<RefCell<Pocket>>(s, "PocketTts")?;
        let text = arg_string(s, 0, "PocketTts.speak")?;
        let o = opts_at(s, 1)?;
        let o = o.as_ref();
        let how = pocket::Saying {
            voice: get_string(s, o, "voice")?.ok_or_else(|| Fail::Type("PocketTts.speak: give {voice}".to_string()))?,
            temperature: temperature(s, o)?.unwrap_or(0.3),
            seed: whole(get_num(s, o, "seed")?, "seed", 0..=u32::MAX)?.map_or(SEED, u64::from),
            frames_after_end: whole(get_num(s, o, "frames_after_end")?, "frames_after_end", 0..=25)?.unwrap_or(3)
                as usize,
        };
        let on_audio = callback(s, 2, "PocketTts.speak")?;
        let mut thrown = None;
        let ended = model.borrow().speak(&text, &how, &mut |pcm| {
            let part = f32s_to_js(s, pcm);
            goes_on(s, &on_audio, part, &mut thrown)
        })?;
        if let Some(fail) = thrown {
            return Err(fail);
        }
        super::string(match ended {
            Ended::End => "end",
            Ended::MaxFrames => "max_frames",
            Ended::Stopped => "stopped",
        })
    })
}

pub(crate) fn install(context: &mut Context, ml: &Rc<Ml>, target: &ObjectRef) -> JsResult<()> {
    install_recognizer(context, ml, target)?;
    install_phonon(context, ml, target)?;
    install_pocket(context, ml, target)?;
    install_voice(context, ml, target)
}
