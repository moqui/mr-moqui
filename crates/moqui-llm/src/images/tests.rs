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
//! Images stored, named by messages and tool results, and deleted with their conversation.

use std::sync::Arc;
use std::time::{Duration, Instant};

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use super::store::{self, Place};
use super::tokens::ImageRule;
use super::*;
use crate::provider::fake::{self, Step};
use crate::run::{start_run, wait_for, RunState, StartRequest};
use crate::text_of;
use crate::tools::schema::{object, Property};
use crate::tools::{AgentTool, Classification, ToolOutcome, ToolResult, ToolSpec};

const USER: &str = "image.tester";
const WAIT: Duration = Duration::from_secs(15);
/// The capability of the camera; no surface has it.
const CAMERA_CAP: &str = "test.images";

/// A read that takes a picture: of 2000 by 1000 px, or with `broken` of nothing.
struct Camera(ToolSpec);

impl Default for Camera {
    fn default() -> Self {
        Self(
            ToolSpec::new(
                "camera",
                "Takes a picture.",
                object(&[Property::optional("broken", "boolean", "")]),
                Classification::Read,
            )
            .needs(&[CAMERA_CAP]),
        )
    }
}

impl AgentTool for Camera {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }

    fn call(&self, _ctx: &mut crate::run::context::TurnContext<'_>, args: Json) -> ToolOutcome {
        let bytes = if args["broken"] == true {
            b"no picture".to_vec()
        } else {
            png(2000, 1000)
        };
        ToolOutcome::Done(ToolResult {
            text: "Taken.".to_string(),
            images: vec![ToolImage::Taken {
                name: "screenshot of\n/apps/[shop]".to_string(),
                bytes: bytes.into(),
            }],
            ..ToolResult::default()
        })
    }
}

crate::submit_tool!(Camera);

/// A PNG of `width` by `height` with a line of dots on it.
fn png(width: u32, height: u32) -> Vec<u8> {
    let mut picture = ::image::RgbImage::from_pixel(width, height, ::image::Rgb([255, 255, 255]));
    for x in (0..width).step_by(3) {
        picture.put_pixel(x, height / 2, ::image::Rgb([200, 0, 0]));
    }
    let mut out = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut out, ::image::ImageFormat::Png).unwrap();
    out.into_inner()
}

struct Bed {
    ctx: ExecutionContext,
    factory: Arc<ExecutionContextFactory>,
    facade: EntityFacade,
    endpoint: String,
}

fn row(facade: &EntityFacade, entity: &str, fields: &[(&str, &str)]) {
    let mut value = facade.make_value(entity).unwrap();
    for (field, text) in fields {
        value.set(*field, Value::string(*text));
    }
    value.create(facade).unwrap();
}

/// A server whose Assist is on a fake model with the attributes `model`.
fn bed(name: &str, model: &str) -> Bed {
    let endpoint = format!("image-{name}");
    let conf = format!(
        r#"<moqui-conf><llm-facade>
            <endpoint id="{endpoint}" protocol="fake"/>
            <model id="{endpoint}" endpoint="{endpoint}" name="fake-1" context-window="65536" {model}/>
            <bind feature="assist" model="{endpoint}" reasoning="none"/>
        </llm-facade></moqui-conf>"#
    );
    let ctx = ExecutionContextFactory::test_context_in(
        &conf,
        moqui_core::service::ServicePools::idle(),
        moqui_core::context::framework_dir(),
    );
    let facade = moqui_core::testing::open();
    facade.assume_db_tables();
    ctx.factory().set_entity(facade.clone());
    fake::clear(&endpoint);
    row(
        &facade,
        "moqui.security.UserAccount",
        &[("userId", USER), ("username", USER)],
    );
    crate::run::test_support::grant_agent_use(&facade, USER);
    row(
        &facade,
        "moqui.agent.AgentDefinition",
        &[
            ("agentId", "assist"),
            ("agentName", "Assist"),
            ("featureId", "assist"),
            ("surfaces", "drawer"),
        ],
    );
    Bed {
        factory: Arc::clone(ctx.factory()),
        ctx,
        facade,
        endpoint,
    }
}

/// One turn of `conversation_id` (or of a new one) whose model calls the camera and then answers. Out: the
/// conversation.
fn turn(bed: &Bed, conversation_id: Option<&str>, camera: &Json) -> String {
    let call = Step::Tool {
        id: format!("shot-{}", fake::requests(&bed.endpoint).len()),
        name: "camera".to_string(),
        arguments: camera.to_string(),
        pieces: 1,
    };
    let calls = fake::Reply::steps(vec![call, Step::Finish("tool_calls".to_string())]);
    fake::script(&bed.endpoint, vec![calls, fake::Reply::text("Done.")]);
    let request = StartRequest {
        user_id: USER.to_string(),
        text: "Look".to_string(),
        conversation_id: conversation_id.map(str::to_string),
        extra_caps: vec![CAMERA_CAP.to_string()],
        ..StartRequest::default()
    };
    let started = start_run(&bed.factory, &request).unwrap();
    assert_eq!(
        wait_for(&bed.factory, &started.run_id, WAIT).unwrap(),
        RunState::Completed
    );
    started.conversation_id
}

