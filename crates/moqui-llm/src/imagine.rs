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

//! Making images (plans/archive/Image-Generation.md; docs/ai/Built-In-Models.md, "Making images"): an image from a prompt, or an
//! edit of the images given with it, by the model bound to the `image` feature, on the built-in engine
//! ([`crate::local::LocalEngine::generate_image`]) or on an OpenAI-compatible endpoint (`POST
//! <endpoint>/v1/images/generations`, `/v1/images/edits`).
//!
//! - [`make_with`] asks one model, telling a callback each step, which can stop it: the gateway's `/images/generations`
//!   and `/images/edits`, and [`imagine`], share it.
//! - [`imagine`] is the server's call (`generate#Image`, `ec.llm.generateImage`, the agents' `make_image` tool): the
//!   binding resolved, the prompt and size checked, the user's permission ([`PERMISSION`]) and `api` quota checked,
//!   refused to an external user and with a transaction open unless the caller opts in, and the call kept as an
//!   `LlmCall`, whose output is the image's tokens ([`moqui_ml_api::making::image_tokens`]). An image to edit is drawn
//!   again first ([`redrawn`]), so what a photo's file says of where it was taken goes to no model.
//!
//! Every image leaves here as a PNG that says a model made it ([`moqui_ml_api::making::png`]). Nothing here judges a
//! prompt or an image: there is no content filter, which the documents say.

use std::collections::BTreeMap;
use std::sync::mpsc::SyncSender;
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;
use moqui_core::llm_hooks::{RustServiceFn, SpeechError};
use moqui_core::rust_service;
use moqui_core::service::model_image::{self, Pixels, RenderError};
use moqui_core::web::made::{self, send_chunk, Chunk, Full, MadeSource, Places};
use moqui_lib::error::Error;
use moqui_lib::object::{is_empty, to_plain_string, Value};
use moqui_ml_api::making::{self, image_tokens, Making, Mark};
use serde_json::{json, Value as Json};

use crate::local::{Call, ImageOptions};
use crate::provider::{pump, CancelToken, ErrorClass, ProviderError};
use crate::registry::Target;
use crate::run::{self, quietly};
use crate::usage::{CallRecord, CallSource, Usage};

/// The feature an image model is bound to.
pub const FEATURE: &str = "image";
/// The feature of a model that changes the images it is given: [`FEATURE`]'s when nothing is bound to it.
pub const EDIT_FEATURE: &str = "image-edit";
/// The permission a user needs, wherever they ask from.
pub const PERMISSION: &str = "ImageGenerate";
/// How long a call may take when the caller sets no limit: a GPU makes an image in seconds, a CPU in many minutes.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// The longest a caller may set.
pub const MAX_TIMEOUT: Duration = Duration::from_secs(30 * 60);

const THING: &str = "the image";

/// The most pixels of an endpoint's image: four times what may be asked for, as some give a larger one than asked.
const MAX_ANSWERED_PIXELS: u64 = 4 * making::MAX_PIXELS;
/// The most tokens an endpoint is believed when it says what one image used; past it they are counted here.
const MOST_TOLD: u64 = 1_000_000;

/// An image made.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Made {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// The seed that makes it again on the same model and device, when the model told it.
    pub seed: Option<u32>,
    pub steps: Option<u32>,
    pub usage: Usage,
    /// The usage is counted here, not by an endpoint.
    pub estimated: bool,
    /// The prompt was longer than the model reads, and its end was left out.
    pub truncated: bool,
}

/// The steps done and their number; false stops the model.
pub type OnStep<'a> = &'a mut dyn FnMut(u32, u32) -> bool;

fn refused(message: impl Into<String>) -> ProviderError {
    let mut error = ProviderError::new(ErrorClass::BadRequest, message.into());
    error.code = Some("invalid".to_string());
    error
}

fn failed(message: impl Into<String>) -> ProviderError {
    ProviderError::new(ErrorClass::Server, message.into())
}

/// An image of `making` by the model of `target`; `None` when `on_step` stopped it, or `call`'s cancel token an
/// endpoint. An endpoint tells no steps. This checks no permission and no quota and keeps no `LlmCall`: [`imagine`]
/// does, and so does the gateway for its caller.
///
/// # Errors
///
/// The code `invalid` for what [`Making::check`] refuses, else the engine's or the endpoint's error.
pub fn make_with(
    target: &Target,
    making: &Making<'_>,
    on_step: OnStep<'_>,
    call: &Call<'_>,
) -> Result<Option<Made>, ProviderError> {
    making.check().map_err(refused)?;
    if crate::local::is_local(target) {
        make_local(target, making, on_step, call)
    } else {
        make_at_endpoint(target, making, call)
    }
}

