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

use base64::Engine as _;

use super::*;

fn refused(kind: Kind, body: Json) -> (u16, Json) {
    let reply = prepare(kind, body.to_string().as_bytes()).unwrap_err();
    (reply.status, serde_json::from_str(&reply.body).unwrap())
}

pub(super) fn target() -> Target {
    Target {
        endpoint: crate::conf::EndpointConf::new("e", ProtocolId::ChatCompletions, "http://127.0.0.1:9"),
        model: crate::conf::ModelConf::new("m", "e", "provider-name"),
        reasoning: ReasoningLevel::None,
        feature: None,
        fell_back_from: None,
    }
}

/// A request is the API's reading of it (moqui-ml-api's `request`, which tests its allowlists): its model is the alias,
/// its effort the reasoning level, and its refusal the reply in OpenAI's shape.
#[test]
fn a_request_is_read_by_the_api_with_its_alias_and_level() {
    let ok = prepare(
        Kind::Chat,
        json!({"model": " fast ", "messages": [{"role": "user", "content": "hi"}], "reasoning_effort": "xhigh"})
            .to_string()
            .as_bytes(),
    )
    .unwrap();
    assert_eq!((ok.alias.as_str(), ok.level), ("fast", Some(ReasoningLevel::Max)));
    let (status, body) = refused(
        Kind::Chat,
        json!({"model": "fast", "messages": [{"role": "user"}], "base_url": "http://x"}),
    );
    assert_eq!(
        (status, body["error"]["code"].as_str(), body["error"]["param"].as_str()),
        (400, Some("unsupported_parameter"), Some("base_url"))
    );
}

/// A client's `prompt_cache_key`: the upstream body carries it as the client sent it (no patch makes one); to a model
/// that keys its prompt cache by it (`prompt-cache-key="true"`, a remote helper) it goes in the caller's own namespace,
/// so two callers' equal keys, and a key equal to one of the server's own conversation ids, never meet; to another
/// model it goes as it came.
#[test]
fn a_clients_cache_key_is_put_in_the_callers_namespace() {
    let mut target = target();
    let caller = |user: &str, client: Option<&str>| Caller {
        user_id: user.to_string(),
        client: client.map(|id| Client {
            client_id: id.to_string(),
            aliases: Vec::new(),
            daily_tokens: None,
            daily_cost: None,
            requests_per_minute: None,
        }),
    };
    let sent = |target: &Target, extra: Json, caller: &Caller| {
        let mut request = json!({"model": "fast", "messages": [{"role": "user", "content": "hi"}]});
        if let (Json::Object(request), Json::Object(extra)) = (&mut request, extra) {
            request.extend(extra);
        }
        let prepared = prepare(Kind::Chat, request.to_string().as_bytes()).unwrap();
        let mut body = upstream_body(&prepared, target, prepared.level);
        namespace_cache_key(&mut body, target, caller);
        body.get("prompt_cache_key").cloned()
    };
    let ann = caller("ANN", Some("C1"));
    let key = json!({"prompt_cache_key": "100250"});
    // no flag: as the client gave it, and none for none
    assert_eq!(sent(&target, key.clone(), &ann), Some(json!("100250")));
    assert_eq!(sent(&target, json!({}), &ann), None);

    target.model.behavior.prompt_cache_key = Some(true);
    let ann_key = sent(&target, key.clone(), &ann).unwrap();
    let ann_key = ann_key.as_str().unwrap();
    assert!(ann_key.starts_with("sha256:") && ann_key.len() == 39, "{ann_key}");
    // not the server's own conversation 100250, as the provider sends it
    assert_ne!(ann_key, crate::provider::chat_completions::cache_key_of("100250"));
    assert_eq!(
        sent(&target, key.clone(), &ann),
        Some(json!(ann_key)),
        "the same caller and key: the same"
    );
    for other in [
        caller("BOB", Some("C1")),
        caller("ANN", Some("C2")),
        caller("ANN", None),
    ] {
        assert_ne!(sent(&target, key.clone(), &other), Some(json!(ann_key)), "{other:?}");
    }
    // a caller with no key has a namespace of its own too
    let none = sent(&target, json!({}), &ann).unwrap();
    assert_ne!(none, json!(ann_key));
    assert_ne!(sent(&target, json!({}), &caller("BOB", None)), Some(none));
}

#[test]
fn the_upstream_body_takes_the_provider_name_the_shared_patches_and_clamped_limits() {
    let mut target = target();
    target.model.api_config = Some(json!({"messages": "not this", "stream_options": {"x": 1}, "seed": 7}));
    target.model.max_output = Some(2000);
    target.model.reasoning.insert(
        ReasoningLevel::High,
        json!({"chat_template_kwargs": {"enable_thinking": true}}),
    );
    let prepared = prepare(
        Kind::Chat,
        json!({"model": "fast", "messages": [{"role": "user", "content": "hi"}], "stream": true,
            "reasoning_effort": "high", "max_tokens": 100000, "max_completion_tokens": 50})
        .to_string()
        .as_bytes(),
    )
    .unwrap();
    let body = upstream_body(&prepared, &target, prepared.level);
    assert_eq!(body["model"], "provider-name");
    assert_eq!(
        body["messages"][0]["content"], "hi",
        "a patch cannot change the messages"
    );
    assert_eq!(body["seed"], 7);
    assert_eq!(body["chat_template_kwargs"]["enable_thinking"], true);
    assert_eq!(
        body["stream_options"],
        json!({"include_usage": true}),
        "the gateway's stream options win"
    );
    assert_eq!(
        (body["max_tokens"].as_u64(), body["max_completion_tokens"].as_u64()),
        (Some(2000), Some(50))
    );
    let whole = upstream_body(&prepared, &target, None);
    assert!(whole.get("chat_template_kwargs").is_none());
    let responses = prepare(
        Kind::Responses,
        json!({"model": "m", "input": "x"}).to_string().as_bytes(),
    )
    .unwrap();
    assert_eq!(upstream_body(&responses, &target, None)["store"], false);
    // the reserve: the prompt estimated and the clamped output limit, else the model's
    assert_eq!(prepared.max_output(&target), 2000);
    assert_eq!(responses.max_output(&target), 2000);
    assert!(prepared.reserve(&target).tokens > 2000);
    target.model.max_output = None;
    assert_eq!(responses.max_output(&target), 0);
}

#[test]
fn upstream_errors_reach_the_caller_without_their_detail() {
    let mut error = ProviderError::new(
        ErrorClass::Network,
        "error sending request for url (http://10.1.2.3:8000/v1/chat/completions): connection refused",
    );
    let reply = upstream_error(&error, "m");
    assert_eq!(reply.status, 502);
    assert!(!reply.body.contains("10.1.2.3"), "{}", reply.body);
    error.class = ErrorClass::BadRequest;
    error.status = Some(422);
    error.message = "model x at http://10.1.2.3 is not loaded".to_string();
    let reply = upstream_error(&error, "m");
    assert_eq!(reply.status, 422);
    assert!(
        !reply.body.contains("10.1.2.3") && reply.body.contains("HTTP 422"),
        "{}",
        reply.body
    );
    error.class = ErrorClass::RateLimited;
    error.retry_after = Some(Duration::from_secs(7));
    let reply = upstream_error(&error, "m");
    assert_eq!(reply.status, 429);
    assert!(reply
        .headers
        .iter()
        .any(|(name, value)| name == "retry-after" && value == "7"));
}

#[test]
fn routes_and_methods() {
    assert_eq!(route("GET", "/models").unwrap(), Route::Models);
    assert_eq!(route("GET", "/models/fast").unwrap(), Route::Model("fast".to_string()));
    assert_eq!(route("POST", "/chat/completions").unwrap(), Route::Call(Kind::Chat));
    assert_eq!(route("GET", "/chat/completions").unwrap_err().status, 405);
    assert_eq!(route("POST", "/completions").unwrap_err().status, 404);
    assert_eq!(route("POST", "/files").unwrap_err().status, 404);
}

