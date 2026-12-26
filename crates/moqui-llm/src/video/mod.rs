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

//! Making videos (plans/archive/Image-Generation.md, "Video"; docs/ai/Built-In-Models.md, "Making videos"): a few seconds of silent
//! video from a prompt, by the model bound to the `video` feature, which is one of the built-in engine's
//! ([`crate::local::LocalEngine::generate_video`]): no endpoint makes them for this server.
//!
//! A video takes the model half a minute to minutes, so it is a job (`LlmVideo`, `VideoServices.xml` and its script
//! `Videos.js`): here are the parts of it that need the engine, as internal services.
//!
//! - `check#Video` says whether the current user may have what they ask for: the prompt and the size within bounds, the
//!   permission ([`PERMISSION`]), the `api` quota, a model that is there and makes one so large.
//! - `make#VideoFile` makes it, each frame written as a JPEG into a Motion JPEG AVI ([`avi`]) as it comes, and keeps an
//!   `LlmCall`, whose output is the tokens the model worked on ([`video_tokens`]). `transcode#Media` makes the WebM of
//!   that file.
//! - `get#VideoModel` says whether there is a model for one, and what sizes and length it makes.
//!
//! As with images, nothing here judges a prompt or a video.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;
use moqui_core::llm_hooks::{RustServiceFn, SpeechError};
use moqui_core::rust_service;
use moqui_core::service::call::{sync_apart, CallOptions};
use moqui_core::service::model_image;
use moqui_lib::error::Error;
use moqui_lib::object::{is_empty, to_plain_string, Value};
use moqui_ml_api::making::MAX_PROMPT_CHARS;
use serde_json::json;

use crate::imagine::{self, number, Asker, MAX_TIMEOUT};
use crate::local::{Call, LocalError, MadeVideo, Opened, VideoLimits, VideoOptions, VideoPart};
use crate::registry::Target;
use crate::run::quietly;
use crate::usage::{CallRecord, CallSource, Usage};

pub mod avi;

/// The feature a video model is bound to.
pub const FEATURE: &str = "video";
/// The permission a user needs, wherever they ask from.
pub const PERMISSION: &str = "VideoGenerate";
/// The sizes made, the larger last: what the models are trained on, either way up.
pub const SIZES: [(u32, u32); 4] = [(832, 480), (480, 832), (1280, 704), (704, 1280)];
/// The longest video, in seconds, and the length of one that names none.
pub const MAX_SECONDS: u32 = 5;
/// Frames a second.
const FPS: u32 = 24;
/// Of the JPEG frames the WebM is made of.
const QUALITY: u8 = 95;
/// How much of the work the model's steps are, and then its frames; the rest is the WebM's.
const STEPS_PART: f64 = 0.8;
const FRAMES_PART: f64 = 0.15;
/// The frames between two words of progress.
const FRAMES_TOLD: u32 = 24;

const THING: &str = "the video";

/// The frames of `seconds`: a model makes one more than a multiple of four.
pub fn frames_of(seconds: u32) -> u32 {
    FPS * seconds + 1
}

/// The tokens a video counts as: what its model works on, one for 32 by 32 pixels of four frames.
pub fn video_tokens(width: u32, height: u32, frames: u32) -> u64 {
    let latents = u64::from(frames.saturating_sub(1) / 4 + 1);
    u64::from(width / 32) * u64::from(height / 32) * latents
}

/// A prompt of 1 to [`MAX_PROMPT_CHARS`] characters.
///
/// # Errors
///
/// What is wrong with it.
pub fn check_prompt(prompt: &str) -> Result<(), String> {
    if prompt.trim().is_empty() {
        return Err("there is no prompt to make a video from".to_string());
    }
    let chars = prompt.chars().count();
    if chars > MAX_PROMPT_CHARS {
        return Err(format!(
            "the prompt is {chars} characters, over the {MAX_PROMPT_CHARS} taken"
        ));
    }
    Ok(())
}