fn make_local(
    target: &Target,
    making: &Making<'_>,
    on_step: OnStep<'_>,
    call: &Call<'_>,
) -> Result<Option<Made>, ProviderError> {
    let options = ImageOptions {
        width: making.width,
        height: making.height,
        steps: None,
        seed: making.seed,
        images: making.images.to_vec(),
    };
    let made = crate::local::engine_for(&target.model)
        .and_then(|engine| {
            crate::local::in_line(&target.model.name, call, || {
                engine.generate_image(&target.model, making.prompt, &options, on_step, call)
            })
        })
        .map_err(|error| error.to_provider())?;
    let Some(made) = made else {
        return Ok(None);
    };
    let mark = Mark {
        model: &target.model.name,
        seed: made.seed,
    };
    Ok(Some(Made {
        png: making::png(&made.rgb, made.width, made.height, &mark).map_err(failed)?,
        width: made.width,
        height: made.height,
        seed: made.seed,
        steps: made.steps,
        usage: Usage {
            input: made.tokens,
            output: image_tokens(made.width, made.height),
            ..Usage::default()
        },
        estimated: true,
        truncated: made.truncated,
    }))
}

/// The body of an endpoint's `/v1/images/generations`. A seed is sent only when the model's `api-config` says
/// `send_seed` true (OpenAI's API has none), and `response_format` when it says `send_response_format` true: the models
/// that answer a URL by default need it, and the others refuse it.
pub(crate) fn request_body(target: &Target, making: &Making<'_>) -> Json {
    let says = |key: &str| {
        let config = target.model.api_config.as_ref();
        config.and_then(|config| config.get(key)).and_then(Json::as_bool) == Some(true)
    };
    let mut body = json!({"model": target.model.name, "prompt": making.prompt, "n": 1});
    if making.width.is_some() || making.height.is_some() {
        let (width, height) = making.sides();
        body["size"] = json!(format!("{width}x{height}"));
    }
    if let Some(seed) = making.seed.filter(|_| says("send_seed")) {
        body["seed"] = json!(seed);
    }
    if says("send_response_format") {
        body["response_format"] = json!("b64_json");
    }
    body
}

/// [`request_body`] as it is logged: the images to edit by their type and size.
pub(crate) fn logged_body(target: &Target, making: &Making<'_>) -> Json {
    let mut body = request_body(target, making);
    if !making.images.is_empty() {
        let image = |bytes: &Vec<u8>| json!({"type": making::image_type(bytes), "bytes": bytes.len()});
        body["images"] = making.images.iter().map(image).collect();
    }
    body
}

/// The form of an endpoint's `/v1/images/edits`: [`request_body`]'s fields and the images, as `image`, or `image[]` when
/// there are more than one, as OpenAI has them.
fn edit_form(target: &Target, making: &Making<'_>) -> (String, Vec<u8>) {
    let body = request_body(target, making);
    let fields: Vec<(&str, String)> = body
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, value)| {
            let text = value.as_str().map_or_else(|| value.to_string(), str::to_string);
            (name.as_str(), text)
        })
        .collect();
    let types: Vec<&str> = making
        .images
        .iter()
        .map(|bytes| making::image_type(bytes).unwrap_or("application/octet-stream"))
        .collect();
    let names: Vec<String> = types
        .iter()
        .enumerate()
        .map(|(at, media_type)| format!("image{}.{}", at + 1, media_type.rsplit('/').next().unwrap_or("bin")))
        .collect();
    let files: Vec<crate::embed::FormFile<'_>> = making
        .images
        .iter()
        .enumerate()
        .map(|(at, bytes)| crate::embed::FormFile {
            field: if making.images.len() > 1 { "image[]" } else { "image" },
            name: &names[at],
            media_type: types[at],
            bytes,
        })
        .collect();
    crate::embed::multipart_form(&fields, &files)
}

