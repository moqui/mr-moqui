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

//! The services of System › LLM and Agents › Models › Built-in (plans/archive/Machine-Learning.md §2.4, §2.3 "A model
//! added by hand", D13, D16; phase M5a), `org.moqui.agent.LocalModelServices`: the hardware, the installed and catalog
//! models with their fit marks and download progress, a model added from disk and its confirmed script, Download,
//! Remove, Load and Unload, the settings of a model, Try it, and Bind; and a catalog model's setup page (`setup`): the
//! settings its entry offers, its plan before a load, its last load's refusal, the GPU helper it wants and an `LlmModel`
//! for agents. Reference: docs/ai/Built-In-Models.md, "The Built-in page" and "Setting up a model".
//!
//! - **Who.** Reading the page, Load, Unload, the settings, Try it and Bind need `AgentAdmin`, as the endpoint models
//!   do. Download, Remove, Add from disk, Confirm and a catalog model's files location also need `ML_MODEL_ADMIN`: they
//!   change what is on the server's disk, let a script brought with a model run, or widen what the model helper reads.
//!   A refusal names the permission.
//! - **Paths.** A directory or file added from disk, and a script of its own directory, are held to `ml@models-location`
//!   and `ml@model-roots` with symbolic links resolved (moqui-ml's `Store::allowed`); a script must be a `.js` file
//!   directly in the model's directory. Its SHA-256 is shown, and Confirm is given that hash: a file that changed since
//!   it was shown is refused, and a confirmed one that changes does not run until confirmed again (the engine checks at
//!   every open).
//! - **Rows.** A model added from disk is an `LlmLocalModel` row with an `LlmModel` of the same id on the local endpoint
//!   beside it. The settings of a catalog model are an `LlmLocalModel` row with no location. Bind writes the
//!   `LlmFeatureBinding` the Models page edits, making the `LlmModel` on the local endpoint first when there is none.
//!   Try it keeps the speed per model and device (`LlmLocalModelSpeed`).
//! - **Without the `ml` feature** the page says the engine is not in this binary; Bind and Try it on the fake engine
//!   still work.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use moqui_lib::error::Error as LibError;
use moqui_lib::object::{is_empty, to_plain_string, Value, ValueMap};

use moqui_core::context::ExecutionContext;
use moqui_core::entity::EntityFacade;
use moqui_core::llm_hooks::RustServiceFn;
use moqui_core::rust_service;

use super::rows::{self, LocalModelRow};
use super::{engine_for, is_fake, valid_name, Call, EmbedKind, LocalEngine, LocalError, SpeakOptions};
use super::{TranscribeOptions, DEFAULT_AUDIO_SECONDS, TTS_RATE};
use crate::conf::{ModelConf, ProtocolId};
use crate::registry::Registry;

/// The permission that Download, Remove, Add from disk and Confirm need besides `AgentAdmin`.
pub const ML_MODEL_ADMIN: &str = "ML_MODEL_ADMIN";
/// The permission every service here needs.
pub const AGENT_ADMIN: &str = "AgentAdmin";

/// The features the framework binds, offered by Bind beside those bound already.
const FEATURES: [&str; 15] = [
    "embed",
    "classify",
    "transcribe",
    "transcribe-live",
    "speak",
    "image",
    "image-edit",
    "video",
    "live",
    "assist",
    "title",
    "summarize",
    "ai-field",
    "text-action",
    "outside-answer",
];

/// The longest a Load or a Try may take (a first load reads the weights).
const ADMIN_CALL: Duration = Duration::from_secs(10 * 60);
/// The most texts one Try embeds.
const MAX_TRY_TEXTS: usize = 64;
/// The most tokens a Try of a chat model answers with.
const TRY_CHAT_TOKENS: u32 = 128;

type Parameters = BTreeMap<String, Value>;
type Out = Result<BTreeMap<String, Value>, LibError>;

pub(crate) fn register(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    rust_service!(map, get_built_in_models)?;
    rust_service!(map, add_local_model)?;
    rust_service!(map, confirm_local_model_script)?;
    rust_service!(map, download_local_model)?;
    rust_service!(map, remove_local_model)?;
    rust_service!(map, load_local_model)?;
    rust_service!(map, unload_local_model)?;
    rust_service!(map, check_local_model_files)?;
    rust_service!(map, store_local_model_settings)?;
    rust_service!(map, store_local_model_files_location)?;
    rust_service!(map, try_local_model)?;
    rust_service!(map, bind_local_model)?;
    rust_service!(map, get_local_model_setup)?;
    rust_service!(map, store_local_model_setting)?;
    rust_service!(map, create_local_model_agent_model)
}

// ---------------------------------------------------------------------------------------------------------------------
// helpers

fn text(parameters: &Parameters, key: &str) -> Option<String> {
    parameters
        .get(key)
        .filter(|value| !is_empty(value))
        .map(to_plain_string)
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

fn add_error(text: impl Into<String>) {
    let text = text.into();
    ExecutionContext::with_current(|ec| ec.message().add_error(text));
}

fn out(entries: impl IntoIterator<Item = (&'static str, Value)>) -> BTreeMap<String, Value> {
    entries
        .into_iter()
        .map(|(key, value)| (key.to_string(), value))
        .collect()
}

fn map(entries: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    Value::Map(
        entries
            .into_iter()
            .map(|(key, value)| (key.to_string(), value))
            .collect::<ValueMap>(),
    )
}

fn opt(value: Option<impl ToString>) -> Value {
    value.map_or(Value::Null, |value| Value::string(value.to_string()))
}

fn count(value: u64) -> Value {
    Value::I64(i64::try_from(value).unwrap_or(i64::MAX))
}

fn permitted(permission: &str) -> bool {
    moqui_core::user::has_permission(permission).unwrap_or(false)
}

/// `AgentAdmin`, else an error naming it and false.
fn viewer() -> bool {
    if permitted(AGENT_ADMIN) {
        true
    } else {
        add_error("This needs the AgentAdmin permission");
        false
    }
}

/// `AgentAdmin` and `ML_MODEL_ADMIN`, else an error naming what is missing and false.
fn manager() -> bool {
    if !viewer() {
        return false;
    }
    if permitted(ML_MODEL_ADMIN) {
        true
    } else {
        add_error(
            "Downloading, removing and adding built-in models, confirming their scripts and setting where their files \
             are needs the ML_MODEL_ADMIN permission",
        );
        false
    }
}

fn current_user() -> Option<String> {
    moqui_core::user::current_user_id()
        .ok()
        .flatten()
        .filter(|user| !user.is_empty())
}

fn registry(facade: &EntityFacade) -> Option<Registry> {
    let llm = ExecutionContext::with_current(|ec| crate::facade(ec.factory()))?;
    Some(llm.registry(facade))
}

/// The endpoint of protocol `local`: the one with id `local` first.
pub fn local_endpoint(registry: &Registry) -> Option<String> {
    let local = |id: &&String| registry.endpoints[*id].conf.protocol == ProtocolId::Local;
    registry
        .endpoints
        .keys()
        .find(|id| *id == "local" && local(id))
        .or_else(|| registry.endpoints.keys().find(local))
        .cloned()
}

/// The model on the local endpoint `endpoint` that names `name` (the one of the same id first), as the facade calls
/// it; else a model of that name with no row.
pub fn model_conf_for(registry: &Registry, endpoint: &str, name: &str) -> ModelConf {
    let on_local = |model: &&crate::registry::Model| model.conf.endpoint == endpoint && model.conf.name == name;
    registry
        .models
        .get(name)
        .filter(on_local)
        .or_else(|| registry.models.values().find(on_local))
        .map_or_else(|| ModelConf::new(name, endpoint, name), |model| model.conf.clone())
}

/// Whether `id` is a feature id Bind takes: 1 to 60 of letters, digits, `.`, `_`, `:` and `-`.
fn valid_feature(id: &str) -> bool {
    (1..=60).contains(&id.len())
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b':' | b'-'))
}