/// The sizes of [`SIZES`] a model of `limits` makes.
fn sizes(limits: VideoLimits) -> impl Iterator<Item = (u32, u32)> {
    SIZES
        .into_iter()
        .filter(move |(width, height)| u64::from(*width) * u64::from(*height) <= limits.max_pixels)
}

/// The whole seconds a model of `limits` makes, at most [`MAX_SECONDS`].
fn longest(limits: VideoLimits) -> u32 {
    (limits.max_frames.saturating_sub(1) / FPS).min(MAX_SECONDS)
}

/// What a user asks for.
#[derive(Clone, Debug, Default)]
struct Asked {
    prompt: String,
    width: Option<u32>,
    height: Option<u32>,
    seconds: Option<u32>,
    seed: Option<u32>,
    user_id: String,
}

/// What is made of it: every part said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Plan {
    width: u32,
    height: u32,
    seconds: u32,
    seed: Option<u32>,
}

impl Asked {
    fn read(parameters: &Parameters) -> Result<Asked, SpeechError> {
        let user_id = moqui_core::user::session::current_user_id()
            .map_err(|error| SpeechError::new("failed", error.to_string()))?
            .unwrap_or_default();
        Ok(Asked {
            prompt: text(parameters, "prompt").trim().to_string(),
            width: number(parameters, "width")?,
            height: number(parameters, "height")?,
            seconds: number(parameters, "seconds")?,
            seed: number(parameters, "seed")?,
            user_id,
        })
    }

    /// The size and the length by a model of `limits`: with no size, the largest it makes, lying.
    fn plan(&self, limits: VideoLimits) -> Result<Plan, String> {
        let offered: Vec<(u32, u32)> = sizes(limits).collect();
        let (width, height) = match (self.width, self.height) {
            (Some(width), Some(height)) => (width, height),
            (None, None) => offered
                .iter()
                .copied()
                .rfind(|(width, height)| width > height)
                .ok_or("this model makes no video of a size offered here")?,
            _ => return Err("a size is a width and a height".to_string()),
        };
        if !offered.contains(&(width, height)) {
            let all: Vec<String> = offered.iter().map(|(w, h)| format!("{w} by {h}")).collect();
            return Err(format!(
                "a video of {width} by {height} is not made: the sizes of this model are {}",
                all.join(", ")
            ));
        }
        let most = longest(limits);
        let seconds = self.seconds.unwrap_or(most);
        if !(1..=most).contains(&seconds) {
            return Err(format!("a video of this model is 1 to {most} seconds long"));
        }
        Ok(Plan {
            width,
            height,
            seconds,
            seed: self.seed,
        })
    }
}

/// What the model of `target` makes, when it is one of the built-in engine's.
fn limits_of(target: &Target) -> Result<VideoLimits, SpeechError> {
    if !crate::local::is_local(target) {
        return Err(SpeechError::new(
            "notConfigured",
            "the video feature needs a built-in model: no endpoint makes videos for this server",
        ));
    }
    let engine =
        crate::local::engine_for(&target.model).map_err(|error| imagine::error_of(THING, &error.to_provider()))?;
    engine.video_limits(&target.model).ok_or_else(|| {
        SpeechError::new(
            "notConfigured",
            format!("the model {} makes no videos here", target.model.name),
        )
    })
}

/// The model `asked` would be made by and what it would make, with everything about the user and the prompt checked.
fn admit(
    factory: &ExecutionContextFactory,
    asked: &Asked,
    allow_in_transaction: bool,
) -> Result<(EntityFacade, Target, Plan), SpeechError> {
    check_prompt(&asked.prompt).map_err(|why| SpeechError::new("invalid", why))?;
    let asker = Asker {
        thing: THING,
        feature: FEATURE,
        permission: PERMISSION,
        user_id: &asked.user_id,
        kept_to: None,
        allow_in_transaction,
    };
    let (facade, target) = imagine::admit_user(factory, &asker)?;
    let plan = asked
        .plan(limits_of(&target)?)
        .map_err(|why| SpeechError::new("invalid", why))?;
    Ok((facade, target, plan))
}

/// The file a video's frames go to: made with its first frame, and removed again unless it is finished.
struct Frames<'a> {
    path: &'a Path,
    file: Option<avi::Avi<BufWriter<File>>>,
    written: u32,
}

