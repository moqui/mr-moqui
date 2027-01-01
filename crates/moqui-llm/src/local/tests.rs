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

//! The `local` protocol and the fake engine (plans/archive/Machine-Learning.md §2.2, §2.6): the protocol in the conf
//! and the registry, the selection rule, each mode of the fake, `notBuiltIn` with no engine, speech on a local target,
//! the classify shape of the AI tasks, the embeddings batches and the gateway's list.

use serde_json::json;

use super::fake::{self, FakeEngine, FRAME_SAMPLES};
use super::*;
use crate::conf::{EndpointConf, LlmConf, ModelConf, ReasoningLevel};

/// A call with no bounds.
const NONE: Call<'static> = Call {
    deadline: None,
    cancel: None,
    opened: None,
};
use crate::registry::Registry;

fn model(name: &str, config: Option<Json>) -> ModelConf {
    let mut model = ModelConf::new("local-model", "local", name);
    model.api_config = config;
    model
}

fn local_target(name: &str, config: Option<Json>) -> Target {
    let mut endpoint = EndpointConf::new("local", ProtocolId::Local, "");
    endpoint.local = true;
    Target {
        endpoint,
        model: model(name, config),
        reasoning: ReasoningLevel::None,
        feature: None,
        fell_back_from: None,
    }
}

/// A WAV of `seconds` of silence at `rate`.
fn wav(seconds: f32, rate: u32) -> Vec<u8> {
    moqui_audio::wav::write(&vec![0_i16; (seconds * rate as f32) as usize], rate)
}

#[test]
fn local_is_a_protocol_of_the_conf_and_the_registry_takes_it_without_a_url() {
    assert_eq!(ProtocolId::parse("local"), Some(ProtocolId::Local));
    assert_eq!(ProtocolId::Local.as_str(), "local");
    assert!(ProtocolId::Local.in_process() && ProtocolId::Fake.in_process());
    assert!(!ProtocolId::ChatCompletions.in_process());
    assert_eq!(
        ProtocolId::names(),
        "chat-completions, responses, anthropic-messages, fake or local"
    );
    let conf = LlmConf::from_conf_text(
        r#"<llm-facade>
            <endpoint id="local" protocol="local" local="true"/>
            <endpoint id="odd" protocol="grpc" url="http://x"/>
            <model id="embedder" endpoint="local" name="fake" tier="fast"/>
            <model id="real" endpoint="local" name="qwen3-embedding-0.6b"/>
            <bind feature="embed" model="embedder"/>
        </llm-facade>"#,
    )
    .unwrap();
    assert!(
        conf.problems.iter().any(|problem| problem
            .contains("protocol grpc is not chat-completions, responses, anthropic-messages, fake or local")),
        "{:?}",
        conf.problems
    );
    let registry = Registry::from_conf(&conf);
    let target = registry.resolve_feature("embed").unwrap();
    assert!(is_local(&target));
    assert!(
        registry.usable("real", true).is_ok(),
        "no URL is needed, and the endpoint is local"
    );
    // a tier never picks a model of the built-in engine, which does not chat
    assert_eq!(registry.tier_model(crate::conf::Tier::Fast, false), None);
    assert!(registry.resolve_tier(crate::conf::Tier::Fast).is_err());
}

#[test]
fn the_fake_is_chosen_by_its_name_and_any_other_model_is_not_built_in() {
    assert!(is_fake("fake") && is_fake("fake:stt") && is_fake("fake:"));
    assert!(!is_fake("fakes") && !is_fake("qwen3-asr-0.6b") && !is_fake("FAKE"));
    assert!(engine_for(&model("fake:embed", None)).is_ok());
    // no engine is registered in the tests
    let error = engine_for(&model("qwen3-embedding-0.6b", None)).err().unwrap();
    assert_eq!(error.code(), "notBuiltIn");
    assert!(error.message().contains("local-model"), "{error}");
    let provider = error.to_provider();
    assert_eq!(provider.class, crate::provider::ErrorClass::BadRequest);
    assert_eq!(provider.code.as_deref(), Some("notBuiltIn"));
    assert_eq!(
        LocalError::Failed("x".to_string()).to_provider().class,
        crate::provider::ErrorClass::Server
    );
}

