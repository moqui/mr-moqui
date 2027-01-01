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

//! The fake engine (plans/archive/Machine-Learning.md §2.6, "A fake engine for tests"): a model on the local endpoint
//! whose provider model name is `fake` or `fake:<anything>` ([`super::is_fake`]) is answered here, with no model, in
//! every build. Every answer is deterministic:
//!
//! - **embed**: a hashed bag of words, L2-normalised: each lower-cased word adds ±1 at a place its FNV-1a hash picks, so
//!   texts sharing words are near and a query finds its document. `api-config` `dimensions` (default 8).
//! - **classify**: each label the text contains (case ignored) scores 0.9; any other a hashed score under 0.45. The
//!   label is the best score, the first of equals in the caller's order. With no labels, the strings of the schema's
//!   `enum` (or of its `label` property's), else `yes` and `no` for a boolean schema.
//! - **transcribe**: one segment over the whole audio, its text `api-config` `text`, else `Fake transcript of 1.5
//!   seconds of audio.`; the language asked for, else `api-config` `language`, else `en`; with timestamps, the words
//!   spread evenly. A stream answers the same over the audio pushed, with the text so far as its partial.
//! - **speak**: a 440 Hz tone of 60 ms per character (at least one frame), in frames of 80 ms at 24 kHz, the words timed
//!   evenly over it; it stops at the first frame the callback refuses, and with a timeout error at the first frame past
//!   the call's deadline (a cancel likewise). `rate` 2 halves the length. `api-config` `frame_ms` waits that long
//!   before each frame (a slow model, for the tests of timeouts), and `fail` true fails the call (`failed`).
//! - **load**: with `api-config` `load_ms` the model is not in memory until a load of that long, once a
//!   process; with `fail_load` true it fails then.
//! - **voices**: `fake-a` and `fake-b`; `status`: built in, downloaded and loaded.
//! - **chat** (`fake:chat` on the local protocol, plans §2.11): with a `schema`, a sample of it as JSON; with tools,
//!   when the newest user message names any, a call of each with a sample of its parameters, as Qwen's template family
//!   writes them (`<tool_call>` and its JSON), or of the first as Llama 3's (a JSON object with `parameters`) with
//!   `api-config` `tool_format` `llama3`; else `Fake local reply to: <the newest user text>`. With `api-config` `think` true and the
//!   request's `enable_thinking`, a `<think>` block comes first. The request's `stop` strings end the reply where the
//!   first begins, and its `max_tokens` cuts it (finish `length`). In pieces of 6 characters, stopping when the
//!   callback refuses one. Its usage counts 4 characters a token, and a request with the `cache` of an earlier one
//!   reports as cached the common prefix of their messages (the cache between turns), or with `cache_whole` the
//!   messages of the namespace's earlier request whose messages all start its own; `context` is `api-config`
//!   `context`, else 4096, and a prompt of that many tokens or more answers `context_overflow`. `api-config`
//!   `fail_after` fails the call (`failed`) once that many characters of the reply went out.

use std::collections::HashMap;
use std::sync::Mutex;

use moqui_lib::sync::lock;
use serde_json::{json, Value as Json};

use super::live::{Listed, LiveEvent, LiveNote, LiveOptions, LiveRole, LiveSession, LiveTraits, Pace};
use super::{
    Call, ChatReply, ChatRequest, Classified, EmbedKind, ImageOptions, LocalEngine, LocalError, MadeImage, MadeVideo,
    ModelStatus, Segment, SpeakOptions, Timing, TranscribeOptions, TranscribeStream, Transcript, VideoLimits,
    VideoOptions, VideoPart, Voice, STT_RATE, TTS_RATE,
};
use crate::conf::ModelConf;

/// The fake engine.
pub struct FakeEngine;

/// The load of a fake model that takes a while, by the model's name.
#[derive(Clone, Copy, Debug, Default)]
struct FakeLoad {
    begun: bool,
    done: bool,
    failures: usize,
}

static LOADS: Mutex<std::collections::BTreeMap<String, FakeLoad>> = Mutex::new(std::collections::BTreeMap::new());