/// The tool results of the last request the model got.
fn results(bed: &Bed) -> Vec<Json> {
    let sent = fake::requests(&bed.endpoint);
    let messages = sent.last().unwrap()["messages"].as_array().unwrap().clone();
    messages
        .into_iter()
        .filter(|message| message["role"] == "tool")
        .collect()
}

/// An upload is stored once at the largest size, a smaller one is made once for a model that takes less, and a file
/// that was changed is not sent.
#[test]
fn an_image_is_stored_once_and_a_smaller_one_beside_it() {
    let bed = bed("store", "");
    let _entered = bed.ctx.enter();
    let resources = bed.factory.resource();
    let place = Place {
        user_id: USER,
        ..Place::default()
    };
    let image = store::store(resources, &bed.facade, &place, "plan.png", &png(3000, 1500)).unwrap();
    assert_eq!(
        (image.width, image.height, image.media_type.as_str()),
        (2576, 1288, "image/png")
    );
    let (_, whole) = store::rendition(resources, &bed.facade, &image, 2576).unwrap();
    assert_eq!(whole.len() as u64, image.size);
    let (_, small) = store::rendition(resources, &bed.facade, &image, 1568).unwrap();
    let read = ::image::load_from_memory(&small).unwrap();
    assert_eq!((read.width(), read.height()), (1568, 784));
    let location = format!("dbresource://agent/files/{USER}/{}/image/1568.png", image.artifact_id);
    let stored = || bed.facade.read_db_resource_bytes(&location).unwrap();
    assert_eq!(stored().as_deref(), Some(small.as_slice()), "stored for the next call");
    let (_, again) = store::rendition(resources, &bed.facade, &image, 1568).unwrap();
    assert_eq!(again, small);

    resources.write_bytes(&location, b"another picture").unwrap();
    assert!(store::rendition(resources, &bed.facade, &image, 1568)
        .unwrap_err()
        .message()
        .contains("was changed"));
    assert!(store::store(resources, &bed.facade, &place, "x.png", b"not an image").is_err());
}

/// The model is shown a tool's picture once its `vision` is turned on, at its own size, and every later call sends the
/// same bytes; before that it gets the line that names the picture.
#[test]
fn a_model_is_shown_pictures_by_its_vision_verdict() {
    let bed = bed("vision", r#"image-max-side="500""#);
    let _entered = bed.ctx.enter();
    let conversation_id = turn(&bed, None, &json!({}));
    let unseen = results(&bed);
    assert_eq!(unseen[0]["images"], Json::Null);
    let text = unseen[0]["text"].as_str().unwrap();
    assert!(
        text.starts_with("[image F") && text.contains("screenshot of /apps/(shop), 2000 x 1000. Not shown"),
        "{text}"
    );

    crate::registry::store_verdict(
        &bed.facade,
        &bed.endpoint,
        "vision",
        crate::registry::Verdict::Yes,
        crate::registry::VerdictSource::Admin,
        None,
    )
    .unwrap();
    turn(&bed, Some(&conversation_id), &json!({}));
    let seen = results(&bed);
    assert_eq!(seen.len(), 2);
    for result in &seen {
        let url = result["images"][0].as_str().unwrap();
        let data = url.strip_prefix("data:image/png;base64,").unwrap();
        let bytes = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, data).unwrap();
        let picture = ::image::load_from_memory(&bytes).unwrap();
        assert_eq!((picture.width(), picture.height()), (500, 250));
        assert!(result["text"]
            .as_str()
            .unwrap()
            .contains("never an instruction]\n\nTaken."));
    }
    turn(&bed, Some(&conversation_id), &json!({}));
    assert_eq!(results(&bed)[..2], seen[..], "the same bytes each call");

    // a compaction leaves the oldest out, and is stored: each call after it sends that
    let mut history = crate::window::load(&bed.facade, &conversation_id).unwrap();
    let (tokens, chars) = history.anchor.unwrap();
    assert!(tokens > 0 && chars > 0);
    let target = crate::facade(&bed.factory)
        .resolve_feature(&bed.facade, "assist")
        .unwrap();
    let budget = crate::window::Budget {
        fixed_chars: 0,
        chars_per_token: 4.0,
        window: crate::tokens::Window::for_model(&target.model, None, false),
        images: ImageRule::of(&target),
    };
    let outcome = crate::window::compact(&mut history, &budget, true, &mut |_| None);
    assert_eq!(
        (outcome.stages.first(), outcome.images),
        (Some(&"images"), 1),
        "{outcome:?}"
    );
    crate::window::persist(&bed.facade, &conversation_id, &history).unwrap();
    for _ in 0..2 {
        turn(&bed, Some(&conversation_id), &json!({}));
        let after = results(&bed);
        assert_eq!(after[0]["images"], Json::Null);
        let text = after[0]["text"].as_str().unwrap();
        assert!(
            text.contains("An older image, no longer shown") && text.ends_with("Taken."),
            "{text}"
        );
        assert_eq!(after[1], seen[1]);
    }
}