#[test]
fn fake_embeddings_are_normalised_hashed_words_of_the_configured_size() {
    let texts = [
        "Open orders for Biziwork".to_string(),
        "open ORDERS for biziwork!".to_string(),
        "The weather in Lisbon".to_string(),
        String::new(),
    ];
    let vectors = FakeEngine
        .embed(&model("fake", None), &texts, EmbedKind::Document, &NONE)
        .unwrap();
    assert_eq!(vectors.len(), 4);
    assert!(vectors.iter().all(|vector| vector.len() == fake::DEFAULT_DIMENSIONS));
    for vector in &vectors {
        let norm: f32 = vector.iter().map(|value| value * value).sum::<f32>().sqrt();
        assert!((norm - 1.0).abs() < 1e-5, "{vector:?}");
    }
    // the same words in another case are the same vector, and the query kind is the same space
    assert_eq!(vectors[0], vectors[1]);
    let query = FakeEngine
        .embed(&model("fake", None), &texts[..1], EmbedKind::Query, &NONE)
        .unwrap();
    assert_eq!(query[0], vectors[0]);
    let wide = FakeEngine
        .embed(
            &model("fake", Some(json!({"dimensions": 32}))),
            &texts[..1],
            EmbedKind::Document,
            &NONE,
        )
        .unwrap();
    assert_eq!(wide[0].len(), 32);
}

#[test]
fn fake_classification_picks_a_label_the_text_names_with_a_score_for_each() {
    let labels = vec!["billing".to_string(), "support".to_string(), "sales".to_string()];
    let fake = model("fake", None);
    let classified = FakeEngine
        .classify(
            &fake,
            "A question for SUPPORT about my login",
            &labels,
            None,
            None,
            &NONE,
        )
        .unwrap();
    assert_eq!(classified.label, "support");
    assert_eq!(classified.scores.len(), 3);
    assert_eq!(classified.scores[1], ("support".to_string(), 0.9));
    assert!(classified.scores.iter().all(|(_, score)| (0.0..=1.0).contains(score)));
    // deterministic: the same call gives the same answer
    let again = FakeEngine
        .classify(&fake, "nothing named", &labels, None, None, &NONE)
        .unwrap();
    assert_eq!(
        again,
        FakeEngine
            .classify(&fake, "nothing named", &labels, None, None, &NONE)
            .unwrap()
    );
    assert!(again.scores.iter().all(|(_, score)| *score < 0.5));
    // with no labels, the schema's values; with neither, refused
    let schema = json!({"type": "object", "properties": {"label": {"enum": ["spam", "ham"]}}});
    assert_eq!(
        FakeEngine
            .classify(&fake, "pure spam", &[], None, Some(&schema), &NONE)
            .unwrap()
            .label,
        "spam"
    );
    let yes_no = FakeEngine
        .classify(&fake, "yes it is", &[], None, Some(&json!({"type": "boolean"})), &NONE)
        .unwrap();
    assert_eq!(yes_no.label, "yes");
    assert_eq!(
        FakeEngine
            .classify(&fake, "x", &[], None, None, &NONE)
            .unwrap_err()
            .code(),
        "invalid"
    );
}

#[test]
fn fake_transcripts_name_the_audio_or_the_configured_text() {
    let pcm = vec![0.0_f32; 24_000];
    let options = TranscribeOptions::default();
    let heard = FakeEngine
        .transcribe(&model("fake:stt", None), &pcm, &options, &NONE)
        .unwrap();
    assert_eq!(heard.text(), "Fake transcript of 1.5 seconds of audio.");
    assert_eq!(heard.language.as_deref(), Some("en"));
    assert!(heard.segments[0].words.is_empty());
    let configured = model(
        "fake:stt",
        Some(json!({"text": "Call me back at four", "language": "de"})),
    );
    let timed = TranscribeOptions {
        language: None,
        timestamps: true,
    };
    let heard = FakeEngine.transcribe(&configured, &pcm, &timed, &NONE).unwrap();
    assert_eq!(heard.text(), "Call me back at four");
    assert_eq!(heard.language.as_deref(), Some("de"));
    let words = &heard.segments[0].words;
    assert_eq!(words.len(), 5);
    assert!((words[4].end - 1.5).abs() < 1e-4);
    // a stream hears what it is pushed
    let mut stream = FakeEngine
        .open_transcribe(&model("fake", None), &options, &NONE)
        .unwrap();
    assert_eq!(
        stream.push(&vec![0.0; 8_000], &NONE).unwrap().as_deref(),
        Some("Fake transcript of 0.5 seconds of audio.")
    );
    stream.push(&vec![0.0; 8_000], &NONE).unwrap();
    assert_eq!(
        stream.finish(&NONE).unwrap().text(),
        "Fake transcript of 1.0 seconds of audio."
    );
}

