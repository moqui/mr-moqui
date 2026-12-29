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

//! `make_image` (docs/ai/Built-In-Models.md, "Making images"): an image from a prompt, or a change to images of the
//! conversation (attached, or made before), by the model bound to the `image` feature, for the user the run works for ([`crate::imagine`]: their permission, their quota, an `LlmCall`), kept with the
//! conversation and shown in the tool's step. A lazy tool: a conversation that makes no image pays nothing for it, and one
//! on a server with no such model is told so when it asks.
//!
//! It writes no record of the instance, so it is a read, and its prompt goes to the model's endpoint, so a worker whose
//! words stay here ([`crate::run::wall::refuse_out`]) does not have it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_ml_api::making::{Making, MAX_IMAGES, MAX_PROMPT_CHARS, MAX_SIDE, MIN_SIDE, SIDE_STEP};
use serde_json::{json, Value as Json};

use super::format::ToolError;
use super::page_picture::{count_in, count_out};
use super::schema::{object, Property};
use super::{AgentTool, Classification, ToolOutcome, ToolResult, ToolSpec};
use crate::images::store::{self, Unread};
use crate::images::ToolImage;
use crate::imagine::{self, Ask};
use crate::prompt::one_line;
use crate::run::context::TurnContext;
use crate::run::{self, quietly, wall};

/// The images one run may make.
const PER_RUN: u32 = 4;
static MADE: Mutex<Option<HashMap<String, u32>>> = Mutex::new(None);

/// The tool.
pub struct MakeImage(ToolSpec);

impl Default for MakeImage {
    fn default() -> Self {
        let sides = format!("{MIN_SIDE} to {MAX_SIDE} in steps of {SIDE_STEP}; 1024 when left out");
        let mut spec = ToolSpec::new(
            "make_image",
            "Make a new image (picture, illustration, photo, drawing) from a description, or change an image of this \
             conversation, with an image model. Only when the user asks for one. The user sees it in this step.",
            object(&[
                Property::required(
                    "prompt",
                    "string",
                    "What it shows, in plain sentences: subject, setting, style, light, and any words to be written in it, \
                     in quotes. For a change to an image: what to change, and what stays",
                ),
                Property::optional(
                    "images",
                    "string",
                    "To change images: their names in this conversation, such as F12, separated by commas; the first is the \
                     one to change, the others show things to put in it",
                ),
                Property::optional("width", "integer", &format!("Pixels, {sides}, or the shape of the image changed")),
                Property::optional("height", "integer", &format!("Pixels, {sides}")),
                Property::optional(
                    "seed",
                    "integer",
                    "That of an earlier image, to change the prompt a little and keep its look",
                ),
            ]),
            Classification::Read,
        );
        spec.lazy = true;
        spec.goes_out = true;
        spec.to_model = true;
        // it runs on its own: one image at a time
        spec.may_pause = true;
        Self(spec)
    }
}