/// Whether `id` may name a model added from disk: a store id (lower case letters, digits, `.`, `_`, `-`) of at most
/// [`rows::MAX_ID`], and not the fake engine's.
#[cfg_attr(not(feature = "ml"), allow(dead_code))]
fn valid_hand_id(id: &str) -> bool {
    id.len() <= rows::MAX_ID
        && valid_name(id)
        && !is_fake(id)
        && id
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
}

/// A device name as a row gives it, read as the engine reads it (`DeviceKind::parse`): `cpu`, `metal`, `metal:1`,
/// `cuda`, `cuda:1`, `vulkan`, `vulkan:1`, `auto`.
fn valid_device(text: &str) -> bool {
    !text.trim().is_empty() && moqui_ml_meta::device::DeviceKind::parse(text).is_ok()
}

fn disable_authz() -> Option<moqui_core::context::AuthzGuard> {
    ExecutionContext::with_current(ExecutionContext::disable_authz)
}

/// `bytes` as MiB or GiB for the page.
#[cfg_attr(not(feature = "ml"), allow(dead_code))]
fn size_text(bytes: u64) -> String {
    const MIB: f64 = 1024.0 * 1024.0;
    let mib = bytes as f64 / MIB;
    if mib >= 1024.0 {
        format!("{:.1} GiB", mib / 1024.0)
    } else {
        format!("{mib:.0} MiB")
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Try it

/// What Try it gives a model.
#[derive(Clone, Debug, Default)]
pub struct TryInput {
    /// The text to embed (a text a line), classify or speak.
    pub text: String,
    /// The labels of a classification.
    pub labels: Vec<String>,
    /// A recording (WAV or Ogg Opus) for speech to text.
    pub audio: Option<Vec<u8>>,
}

/// What Try it answered.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tried {
    /// A line for the page.
    pub summary: String,
    pub rate: f64,
    /// `texts/s` or `x real time`.
    pub unit: &'static str,
    pub dims: Option<usize>,
    /// The first values of the first vector.
    pub excerpt: Vec<f32>,
    pub label: Option<String>,
    pub scores: Vec<(String, f32)>,
    pub transcript: Option<String>,
    /// The seconds of audio heard or spoken.
    pub audio_seconds: Option<f64>,
    /// What a text to speech model said, as a 24 kHz mono 16-bit WAV.
    pub wav: Option<Vec<u8>>,
    /// What an image model made, as a PNG.
    pub png: Option<Vec<u8>>,
    /// A chat model's reply.
    pub reply: Option<String>,
    /// A chat model's time to its first token, in milliseconds.
    pub first_token_ms: Option<u64>,
}

/// Runs one Try of `model` in `mode` on `engine` and times it (a first Try includes the load): an embedder's texts a
/// second with its dimensions and the first values of a vector, a classifier's label and scores, speech to text's
/// transcript and text to speech's audio with the real-time factor, a chat model's reply to a message with its
/// tokens a second and the time to its first token, and an image model's image with its steps a second.
///
/// # Errors
///
/// [`LocalError::Invalid`] for an input the mode needs and does not have, or a mode Try it does not do; the engine's
/// error otherwise.
pub fn try_model(
    engine: &dyn LocalEngine,
    model: &ModelConf,
    mode: &str,
    input: &TryInput,
    call: &Call<'_>,
) -> Result<Tried, LocalError> {
    let started = Instant::now();
    let seconds = |started: Instant| started.elapsed().as_secs_f64().max(1e-6);
    match mode {
        "embed" => {
            let texts: Vec<String> = input
                .text
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .take(MAX_TRY_TEXTS)
                .map(str::to_string)
                .collect();
            if texts.is_empty() {
                return Err(LocalError::Invalid("Give a text to embed (a text a line)".to_string()));
            }
            let vectors = engine.embed(model, &texts, EmbedKind::Document, call)?;
            let elapsed = seconds(started);
            let dims = vectors.first().map_or(0, Vec::len);
            let excerpt: Vec<f32> = vectors
                .first()
                .map(|v| v.iter().take(8).copied().collect())
                .unwrap_or_default();
            let rate = texts.len() as f64 / elapsed;
            Ok(Tried {
                summary: format!(
                    "Embedded {} text{} in {:.0} ms ({rate:.1} texts/s): {dims} dimensions, [{}{}]",
                    texts.len(),
                    if texts.len() == 1 { "" } else { "s" },
                    elapsed * 1000.0,
                    excerpt.iter().map(|x| format!("{x:.4}")).collect::<Vec<_>>().join(", "),
                    if dims > excerpt.len() { ", …" } else { "" }
                ),
                rate,
                unit: "texts/s",
                dims: Some(dims),
                excerpt,
                ..Tried::default()
            })
        }
        "classify" => {
            if input.text.trim().is_empty() || input.labels.is_empty() {
                return Err(LocalError::Invalid(
                    "Give a text and its labels to classify it".to_string(),
                ));
            }
            let classified = engine.classify(model, input.text.trim(), &input.labels, None, None, call)?;
            let elapsed = seconds(started);
            let rate = 1.0 / elapsed;
            Ok(Tried {
                summary: format!(
                    "{} in {:.0} ms ({rate:.1} texts/s): {}",
                    classified.label,
                    elapsed * 1000.0,
                    classified
                        .scores
                        .iter()
                        .map(|(label, score)| format!("{label} {score:.3}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                rate,
                unit: "texts/s",
                label: Some(classified.label),
                scores: classified.scores,
                ..Tried::default()
            })
        }
        "stt" => {
            let Some(audio) = input.audio.as_deref().filter(|audio| !audio.is_empty()) else {
                return Err(LocalError::Invalid(
                    "Give a recording (WAV or Ogg Opus) to transcribe".to_string(),
                ));
            };
            let pcm = super::pcm16k(audio, DEFAULT_AUDIO_SECONDS)?;
            let heard = pcm.len() as f64 / f64::from(super::STT_RATE);
            let started = Instant::now();
            let transcript = engine.transcribe(model, &pcm, &TranscribeOptions::default(), call)?;
            let rate = heard / seconds(started);
            let text = transcript.text();
            Ok(Tried {
                summary: format!("Heard {heard:.1} s at {rate:.2}x real time: {text}"),
                rate,
                unit: "x real time",
                transcript: Some(text),
                audio_seconds: Some(heard),
                ..Tried::default()
            })
        }
        "tts" => {
            if input.text.trim().is_empty() {
                return Err(LocalError::Invalid("Give a sentence to speak".to_string()));
            }
            let mut samples: Vec<f32> = Vec::new();
            engine.speak(
                model,
                input.text.trim(),
                &SpeakOptions::default(),
                &mut |frame, _| {
                    samples.extend_from_slice(frame);
                    true
                },
                call,
            )?;
            let spoken = samples.len() as f64 / f64::from(TTS_RATE);
            let rate = spoken / seconds(started);
            Ok(Tried {
                summary: format!("Spoke {spoken:.1} s of audio at {rate:.2}x real time"),
                rate,
                unit: "x real time",
                audio_seconds: Some(spoken),
                wav: Some(wav(&samples, TTS_RATE)),
                ..Tried::default()
            })
        }
        "image" => {
            let prompt = input.text.trim();
            moqui_ml_api::making::check_prompt(prompt).map_err(LocalError::Invalid)?;
            // the steps are timed from the first word of the model, which the load comes before
            let mut first: Option<Instant> = None;
            let made = engine.generate_image(
                model,
                prompt,
                &super::ImageOptions::default(),
                &mut |_, _| {
                    first.get_or_insert_with(Instant::now);
                    true
                },
                call,
            )?;
            let Some(made) = made else {
                return Err(LocalError::Failed(
                    "The model stopped before the image was made".to_string(),
                ));
            };
            let elapsed = seconds(started);
            let steps = made.steps.unwrap_or(1).max(1);
            let rate = f64::from(steps) / seconds(first.unwrap_or(started));
            let mark = moqui_ml_api::making::Mark {
                model: &model.name,
                seed: made.seed,
            };
            let png =
                moqui_ml_api::making::png(&made.rgb, made.width, made.height, &mark).map_err(LocalError::Failed)?;
            Ok(Tried {
                summary: format!(
                    "Made an image of {} by {} in {elapsed:.1} s ({steps} steps, {rate:.2} steps/s, seed {})",
                    made.width,
                    made.height,
                    made.seed.map_or_else(|| "?".to_string(), |seed| seed.to_string()),
                ),
                rate,
                unit: "steps/s",
                png: Some(png),
                ..Tried::default()
            })
        }
        "video" => try_video(engine, model, input.text.trim(), call),
        "live" => try_live(engine, model, input, call),
        "chat" => {
            let message = input.text.trim();
            if message.is_empty() {
                return Err(LocalError::Invalid("Give a message to answer".to_string()));
            }
            let mut request = super::ChatRequest {
                messages: serde_json::json!([{"role": "user", "content": message}]),
                options: serde_json::json!({"max_tokens": TRY_CHAT_TOKENS, "enable_thinking": false}),
                images: Vec::new(),
                affinity: None,
                caller: None,
            };
            let format = engine.tool_format(model, &request, call);
            if matches!(format.as_deref(), Some("atem" | "mistral")) {
                request.options = serde_json::json!({"max_tokens":4096,"reasoning_effort":"low"});
            }
            let mut first: Option<Instant> = None;
            let reply = engine.chat(
                model,
                &request,
                &mut |_| {
                    first.get_or_insert_with(Instant::now);
                    true
                },
                call,
            )?;
            let elapsed = seconds(started);
            let first_ms = reply
                .first_token_ms
                .or_else(|| first.map(|at| at.duration_since(started).as_millis() as u64));
            // the decode's rate: the tokens after the first over the time after it
            let after_first = first_ms.map_or(elapsed, |ms| (elapsed - ms as f64 / 1000.0).max(1e-6));
            let rate = reply.output.saturating_sub(1).max(1) as f64 / after_first;
            let text = match format.as_deref() {
                Some("atem") => glimmer_answer(&reply.text),
                Some("mistral") => nemochonk_answer(&reply.text),
                _ => reply.text.trim().to_string(),
            };
            Ok(Tried {
                summary: format!(
                    "Answered in {:.0} ms ({} prompt tokens, first token at {} ms, {rate:.1} tokens/s): {text}",
                    elapsed * 1000.0,
                    reply.input,
                    first_ms.map_or_else(|| "?".to_string(), |ms| ms.to_string()),
                ),
                rate,
                unit: "tokens/s",
                reply: Some(text),
                first_token_ms: first_ms,
                ..Tried::default()
            })
        }
        other => Err(LocalError::Invalid(format!("A {other} model cannot be tried here"))),
    }
}

/// `samples` in -1..1 as a mono 16-bit WAV file at `rate`.
pub fn wav(samples: &[f32], rate: u32) -> Vec<u8> {
    let data = u32::try_from(samples.len().saturating_mul(2)).unwrap_or(u32::MAX - 36);
    let mut out = Vec::with_capacity(44 + samples.len() * 2);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for sample in samples {
        let value = (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16;
        out.extend_from_slice(&value.to_le_bytes());
    }
    out
}

/// A Try of a video model: one second of video, its last frame shown.
fn try_video(engine: &dyn LocalEngine, model: &ModelConf, prompt: &str, call: &Call<'_>) -> Result<Tried, LocalError> {
    crate::video::check_prompt(prompt).map_err(LocalError::Invalid)?;
    let options = super::VideoOptions {
        frames: Some(crate::video::frames_of(1)),
        ..super::VideoOptions::default()
    };
    let started = Instant::now();
    // timed from the first word of the model, which the load comes before
    let mut first: Option<Instant> = None;
    let mut last = Vec::new();
    let made = engine.generate_video(
        model,
        prompt,
        &options,
        &mut |part| {
            first.get_or_insert_with(Instant::now);
            if let super::VideoPart::Frames {
                frames,
                mut rgb,
                width,
                height,
                ..
            } = part
            {
                let frame = width as usize * height as usize * 3;
                last = rgb.split_off(rgb.len().min(frame * (frames as usize).saturating_sub(1)));
            }
            true
        },
        call,
    )?;
    let made = made.ok_or_else(|| LocalError::Failed("The model stopped before the video was made".to_string()))?;
    let seconds = |since: Instant| since.elapsed().as_secs_f64().max(0.001);
    let elapsed = seconds(started);
    let rate = f64::from(made.frames) / seconds(first.unwrap_or(started));
    let mark = moqui_ml_api::making::Mark {
        model: &model.name,
        seed: made.seed,
    };
    let png = moqui_ml_api::making::png(&last, made.width, made.height, &mark).map_err(LocalError::Failed)?;
    Ok(Tried {
        summary: format!(
            "Made a second of video of {} by {} in {elapsed:.1} s ({rate:.1} frames/s, seed {}); this is its last frame",
            made.width,
            made.height,
            made.seed.map_or_else(|| "?".to_string(), |seed| seed.to_string()),
        ),
        rate,
        unit: "frames/s",
        png: Some(png),
        ..Tried::default()
    })
}

/// The mode of a fake model for Try it: its `api-config` `mode`, else the label after `fake:` when it is a mode
/// (`fake:embed`), else embed.
fn fake_mode(model: &ModelConf) -> String {
    model
        .api_config
        .as_ref()
        .and_then(|config| config.get("mode"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
        .or_else(|| {
            model
                .name
                .strip_prefix("fake:")
                .filter(|label| ["embed", "classify", "stt", "tts", "chat", "image", "video", "live"].contains(label))
                .map(str::to_string)
        })
        .unwrap_or_else(|| "embed".to_string())
}

/// The directory of the Try files, under the runtime.
pub const TRY_AUDIO_DIR: &str = "tmp/ml-try";
/// How long a Try file is kept when its user tries nothing more.
const TRY_AUDIO_KEPT: Duration = Duration::from_secs(24 * 3600);

/// The file the last Try by `user` of a model that speaks (`wav`) or makes images (`png`) is kept in, under the runtime:
/// one of each per user, named by the
/// first 32 hex digits of the SHA-256 of the user id (as the screen's `tryAudio` names it with `digestText`), so no two
/// users share one.
pub fn try_file_path(user: &str, extension: &str) -> String {
    use sha2::{Digest, Sha256};
    let hash: String = Sha256::digest(user.as_bytes())
        .iter()
        .take(16)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("{TRY_AUDIO_DIR}/{hash}.{extension}")
}

/// Before a Try: removes `user`'s last Try files, and any file in the directory older than a day.
fn sweep_try_audio(runtime: &std::path::Path, user: &str) {
    for extension in ["wav", "png"] {
        let _ = std::fs::remove_file(runtime.join(try_file_path(user, extension)));
    }
    let Ok(entries) = std::fs::read_dir(runtime.join(TRY_AUDIO_DIR)) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let old = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age > TRY_AUDIO_KEPT);
        if old && entry.file_type().is_ok_and(|kind| kind.is_file()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// The uploaded file of field `name`: the request's, or the call's parameter.
fn upload_of(parameters: &Parameters, name: &str) -> Option<Vec<u8>> {
    use moqui_core::web::multipart::UploadedFile;
    let of = |value: &Value| match value {
        Value::Object(object) => object.downcast::<UploadedFile>(),
        _ => None,
    };
    let file = moqui_core::web::multipart_parameters()
        .get(name)
        .and_then(of)
        .or_else(|| parameters.get(name).and_then(of));
    match file {
        Some(file) => file.read_bytes().ok(),
        None => match parameters.get(name) {
            Some(Value::Bytes(bytes)) => Some(bytes.clone()),
            _ => None,
        },
    }
}

/// `try#LocalModel`: one Try of `localModelId` (AgentAdmin). Out: `summary`, `rate`, `rateUnit`, `dims`, `excerpt`,
/// `label`, `scores`, `transcript`, `audioSeconds`, `audioLocation` (the WAV a text to speech model spoke, under the
/// runtime), `imageLocation` (the PNG an image model made, there too). The rate is kept per model and device.
pub(crate) fn try_local_model(parameters: &Parameters, facade: &EntityFacade) -> Out {
    if !viewer() {
        return Ok(BTreeMap::new());
    }
    let Some(id) = text(parameters, "localModelId") else {
        add_error("localModelId is required");
        return Ok(BTreeMap::new());
    };
    let Some(registry) = registry(facade) else {
        return Ok(BTreeMap::new());
    };
    let Some(endpoint) = local_endpoint(&registry) else {
        add_error("There is no endpoint of protocol local in the llm-facade conf or the LlmEndpoint rows");
        return Ok(BTreeMap::new());
    };
    let model = model_conf_for(&registry, &endpoint, &id);
    let (mode, device) = if is_fake(&id) {
        (fake_mode(&model), "fake".to_string())
    } else {
        match built_in_mode(&id) {
            Ok(found) => found,
            Err(why) => {
                add_error(why);
                return Ok(BTreeMap::new());
            }
        }
    };
    let input = TryInput {
        text: text(parameters, "text").unwrap_or_default(),
        labels: text(parameters, "labels")
            .unwrap_or_default()
            .split([',', '\n'])
            .map(str::trim)
            .filter(|label| !label.is_empty())
            .map(str::to_string)
            .collect(),
        audio: upload_of(parameters, "audioFile"),
    };
    let call = Call::within(ADMIN_CALL);
    let tried = engine_for(&model).and_then(|engine| {
        let work = || try_model(engine, &model, &mode, &input, &call);
        if matches!(mode.as_str(), "image" | "video") {
            super::in_line(&model.name, &call, work)
        } else {
            super::with_permit(&call, work)
        }
    });
    let tried = match tried {
        Ok(tried) => tried,
        Err(error) => {
            add_error(format!("{id}: {}", error.message()));
            return Ok(BTreeMap::new());
        }
    };
    {
        let _authz = disable_authz();
        if let Err(error) = rows::store_speed(facade, &id, &device, tried.rate, tried.unit) {
            tracing::error!(model = %id, "the speed of a Try was not kept: {error}");
        }
    }
    let (mut audio_location, mut image_location) = (Value::Null, Value::Null);
    let runtime = ExecutionContext::with_current(|ec| ec.factory().runtime_dir().to_path_buf());
    if let (Some(runtime), Some(user)) = (&runtime, current_user()) {
        sweep_try_audio(runtime, &user);
    }
    let files = [
        (&tried.wav, "wav", &mut audio_location),
        (&tried.png, "png", &mut image_location),
    ];
    for (bytes, extension, location) in files {
        let (Some(bytes), Some(user)) = (bytes, current_user()) else {
            continue;
        };
        let relative = try_file_path(&user, extension);
        let written = ExecutionContext::with_current(|ec| {
            let path = ec.factory().runtime_dir().join(&relative);
            path.parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(&path, bytes))
        });
        match written {
            Some(Ok(())) => *location = Value::string(format!("runtime://{relative}")),
            Some(Err(error)) => tracing::error!(model = %id, "the file of a Try was not kept: {error}"),
            None => {}
        }
    }
    Ok(out([
        ("summary", Value::string(&tried.summary)),
        ("rate", Value::F64(tried.rate)),
        ("rateUnit", Value::string(tried.unit)),
        ("mode", Value::string(&mode)),
        ("dims", tried.dims.map_or(Value::Null, |dims| count(dims as u64))),
        (
            "excerpt",
            Value::List(tried.excerpt.iter().map(|x| Value::F64(f64::from(*x))).collect()),
        ),
        ("label", opt(tried.label.as_ref())),
        (
            "scores",
            Value::List(
                tried
                    .scores
                    .iter()
                    .map(|(label, score)| {
                        map([
                            ("label", Value::string(label)),
                            ("score", Value::F64(f64::from(*score))),
                        ])
                    })
                    .collect(),
            ),
        ),
        ("transcript", opt(tried.transcript.as_ref())),
        ("audioSeconds", tried.audio_seconds.map_or(Value::Null, Value::F64)),
        ("reply", opt(tried.reply.as_ref())),
        ("firstTokenMs", tried.first_token_ms.map_or(Value::Null, count)),
        ("audioLocation", audio_location),
        ("imageLocation", image_location),
    ]))
}

/// The mode of built-in model `id` and the device it runs on here.
#[cfg(feature = "ml")]
fn built_in_mode(id: &str) -> Result<(String, String), String> {
    let engine = super::engine::active()?;
    let mode = engine
        .mode_of(id)
        .ok_or_else(|| format!("{id} is in no model catalog and was not added from disk"))?;
    let device = engine
        .row(id)
        .and_then(|row| row.device)
        .unwrap_or_else(|| device_name(engine.engine().config().device));
    Ok((mode.name().to_string(), device))
}

#[cfg(not(feature = "ml"))]
fn built_in_mode(_id: &str) -> Result<(String, String), String> {
    Err(NOT_BUILT_IN.to_string())
}

#[cfg_attr(feature = "ml", allow(dead_code))]
const NOT_BUILT_IN: &str =
    "This binary has no built-in engine (the ml feature): the Enterprise, Maximal and Debug packages have it";

// ---------------------------------------------------------------------------------------------------------------------
// Bind

/// Compare (name, download bytes, fits comfortably) at the selected context without changing the selection.
pub(crate) fn comparison_note(candidates: &[(&str, u64, bool)]) -> String {
    candidates.iter().filter(|(_,_,fits)|*fits).min_by_key(|(_,bytes,_)|*bytes).map_or_else(
        || "No variant has a confirmed fit. Check available memory and the placement plan before loading.".to_string(),
        |(name,_,_)| format!("For the smallest download with a comfortable fit, choose {name}. Smaller weights may reduce memory traffic during generation. Actual speed depends on device placement."))
}

/// Try shows only the final channel, including when the model hits its token budget while thinking.
fn nemochonk_answer(raw: &str) -> String {
    let visible = raw.rsplit_once("[/THINK]").map_or(raw, |(_, text)| text).trim();
    if visible.is_empty() || visible.contains("[THINK]") {
        "No final answer within the token budget".to_string()
    } else {
        visible.to_string()
    }
}

fn glimmer_answer(raw: &str) -> String {
    raw.rsplit("<|eom|>")
        .find_map(|message| {
            let message = message.trim_start();
            message
                .strip_prefix("<|start|>assistant")
                .unwrap_or(message)
                .trim_start()
                .strip_prefix("to=user<|message|>")
                .map(|answer| answer.trim_end_matches("<|eot|>").trim())
        })
        .filter(|answer| !answer.is_empty())
        .unwrap_or("No final answer within the token budget")
        .to_string()
}

/// The seconds of quiet after a tried recording, for the reply to its last words.
const TRY_LIVE_QUIET: usize = 4;

/// A Try of a live model: a recording is heard as a conversation with no tools (the text, when given, is its
/// instructions), each reply taken as heard once it is written, and what the model said is given back.
fn try_live(
    engine: &dyn LocalEngine,
    model: &ModelConf,
    input: &TryInput,
    call: &Call<'_>,
) -> Result<Tried, LocalError> {
    use super::live::{LiveEvent, LiveNote, LiveOptions};
    let Some(audio) = input.audio.as_deref().filter(|audio| !audio.is_empty()) else {
        return Err(LocalError::Invalid(
            "Give a recording (WAV or Ogg Opus) to talk to it".to_string(),
        ));
    };
    let mut pcm = super::pcm16k(audio, DEFAULT_AUDIO_SECONDS)?;
    let rate = super::STT_RATE as usize;
    pcm.resize(pcm.len() + rate * TRY_LIVE_QUIET, 0.0);
    let options = LiveOptions {
        instructions: match input.text.trim() {
            "" => "You are a helpful voice assistant. Answer in one or two short sentences.".to_string(),
            text => text.to_string(),
        },
        tools: Vec::new(),
        silent: true,
    };
    let mut session = engine.open_live(model, &options, call)?;
    let mut said = String::new();
    let mut notes: Vec<LiveNote> = Vec::new();
    for block in pcm.chunks(rate * 80 / 1000) {
        for event in session.hear(block, &std::mem::take(&mut notes), call)? {
            match event {
                LiveEvent::Reply { .. } if !said.is_empty() => said.push('\n'),
                LiveEvent::Text { delta, .. } => said.push_str(&delta),
                LiveEvent::Written { reply } => notes.push(LiveNote::Heard { heard: reply }),
                LiveEvent::Stop { .. } => said.push('…'),
                _ => {}
            }
        }
    }
    let pace = session.pace();
    let heard = pace.heard.as_secs_f64();
    let rate = 1.0 / pace.load().max(1e-6);
    let answer = if said.is_empty() { "No answer" } else { &said };
    Ok(Tried {
        summary: format!("Heard {heard:.1} s at {rate:.2}x real time: {answer}"),
        rate,
        unit: "x real time",
        audio_seconds: Some(heard),
        reply: Some(said),
        ..Tried::default()
    })
}

/// Application-defined features may use any mode. The framework's own features have a known contract.
/// `talks`: the model holds live conversations, whatever its mode.
pub(super) fn mode_problem(feature: &str, mode: &str, talks: bool) -> Option<String> {
    let wanted = match feature {
        "embed" => "embed",
        "classify" => "classify",
        "transcribe" | "transcribe-live" => "stt",
        "speak" => "tts",
        "image" | "image-edit" => "image",
        "video" => "video",
        "live" => "live",
        "assist" | "title" | "summarize" | "ai-field" | "text-action" | "auto-approve" | "outside-answer" => "chat",
        _ => return None,
    };
    (mode != wanted && !(talks && wanted == "live"))
        .then(|| format!("Feature {feature} needs a {wanted} model, but the selected model is {mode}"))
}

/// `bind#LocalModel`: binds `featureId` to built-in model `localModelId` (AgentAdmin), writing the `LlmFeatureBinding`
/// the Models page edits; the `LlmModel` on the local endpoint that names it is used, or made with its id. Out:
/// `modelId`.
pub(crate) fn bind_local_model(parameters: &Parameters, facade: &EntityFacade) -> Out {
    if !viewer() {
        return Ok(BTreeMap::new());
    }
    let (Some(id), Some(feature)) = (text(parameters, "localModelId"), text(parameters, "featureId")) else {
        add_error("localModelId and featureId are required");
        return Ok(BTreeMap::new());
    };
    if !valid_name(&id) {
        add_error(format!("{id} is not a model id"));
        return Ok(BTreeMap::new());
    }
    // a catalog model, one added from disk, or the fake engine's (the regression tests')
    if !is_fake(&id) && !in_catalog(&id) && !rows::read(facade, &id)?.is_some_and(|row| row.is_hand()) {
        add_error(format!("{id} is in no model catalog and was not added from disk"));
        return Ok(BTreeMap::new());
    }
    if !valid_feature(&feature) {
        add_error(format!(
            "{feature} is not a feature id (letters, digits, '.', '_', ':' and '-')"
        ));
        return Ok(BTreeMap::new());
    }
    #[cfg(feature = "ml")]
    if !is_fake(&id) {
        let mode = Here::of_current()
            .and_then(|here| here.catalog.get(&id).map(|entry| entry.mode.name().to_string()))
            .or(rows::read(facade, &id)?.and_then(|row| row.mode));
        let talks = super::engine::active().is_ok_and(|engine| engine.live_of(&id).is_some());
        if let Some(why) = mode.and_then(|mode| mode_problem(&feature, &mode, talks)) {
            add_error(why);
            return Ok(BTreeMap::new());
        }
    }
    let Some(registry) = registry(facade) else {
        return Ok(BTreeMap::new());
    };
    let Some(endpoint) = local_endpoint(&registry) else {
        add_error("There is no endpoint of protocol local in the llm-facade conf or the LlmEndpoint rows");
        return Ok(BTreeMap::new());
    };
    let _authz = disable_authz();
    let model_id = match ensure_model(facade, &registry, &endpoint, &id, None)? {
        Ok(model_id) => model_id,
        Err(why) => {
            add_error(why);
            return Ok(BTreeMap::new());
        }
    };
    let existing = facade
        .find("moqui.llm.LlmFeatureBinding")?
        .eq("featureId", Value::string(&feature))
        .use_cache(false)
        .disable_authz()
        .one()?;
    let mut binding = match existing {
        Some(row) => row,
        None => {
            let mut row = facade.make_value("moqui.llm.LlmFeatureBinding")?;
            row.set("featureId", Value::string(&feature));
            row
        }
    };
    binding.set("modelId", Value::string(&model_id));
    binding.create_or_update(facade)?;
    Ok(out([("modelId", Value::string(model_id))]))
}

/// The id of the model on `endpoint` that names `name` (the one of id `name` first), making an `LlmModel` row of id
/// `name` (else `local-<name>`) when there is none. The inner error is why none can be made.
fn ensure_model(
    facade: &EntityFacade,
    registry: &Registry,
    endpoint: &str,
    name: &str,
    description: Option<&str>,
) -> Result<Result<String, String>, LibError> {
    let on_local = |model: &crate::registry::Model| model.conf.endpoint == endpoint && model.conf.name == name;
    if let Some(model) = registry.models.get(name).filter(|model| on_local(model)) {
        return Ok(Ok(model.conf.id.clone()));
    }
    if let Some(model) = registry.models.values().find(|model| on_local(model)) {
        return Ok(Ok(model.conf.id.clone()));
    }
    let local_id = format!("local-{name}");
    let Some(model_id) = [name.to_string(), local_id]
        .into_iter()
        .find(|id| id.len() <= rows::MAX_ID && !registry.models.contains_key(id))
    else {
        return Ok(Err(format!(
            "No model on the local endpoint names {name}, and its id is another model's: add one on the Models page"
        )));
    };
    let mut row = facade.make_value("moqui.llm.LlmModel")?;
    row.set("modelId", Value::string(&model_id));
    row.set("llmEndpointId", Value::string(endpoint));
    row.set("providerModel", Value::string(name));
    row.set(
        "description",
        description.map_or_else(|| Value::string(format!("Built-in model {name}")), Value::string),
    );
    #[cfg(feature = "ml")]
    if let Some(here) = Here::of_current() {
        if let Some(entry) = here
            .catalog
            .get(name)
            .filter(|e| e.mode == moqui_ml_meta::catalog::Mode::Chat)
        {
            let settings = rows::read(facade, name)?;
            setup::apply_defaults(&mut row, entry, setup::context_window(entry, settings.as_ref()));
        }
    }
    row.create(facade)?;
    Ok(Ok(model_id))
}

// ---------------------------------------------------------------------------------------------------------------------
// Settings

/// `store#LocalModelSettings`: the settings of built-in model `localModelId` (AgentAdmin): `contextLength`, `device`,
/// `dtype`, `idleUnloadMinutes` and `settingsJson`, an empty one cleared. A catalog model's are a row of its own with no
/// location. Refuses a model that is neither in a catalog nor added from disk, and a value that does not read.
pub(crate) fn store_local_model_settings(parameters: &Parameters, facade: &EntityFacade) -> Out {
    if !viewer() {
        return Ok(BTreeMap::new());
    }
    let Some(id) = text(parameters, "localModelId") else {
        add_error("localModelId is required");
        return Ok(BTreeMap::new());
    };
    let existing = rows::read(facade, &id)?;
    if !existing.as_ref().is_some_and(LocalModelRow::is_hand) && !in_catalog(&id) {
        add_error(format!("{id} is in no model catalog and was not added from disk"));
        return Ok(BTreeMap::new());
    }
    let mut problems = Vec::new();
    let whole = |key: &str, max: i64, problems: &mut Vec<String>| -> Value {
        match text(parameters, key) {
            None => Value::Null,
            Some(value) => match value.parse::<i64>() {
                Ok(n) if (0..=max).contains(&n) => Value::I64(n),
                _ => {
                    problems.push(format!("{key} {value} is not a whole number from 0 to {max}"));
                    Value::Null
                }
            },
        }
    };
    let context_length = whole("contextLength", 1 << 20, &mut problems);
    let idle = whole("idleUnloadMinutes", 7 * 24 * 60, &mut problems);
    let device = text(parameters, "device").map(|device| device.to_ascii_lowercase());
    if let Some(device) = device.as_deref().filter(|device| !valid_device(device)) {
        problems.push(format!("device {device} is not cpu, metal, cuda, vulkan or auto"));
    }
    let dtype = text(parameters, "dtype").map(|dtype| dtype.to_ascii_lowercase());
    if let Some(dtype) = dtype
        .as_deref()
        .filter(|dtype| !matches!(*dtype, "f32" | "f16" | "bf16"))
    {
        problems.push(format!("dtype {dtype} is not f32, f16 or bf16"));
    }
    let settings = text(parameters, "settingsJson");
    if let Some(settings) = &settings {
        match serde_json::from_str::<serde_json::Value>(settings) {
            // the settings its catalog entry offers held to their types and ranges
            Ok(serde_json::Value::Object(own)) => problems.extend(offered_problems(&id, &own)),
            _ => problems.push("settingsJson is not a JSON object".to_string()),
        }
    }
    if !problems.is_empty() {
        add_error(problems.join("; "));
        return Ok(BTreeMap::new());
    }
    let _authz = disable_authz();
    let mut row = match facade
        .find(rows::LOCAL_MODEL)?
        .eq("localModelId", Value::string(&id))
        .use_cache(false)
        .disable_authz()
        .one()?
    {
        Some(row) => row,
        None => {
            let mut row = facade.make_value(rows::LOCAL_MODEL)?;
            row.set("localModelId", Value::string(&id));
            row
        }
    };
    row.set("contextLength", context_length);
    row.set("idleUnloadMinutes", idle);
    row.set("device", opt(device));
    row.set("dtype", opt(dtype));
    row.set("settingsJson", opt(settings));
    row.create_or_update(facade)?;
    forget(&id);
    Ok(BTreeMap::new())
}

#[cfg(feature = "ml")]
use setup::offered_problems;

#[cfg(not(feature = "ml"))]
fn offered_problems(_id: &str, _settings: &serde_json::Map<String, serde_json::Value>) -> Vec<String> {
    Vec::new()
}

#[cfg(feature = "ml")]
fn in_catalog(id: &str) -> bool {
    Here::of_current().is_some_and(|here| here.catalog.get(id).is_some())
}

#[cfg(not(feature = "ml"))]
fn in_catalog(_id: &str) -> bool {
    false
}

/// Forgets the engine's cached spec of `id` (its row changed).
fn forget(id: &str) {
    #[cfg(feature = "ml")]
    if let Ok(engine) = super::engine::active() {
        engine.forget(id);
    }
    #[cfg(not(feature = "ml"))]
    let _ = id;
}

// ---------------------------------------------------------------------------------------------------------------------
// The services that need the engine (the ml feature)

#[cfg(not(feature = "ml"))]
mod engine_side {
    use super::*;

    pub(super) fn get(_parameters: &Parameters, _facade: &EntityFacade) -> Out {
        Ok(out([
            ("builtIn", Value::Bool(false)),
            ("engineText", Value::string(NOT_BUILT_IN)),
            ("mayManage", Value::Bool(permitted(ML_MODEL_ADMIN))),
            ("installedList", Value::List(Vec::new())),
            ("catalogList", Value::List(Vec::new())),
            ("scriptList", Value::List(Vec::new())),
            (
                "featureList",
                Value::List(
                    FEATURES
                        .iter()
                        .map(|f| map([("featureId", Value::string(*f))]))
                        .collect(),
                ),
            ),
        ]))
    }

    pub(super) fn refuse(_parameters: &Parameters, _facade: &EntityFacade) -> Out {
        add_error(NOT_BUILT_IN);
        Ok(BTreeMap::new())
    }
}

#[cfg(feature = "ml")]
#[path = "admin_engine.rs"]
mod engine_side;

#[cfg(feature = "ml")]
#[path = "admin_setup.rs"]
mod setup;
#[cfg(feature = "ml")]
pub use setup::cannot_run;
#[cfg(feature = "ml")]
pub(crate) use setup::plan_lines;

/// `get#BuiltInModels`: the page (AgentAdmin): `hardware`, `installedList`, `catalogList` (each with its fit mark and a
/// catalog model's download progress), `scriptList` (the components' model scripts), `featureList`, the engine's
/// state and settings, and `mayManage` (ML_MODEL_ADMIN).
pub(crate) fn get_built_in_models(parameters: &Parameters, facade: &EntityFacade) -> Out {
    if !viewer() {
        return Ok(BTreeMap::new());
    }
    engine_side::get(parameters, facade)
}

/// `add#LocalModel`: a model added from disk (AgentAdmin and ML_MODEL_ADMIN): `localModelId`, `location` (a directory
/// or weight file under ml@models-location or ml@model-roots), `mode`, `scriptLocation` (a component's model script, or
/// a `.js` file in the model's directory) and, to confirm that file at once, the `scriptHash` shown. Makes its
/// `LlmLocalModel` and an `LlmModel` of the same id on the local endpoint. Out: `localModelId`, `modelId`,
/// `scriptHash` (the file's now), `confirmed`.
pub(crate) fn add_local_model(parameters: &Parameters, facade: &EntityFacade) -> Out {
    if !manager() {
        return Ok(BTreeMap::new());
    }
    #[cfg(feature = "ml")]
    {
        engine_side::add(parameters, facade)
    }
    #[cfg(not(feature = "ml"))]
    {
        engine_side::refuse(parameters, facade)
    }
}

/// `confirm#LocalModelScript`: confirms the script of a model added from disk (AgentAdmin and ML_MODEL_ADMIN) with the
/// `scriptHash` shown; refused when the file's hash is not that one now. The model runs that file until it changes.
pub(crate) fn confirm_local_model_script(parameters: &Parameters, facade: &EntityFacade) -> Out {
    if !manager() {
        return Ok(BTreeMap::new());
    }
    #[cfg(feature = "ml")]
    {
        engine_side::confirm(parameters, facade)
    }
    #[cfg(not(feature = "ml"))]
    {
        engine_side::refuse(parameters, facade)
    }
}

/// `download#LocalModel`: starts the download of catalog model `localModelId` in the background (AgentAdmin and
/// ML_MODEL_ADMIN), or with `vision` its vision file alone; refused for a model in no catalog and with `ml@download`
/// `never`. Out: `stateText`.
pub(crate) fn download_local_model(parameters: &Parameters, facade: &EntityFacade) -> Out {
    if !manager() {
        return Ok(BTreeMap::new());
    }
    #[cfg(feature = "ml")]
    {
        engine_side::download(parameters, facade)
    }
    #[cfg(not(feature = "ml"))]
    {
        engine_side::refuse(parameters, facade)
    }
}

/// `remove#LocalModel`: removes built-in model `localModelId` (AgentAdmin and ML_MODEL_ADMIN): a catalog model's files;
/// a model added from disk's rows and, when its directory is one of ml@models-location's, its files. Refuses a model
/// added from disk that a feature is bound to. Out: `removedText`.
pub(crate) fn remove_local_model(parameters: &Parameters, facade: &EntityFacade) -> Out {
    if !manager() {
        return Ok(BTreeMap::new());
    }
    #[cfg(feature = "ml")]
    {
        engine_side::remove(parameters, facade)
    }
    #[cfg(not(feature = "ml"))]
    {
        engine_side::refuse(parameters, facade)
    }
}

/// `store#LocalModelFilesLocation`: where catalog model `localModelId`'s files are read from in place of its directory
/// in the store (AgentAdmin and ML_MODEL_ADMIN): `filesLocation`, an absolute path to an existing directory outside the
/// system's trees and the runtime (other than the models location), kept resolved; empty clears it. The engine takes
/// it at once, restarting the model helper when what it reads changed. Out: `filesLocation`, `filesText`.
pub(crate) fn store_local_model_files_location(parameters: &Parameters, facade: &EntityFacade) -> Out {
    if !manager() {
        return Ok(BTreeMap::new());
    }
    #[cfg(feature = "ml")]
    {
        engine_side::files_location(parameters, facade)
    }
    #[cfg(not(feature = "ml"))]
    {
        engine_side::refuse(parameters, facade)
    }
}

/// `load#LocalModel`: loads built-in model `localModelId` for the next caller (AgentAdmin).
pub(crate) fn load_local_model(parameters: &Parameters, facade: &EntityFacade) -> Out {
    if !viewer() {
        return Ok(BTreeMap::new());
    }
    #[cfg(feature = "ml")]
    {
        engine_side::load(parameters, facade)
    }
    #[cfg(not(feature = "ml"))]
    {
        engine_side::refuse(parameters, facade)
    }
}

/// `unload#LocalModel`: unloads the idle sessions of built-in model `localModelId` (AgentAdmin). Out: `unloaded`.
pub(crate) fn unload_local_model(parameters: &Parameters, facade: &EntityFacade) -> Out {
    if !viewer() {
        return Ok(BTreeMap::new());
    }
    #[cfg(feature = "ml")]
    {
        engine_side::unload(parameters, facade)
    }
    #[cfg(not(feature = "ml"))]
    {
        engine_side::refuse(parameters, facade)
    }
}

/// `check#LocalModelFiles`: reads the files of catalog model `localModelId` whole and compares them with the catalog's hashes
/// (AgentAdmin and ML_MODEL_ADMIN). Out: `checkedText`.
pub(crate) fn check_local_model_files(parameters: &Parameters, facade: &EntityFacade) -> Out {
    if !manager() {
        return Ok(BTreeMap::new());
    }
    #[cfg(feature = "ml")]
    {
        engine_side::check_files(parameters, facade)
    }
    #[cfg(not(feature = "ml"))]
    {
        engine_side::refuse(parameters, facade)
    }
}

/// `get#LocalModelSetup`: catalog model `localModelId`'s setup page (AgentAdmin): the settings its entry offers with
/// their values, its plan at them before a load, its last load's refusal, the GPU helper it wants when that is not
/// here, and its `LlmModel` for agents.
pub(crate) fn get_local_model_setup(parameters: &Parameters, facade: &EntityFacade) -> Out {
    if !viewer() {
        return Ok(BTreeMap::new());
    }
    #[cfg(feature = "ml")]
    {
        setup::get(parameters, facade)
    }
    #[cfg(not(feature = "ml"))]
    {
        engine_side::refuse(parameters, facade)
    }
}

/// `store#LocalModelSetting`: one setting a catalog model's entry offers (AgentAdmin), `value` read as its type and
/// checked against its range or choices, empty to clear it; it is read at the model's next load. Out: `valueText`.
pub(crate) fn store_local_model_setting(parameters: &Parameters, facade: &EntityFacade) -> Out {
    if !viewer() {
        return Ok(BTreeMap::new());
    }
    #[cfg(feature = "ml")]
    {
        setup::store(parameters, facade)
    }
    #[cfg(not(feature = "ml"))]
    {
        engine_side::refuse(parameters, facade)
    }
}

/// `create#LocalModelAgentModel`: an `LlmModel` on the local endpoint for catalog chat model `localModelId`
/// (AgentAdmin), made from its catalog entry's agent defaults; refused when one names it already. Out: `modelId`.
pub(crate) fn create_local_model_agent_model(parameters: &Parameters, facade: &EntityFacade) -> Out {
    if !viewer() {
        return Ok(BTreeMap::new());
    }
    #[cfg(feature = "ml")]
    {
        setup::create_agent_model(parameters, facade)
    }
    #[cfg(not(feature = "ml"))]
    {
        engine_side::refuse(parameters, facade)
    }
}

#[cfg(feature = "ml")]
use engine_side::{device_name, Here};

#[cfg(test)]
#[path = "admin_tests.rs"]
mod tests;