#[test]
fn a_fake_conversation_answers_is_stopped_and_calls_its_tool() {
    use super::live::{now, LiveEvent, LiveNote, LiveOptions, LiveRole};
    let fake = model("fake:live-test", None);
    let mut live = FakeEngine.open_live(&fake, &LiveOptions::default(), &NONE).unwrap();
    let (voice, quiet) = (vec![0.1; 1280 * 4], vec![0.0; 1280 * 5]);
    let said = |events: &[LiveEvent]| -> String {
        let deltas = events.iter().filter_map(|event| match event {
            LiveEvent::Text { delta, .. } => Some(delta.as_str()),
            _ => None,
        });
        deltas.collect()
    };
    assert_eq!(live.hear(&voice, &[], &NONE).unwrap(), []);
    let events = live.hear(&quiet, &[], &NONE).unwrap();
    assert_eq!(events[0], LiveEvent::Reply { reply: 1 });
    assert_eq!(said(&events), "320 ms of a voice");
    assert_eq!(events.last(), Some(&LiveEvent::Written { reply: 1 }));
    // a voice while it is being spoken stops it; once it was heard to its end the voice is the next question
    assert_eq!(live.hear(&voice, &[], &NONE).unwrap(), [LiveEvent::Stop { reply: 1 }]);
    live.hear(&quiet, &[], &NONE).unwrap();
    let heard = [LiveNote::Heard { heard: 2 }];
    assert_eq!(live.hear(&voice, &heard, &NONE).unwrap(), []);
    assert!((live.pace().heard.as_secs_f64() - 1.76).abs() < 1e-6);
    assert!(now().iter().any(|(model, _)| model == "fake:live-test"));
    drop(live);
    assert!(!now().iter().any(|(model, _)| model == "fake:live-test"));

    let options = LiveOptions {
        tools: vec![json!({"type": "function", "function": {"name": "ask"}})],
        ..LiveOptions::default()
    };
    let mut live = FakeEngine.open_live(&fake, &options, &NONE).unwrap();
    live.hear(&voice, &[], &NONE).unwrap();
    let events = live.hear(&quiet, &[], &NONE).unwrap();
    assert!(
        matches!(&events[..], [LiveEvent::ToolCall { name, .. }] if name == "ask"),
        "{events:?}"
    );
    let tell = |text: &str| LiveNote::Message {
        from: LiveRole::Tool,
        text: text.to_string(),
    };
    assert_eq!(live.hear(&[], &[tell("progress\nLooking")], &NONE).unwrap(), []);
    let events = live.hear(&[], &[tell("result done\nIt is four")], &NONE).unwrap();
    assert_eq!(said(&events), "It is four");
}

/// The notes as a script reads them, the events as it gives them, and how far behind the sound a conversation is.
#[test]
fn a_conversation_s_notes_events_and_pace() {
    use super::live::{LiveEvent, LiveNote, LiveRole, Pace};
    use std::time::Duration;
    let notes = [
        LiveNote::Message {
            from: LiveRole::User,
            text: "Hi".to_string(),
        },
        LiveNote::Heard { heard: 3 },
        LiveNote::See { see: false },
    ];
    assert_eq!(
        serde_json::to_value(notes).unwrap(),
        json!([{"tell": "user", "text": "Hi"}, {"heard": 3}, {"see": false}])
    );
    let events: Vec<LiveEvent> =
        serde_json::from_value(json!([{"type": "bad_tool_call", "reason": "cut short"}, {"type": "later", "x": 1}]))
            .unwrap();
    let bad = LiveEvent::BadToolCall {
        reason: "cut short".to_string(),
    };
    assert_eq!(events, [bad, LiveEvent::Other]);
    // a model's own voice: each piece its part of the sound
    let said = json!([{"type": "speech", "reply": 1, "samples": 2}, {"type": "written", "reply": 1},
        {"type": "speech", "reply": 2, "samples": 1}]);
    let mut events: Vec<LiveEvent> = serde_json::from_value(said).unwrap();
    super::live::give_sound(&mut events, &[0.1, 0.2, 0.3]).unwrap();
    let sounds = events.iter().filter_map(|event| match event {
        LiveEvent::Speech { reply, pcm, .. } => Some((*reply, pcm.clone())),
        _ => None,
    });
    assert_eq!(sounds.collect::<Vec<_>>(), [(1, vec![0.1, 0.2]), (2, vec![0.3])]);
    assert!(super::live::give_sound(&mut events, &[0.1, 0.2]).is_err());

    let ms = Duration::from_millis;
    let mut pace = Pace::default();
    pace.count(1280, ms(500));
    assert_eq!(pace.behind, ms(420));
    for _ in 0..7 {
        pace.count(1280, ms(20));
    }
    assert_eq!(
        (pace.behind, pace.furthest_behind, pace.slowest),
        (ms(0), ms(420), ms(500))
    );
    assert!((pace.load() - 1.0).abs() < 1e-6);
}