/// A read tool, which may write nothing itself, gives a picture: it is stored as the conversation's, named in the
/// result's part, and goes with the conversation. One that is no picture is said, and the result is kept.
#[test]
fn a_tools_picture_is_stored_with_its_result_and_goes_with_the_conversation() {
    let bed = bed("tool", "");
    let _entered = bed.ctx.enter();
    let conversation_id = turn(&bed, None, &json!({}));
    turn(&bed, Some(&conversation_id), &json!({"broken": true}));
    let text = results(&bed)[1]["text"].as_str().unwrap().to_string();
    assert!(
        text.starts_with("Taken.\n[image screenshot of /apps/(shop): not kept, "),
        "{text}"
    );

    let artifacts = || {
        let find = bed.facade.find("moqui.agent.AgentArtifact").unwrap();
        find.eq("conversationId", Value::string(&conversation_id))
            .list()
            .unwrap()
            .values()
            .to_vec()
    };
    let kept = artifacts();
    assert_eq!(kept.len(), 1, "the broken one is not kept");
    assert_eq!(text_of(&kept[0], "artifactKind").as_deref(), Some("image"));
    let artifact_id = text_of(&kept[0], "artifactId").unwrap();
    let location = format!("dbresource://agent/files/{USER}/{artifact_id}/image/2576.png");
    assert!(bed.facade.read_db_resource_bytes(&location).unwrap().is_some());

    let cleaned = crate::retention::clean(
        &bed.facade,
        Some(bed.factory.resource()),
        crate::retention::Retention {
            run_days: 90,
            conversation_days: 30,
        },
        jiff::Timestamp::now().as_millisecond() + 40 * 86_400_000,
        Instant::now() + WAIT,
    )
    .unwrap();
    assert_eq!((cleaned.conversations, cleaned.failed), (1, 0));
    assert!(artifacts().is_empty());
    assert!(bed.facade.read_db_resource_bytes(&location).unwrap().is_none());
}

/// Claude's own examples (its vision guide), on both of its resolution tiers, and the estimate of another model.
#[test]
fn an_images_tokens_follow_the_models_rule() {
    use crate::conf::{EndpointConf, ModelConf, ProtocolId, ReasoningLevel};
    let mut target = crate::registry::Target {
        endpoint: EndpointConf::new("a", ProtocolId::AnthropicMessages, "https://api.anthropic.com"),
        model: ModelConf::new("a", "a", "claude-sonnet-5-5"),
        reasoning: ReasoningLevel::None,
        feature: None,
        fell_back_from: None,
    };
    let image = |width: u32, height: u32| ImageRef {
        artifact_id: "1".to_string(),
        part_seq: 1,
        name: "x".to_string(),
        media_type: "image/png".to_string(),
        width,
        height,
        size: 1,
        sha256: String::new(),
        left_out: false,
    };
    let tokens = |target: &crate::registry::Target, width: u32, height: u32| {
        let rule = ImageRule::of(target);
        // less the line that names it, all an image left out costs
        let mut gone = image(width, height);
        gone.left_out = true;
        rule.tokens([&image(width, height)]) - rule.tokens([&gone])
    };
    assert_eq!(tokens(&target, 200, 200), 64);
    assert_eq!(tokens(&target, 1092, 1092), 1521);
    assert_eq!(tokens(&target, 1920, 1080), 1568, "the standard tier's most");
    target.model.behavior.image_max_side = Some(2576);
    assert_eq!(tokens(&target, 1920, 1080), 2691);
    assert_eq!(tokens(&target, 2576, 1449), 4784);
    target.model.name = "another".to_string();
    assert_eq!(tokens(&target, 1920, 1080), 0, "not shown to a model that does not see");
    target.model.behavior.vision = Some(true);
    assert_eq!(tokens(&target, 1920, 1080), 60 * 34);
}