#[test]
fn a_usage_chunk_is_known_and_output_is_counted() {
    assert!(is_usage_chunk(r#"{"choices":[],"usage":{"prompt_tokens":3}}"#));
    assert!(!is_usage_chunk(r#"{"choices":[{"delta":{}}],"usage":null}"#));
    assert!(!is_usage_chunk("[DONE]"));
    let mut outcome = Outcome::default();
    note_events(
        &[
            ProviderEvent::Text {
                index: 0,
                delta: "Hello".to_string(),
            },
            ProviderEvent::ToolArgs {
                index: 0,
                delta: "{}".to_string(),
            },
        ],
        &mut outcome,
    );
    assert_eq!(outcome.output_chars, 7);
    assert!(outcome.usage.is_zero());
}

/// Six gateway calls admitted at once, the callers from `caller_of`, against `limits`: how many were admitted, and the
/// statuses of those refused. The admitted ones hold their reservations until all six are answered.
fn admit_race(
    facade: &EntityFacade,
    limits: &crate::conf::LimitsConf,
    caller_of: &dyn Fn(usize) -> Caller,
) -> (usize, Vec<u16>) {
    let reserve = Reserve {
        tokens: 1000,
        cost: Decimal::ZERO,
    };
    let barrier = Arc::new(std::sync::Barrier::new(6));
    let handles: Vec<_> = (0..6)
        .map(|index| {
            let (facade, limits, reserve, caller) = (facade.clone(), limits.clone(), reserve.clone(), caller_of(index));
            let barrier = Arc::clone(&barrier);
            std::thread::spawn(move || {
                barrier.wait();
                let open = |_: &str| -> Result<Held, Reply> { Ok(Box::new(())) };
                admit(
                    &facade,
                    &limits,
                    &caller,
                    "fast",
                    &reserve,
                    Duration::from_secs(60),
                    &open,
                )
            })
        })
        .collect();
    let results: Vec<_> = handles.into_iter().map(|handle| handle.join().unwrap()).collect();
    let refused: Vec<u16> = results
        .iter()
        .filter_map(|result| result.as_ref().err().map(|reply| reply.status))
        .collect();
    (results.len() - refused.len(), refused)
}

/// Concurrent gateway calls of one user, and of one API client, whose remaining quota fits one call's reserve: one is
/// admitted and holds its reservation while its call runs, the others get 429 (plans/archive/High-Level-Review.md HL-030).
#[test]
fn one_of_concurrent_gateway_calls_takes_the_room_left() {
    let facade = moqui_core::testing::open();
    let limits = crate::conf::LimitsConf {
        user_daily_tokens: 1500,
        ..crate::conf::LimitsConf::default()
    };
    let (admitted, refused) = admit_race(&facade, &limits, &|_| Caller {
        user_id: "GU1".to_string(),
        client: None,
    });
    assert_eq!(admitted, 1, "{refused:?}");
    assert!(refused.iter().all(|status| *status == 429), "{refused:?}");
    // a client's daily limit, its users each with room of their own
    let (admitted, refused) = admit_race(&facade, &limits, &|index| Caller {
        user_id: format!("GU2-{index}"),
        client: Some(Client {
            client_id: "GC1".to_string(),
            aliases: Vec::new(),
            daily_tokens: Some(1500),
            daily_cost: None,
            requests_per_minute: None,
        }),
    });
    assert_eq!(admitted, 1, "{refused:?}");
    assert!(refused.iter().all(|status| *status == 429), "{refused:?}");
}

/// With `require-client` on, an account's key needs an `LlmApiClient`; a key made for the gateway alone
/// (`create#UserScopedKey`) is its own client, which no admin could make a row for without the key.
#[test]
fn require_client_takes_a_gateway_scoped_key_as_its_own_client() {
    moqui_core::script::clear_context_stack();
    let context = moqui_core::context::ExecutionContextFactory::test_context_with_conf(
        r#"<moqui-conf><llm-facade enabled="true"><gateway enabled="true" require-client="true"/></llm-facade></moqui-conf>"#,
    );
    let facade = moqui_core::testing::open();
    context.factory().set_entity(facade.clone());
    let _entered = context.enter();
    for (entity, fields) in [
        (
            "moqui.security.UserAccount",
            &[("userId", "GW_ANN"), ("username", "ann.gw")][..],
        ),
        ("moqui.security.UserGroup", &[("userGroupId", "GW_USERS")][..]),
        (
            "moqui.security.UserGroupMember",
            &[("userGroupId", "GW_USERS"), ("userId", "GW_ANN")][..],
        ),
        (
            "moqui.security.UserGroupPermission",
            &[("userGroupId", "GW_USERS"), ("userPermissionId", "LlmGatewayUse")][..],
        ),
    ] {
        let mut row = facade.make_value(entity).unwrap();
        for (name, text) in fields {
            row.set(*name, Value::string(*text));
        }
        if entity.ends_with("Member") || entity.ends_with("Permission") {
            row.set("fromDate", moqui_core::user::now_value());
        }
        row.create(&facade).unwrap();
    }
    moqui_core::user::internal_login_user("ann.gw").unwrap();
    let account_key = moqui_core::user::get_login_key(None).unwrap();
    let scoped_key = moqui_core::user::get_scoped_key("gateway", "dev instance").unwrap();
    moqui_core::user::logout().unwrap();
    let request = |key: &str| HttpRequest {
        method: "GET".to_string(),
        headers: vec![("authorization".to_string(), format!("Bearer {key}"))],
        secure: true,
        client_ip: "127.0.0.1".to_string(),
        ..HttpRequest::default()
    };

    let refused = authenticate(context.factory(), &facade, &request(&account_key)).unwrap_err();
    assert_eq!(refused.status, 403, "{}", refused.body);
    assert!(refused.body.contains("client_required"), "{}", refused.body);
    moqui_core::user::logout().unwrap();

    let caller = authenticate(context.factory(), &facade, &request(&scoped_key)).unwrap();
    assert_eq!((caller.user_id.as_str(), caller.client), ("GW_ANN", None));
    moqui_core::user::logout().unwrap();
}

/// A `multipart/form-data` body with `boundary`: the text `fields`, then each file of `files` (field, type, bytes).
fn form(boundary: &str, fields: &[(&str, &str)], files: &[(&str, &str, &[u8])]) -> Vec<u8> {
    let mut body = Vec::new();
    for (name, value) in fields {
        body.extend_from_slice(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes(),
        );
    }
    for (name, kind, bytes) in files {
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"; filename=\"a.bin\"\r\nContent-Type: {kind}\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(bytes);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    body
}

const FORM_TYPE: &str = "multipart/form-data; boundary=XyZ";

/// A second of a 440 Hz tone as a 16 kHz WAV.
fn wav() -> Vec<u8> {
    let pcm: Vec<i16> = (0..16_000)
        .map(|at| (8000.0 * (std::f32::consts::TAU * 440.0 * at as f32 / 16_000.0).sin()) as i16)
        .collect();
    moqui_audio::wav::write(&pcm, 16_000)
}

fn form_refused(content_type: Option<&str>, body: &[u8], max: u64) -> (u16, Json) {
    let reply = prepare_transcription(content_type, body, max).unwrap_err();
    (reply.status, serde_json::from_str(&reply.body).unwrap())
}

/// A transcription form: its fields checked and kept as JSON, the audio's type found by its bytes, and every way a form
/// is refused (not multipart, a bad boundary, no file, two files, too large, too many parts, a long field, a field the
/// gateway does not pass, a bad language or format).
#[test]
fn a_transcription_form_is_read_with_its_limits() {
    let audio = wav();
    let body = form(
        "XyZ",
        &[
            ("model", " stt "),
            ("language", "en"),
            ("prompt", "Moqui"),
            ("response_format", "verbose_json"),
            ("temperature", "0.2"),
            ("timestamp_granularities[]", "segment"),
            ("timestamp_granularities[]", "word"),
        ],
        &[("file", "application/octet-stream", &audio)],
    );
    let prepared = prepare_transcription(Some(FORM_TYPE), &body, 1_000_000).unwrap();
    assert_eq!((prepared.kind, prepared.alias.as_str()), (Kind::Transcriptions, "stt"));
    assert_eq!(prepared.prompt_chars, 5);
    assert_eq!(prepared.fields["language"], "en");
    assert_eq!(prepared.fields["temperature"], 0.2);
    assert_eq!(prepared.fields["timestamp_granularities"], json!(["segment", "word"]));
    let file = prepared.audio.as_ref().unwrap();
    assert_eq!(
        (file.bytes.len(), file.media_type.as_deref()),
        (audio.len(), Some("audio/wav"))
    );
    assert!(file.local_readable());
    // the reserve counts the audio, at a token a kilobyte, with the prompt
    assert!(prepared.reserve(&target()).tokens >= audio.len() as u64 / 1000);
    // an mp3 by its signature, which only an endpoint takes; a part's declared type is kept but not believed
    let body = form("XyZ", &[("model", "stt")], &[("file", "audio/wav", b"ID3\x04 an mp3")]);
    let mp3 = prepare_transcription(Some(FORM_TYPE), &body, 1_000_000).unwrap();
    let mp3 = mp3.audio.as_ref().unwrap();
    assert_eq!(
        (mp3.media_type.as_deref(), mp3.declared.as_str()),
        (Some("audio/mpeg"), "audio/wav")
    );
    assert!(!mp3.local_readable());
    let body = form("XyZ", &[("model", "stt")], &[("file", "audio/mpeg", b"not really mp3")]);
    let unknown = prepare_transcription(Some(FORM_TYPE), &body, 1_000_000).unwrap();
    assert_eq!(unknown.audio.as_ref().unwrap().media_type, None);

    let good = |fields: &[(&str, &str)]| form("XyZ", fields, &[("file", "audio/wav", &audio)]);
    let (status, body) = form_refused(Some("application/json"), &good(&[("model", "stt")]), 1_000_000);
    assert_eq!((status, body["error"]["code"].as_str()), (400, Some("invalid_value")));
    let (_, body) = form_refused(Some("multipart/form-data"), &good(&[("model", "stt")]), 1_000_000);
    assert_eq!(body["error"]["code"], "invalid_multipart", "no boundary: {body}");
    let (_, body) = form_refused(
        Some("multipart/form-data; boundary=Other"),
        &good(&[("model", "stt")]),
        1_000_000,
    );
    assert_eq!(body["error"]["code"], "invalid_multipart", "another boundary: {body}");
    let mut cut = good(&[("model", "stt")]);
    cut.truncate(cut.len() - 10);
    let (_, body) = form_refused(Some(FORM_TYPE), &cut, 1_000_000);
    assert_eq!(
        body["error"]["code"], "invalid_multipart",
        "no closing boundary: {body}"
    );
    let (_, body) = form_refused(Some(FORM_TYPE), &form("XyZ", &[("model", "stt")], &[]), 1_000_000);
    assert_eq!(
        (body["error"]["code"].as_str(), body["error"]["param"].as_str()),
        (Some("invalid_value"), Some("file"))
    );
    let two = form(
        "XyZ",
        &[("model", "stt")],
        &[("file", "audio/wav", &audio), ("file", "audio/wav", &audio)],
    );
    assert_eq!(
        form_refused(Some(FORM_TYPE), &two, 1_000_000).1["error"]["param"],
        "file"
    );
    let (status, body) = form_refused(Some(FORM_TYPE), &good(&[("model", "stt")]), 1000);
    assert_eq!((status, body["error"]["code"].as_str()), (413, Some("file_too_large")));
    let many: Vec<(&str, &str)> = std::iter::repeat_n(("timestamp_granularities[]", "segment"), 20).collect();
    let (_, body) = form_refused(Some(FORM_TYPE), &good(&many), 1_000_000);
    assert!(body["error"]["message"].as_str().unwrap().contains("parts"), "{body}");
    let long = "x".repeat(MAX_FORM_FIELD + 1);
    let (_, body) = form_refused(
        Some(FORM_TYPE),
        &good(&[("model", "stt"), ("prompt", &long)]),
        1_000_000,
    );
    assert_eq!(body["error"]["param"], "prompt", "{body}");
    let (_, body) = form_refused(
        Some(FORM_TYPE),
        &good(&[("model", "stt"), ("base_url", "http://x")]),
        1_000_000,
    );
    assert_eq!(
        (body["error"]["code"].as_str(), body["error"]["param"].as_str()),
        (Some("unsupported_parameter"), Some("base_url"))
    );
    let (_, body) = form_refused(
        Some(FORM_TYPE),
        &good(&[("model", "stt"), ("language", "en;x")]),
        1_000_000,
    );
    assert_eq!(body["error"]["param"], "language");
    let (_, body) = form_refused(
        Some(FORM_TYPE),
        &good(&[("model", "stt"), ("response_format", "srt")]),
        1_000_000,
    );
    assert_eq!(body["error"]["code"], "unsupported_value");
    let (_, body) = form_refused(Some(FORM_TYPE), &good(&[("language", "en")]), 1_000_000);
    assert_eq!(body["error"]["param"], "model");
    // a transcription is never JSON
    assert_eq!(refused(Kind::Transcriptions, json!({"model": "stt"})).0, 400);
}

/// A form of many tiny parts after a large padding is refused by its count of parts, before any of it is parsed, and
/// a large form of few parts is parsed a piece at a time, in linear time.
#[test]
fn a_form_of_many_parts_is_refused_before_it_is_parsed() {
    let mut body = vec![b'x'; 8 * 1024 * 1024];
    for _ in 0..2000 {
        body.extend_from_slice(b"\r\n--XyZ\r\nContent-Disposition: form-data; name=\"prompt\"\r\n\r\np");
    }
    body.extend_from_slice(b"\r\n--XyZ--\r\n");
    let started = Instant::now();
    let (status, refusal) = form_refused(Some(FORM_TYPE), &body, 32 * 1024 * 1024);
    assert_eq!(status, 400);
    assert!(
        refusal["error"]["message"]
            .as_str()
            .unwrap()
            .contains("more than 16 parts"),
        "{refusal}"
    );
    assert!(started.elapsed() < Duration::from_secs(2), "{:?}", started.elapsed());
    // a file of 8 MiB in a form of two parts
    let audio = [b"RIFF\0\0\0\0WAVE".as_slice(), &vec![0_u8; 8 * 1024 * 1024]].concat();
    let started = Instant::now();
    let prepared = prepare_transcription(
        Some(FORM_TYPE),
        &form("XyZ", &[("model", "stt")], &[("file", "audio/wav", &audio)]),
        32 * 1024 * 1024,
    )
    .unwrap();
    assert_eq!(prepared.audio.unwrap().bytes.len(), audio.len());
    assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
}

/// A speech request's JSON (checked by the API, moqui-ml-api's `request`): its text counts as its prompt, its reserve
/// is its audio, and an endpoint's body is the model's speech api-config under the request's fields.
#[test]
fn a_speech_request_is_reserved_and_sent() {
    let ok = prepare(
        Kind::Speech,
        json!({"model": "tts", "input": "Hello there", "voice": "fake-a", "response_format": "pcm", "speed": 1.5})
            .to_string()
            .as_bytes(),
    )
    .unwrap();
    assert_eq!((ok.alias.as_str(), ok.prompt_chars), ("tts", 11));
    // its reserve: the text's tokens and its audio, about 3 tokens a character at speed 1 (here 1.5)
    assert!(ok.reserve(&target()).tokens >= 22, "{:?}", ok.reserve(&target()));
    // the endpoint's body: the model's speech api-config under the request's fields (a chat model's keys left out),
    // the provider's name, wav by default
    let mut target = target();
    target.model.api_config = Some(json!({"voice": "ryan", "sample_rate": 24000, "max_tokens": 9, "reasoning": {}}));
    let body = speech_body(
        &prepare(Kind::Speech, br#"{"model": "tts", "input": "hi"}"#).unwrap(),
        &target,
    );
    assert_eq!(
        body,
        json!({"model": "provider-name", "input": "hi", "voice": "ryan", "sample_rate": 24000, "response_format": "wav"})
    );
    let body = speech_body(&ok, &target);
    assert_eq!(
        (body["voice"].as_str(), body["response_format"].as_str()),
        (Some("fake-a"), Some("pcm"))
    );
}

/// The audio routes, what each place takes (an endpoint the OpenAI types, the built-in engine WAV or Ogg Opus in and
/// WAV, PCM or Ogg Opus out), and the URL beside the endpoint's chat path.
#[test]
fn the_audio_routes_and_what_each_model_takes() {
    assert_eq!(
        route("POST", "/audio/transcriptions").unwrap(),
        Route::Call(Kind::Transcriptions)
    );
    assert_eq!(route("POST", "/audio/speech/").unwrap(), Route::Call(Kind::Speech));
    assert_eq!(route("GET", "/audio/speech").unwrap_err().status, 405);
    let unknown = route("POST", "/audio/translations").unwrap_err();
    assert!(
        unknown.status == 404 && unknown.body.contains("/audio/speech"),
        "{}",
        unknown.body
    );
    for kind in [Kind::Transcriptions, Kind::Speech] {
        assert!(kind.takes(ProtocolId::ChatCompletions) && kind.takes(ProtocolId::Local));
        assert!(!kind.takes(ProtocolId::AnthropicMessages) && !kind.takes(ProtocolId::Fake));
    }

    let mut local = target();
    local.endpoint = crate::conf::EndpointConf::new("local", ProtocolId::Local, "");
    let endpoint = target();
    let audio = |media_type: Option<&str>| Prepared {
        kind: Kind::Transcriptions,
        alias: "stt".to_string(),
        stream: false,
        include_usage: false,
        level: None,
        fields: Map::new(),
        prompt_chars: 0,
        audio: Some(Audio {
            bytes: vec![1, 2, 3],
            media_type: media_type.map(str::to_string),
            declared: String::new(),
        }),
        images: Vec::new(),
    };
    assert!(check_audio(&audio(Some("audio/ogg")), &local, "stt").is_ok());
    let refusal = check_audio(&audio(Some("audio/mpeg")), &local, "stt").unwrap_err();
    assert!(refusal.body.contains("WAV or Ogg Opus"), "{}", refusal.body);
    assert!(check_audio(&audio(Some("audio/mpeg")), &endpoint, "stt").is_ok());
    let refusal = check_audio(&audio(None), &endpoint, "stt").unwrap_err();
    assert!(refusal.body.contains(UPSTREAM_AUDIO), "{}", refusal.body);
    assert!(check_audio(&audio(Some("audio/aac")), &endpoint, "stt").is_err());
    let speech = |format: &str| {
        prepare(
            Kind::Speech,
            json!({"model": "tts", "input": "hi", "response_format": format})
                .to_string()
                .as_bytes(),
        )
        .unwrap()
    };
    assert!(check_audio(&speech("opus"), &local, "tts").is_ok());
    assert!(check_audio(&speech("mp3"), &endpoint, "tts").is_ok());
    let refusal = check_audio(&speech("mp3"), &local, "tts").unwrap_err();
    assert!(refusal.body.contains("unsupported_value"), "{}", refusal.body);

    assert_eq!(
        crate::embed::api_url(&endpoint.endpoint, "audio/transcriptions"),
        "http://127.0.0.1:9/v1/audio/transcriptions"
    );
    let mut routed = crate::conf::EndpointConf::new("e", ProtocolId::ChatCompletions, "http://h/");
    routed.path = Some("/openai/v2/chat/completions".to_string());
    assert_eq!(
        crate::embed::api_url(&routed, "audio/speech"),
        "http://h/openai/v2/audio/speech"
    );
    assert_eq!(crate::embed::embeddings_url(&routed), "http://h/openai/v2/embeddings");
    // the form sent upstream reads back as it was made, a prompt with line breaks and dashes kept in its part
    let (content_type, body) = crate::embed::multipart_form(
        &[("model", "m".to_string()), ("prompt", "a\r\n--b\r\n".to_string())],
        &[crate::embed::FormFile {
            field: "file",
            name: "audio.wav",
            media_type: "audio/wav",
            bytes: b"RIFF--x",
        }],
    );
    let read = moqui_core::web::multipart::parse(&content_type, &body).unwrap();
    assert_eq!(read.fields[1], ("prompt".to_string(), "a\r\n--b\r\n".to_string()));
    assert_eq!(read.files[0].read_bytes().unwrap(), b"RIFF--x");
    // a speech call's reserve is its text's audio, less when it is spoken faster
    let fields = |speed: f64| json!({"speed": speed}).as_object().unwrap().clone();
    assert_eq!(speech_tokens(100, &fields(1.0)), 300);
    assert_eq!(speech_tokens(100, &fields(2.0)), 150);
}

/// A [`Respond`] that keeps what a call's work answers.
#[derive(Default)]
struct Kept {
    reply: Option<Reply>,
    content_type: Option<String>,
    bytes: Vec<u8>,
    pieces: usize,
    failed: bool,
    gone: CancelToken,
}

impl Respond for Kept {
    fn reply(&mut self, reply: Reply) {
        self.reply = Some(reply);
    }
    fn start(&mut self) -> bool {
        self.start_bytes("text/event-stream")
    }
    fn send(&mut self, text: &str, deadline: Instant) -> bool {
        self.send_bytes(text.as_bytes(), deadline)
    }
    fn start_bytes(&mut self, content_type: &str) -> bool {
        self.content_type = Some(content_type.to_string());
        true
    }
    fn send_bytes(&mut self, bytes: &[u8], _deadline: Instant) -> bool {
        self.bytes.extend_from_slice(bytes);
        self.pieces += 1;
        true
    }
    fn fail_bytes(&mut self) {
        self.failed = true;
    }
    fn gone(&self) -> CancelToken {
        self.gone.clone()
    }
}

/// A one-request endpoint on loopback: it reads the request, answers `status` with `content_type` and `body`, and
/// hands back the request's bytes.
fn audio_endpoint(
    status: u16,
    content_type: &'static str,
    body: Vec<u8>,
) -> (String, std::sync::mpsc::Receiver<Vec<u8>>) {
    audio_endpoint_of(status, content_type, body, 0)
}

/// [`audio_endpoint`] whose `Content-Length` says `short` bytes more than it sends: an answer cut part way.
fn audio_endpoint_of(
    status: u16,
    content_type: &'static str,
    body: Vec<u8>,
    short: usize,
) -> (String, std::sync::mpsc::Receiver<Vec<u8>>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else { return };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let mut seen = Vec::new();
        let mut chunk = [0_u8; 8192];
        while let Ok(count) = stream.read(&mut chunk) {
            if count == 0 {
                break;
            }
            seen.extend_from_slice(&chunk[..count]);
            let Some(at) = seen.windows(4).position(|window| window == b"\r\n\r\n") else {
                continue;
            };
            let head = String::from_utf8_lossy(&seen[..at]).to_ascii_lowercase();
            let length: usize = head
                .lines()
                .find_map(|line| {
                    line.strip_prefix("content-length:")
                        .map(|value| value.trim().parse().unwrap_or(0))
                })
                .unwrap_or(0);
            if seen.len() >= at + 4 + length {
                break;
            }
        }
        let _ = tx.send(seen);
        let _ = write!(
            stream,
            "HTTP/1.1 {status} X\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len() + short
        );
        let _ = stream.write_all(&body);
    });
    (url, rx)
}

/// The gateway's audio and image routes end to end through [`serve`], on a test database: a key of a user with
/// `LlmGatewayUse`, a fake speech to text and text to speech model on the built-in engine, and a loopback endpoint
/// for each API. Each call is one `LlmCall` of source `gateway` with its use estimated; a model on an endpoint that has
/// no audio API (Anthropic Messages) is `unsupported_model`; the token quota counts the audio.
#[test]
fn the_audio_and_image_routes_answer_through_the_gateway() {
    // an HTTP sender installed for the process (the provider's fixture test) sends a whole request and reads a whole
    // answer: the form's audio would go as text and a cut answer would fail its open, so not while one is installed
    let _sender = moqui_core::user::session::cookie_property_lock();
    let (stt_url, stt_seen) = audio_endpoint(
        200,
        "application/json",
        br#"{"text": "hello from upstream", "usage": {"type": "tokens", "input_tokens": 7, "output_tokens": 3}}"#
            .to_vec(),
    );
    let upstream_wav = moqui_audio::wav::write(&[0_i16; 2400], 24_000);
    let (tts_url, tts_seen) = audio_endpoint(200, "audio/wav", upstream_wav.clone());
    let mark = moqui_ml_api::making::Mark {
        model: "theirs",
        seed: None,
    };
    let theirs = moqui_ml_api::making::png(&[9; 32 * 16 * 3], 32, 16, &mark).unwrap();
    let theirs = base64::engine::general_purpose::STANDARD.encode(theirs);
    let (images_url, images_seen) = audio_endpoint(
        200,
        "application/json",
        json!({"created": 1, "data": [{"b64_json": theirs}]})
            .to_string()
            .into_bytes(),
    );
    let refusal = br#"{"error": {"message": "model at http://10.9.9.9 is not loaded"}}"#.to_vec();
    let (stt_bad, _) = audio_endpoint(500, "application/json", refusal.clone());
    let (tts_bad, _) = audio_endpoint(503, "application/json", refusal.clone());
    let (tts_json, _) = audio_endpoint(200, "application/json", br#"{"audio": "no"}"#.to_vec());
    let (tts_cut, _) = audio_endpoint_of(200, "audio/wav", upstream_wav.clone(), 5000);
    moqui_core::script::clear_context_stack();
    let context = moqui_core::context::ExecutionContextFactory::test_context_with_conf(&format!(
        r#"<moqui-conf><llm-facade enabled="true">
    <endpoint id="local" protocol="local" local="true"/>
    <endpoint id="up-stt" protocol="chat-completions" url="{stt_url}" api-key="sk-central"/>
    <endpoint id="up-tts" protocol="chat-completions" url="{tts_url}"/>
    <endpoint id="up-image" protocol="chat-completions" url="{images_url}"/>
    <endpoint id="claude" protocol="anthropic-messages" url="http://127.0.0.1:9"/>
    <endpoint id="up-embed" protocol="chat-completions" url="http://127.0.0.1:9"/>
    <model id="there-embed" endpoint="up-embed" name="embed-up"/>
    <endpoint id="stt-bad" protocol="chat-completions" url="{stt_bad}"/>
    <endpoint id="tts-bad" protocol="chat-completions" url="{tts_bad}"/>
    <endpoint id="tts-json" protocol="chat-completions" url="{tts_json}"/>
    <endpoint id="tts-cut" protocol="chat-completions" url="{tts_cut}"/>
    <model id="stt-bad" endpoint="stt-bad" name="x"/><model id="tts-bad" endpoint="tts-bad" name="x"/>
    <model id="tts-json" endpoint="tts-json" name="x"/><model id="tts-cut" endpoint="tts-cut" name="x"/>
    <model id="here-stt" endpoint="local" name="fake:stt"/>
    <model id="here-tts" endpoint="local" name="fake:tts"/>
    <model id="here-image" endpoint="local" name="fake:image"/>
    <model id="there-image" endpoint="up-image" name="image-up"/>
    <model id="there-stt" endpoint="up-stt" name="whisper-up"/>
    <model id="there-tts" endpoint="up-tts" name="tts-up"><api-config>{{"voice": "ryan"}}</api-config></model>
    <model id="claude" endpoint="claude" name="claude-x"/>
    <gateway enabled="true" require-client="false">
        <alias name="stt" model="here-stt"/><alias name="tts" model="here-tts"/>
        <alias name="image" model="here-image"/><alias name="up-image" model="there-image"/>
        <alias name="up-stt" model="there-stt"/><alias name="up-tts" model="there-tts"/>
        <alias name="claude" model="claude"/><alias name="up-embed" model="there-embed"/>
        <alias name="stt-bad" model="stt-bad"/><alias name="tts-bad" model="tts-bad"/>
        <alias name="tts-json" model="tts-json"/><alias name="tts-cut" model="tts-cut"/>
    </gateway>
</llm-facade></moqui-conf>"#
    ));
    let facade = moqui_core::testing::open();
    context.factory().set_entity(facade.clone());
    let _entered = context.enter();
    for (entity, fields) in [
        (
            "moqui.security.UserAccount",
            &[("userId", "GA_ANN"), ("username", "ann.audio")][..],
        ),
        (
            "moqui.security.UserAccount",
            &[("userId", "GA_BOB"), ("username", "bob.audio")][..],
        ),
        ("moqui.security.UserGroup", &[("userGroupId", "GA_USERS")][..]),
        (
            "moqui.security.UserGroupMember",
            &[("userGroupId", "GA_USERS"), ("userId", "GA_ANN")][..],
        ),
        (
            "moqui.security.UserGroupMember",
            &[("userGroupId", "GA_USERS"), ("userId", "GA_BOB")][..],
        ),
        (
            "moqui.security.UserGroupPermission",
            &[("userGroupId", "GA_USERS"), ("userPermissionId", "LlmGatewayUse")][..],
        ),
        ("moqui.security.UserGroup", &[("userGroupId", "GA_IMAGE")][..]),
        (
            "moqui.security.UserGroupMember",
            &[("userGroupId", "GA_IMAGE"), ("userId", "GA_ANN")][..],
        ),
        (
            "moqui.security.UserGroupPermission",
            &[("userGroupId", "GA_IMAGE"), ("userPermissionId", "ImageGenerate")][..],
        ),
        (
            "moqui.llm.LlmQuota",
            &[
                ("quotaId", "GA_BOB_TOKENS"),
                ("userId", "GA_BOB"),
                ("scope", "gateway"),
                ("maxTokens", "5"),
            ][..],
        ),
    ] {
        let mut row = facade.make_value(entity).unwrap();
        for (name, text) in fields {
            row.set(*name, Value::string(*text));
        }
        if entity.ends_with("Member") || entity.ends_with("Permission") {
            row.set("fromDate", moqui_core::user::now_value());
        }
        row.create(&facade).unwrap();
    }
    let key_of = |username: &str| {
        moqui_core::user::internal_login_user(username).unwrap();
        let key = moqui_core::user::get_login_key(None).unwrap();
        moqui_core::user::logout().unwrap();
        key
    };
    let (ann, bob) = (key_of("ann.audio"), key_of("bob.audio"));
    let factory = Arc::clone(context.factory());
    let call = |key: &str, path: &str, content_type: &str, body: Vec<u8>| -> Kept {
        let request = HttpRequest {
            method: "POST".to_string(),
            path: path.to_string(),
            headers: vec![
                ("authorization".to_string(), format!("Bearer {key}")),
                ("content-type".to_string(), content_type.to_string()),
            ],
            body,
            secure: true,
            client_ip: "127.0.0.1".to_string(),
            ..HttpRequest::default()
        };
        let open = |_: &str| -> Result<Held, Reply> { Ok(Box::new(())) };
        let answer = serve(&factory, &request, &open);
        let _ = moqui_core::user::logout();
        match answer {
            Answer::Reply(reply) => Kept {
                reply: Some(reply),
                ..Kept::default()
            },
            Answer::Later { held, work } => std::thread::spawn(move || {
                let _held = held;
                let mut kept = Kept::default();
                work(&mut kept);
                kept
            })
            .join()
            .unwrap(),
        }
    };
    let json_of = |kept: &Kept| -> (u16, Json) {
        let reply = kept.reply.as_ref().expect("a reply");
        (reply.status, serde_json::from_str(&reply.body).unwrap_or(Json::Null))
    };
    let audio = wav();
    let calls = || -> Vec<moqui_core::entity::EntityValue> {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        facade
            .find("moqui.llm.LlmCall")
            .unwrap()
            .eq("userId", Value::string("GA_ANN"))
            .order_by("startDate", false)
            .order_by("callId", false)
            .list()
            .unwrap()
            .values()
            .to_vec()
    };
    let text = |row: &moqui_core::entity::EntityValue, field: &str| {
        row.get(field)
            .map(moqui_lib::object::to_plain_string)
            .unwrap_or_default()
    };

    // speech to text on the built-in engine: json, then verbose_json with words, then text
    let kept = call(
        &ann,
        "/audio/transcriptions",
        FORM_TYPE,
        form(
            "XyZ",
            &[("model", "stt"), ("language", "fr")],
            &[("file", "audio/wav", &audio)],
        ),
    );
    let (status, body) = json_of(&kept);
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["text"], "Fake transcript of 1.0 seconds of audio.");
    assert_eq!(body["usage"], json!({"type": "duration", "seconds": 1}));
    let logged = calls();
    let row = logged.last().unwrap();
    assert_eq!(
        (
            text(row, "source").as_str(),
            text(row, "llmEndpointId").as_str(),
            text(row, "usageEstimated").as_str()
        ),
        ("gateway", "local", "Y")
    );
    assert!(
        text(row, "inputTokens").parse::<u64>().unwrap() >= audio.len() as u64 / 1000,
        "{row:?}"
    );
    let kept = call(
        &ann,
        "/audio/transcriptions",
        FORM_TYPE,
        form(
            "XyZ",
            &[
                ("model", "stt"),
                ("response_format", "verbose_json"),
                ("timestamp_granularities[]", "word"),
            ],
            &[("file", "audio/wav", &audio)],
        ),
    );
    let (status, body) = json_of(&kept);
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        (body["language"].as_str(), body["duration"].as_f64()),
        (Some("en"), Some(1.0))
    );
    assert_eq!(body["segments"][0]["text"], body["text"]);
    assert_eq!(body["words"].as_array().map(Vec::len), Some(7), "{body}");
    let kept = call(
        &ann,
        "/audio/transcriptions",
        FORM_TYPE,
        form(
            "XyZ",
            &[("model", "stt"), ("response_format", "text")],
            &[("file", "audio/wav", &audio)],
        ),
    );
    let reply = kept.reply.unwrap();
    assert_eq!(reply.body, "Fake transcript of 1.0 seconds of audio.\n");
    assert!(reply
        .headers
        .iter()
        .any(|(name, value)| name == "content-type" && value.starts_with("text/plain")));
    // audio the built-in engine does not read, and a model with no audio API
    let kept = call(
        &ann,
        "/audio/transcriptions",
        FORM_TYPE,
        form("XyZ", &[("model", "stt")], &[("file", "audio/mpeg", b"ID3 not wav")]),
    );
    assert_eq!(json_of(&kept).1["error"]["param"], "file");
    let kept = call(
        &ann,
        "/audio/transcriptions",
        FORM_TYPE,
        form("XyZ", &[("model", "claude")], &[("file", "audio/wav", &audio)]),
    );
    let (status, body) = json_of(&kept);
    assert_eq!(
        (status, body["error"]["code"].as_str()),
        (400, Some("unsupported_model")),
        "{body}"
    );
    let kept = call(
        &ann,
        "/audio/transcriptions",
        FORM_TYPE,
        form("XyZ", &[("model", "nope")], &[("file", "audio/wav", &audio)]),
    );
    assert_eq!(json_of(&kept).0, 404);

    // speech to text on an endpoint: the gateway's own form, the central key, the endpoint's reported use
    let before = calls().len();
    let kept = call(
        &ann,
        "/audio/transcriptions",
        FORM_TYPE,
        form(
            "XyZ",
            &[("model", "up-stt"), ("prompt", "Moqui")],
            &[("file", "audio/wav", &audio)],
        ),
    );
    let (status, body) = json_of(&kept);
    assert_eq!(
        (status, body["text"].as_str()),
        (200, Some("hello from upstream")),
        "{body}"
    );
    let seen = stt_seen.recv_timeout(Duration::from_secs(5)).unwrap();
    let head = String::from_utf8_lossy(&seen[..seen.windows(4).position(|w| w == b"\r\n\r\n").unwrap()]).to_string();
    assert!(head.starts_with("POST /v1/audio/transcriptions "), "{head}");
    assert!(head.contains("Bearer sk-central") && !head.contains(&ann), "{head}");
    let sent = String::from_utf8_lossy(&seen);
    for part in [
        "name=\"model\"\r\n\r\nwhisper-up",
        "name=\"response_format\"\r\n\r\njson",
        "name=\"prompt\"\r\n\r\nMoqui",
        "filename=\"audio.wav\"",
    ] {
        assert!(sent.contains(part), "{part} in {sent}");
    }
    assert!(
        seen.windows(audio.len()).any(|window| window == audio.as_slice()),
        "the audio is sent whole"
    );
    let logged = calls();
    assert_eq!(logged.len(), before + 1);
    let row = logged.last().unwrap();
    assert_eq!(
        (
            text(row, "llmEndpointId").as_str(),
            text(row, "inputTokens").as_str(),
            text(row, "usageEstimated") == "Y"
        ),
        ("up-stt", "7", false)
    );

    // text to speech on the built-in engine: a WAV that decodes, and PCM streamed a frame at a time
    let kept = call(
        &ann,
        "/audio/speech",
        "application/json",
        json!({"model": "tts", "input": "Hello there", "voice": "fake-a"})
            .to_string()
            .into_bytes(),
    );
    assert!(kept.reply.is_none(), "{:?}", kept.reply);
    assert_eq!(kept.content_type.as_deref(), Some("audio/wav"));
    let decoded = moqui_audio::wav::read(&kept.bytes, 60).unwrap();
    assert_eq!(decoded.rate, 24_000);
    assert!(
        decoded.samples.len() >= 24_000 * 11 * 6 / 100,
        "{}",
        decoded.samples.len()
    );
    let row = calls();
    let row = row.last().unwrap();
    assert_eq!(
        (text(row, "source").as_str(), text(row, "usageEstimated").as_str()),
        ("gateway", "Y")
    );
    // the use is the audio's length (its 16-bit samples, a token a kilobyte), not the bytes of its format
    assert_eq!(
        text(row, "outputTokens").parse::<usize>().unwrap(),
        decoded.samples.len() * 2 / 1000
    );
    let kept = call(
        &ann,
        "/audio/speech",
        "application/json",
        json!({"model": "tts", "input": "Hello there", "response_format": "pcm"})
            .to_string()
            .into_bytes(),
    );
    assert_eq!(kept.content_type.as_deref(), Some("audio/pcm"));
    assert!(kept.pieces > 1, "streamed a frame at a time: {}", kept.pieces);
    assert_eq!(kept.bytes.len() % 2, 0);
    let kept = call(
        &ann,
        "/audio/speech",
        "application/json",
        json!({"model": "tts", "input": "Hi", "response_format": "opus"})
            .to_string()
            .into_bytes(),
    );
    assert_eq!(kept.content_type.as_deref(), Some("audio/ogg; codecs=opus"));
    assert!(kept.bytes.starts_with(b"OggS"));
    assert!(!moqui_audio::ogg::decode_opus(&kept.bytes, 10).unwrap().is_empty());
    let kept = call(
        &ann,
        "/audio/speech",
        "application/json",
        json!({"model": "tts", "input": "Hi", "response_format": "mp3"})
            .to_string()
            .into_bytes(),
    );
    assert_eq!(json_of(&kept).1["error"]["code"], "unsupported_value");

    // text to speech on an endpoint: its audio passed on with its type, the model's voice by default
    let kept = call(
        &ann,
        "/audio/speech",
        "application/json",
        json!({"model": "up-tts", "input": "Hello"}).to_string().into_bytes(),
    );
    assert!(kept.reply.is_none(), "{:?}", kept.reply);
    assert_eq!(
        (kept.content_type.as_deref(), kept.bytes.as_slice()),
        (Some("audio/wav"), upstream_wav.as_slice())
    );
    let seen = tts_seen.recv_timeout(Duration::from_secs(5)).unwrap();
    let sent = String::from_utf8_lossy(&seen);
    let at = sent.find("\r\n\r\n").unwrap();
    assert!(sent.starts_with("POST /v1/audio/speech "), "{sent}");
    let sent: Json = serde_json::from_str(&sent[at + 4..]).unwrap();
    assert_eq!(
        sent,
        json!({"model": "tts-up", "input": "Hello", "voice": "ryan", "response_format": "wav"})
    );

    // an endpoint's refusal on either route, and speech that answers JSON, are errors without the server's detail; audio
    // cut short of its Content-Length is aborted, never passed as whole
    let kept = call(
        &ann,
        "/audio/transcriptions",
        FORM_TYPE,
        form("XyZ", &[("model", "stt-bad")], &[("file", "audio/wav", &audio)]),
    );
    let (status, body) = json_of(&kept);
    assert!(
        status == 502 && !body.to_string().contains("10.9.9.9"),
        "{status} {body}"
    );
    for (alias, expected) in [("tts-bad", 503), ("tts-json", 502)] {
        let kept = call(
            &ann,
            "/audio/speech",
            "application/json",
            json!({"model": alias, "input": "Hello"}).to_string().into_bytes(),
        );
        let (status, body) = json_of(&kept);
        assert!(
            status == expected && kept.content_type.is_none() && !body.to_string().contains("10.9.9.9"),
            "{alias}: {status} {body}"
        );
    }
    let kept = call(
        &ann,
        "/audio/speech",
        "application/json",
        json!({"model": "tts-cut", "input": "Hello"}).to_string().into_bytes(),
    );
    let row = calls().last().cloned().unwrap();
    assert!(
        kept.failed && kept.reply.is_none(),
        "the cut body is aborted: failed {}, reply {:?}, logged {} {} {:?}",
        kept.failed,
        kept.reply,
        text(&row, "httpStatus"),
        text(&row, "finishReason"),
        text(&row, "errorText")
    );
    assert_eq!(text(&row, "finishReason"), "error");
    assert!(!kept.bytes.is_empty() && kept.bytes.len() <= upstream_wav.len());

    // an image, by the engine and by an endpoint, marked by this server and counted by its size
    let image = |key: &str, body: Json| {
        let body = body.to_string().into_bytes();
        json_of(&call(key, "/images/generations", "application/json", body))
    };
    let png_of = |body: &Json| {
        base64::engine::general_purpose::STANDARD
            .decode(body["data"][0]["b64_json"].as_str().unwrap_or_default())
            .unwrap()
    };
    let (status, body) = image(
        &ann,
        json!({"model": "image", "prompt": "A fox", "size": "512x256", "seed": 7}),
    );
    assert_eq!(status, 200, "{body}");
    assert!(png_of(&body).starts_with(b"\x89PNG"));
    assert_eq!(body["usage"]["output_tokens"], 512, "{body}");
    let row = calls().last().cloned().unwrap();
    assert_eq!(
        (text(&row, "outputTokens"), text(&row, "finishReason")),
        ("512".to_string(), "stop".to_string())
    );
    // an edit, of one image in a form
    let picture = moqui_ml_api::making::png(
        &[90; 32 * 16 * 3],
        32,
        16,
        &moqui_ml_api::making::Mark { model: "m", seed: None },
    )
    .unwrap();
    let edit_of = |key: &str, model: &str, picture: &[u8]| {
        let fields = [
            ("model", model.to_string()),
            ("prompt", "Snow".to_string()),
            ("size", "256x256".to_string()),
        ];
        let file = crate::embed::FormFile {
            field: "image",
            name: "a.png",
            media_type: "image/png",
            bytes: picture,
        };
        let (content_type, body) = crate::embed::multipart_form(&fields, &[file]);
        json_of(&call(key, "/images/edits", &content_type, body))
    };
    let edit = |key: &str, model: &str| edit_of(key, model, &picture);
    let (status, body) = edit(&ann, "image");
    assert_eq!(status, 200, "{body}");
    let edited = moqui_core::service::model_image::pixels(&png_of(&body)).unwrap();
    assert_eq!((edited.width, edited.rgb[0]), (256, 90));
    assert_eq!(edit(&bob, "image").0, 403);
    // one the model cannot read names the field, and a body of the images' size is let through to be read
    let (status, body) = edit_of(&ann, "image", &picture[..40]);
    assert_eq!((status, &body["error"]["param"]), (400, &json!("image")), "{body}");
    assert!(max_body("/images/edits").unwrap() > moqui_ml_api::making::MAX_IMAGES_BYTES);
    assert_eq!(max_body("/images/generations"), None);
    let (status, body) = image(&ann, json!({"model": "up-image", "prompt": "A fox"}));
    assert_eq!(status, 200, "{body}");
    let file = png_of(&body);
    assert!(String::from_utf8_lossy(&file).contains("image-up") && !String::from_utf8_lossy(&file).contains("theirs"));
    let sent = String::from_utf8(images_seen.recv_timeout(Duration::from_secs(5)).unwrap()).unwrap();
    assert!(
        sent.starts_with("POST /v1/images/generations ") && sent.contains("A fox"),
        "{sent}"
    );
    // a user without the permission, a side out of range, and a model that makes no images
    for (key, asked, expected) in [
        (
            &bob,
            json!({"model": "image", "prompt": "A fox"}),
            (403, "permission_denied"),
        ),
        (
            &ann,
            json!({"model": "image", "prompt": "A fox", "size": "100x100"}),
            (400, "size"),
        ),
        (&ann, json!({"model": "claude", "prompt": "A fox"}), (400, "model")),
    ] {
        let (status, body) = image(key, asked);
        assert!(
            status == expected.0 && body["error"].to_string().contains(expected.1),
            "{status} {body}"
        );
    }

    // embeddings by a model outside this server: tried (nothing listens there), and refused while an account is guarded
    let embed = || {
        let body = json!({"model": "up-embed", "input": "a sentence"})
            .to_string()
            .into_bytes();
        json_of(&call(&ann, "/embeddings", "application/json", body))
    };
    let (status, body) = embed();
    assert!(status >= 500, "{status} {body}");
    crate::run::test_support::grant(&facade, "GA_BOB", moqui_core::user::GUARDED_ACCOUNT);
    let (status, body) = embed();
    assert_eq!(
        (status, body["error"]["code"].as_str()),
        (403, Some("model_not_allowed")),
        "{body}"
    );
    let _ = facade
        .find("moqui.security.UserGroupMember")
        .unwrap()
        .eq("userGroupId", Value::string("TEST_GUARDED_ACCOUNT"))
        .disable_authz()
        .delete_all()
        .unwrap();

    // the user's token quota counts the audio: 5 tokens do not take a second of WAV
    let kept = call(
        &bob,
        "/audio/transcriptions",
        FORM_TYPE,
        form("XyZ", &[("model", "stt")], &[("file", "audio/wav", &audio)]),
    );
    let (status, body) = json_of(&kept);
    assert_eq!(
        (status, body["error"]["code"].as_str()),
        (429, Some("insufficient_quota")),
        "{body}"
    );
}

#[test]
fn managed_chat_gateway_retries_a_busy_member_and_attributes_each_call() {
    let _sender = moqui_core::user::session::cookie_property_lock();
    moqui_core::script::clear_context_stack();
    let ctx = moqui_core::context::ExecutionContextFactory::test_context_with_conf(
        r#"<moqui-conf><llm-facade enabled="true"><gateway enabled="true" require-client="false">
        <alias name="chat" model="mh-chat"/></gateway></llm-facade></moqui-conf>"#,
    );
    let f = moqui_core::testing::open();
    ctx.factory().set_entity(f.clone());
    let _entered = ctx.enter();
    let mut registry = crate::helpers::pool::tests::registry();
    let mut user = f.make_value("moqui.security.UserAccount").unwrap();
    user.set("userId", Value::string("pool_user"));
    user.set("username", Value::string("pool_user"));
    user.create(&f).unwrap();
    let caller = Caller {
        user_id: "pool_user".into(),
        client: None,
    };
    let request = HttpRequest {
        method: "POST".into(),
        path: "/v1/chat/completions".into(),
        body: br#"{"model":"chat","messages":[{"role":"user","content":"hello"}],"prompt_cache_key":"same"}"#.to_vec(),
        ..HttpRequest::default()
    };
    let members = registry.pools.get_mut("mh-chat").unwrap();
    members.truncate(2);
    let (busy, seen) = audio_endpoint(503, "application/json", br#"{"error":{"message":"busy"}}"#.to_vec());
    let target = registry.resolve_model("mh-chat", ReasoningLevel::None).unwrap();
    let mut identity = json!({"prompt_cache_key":"same"});
    namespace_cache_key(&mut identity, &target, &caller);
    let spare = crate::helpers::pool::ordered(&target, identity["prompt_cache_key"].as_str().or(Some("pool_user")))[1]
        .id
        .clone();
    let (url,ok)=audio_endpoint(200,"application/json",br#"{"id":"1","model":"chat","choices":[{"index":0,"message":{"role":"assistant","content":"yes"},"finish_reason":"stop"}]}"#.to_vec());
    let pool = registry.pools.get_mut("mh-chat").unwrap();
    let pos = pool.iter().position(|m| m.endpoint.id == spare).unwrap();
    pool[pos].endpoint.url = url;
    pool[1 - pos].endpoint.url = busy;
    let open = |_: &str| -> Result<Held, Reply> { Ok(Box::new(())) };
    let answer = call(ctx.factory(), &f, &registry, &caller, Kind::Chat, &request, &open).unwrap();
    let Answer::Later { held: _held, work } = answer else {
        panic!("no upstream")
    };
    let mut kept = Kept::default();
    work(&mut kept);
    let reply = kept.reply.unwrap();
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert!(reply.body.contains("yes"));
    for rx in [&seen, &ok] {
        assert!(
            String::from_utf8_lossy(&rx.recv_timeout(Duration::from_secs(2)).unwrap()).contains("/chat/completions")
        );
    }
    let rows = f.find("moqui.llm.LlmCall").unwrap().disable_authz().list().unwrap();
    let helpers: std::collections::BTreeSet<_> = rows
        .values()
        .iter()
        .filter_map(|row| crate::text_of(row, "helperId"))
        .collect();
    assert_eq!(helpers.len(), 2);
}

/// A loopback endpoint that reads one request, tells of it, and answers nothing until its connection closes.
fn silent_endpoint() -> (String, std::sync::mpsc::Receiver<()>) {
    use std::io::Read;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else { return };
        let mut chunk = [0_u8; 8192];
        while stream.read(&mut chunk).is_ok_and(|count| count > 0) {
            let _ = tx.send(());
        }
    });
    (url, rx)
}

/// A call that was sent and whose caller went away before an answer began counts its prompt, whole or streamed; one whose
/// connection was refused counts nothing. An error a stream tells is the gateway's own words to the caller, with the
/// server's in the log.
#[test]
fn a_call_that_was_sent_counts_its_prompt_and_a_streams_error_is_told_in_the_gateways_words() {
    let _sender = moqui_core::user::session::cookie_property_lock();
    moqui_core::outbound::clear_http_sender();
    moqui_core::script::clear_context_stack();
    let (whole, whole_seen) = silent_endpoint();
    let (streamed, streamed_seen) = silent_endpoint();
    let frames = concat!(
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hel\"},\"finish_reason\":null}]}\n\n",
        "data: {\"error\":{\"message\":\"worker http://10.9.9.9 died\",\"type\":\"server_error\"}}\n\n",
        "data: [DONE]\n\n"
    );
    let (broken, _) = audio_endpoint(200, "text/event-stream", frames.as_bytes().to_vec());
    // an error with a status of success, to a call that streams and to one that does not
    let died = br#"{"error": {"message": "worker http://10.9.9.9 died", "type": "server_error"}}"#;
    let (whole_error, _) = audio_endpoint(200, "application/json", died.to_vec());
    let (stream_error, _) = audio_endpoint(200, "application/json", died.to_vec());
    let ctx = moqui_core::context::ExecutionContextFactory::test_context_with_conf(&format!(
        r#"<moqui-conf><llm-facade enabled="true">
        <endpoint id="whole" protocol="chat-completions" url="{whole}"/>
        <endpoint id="streamed" protocol="chat-completions" url="{streamed}"/>
        <endpoint id="broken" protocol="chat-completions" url="{broken}"/>
        <endpoint id="closed" protocol="chat-completions" url="http://127.0.0.1:9"/>
        <endpoint id="whole-error" protocol="chat-completions" url="{whole_error}"/>
        <endpoint id="stream-error" protocol="chat-completions" url="{stream_error}"/>
        <model id="whole-error" endpoint="whole-error" name="m"/>
        <model id="stream-error" endpoint="stream-error" name="m"/>
        <model id="whole" endpoint="whole" name="m"/><model id="streamed" endpoint="streamed" name="m"/>
        <model id="broken" endpoint="broken" name="m"/><model id="closed" endpoint="closed" name="m"/>
        <gateway enabled="true" require-client="false">
        <alias name="whole-error" model="whole-error"/><alias name="stream-error" model="stream-error"/>
        <alias name="whole" model="whole"/><alias name="streamed" model="streamed"/>
        <alias name="broken" model="broken"/><alias name="closed" model="closed"/></gateway></llm-facade></moqui-conf>"#
    ));
    let facade = moqui_core::testing::open();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let mut user = facade.make_value("moqui.security.UserAccount").unwrap();
    user.set("userId", Value::string("sent_user"));
    user.set("username", Value::string("sent_user"));
    user.create(&facade).unwrap();
    let caller = Caller {
        user_id: "sent_user".into(),
        client: None,
    };
    let registry = crate::facade(ctx.factory()).registry(&facade);
    let ask = |model: &str, stream: bool, seen: Option<std::sync::mpsc::Receiver<()>>| {
        let body =
            json!({"model": model, "stream": stream, "messages": [{"role": "user", "content": "word ".repeat(200)}]});
        let request = HttpRequest {
            method: "POST".into(),
            path: "/v1/chat/completions".into(),
            body: body.to_string().into_bytes(),
            ..HttpRequest::default()
        };
        let open = |_: &str| -> Result<Held, Reply> { Ok(Box::new(())) };
        let answer = call(ctx.factory(), &facade, &registry, &caller, Kind::Chat, &request, &open);
        let Ok(Answer::Later { held: _held, work }) = answer else {
            panic!("the call to {model} was not admitted")
        };
        let mut kept = Kept::default();
        if let Some(seen) = seen {
            let gone = kept.gone.clone();
            std::thread::spawn(move || {
                let _ = seen.recv_timeout(Duration::from_secs(5));
                gone.cancel();
            });
        }
        work(&mut kept);
        let row = facade
            .find("moqui.llm.LlmCall")
            .unwrap()
            .eq("modelId", Value::string(model))
            .disable_authz()
            .one()
            .unwrap()
            .unwrap();
        (kept, row)
    };
    let tokens = |row: &moqui_core::entity::EntityValue| crate::int_of(row, "inputTokens").unwrap_or(0);
    let estimated = |row: &moqui_core::entity::EntityValue| crate::flag_of(row, "usageEstimated") == Some(true);
    for (model, stream, seen) in [("whole", false, whole_seen), ("streamed", true, streamed_seen)] {
        let (_, row) = ask(model, stream, Some(seen));
        assert_eq!(
            crate::text_of(&row, "finishReason").as_deref(),
            Some("canceled"),
            "{row:?}"
        );
        assert!(tokens(&row) > 100 && estimated(&row), "{row:?}");
    }
    let (kept, row) = ask("closed", false, None);
    assert_eq!(kept.reply.unwrap().status, 502);
    assert_eq!((tokens(&row), estimated(&row)), (0, false), "{row:?}");

    for (model, stream) in [("whole-error", false), ("stream-error", true)] {
        let (kept, row) = ask(model, stream, None);
        let reply = kept.reply.unwrap();
        assert_eq!(reply.status, 502, "{model}");
        assert!(!reply.body.to_string().contains("10.9.9.9"), "{model}");
        assert!(crate::text_of(&row, "errorText").unwrap().contains("died"), "{row:?}");
    }

    let (kept, row) = ask("broken", true, None);
    let told = String::from_utf8(kept.bytes).unwrap();
    assert!(told.contains("Hel") && told.contains("upstream_error"), "{told}");
    assert!(!told.contains("10.9.9.9") && !told.contains("[DONE]"), "{told}");
    assert_eq!(crate::text_of(&row, "errorClass").as_deref(), Some("server"));
    assert!(crate::text_of(&row, "errorText").unwrap().contains("died"), "{row:?}");
    assert!(tokens(&row) > 100 && estimated(&row), "{row:?}");
}