fn load_ms(model: &ModelConf) -> Option<u64> {
    config(model, "load_ms").and_then(Json::as_u64)
}

/// Whether the fake model `name` was loaded, or is being loaded.
#[cfg(test)]
pub(crate) fn load_began(name: &str) -> bool {
    lock(&LOADS).get(name).is_some_and(|load| load.begun)
}

/// How often the load of the fake model `name` failed.
#[cfg(test)]
pub(crate) fn load_failures(name: &str) -> usize {
    lock(&LOADS).get(name).map_or(0, |load| load.failures)
}

/// The dimensions of a fake embedder with none in its `api-config`.
pub const DEFAULT_DIMENSIONS: usize = 8;
/// A frame of fake speech: 80 ms at 24 kHz.
pub const FRAME_SAMPLES: usize = TTS_RATE as usize * 80 / 1000;
/// The speech per character of text.
const SECONDS_PER_CHAR: f32 = 0.06;

/// FNV-1a, 64 bits.
fn hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

fn config<'a>(model: &'a ModelConf, key: &str) -> Option<&'a Json> {
    model.api_config.as_ref().and_then(|config| config.get(key))
}

fn config_text(model: &ModelConf, key: &str) -> Option<String> {
    config(model, key)
        .and_then(Json::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

/// The words of a text, lower case.
fn words(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
}

/// The fake vector of `text` in `dimensions`.
pub fn vector(text: &str, dimensions: usize) -> Vec<f32> {
    let mut out = vec![0.0_f32; dimensions.max(1)];
    let size = out.len() as u64;
    for word in words(text) {
        let hashed = hash(&word);
        let at = usize::try_from(hashed % size).unwrap_or(0);
        out[at] += if (hashed >> 32) & 1 == 1 { 1.0 } else { -1.0 };
    }
    let norm = out.iter().map(|value| value * value).sum::<f32>().sqrt();
    if norm > 0.0 {
        for value in &mut out {
            *value /= norm;
        }
    } else {
        out[0] = 1.0;
    }
    out
}

/// The labels of a schema: its `enum` (or its `label` property's) strings, else yes and no for a boolean.
fn schema_labels(schema: &Json) -> Vec<String> {
    let strings = |values: Option<&Json>| -> Vec<String> {
        values
            .and_then(Json::as_array)
            .map(|values| values.iter().filter_map(Json::as_str).map(str::to_string).collect())
            .unwrap_or_default()
    };
    let mut labels = strings(schema.get("enum"));
    if labels.is_empty() {
        labels = strings(schema.pointer("/properties/label/enum"));
    }
    if labels.is_empty() && schema.get("type").and_then(Json::as_str) == Some("boolean") {
        labels = vec!["yes".to_string(), "no".to_string()];
    }
    labels
}

fn transcript(model: &ModelConf, samples: usize, options: &TranscribeOptions) -> Transcript {
    let seconds = samples as f32 / STT_RATE as f32;
    let text =
        config_text(model, "text").unwrap_or_else(|| format!("Fake transcript of {seconds:.1} seconds of audio."));
    let words = if options.timestamps {
        spread(&text, seconds)
    } else {
        Vec::new()
    };
    Transcript {
        language: options
            .language
            .clone()
            .or_else(|| config_text(model, "language"))
            .or_else(|| Some("en".to_string())),
        segments: vec![Segment {
            start: 0.0,
            end: seconds,
            text,
            words,
        }],
    }
}

/// The words of `text` timed evenly over `seconds`.
fn spread(text: &str, seconds: f32) -> Vec<Timing> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let each = if words.is_empty() {
        0.0
    } else {
        seconds / words.len() as f32
    };
    words
        .iter()
        .enumerate()
        .map(|(at, word)| Timing {
            start: at as f32 * each,
            end: (at + 1) as f32 * each,
            text: (*word).to_string(),
        })
        .collect()
}

impl LocalEngine for FakeEngine {
    fn blind(&self, _model: &ModelConf) -> Option<String> {
        Some("it reads text only".to_string())
    }

    fn in_memory(&self, model: &ModelConf) -> bool {
        load_ms(model).is_none() || lock(&LOADS).get(&model.name).is_some_and(|load| load.done)
    }

    fn load(&self, model: &ModelConf, call: &Call<'_>) -> Result<(), LocalError> {
        let Some(takes) = load_ms(model) else {
            return Ok(());
        };
        let begins = {
            let mut loads = lock(&LOADS);
            let load = loads.entry(model.name.clone()).or_default();
            !std::mem::replace(&mut load.begun, true)
        };
        if begins {
            // to its end, whatever the call's bound
            std::thread::sleep(std::time::Duration::from_millis(takes));
            let mut loads = lock(&LOADS);
            let load = loads.entry(model.name.clone()).or_default();
            if config(model, "fail_load").and_then(Json::as_bool) == Some(true) {
                load.begun = false;
                load.failures += 1;
                return Err(LocalError::Failed(format!("model {} did not load", model.id)));
            }
            load.done = true;
            return Ok(());
        }
        while !self.in_memory(model) {
            call.check()?;
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        Ok(())
    }

    fn status(&self, _model: &ModelConf) -> ModelStatus {
        ModelStatus {
            built_in: true,
            downloaded: true,
            loaded: true,
        }
    }

    fn embed(
        &self,
        model: &ModelConf,
        texts: &[String],
        _kind: EmbedKind,
        call: &Call<'_>,
    ) -> Result<Vec<Vec<f32>>, LocalError> {
        call.check()?;
        let dimensions = config(model, "dimensions")
            .and_then(Json::as_u64)
            .and_then(|dimensions| usize::try_from(dimensions).ok())
            .filter(|dimensions| (1..=4096).contains(dimensions))
            .unwrap_or(DEFAULT_DIMENSIONS);
        Ok(texts.iter().map(|text| vector(text, dimensions)).collect())
    }

    fn classify(
        &self,
        _model: &ModelConf,
        text: &str,
        labels: &[String],
        _instruction: Option<&str>,
        schema: Option<&Json>,
        call: &Call<'_>,
    ) -> Result<Classified, LocalError> {
        call.check()?;
        let labels: Vec<String> = if labels.is_empty() {
            schema.map(schema_labels).unwrap_or_default()
        } else {
            labels.to_vec()
        };
        if labels.is_empty() {
            return Err(LocalError::Invalid(
                "classify needs labels or a schema with values".to_string(),
            ));
        }
        let lower = text.to_lowercase();
        let scores: Vec<(String, f32)> = labels
            .iter()
            .map(|label| {
                let score = if !label.trim().is_empty() && lower.contains(&label.trim().to_lowercase()) {
                    0.9
                } else {
                    0.05 + (hash(&format!("{label}\n{text}")) % 400) as f32 / 1000.0
                };
                (label.clone(), score)
            })
            .collect();
        let mut best = &scores[0];
        for scored in &scores[1..] {
            if scored.1 > best.1 {
                best = scored;
            }
        }
        Ok(Classified {
            label: best.0.clone(),
            scores,
        })
    }

    fn transcribe(
        &self,
        model: &ModelConf,
        pcm16k: &[f32],
        options: &TranscribeOptions,
        call: &Call<'_>,
    ) -> Result<Transcript, LocalError> {
        call.check()?;
        Ok(transcript(model, pcm16k.len(), options))
    }

    fn open_transcribe(
        &self,
        model: &ModelConf,
        options: &TranscribeOptions,
        call: &Call<'_>,
    ) -> Result<Box<dyn TranscribeStream>, LocalError> {
        call.check()?;
        Ok(Box::new(FakeStream {
            model: model.clone(),
            options: options.clone(),
            samples: 0,
        }))
    }

    fn open_live(
        &self,
        model: &ModelConf,
        options: &LiveOptions,
        call: &Call<'_>,
    ) -> Result<Box<dyn LiveSession>, LocalError> {
        call.check()?;
        Ok(Box::new(FakeLive {
            listed: Listed::new(&model.name),
            tool: options
                .tools
                .first()
                .and_then(|tool| tool.pointer("/function/name")?.as_str().map(str::to_string)),
            traits: self.live(model).unwrap_or_default(),
            silent: options.silent,
            seen: None,
            pace: Pace::default(),
            part: Vec::new(),
            voice: 0,
            quiet: 0,
            replies: 0,
            speaking: false,
        }))
    }

    fn voices(&self, _model: &ModelConf, call: &Call<'_>) -> Result<Vec<Voice>, LocalError> {
        call.check()?;
        Ok(["a", "b"]
            .iter()
            .map(|letter| Voice {
                id: format!("fake-{letter}"),
                name: format!("Fake {}", letter.to_uppercase()),
                language: Some("en".to_string()),
            })
            .collect())
    }

    fn speak(
        &self,
        model: &ModelConf,
        text: &str,
        options: &SpeakOptions,
        on_frame: &mut dyn FnMut(&[f32], &[Timing]) -> bool,
        call: &Call<'_>,
    ) -> Result<(), LocalError> {
        let rate = options
            .rate
            .filter(|rate| rate.is_finite() && *rate > 0.1)
            .unwrap_or(1.0);
        let seconds = text.chars().count() as f32 * SECONDS_PER_CHAR / rate;
        let frames = ((seconds * TTS_RATE as f32) as usize).div_ceil(FRAME_SAMPLES).max(1);
        let timings = spread(text, (frames * FRAME_SAMPLES) as f32 / TTS_RATE as f32);
        let frame_seconds = FRAME_SAMPLES as f32 / TTS_RATE as f32;
        if config(model, "fail").and_then(Json::as_bool) == Some(true) {
            return Err(LocalError::Failed("the fake engine was set to fail".to_string()));
        }
        let pause = config(model, "frame_ms")
            .and_then(Json::as_u64)
            .map(|millis| std::time::Duration::from_millis(millis.min(10_000)));
        for frame in 0..frames {
            if let Some(pause) = pause {
                // a slow model: the wait ends early at the call's deadline
                let until = std::time::Instant::now() + pause;
                while std::time::Instant::now() < until {
                    call.check()?;
                    std::thread::sleep(pause.min(std::time::Duration::from_millis(10)));
                }
            }
            call.check()?;
            let start = frame * FRAME_SAMPLES;
            let pcm: Vec<f32> = (start..start + FRAME_SAMPLES)
                .map(|at| 0.2 * (std::f32::consts::TAU * 440.0 * at as f32 / TTS_RATE as f32).sin())
                .collect();
            let (from, to) = (frame as f32 * frame_seconds, (frame + 1) as f32 * frame_seconds);
            let here: Vec<Timing> = timings
                .iter()
                .filter(|timing| timing.start >= from && timing.start < to)
                .cloned()
                .collect();
            if !on_frame(&pcm, &here) {
                break;
            }
        }
        Ok(())
    }

    fn chat(
        &self,
        model: &ModelConf,
        request: &ChatRequest,
        on_text: &mut dyn FnMut(&str) -> bool,
        call: &Call<'_>,
    ) -> Result<ChatReply, LocalError> {
        call.check()?;
        if config(model, "fail").and_then(Json::as_bool) == Some(true) {
            return Err(LocalError::Failed(format!(
                "model {} failed (api-config fail)",
                model.id
            )));
        }
        let messages = request.messages.as_array().cloned().unwrap_or_default();
        let newest = messages
            .iter()
            .rev()
            .find(|m| m["role"] == "user")
            .and_then(|m| m["content"].as_str())
            .unwrap_or_default()
            .to_string();
        let options = &request.options;
        let text = if let Some(schema) = options.get("schema").filter(|s| !s.is_null()) {
            crate::provider::fake::sample(schema).to_string()
        } else {
            let tools = options
                .get("tools")
                .and_then(Json::as_array)
                .cloned()
                .unwrap_or_default();
            let named: Vec<(String, Json)> = tools
                .iter()
                .filter_map(|tool| {
                    let function = tool.get("function").unwrap_or(tool);
                    let name = function.get("name")?.as_str()?;
                    newest
                        .contains(name)
                        .then(|| (name.to_string(), crate::provider::fake::sample(&function["parameters"])))
                })
                .collect();
            match named.first() {
                Some((name, args)) if config_text(model, "tool_format").as_deref() == Some("llama3") => {
                    json!({"name": name, "parameters": args}).to_string()
                }
                Some(_) => named
                    .iter()
                    .map(|(name, args)| {
                        format!(
                            "<tool_call>\n{}\n</tool_call>",
                            json!({"name": name, "arguments": args})
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n"),
                None => format!("Fake local reply to: {newest}"),
            }
        };
        let prompt = request.messages.to_string();
        let input = (prompt.len() as u64).div_ceil(4).max(1);
        // a prompt that leaves no room, as a chat script answers it
        if input >= self.known_context(model).unwrap_or(4096) {
            return Ok(ChatReply {
                finish: "context_overflow".to_string(),
                input,
                ..ChatReply::default()
            });
        }
        let thinking = config(model, "think").and_then(Json::as_bool) == Some(true)
            && options.get("enable_thinking").and_then(Json::as_bool) == Some(true);
        let text = if thinking {
            format!("<think>\nFake thinking about: {newest}\n</think>\n\n{text}")
        } else {
            text
        };
        // the stop strings end the reply where the first begins, and `max_tokens` (4 characters a token) cuts it
        let mut finish = "stop";
        let mut text = text;
        let stops: Vec<String> = match options.get("stop") {
            Some(Json::String(stop)) => vec![stop.clone()],
            Some(Json::Array(stops)) => stops.iter().filter_map(Json::as_str).map(str::to_string).collect(),
            _ => Vec::new(),
        };
        if let Some(at) = stops
            .iter()
            .filter(|stop| !stop.is_empty())
            .filter_map(|stop| text.find(stop.as_str()))
            .min()
        {
            text.truncate(at);
        }
        if let Some(most) = options.get("max_tokens").and_then(Json::as_u64) {
            let most = usize::try_from(most.saturating_mul(4)).unwrap_or(usize::MAX);
            if text.chars().count() > most {
                text = text.chars().take(most).collect();
                finish = "length";
            }
        }
        let whole = options.get("cache_whole").and_then(Json::as_bool) == Some(true);
        let cached = match options.get("cache").and_then(Json::as_str) {
            Some(namespace) if whole => {
                // as the chat script's `cache_whole`: the namespace's kept conversation whose messages all start this
                // request's, the longest, counted by its messages' characters; taken, and this request's kept in turn
                let messages = request.messages.as_array().cloned().unwrap_or_default();
                let mut kept = chat_namespaces()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let conversations = kept.entry(namespace.to_string()).or_default();
                let found = conversations
                    .iter()
                    .enumerate()
                    .filter(|(_, earlier)| earlier.len() < messages.len() && messages.starts_with(earlier))
                    .max_by_key(|(_, earlier)| earlier.len())
                    .map(|(at, _)| at);
                let cached = found.map_or(0, |at| {
                    let earlier = conversations.remove(at);
                    (Json::Array(earlier).to_string().len() as u64 / 4).min(input - 1)
                });
                conversations.push(messages);
                cached
            }
            Some(key) => {
                let earlier = chat_prompts()
                    .lock()
                    .ok()
                    .and_then(|mut kept| kept.insert(key.to_string(), prompt.clone()));
                earlier.map_or(0, |earlier| {
                    crate::provider::fake::cached_tokens(&earlier, &prompt).min(input - 1)
                })
            }
            None => 0,
        };
        let chars: Vec<char> = text.chars().collect();
        let fail_after = config(model, "fail_after").and_then(Json::as_u64);
        let mut sent = String::new();
        for piece in chars.chunks(6) {
            call.check()?;
            if fail_after.is_some_and(|after| sent.chars().count() as u64 >= after) {
                return Err(LocalError::Failed(format!(
                    "model {} failed midway (api-config fail_after)",
                    model.id
                )));
            }
            let piece: String = piece.iter().collect();
            sent.push_str(&piece);
            if !on_text(&piece) {
                break;
            }
        }
        let reasoning = match (sent.find("<think>"), sent.find("</think>")) {
            (Some(open), Some(close)) if open < close => (close + "</think>".len() - open) as u64 / 4,
            _ => 0,
        };
        Ok(ChatReply {
            output: (sent.len() as u64).div_ceil(4).max(1),
            text: sent,
            finish: finish.to_string(),
            input,
            cached,
            reasoning,
            first_token_ms: Some(0),
            ..ChatReply::default()
        })
    }

    fn edits_at_once(&self, _model: &ModelConf) -> usize {
        moqui_ml_api::making::MAX_IMAGES
    }

    /// A gradient that turns with the seed, `steps` (4) steps, or for an edit the middle of each image given, side by
    /// side; `step_ms` of its api-config is a slow model's step.
    fn generate_image(
        &self,
        model: &ModelConf,
        prompt: &str,
        options: &ImageOptions,
        on_step: &mut dyn FnMut(u32, u32) -> bool,
        call: &Call<'_>,
    ) -> Result<Option<MadeImage>, LocalError> {
        let steps = options.steps.unwrap_or(4);
        if !fake_steps(model, steps, on_step, call)? {
            return Ok(None);
        }
        let (width, height) = (options.width.unwrap_or(64), options.height.unwrap_or(64));
        let seed = options.seed.unwrap_or(7);
        let mut middles = Vec::new();
        for image in &options.images {
            let pixels = moqui_core::service::model_image::pixels(image)
                .map_err(|error| LocalError::Invalid(format!("the image to edit was not read: {error}")))?;
            let middle = ((pixels.height / 2 * pixels.width + pixels.width / 2) * 3) as usize;
            middles.push([0, 1, 2].map(|part| pixels.rgb.get(middle + part).copied().unwrap_or(0)));
        }
        let pixel = |x: u32, y: u32| match middles.get((x as usize * middles.len()) / width.max(1) as usize) {
            Some(middle) => *middle,
            None => [x as u8, y as u8, seed as u8],
        };
        let rgb = (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .flat_map(|(x, y)| pixel(x, y))
            .collect();
        Ok(Some(MadeImage {
            width,
            height,
            rgb,
            seed: Some(seed),
            steps: Some(steps),
            tokens: (prompt.chars().count() as u64).div_ceil(4).max(1),
            truncated: false,
        }))
    }

    /// 832 by 480 and 5 seconds, or `max_pixels` of its api-config.
    fn video_limits(&self, model: &ModelConf) -> Option<VideoLimits> {
        Some(VideoLimits {
            max_pixels: config(model, "max_pixels").and_then(Json::as_u64).unwrap_or(832 * 480),
            max_frames: 121,
        })
    }

    /// Frames of one color each, which turns with the frame and the seed, after 3 steps; `step_ms` as an image's.
    fn generate_video(
        &self,
        model: &ModelConf,
        prompt: &str,
        options: &VideoOptions,
        on_part: &mut dyn FnMut(VideoPart) -> bool,
        call: &Call<'_>,
    ) -> Result<Option<MadeVideo>, LocalError> {
        let steps = 3;
        let mut on_step = |step: u32, steps: u32| on_part(VideoPart::Step { step, steps });
        if !fake_steps(model, steps, &mut on_step, call)? {
            return Ok(None);
        }
        let (width, height) = (options.width.unwrap_or(832), options.height.unwrap_or(480));
        let (frames, seed) = (options.frames.unwrap_or(25), options.seed.unwrap_or(7));
        for frame in 0..frames {
            let rgb = [(frame * 8) as u8, 128, seed as u8].repeat((width * height) as usize);
            let part = VideoPart::Frames {
                frames: 1,
                width,
                height,
                rgb,
            };
            if !on_part(part) {
                return Ok(None);
            }
        }
        Ok(Some(MadeVideo {
            width,
            height,
            frames,
            fps: 24,
            seed: Some(seed),
            steps: Some(steps),
            tokens: (prompt.chars().count() as u64).div_ceil(4).max(1),
            truncated: false,
        }))
    }

    /// The `tool_format` of its api-config (`llama3`), else Hermes' tags.
    fn tool_format(&self, model: &ModelConf, _request: &ChatRequest, _call: &Call<'_>) -> Option<String> {
        Some(config_text(model, "tool_format").unwrap_or_else(|| "hermes".to_string()))
    }

    /// `speaks` and `sees` of its api-config, for a model of mode live.
    fn live(&self, model: &ModelConf) -> Option<LiveTraits> {
        let on = |name: &str| config(model, name).and_then(Json::as_bool) == Some(true);
        model.name.starts_with("fake:live").then(|| LiveTraits {
            speaks: on("speaks"),
            sees: on("sees"),
        })
    }

    /// `fake:<mode>`'s mode, `chat` for `fake:chat`.
    fn mode(&self, model: &ModelConf) -> Option<String> {
        model
            .name
            .strip_prefix("fake:")
            .filter(|label| ["embed", "classify", "stt", "tts", "chat", "image", "video", "live"].contains(label))
            .map(str::to_string)
    }

    fn context(&self, model: &ModelConf, _call: &Call<'_>) -> Option<u64> {
        self.known_context(model)
    }

    fn known_context(&self, model: &ModelConf) -> Option<u64> {
        Some(config(model, "context").and_then(Json::as_u64).unwrap_or(4096))
    }
}

/// The steps of an image or a video, `step_ms` of the api-config each; false once `on_step` stopped them.
fn fake_steps(
    model: &ModelConf,
    steps: u32,
    on_step: &mut dyn FnMut(u32, u32) -> bool,
    call: &Call<'_>,
) -> Result<bool, LocalError> {
    if config(model, "fail").and_then(Json::as_bool) == Some(true) {
        return Err(LocalError::Failed("the fake engine was set to fail".to_string()));
    }
    let pause = config(model, "step_ms").and_then(Json::as_u64).unwrap_or(0).min(10_000);
    for step in 0..=steps {
        let until = std::time::Instant::now() + std::time::Duration::from_millis(pause);
        while std::time::Instant::now() < until {
            call.check()?;
            std::thread::sleep(std::time::Duration::from_millis(pause.min(10)));
        }
        call.check()?;
        if !on_step(step, steps) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The fake chat's kept conversations (their messages) by `cache_whole` namespace.
fn chat_namespaces() -> &'static Mutex<HashMap<String, Vec<Vec<Json>>>> {
    static KEPT: std::sync::OnceLock<Mutex<HashMap<String, Vec<Vec<Json>>>>> = std::sync::OnceLock::new();
    KEPT.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The fake chat's last prompt by cache key.
fn chat_prompts() -> &'static Mutex<HashMap<String, String>> {
    static PROMPTS: std::sync::OnceLock<Mutex<HashMap<String, String>>> = std::sync::OnceLock::new();
    PROMPTS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The fake conversation's step, 80 ms.
const LIVE_BLOCK: usize = 1280;
/// The quiet blocks after a voice before it answers, and the voice's blocks that stop it.
const LIVE_QUIET: usize = 5;
const LIVE_STOP: usize = 3;

/// A fake conversation. After a voice and 0.4 s of quiet it says how long it heard one, or with a tool calls it with that as
/// its `text`; and of a picture it sees, its bytes. With `speaks` each word is 80 ms of its own voice. It says a tool's `result done` as it is, answers typed text with it, and stops for 0.24 s of a voice while a
/// reply is not yet heard.
struct FakeLive {
    listed: Listed,
    tool: Option<String>,
    pace: Pace,
    /// Sound not yet a whole block.
    part: Vec<f32>,
    /// The blocks with a voice since it answered last, and those of quiet after them.
    voice: usize,
    quiet: usize,
    replies: u64,
    speaking: bool,
    traits: LiveTraits,
    silent: bool,
    /// The bytes of the picture it sees.
    seen: Option<usize>,
}

impl FakeLive {
    fn say(&mut self, text: &str, events: &mut Vec<LiveEvent>) {
        self.replies += 1;
        self.speaking = true;
        let reply = self.replies;
        events.push(LiveEvent::Reply { reply });
        events.extend(text.split_inclusive(' ').map(|word| LiveEvent::Text {
            reply,
            delta: word.to_string(),
        }));
        if self.traits.speaks && !self.silent {
            events.extend(text.split_whitespace().map(|_| LiveEvent::Speech {
                reply,
                samples: 1920,
                pcm: vec![0.25; 1920],
            }));
        }
        events.push(LiveEvent::Written { reply });
    }
}

impl LiveSession for FakeLive {
    fn hear(&mut self, pcm16k: &[f32], notes: &[LiveNote], call: &Call<'_>) -> Result<Vec<LiveEvent>, LocalError> {
        call.check()?;
        let mut events = Vec::new();
        for note in notes {
            match note {
                LiveNote::Heard { heard } => self.speaking &= *heard != self.replies,
                LiveNote::See { see } => self.seen = self.seen.filter(|_| *see),
                LiveNote::Message {
                    from: LiveRole::User,
                    text,
                } => self.say(&format!("You typed {text}"), &mut events),
                LiveNote::Message {
                    from: LiveRole::Tool,
                    text,
                } => {
                    if let Some(result) = text.strip_prefix("result done\n") {
                        self.say(result, &mut events);
                    }
                }
            }
        }
        self.part.extend_from_slice(pcm16k);
        let whole = self.part.len() / LIVE_BLOCK * LIVE_BLOCK;
        for block in self.part.drain(..whole).collect::<Vec<f32>>().chunks(LIVE_BLOCK) {
            let loud = (block.iter().map(|x| x * x).sum::<f32>() / LIVE_BLOCK as f32).sqrt() >= 0.02;
            if loud {
                self.voice += 1;
                self.quiet = 0;
                if self.speaking && self.voice >= LIVE_STOP {
                    self.speaking = false;
                    events.push(LiveEvent::Stop { reply: self.replies });
                }
            } else if self.voice > 0 {
                self.quiet += 1;
            }
            if self.quiet >= LIVE_QUIET {
                let seen = self
                    .seen
                    .map(|bytes| format!(" and a picture of {bytes}"))
                    .unwrap_or_default();
                let heard = format!("{} ms of a voice{seen}", self.voice * 80);
                (self.voice, self.quiet) = (0, 0);
                match self.tool.clone() {
                    Some(name) => events.push(LiveEvent::ToolCall {
                        name,
                        arguments: json!({"text": heard, "kind": "task"}),
                    }),
                    None => self.say(&heard, &mut events),
                }
            }
        }
        self.pace.count(pcm16k.len(), std::time::Duration::ZERO);
        self.listed.update(self.pace);
        Ok(events)
    }

    fn see(&mut self, picture: &[u8], call: &Call<'_>) -> Result<(), LocalError> {
        call.check()?;
        if !self.traits.sees || picture.is_empty() {
            return Err(LocalError::Invalid(
                "the fake conversation does not see this".to_string(),
            ));
        }
        self.seen = Some(picture.len());
        Ok(())
    }

    fn pace(&self) -> Pace {
        self.pace
    }
}

/// A fake stream: it counts the audio pushed.
struct FakeStream {
    model: ModelConf,
    options: TranscribeOptions,
    samples: usize,
}

impl TranscribeStream for FakeStream {
    fn push(&mut self, pcm16k: &[f32], call: &Call<'_>) -> Result<Option<String>, LocalError> {
        call.check()?;
        self.samples += pcm16k.len();
        Ok(Some(transcript(&self.model, self.samples, &self.options).text()))
    }

    fn finish(self: Box<Self>, call: &Call<'_>) -> Result<Transcript, LocalError> {
        call.check()?;
        Ok(transcript(&self.model, self.samples, &self.options))
    }
}