impl AgentTool for MakeImage {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }

    fn title(&self, args: &Json) -> Option<String> {
        super::title::text(args, "prompt").map(|prompt| one_line(prompt, 80))
    }

    fn call(&self, ctx: &mut TurnContext<'_>, args: Json) -> ToolOutcome {
        let whole = |name: &str| match args.get(name).filter(|value| !value.is_null()) {
            None => Ok(None),
            Some(value) => value
                .as_u64()
                .or_else(|| value.as_str().and_then(|text| text.trim().parse().ok()))
                .and_then(|number| u32::try_from(number).ok())
                .map(Some)
                .ok_or_else(|| ToolError::new("arguments", format!("{name} is not a whole number.")).outcome()),
        };
        let (width, height, seed) = match (whole("width"), whole("height"), whole("seed")) {
            (Ok(width), Ok(height), Ok(seed)) => (width, height, seed),
            (Err(refused), ..) | (_, Err(refused), _) | (.., Err(refused)) => return refused,
        };
        let making = Making {
            prompt: args.get("prompt").and_then(Json::as_str).unwrap_or_default().trim(),
            width,
            height,
            seed,
            images: &[],
        };
        if let Err(why) = making.check() {
            return ToolError::new("arguments", format!("{why}."))
                .hint(format!("A prompt has at most {MAX_PROMPT_CHARS} characters"))
                .outcome();
        }
        let Some(run) = ctx.run else {
            return ToolError::new("no_run", "An image is made only in a conversation.").outcome();
        };
        let Some(factory) = ExecutionContext::with_current(|ec| Arc::clone(ec.factory())) else {
            return ToolError::new("unavailable", "No image can be made now.").outcome();
        };
        let kept_to = match quietly(|| {
            let facade = run::facade_of(&factory)?;
            wall::kept_to(&facade, &run.conversation_id)
        }) {
            Ok(kept_to) => kept_to,
            Err(error) => {
                tracing::error!("where run {} may send words could not be read: {error}", run.run_id);
                return ToolError::new("unavailable", "No image can be made now.").outcome();
            }
        };
        let images = match named(args.get("images"), &factory, &ctx.user.user_id, &run.conversation_id) {
            Ok(images) => images,
            Err(refused) => return refused.outcome(),
        };
        let making = Making {
            images: &images,
            ..making
        };
        if !count_in(&MADE, &run.run_id, PER_RUN) {
            let why = format!("This turn has made {PER_RUN} images, the most it may. Ask the user what to change.");
            return ToolError::new("limit", why).outcome();
        }
        let ask = Ask {
            making,
            user_id: &ctx.user.user_id,
            purpose: "make_image",
            timeout: None,
            allow_in_transaction: false,
            kept_to: kept_to.as_deref(),
            cancel: Some(ctx.cancel),
        };
        let cancel = ctx.cancel;
        let imagined = match imagine::imagine(&factory, &ask, &mut |_, _| !cancel.is_canceled()) {
            Ok(Some(imagined)) => imagined,
            Ok(None) => return ToolOutcome::Failed("stopped".to_string()),
            Err(error) => {
                if !matches!(error.code, "failed" | "timeout") {
                    // refused before a model was asked
                    count_out(&MADE, &run.run_id);
                }
                return refusal(error.code, &error.message).outcome();
            }
        };
        let made = imagined.made;
        let seed = made.seed.map(|seed| format!(", seed {seed}")).unwrap_or_default();
        let mut text = format!(
            "Made, {} by {} pixels{seed}, by {}. The user sees it in this step; the file says that an AI model made it.",
            made.width, made.height, imagined.model
        );
        if made.truncated {
            text.push_str(" The prompt was longer than the model reads, so its end was left out.");
        }
        ToolOutcome::Done(ToolResult {
            text,
            data: Some(json!({"width": made.width, "height": made.height, "seed": made.seed, "model": imagined.model})),
            brief: Some(format!("{} x {}", made.width, made.height)),
            images: vec![ToolImage::Made {
                name: one_line(making.prompt, 80),
                bytes: made.png.into(),
                model: imagined.model,
                seed: made.seed,
            }],
            ..ToolResult::default()
        })
    }
}

/// The files of the images `value` names, of the user's own conversation.
fn named(
    value: Option<&Json>,
    factory: &ExecutionContextFactory,
    user_id: &str,
    conversation_id: &str,
) -> Result<Vec<Vec<u8>>, ToolError> {
    // a model may give a list for the text
    let names: Vec<&str> = match value {
        Some(Json::String(names)) => names.split([',', ' ']).collect(),
        Some(Json::Array(names)) => names.iter().filter_map(Json::as_str).collect(),
        _ => Vec::new(),
    };
    let names: Vec<&str> = names
        .into_iter()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .collect();
    if names.len() > MAX_IMAGES {
        return Err(ToolError::new(
            "arguments",
            format!("At most {MAX_IMAGES} images are taken."),
        ));
    }
    let unread = |name: &str, error: &dyn std::fmt::Display| {
        tracing::error!("the image {name} to change was not read: {error}");
        ToolError::new("unavailable", format!("The image {} was not read.", one_line(name, 40)))
    };
    let mut images = Vec::with_capacity(names.len());
    for name in names {
        let facade = run::facade_of(factory).map_err(|error| unread(name, &error))?;
        let found = quietly(|| store::of_conversation(&facade, user_id, conversation_id, name))
            .map_err(|error| unread(name, &error))?;
        let Some(image) = found else {
            let why = format!("This conversation has no image {}.", one_line(name, 40));
            return Err(ToolError::new("not_found", why)
                .hint("The name is the one its line gives, such as F12; ask the user to attach the image"));
        };
        let (_, bytes) = store::rendition(factory.resource(), &facade, &image, MAX_SIDE).map_err(|error| {
            let (Unread::Passing(error) | Unread::Lasting(error)) = error;
            unread(name, &error)
        })?;
        images.push(bytes);
    }
    Ok(images)
}

/// A refusal, with what the model may do about it.
fn refusal(code: &str, why: &str) -> ToolError {
    match code {
        "notConfigured" | "notBuiltIn" => ToolError::new(
            "not_available",
            "This server has no image model, or it is not downloaded.",
        )
        .hint("Tell the user: an administrator binds one to the image feature (System, LLM and Agents, Models)"),
        "refused" => ToolError::new("not_permitted", one_line(why, 300))
            .hint("Tell the user; the permission for images is ImageGenerate"),
        "quota" => ToolError::new("quota", "The user's quota of model use is spent."),
        "invalid" => ToolError::new("arguments", one_line(why, 300)),
        "timeout" => ToolError::new("timeout", "The image took too long and was given up."),
        _ => ToolError::new("failed", one_line(why, 300)),
    }
}

crate::submit_tool!(MakeImage);
