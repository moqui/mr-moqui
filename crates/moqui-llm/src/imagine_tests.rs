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

//! Making images: the fake engine's image and its steps, an endpoint on loopback, and the server's call with its
//! refusals (no user, no permission, an external user, a transaction open, the quota, the bounds) and its `LlmCall`.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc;

use super::*;
use crate::conf::{EndpointConf, ModelConf, ProtocolId, ReasoningLevel};

const NONE: Call<'static> = Call {
    deadline: None,
    cancel: None,
    opened: None,
};

fn target(protocol: ProtocolId, url: &str, name: &str, config: Option<Json>) -> Target {
    let mut endpoint = EndpointConf::new("pictures", protocol, url);
    endpoint.local = protocol == ProtocolId::Local;
    endpoint.allow_private_network = true;
    let mut model = ModelConf::new("image-model", "pictures", name);
    model.api_config = config;
    Target {
        endpoint,
        model,
        reasoning: ReasoningLevel::None,
        feature: Some(FEATURE.to_string()),
        fell_back_from: None,
    }
}

fn making(prompt: &str) -> Making<'_> {
    Making {
        prompt,
        width: Some(320),
        height: Some(256),
        seed: Some(9),
        images: &[],
    }
}

fn decoded(png: &[u8]) -> ::image::RgbImage {
    ::image::load_from_memory(png).unwrap().into_rgb8()
}

#[test]
fn the_engine_s_image_comes_whole_after_its_steps_and_a_refused_step_stops_it() {
    let local = target(ProtocolId::Local, "", "fake:image", None);
    let mut steps = Vec::new();
    let made = make_with(
        &local,
        &making("A fox"),
        &mut |step, of| {
            steps.push((step, of));
            true
        },
        &NONE,
    )
    .unwrap()
    .unwrap();
    assert_eq!(steps, [(0, 4), (1, 4), (2, 4), (3, 4), (4, 4)]);
    assert_eq!((made.width, made.height, made.seed), (320, 256, Some(9)));
    assert_eq!((made.usage.output, made.estimated), (20 * 16, true));
    let image = decoded(&made.png);
    assert_eq!((image.dimensions(), image.get_pixel(3, 5).0), ((320, 256), [3, 5, 9]));
    let stopped = make_with(&local, &making("A fox"), &mut |step, _| step < 2, &NONE).unwrap();
    assert_eq!(stopped, None);
    let error = make_with(&local, &making(" "), &mut |_, _| true, &NONE).unwrap_err();
    assert_eq!(error.code.as_deref(), Some("invalid"));
}

/// A one-request endpoint answering `status` and `body`, handing back what it read.
fn endpoint(status: u16, body: String) -> (String, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut read = Vec::new();
        let mut buffer = [0; 4096];
        loop {
            let count = stream.read(&mut buffer).unwrap();
            read.extend_from_slice(&buffer[..count]);
            let text = String::from_utf8_lossy(&read).into_owned();
            let length = text.lines().find_map(|line| {
                line.to_ascii_lowercase()
                    .strip_prefix("content-length: ")?
                    .parse::<usize>()
                    .ok()
            });
            let whole = text.split_once("\r\n\r\n").map(|(_, body)| body.len());
            if count == 0 || whole.is_some_and(|body| body >= length.unwrap_or(0)) {
                sender.send(text).unwrap();
                break;
            }
        }
        let head = format!(
            "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        stream.write_all(head.as_bytes()).unwrap();
        stream.write_all(body.as_bytes()).unwrap();
    });
    (url, receiver)
}