impl Frames<'_> {
    fn write(&mut self, rgb: &[u8], width: u32, height: u32) -> Result<(), String> {
        let frame = width as usize * height as usize * 3;
        if frame == 0 || !rgb.len().is_multiple_of(frame) {
            return Err(format!(
                "the model gave {} bytes for frames of {width} by {height}",
                rgb.len()
            ));
        }
        for rgb in rgb.chunks_exact(frame) {
            let jpeg = model_image::jpeg(rgb, width, height, QUALITY).map_err(|error| error.to_string())?;
            let file = match &mut self.file {
                Some(file) => file,
                None => {
                    let file = File::create(self.path).map_err(|error| error.to_string())?;
                    let started = avi::Avi::new(BufWriter::new(file), width, height, FPS);
                    self.file.insert(started.map_err(|error| error.to_string())?)
                }
            };
            file.frame(&jpeg).map_err(|error| error.to_string())?;
            self.written += 1;
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<(), String> {
        let file = self.file.take().ok_or("the model gave no frames")?;
        file.finish().map(drop).map_err(|error| error.to_string())
    }
}

/// The video of `plan` written to `path`, `on_progress` told how much of the work is done (0 to 1); `None` when that
/// returned false.
fn make(
    target: &Target,
    prompt: &str,
    plan: Plan,
    path: &Path,
    on_progress: &mut dyn FnMut(f64) -> bool,
    call: &Call<'_>,
) -> Result<Option<MadeVideo>, LocalError> {
    let options = VideoOptions {
        width: Some(plan.width),
        height: Some(plan.height),
        frames: Some(frames_of(plan.seconds)),
        seed: plan.seed,
    };
    let mut frames = Frames {
        path,
        file: None,
        written: 0,
    };
    let mut unwritten = None;
    let mut told = 0;
    let engine = crate::local::engine_for(&target.model)?;
    let made = crate::local::in_line(&target.model.name, call, || {
        engine.generate_video(
            &target.model,
            prompt,
            &options,
            &mut |part| match part {
                VideoPart::Step { step, steps } => {
                    on_progress(STEPS_PART * (f64::from(step.min(steps)) / f64::from(steps.max(1))))
                }
                VideoPart::Frames { width, height, rgb, .. } => {
                    if let Err(why) = frames.write(&rgb, width, height) {
                        unwritten = Some(why);
                        return false;
                    }
                    if frames.written < told + FRAMES_TOLD {
                        return true;
                    }
                    told = frames.written;
                    let done = f64::from(frames.written) / f64::from(frames_of(plan.seconds));
                    on_progress(STEPS_PART + FRAMES_PART * done.min(1.0))
                }
            },
            call,
        )
    });
    let finished = match (made, unwritten) {
        (_, Some(why)) => Err(LocalError::Failed(format!(
            "the video's frames were not written: {why}"
        ))),
        (Ok(Some(made)), None) => frames
            .finish()
            .map(|()| Some(made))
            .map_err(|why| LocalError::Failed(format!("the video's file was not written: {why}"))),
        (other, None) => other,
    };
    if !matches!(finished, Ok(Some(_))) {
        drop(frames);
        remove(path);
    }
    finished
}

/// `path` removed if it is there.
fn remove(path: &Path) {
    if let Err(error) = std::fs::remove_file(path) {
        if error.kind() != std::io::ErrorKind::NotFound {
            tracing::warn!("the video file {} was not removed: {error}", path.display());
        }
    }
}

type Parameters = BTreeMap<String, Value>;

pub(crate) fn register(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    rust_service!(map, check_video)?;
    rust_service!(map, make_video_file)?;
    rust_service!(map, get_video_model)?;
    // the media helper is moqui-host's, which these tests do not have
    #[cfg(test)]
    map.insert("moqui_host::media::services::get_media_status", tests::media_is_there);
    Ok(())
}

fn text(parameters: &Parameters, name: &str) -> String {
    parameters
        .get(name)
        .filter(|value| !is_empty(value))
        .map(to_plain_string)
        .unwrap_or_default()
}

fn whole(number: u32) -> Value {
    Value::I64(i64::from(number))
}

fn factory() -> Result<Arc<ExecutionContextFactory>, Error> {
    ExecutionContext::with_current(|ec| Arc::clone(ec.factory()))
        .ok_or_else(|| Error::new("making a video needs an execution context"))
}

/// `check#Video`: whether the current user may have the video asked for, and its size and length with what was left out.
fn check_video(parameters: &Parameters, _facade: &EntityFacade) -> Result<Parameters, Error> {
    let factory = factory()?;
    let checked = Asked::read(parameters).and_then(|asked| admit(&factory, &asked, true));
    Ok(match checked {
        Ok((_, target, plan)) => BTreeMap::from([
            ("width".to_string(), whole(plan.width)),
            ("height".to_string(), whole(plan.height)),
            ("seconds".to_string(), whole(plan.seconds)),
            ("modelName".to_string(), Value::string(&target.model.name)),
        ]),
        Err(error) => imagine::refusal(&error),
    })
}

/// `get#VideoModel`: whether a video can be made now, by whom, and of what sizes and length.
fn get_video_model(_parameters: &Parameters, _facade: &EntityFacade) -> Result<Parameters, Error> {
    let factory = factory()?;
    let found = crate::speech::target(&factory, FEATURE).and_then(|target| Ok((limits_of(&target)?, target)));
    Ok(match found {
        Ok((limits, target)) => {
            let size = |(width, height): (u32, u32)| {
                let map = [("width", whole(width)), ("height", whole(height))];
                Value::Map(map.into_iter().map(|(name, value)| (name.to_string(), value)).collect())
            };
            BTreeMap::from([
                ("available".to_string(), Value::Bool(true)),
                (
                    "providerLabel".to_string(),
                    Value::string(crate::speech::provider_of(&target).label),
                ),
                ("maxSeconds".to_string(), whole(longest(limits))),
                ("sizeList".to_string(), Value::List(sizes(limits).map(size).collect())),
            ])
        }
        Err(error) => {
            let mut out = imagine::refusal(&error);
            out.insert("available".to_string(), Value::Bool(false));
            out
        }
    })
}

/// The caller's word on how far the work is: `progressService` called with `progressParameters` and `fraction`, whose
/// `cancel` true stops the model. One that fails is logged, and the work goes on.
struct Progress {
    service: String,
    parameters: BTreeMap<String, Value>,
}

impl Progress {
    fn read(parameters: &Parameters) -> Progress {
        Progress {
            service: text(parameters, "progressService"),
            parameters: match parameters.get("progressParameters") {
                Some(Value::Map(map)) => map.iter().map(|(name, value)| (name.clone(), value.clone())).collect(),
                _ => BTreeMap::new(),
            },
        }
    }

    fn tell(&self, fraction: f64) -> bool {
        if self.service.is_empty() {
            return true;
        }
        let mut told = self.parameters.clone();
        told.insert("fraction".to_string(), Value::F64(fraction));
        let options = CallOptions {
            disable_authz: true,
            ..CallOptions::default()
        };
        match sync_apart(&self.service, told, &options) {
            Ok(answer) => !matches!(answer.get("cancel"), Some(Value::Bool(true))),
            Err(error) => {
                tracing::warn!("a video's progress was not told to {}: {error}", self.service);
                true
            }
        }
    }
}

/// The file `location` names, its directory made.
fn file_of(factory: &ExecutionContextFactory, location: &str) -> Result<PathBuf, SpeechError> {
    let failed = |why: String| SpeechError::new("failed", format!("the video was not made: {why}"));
    let reference = factory
        .resource()
        .get(location)
        .map_err(|error| failed(error.to_string()))?;
    let path = reference
        .file_path()
        .ok_or_else(|| failed("its outputLocation is not a file of this server".to_string()))?;
    if let Some(directory) = path.parent() {
        std::fs::create_dir_all(directory).map_err(|error| failed(error.to_string()))?;
    }
    Ok(path.to_path_buf())
}

/// `make#VideoFile`: the video asked for, for the current user, as a Motion JPEG AVI at `outputLocation`.
fn make_video_file(parameters: &Parameters, _facade: &EntityFacade) -> Result<Parameters, Error> {
    let factory = factory()?;
    if !ExecutionContext::with_current(ExecutionContext::authz_disabled).unwrap_or(false) {
        return Ok(imagine::refusal(&SpeechError::new(
            "refused",
            "an output location is taken only from a caller with authorization disabled",
        )));
    }
    let made = Asked::read(parameters).and_then(|asked| video_file(&factory, &asked, parameters));
    Ok(match made {
        Ok(out) => out,
        Err(error) => imagine::refusal(&error),
    })
}

fn video_file(
    factory: &ExecutionContextFactory,
    asked: &Asked,
    parameters: &Parameters,
) -> Result<Parameters, SpeechError> {
    let (facade, target, plan) = admit(factory, asked, false)?;
    let path = file_of(factory, &text(parameters, "outputLocation"))?;
    let progress = Progress::read(parameters);
    let llm = crate::facade(factory);
    let mut record = CallRecord::new(CallSource::Api, &target);
    record.user_id = Some(asked.user_id.clone());
    record.client_id =
        Some(text(parameters, "purpose").chars().take(60).collect()).filter(|name: &String| !name.is_empty());
    if llm.conf().content_log.enabled {
        let body = json!({"model": target.model.name, "prompt": asked.prompt, "size": format!("{}x{}", plan.width, plan.height),
            "seconds": plan.seconds, "seed": plan.seed});
        record.request_json = Some(body.to_string());
    }
    let started = Instant::now();
    let opened = Opened::default();
    // how much of the model's work was done, for the use of one that did not finish
    let mut done = 0.0;
    let answered = crate::provider::outside_transaction(Some(&facade), &target.model.id, |ends| {
        let limit = Instant::now() + MAX_TIMEOUT;
        let call = Call::new(Some(ends.map_or(limit, |ends| ends.min(limit))), None).noting(&opened);
        let mut on_progress = |fraction: f64| {
            done = (fraction / STEPS_PART).min(1.0);
            progress.tell(fraction)
        };
        make(&target, &asked.prompt, plan, &path, &mut on_progress, &call).map_err(|error| error.to_provider())
    })
    .map_err(|error| SpeechError::new("refused", error.message()))?;
    record.opened(&opened);
    record.duration_ms = i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX);
    let whole_use = video_tokens(plan.width, plan.height, frames_of(plan.seconds));
    let usage = |input: u64, output: u64| Usage {
        input,
        output,
        ..Usage::default()
    };
    let words = (asked.prompt.chars().count() as u64).div_ceil(4).max(1);
    let unfinished = usage(words, (whole_use as f64 * done) as u64);
    let used = answered
        .as_ref()
        .map(|made| made.as_ref().map(|made| (usage(made.tokens, whole_use), true)));
    imagine::settle(&mut record, used, (done > 0.0).then_some(unfinished));
    // the built-in engine runs on this server's own hardware: no price, whatever a row says
    let prices = crate::conf::Prices::default();
    if let Err(error) = quietly(|| crate::usage::record_call(&facade, &llm.conf().content_log, &prices, &record)) {
        tracing::error!("the video call of {} was not recorded: {error}", asked.user_id);
    }
    let made = answered.map_err(|error| imagine::error_of(THING, &error))?;
    let Some(made) = made else {
        return Ok(imagine::refusal(&SpeechError::new(
            "canceled",
            "the video was not made: it was canceled",
        )));
    };
    Ok(BTreeMap::from([
        ("width".to_string(), whole(made.width)),
        ("height".to_string(), whole(made.height)),
        ("frames".to_string(), whole(made.frames)),
        ("seed".to_string(), made.seed.map_or(Value::Null, whole)),
        ("steps".to_string(), made.steps.map_or(Value::Null, whole)),
        ("modelName".to_string(), Value::string(&target.model.name)),
        ("truncated".to_string(), Value::Bool(made.truncated)),
    ]))
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