fn make_at_endpoint(target: &Target, making: &Making<'_>, call: &Call<'_>) -> Result<Option<Made>, ProviderError> {
    crate::provider::check_address(target).map_err(failed)?;
    let now = Instant::now();
    let deadline = call.deadline.unwrap_or(now + DEFAULT_TIMEOUT);
    let mut limits = pump::Limits::new(deadline.saturating_duration_since(now), Some(deadline));
    if let Some(opened) = call.opened {
        limits = limits.telling(&opened.sent);
    }
    let none = CancelToken::default();
    let (cancel, max) = (call.cancel.unwrap_or(&none), crate::provider::MAX_JSON_BODY);
    let url = |api: &str| crate::embed::api_url(&target.endpoint, api);
    let posted = if making.images.is_empty() {
        let body = request_body(target, making);
        crate::embed::post(target, &url("images/generations"), &body, &limits, cancel, max)
    } else {
        let (content_type, body) = edit_form(target, making);
        crate::embed::post_body(target, &url("images/edits"), body, &content_type, &limits, cancel, max)
    }?;
    let Some(posted) = posted else {
        return Ok(None);
    };
    if !(200..300).contains(&posted.status) {
        let mut error = crate::provider::classify::classify_http(posted.status, &posted.headers, &posted.body);
        error.status = Some(posted.status);
        return Err(error);
    }
    if posted.body.len() >= crate::provider::MAX_JSON_BODY {
        return Err(failed("the model server's answer is larger than this server reads"));
    }
    let answer: Json = serde_json::from_str(&posted.body)
        .map_err(|problem| failed(format!("the model server's answer is not JSON: {problem}")))?;
    read_answer(target, making, &answer).map(Some)
}

/// The image of an endpoint's answer, written again as a PNG with this server's mark: what the endpoint put in the file
/// beside the pixels is left out.
fn read_answer(target: &Target, making: &Making<'_>, answer: &Json) -> Result<Made, ProviderError> {
    let first = &answer["data"][0];
    let Some(encoded) = first["b64_json"].as_str() else {
        return Err(failed(if first["url"].is_string() {
            "the model server answered a URL, not the image: set send_response_format to true in the model's api-config"
        } else {
            "the model server's answer has no image"
        }));
    };
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded.trim())
        .map_err(|_| failed("the model server's image is not base64"))?;
    let pixels = model_image::size_of(&bytes).map(|(width, height)| u64::from(width) * u64::from(height));
    if let Some(pixels) = pixels.filter(|pixels| *pixels > MAX_ANSWERED_PIXELS) {
        return Err(failed(format!(
            "the model server's image has {pixels} pixels, more than the {MAX_ANSWERED_PIXELS} taken"
        )));
    }
    let Pixels { rgb, width, height } =
        model_image::pixels(&bytes).map_err(|why| failed(format!("the model server's image was not read: {why}")))?;
    let seed = first["seed"]
        .as_u64()
        .and_then(|seed| u32::try_from(seed).ok())
        .or_else(|| request_body(target, making)["seed"].as_u64().and(making.seed));
    let told = |name: &str| answer["usage"][name].as_u64().filter(|tokens| *tokens <= MOST_TOLD);
    let counted = told("output_tokens").filter(|tokens| *tokens > 0);
    let mark = Mark {
        model: &target.model.name,
        seed,
    };
    Ok(Made {
        png: making::png(&rgb, width, height, &mark).map_err(failed)?,
        width,
        height,
        seed,
        steps: None,
        usage: Usage {
            input: told("input_tokens").unwrap_or_else(|| input_tokens(making)),
            output: counted.unwrap_or_else(|| image_tokens(width, height)),
            ..Usage::default()
        },
        estimated: counted.is_none(),
        truncated: false,
    })
}

/// The tokens a model reads: the prompt's, estimated, and those of the images to edit.
fn input_tokens(making: &Making<'_>) -> u64 {
    (making.prompt.chars().count() as u64).div_ceil(4).max(1) + tokens_of_images(making.images)
}

/// The tokens images to edit count as: one for 16 by 16 pixels, of at most 1024 by 1024 of them, which is what a model
/// here reads one as.
pub(crate) fn tokens_of_images(images: &[Vec<u8>]) -> u64 {
    let most = image_tokens(making::DEFAULT_SIDE, making::DEFAULT_SIDE);
    let tokens = |bytes: &Vec<u8>| {
        let (width, height) = model_image::size_of(bytes)?;
        Some(image_tokens(width, height).min(most))
    };
    images.iter().map(|bytes| tokens(bytes).unwrap_or(most)).sum()
}

/// What an image that was not finished used, by the steps it came to ([`Steps`]): the prompt, and that share of the
/// image's tokens, so that one stopped at its last step is not free.
pub(crate) fn unfinished(making: &Making<'_>, done: Steps) -> Usage {
    let (width, height) = making.sides();
    let (step, steps) = (u64::from(done.step), u64::from(done.steps.max(1)));
    Usage {
        input: input_tokens(making),
        output: image_tokens(width, height) * step.min(steps) / steps,
        ..Usage::default()
    }
}

/// The last step a model told, of how many.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Steps {
    pub step: u32,
    pub steps: u32,
}