#[test]
fn an_endpoint_s_image_is_written_again_with_this_server_s_mark() {
    let mut file = std::io::Cursor::new(Vec::new());
    ::image::RgbImage::from_pixel(64, 48, ::image::Rgb([1, 2, 3]))
        .write_to(&mut file, ::image::ImageFormat::Png)
        .unwrap();
    let encoded = base64::engine::general_purpose::STANDARD.encode(file.into_inner());
    let answer = json!({"data": [{"b64_json": encoded}], "usage": {"input_tokens": 11, "output_tokens": 272}});
    let (url, asked) = endpoint(200, answer.to_string());
    let remote = target(ProtocolId::ChatCompletions, &url, "gpt-image", None);
    let made = make_with(&remote, &making("A fox"), &mut |_, _| true, &NONE)
        .unwrap()
        .unwrap();
    assert_eq!(decoded(&made.png).get_pixel(0, 0).0, [1, 2, 3]);
    let marked = String::from_utf8_lossy(&made.png).contains("trainedAlgorithmicMedia");
    assert!(marked, "the file says that a model made it");
    assert_eq!((made.usage.input, made.usage.output, made.estimated), (11, 272, false));
    // the endpoint was sent no seed, so none is claimed
    assert_eq!(made.seed, None);
    let asked = asked.recv().unwrap();
    assert!(asked.starts_with("POST /v1/images/generations "), "{asked}");
    let body: Json = serde_json::from_str(asked.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(
        body,
        json!({"model": "gpt-image", "prompt": "A fox", "n": 1, "size": "320x256"})
    );
    let config = json!({"send_seed": true, "send_response_format": true});
    let body = request_body(&target(ProtocolId::Responses, "", "m", Some(config)), &making("A fox"));
    assert_eq!(
        (&body["seed"], &body["response_format"]),
        (&json!(9), &json!("b64_json"))
    );
}

/// A PNG of one colour.
fn plain(colour: [u8; 3]) -> Vec<u8> {
    let mut file = std::io::Cursor::new(Vec::new());
    ::image::RgbImage::from_pixel(40, 24, ::image::Rgb(colour))
        .write_to(&mut file, ::image::ImageFormat::Png)
        .unwrap();
    file.into_inner()
}

#[test]
fn images_to_edit_go_to_the_engine_and_to_an_endpoint_as_its_form() {
    let images = [plain([200, 0, 0]), plain([0, 0, 200])];
    let edit = Making {
        images: &images,
        ..making("Side by side")
    };
    let local = target(ProtocolId::Local, "", "fake:image", None);
    let made = make_with(&local, &edit, &mut |_, _| true, &NONE).unwrap().unwrap();
    let image = decoded(&made.png);
    assert_eq!(
        (image.get_pixel(0, 0).0, image.get_pixel(319, 0).0),
        ([200, 0, 0], [0, 0, 200])
    );

    let encoded = base64::engine::general_purpose::STANDARD.encode(plain([1, 2, 3]));
    let (url, asked) = endpoint(200, json!({"data": [{"b64_json": encoded}]}).to_string());
    let remote = target(ProtocolId::ChatCompletions, &url, "gpt-image", None);
    let made = make_with(&remote, &edit, &mut |_, _| true, &NONE).unwrap().unwrap();
    // 3 by 2 tokens an image, and the prompt's 3
    assert_eq!((made.usage.input, made.estimated), (15, true));
    let asked = asked.recv().unwrap();
    assert!(asked.starts_with("POST /v1/images/edits "), "{asked}");
    for part in [
        "name=\"image[]\"; filename=\"image2.png\"\r\nContent-Type: image/png",
        "name=\"size\"\r\n\r\n320x256\r\n",
        "name=\"n\"\r\n\r\n1\r\n",
    ] {
        assert!(asked.contains(part), "{part}");
    }
    let logged = logged_body(&remote, &edit);
    assert_eq!(
        logged["images"][0],
        json!({"type": "image/png", "bytes": images[0].len()})
    );
}

/// What an endpoint says is not taken on trust: a use past belief is counted here, an image with a transparent part is on
/// white, and its error's words and code stay on the call's row.
#[test]
fn an_endpoint_s_word_is_checked() {
    let answered = |image: ::image::DynamicImage| {
        let mut file = std::io::Cursor::new(Vec::new());
        image.write_to(&mut file, ::image::ImageFormat::Png).unwrap();
        let encoded = base64::engine::general_purpose::STANDARD.encode(file.into_inner());
        let usage = json!({"input_tokens": u64::MAX, "output_tokens": u64::MAX});
        let (url, _asked) = endpoint(
            200,
            json!({"data": [{"b64_json": encoded}], "usage": usage}).to_string(),
        );
        let remote = target(ProtocolId::ChatCompletions, &url, "m", None);
        make_with(&remote, &making("A fox"), &mut |_, _| true, &NONE)
    };
    let clear = ::image::RgbaImage::from_pixel(32, 16, ::image::Rgba([9, 9, 9, 0]));
    let made = answered(clear.into()).unwrap().unwrap();
    assert_eq!(decoded(&made.png).get_pixel(0, 0).0, [255; 3]);
    assert_eq!((made.usage.input, made.usage.output, made.estimated), (2, 2, true));
    let vast = answered(::image::GrayImage::new(4096, 4112).into()).unwrap_err();
    assert!(vast.message.contains("pixels, more than"), "{vast}");

    let body = json!({"error": {"code": "invalid", "message": "model at http://10.9.9.9 is down"}});
    let (url, _asked) = endpoint(500, body.to_string());
    let remote = target(ProtocolId::ChatCompletions, &url, "m", None);
    let error = make_with(&remote, &making("A fox"), &mut |_, _| true, &NONE).unwrap_err();
    let told = error_of(THING, &error);
    assert_eq!(told.code, "failed");
    assert!(
        told.message.contains("500") && !told.message.contains("10.9.9.9"),
        "{told}"
    );

    // a side given alone has the usual other one
    let tall = Making {
        height: Some(1536),
        ..Making::default()
    };
    assert_eq!(request_body(&remote, &tall)["size"], "1024x1536");
    assert_eq!(request_body(&remote, &Making::default()).get("size"), None);
}

#[test]
fn an_endpoint_s_url_refusal_and_broken_image_are_errors() {
    for (status, body, said) in [
        (
            200,
            json!({"data": [{"url": "https://a.example/x.png"}]}),
            "send_response_format",
        ),
        (200, json!({"data": []}), "no image"),
        (200, json!({"data": [{"b64_json": "bm90IGFuIGltYWdl"}]}), "was not read"),
        (
            400,
            json!({"error": {"message": "refused by policy"}}),
            "refused by policy",
        ),
    ] {
        let (url, _asked) = endpoint(status, body.to_string());
        let remote = target(ProtocolId::ChatCompletions, &url, "m", None);
        let error = make_with(&remote, &making("A fox"), &mut |_, _| true, &NONE).unwrap_err();
        assert!(error.message.contains(said), "{said}: {error}");
    }
}

const CONF: &str = r#"<moqui-conf><llm-facade enabled="true" default-timeout="30">
    <endpoint id="local" protocol="local" url="" local="true"/>
    <model id="painter" endpoint="local" name="fake:image"/>
    <endpoint id="away" protocol="chat-completions" url="http://127.0.0.1:9/v1" allow-insecure="true"/>
    <model id="away-painter" endpoint="away" name="m"/>
    <model id="slow-painter" endpoint="local" name="fake:image"><api-config>{"step_ms": 400}</api-config></model>
    BINDING
    <limits user-daily-tokens="50"/>
</llm-facade></moqui-conf>"#;

fn test_factory(binding: &str) -> (moqui_core::context::ExecutionContext, EntityFacade) {
    moqui_core::script::clear_context_stack();
    let context = ExecutionContextFactory::test_context_with_conf(&CONF.replace("BINDING", binding));
    let facade = moqui_core::testing::open();
    context.factory().set_entity(facade.clone());
    (context, facade)
}

/// A user whose group has `permissions`.
pub(crate) fn user(facade: &EntityFacade, user_id: &str, permissions: &[&str]) {
    let group = format!("{user_id}_GROUP");
    let mut rows = vec![
        (
            "moqui.security.UserAccount",
            vec![("userId", user_id), ("username", user_id)],
        ),
        ("moqui.security.UserGroup", vec![("userGroupId", group.as_str())]),
        (
            "moqui.security.UserGroupMember",
            vec![("userGroupId", group.as_str()), ("userId", user_id)],
        ),
    ];
    for permission in permissions {
        rows.push((
            "moqui.security.UserGroupPermission",
            vec![("userGroupId", group.as_str()), ("userPermissionId", permission)],
        ));
    }
    for (entity, fields) in rows {
        let mut row = facade.make_value(entity).unwrap();
        for (name, text) in fields {
            row.set(name, Value::string(text));
        }
        if entity.ends_with("Member") || entity.ends_with("Permission") {
            row.set("fromDate", moqui_core::user::now_value());
        }
        row.create(facade).unwrap();
    }
}

fn ask<'a>(user_id: &'a str) -> Ask<'a> {
    Ask {
        making: making("A fox"),
        user_id,
        purpose: "test",
        ..Ask::default()
    }
}