#[test]
fn fake_speech_is_a_tone_in_frames_of_80_ms_that_stops_when_refused() {
    let fake = model("fake:tts", None);
    let text = "Hello there, this is the fake voice.";
    let mut frames = Vec::new();
    let mut words = 0;
    FakeEngine
        .speak(
            &fake,
            text,
            &SpeakOptions::default(),
            &mut |pcm, timings| {
                frames.push(pcm.len());
                words += timings.len();
                true
            },
            &NONE,
        )
        .unwrap();
    // 60 ms a character, in whole frames
    let expected = ((text.chars().count() as f32 * 0.06 * TTS_RATE as f32) as usize).div_ceil(FRAME_SAMPLES);
    assert_eq!(frames.len(), expected);
    assert!(frames.iter().all(|len| *len == FRAME_SAMPLES));
    assert_eq!(words, text.split_whitespace().count());
    // barge-in: the first refused frame ends it
    let mut heard = 0;
    FakeEngine
        .speak(
            &fake,
            text,
            &SpeakOptions::default(),
            &mut |_, _| {
                heard += 1;
                heard < 2
            },
            &NONE,
        )
        .unwrap();
    assert_eq!(heard, 2);
    // twice the rate, half the frames (rounded up); an empty text still has a frame
    let mut fast = 0;
    let options = SpeakOptions {
        rate: Some(2.0),
        ..SpeakOptions::default()
    };
    FakeEngine
        .speak(
            &fake,
            text,
            &options,
            &mut |_, _| {
                fast += 1;
                true
            },
            &NONE,
        )
        .unwrap();
    assert!(
        fast <= expected.div_ceil(2) + 1 && fast < expected,
        "{fast} of {expected}"
    );
    let mut empty = 0;
    FakeEngine
        .speak(
            &fake,
            "",
            &SpeakOptions::default(),
            &mut |_, _| {
                empty += 1;
                true
            },
            &NONE,
        )
        .unwrap();
    assert_eq!(empty, 1);
    let voices = FakeEngine.voices(&fake, &NONE).unwrap();
    assert_eq!(
        voices.iter().map(|voice| voice.id.as_str()).collect::<Vec<_>>(),
        ["fake-a", "fake-b"]
    );
    assert_eq!(
        FakeEngine.status(&fake),
        ModelStatus {
            built_in: true,
            downloaded: true,
            loaded: true
        }
    );
}

#[test]
fn speech_on_a_local_target_decodes_the_audio_for_the_engine() {
    let request = |audio: &'static [u8], media_type: &'static str| moqui_core::llm_hooks::SpeechRequest {
        audio,
        media_type,
        language: Some("en"),
        purpose: "test",
        ..moqui_core::llm_hooks::SpeechRequest::default()
    };
    let audio: &'static [u8] = Box::leak(wav(2.0, 8_000).into_boxed_slice());
    let target = local_target("fake:stt", None);
    let text = crate::speech::transcribe_with(&target, &request(audio, "audio/wav")).unwrap();
    assert_eq!(text, "Fake transcript of 2.0 seconds of audio.");
    // audio that is not WAV or Ogg is refused as invalid
    let error = crate::speech::transcribe_local(&target, &request(b"not audio", "audio/webm"), &Default::default())
        .unwrap_err();
    assert_eq!(error.code(), "invalid");
    // a model that is not the fake has no engine here
    let error = crate::speech::transcribe_local(
        &local_target("qwen3-asr-0.6b", None),
        &request(audio, "audio/wav"),
        &Default::default(),
    )
    .unwrap_err();
    assert_eq!(error.code(), "notBuiltIn");
    assert_eq!(pcm16k(audio, 60).unwrap().len(), 32_000);
    // the caller's limit holds: two seconds of audio heard as one
    assert_eq!(pcm16k(audio, 1).unwrap().len(), 16_000);
}

