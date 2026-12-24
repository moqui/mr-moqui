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
            <endpoint id="local" protocol="local" url="" local="true"/>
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
    turn_of(bed, conversation_id, "camera", camera)
}

/// [`turn`] whose model calls `tool`.
fn turn_of(bed: &Bed, conversation_id: Option<&str>, tool: &str, arguments: &Json) -> String {
    let call = Step::Tool {
        id: format!("shot-{}", fake::requests(&bed.endpoint).len()),
        name: tool.to_string(),
        arguments: arguments.to_string(),
        pieces: 1,
    };
    // each reply gives reasoning back, named by how many requests came before it
    let replay = |more: usize| Step::Replay(format!("thought {}", fake::requests(&bed.endpoint).len() + more));
    let calls = fake::Reply::steps(vec![replay(0), call, Step::Finish("tool_calls".to_string())]);
    let answer = Step::Text("Done.".to_string());
    let answer = fake::Reply::steps(vec![replay(1), answer, Step::Finish("stop".to_string())]);
    fake::script(&bed.endpoint, vec![calls, answer]);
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

/// The administrator says the bed's model sees.
fn see(bed: &Bed) {
    crate::registry::store_verdict(
        &bed.facade,
        &bed.endpoint,
        "vision",
        crate::registry::Verdict::Yes,
        crate::registry::VerdictSource::Admin,
        None,
    )
    .unwrap();
}

/// The reasoning the last request gave back.
fn replayed(bed: &Bed) -> Vec<String> {
    let sent = fake::requests(&bed.endpoint);
    let messages = sent.last().unwrap()["messages"].as_array().unwrap().clone();
    messages
        .iter()
        .filter_map(|message| message["replay"][0]["token"].as_str().map(str::to_string))
        .collect()
}

/// The artifacts of the conversation's images, oldest first.
fn image_ids(bed: &Bed, conversation_id: &str) -> Vec<String> {
    let history = crate::window::load(&bed.facade, conversation_id).unwrap();
    history.images().map(|image| image.artifact_id.clone()).collect()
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
    let changed = store::rendition(resources, &bed.facade, &image, 1568);
    assert!(matches!(changed, Err(store::Unread::Lasting(_))), "{changed:?}");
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

    see(&bed);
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
    assert!(tokens > 0 && chars > 0 && history.anchor_has_images);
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
    let artifact_id = text_of(&kept[0], "agentArtifactId").unwrap();
    let location = format!("dbresource://agent/files/{USER}/{artifact_id}/image/2576.png");
    assert!(bed.facade.read_db_resource_bytes(&location).unwrap().is_some());

    let cleaned = crate::retention::clean(
        &bed.facade,
        Some(bed.factory.resource()),
        crate::retention::Retention {
            run_days: 90,
            conversation_days: 30,
            private_days: 7,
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
        gone: None,
    };
    let tokens = |target: &crate::registry::Target, width: u32, height: u32| {
        let rule = ImageRule::of(target);
        // less the line that names it, all an image left out costs
        let mut unsent = image(width, height);
        unsent.gone = Some(Gone::LeftOut);
        rule.tokens([&image(width, height)]) - rule.tokens([&unsent])
    };
    assert_eq!(tokens(&target, 200, 200), 64);
    assert_eq!(tokens(&target, 1092, 1092), 1521);
    // a later model at the default side: the side is the setting's, the most tokens its own
    assert_eq!(tokens(&target, 1920, 1080), 56 * 32);
    assert_eq!(tokens(&target, 1568, 1568), 56 * 56);
    for older in [
        "claude-haiku-4-5-20251001",
        "claude-opus-4-20250514",
        "claude-3.5-sonnet",
        "us.anthropic.claude-sonnet-4-6-v1:0",
    ] {
        target.model.name = older.to_string();
        assert_eq!(tokens(&target, 1920, 1080), 1568, "{older}");
    }
    for later in [
        "claude-opus-4-7",
        "anthropic/claude-opus-4.8",
        "claude-opus-5",
        "claude-sonnet-5-5",
    ] {
        target.model.name = later.to_string();
        assert_eq!(tokens(&target, 1920, 1080), 56 * 32, "{later}");
    }
    target.model.behavior.image_max_side = Some(2576);
    assert_eq!(tokens(&target, 1920, 1080), 2691);
    assert_eq!(tokens(&target, 2576, 1449), 4784);
    target.model.name = "another".to_string();
    assert_eq!(tokens(&target, 1920, 1080), 0, "not shown to a model that does not see");
    target.model.behavior.vision = Some(true);
    assert_eq!(tokens(&target, 1920, 1080), 60 * 34);
}

/// An administrator changes the model's side in the middle of a conversation: the images go at the new one, and the
/// reasoning made with the old is not sent with them. Nothing more changes after that.
#[test]
fn another_side_takes_the_reasoning_made_with_the_old_one_along() {
    let bed = bed("side", r#"image-max-side="500" reasoning-replay="all""#);
    let _entered = bed.ctx.enter();
    see(&bed);
    let conversation_id = turn(&bed, None, &json!({}));
    turn(&bed, Some(&conversation_id), &json!({}));
    let before = results(&bed);
    // the first came before any picture
    assert_eq!(replayed(&bed), ["thought 0", "thought 1", "thought 2"]);

    row(
        &bed.facade,
        "moqui.llm.LlmModel",
        &[("modelId", &bed.endpoint), ("imageMaxSide", "400")],
    );
    turn(&bed, Some(&conversation_id), &json!({}));
    let after = results(&bed);
    assert_ne!(after[0]["images"], before[0]["images"]);
    assert_eq!(after[0]["text"], before[0]["text"]);
    assert_eq!(replayed(&bed), ["thought 0", "thought 4"]);
    turn(&bed, Some(&conversation_id), &json!({}));
    assert_eq!(results(&bed)[..3], after[..]);
    assert_eq!(replayed(&bed), ["thought 0", "thought 4", "thought 5", "thought 6"]);
}

/// A picture that cannot be read for now fails the attempt, and the next sends the same bytes as before. One whose file
/// is gone is said so for good, though the file comes back, and the reasoning after it goes.
#[test]
fn a_picture_not_read_is_never_sent_as_something_else() {
    let bed = bed("unread", r#"image-max-side="500" reasoning-replay="all""#);
    let _entered = bed.ctx.enter();
    // ids of its own, as the reads that fail are named by them to every test of the process
    let ids = [("seqName", "moqui.agent.AgentArtifact"), ("seqNum", "7700000")];
    row(&bed.facade, "moqui.entity.SequenceValueItem", &ids);
    see(&bed);
    let conversation_id = turn(&bed, None, &json!({}));
    let before = results(&bed);
    let id = image_ids(&bed, &conversation_id)[0].clone();
    assert!(id.starts_with("77"), "{id}");
    // the step's own read, and the first attempt of its call
    moqui_lib::sync::lock(&store::FAIL_ONCE).extend([id.clone(), id.clone()]);
    turn(&bed, Some(&conversation_id), &json!({}));
    assert!(!moqui_lib::sync::lock(&store::FAIL_ONCE).contains(&id));
    let sent = fake::requests(&bed.endpoint);
    assert_eq!(sent.len(), 4, "the attempt that could not read it sent nothing");
    for request in &sent[2..] {
        let messages = request["messages"].as_array().unwrap();
        assert!(messages.contains(&before[0]), "the same bytes");
    }
    assert_eq!(replayed(&bed), ["thought 0", "thought 1", "thought 2"]);

    let location = format!("dbresource://agent/files/{USER}/{id}/image/500.png");
    let file = bed.facade.read_db_resource_bytes(&location).unwrap().unwrap();
    bed.factory.resource().delete(&location).unwrap();
    turn(&bed, Some(&conversation_id), &json!({}));
    let lost = results(&bed);
    assert_eq!(lost[0]["images"], Json::Null);
    let text = lost[0]["text"].as_str().unwrap();
    assert!(text.contains("Not shown: its file could not be read"), "{text}");
    assert!(lost[1]["images"].is_array(), "the others are sent");
    assert_eq!(replayed(&bed), ["thought 0", "thought 4"]);
    bed.factory.resource().write_bytes(&location, &file).unwrap();
    turn(&bed, Some(&conversation_id), &json!({}));
    assert_eq!(results(&bed)[..3], lost[..]);
    assert_eq!(replayed(&bed), ["thought 0", "thought 4", "thought 5", "thought 6"]);
}

/// A request over the provider's size for images leaves the oldest out, for this and every later call.
#[test]
fn a_run_over_the_providers_limit_leaves_the_oldest_out() {
    let bed = bed("limit", r#"image-max-side="500" reasoning-replay="all""#);
    let _entered = bed.ctx.enter();
    see(&bed);
    let conversation_id = turn(&bed, None, &json!({}));
    turn(&bed, Some(&conversation_id), &json!({}));
    turn(&bed, Some(&conversation_id), &json!({}));
    // each said to be 8 MB: three are past the 24 MB of base64 of a request, two are not
    for part in bed
        .facade
        .find("moqui.agent.AgentMessagePart")
        .unwrap()
        .eq("partKindEnumId", Value::string("AgpkToolResult"))
        .list()
        .unwrap()
        .into_values()
    {
        let mut data: Json = serde_json::from_str(&text_of(&part, "dataJson").unwrap()).unwrap();
        data["images"][0]["size"] = json!(8_000_000);
        let mut part = part;
        part.set("dataJson", Value::string(data.to_string()));
        part.update(&bed.facade).unwrap();
    }
    turn(&bed, Some(&conversation_id), &json!({}));
    let after = results(&bed);
    let shown: Vec<bool> = after.iter().map(|result| result["images"].is_array()).collect();
    assert_eq!(shown, [false, true, true, true]);
    assert!(after[0]["text"]
        .as_str()
        .unwrap()
        .contains("An older image, no longer shown"));
    assert_eq!(
        replayed(&bed),
        ["thought 0", "thought 6"],
        "the reasoning after it goes"
    );
    turn(&bed, Some(&conversation_id), &json!({}));
    assert_eq!(results(&bed)[..4], after[..]);
}

/// The form is each model's own: a change of one leaves the reasoning of its fallback.
#[test]
fn a_changed_form_strips_the_reasoning_of_its_own_model_only() {
    use crate::conf::{EndpointConf, ModelConf, ProtocolId, ReasoningLevel};
    use crate::provider::{Message, ReplayBag, ReplayItem};
    let target = |id: &str| crate::registry::Target {
        endpoint: EndpointConf::new(id, ProtocolId::ChatCompletions, "http://127.0.0.1:1234"),
        model: ModelConf::new(id, id, "claude-sonnet-5-5"),
        reasoning: ReasoningLevel::None,
        feature: None,
        fell_back_from: None,
    };
    let (mut first, fallback) = (target("first"), target("fallback"));
    let mut history = crate::window::History::default();
    let mut user = Message::user("Look");
    user.images = vec![ImageRef {
        artifact_id: "1".to_string(),
        part_seq: 1,
        name: "x".to_string(),
        media_type: "image/png".to_string(),
        width: 10,
        height: 10,
        size: 1,
        sha256: String::new(),
        gone: None,
    }];
    history.entries.push(crate::window::Entry::new(user, "M0", 1));
    for (seq, by) in [(2, &first), (3, &fallback)] {
        let mut reply = Message::assistant("Seen.");
        reply.replay = Some(ReplayBag {
            endpoint_id: by.endpoint.id.clone(),
            model_id: by.model.id.clone(),
            items: vec![ReplayItem::Fake { token: "t".to_string() }],
        });
        let mut entry = crate::window::Entry::new(reply, "M", seq);
        entry.metadata.insert(steady::FORM.to_string(), json!(steady::form(by)));
        history.entries.push(entry);
    }
    assert!(!steady::settle(&mut history, &first, &[]), "nothing changed");
    first.model.behavior.vision = Some(false);
    assert!(steady::settle(&mut history, &first, &[]));
    assert!(!steady::settle(&mut history, &fallback, &[]));
    let stripped: Vec<bool> = history.entries.iter().map(|entry| entry.reasoning_stripped).collect();
    assert_eq!(stripped, [false, true, false]);
}

/// A name from outside finds only an image of the same user and conversation, and a tool cannot give another's.
#[test]
fn a_stored_image_is_found_by_its_user_in_its_conversation_only() {
    let bed = bed("owner", "");
    let _entered = bed.ctx.enter();
    let resources = bed.factory.resource();
    let place = Place {
        user_id: USER,
        conversation_id: Some("C1"),
        run_id: None,
    };
    let image = store::store(resources, &bed.facade, &place, "plan.png", &png(40, 20)).unwrap();
    let find = |user: &str, conversation: &str| {
        store::of_conversation(&bed.facade, user, conversation, &image.reference()).unwrap()
    };
    assert_eq!(find(USER, "C1"), Some(image.clone()));
    assert_eq!(find("another", "C1"), None);
    assert_eq!(find(USER, "C2"), None);
    let given = || vec![ToolImage::Stored(image.clone())];
    let (kept, note) = store::keep(resources, &bed.facade, &place, given());
    assert!(kept.contains(&image) && note.is_empty(), "{note}");
    let elsewhere = Place {
        conversation_id: Some("C2"),
        ..place
    };
    let (kept, note) = store::keep(resources, &bed.facade, &elsewhere, given());
    assert!(kept.is_empty() && note.contains("not of this conversation"), "{note}");
}

/// An attached PDF on a server with no Chromium: a plain message, to its own user's conversation only.
#[test]
fn a_pdf_without_a_browser_says_what_to_do() {
    let bed = bed("pdf", "");
    let _entered = bed.ctx.enter();
    row(
        &bed.facade,
        "moqui.agent.AgentArtifact",
        &[
            ("agentArtifactId", "900"),
            ("artifactKind", "file"),
            ("conversationId", "C1"),
        ],
    );
    let data = json!({"userId": USER, "mediaType": "application/pdf", "fileName": "scan.pdf","location":"dbresource://scan.pdf","size":4}).to_string();
    let mut part = bed.facade.make_value("moqui.agent.AgentArtifactPart").unwrap();
    part.set("agentArtifactId", Value::string("900"));
    part.set("partSeq", Value::I64(1));
    part.set("dataJson", Value::string(data));
    part.create(&bed.facade).unwrap();
    let read = |user: &str| {
        let page = crate::tools::spill::Page {
            offset: 0,
            limit: 10,
            grep: None,
            budget: 0,
        };
        let resources = bed.factory.resource();
        crate::assist::pictures::read_attached(
            resources,
            &bed.facade,
            user,
            "C1",
            "F900",
            &page,
            &crate::provider::CancelToken::new(),
        )
    };
    assert!(read(USER).unwrap().is_none(), "unsent draft");
    let mut message = bed.facade.make_value(crate::run::MESSAGE).unwrap();
    for (key, value) in [
        ("agentMessageId", "pdf"),
        ("userId", USER),
        ("conversationId", "C2"),
        ("role", "user"),
    ] {
        message.set(key, Value::string(value));
    }
    message.create(&bed.facade).unwrap();
    let mut sent = bed.facade.make_value(crate::run::PART).unwrap();
    sent.set("agentMessageId", Value::string("pdf"));
    sent.set("partSeq", Value::I64(1));
    sent.set("partKindEnumId", Value::string("AgpkFile"));
    sent.set("fileLocation", Value::string("dbresource://scan.pdf"));
    sent.create(&bed.facade).unwrap();
    assert!(read(USER).unwrap().is_none(), "file part in another conversation");
    message.set("conversationId", Value::string("C1"));
    message.update(&bed.facade).unwrap();
    assert_eq!(read(USER).unwrap_err().code, "no_pdf_reader");
    assert!(read("another").unwrap().is_none());
}

/// Exercise the actual catalog, result writer, and next provider request. Document bodies are ephemeral.
#[test]
fn document_read_reaches_the_model_once_and_only_the_receipt_is_replayed() {
    let bed = bed("document", "");
    let _entered = bed.ctx.enter();
    let conversation = turn(&bed, None, &json!({}));
    let upload = crate::assist::files::attach(
        bed.factory.resource(),
        &bed.facade,
        USER,
        Some(&conversation),
        "values.txt",
        "text/plain",
        b"test-value-852",
    )
    .unwrap();
    let reference = upload["ref"].as_str().unwrap().to_owned();
    let field = reference.as_str();
    let legacy = |user: &str| {
        crate::assist::files::read_text(bed.factory.resource(), &bed.facade, user, &conversation, field).unwrap()
    };
    assert_eq!(legacy(USER), None, "legacy data cannot see an unsent draft");
    {
        let open = |user: &str, id: &str, reference: &str| {
            crate::assist::documents::open(&bed.facade, user, id, reference, None, false)
        };
        assert!(open(USER, &conversation, field).is_err(), "unsent draft");
        assert!(open(USER, &conversation, &field.replacen('F', "D", 1)).is_err());
        assert!(open(USER, "other", field).is_err());
        assert!(open("other", &conversation, field).is_err());
    }
    let result = Step::Tool {
        id: "read-file".into(),
        name: "run_tool".into(),
        arguments: json!({"name":"document_read", "parameters":{"ref":field}}).to_string(),
        pieces: 1,
    };
    let answer = || fake::Reply::steps(vec![Step::Text("Done.".into()), Step::Finish("stop".into())]);
    fake::script(
        &bed.endpoint,
        vec![
            fake::Reply::steps(vec![result, Step::Finish("tool_calls".into())]),
            answer(),
            answer(),
        ],
    );
    let send = |attachments| {
        let request = StartRequest {
            user_id: USER.into(),
            text: "Look again".into(),
            conversation_id: Some(conversation.clone()),
            attachments,
            ..StartRequest::default()
        };
        let started = start_run(&bed.factory, &request).unwrap();
        assert_eq!(
            wait_for(&bed.factory, &started.run_id, WAIT).unwrap(),
            RunState::Completed
        );
        fake::requests(&bed.endpoint).last().unwrap()["messages"].to_string()
    };
    let body = send(vec![upload]);
    assert!(body.contains("test-value-852"), "{body}");
    assert_eq!(legacy(USER).as_deref(), Some("test-value-852"));
    assert_eq!(legacy("other"), None);
    let history = send(vec![]);
    assert!(
        history.contains("documentRef") && !history.contains("test-value-852"),
        "{history}"
    );
}

/// `make_image` is refused to a user without the permission, and with it gives an image of the bound model, kept with the
/// conversation as a file that says a model made it.
#[test]
fn an_image_a_model_made_is_kept_with_its_conversation_and_says_so() {
    let bed = bed("make", "");
    let _entered = bed.ctx.enter();
    let model: &[(&str, &str)] = &[
        ("modelId", "make-image"),
        ("llmEndpointId", "local"),
        ("providerModel", "fake:image"),
    ];
    row(&bed.facade, "moqui.llm.LlmModel", model);
    let binding: &[(&str, &str)] = &[("featureId", "image"), ("modelId", "make-image")];
    row(&bed.facade, "moqui.llm.LlmFeatureBinding", binding);
    let ask = json!({"name": "make_image", "parameters": {"prompt": "A fox", "width": 512, "height": 256, "seed": 7}});
    let conversation_id = turn_of(&bed, None, "run_tool", &ask);
    let refused = results(&bed)[0]["text"].as_str().unwrap().to_string();
    assert!(refused.contains("not_permitted"), "{refused}");
    assert!(image_ids(&bed, &conversation_id).is_empty());

    let mut permission = bed.facade.make_value("moqui.security.UserGroup").unwrap();
    permission.set("userGroupId", Value::string("IMAGE_MAKERS"));
    permission.create(&bed.facade).unwrap();
    for (entity, field, id) in [
        ("moqui.security.UserGroupMember", "userId", USER),
        (
            "moqui.security.UserGroupPermission",
            "userPermissionId",
            crate::imagine::PERMISSION,
        ),
    ] {
        let mut value = bed.facade.make_value(entity).unwrap();
        value.set("userGroupId", Value::string("IMAGE_MAKERS"));
        value.set(field, Value::string(id));
        value.set("fromDate", moqui_core::user::now_value());
        value.create(&bed.facade).unwrap();
    }
    turn_of(&bed, Some(&conversation_id), "run_tool", &ask);
    let made = results(&bed)[1]["text"].as_str().unwrap().to_string();
    assert!(
        made.contains("Made, 512 by 256 pixels, seed 7, by fake:image"),
        "{made}"
    );
    let ids = image_ids(&bed, &conversation_id);
    assert_eq!(ids.len(), 1, "{made}");
    let history = crate::window::load(&bed.facade, &conversation_id).unwrap();
    let image = history.images().next().unwrap().clone();
    assert_eq!((image.width, image.height, image.name.as_str()), (512, 256, "A fox"));
    let (_, file) = store::rendition(bed.factory.resource(), &bed.facade, &image, 2576).unwrap();
    assert!(String::from_utf8_lossy(&file).contains("trainedAlgorithmicMedia"));
}