#[test]
fn an_image_for_a_user_is_kept_as_a_call_and_counts_against_their_quota() {
    let (context, facade) = test_factory(r#"<bind feature="image" model="painter"/>"#);
    let _entered = context.enter();
    user(&facade, "IMG_USER", &[PERMISSION]);
    let made = imagine(context.factory(), &ask("IMG_USER"), &mut |_, _| true)
        .unwrap()
        .unwrap();
    assert_eq!((made.model.as_str(), made.local), ("fake:image", true));
    let calls = facade
        .find("moqui.llm.LlmCall")
        .unwrap()
        .eq("userId", Value::string("IMG_USER"))
        .list()
        .unwrap();
    let number = |name: &str| {
        calls
            .iter()
            .next()
            .and_then(|call| call.get(name))
            .map(to_plain_string)
            .unwrap_or_default()
    };
    assert_eq!((calls.len(), number("outputTokens")), (1, "320".to_string()));
    assert_eq!(
        (number("clientId"), number("finishReason")),
        ("test".to_string(), "stop".to_string())
    );
    // the day's 50 tokens were spent by another
    let registry = crate::facade(context.factory()).registry(&facade);
    let mut spent = CallRecord::new(CallSource::Api, &registry.resolve_feature(FEATURE).unwrap());
    spent.user_id = Some("IMG_SPENT".to_string());
    spent.usage.input = 500;
    crate::usage::record_call(&facade, &Default::default(), &Default::default(), &spent).unwrap();
    user(&facade, "IMG_SPENT", &[PERMISSION]);
    let error = imagine(context.factory(), &ask("IMG_SPENT"), &mut |_, _| true).unwrap_err();
    assert_eq!(error.code, "quota", "{error}");
}

/// What a service or a script gives is counted before a byte of it is copied.
#[test]
fn images_given_to_a_service_are_a_few_files_bytes() {
    let list = |files: Vec<Value>| images_of(Some(&Value::List(files)));
    let small = || Value::Bytes(vec![1; 3]);
    assert_eq!(images_of(None).unwrap().len(), 0);
    assert_eq!(images_of(Some(&small())).unwrap(), [[1; 3]]);
    assert_eq!(list(vec![small(), small()]).unwrap().len(), 2);
    let half = || Value::Bytes(vec![0; making::MAX_IMAGES_BYTES / 2 + 1]);
    for wrong in [
        vec![small(), small(), small(), small(), small()],
        vec![half(), half()],
        vec![Value::string("a.png")],
    ] {
        assert_eq!(list(wrong).unwrap_err().code, "invalid");
    }
}

/// An image to edit is drawn again before it goes to a model: any kind the server reads is taken, and its file's own words
/// stay here.
#[test]
fn an_image_to_edit_is_drawn_again() {
    let mark = Mark {
        model: "taken at 52.1, 4.3",
        seed: None,
    };
    let told = making::png(&[9; 32 * 16 * 3], 32, 16, &mark).unwrap();
    let mut bitmap = std::io::Cursor::new(Vec::new());
    ::image::RgbImage::from_pixel(32, 16, ::image::Rgb([5, 6, 7]))
        .write_to(&mut bitmap, ::image::ImageFormat::Bmp)
        .unwrap();
    let drawn = redrawn(&[told.clone(), bitmap.into_inner()]).unwrap();
    let has = |bytes: &[u8]| String::from_utf8_lossy(bytes).contains("52.1");
    assert!(has(&told) && !has(&drawn[0]));
    making::check_images(&drawn).unwrap();
    assert_eq!(redrawn(&[b"no image".to_vec()]).unwrap_err().code, "invalid");
}

#[test]
fn an_image_is_refused_without_a_user_a_permission_a_model_or_a_free_thread() {
    let (context, facade) = test_factory("");
    let entered = context.enter();
    user(&facade, "IMG_FREE", &[PERMISSION]);
    let code = |ask: &Ask<'_>| {
        ExecutionContext::with_current(|ec| Arc::clone(ec.factory()))
            .map(|factory| imagine(&factory, ask, &mut |_, _| true).unwrap_err().code)
            .unwrap()
    };
    assert_eq!(code(&ask("IMG_FREE")), "notConfigured");
    drop(entered);
    drop((context, facade));

    let (context, facade) = test_factory(r#"<bind feature="image" model="slow-painter"/>"#);
    let _entered = context.enter();
    user(&facade, "IMG_FREE", &[PERMISSION]);
    user(&facade, "IMG_NONE", &[]);
    user(&facade, "IMG_EXT", &[PERMISSION, "EXTERNAL_USER"]);
    user(&facade, "IMG_SAM", &[PERMISSION, moqui_core::user::GUARDED_ACCOUNT]);
    assert_eq!(code(&ask("")), "refused");
    assert_eq!(code(&ask("IMG_NONE")), "refused");
    assert_eq!(code(&ask("IMG_EXT")), "refused");
    assert_eq!(code(&ask("IMG_SAM")), "refused");
    let wide = Ask {
        making: Making {
            width: Some(4096),
            ..making("A fox")
        },
        ..ask("IMG_FREE")
    };
    assert_eq!(code(&wide), "invalid");
    let short = Ask {
        timeout: Some(Duration::from_millis(100)),
        ..ask("IMG_FREE")
    };
    assert_eq!(code(&short), "timeout");
    let transactions = facade.transactions_for("moqui.llm.LlmCall").unwrap();
    transactions
        .run(moqui_core::transaction::TransactionAttribute::ForceNew, None, || {
            assert_eq!(code(&ask("IMG_FREE")), "refused");
            Ok::<(), Error>(())
        })
        .unwrap();
}

/// The words of a conversation held to one endpoint make an image there or here, and nowhere else.
#[test]
fn an_image_of_a_held_conversation_goes_no_further_than_its_endpoint() {
    let held = |model: &str, kept_to: &str| {
        let (context, facade) = test_factory(&format!(r#"<bind feature="image" model="{model}"/>"#));
        let _entered = context.enter();
        user(&facade, "IMG_HELD", &[PERMISSION]);
        let registry = crate::facade(context.factory()).registry(&facade);
        let kept_to = registry.resolve_model(kept_to, Default::default()).unwrap();
        let kept_to = run::wall::Place::of(&kept_to).endpoint;
        let ask = Ask {
            kept_to: Some(&kept_to),
            ..ask("IMG_HELD")
        };
        imagine(context.factory(), &ask, &mut |_, _| true)
            .map(|made| made.is_some())
            .map_err(|error| error.code)
    };
    assert_eq!(held("away-painter", "painter"), Err("refused"));
    assert_eq!(
        held("away-painter", "away-painter"),
        Err("failed"),
        "asked, and nothing listens"
    );
    assert_eq!(held("painter", "away-painter"), Ok(true));
}

/// Each call of a user by how it ended, with its output tokens.
pub(crate) fn finishes(facade: &EntityFacade, user_id: &str) -> Vec<(&'static str, u64)> {
    let calls = facade
        .find("moqui.llm.LlmCall")
        .unwrap()
        .eq("userId", Value::string(user_id))
        .list()
        .unwrap();
    let mut out: Vec<_> = calls
        .iter()
        .map(|call| {
            let text = |name: &str| call.get(name).map(to_plain_string).unwrap_or_default();
            let ends = ["canceled", "error", "stop"];
            let end = ends.into_iter().find(|end| *end == text("finishReason"));
            (end.unwrap_or("another"), text("outputTokens").parse().unwrap_or(0))
        })
        .collect();
    out.sort_unstable();
    out
}

/// A body let go ends a call that has no step to tell yet, and one stopped at a later step counts that share of its image.
#[test]
fn a_call_is_canceled_with_its_client_and_counts_the_steps_it_made() {
    let (context, facade) = test_factory(r#"<bind feature="image" model="slow-painter"/>"#);
    let _entered = context.enter();
    user(&facade, "IMG_GONE", &[PERMISSION]);
    let gone = CancelToken::new();
    let (_sender, receiver) = std::sync::mpsc::sync_channel::<Chunk<String>>(1);
    let ending = gone.clone();
    let body = MadeSource::new("an image", receiver, Vec::new(), STREAM_STALL).on_end(move || ending.cancel());
    assert!(!gone.is_canceled());
    drop(body);
    let started = Instant::now();
    let ask = Ask {
        cancel: Some(&gone),
        ..ask("IMG_GONE")
    };
    assert!(imagine(context.factory(), &ask, &mut |_, _| true).unwrap().is_none());
    assert!(started.elapsed() < Duration::from_millis(350), "before the first step");
    let ask = Ask { cancel: None, ..ask };
    let stopped = imagine(context.factory(), &ask, &mut |step, _| step < 1).unwrap();
    assert!(stopped.is_none());
    assert_eq!(finishes(&facade, "IMG_GONE"), [("canceled", 0), ("canceled", 80)]);
}

/// A service or a script that an agent's run calls holds to the endpoint its conversation is kept to, as the tool does.
#[test]
fn an_agents_run_keeps_its_conversation_s_words_wherever_it_asks_from() {
    let (context, facade) = test_factory(r#"<bind feature="image" model="away-painter"/>"#);
    let _entered = context.enter();
    user(&facade, "IMG_AGENT", &[PERMISSION]);
    for (entity, fields) in [
        (
            "moqui.agent.AgentDefinition",
            vec![("agentId", "assist"), ("agentName", "Assist")],
        ),
        (
            run::CONVERSATION,
            vec![("conversationId", "IMG_CONV"), ("sentToEndpoint", "elsewhere")],
        ),
        (
            run::CONVERSATION,
            vec![("conversationId", "IMG_PRIVATE"), ("isPrivate", "Y")],
        ),
        (
            "moqui.agent.AgentRun",
            vec![
                ("agentRunId", "IMG_PRIVATE_RUN"),
                ("conversationId", "IMG_PRIVATE"),
                ("agentId", "assist"),
            ],
        ),
        (
            "moqui.agent.AgentRun",
            vec![
                ("agentRunId", "IMG_RUN"),
                ("conversationId", "IMG_CONV"),
                ("agentId", "assist"),
            ],
        ),
    ] {
        let mut row = facade.make_value(entity).unwrap();
        for (name, text) in fields {
            row.set(name, Value::string(text));
        }
        row.create(&facade).unwrap();
    }
    let code = || {
        imagine(context.factory(), &ask("IMG_AGENT"), &mut |_, _| true)
            .unwrap_err()
            .code
    };
    assert_eq!(code(), "failed", "a person's own: asked, and nothing listens");
    let origin = |run_id: &str| moqui_core::context::AgentOrigin {
        agent_id: "assist".to_string(),
        run_id: Some(run_id.to_string()),
        withheld: None,
        floor_scope: None,
        mesh_session: None,
    };
    context.set_agent_origin(Some(origin("IMG_RUN")));
    assert_eq!(code(), "refused");
    // a run that is gone is held to local models, and this one is not
    context.set_agent_origin(Some(origin("NO_SUCH_RUN")));
    assert_eq!(code(), "notConfigured");
    // a private one's words make an image here, or where its user was told that they go
    context.set_agent_origin(Some(origin("IMG_PRIVATE_RUN")));
    assert_eq!(code(), "refused");
    let registry = crate::facade(context.factory()).registry(&facade);
    let away = registry.resolve_model("away-painter", Default::default()).unwrap();
    crate::private::make(&facade, "IMG_PRIVATE", Some(&away)).unwrap();
    assert_eq!(code(), "failed", "asked, and nothing listens");
    context.set_agent_origin(None);
}

#[test]
fn a_streamed_image_is_its_steps_a_line_each_then_the_image() {
    let (context, facade) = test_factory(r#"<bind feature="image" model="painter"/>"#);
    let entered = context.enter();
    user(&facade, "IMG_STREAM", &[PERMISSION]);
    let lines = |ask: &Ask<'_>| -> Vec<Json> {
        let (sender, receiver) = std::sync::mpsc::sync_channel(STREAM_LINES);
        stream_into(context.factory(), ask, &sender);
        drop(sender);
        let body: Vec<u8> = receiver.into_iter().flat_map(|chunk| chunk.unwrap()).collect();
        let body = String::from_utf8(body).unwrap();
        body.lines().map(|line| serde_json::from_str(line).unwrap()).collect()
    };
    let made = lines(&ask("IMG_STREAM"));
    let (last, steps) = made.split_last().unwrap();
    assert!(!steps.is_empty() && steps.iter().all(|line| line["steps"].as_u64() >= line["step"].as_u64()));
    let png = base64::engine::general_purpose::STANDARD
        .decode(last["image"].as_str().unwrap())
        .unwrap();
    assert!(png.starts_with(b"\x89PNG"));
    assert_eq!(last["mediaType"], "image/png");
    let refused = lines(&ask("IMG_NOBODY"));
    assert_eq!((refused.len(), refused[0]["reasonCode"].as_str()), (1, Some("refused")));

    // a client that went away stops the model at its first step, and what that used is counted
    let (sender, receiver) = std::sync::mpsc::sync_channel(STREAM_LINES);
    drop(receiver);
    stream_into(context.factory(), &ask("IMG_STREAM"), &sender);
    assert_eq!(finishes(&facade, "IMG_STREAM"), [("canceled", 0), ("stop", 320)]);
    drop(entered);
    drop((context, facade));
}