#[test]
fn transcribe_live_falls_back_to_transcribe_when_unbound() {
    use crate::speech::bound_feature;
    let both = |name: &str| name == "transcribe" || name == "transcribe-live";
    let batch = |name: &str| name == "transcribe";
    let none = |_: &str| false;
    assert_eq!(bound_feature("transcribe-live", both), Some("transcribe-live"));
    assert_eq!(bound_feature("transcribe-live", batch), Some("transcribe"));
    assert_eq!(bound_feature("transcribe", batch), Some("transcribe"));
    assert_eq!(bound_feature("transcribe-live", none), None);
    assert_eq!(bound_feature("image-edit", |name| name == "image"), Some("image"));
    assert_eq!(bound_feature("image-edit", |_| true), Some("image-edit"));
    assert_eq!(bound_feature("image", |name| name == "image-edit"), None);
    // only the live feature falls back
    assert_eq!(
        bound_feature("transcribe", |name: &str| name == "transcribe-live"),
        None
    );
}

#[test]
fn embeddings_and_the_gateway_list_come_from_the_engine() {
    let target = local_target("fake", Some(json!({"dimensions": 4})));
    assert!(crate::embed::has_embeddings(&target.endpoint));
    let (vectors, used) = crate::embed::embed_local(
        &target,
        &["one two".to_string(), "three".to_string()],
        crate::local::EmbedKind::Document,
        &NONE,
    )
    .unwrap();
    assert_eq!((vectors.len(), vectors[0].len()), (2, 4));
    assert_eq!(used.input, 3);
    let listed =
        crate::gateway::local_embeddings(&target, &json!({"model": "fake", "input": ["one two", "three"]}), &NONE)
            .unwrap();
    assert_eq!(listed["object"], "list");
    assert_eq!(listed["data"][1]["index"], 1);
    assert_eq!(listed["data"][0]["embedding"].as_array().unwrap().len(), 4);
    assert_eq!(listed["usage"]["prompt_tokens"], 3);
    assert_eq!(crate::embed::vectors_of(&listed, 2).unwrap(), vectors);
    let one = crate::gateway::local_embeddings(&target, &json!({"input": "one two"}), &NONE).unwrap();
    assert_eq!(one["data"].as_array().unwrap().len(), 1);
    let tokens = crate::gateway::local_embeddings(&target, &json!({"input": [[1, 2, 3]]}), &NONE).unwrap_err();
    assert_eq!(tokens.class, crate::provider::ErrorClass::BadRequest);
    let real = crate::gateway::local_embeddings(
        &local_target("qwen3-embedding-0.6b", None),
        &json!({"input": "x"}),
        &NONE,
    )
    .unwrap_err();
    assert_eq!(real.code.as_deref(), Some("notBuiltIn"));
}

#[test]
fn a_classification_task_keeps_its_shape_on_the_engine() {
    use crate::ai_task::{classified_output, local_classify_input, Prepared, TaskType};
    let task = |name: &str, service: Option<&str>| TaskType {
        name: name.to_string(),
        description: String::new(),
        feature: name.to_string(),
        service: service.map(str::to_string),
    };
    let prepared = |schema: Json| Prepared {
        system: "You classify.".to_string(),
        prompt: "Is this spam? Win a prize".to_string(),
        schema,
    };
    let fake = model("fake", None);
    let input = json!({"text": "Please refund my billing error", "labels": ["billing", "support"]});
    let asked = local_classify_input(&task("classify", None), &input, &prepared(json!({}))).unwrap();
    assert_eq!(asked.labels, ["billing", "support"]);
    assert!(!asked.multiple);
    let classified = FakeEngine
        .classify(&fake, &asked.text, &asked.labels, None, None, &NONE)
        .unwrap();
    assert_eq!(classified_output(&asked, &classified), json!({"label": "billing"}));
    // several: every label scoring a half or more, else the best
    let input = json!({"text": "billing and support", "labels": ["billing", "support", "sales"], "multiple": true});
    let asked = local_classify_input(&task("classify", None), &input, &prepared(json!({}))).unwrap();
    let classified = FakeEngine
        .classify(&fake, &asked.text, &asked.labels, None, None, &NONE)
        .unwrap();
    assert_eq!(
        classified_output(&asked, &classified),
        json!({"labels": ["billing", "support"]})
    );
    // a component's task of classify's shape classifies its prompt; another task is a completion
    let spam = json!({"type": "object", "properties": {"label": {"enum": ["spam", "ham"]}}});
    let asked = local_classify_input(
        &task("spam-check", Some("my.Services.prepare#Spam")),
        &json!({}),
        &prepared(spam),
    )
    .unwrap();
    assert_eq!(
        (asked.text.as_str(), asked.labels.len()),
        ("Is this spam? Win a prize", 2)
    );
    let summary = json!({"type": "object", "properties": {"summary": {"type": "string"}}});
    assert!(local_classify_input(&task("summarize", None), &json!({"text": "x"}), &prepared(summary)).is_none());
    // too few labels is no classification here (the completion path refuses it as before)
    assert!(local_classify_input(
        &task("classify", None),
        &json!({"text": "x", "labels": ["one"]}),
        &prepared(json!({}))
    )
    .is_none());
}