/// What to make for [`imagine`], and for whom.
#[derive(Clone, Copy, Debug, Default)]
pub struct Ask<'a> {
    pub making: Making<'a>,
    /// The user the call is for and counts against. Without one it is refused.
    pub user_id: &'a str,
    /// What asked, kept on the `LlmCall` row as its client.
    pub purpose: &'a str,
    /// `None` is [`DEFAULT_TIMEOUT`]; at most [`MAX_TIMEOUT`].
    pub timeout: Option<Duration>,
    /// Make the call with a transaction open on this thread, suspended meanwhile (else refused).
    pub allow_in_transaction: bool,
    /// The endpoint whose conversation the prompt's words are of (`run::wall::kept_to`): that one or a local one makes
    /// the image, or none does.
    pub kept_to: Option<&'a str>,
    pub cancel: Option<&'a CancelToken>,
}

/// An image made for a user, and by whom.
#[derive(Clone, Debug)]
pub struct Imagined {
    pub made: Made,
    /// The model's name.
    pub model: String,
    pub label: String,
    pub local: bool,
}

/// A step of work that reaches entities, run where the caller needs it to run (a script engine lends itself for it).
pub(crate) type Lend<'a> = &'a mut dyn FnMut(&mut dyn FnMut());

/// The error of a call for `thing` ("the image"), in words its user may read.
pub(crate) fn error_of(thing: &str, error: &ProviderError) -> SpeechError {
    // an endpoint's own words may name what a user is not to know, and its code is not this server's: the call's row
    // has them
    if let Some(status) = error.status {
        let code = if error.class == ErrorClass::Timeout {
            "timeout"
        } else {
            "failed"
        };
        return SpeechError::new(
            code,
            format!("{thing} was not made: the model's server answered {status}"),
        );
    }
    let code = match (error.code.as_deref(), error.class) {
        (Some("notBuiltIn"), _) => "notBuiltIn",
        (Some("notDownloaded" | "notConfigured"), _) => "notConfigured",
        (Some("invalid"), _) => "invalid",
        (_, ErrorClass::Timeout) => "timeout",
        _ => "failed",
    };
    SpeechError::new(code, format!("{thing} was not made: {}", error.message))
}

/// Who asks a model to make something, for [`admit_user`].
pub(crate) struct Asker<'a> {
    /// What is asked for, as a refusal names it: "the image".
    pub thing: &'a str,
    pub feature: &'a str,
    pub permission: &'a str,
    pub user_id: &'a str,
    pub kept_to: Option<&'a str>,
    pub allow_in_transaction: bool,
}

/// The model bound to the asker's feature, once the user may use it: there is one, the models are not refused to them and they have
/// the permission, their words may go to that model, no transaction is in the way, and their quota has room.
pub(crate) fn admit_user(
    factory: &ExecutionContextFactory,
    asker: &Asker<'_>,
) -> Result<(EntityFacade, Target), SpeechError> {
    let thing = asker.thing;
    let refuse = |why: &str| Err(SpeechError::new("refused", format!("{thing} was not made: {why}")));
    if asker.user_id.is_empty() {
        return refuse("it is made for a user, and there is none");
    }
    if moqui_core::user::models_refused(asker.user_id, moqui_core::user::ModelUse::Picture)
        || !moqui_core::user::user_has_permission(asker.user_id, asker.permission).unwrap_or(false)
    {
        return refuse(&format!(
            "this user may not ask for it (the permission {})",
            asker.permission
        ));
    }
    let target = crate::speech::target(factory, asker.feature)?;
    let facade = run::facade_of(factory).map_err(|error| SpeechError::new("notConfigured", error.message()))?;
    // the caller's own word, and that of the agent run a service or a script works for
    let kept = quietly(|| run::wall::kept_by_origin(&facade)).map_err(|error| {
        tracing::error!("where a prompt may go could not be read: {error}");
        SpeechError::new(
            "refused",
            format!("{thing} was not made: where its prompt may go is not known"),
        )
    })?;
    if !run::wall::may_read(asker.kept_to, &target) || !run::wall::may_read(kept.as_deref(), &target) {
        return refuse("the conversation has words that may not go to the model's endpoint");
    }
    if let Some(refusal) = crate::provider::transaction_refusal(&target.model.id, asker.allow_in_transaction) {
        return Err(SpeechError::new("refused", refusal));
    }
    if let Some(reason) = crate::speech::quota_exceeded(factory, asker.user_id)? {
        return Err(SpeechError::new("quota", format!("{thing} was not made: {reason}")));
    }
    Ok((facade, target))
}

