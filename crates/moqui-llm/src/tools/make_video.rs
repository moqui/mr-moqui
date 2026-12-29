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

//! `make_video` (docs/ai/Built-In-Models.md, "Making videos"): a few seconds of silent video from a prompt, by the model bound
//! to the `video` feature, for the user the run works for. It asks for the video (`VideoServices.request#Video`, which checks
//! their permission and quota) and does not wait for it: a video takes from half a minute to minutes, and ends as a file in
//! the user's Files with a notification. So it is a write that asks first, once it is known that the video can be made. A lazy
//! tool, as `make_image` is. Its prompt goes to a model of this server alone, never out.

use std::collections::BTreeMap;

use moqui_core::service::call::{sync_with_owned, CallOptions};
use moqui_lib::object::{to_plain_string, Value};
use moqui_ml_api::making::MAX_PROMPT_CHARS;
use serde_json::{json, Value as Json};

use super::format::ToolError;
use super::schema::{object, Property};
use super::{AgentTool, Classification, ToolInput, ToolOutcome, ToolResult, ToolSpec};
use crate::approval::{self, ApprovalRequest, ChangeRow, PreviewMode, Requested, Resumed, TargetKind};
use crate::prompt::one_line;
use crate::run::context::TurnContext;
use crate::video::{check_prompt, MAX_SECONDS, SIZES};

const NAME: &str = "make_video";

/// The tool.
pub struct MakeVideo(ToolSpec);

impl Default for MakeVideo {
    fn default() -> Self {
        let sizes: Vec<String> = SIZES
            .iter()
            .map(|(width, height)| format!("{width}x{height}"))
            .collect();
        let mut spec = ToolSpec::new(
            NAME,
            "Make a short video clip without sound from a description, with a video model. Only when the user asks for one. \
             It answers before the video is made, which takes from half a minute to minutes: the user gets a \
             notification, and the file is in the Videos folder of their Files.",
            object(&[
                Property::required(
                    "prompt",
                    "string",
                    "What it shows, in plain sentences: the subject, what it does, the setting, the light, and how the \
                     camera moves. One scene",
                ),
                Property::optional(
                    "size",
                    "string",
                    &format!(
                        "{}; the larger two need a model that makes them. The model's largest when left out",
                        sizes.join(", ")
                    ),
                ),
                Property::optional(
                    "seconds",
                    "integer",
                    &format!("1 to {MAX_SECONDS}; the longest when left out"),
                ),
                Property::optional(
                    "seed",
                    "integer",
                    "That of an earlier video, to change the prompt a little and keep its look",
                ),
            ]),
            Classification::Write,
        );
        spec.lazy = true;
        Self(spec)
    }
}

impl AgentTool for MakeVideo {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }

    fn title(&self, args: &Json) -> Option<String> {
        super::title::text(args, "prompt").map(|prompt| one_line(prompt, 80))
    }

    fn call(&self, ctx: &mut TurnContext<'_>, args: Json) -> ToolOutcome {
        if let Some(refused) = approval::mode::refuse(ctx) {
            return refused;
        }
        let asked = match checked(&args) {
            Ok(asked) => asked,
            Err(refused) => return refused.outcome(),
        };
        let row = |field: &str, label: &str, proposed: String| ChangeRow {
            field: field.to_string(),
            label: label.to_string(),
            proposed,
            ..ChangeRow::default()
        };
        let request = ApprovalRequest {
            target_kind: TargetKind::Tool,
            target_name: NAME.to_string(),
            classification: Classification::Write,
            args: asked.args.clone(),
            summary: format!("Make a video of {}", asked.of),
            changes: vec![
                row("prompt", "Shows", asked.prompt.clone()),
                row("path", "Saved in", "Files, Videos".to_string()),
            ],
            facts: json!({
                "effect": "a model on this server makes a video, which is saved as a new file in the user's own Files; \
                           nothing is sent out and nothing is changed or replaced",
                "model": asked.model,
            }),
            preview: PreviewMode::None,
            ..ApprovalRequest::default()
        };
        match approval::request(ctx, &request) {
            Requested::Pause(pause) => ToolOutcome::Pause(pause),
            Requested::Approved(grant) => run(ctx, &grant.approval_id, &asked.args),
            Requested::Denied(why) => ToolOutcome::Failed(why),
            Requested::Refused(why) => ToolError::new("not_approved", why).outcome(),
        }
    }

    fn resume(&self, ctx: &mut TurnContext<'_>, _args: Json, _input: &ToolInput) -> ToolOutcome {
        let view = match approval::for_call(ctx) {
            Ok(Some(view)) => view,
            Ok(None) => return ToolOutcome::Failed("this call has no approval to go on with".to_string()),
            Err(error) => return ToolOutcome::Failed(format!("the approval could not be read: {error}")),
        };
        match approval::resumed(&view) {
            Ok(Resumed::Approved) => run(ctx, &view.approval_id, &view.args),
            Ok(Resumed::Waiting(pause)) => ToolOutcome::Pause(pause),
            Ok(Resumed::Done(text) | Resumed::HandedOff(text)) => ToolOutcome::text(text),
            Err(error) => ToolOutcome::Failed(format!("the approval could not be read: {error}")),
        }
    }
}

