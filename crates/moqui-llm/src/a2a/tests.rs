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

//! The A2A wire rules that need no database (ported from the Java `A2ACoreTests` and `A2AJsonRpcTests`): the
//! envelope, the version header, the strict one-of of parts with their caps, the configuration, the cursor, the error
//! shapes of both bindings, the advertised URL against forwarded headers, and the push URL checks. The tasks, streams,
//! idempotency, ownership, paging and push delivery over HTTP are `crates/moqui-host/tests/it/a2a.rs`.

use serde_json::json;

use super::card::{base_url_of, valid_base_url};
use super::jsonrpc::envelope;
use super::types::{self, check_version, parse_config, parse_message, parse_push, A2aError, Cursor, PartLimits};
use super::{Caller, Origin};
use crate::conf::LlmConf;
use crate::run::RunState;

const LIMITS: PartLimits = PartLimits {
    max_parts: 3,
    max_part_bytes: 16,
};

fn user(parts: serde_json::Value) -> serde_json::Value {
    json!({"messageId": "m1", "role": "ROLE_USER", "parts": parts})
}

#[test]
fn the_envelope_keeps_its_id_and_takes_no_batch() {
    let (id, method, params) = envelope(br#"{"jsonrpc":"2.0","id":7,"method":"GetTask"}"#).unwrap();
    assert_eq!((id, method.as_str(), params), (json!(7), "GetTask", json!({})));
    let (id, _, _) = envelope(br#"{"jsonrpc":"2.0","id":"a-1","method":"GetTask","params":{"id":"x"}}"#).unwrap();
    assert_eq!(id, json!("a-1"));
    let code = |body: &[u8]| envelope(body).unwrap_err().1.code;
    assert_eq!(code(br#"{"jsonrpc":"#), -32700);
    assert_eq!(code(br#"[{"jsonrpc":"2.0","id":4,"method":"GetTask"}]"#), -32600);
    assert_eq!(code(br#""text""#), -32600);
    assert_eq!(code(br#"{"jsonrpc":"1.0","id":1,"method":"GetTask"}"#), -32600);
    assert_eq!(code(br#"{"jsonrpc":"2.0","id":1}"#), -32600);
    assert_eq!(code(br#"{"jsonrpc":"2.0","id":{},"method":"GetTask"}"#), -32600);
    let (id, error) = envelope(br#"{"jsonrpc":"2.0","id":3,"method":"GetTask","params":[1]}"#).unwrap_err();
    assert_eq!(
        (id, error.code),
        (json!(3), -32602),
        "the id of a request read so far is kept"
    );
}

#[test]
fn the_version_header_is_strict() {
    assert!(check_version(Some("1.0")).is_ok());
    assert!(check_version(Some(" 1.0.2 ")).is_ok());
    for refused in [None, Some(""), Some("0.3"), Some("1.1"), Some("2.0"), Some("1.0.x")] {
        assert_eq!(check_version(refused).unwrap_err().code, -32009, "{refused:?}");
    }
}

#[test]
fn a_part_is_exactly_one_of_text_raw_url_and_data() {
    let message = parse_message(
        Some(&user(json!([{"text": "hi"}, {"data": {"a": 1}}, {"data": null}]))),
        LIMITS,
    )
    .unwrap();
    assert_eq!(message.text, "hi\n{\"a\":1}\nnull", "a null data part is JSON null");
    assert_eq!(message.data, Some(json!({"a": 1})));
    let refused = |parts: serde_json::Value| parse_message(Some(&user(parts)), LIMITS).unwrap_err();
    assert_eq!(refused(json!([{"text": "a", "data": 1}])).code, -32602);
    assert_eq!(refused(json!([{}])).code, -32602);
    assert_eq!(refused(json!([])).code, -32602);
    assert_eq!(refused(json!([{"text": 1}])).code, -32602);
    assert_eq!(
        refused(json!([{"text": "a"}, {"text": "b"}, {"text": "c"}, {"text": "d"}])).code,
        -32602,
        "max parts"
    );
    assert_eq!(
        refused(json!([{"text": "seventeen bytes!!"}])).code,
        -32602,
        "max part bytes"
    );
    // SEC-AI-85: the parts together are held to the limit too, not only each one
    assert_eq!(
        refused(json!([{"text": "twelve bytes"}, {"text": "twelve bytes"}])).code,
        -32602,
        "max message bytes"
    );
    assert_eq!(refused(json!([{"raw": "not base64!"}])).code, -32602);
    assert_eq!(
        refused(json!([{"url": "https://example.com/x"}])).code,
        -32602,
        "only this server's content"
    );
    assert_eq!(refused(json!([{"text": "a", "mediaType": 3}])).code, -32602);
    let raw = parse_message(Some(&user(json!([{"raw": "aGVsbG8=", "filename": "a.txt"}]))), LIMITS).unwrap();
    assert_eq!(raw.text, "[Attached file a.txt, 5 bytes, not kept]");
    let url = parse_message(Some(&user(json!([{"url": "dbresource://a/b.txt"}]))), LIMITS).unwrap();
    assert_eq!(url.locations, ["dbresource://a/b.txt"]);
    // a message has an id and is the user's
    let no_id = json!({"role": "ROLE_USER", "parts": [{"text": "a"}]});
    assert_eq!(parse_message(Some(&no_id), LIMITS).unwrap_err().code, -32602);
    let agent = json!({"messageId": "m", "role": "ROLE_AGENT", "parts": [{"text": "a"}]});
    assert_eq!(parse_message(Some(&agent), LIMITS).unwrap_err().code, -32602);
    let blank = json!({"messageId": "m", "role": "ROLE_USER", "parts": [{"text": "a"}], "taskId": " "});
    assert_eq!(parse_message(Some(&blank), LIMITS).unwrap_err().code, -32602);
}

#[test]
fn the_configuration_is_checked_before_a_task_is_made() {
    assert_eq!(
        parse_config(Some(&json!({"acceptedOutputModes": ["image/png"]})))
            .unwrap_err()
            .code,
        -32005
    );
    let config = parse_config(Some(&json!({"acceptedOutputModes": ["text/plain"], "historyLength": 2,
        "returnImmediately": true, "taskPushNotificationConfig": {"url": "https://hooks.example.com/a", "token": "t"}})))
    .unwrap();
    assert_eq!(config.history_length, Some(2));
    assert!(config.return_immediately);
    assert_eq!(config.push.unwrap().token.as_deref(), Some("t"));
    assert_eq!(
        parse_config(Some(&json!({"historyLength": -1}))).unwrap_err().code,
        -32602
    );
    let push = parse_push(&json!({"taskId": "t1", "url": "https://h.example.com",
        "authentication": {"scheme": "Bearer", "credentials": "s3cret"}}))
    .unwrap();
    assert_eq!(
        push.authentication,
        Some(("Bearer".to_string(), Some("s3cret".to_string())))
    );
    // a 1.0 draft's nested config
    let nested =
        parse_push(&json!({"taskId": "t1", "pushNotificationConfig": {"url": "https://h.example.com"}})).unwrap();
    assert_eq!(nested.url, "https://h.example.com");
    assert_eq!(parse_push(&json!({"taskId": "t1"})).unwrap_err().code, -32602);
}

#[test]
fn the_list_cursor_round_trips_and_refuses_what_it_did_not_make() {
    let cursor = Cursor {
        submitted: 1_792_500_000_123,
        run_id: "100042".to_string(),
    };
    assert_eq!(Cursor::decode(Some(&cursor.encode())).unwrap(), Some(cursor));
    assert_eq!(Cursor::decode(Some("")).unwrap(), None);
    assert_eq!(Cursor::decode(Some("not-a-token")).unwrap_err().code, -32602);
    let foreign = base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, r#"{"offset":5}"#);
    assert_eq!(Cursor::decode(Some(&foreign)).unwrap_err().code, -32602);
    assert_eq!(types::page_size(Some(&json!(0))).unwrap_err().code, -32602);
    assert_eq!(types::page_size(Some(&json!(101))).unwrap_err().code, -32602);
    assert_eq!(types::page_size(Some(&json!("7"))).unwrap(), 7, "a query parameter");
    assert_eq!(types::page_size(None).unwrap(), 50);
    assert_eq!(
        types::state_filter(Some(&json!("TASK_STATE_WORKING"))).unwrap(),
        Some(RunState::Working)
    );
    assert_eq!(types::state_filter(Some(&json!("working"))).unwrap_err().code, -32602);
    assert_eq!(
        types::timestamp_millis(Some(&json!("2026-10-22T10:00:00Z")), "t").unwrap(),
        Some(1_792_663_200_000)
    );
    assert_eq!(types::rfc3339(1_792_663_200_000), "2026-10-22T10:00:00Z");
}

/// A model a caller names that is not there, or is turned off, is INVALID_PARAMS with its reason (400 in HTTP+JSON), as
/// a service refuses it, not an internal error the caller tries again; a model left incomplete in the configuration,
/// and any other failure, stays "Internal error" with its cause in the log alone.
#[test]
fn a_model_the_caller_named_that_cannot_be_used_is_invalid_params_and_a_fault_stays_internal() {
    use super::Failure;
    let conf = r#"<moqui-conf><llm-facade><endpoint id="far" protocol="fake"/>
            <model id="far-off" endpoint="far" name="o" disabled="true"/>
            <model id="astray" endpoint="nowhere" name="a"/>
        </llm-facade></moqui-conf>"#;
    let registry = crate::registry::Registry::from_conf(&LlmConf::from_conf_text(conf).unwrap());
    let said = |error: &moqui_lib::error::Error| match Failure::of(error, "a test") {
        Failure::A2a(error) => error,
        Failure::Reply(reply) => panic!("a reply, not an A2A error: {}", reply.body),
    };
    let named = |model: &str| {
        said(
            &registry
                .resolve_model(model, crate::conf::ReasoningLevel::None)
                .unwrap_err(),
        )
    };
    let unknown = named("nope");
    assert_eq!(unknown, A2aError::invalid_params("model nope is not configured"));
    assert_eq!(unknown.http_status(), (400, "INVALID_ARGUMENT"));
    assert_eq!(named("far-off"), A2aError::invalid_params("model far-off is disabled"));
    assert_eq!(named("astray"), A2aError::internal());
    assert_eq!(
        said(&moqui_lib::error::Error::new("the database did not answer")),
        A2aError::internal()
    );
    // the caller reads a refusal's message alone, not a script's stack or the other indented diagnostic lines
    let staged: moqui_lib::error::Error = moqui_core::context::Error::of_kind(
        moqui_core::context::ErrorKind::NotFound,
        "no agent a9\n    at find (Agents.js:7:3)\n    Rust: a2a.rs:12",
    )
    .into();
    assert_eq!(said(&staged), A2aError::invalid_params("no agent a9"));
    // a tarpit is still said in the plain shape
    let tarpit: moqui_lib::error::Error =
        moqui_core::context::Error::of_kind(moqui_core::context::ErrorKind::Tarpit, "too many").into();
    assert!(matches!(Failure::of(&tarpit, "a test"), Failure::Reply(reply) if reply.status == 429));
}

#[test]
fn errors_have_the_shape_of_each_binding_and_never_the_cause() {
    let error = A2aError::task_not_found("t9");
    assert_eq!(
        error.to_rpc(),
        json!({"code": -32001, "message": "Task t9 was not found", "data": [{"@type": "type.googleapis.com/google.rpc.ErrorInfo",
            "reason": "TASK_NOT_FOUND", "domain": "a2a-protocol.org", "metadata": {}}]})
    );
    assert_eq!(error.to_rest()["error"]["code"], 404);
    assert_eq!(error.to_rest()["error"]["status"], "NOT_FOUND");
    assert_eq!(
        A2aError::not_cancelable("TASK_STATE_COMPLETED").http_status(),
        (400, "FAILED_PRECONDITION")
    );
    assert_eq!(A2aError::version("v").reason(), "VERSION_NOT_SUPPORTED");
    let internal = A2aError::internal();
    assert_eq!((internal.code, internal.message.as_str()), (-32603, "Internal error"));
    assert_eq!(internal.http_status().0, 500);
}

#[test]
fn the_advertised_url_takes_forwarded_headers_only_when_trusted() {
    let conf = |extra: &str| {
        LlmConf::from_conf_text(&format!(
            r#"<moqui-conf><llm-facade enabled="true"><a2a enabled="true" {extra}/></llm-facade></moqui-conf>"#
        ))
        .unwrap()
        .a2a
    };
    let forwarded = Origin {
        https: false,
        believed: true,
        host: Some("internal:8080".to_string()),
        forwarded_proto: Some("https".to_string()),
        forwarded_host: Some("agents.example.com, proxy.local".to_string()),
        forwarded_port: None,
    };
    let root = || "http://configured:9000".to_string();
    assert_eq!(
        base_url_of(&conf(""), &forwarded, root),
        "http://internal:8080",
        "not trusted"
    );
    assert_eq!(
        base_url_of(&conf(r#"trust-forwarded-headers="true""#), &forwarded, root),
        "https://agents.example.com"
    );
    // the headers of a peer the client-ip-header conf does not believe are not read, whatever the a2a conf says
    let unbelieved = Origin {
        believed: false,
        ..forwarded.clone()
    };
    assert_eq!(
        base_url_of(&conf(r#"trust-forwarded-headers="true""#), &unbelieved, root),
        "http://internal:8080"
    );
    assert_eq!(
        base_url_of(&conf(r#"public-url="https://a2a.example.com/""#), &forwarded, root),
        "https://a2a.example.com"
    );
    // a host header that is not a plain host is never advertised
    let injected = Origin {
        host: Some("evil.com/\r\nx".to_string()),
        ..Origin::default()
    };
    assert_eq!(base_url_of(&conf(""), &injected, root), "http://configured:9000");
    let bad_forward = Origin {
        believed: true,
        forwarded_host: Some("a b".to_string()),
        host: Some("[::1]:8080".to_string()),
        ..Origin::default()
    };
    assert_eq!(
        base_url_of(&conf(r#"trust-forwarded-headers="true""#), &bad_forward, root),
        "http://[::1]:8080"
    );
    for bad in [
        "ftp://x",
        "https://u@x",
        "https://x?q",
        "https://x#f",
        "https://x//y",
        "https:// x",
        "",
    ] {
        assert_eq!(valid_base_url(bad), None, "{bad}");
    }
    assert_eq!(
        valid_base_url("https://x.example.com/base/").as_deref(),
        Some("https://x.example.com/base")
    );
}

#[test]
fn push_urls_name_a_host_and_no_user() {
    use super::push::scheme_host;
    assert_eq!(
        scheme_host("https://Hooks.Example.com:8443/a?b=1"),
        Some(("https".to_string(), "hooks.example.com".to_string()))
    );
    assert_eq!(
        scheme_host("http://[::1]:9/x").map(|(_, host)| host).as_deref(),
        Some("::1")
    );
    for bad in [
        "ftp://x/",
        "https://user@x/",
        "https://x/#frag",
        "mailto:x",
        "https:///x",
        "https://x y/",
    ] {
        assert_eq!(scheme_host(bad), None, "{bad}");
    }
    let context = moqui_core::context::ExecutionContextFactory::test_context();
    let refused = |url: &str| {
        super::push::check_url(context.factory(), url)
            .err()
            .map(|err| err.message)
    };
    assert_eq!(refused("https://hooks.example.com:8443/a"), None);
    assert_eq!(refused("https://hooks.example.com./a"), None);
    for (url, why) in [
        ("https://hooks.example.com:99999/a", "a number from 1 to 65535"),
        ("https://hooks.example.com:0/a", "a number from 1 to 65535"),
        ("https://hooks.example.com:x/a", "a number from 1 to 65535"),
        ("https://localhost./a", "a public address"),
        ("https://hooks.localhost./a", "a public address"),
        ("https://127.0.0.1./a", "a public address"),
    ] {
        assert!(refused(url).is_some_and(|text| text.contains(why)), "{url}");
    }
}

/// The host decides whether a request's transport is secure (`secure_transport`, tested in the host); a request it
/// marks not secure that carries credentials is refused before they are looked at.
#[test]
fn credentials_need_tls_a_believed_proxy_or_loopback() {
    use std::net::IpAddr;
    let public: IpAddr = "203.0.113.7".parse().unwrap();
    moqui_core::script::clear_context_stack();
    let context = moqui_core::context::ExecutionContextFactory::test_context_with_conf(
        r#"<moqui-conf><llm-facade enabled="true"><a2a enabled="true"/></llm-facade></moqui-conf>"#,
    );
    let _entered = context.enter();
    let request = super::HttpRequest {
        method: "POST".to_string(),
        headers: vec![("authorization".to_string(), "Basic YW5uOm1vcXVp".to_string())],
        secure: false,
        client_ip: public.to_string(),
        ..super::HttpRequest::default()
    };
    let refused = super::authenticate(context.factory(), &request).unwrap_err();
    assert_eq!(refused.status, 403, "{}", refused.body);
    assert!(refused.body.contains("plain HTTP"), "{}", refused.body);
    let anonymous = super::HttpRequest {
        secure: true,
        ..super::HttpRequest::default()
    };
    let challenged = super::authenticate(context.factory(), &anonymous).unwrap_err();
    assert_eq!(challenged.status, 401);
    assert!(challenged.headers.iter().any(|(name, _)| name == "www-authenticate"));
}

#[test]
fn the_card_lists_no_openid_connect_while_jwts_are_not_accepted() {
    moqui_core::script::clear_context_stack();
    let context = moqui_core::context::ExecutionContextFactory::test_context_with_conf(
        r#"<moqui-conf><llm-facade enabled="true"><a2a enabled="true"><security oidc-issuer="https://id.example.com"/></a2a></llm-facade></moqui-conf>"#,
    );
    let _entered = context.enter();
    let reply = super::card::public(context.factory(), &Origin::default());
    let card: serde_json::Value = serde_json::from_str(&reply.body).unwrap();
    assert_eq!(reply.status, 200, "{card}");
    assert!(card["securitySchemes"].get("oidc").is_none(), "{card}");
    assert!(!reply.body.contains("openIdConnect"), "{card}");
    assert!(card["securitySchemes"]["bearer"].is_object());
}

#[test]
fn the_head_of_each_config_goes_first_and_only_when_due() {
    use super::push::{due_heads, Waiting};
    let row = |config: &str, delivery: &str, next: i64| Waiting {
        config_id: config.to_string(),
        delivery_id: delivery.to_string(),
        next,
    };
    // a: its head waits for a retry, so nothing after it goes; b: its head is due; c: due
    let waiting = [
        row("a", "1", 500),
        row("a", "2", 0),
        row("b", "3", 0),
        row("b", "4", 0),
        row("c", "5", 90),
    ];
    let heads: Vec<String> = due_heads(&waiting, 100)
        .into_iter()
        .map(|head| head.delivery_id)
        .collect();
    assert_eq!(heads, ["3", "5"]);
    assert!(due_heads(&waiting, 50).iter().all(|head| head.delivery_id == "3"));
}

#[test]
fn a_restarted_step_replaces_the_streamed_text() {
    use super::ops::{Follow, Projector};
    let facade = moqui_core::testing::open();
    let mut projector = Projector::new(Follow {
        run_id: "r1".to_string(),
        context_id: "c1".to_string(),
        base_url: "http://localhost".to_string(),
        after: 0,
        close_on_pause: true,
        text: true,
    });
    let mut project = |event: &str, payload: serde_json::Value| projector.project(&facade, event, &payload).unwrap();
    let (first, ends) = project(
        "text.chunk",
        json!({"messageId": "m", "part": 0, "offset": 0, "text": "Wrong "}),
    );
    assert!(!ends);
    assert_eq!(
        first[0]["artifactUpdate"]["append"], false,
        "a message's first chunk replaces"
    );
    let (more, _) = project(
        "text.chunk",
        json!({"messageId": "m", "part": 0, "offset": 6, "text": "answer"}),
    );
    assert_eq!(more[0]["artifactUpdate"]["append"], true);
    let (restart, ends) = project(
        "step.restart",
        json!({"messageId": "m", "attempt": 2, "reason": "retry"}),
    );
    assert!(!ends);
    assert_eq!(
        restart,
        [
            json!({"artifactUpdate": {"taskId": "r1", "contextId": "c1", "append": false, "lastChunk": false,
            "artifact": {"artifactId": "response", "name": "response", "parts": [{"text": ""}]}}})
        ],
        "the restarted call's text is void"
    );
    let (again, _) = project(
        "text.chunk",
        json!({"messageId": "m", "part": 0, "offset": 0, "text": "Right."}),
    );
    assert_eq!(again[0]["artifactUpdate"]["append"], false);
    assert!(project("run.done", json!({})).1);
}

/// A push config is read or deleted only through its own task and by its own user: the id of another task's config,
/// or of another user's, given with the caller's own task is not found (the lookup by id once ignored the task and the
/// user, `EntityFind::one` dropping them beside the full key).
#[test]
fn a_push_config_is_found_only_through_its_own_task_and_user() {
    use super::ops::Ctx;
    use super::{push, Failure};
    let context =
        moqui_core::context::ExecutionContextFactory::test_context_with_conf("<moqui-conf><llm-facade/></moqui-conf>");
    let facade = moqui_core::testing::open();
    context.factory().set_entity(facade.clone());
    let _entered = context.enter();
    let row = |entity: &str, fields: &[(&str, &str)]| {
        let mut value = facade.make_value(entity).unwrap();
        for (field, text) in fields {
            value.set(*field, moqui_lib::object::Value::string(*text));
        }
        value.create(&facade).unwrap();
    };
    for (run_id, user_id) in [("task-ann", "ann"), ("task-ann-2", "ann"), ("task-bob", "bob")] {
        row(
            "moqui.agent.AgentRun",
            &[
                ("agentRunId", run_id),
                ("userId", user_id),
                ("surfaceEnumId", "AgsfA2a"),
                ("statusId", "AgrWorking"),
            ],
        );
        row(
            "moqui.agent.AgentPushConfig",
            &[
                ("pushConfigId", &format!("push-{run_id}")),
                ("agentRunId", run_id),
                ("userId", user_id),
                ("url", "https://hooks.example.com/a"),
            ],
        );
    }
    let ann = Caller {
        user_id: "ann".to_string(),
        base_url: "https://moqui.example.com".to_string(),
        agents: None,
        credential: None,
    };
    let ctx = Ctx::new(context.factory(), &ann).unwrap();
    let ask = |task: &str, config: &str| json!({"taskId": task, "id": config});
    let not_found = |result: Result<serde_json::Value, Failure>| match result {
        Err(Failure::A2a(error)) => error.code,
        Err(Failure::Reply(_)) => panic!("a reply, not an A2A error"),
        Ok(found) => panic!("found {found}"),
    };
    let Ok(own) = push::get_op(&ctx, &ask("task-ann", "push-task-ann")) else {
        panic!("the own config was not found");
    };
    assert_eq!(own["id"], "push-task-ann", "{own}");
    // another task's config of the same user, and another user's config, through the caller's own task
    assert_eq!(
        not_found(push::get_op(&ctx, &ask("task-ann", "push-task-ann-2"))),
        -32001
    );
    assert_eq!(not_found(push::get_op(&ctx, &ask("task-ann", "push-task-bob"))), -32001);
    // another user's task is not found at all
    assert!(push::get_op(&ctx, &ask("task-bob", "push-task-bob")).is_err());
    // and none of them can be deleted that way
    assert_eq!(
        not_found(push::delete_op(&ctx, &ask("task-ann", "push-task-bob"))),
        -32001
    );
    let still = facade
        .find("moqui.agent.AgentPushConfig")
        .unwrap()
        .eq("pushConfigId", moqui_lib::object::Value::string("push-task-bob"))
        .one()
        .unwrap();
    assert!(still.is_some(), "bob's config is still there");
}

/// The in-memory bed of the agent tests below: two agents on the `a2a` surface, `gone` (not `exposeA2a`) and `open`
/// (exposed), and for each a context and a working task of ann's.
fn agent_bed() -> (moqui_core::context::ExecutionContext, moqui_core::entity::EntityFacade) {
    let context =
        moqui_core::context::ExecutionContextFactory::test_context_with_conf("<moqui-conf><llm-facade/></moqui-conf>");
    let facade = moqui_core::testing::open();
    context.factory().set_entity(facade.clone());
    let row = |entity: &str, fields: &[(&str, &str)]| {
        let mut value = facade.make_value(entity).unwrap();
        for (field, text) in fields {
            value.set(*field, moqui_lib::object::Value::string(*text));
        }
        value.create(&facade).unwrap();
    };
    for (agent, exposed) in [("gone", "N"), ("open", "Y")] {
        row(
            "moqui.agent.AgentDefinition",
            &[("agentId", agent), ("surfaces", "a2a"), ("exposeA2a", exposed)],
        );
        row(
            "moqui.agent.AgentConversation",
            &[
                ("conversationId", &format!("conv-{agent}")),
                ("userId", "ann"),
                ("agentId", agent),
                ("surfaceEnumId", "AgsfA2a"),
            ],
        );
        row(
            "moqui.agent.AgentRun",
            &[
                ("agentRunId", &format!("task-{agent}")),
                ("conversationId", &format!("conv-{agent}")),
                ("userId", "ann"),
                ("agentId", agent),
                ("surfaceEnumId", "AgsfA2a"),
                ("statusId", "AgrWorking"),
            ],
        );
    }
    (context, facade)
}

/// The message of a refused send, which must be an A2A error.
fn refused(ctx: &super::ops::Ctx<'_>, message: serde_json::Value) -> String {
    match super::ops::send(ctx, &json!({ "message": message })) {
        Err(super::Failure::A2a(error)) => error.message,
        Err(super::Failure::Reply(reply)) => panic!("a reply, not an A2A error: {}", reply.body),
        Ok(sent) => panic!("sent to task {}", sent.task.run.run_id),
    }
}

/// SEC-AI-84: an agent withdrawn from A2A (`exposeA2a` off) takes no message through a context or a task made with
/// it before: both are checked against the exposed agents as a new task's agent is.
#[test]
fn an_agent_withdrawn_from_a2a_takes_no_message_through_an_old_context_or_task() {
    let (context, _facade) = agent_bed();
    let _entered = context.enter();
    let ann = Caller {
        user_id: "ann".to_string(),
        base_url: "https://moqui.example.com".to_string(),
        agents: None,
        credential: None,
    };
    let ctx = super::ops::Ctx::new(context.factory(), &ann).unwrap();
    let to_context = refused(
        &ctx,
        json!({"messageId": "m1", "role": "ROLE_USER", "parts": [{"text": "hi"}], "contextId": "conv-gone"}),
    );
    assert!(to_context.contains("no agent gone"), "{to_context}");
    let to_task = refused(
        &ctx,
        json!({"messageId": "m2", "role": "ROLE_USER", "parts": [{"text": "hi"}], "taskId": "task-gone"}),
    );
    assert!(to_task.contains("no agent gone"), "{to_task}");
}

/// SEC-AI-86: an `LlmApiClient`'s `allowedAgents` bound the agents of the caller's new tasks, old contexts and tasks,
/// and the extended card.
#[test]
fn a_clients_allowed_agents_bound_contexts_tasks_and_the_card() {
    let (context, facade) = agent_bed();
    let _entered = context.enter();
    let limited = Caller {
        user_id: "ann".to_string(),
        base_url: "https://moqui.example.com".to_string(),
        agents: Some(vec!["other".to_string()]),
        credential: None,
    };
    let ctx = super::ops::Ctx::new(context.factory(), &limited).unwrap();
    for message in [
        json!({"messageId": "m1", "role": "ROLE_USER", "parts": [{"text": "hi"}], "contextId": "conv-open"}),
        json!({"messageId": "m3", "role": "ROLE_USER", "parts": [{"text": "hi"}], "metadata": {"agentId": "open"}}),
    ] {
        let why = refused(&ctx, message.clone());
        assert!(why.contains("no agent open"), "{message}: {why}");
    }
    // a task of an agent the client does not allow is not found, through a message, a get or the list
    let why = refused(
        &ctx,
        json!({"messageId": "m2", "role": "ROLE_USER", "parts": [{"text": "hi"}], "taskId": "task-open"}),
    );
    assert!(why.contains("task-open was not found"), "{why}");
    assert!(super::ops::owned(&ctx, "task-open").is_err());
    let listed = |ctx: &super::ops::Ctx<'_>| -> Vec<String> {
        let Ok(page) = super::ops::list(ctx, &json!({})) else {
            panic!("the list failed");
        };
        page["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|task| task["id"].as_str().map(str::to_string))
            .collect()
    };
    assert!(listed(&ctx).is_empty(), "{:?}", listed(&ctx));
    let open_only = Caller {
        agents: Some(vec!["open".to_string()]),
        credential: None,
        ..limited.clone()
    };
    let open_ctx = super::ops::Ctx::new(context.factory(), &open_only).unwrap();
    assert_eq!(listed(&open_ctx), vec!["task-open".to_string()]);
    assert!(super::ops::owned(&open_ctx, "task-open").is_ok());
    let skills = |caller: &Caller| -> Vec<String> {
        super::card::extended(context.factory(), &facade, caller).unwrap()["skills"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|skill| skill["id"].as_str().map(str::to_string))
            .collect()
    };
    assert_eq!(skills(&limited), vec!["moqui".to_string()], "only the generic skill");
    let any = Caller {
        agents: None,
        credential: None,
        ..limited.clone()
    };
    assert_eq!(skills(&any), vec!["open".to_string()]);

    // an agent offered by a permission (usePermissionId) is for those who hold it
    let mut agent = facade
        .find("moqui.agent.AgentDefinition")
        .unwrap()
        .eq("agentId", moqui_lib::object::Value::string("open"))
        .one()
        .unwrap()
        .unwrap();
    agent.set("usePermissionId", moqui_lib::object::Value::string("TestOffer"));
    agent.update(&facade).unwrap();
    assert_eq!(skills(&any), vec!["moqui".to_string()]);
    let any_ctx = super::ops::Ctx::new(context.factory(), &any).unwrap();
    let why = refused(
        &any_ctx,
        json!({"messageId": "m4", "role": "ROLE_USER", "parts": [{"text": "hi"}], "metadata": {"agentId": "open"}}),
    );
    assert!(why.contains("no agent open"), "{why}");
    crate::run::test_support::grant(&facade, "ann", "TestOffer");
    assert_eq!(skills(&any), vec!["open".to_string()]);
}

/// SEC-AI-86: `authenticate` reads the `LlmApiClient` rows of the credential: one with the `a2a` scope gives the
/// caller its `allowedAgents`, a disabled one is refused, and a key whose rows are for the gateway only is bounded by
/// its account's permissions alone.
#[test]
fn authenticate_takes_the_a2a_client_of_the_key() {
    moqui_core::script::clear_context_stack();
    let context = moqui_core::context::ExecutionContextFactory::test_context_with_conf(
        r#"<moqui-conf><llm-facade enabled="true"><a2a enabled="true"/></llm-facade></moqui-conf>"#,
    );
    let facade = moqui_core::testing::open();
    context.factory().set_entity(facade.clone());
    let _entered = context.enter();
    let row = |entity: &str, fields: &[(&str, &str)]| {
        let mut value = facade.make_value(entity).unwrap();
        for (field, text) in fields {
            value.set(*field, moqui_lib::object::Value::string(*text));
        }
        value.create(&facade).unwrap();
    };
    row(
        "moqui.security.UserAccount",
        &[("userId", "ann"), ("username", "ann"), ("userFullName", "Ann")],
    );
    row(
        "moqui.security.UserGroup",
        &[("userGroupId", "A2A"), ("description", "A2A")],
    );
    row(
        "moqui.security.UserGroupMember",
        &[("userGroupId", "A2A"), ("userId", "ann"), ("fromDate", "1265184000000")],
    );
    for permission in ["A2aServerUse", "AgentUse"] {
        row(
            "moqui.security.UserGroupPermission",
            &[
                ("userGroupId", "A2A"),
                ("userPermissionId", permission),
                ("fromDate", "1265184000000"),
            ],
        );
    }
    moqui_core::user::internal_login_user("ann").unwrap();
    let key = moqui_core::user::get_login_key(None).unwrap();
    moqui_core::user::logout().unwrap();
    let hash = moqui_core::user::hash_login_key(&key).unwrap();
    let request = super::HttpRequest {
        method: "POST".to_string(),
        headers: vec![("authorization".to_string(), format!("Bearer {key}"))],
        secure: true,
        client_ip: "127.0.0.1".to_string(),
        ..super::HttpRequest::default()
    };
    let set = |scopes: &str, disabled: &str| {
        let mut client = facade
            .find("moqui.llm.LlmApiClient")
            .unwrap()
            .eq("llmApiClientId", moqui_lib::object::Value::string("A2A_CLIENT"))
            .disable_authz()
            .one()
            .unwrap()
            .unwrap();
        client.set("scopes", moqui_lib::object::Value::string(scopes));
        client.set("disabled", moqui_lib::object::Value::string(disabled));
        client.update(&facade).unwrap();
    };
    let agents_of = || {
        let answer = super::authenticate(context.factory(), &request);
        let _ = moqui_core::user::logout();
        answer.map(|caller| caller.agents).map_err(|reply| reply.status)
    };
    assert_eq!(agents_of(), Ok(None), "no client names the key");
    row(
        "moqui.llm.LlmApiClient",
        &[
            ("llmApiClientId", "A2A_CLIENT"),
            ("userId", "ann"),
            ("loginKey", &hash),
            ("scopes", "gateway"),
            ("limitAgents", "Y"),
        ],
    );
    row(
        "moqui.llm.LlmApiClientAgent",
        &[("llmApiClientId", "A2A_CLIENT"), ("agentId", "assist")],
    );
    assert_eq!(agents_of(), Ok(None), "a gateway client bounds the gateway only");
    set("gateway,a2a", "N");
    assert_eq!(agents_of(), Ok(Some(vec!["assist".to_string()])));
    set("gateway,a2a", "Y");
    assert_eq!(agents_of(), Err(403), "a disabled client");

    // what goes on after the request stands as long as the request would be let in
    set("gateway,a2a", "N");
    let access = super::authenticate(context.factory(), &request).unwrap().access();
    moqui_core::user::logout().unwrap();
    let kept = super::access::Access::of_json("ann", access.credential_json().as_ref());
    let stands = || {
        let now = access.stands(context.factory()).unwrap();
        assert_eq!(
            kept.stands(context.factory()).unwrap(),
            now,
            "as a push config keeps it"
        );
        now
    };
    assert!(stands());
    set("gateway,a2a", "Y");
    assert!(!stands(), "a disabled client");
    set("gateway,a2a", "N");
    assert!(stands());
    // a push config goes with the key it was made with, and its waiting notification with it
    let settings = json!({"access": access.credential_json()}).to_string();
    row(
        "moqui.agent.AgentPushConfig",
        &[
            ("pushConfigId", "PUSH_KEPT"),
            ("agentRunId", "NO_RUN"),
            ("userId", "ann"),
            ("url", "https://hooks.example.com/a"),
            ("authenticationJson", &settings),
        ],
    );
    row(
        "moqui.agent.AgentPushDelivery",
        &[
            ("agentPushDeliveryId", "PUSH_WAITING"),
            ("pushConfigId", "PUSH_KEPT"),
            ("payloadJson", "{}"),
            ("nextAttemptDate", "1265184000000"),
        ],
    );
    let key_row = facade
        .find("moqui.security.UserLoginKey")
        .unwrap()
        .eq("loginKey", moqui_lib::object::Value::string(&hash))
        .disable_authz();
    let mut key_row = key_row.one().unwrap().unwrap();
    key_row.set(
        "thruDate",
        moqui_core::user::stamp_value(crate::run::now_millis() - 1000),
    );
    key_row.update(&facade).unwrap();
    assert!(!stands(), "a key that ended");
    assert_eq!(super::push::tick(context.factory()).unwrap(), 0);
    for entity in ["moqui.agent.AgentPushConfig", "moqui.agent.AgentPushDelivery"] {
        assert_eq!(
            facade.find(entity).unwrap().disable_authz().count().unwrap(),
            0,
            "{entity}"
        );
    }
}

#[test]
fn a_browser_origin_is_allowed_only_as_an_exact_https_origin_the_conf_lists() {
    let list = " https://App.Example.com , https://tools.example.org:8443,https://*.example.net, http://plain.example";
    // compared as origins: case and the default port do not matter, the port does
    assert!(super::origin_listed(list, "https://app.example.com"));
    assert!(super::origin_listed(list, "https://app.example.com:443"));
    assert!(super::origin_listed(list, "https://tools.example.org:8443"));
    assert!(!super::origin_listed(list, "https://tools.example.org"));
    // no wildcard, no http, no path or credentials in an origin, nothing for an empty list or a null origin
    assert!(!super::origin_listed(list, "https://a.example.net"));
    assert!(!super::origin_listed(list, "http://plain.example"));
    assert!(!super::origin_listed(list, "https://app.example.com/page"));
    assert!(!super::origin_listed(list, "https://user@app.example.com"));
    assert!(!super::origin_listed("", "https://app.example.com"));
    assert!(!super::origin_listed(list, "null"));
}

/// A worker that keeps to local models, under an agent elsewhere that another system called: its run and conversation are
/// no task and no context of that caller, read, listed, messaged, followed or canceled, and that it waits for the owner is
/// on the task of its manager, with the link and no word of what it found.
#[test]
fn a_workers_run_is_no_task_and_what_it_waits_for_is_on_its_managers() {
    use crate::provider::fake;
    use crate::run::model::tests::{bed, ended, set, until, USER};
    use crate::run::tasks::tests::{calls, give, run_of, tasks_of, waits};
    const SECRET: &str = "PAYROLL-7730";
    let bed = bed(
        "a2aw",
        r#"<bind feature="assist" model="NAME-a"/><bind feature="explore" model="NAME-near" local-only="true"/>"#,
    );
    let _entered = bed.ctx.enter();
    // the worker's agent too may be called for itself
    for (agent, field, value) in [
        ("assist", "surfaces", "drawer,a2a"),
        ("assist", "exposeA2a", "Y"),
        ("explore", "surfaces", "drawer,a2a"),
        ("explore", "exposeA2a", "Y"),
    ] {
        set(&bed, "moqui.agent.AgentDefinition", ("agentId", agent), field, value);
    }
    let reply = fake::Reply::text;
    fake::script(
        "a2aw-a",
        vec![
            calls(&[give("explore")]),
            reply("Asked."),
            reply("Still."),
            reply("Done"),
        ],
    );
    fake::script("a2aw-near", vec![reply(&format!("It is {SECRET}."))]);
    let caller = Caller {
        user_id: USER.to_string(),
        base_url: "https://moqui.example.com".to_string(),
        agents: None,
        credential: None,
    };
    let ctx = super::ops::Ctx::new(&bed.factory, &caller).unwrap();
    let message = |more: serde_json::Value| {
        let mut message = json!({"messageId": format!("m{more}"), "role": "ROLE_USER", "parts": [{"text": "Look"}]});
        message
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        json!({ "message": message })
    };
    let Ok(sent) = super::ops::send(&ctx, &message(json!({"metadata": {"agentId": "assist"}}))) else {
        panic!("not sent");
    };
    let run_id = sent.task.id().to_string();
    // the answer to a send that waits comes once the owner is asked, not at the end of the wait
    let began = std::time::Instant::now();
    let minute = std::time::Duration::from_secs(60);
    super::ops::wait_settled(&bed.factory, &sent.task, &caller.base_url, minute, &|| false).unwrap();
    assert!(began.elapsed() < minute / 2, "{:?}", began.elapsed());
    until(|| {
        waits(&bed, &run_id)
            && !crate::run::tasks::waiting(&bed.facade, vec![moqui_lib::object::Value::string(&run_id)])
                .unwrap()
                .is_empty()
    });

    let list = |params: serde_json::Value| super::ops::list(&ctx, &params).unwrap_or_default();
    let all = list(json!({"includeArtifacts": true}));
    let ids: Vec<&str> = all["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|task| task["id"].as_str())
        .collect();
    assert_eq!((ids, &all["totalSize"]), (vec![run_id.as_str()], &json!(1)));
    let status = &all["tasks"][0]["status"];
    let link = format!(
        "https://moqui.example.com/qapps?assist={}&assistTask={}",
        run_of(&bed, &run_id).conversation_id,
        tasks_of(&bed, &run_id)[0].task_id
    );
    assert_eq!(status["state"], "TASK_STATE_AUTH_REQUIRED", "{status}");
    assert_eq!(status["message"]["parts"][1]["data"]["url"], json!(link), "{status}");
    assert!(status["message"]["parts"][0]["text"]
        .as_str()
        .unwrap()
        .contains("Look, explore"));

    let worker = run_of(&bed, &tasks_of(&bed, &run_id)[0].child_run_id);
    let of_worker = json!({"id": worker.run_id});
    assert!(super::ops::get(&ctx, &of_worker).is_err());
    assert!(super::ops::cancel(&ctx, &of_worker).is_err());
    assert!(super::ops::subscribe(&ctx, &of_worker).is_err());
    assert!(super::push::create_op(&ctx, &json!({"taskId": worker.run_id, "url": "https://h.example.com"})).is_err());
    assert_eq!(list(json!({"contextId": worker.conversation_id}))["totalSize"], 0);
    for to in [
        json!({"taskId": worker.run_id}),
        json!({"contextId": worker.conversation_id}),
    ] {
        assert!(super::ops::send(&ctx, &message(to.clone())).is_err(), "{to}");
    }

    // a stream from the start shows the same, and no word of the worker's either
    let mut seen = Vec::new();
    let follow = super::ops::Follow {
        after: 0,
        text: true,
        close_on_pause: true,
        ..super::ops::Follow::of(&sent.task, &caller.base_url)
    };
    super::ops::follow(&bed.factory, &follow, None, &|| false, &mut |update| {
        seen.extend(update);
        true
    })
    .unwrap();
    let last = seen.last().unwrap().to_string();
    assert!(
        last.contains("TASK_STATE_AUTH_REQUIRED") && last.contains(&link),
        "{last}"
    );
    assert!(!format!("{seen:?}{all}").contains(SECRET));

    crate::run::cancel_run(&bed.factory, &run_id, None).unwrap();
    ended(&bed, &run_id);
}