/// The model an image of `ask` would be made by, with everything about the user and the prompt checked.
fn admit(factory: &ExecutionContextFactory, ask: &Ask<'_>) -> Result<(EntityFacade, Target), SpeechError> {
    // the images to edit are read later, each made a file that a model takes
    let words = Making {
        images: &[],
        ..ask.making
    };
    let checked = words.check().and_then(|()| {
        if ask.making.images.len() > making::MAX_IMAGES {
            return Err(format!("at most {} images are edited together", making::MAX_IMAGES));
        }
        Ok(())
    });
    checked.map_err(|why| SpeechError::new("invalid", why))?;
    let asker = Asker {
        thing: THING,
        feature: if ask.making.images.is_empty() {
            FEATURE
        } else {
            EDIT_FEATURE
        },
        permission: PERMISSION,
        user_id: ask.user_id,
        kept_to: ask.kept_to,
        allow_in_transaction: ask.allow_in_transaction,
    };
    admit_user(factory, &asker)
}

/// How a call ended, on its row: `answered` has what was used and whether that is counted here, `None` for one that was
/// stopped, and `unfinished` what the model used by then when it had begun.
pub(crate) fn settle(
    record: &mut CallRecord,
    answered: Result<Option<(Usage, bool)>, &ProviderError>,
    unfinished: Option<Usage>,
) {
    match answered {
        Ok(used) => {
            record.http_status = Some(200);
            record.finish = Some(if used.is_some() { "stop" } else { "canceled" }.to_string());
            // one that was stopped used the model too
            (record.usage, record.usage_estimated) = used.unwrap_or((unfinished.unwrap_or_default(), true));
        }
        Err(error) => {
            record.http_status = error.status;
            record.finish = Some("error".to_string());
            record.error_class = Some(error.class.as_str().to_string());
            record.error_text = Some(error.message.chars().take(500).collect());
            if let Some(usage) = unfinished {
                record.usage = usage;
                record.usage_estimated = true;
            }
        }
    }
}

/// The images to edit, each drawn again upright and at most [`making::MAX_SIDE`] on a side: any kind this server reads
/// becomes one that a model takes, and nothing but the picture goes to it.
fn redrawn(images: &[Vec<u8>]) -> Result<Vec<Vec<u8>>, SpeechError> {
    let draw = |(at, bytes): (usize, &Vec<u8>)| {
        let drawn = model_image::render(bytes, making::MAX_SIDE);
        drawn.map(|image| image.bytes).map_err(|error| {
            let code = if matches!(error, RenderError::Busy(_)) {
                "failed"
            } else {
                "invalid"
            };
            SpeechError::new(code, format!("image {} to edit was not read: {error}", at + 1))
        })
    };
    images.iter().enumerate().map(draw).collect()
}

/// One image for the server, `on_step` told each step; `None` when it stopped the model.
///
/// # Errors
///
/// A [`SpeechError`], with its codes: `invalid`, `refused` (no permission, an external user, no user, a transaction
/// open), `notConfigured`, `notBuiltIn`, `quota`, `timeout` or `failed`.
pub fn imagine(
    factory: &ExecutionContextFactory,
    ask: &Ask<'_>,
    on_step: OnStep<'_>,
) -> Result<Option<Imagined>, SpeechError> {
    imagine_lent(factory, ask, on_step, &mut |step| step())
}

/// [`imagine`], its work on entities (before the model runs, and after) done in `lend`.
pub(crate) fn imagine_lent(
    factory: &ExecutionContextFactory,
    ask: &Ask<'_>,
    on_step: OnStep<'_>,
    lend: Lend<'_>,
) -> Result<Option<Imagined>, SpeechError> {
    let mut admitted = None;
    lend(&mut || admitted = Some(admit(factory, ask)));
    let (facade, target) =
        admitted.unwrap_or_else(|| Err(SpeechError::new("failed", "the image was not made: the script ended")))?;
    let drawn = redrawn(ask.making.images)?;
    let making = Making {
        images: &drawn,
        ..ask.making
    };
    making.check().map_err(|why| SpeechError::new("invalid", why))?;
    let llm = crate::facade(factory);
    let mut record = CallRecord::new(CallSource::Api, &target);
    record.user_id = Some(ask.user_id.to_string());
    record.client_id = Some(ask.purpose.chars().take(60).collect()).filter(|purpose: &String| !purpose.is_empty());
    if llm.conf().content_log.enabled {
        record.request_json = Some(logged_body(&target, &making).to_string());
    }
    let timeout = ask.timeout.unwrap_or(DEFAULT_TIMEOUT).min(MAX_TIMEOUT);
    let started = Instant::now();
    let opened = crate::local::Opened::default();
    let mut done = Steps::default();
    let mut on_step = |step: u32, steps: u32| {
        done = Steps { step, steps };
        on_step(step, steps)
    };
    let mut answered = crate::provider::outside_transaction(Some(&facade), &target.model.id, |ends| {
        let limit = Instant::now() + timeout;
        let call = Call::new(Some(ends.map_or(limit, |ends| ends.min(limit))), ask.cancel).noting(&opened);
        make_with(&target, &making, &mut on_step, &call)
    })
    .map_err(|error| SpeechError::new("refused", error.message()))?;
    if answered.is_err() && ask.cancel.is_some_and(CancelToken::is_canceled) {
        answered = Ok(None);
    }
    record.opened(&opened);
    record.duration_ms = i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX);
    let used = answered
        .as_ref()
        .map(|made| made.as_ref().map(|made| (made.usage, made.estimated)));
    let begun = done.step > 0 || matches!(answered, Ok(None));
    settle(&mut record, used, begun.then(|| unfinished(&making, done)));
    // the built-in engine runs on this server's own hardware: no price, whatever a row says
    let local = crate::local::is_local(&target);
    let prices = if local {
        crate::conf::Prices::default()
    } else {
        target.model.prices.clone()
    };
    lend(&mut || {
        if let Err(error) = quietly(|| crate::usage::record_call(&facade, &llm.conf().content_log, &prices, &record)) {
            tracing::error!("the image call for {} was not recorded: {error}", ask.purpose);
        }
    });
    let made = answered.map_err(|error| error_of(THING, &error))?;
    let provider = crate::speech::provider_of(&target);
    Ok(made.map(|made| Imagined {
        made,
        model: target.model.name.clone(),
        label: provider.label,
        local: provider.local,
    }))
}