#[test]
fn a_call_ends_at_its_deadline_or_cancel_and_a_name_is_an_id() {
    let fake = model("fake:tts", None);
    let text = "A sentence long enough for several frames of fake speech.";
    // past the deadline the next frame is refused with a timeout
    let mut heard = 0;
    let call = Call::within(std::time::Duration::from_millis(30));
    let ended = FakeEngine.speak(
        &fake,
        text,
        &SpeakOptions::default(),
        &mut |_, _| {
            heard += 1;
            std::thread::sleep(std::time::Duration::from_millis(20));
            true
        },
        &call,
    );
    assert_eq!(ended.unwrap_err().code(), "timeout");
    assert!((1..10).contains(&heard), "{heard}");
    // a canceled call stops before the next step, and waits for no permit
    let cancel = crate::provider::CancelToken::new();
    cancel.cancel();
    let canceled = Call::new(None, Some(&cancel));
    assert_eq!(
        FakeEngine
            .embed(&fake, &["x".to_string()], EmbedKind::Document, &canceled)
            .unwrap_err()
            .code(),
        "canceled"
    );
    assert_eq!(with_permit(&canceled, || Ok(1)).unwrap_err().code(), "canceled");
    assert_eq!(with_permit(&NONE, || Ok(1)).unwrap(), 1);
    assert!(max_concurrent() >= 1);
}

/// The images of a model are made one at a time in the order asked, one that gives up leaves the line, another model's do
/// not wait for them, and too many are refused.
#[test]
fn images_of_a_model_are_made_in_the_order_they_were_asked_for() {
    let waiting = |model: &str| lock(&IMAGE_LINES).get(model).map_or(0, VecDeque::len);
    let until = |count: usize| {
        let end = Instant::now() + Duration::from_secs(10);
        while waiting("line") != count && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(waiting("line"), count);
    };
    let made = Mutex::new(Vec::new());
    let (finish, finished) = std::sync::mpsc::channel::<()>();
    let left = crate::provider::CancelToken::new();
    std::thread::scope(|scope| {
        let made = &made;
        scope.spawn(move || {
            in_line("line", &NONE, || {
                finished.recv().unwrap();
                lock(made).push(0);
                Ok(())
            })
        });
        until(1);
        for id in 1..=4 {
            let left = left.clone();
            scope.spawn(move || {
                let call = Call::new(None, (id == 2).then_some(&left));
                let done = in_line("line", &call, || {
                    lock(made).push(id);
                    Ok(())
                });
                assert_eq!(
                    done.map_err(|error| error.code()),
                    if id == 2 { Err("canceled") } else { Ok(()) }
                );
            });
            until(id + 1);
        }
        assert_eq!(in_line("other", &NONE, || Ok(9)).unwrap(), 9);
        let short = Call::within(Duration::from_millis(20));
        assert_eq!(in_line("line", &short, || Ok(())).unwrap_err().code(), "timeout");
        left.cancel();
        until(4);
        finish.send(()).unwrap();
    });
    assert_eq!(*lock(&made), [0, 1, 3, 4]);
    assert_eq!(waiting("line"), 0);
    lock(&IMAGE_LINES).insert("full".to_string(), (0..=MOST_WAITING_IMAGES as u64).collect());
    let error = in_line("full", &NONE, || Ok(())).unwrap_err();
    assert!(error.message().contains("wait"), "{error}");
    assert_eq!(
        waiting("full"),
        MOST_WAITING_IMAGES + 1,
        "the refused one took no place"
    );
    assert_eq!(
        LocalError::Timeout("t".to_string()).to_provider().class,
        crate::provider::ErrorClass::Timeout
    );
    // a model's name is an id, never a path
    for name in ["fake", "fake:stt", "Qwen3-ASR-0.6B", "org_model.v2"] {
        assert!(valid_name(name), "{name}");
    }
    for name in ["", "../etc/passwd", "a/b", "a..b", "fake:../x", "a b", "C:\\x"] {
        assert!(!valid_name(name), "{name}");
    }
    assert_eq!(engine_for(&model("fake:../x", None)).err().unwrap().code(), "invalid");
}