/// A video that can be made: what the approval covers, with the size and the length the model's arguments left out.
struct Checked {
    args: Json,
    prompt: String,
    /// Its size and length.
    of: String,
    model: String,
}

fn checked(args: &Json) -> Result<Checked, ToolError> {
    let parameters = asked(args)?;
    // that there is a model and a media helper, then this user, size and length
    service("get#VideoProvider", BTreeMap::new())?;
    let answer = service("check#Video", parameters.clone())?;
    let of = |name: &str| answer.get(name).map(to_plain_string).unwrap_or_default();
    let (size, seconds) = (format!("{}x{}", of("width"), of("height")), of("seconds"));
    let prompt = parameters.get("prompt").map(to_plain_string).unwrap_or_default();
    let mut whole = json!({"prompt": prompt, "size": size, "seconds": seconds});
    if let Some(Value::I64(seed)) = parameters.get("seed") {
        whole["seed"] = json!(seed);
    }
    Ok(Checked {
        args: whole,
        prompt,
        of: format!("{seconds} s, {size}"),
        model: of("modelName"),
    })
}

/// An approved video, asked for.
fn run(ctx: &mut TurnContext<'_>, approval_id: &str, args: &Json) -> ToolOutcome {
    let grant = match approval::begin(ctx, approval_id, args) {
        Ok(grant) => grant,
        Err(why) => return ToolOutcome::text(why),
    };
    let outcome = request(args).unwrap_or_else(|refused| refused.outcome());
    let ok = matches!(outcome, ToolOutcome::Done(_));
    approval::finish(ctx, &grant.approval_id, ok, &json!({"ok": ok}));
    outcome
}

fn request(args: &Json) -> Result<ToolOutcome, ToolError> {
    let answer = service("request#Video", asked(args)?)?;
    let text = |name: &str| answer.get(name).map(to_plain_string).unwrap_or_default();
    let video = match answer.get("video") {
        Some(Value::Map(video)) => video.clone(),
        _ => Default::default(),
    };
    let of = |name: &str| video.get(name).map(to_plain_string).unwrap_or_default();
    let (width, height, seconds) = (of("width"), of("height"), of("seconds"));
    // the page is under System, LLM and Agents, which others cannot open
    let page = if moqui_core::user::has_permission("AgentAdmin").unwrap_or(false) {
        ", and that System, LLM and Agents, Models, Videos shows how far it is"
    } else {
        ""
    };
    Ok(ToolOutcome::Done(ToolResult {
        text: format!(
            "Asked for: {seconds} s of {width} by {height}. It is not made yet and you will not see it. Tell the user that \
             they get a notification when it is, or when it could not be made, and that it will be in the Videos folder of \
             their Files{page}. cancel_video stops it if they ask."
        ),
        data: Some(json!({"llmVideoId": text("llmVideoId"), "width": width, "height": height, "seconds": seconds})),
        brief: Some(format!("{width} x {height}, {seconds} s")),
        ..ToolResult::default()
    }))
}

