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

//! `cancel_video` (docs/ai/Built-In-Models.md, "Making videos"): stops a video the run's user asked for that is not done
//! (`VideoServices.cancel#Video`): one that waits is not made, and one being made ends at the model's next step. Without an
//! id it is the one video of theirs that is under way. What was made of it is lost, so it is a write that asks first. A lazy
//! tool, as [`super::make_video`] is.

use std::collections::BTreeMap;

use moqui_lib::object::{to_plain_string, Value};
use serde_json::{json, Value as Json};

use super::format::ToolError;
use super::make_video::service;
use super::schema::{object, Property};
use super::{AgentTool, Classification, ToolInput, ToolOutcome, ToolSpec};
use crate::approval::{self, ApprovalRequest, ChangeRow, PreviewMode, Requested, Resumed, TargetKind};
use crate::prompt::one_line;
use crate::run::context::TurnContext;

const NAME: &str = "cancel_video";

/// The tool.
pub struct CancelVideo(ToolSpec);

impl Default for CancelVideo {
    fn default() -> Self {
        let mut spec = ToolSpec::new(
            NAME,
            "Cancel a video the user asked for that is not done: one that waits is not made, and one being made stops. \
             Only when the user asks for it.",
            object(&[Property::optional(
                "llmVideoId",
                "string",
                "The video, as make_video answered it. The one that is waiting or being made when left out",
            )]),
            Classification::Write,
        );
        spec.lazy = true;
        Self(spec)
    }
}

impl AgentTool for CancelVideo {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }

    fn call(&self, ctx: &mut TurnContext<'_>, args: Json) -> ToolOutcome {
        if let Some(refused) = approval::mode::refuse(ctx) {
            return refused;
        }
        let video = match under_way(&args) {
            Ok(video) => video,
            Err(refused) => return refused.outcome(),
        };
        let request = ApprovalRequest {
            target_kind: TargetKind::Tool,
            target_name: NAME.to_string(),
            classification: Classification::Write,
            args: json!({"llmVideoId": video.id}),
            summary: "Cancel a video that is not done".to_string(),
            changes: vec![ChangeRow {
                field: "video".to_string(),
                label: "Video".to_string(),
                proposed: format!("Canceled: {}", video.prompt),
                ..ChangeRow::default()
            }],
            facts: json!({
                "effect": "a video the user asked for on this server is not made, or stops being made; no file and no \
                           finished video is removed",
            }),
            preview: PreviewMode::None,
            ..ApprovalRequest::default()
        };
        match approval::request(ctx, &request) {
            Requested::Pause(pause) => ToolOutcome::Pause(pause),
            Requested::Approved(grant) => run(ctx, &grant.approval_id, &request.args),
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

struct Video {
    id: String,
    prompt: String,
    waits: bool,
}

/// The user's video the arguments name, or their only one, that is waiting or being made.
fn under_way(args: &Json) -> Result<Video, ToolError> {
    let id = args.get("llmVideoId").and_then(Json::as_str).unwrap_or_default().trim();
    let parameters = match id {
        "" => BTreeMap::new(),
        id => BTreeMap::from([("llmVideoId".to_string(), Value::string(id))]),
    };
    let answer = service("get#Videos", parameters)?;
    let Some(Value::List(videos)) = answer.get("videoList") else {
        return Err(none());
    };
    let mut found: Vec<Video> = videos
        .iter()
        .filter_map(|video| {
            let Value::Map(video) = video else {
                return None;
            };
            let of = |name: &str| video.get(name).map(to_plain_string).unwrap_or_default();
            let state = of("state");
            matches!(state.as_str(), "waiting" | "making").then(|| Video {
                id: of("llmVideoId"),
                prompt: one_line(&of("prompt"), 200),
                waits: state == "waiting",
            })
        })
        .collect();
    match found.len() {
        0 => Err(none()),
        1 => Ok(found.remove(0)),
        _ => {
            let list: Vec<String> = found
                .iter()
                .map(|video| {
                    let state = if video.waits { "waits" } else { "is being made" };
                    format!("{} {state}: {}", video.id, one_line(&video.prompt, 80))
                })
                .collect();
            Err(ToolError::new(
                "arguments",
                format!("More than one video is under way. {}", list.join(". ")),
            )
            .hint("Give the llmVideoId of the one the user means; ask them when it is not clear"))
        }
    }
}

fn none() -> ToolError {
    ToolError::new(
        "not_found",
        "The user has no such video that is waiting or being made: it is done, or was canceled.",
    )
}

/// An approved cancel.
fn run(ctx: &mut TurnContext<'_>, approval_id: &str, args: &Json) -> ToolOutcome {
    let grant = match approval::begin(ctx, approval_id, args) {
        Ok(grant) => grant,
        Err(why) => return ToolOutcome::text(why),
    };
    let id = args.get("llmVideoId").and_then(Json::as_str).unwrap_or_default();
    let canceled = service(
        "cancel#Video",
        BTreeMap::from([("llmVideoId".to_string(), Value::string(id))]),
    );
    let ok = canceled.is_ok();
    approval::finish(ctx, &grant.approval_id, ok, &json!({"ok": ok}));
    match canceled {
        Ok(_) => ToolOutcome::text("The video is canceled, and no file is made of it."),
        Err(refused) => refused.outcome(),
    }
}

crate::submit_tool!(CancelVideo);