#[test]
fn only_the_speech_features_are_asked_for() {
    use crate::speech::speech_feature;
    assert_eq!(speech_feature("").unwrap(), "transcribe");
    assert_eq!(speech_feature(" transcribe ").unwrap(), "transcribe");
    assert_eq!(speech_feature("transcribe-live").unwrap(), "transcribe-live");
    for other in ["speak", "assist", "transcribe-later"] {
        assert_eq!(speech_feature(other).unwrap_err().code, "invalid", "{other}");
    }
}

#[test]
fn the_gateway_keeps_the_model_size_and_encodes_base64_as_openai_does() {
    use base64::Engine as _;
    let target = local_target("fake", Some(json!({"dimensions": 4})));
    let listed =
        crate::gateway::local_embeddings(&target, &json!({"input": "one two", "dimensions": 4}), &NONE).unwrap();
    let floats: Vec<f32> = serde_json::from_value(listed["data"][0]["embedding"].clone()).unwrap();
    let wrong =
        crate::gateway::local_embeddings(&target, &json!({"input": "one two", "dimensions": 2}), &NONE).unwrap_err();
    assert_eq!(wrong.class, crate::provider::ErrorClass::BadRequest);
    assert!(
        wrong.code.is_none() && wrong.message.contains("4 dimensions"),
        "{wrong}"
    );
    let encoded = crate::gateway::local_embeddings(
        &target,
        &json!({"input": "one two", "encoding_format": "base64"}),
        &NONE,
    )
    .unwrap();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded["data"][0]["embedding"].as_str().unwrap())
        .unwrap();
    let decoded: Vec<f32> = bytes
        .chunks(4)
        .map(|chunk| f32::from_le_bytes(chunk.try_into().unwrap()))
        .collect();
    assert_eq!(decoded, floats);
    let odd = crate::gateway::local_embeddings(&target, &json!({"input": "x", "encoding_format": "int8"}), &NONE)
        .unwrap_err();
    assert_eq!(odd.class, crate::provider::ErrorClass::BadRequest);
}

#[test]
fn only_a_schema_of_exactly_classify_s_shape_goes_to_the_engine_with_its_question() {
    use crate::ai_task::{local_classify_input, Prepared, TaskType};
    let task = TaskType {
        name: "spam-check".to_string(),
        description: String::new(),
        feature: "spam".to_string(),
        service: Some("my.Services.prepare#Spam".to_string()),
    };
    let prepared = |schema: Json| Prepared {
        system: "Is this message spam?".to_string(),
        prompt: "Win a prize now".to_string(),
        schema,
    };
    let asked = local_classify_input(
        &task,
        &json!({}),
        &prepared(json!({"type": "object", "properties": {"label": {"enum": ["spam", "ham"]}}})),
    )
    .unwrap();
    assert_eq!(asked.instruction.as_deref(), Some("Is this message spam?"));
    let several = json!({"properties": {"labels": {"type": "array", "items": {"enum": ["a", "b"]}}}});
    assert!(
        local_classify_input(&task, &json!({}), &prepared(several))
            .unwrap()
            .multiple
    );
    // another property beside the label, or labels that are not an array, is a completion
    for schema in [
        json!({"properties": {"label": {"enum": ["spam", "ham"]}, "reason": {"type": "string"}}, "required": ["label", "reason"]}),
        json!({"properties": {"labels": {"items": {"enum": ["a", "b"]}}}}),
        json!({"properties": {"label": {"type": "string"}}}),
    ] {
        assert!(
            local_classify_input(&task, &json!({}), &prepared(schema.clone())).is_none(),
            "{schema}"
        );
    }
}