type Parameters = BTreeMap<String, Value>;

pub(crate) fn register(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    rust_service!(map, generate_image)?;
    rust_service!(map, stream_image)?;
    rust_service!(map, get_image_provider)?;
    Ok(())
}

fn text<'a>(parameters: &'a Parameters, name: &str) -> Option<std::borrow::Cow<'a, str>> {
    match parameters.get(name)? {
        Value::String(text) => Some(std::borrow::Cow::Borrowed(text.as_str())),
        value => Some(std::borrow::Cow::Owned(to_plain_string(value))),
    }
    .filter(|text| !text.trim().is_empty())
}

/// A whole number from 0 of `parameters`, `None` when it is not given.
pub(crate) fn number(parameters: &Parameters, name: &str) -> Result<Option<u32>, SpeechError> {
    match parameters.get(name).filter(|value| !is_empty(value)) {
        None => Ok(None),
        Some(value) => to_plain_string(value)
            .trim()
            .parse()
            .map(Some)
            .map_err(|_| SpeechError::new("invalid", format!("{name} is not a whole number from 0 to 4294967295"))),
    }
}

pub(crate) fn refusal(error: &SpeechError) -> Parameters {
    BTreeMap::from([
        ("reasonCode".to_string(), Value::string(error.code)),
        ("errorText".to_string(), Value::string(&error.message)),
    ])
}

fn factory() -> Result<Arc<ExecutionContextFactory>, Error> {
    ExecutionContext::with_current(|ec| Arc::clone(ec.factory()))
        .ok_or_else(|| Error::new("making an image needs an execution context"))
}

/// What an image made is to a service's caller or a script.
pub(crate) fn values(imagined: Imagined) -> Vec<(&'static str, Value)> {
    let whole = |number: u32| Value::I64(i64::from(number));
    let made = imagined.made;
    vec![
        ("image", Value::Bytes(made.png)),
        ("mediaType", Value::string("image/png")),
        ("width", whole(made.width)),
        ("height", whole(made.height)),
        ("seed", made.seed.map_or(Value::Null, whole)),
        ("steps", made.steps.map_or(Value::Null, whole)),
        ("modelName", Value::string(imagined.model)),
        ("providerLabel", Value::string(imagined.label)),
        ("local", Value::Bool(imagined.local)),
        ("truncated", Value::Bool(made.truncated)),
    ]
}

/// The parameters `generate#Image` and `stream#Image` share, as owned text.
struct Asked {
    prompt: String,
    width: Option<u32>,
    height: Option<u32>,
    seed: Option<u32>,
    user_id: String,
    purpose: String,
    timeout: Option<Duration>,
    allow_in_transaction: bool,
    images: Vec<Vec<u8>>,
}