/// One of the video services as the run's user, its refusal as what the model reads.
pub(super) fn service(name: &str, parameters: BTreeMap<String, Value>) -> Result<BTreeMap<String, Value>, ToolError> {
    let options = CallOptions {
        disable_authz: true,
        ..CallOptions::default()
    };
    let answer =
        sync_with_owned(&format!("org.moqui.agent.VideoServices.{name}"), parameters, &options).map_err(|error| {
            tracing::error!("the video service {name} failed for an agent: {error}");
            ToolError::new("failed", "The video service failed.")
        })?;
    let text = |name: &str| answer.get(name).map(to_plain_string).unwrap_or_default();
    if text("reasonCode").is_empty() {
        Ok(answer)
    } else {
        Err(refusal(&text("reasonCode"), &text("errorText")))
    }
}

/// The parameters of `request#Video` the model's arguments give.
fn asked(args: &Json) -> Result<BTreeMap<String, Value>, ToolError> {
    let prompt = args.get("prompt").and_then(Json::as_str).unwrap_or_default().trim();
    check_prompt(prompt).map_err(|why| {
        ToolError::new("arguments", format!("{why}."))
            .hint(format!("A prompt has at most {MAX_PROMPT_CHARS} characters"))
    })?;
    let mut parameters = BTreeMap::from([("prompt".to_string(), Value::string(prompt))]);
    let given = |name: &str| {
        args.get(name)
            .filter(|value| !value.is_null() && value.as_str() != Some(""))
    };
    if let Some(size) = given("size") {
        let size = size.as_str().unwrap_or_default().trim().to_ascii_lowercase();
        let sides = size.split_once('x').and_then(|(width, height)| {
            let side = |text: &str| text.trim().parse::<i64>().ok();
            Some((side(width)?, side(height)?))
        });
        let (width, height) =
            sides.ok_or_else(|| ToolError::new("arguments", "size is a width and a height, such as 832x480."))?;
        parameters.insert("width".to_string(), Value::I64(width));
        parameters.insert("height".to_string(), Value::I64(height));
    }
    for name in ["seconds", "seed"] {
        let Some(value) = given(name) else {
            continue;
        };
        let number = value
            .as_i64()
            .or_else(|| value.as_str().and_then(|text| text.trim().parse().ok()))
            .ok_or_else(|| ToolError::new("arguments", format!("{name} is not a whole number.")))?;
        parameters.insert(name.to_string(), Value::I64(number));
    }
    Ok(parameters)
}

/// A refusal, with what the model may do about it.
fn refusal(code: &str, why: &str) -> ToolError {
    match code {
        "notConfigured" | "notBuiltIn" | "notAvailable" => {
            ToolError::new("not_available", "This server makes no videos now.").hint(
                "Tell the user: an administrator binds a built-in video model to the video feature (System, LLM and \
                 Agents, Models)",
            )
        }
        "refused" => ToolError::new("not_permitted", one_line(why, 300))
            .hint("Tell the user; the permission for videos is VideoGenerate"),
        "quota" => ToolError::new("quota", "The user's quota of model use is spent."),
        "tooMany" => ToolError::new("limit", one_line(why, 300)),
        "invalid" => ToolError::new("arguments", one_line(why, 300)),
        "notFound" | "ended" => ToolError::new("not_found", one_line(why, 300)),
        _ => ToolError::new("failed", one_line(why, 300)),
    }
}

crate::submit_tool!(MakeVideo);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arguments_are_a_requests_parameters() {
        let given = asked(&json!({"prompt": " A fox runs ", "size": "832X480", "seconds": "3", "seed": 7})).unwrap();
        let expected = [
            ("height", Value::I64(480)),
            ("prompt", Value::string("A fox runs")),
            ("seconds", Value::I64(3)),
            ("seed", Value::I64(7)),
            ("width", Value::I64(832)),
        ];
        assert!(given
            .iter()
            .map(|(name, value)| (name.as_str(), value))
            .eq(expected.iter().map(|(name, value)| (*name, value))));
        assert_eq!(asked(&json!({"prompt": "A fox", "size": null})).unwrap().len(), 1);
        for wrong in [
            json!({"prompt": ""}),
            json!({"prompt": "A fox", "size": "large"}),
            json!({"prompt": "A fox", "seconds": "long"}),
        ] {
            assert!(asked(&wrong).is_err(), "{wrong}");
        }
    }
}