/// The images to edit of `value`, a service's `imageList` or a script's: a list of files' bytes, or one alone.
pub(crate) fn images_of(value: Option<&Value>) -> Result<Vec<Vec<u8>>, SpeechError> {
    let invalid = |why: String| SpeechError::new("invalid", why);
    let given: &[Value] = match value {
        Some(Value::List(list)) => list,
        Some(value) if !is_empty(value) => std::slice::from_ref(value),
        _ => &[],
    };
    if given.len() > making::MAX_IMAGES {
        let why = format!("at most {} images are edited together", making::MAX_IMAGES);
        return Err(invalid(why));
    }
    let bytes = |value: &Value| match value {
        Value::Bytes(bytes) => Ok(bytes.clone()),
        _ => Err(invalid("an image to edit is not a file's bytes".to_string())),
    };
    // before any is copied
    let length = |value: &Value| match value {
        Value::Bytes(bytes) => bytes.len(),
        _ => 0,
    };
    if given.iter().map(length).sum::<usize>() > making::MAX_IMAGES_BYTES {
        let why = format!("the images are over {} bytes together", making::MAX_IMAGES_BYTES);
        return Err(invalid(why));
    }
    given.iter().map(bytes).collect()
}

impl Asked {
    fn read(parameters: &Parameters, purpose: &str) -> Result<Asked, SpeechError> {
        let user_id = moqui_core::user::session::current_user_id()
            .map_err(|error| SpeechError::new("failed", error.to_string()))?
            .unwrap_or_default();
        Ok(Asked {
            prompt: text(parameters, "prompt").unwrap_or_default().trim().to_string(),
            width: number(parameters, "width")?,
            height: number(parameters, "height")?,
            seed: number(parameters, "seed")?,
            user_id,
            purpose: text(parameters, "purpose").unwrap_or(purpose.into()).into_owned(),
            timeout: number(parameters, "timeoutSeconds")?
                .filter(|seconds| *seconds > 0)
                .map(|seconds| Duration::from_secs(u64::from(seconds))),
            allow_in_transaction: parameters
                .get("allowInTransaction")
                .is_some_and(|value| to_plain_string(value) == "true"),
            images: images_of(parameters.get("imageList"))?,
        })
    }

    fn ask<'a>(&'a self, cancel: Option<&'a CancelToken>) -> Ask<'a> {
        Ask {
            making: Making {
                prompt: &self.prompt,
                width: self.width,
                height: self.height,
                seed: self.seed,
                images: &self.images,
            },
            user_id: &self.user_id,
            purpose: &self.purpose,
            timeout: self.timeout,
            allow_in_transaction: self.allow_in_transaction,
            kept_to: None,
            cancel,
        }
    }
}

fn stopped() -> SpeechError {
    SpeechError::new("failed", "the image was not made: the call was stopped")
}

/// `generate#Image`: an image of `prompt`, or an edit of `imageList`, for the current user.
fn generate_image(parameters: &Parameters, _facade: &EntityFacade) -> Result<Parameters, Error> {
    let factory = factory()?;
    let answered = Asked::read(parameters, "generate#Image")
        .and_then(|asked| imagine(&factory, &asked.ask(None), &mut |_, _| true))
        .and_then(|imagined| imagined.ok_or_else(stopped));
    Ok(match answered {
        Ok(imagined) => values(imagined)
            .into_iter()
            .map(|(name, value)| (name.to_string(), value))
            .collect(),
        Err(error) => refusal(&error),
    })
}

/// The images streamed at once, process-wide, and of one user.
const MAX_STREAMS: usize = 4;
const MAX_STREAMS_EACH: usize = 2;
static STREAMS: Places = Places::new(MAX_STREAMS, MAX_STREAMS_EACH);
/// The lines held between the model and a slow client.
const STREAM_LINES: usize = 32;
/// How long a stream waits for a client that takes nothing before it stops the model.
const STREAM_STALL: Duration = Duration::from_secs(30);
/// How often a stream that has nothing to say (the model loads) sends an empty line.
const STREAM_IDLE: Duration = Duration::from_secs(10);

/// `stream#Image`: for a screen transition (`default-response type="none"`), `generate#Image` as the response: a JSON
/// object a line, `step` and `steps` for each step done, then the image (`image` in base64, with the other outputs of
/// `generate#Image`), or `reasonCode` and `errorText`. A client that goes away stops the call, waiting or at its next
/// step. It is for a person's page: an agent's run uses `generate#Image`, as the thread this works on does not carry
/// what the run is held to.
fn stream_image(parameters: &Parameters, _facade: &EntityFacade) -> Result<Parameters, Error> {
    let factory = factory()?;
    if moqui_core::web::current_request().is_none() {
        return Ok(refusal(&SpeechError::new(
            "invalid",
            "stream#Image answers a web request: call it from a screen transition",
        )));
    }
    let origin = ExecutionContext::with_current(|ec| ec.agent_origin()).flatten();
    if origin.is_some_and(|origin| !origin.agent_id.is_empty()) {
        return Ok(refusal(&SpeechError::new(
            "refused",
            "stream#Image is for a person's page: an agent calls generate#Image",
        )));
    }
    let gone = CancelToken::new();
    let (sender, receiver) = std::sync::mpsc::sync_channel::<Chunk<String>>(STREAM_LINES);
    let started = Asked::read(parameters, "stream#Image").and_then(|asked| {
        let user = moqui_core::user::current_user_id().ok().flatten().unwrap_or_default();
        let place = STREAMS.take(&user).map_err(|full| {
            let said = match full {
                Full::Server => "the server is making as many images as it takes: try again shortly".to_string(),
                Full::User => {
                    format!("you have {MAX_STREAMS_EACH} images being made already: stop one, or wait until it ends")
                }
            };
            SpeechError::new("busy", said)
        })?;
        let (sender, gone) = (sender.clone(), gone.clone());
        std::thread::Builder::new()
            .name("moqui-image-stream".to_string())
            .spawn(move || {
                let _place = place;
                let context = factory.new_context();
                let _entered = context.enter();
                stream_into(&factory, &asked.ask(Some(&gone)), &sender);
            })
            .map(drop)
            .map_err(|error| SpeechError::new("failed", format!("the image's thread did not start: {error}")))
    });
    if let Err(error) = started {
        // the channel has room for it
        let _ = sender.try_send(Ok(line(&refusal_json(&error))));
    }
    drop(sender);
    let source = MadeSource::new("an image", receiver, b"\n".to_vec(), MAX_TIMEOUT + STREAM_STALL)
        .idling(STREAM_IDLE, b"\n")
        .on_end(move || gone.cancel());
    made::send("application/x-ndjson", source);
    Ok(Parameters::new())
}

fn line(json: &Json) -> Vec<u8> {
    let mut line = json.to_string().into_bytes();
    line.push(b'\n');
    line
}

fn refusal_json(error: &SpeechError) -> Json {
    json!({"reasonCode": error.code, "errorText": error.message})
}

/// The lines of `ask`'s image, to `sender`.
fn stream_into(factory: &ExecutionContextFactory, ask: &Ask<'_>, sender: &SyncSender<Chunk<String>>) {
    let send = |json: &Json| send_chunk(sender, Ok(line(json)), STREAM_STALL);
    let last = match imagine(factory, ask, &mut |step, steps| {
        send(&json!({"step": step, "steps": steps}))
    }) {
        Ok(Some(Imagined {
            made,
            model,
            label,
            local,
        })) => json!({
            "image": base64::engine::general_purpose::STANDARD.encode(&made.png), "mediaType": "image/png",
            "width": made.width, "height": made.height, "seed": made.seed, "steps": made.steps,
            "modelName": model, "providerLabel": label, "local": local, "truncated": made.truncated,
        }),
        // the client went away, so no one reads this
        Ok(None) => refusal_json(&stopped()),
        Err(error) => refusal_json(&error),
    };
    send(&last);
}

/// `get#ImageProvider`: whether an image can be made now, and changed, and by whom.
fn get_image_provider(_parameters: &Parameters, _facade: &EntityFacade) -> Result<Parameters, Error> {
    let factory = factory()?;
    let mut out = match crate::speech::target(&factory, FEATURE).and_then(|target| changes(&target).map(|_| target)) {
        Ok(target) => {
            let provider = crate::speech::provider_of(&target);
            BTreeMap::from([
                ("available".to_string(), Value::Bool(true)),
                ("providerLabel".to_string(), Value::string(provider.label)),
                ("local".to_string(), Value::Bool(provider.local)),
            ])
        }
        Err(error) => {
            let mut out = refusal(&error);
            out.insert("available".to_string(), Value::Bool(false));
            out
        }
    };
    let changing = crate::speech::target(&factory, EDIT_FEATURE)
        .and_then(|target| changes(&target).map(|images| (crate::speech::provider_of(&target).label, images)));
    let (label, images) = changing.unwrap_or_default();
    out.insert("maxImages".to_string(), Value::I64(images as i64));
    if images > 0 {
        out.insert("editProviderLabel".to_string(), Value::string(label));
    }
    Ok(out)
}

/// How many images the model of `target` changes together; an endpoint says when it is asked, so the most there may be.
fn changes(target: &Target) -> Result<usize, SpeechError> {
    if !crate::local::is_local(target) {
        return Ok(making::MAX_IMAGES);
    }
    let engine = crate::local::engine_for(&target.model).map_err(|error| error_of(THING, &error.to_provider()))?;
    Ok(engine.edits_at_once(&target.model).min(making::MAX_IMAGES))
}

#[cfg(test)]
#[path = "imagine_tests.rs"]
pub(crate) mod tests;
