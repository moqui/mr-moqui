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

//! Text to speech (plans/archive/Machine-Learning.md §2.6): the fake engine's frames, an endpoint on loopback answering
//! WAV and PCM, the encoder's three formats decoded back, and the server's call through the hook (`speak#Text`'s code,
//! the prompt cache) with its refusals: not configured, not built in, an external user, the quota, the text's limit.

use std::net::TcpListener;
use std::sync::mpsc;
use std::time::Duration;

use moqui_core::llm_hooks::{SpeakRequest, SpeechFormat};
use moqui_core::service::speech::{speak_text, text_prompt, PromptRequest};
use moqui_lib::object::Value;

use super::*;
use crate::conf::{EndpointConf, ModelConf, ProtocolId, ReasoningLevel};
use crate::local::fake::FRAME_SAMPLES;

const NONE: Call<'static> = Call {
    deadline: None,
    cancel: None,
    opened: None,
};

fn target(protocol: ProtocolId, url: &str, name: &str, config: Option<Json>) -> Target {
    let mut endpoint = EndpointConf::new("speech", protocol, url);
    endpoint.local = protocol == ProtocolId::Local;
    let mut model = ModelConf::new("speech-model", "speech", name);
    model.api_config = config;
    Target {
        endpoint,
        model,
        reasoning: ReasoningLevel::None,
        feature: Some(FEATURE.to_string()),
        fell_back_from: None,
    }
}

fn speech(text: &str) -> Speech<'_> {
    Speech {
        text,
        ..Speech::default()
    }
}

/// The samples of the fake's speech of `text`: 60 ms a character, in whole 80 ms frames.
fn fake_samples(text: &str) -> usize {
    let seconds = text.chars().count() as f32 * 0.06;
    ((seconds * TTS_RATE as f32) as usize).div_ceil(FRAME_SAMPLES).max(1) * FRAME_SAMPLES
}

#[test]
fn the_fake_engine_s_frames_are_given_in_order_and_stop_when_refused() {
    let local = target(ProtocolId::Local, "", "fake:tts", None);
    let mut frames = Vec::new();
    let given = speak_with(
        &local,
        &speech("Hello there"),
        &mut |pcm| {
            frames.push(pcm.len());
            true
        },
        &NONE,
    )
    .unwrap();
    assert_eq!(given as usize, fake_samples("Hello there"));
    assert_eq!(frames.iter().sum::<usize>(), given as usize);
    assert!(frames.iter().all(|len| *len <= FRAME), "{frames:?}");
    let mut calls = 0;
    let given = speak_with(
        &local,
        &speech("A longer sentence to stop early"),
        &mut |_| {
            calls += 1;
            false
        },
        &NONE,
    )
    .unwrap();
    assert_eq!((calls, given as usize), (1, FRAME_SAMPLES));
}

#[test]
fn the_text_voice_and_speed_are_checked_before_any_model() {
    let local = target(ProtocolId::Local, "", "fake:tts", None);
    let refused = |speech: Speech<'_>| speak_with(&local, &speech, &mut |_| true, &NONE).unwrap_err();
    assert_eq!(refused(speech("  ")).code, "invalid");
    let long = "a".repeat(MAX_TEXT_CHARS + 1);
    assert!(refused(speech(&long)).message.contains("over the 4000"));
    let bad_voice = Speech {
        voice: Some("../ryan"),
        ..speech("Hi")
    };
    assert_eq!(refused(bad_voice).code, "invalid");
    let fast = Speech {
        speed: Some(9.0),
        ..speech("Hi")
    };
    assert_eq!(refused(fast).code, "invalid");
    // a local model the engine does not know is not built in here (no engine in the test process)
    let real = target(ProtocolId::Local, "", "qwen3-tts-0.6b-customvoice", None);
    let error = speak_with(&real, &speech("Hi"), &mut |_| true, &NONE).unwrap_err();
    assert_eq!(error.code, "notBuiltIn", "{error}");
}

/// A one-request endpoint answering `status` with `content_type` and `body`, handing back what it read.
fn endpoint(status: u16, content_type: &'static str, body: Vec<u8>) -> (String, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (tx, rx) = mpsc::channel();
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
            let text = String::from_utf8_lossy(&seen);
            if let Some(at) = text.find("\r\n\r\n") {
                let length: usize = text[..at]
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse().ok())?
                    })
                    .unwrap_or(0);
                if seen.len() >= at + 4 + length {
                    break;
                }
            }
        }
        let _ = tx.send(String::from_utf8_lossy(&seen).into_owned());
        let _ = write!(
            stream,
            "HTTP/1.1 {status} X\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = stream.write_all(&body);
    });
    (url, rx)
}

#[test]
fn an_endpoint_is_asked_for_wav_with_the_model_s_voice_and_its_answer_read_at_24_khz() {
    // half a second at 16 kHz, stereo: mixed down and resampled to 12000 samples at 24 kHz
    let samples: Vec<i16> = (0..8_000).flat_map(|at| [(at % 200) as i16 * 50, 0]).collect();
    let mut wav = moqui_audio::wav::write(&samples, 16_000);
    wav[22..24].copy_from_slice(&2u16.to_le_bytes());
    wav[28..32].copy_from_slice(&(16_000_u32 * 4).to_le_bytes());
    wav[32..34].copy_from_slice(&4u16.to_le_bytes());
    let (url, seen) = endpoint(200, "audio/wav", wav);
    let remote = target(
        ProtocolId::ChatCompletions,
        &url,
        "tts-1",
        Some(json!({"voice": "nova"})),
    );
    let asked = Speech {
        speed: Some(1.25),
        ..speech("Your call is important.")
    };
    let mut got = 0;
    let given = speak_with(
        &remote,
        &asked,
        &mut |pcm| {
            got += pcm.len();
            true
        },
        &Call::within(Duration::from_secs(5)),
    )
    .unwrap();
    assert_eq!((given, got), (12_000, 12_000));
    let seen = seen.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(seen.starts_with("POST /v1/audio/speech "), "{seen}");
    let body: Json = serde_json::from_str(&seen[seen.find("\r\n\r\n").unwrap() + 4..]).unwrap();
    assert_eq!(
        body,
        json!({"model": "tts-1", "input": "Your call is important.", "response_format": "wav", "voice": "nova",
            "speed": 1.25})
    );
}

#[test]
fn an_endpoint_s_raw_pcm_and_its_refusal() {
    let pcm: Vec<u8> = (0..2_400_i16).flat_map(|sample| sample.to_le_bytes()).collect();
    let (url, seen) = endpoint(200, "audio/pcm", pcm);
    let remote = target(
        ProtocolId::ChatCompletions,
        &url,
        "tts-1",
        Some(json!({"response_format": "pcm"})),
    );
    let given = speak_with(&remote, &speech("Hi"), &mut |_| true, &NONE).unwrap();
    assert_eq!(given, 2_400);
    let seen = seen.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(seen.contains(r#""response_format":"pcm""#), "{seen}");
    assert!(!seen.contains("voice"), "no voice named, none sent: {seen}");
    let (url, _seen) = endpoint(500, "application/json", br#"{"error":"down"}"#.to_vec());
    let remote = target(ProtocolId::ChatCompletions, &url, "tts-1", None);
    let error = speak_with(&remote, &speech("Hi"), &mut |_| true, &NONE).unwrap_err();
    assert_eq!(error.code, "failed");
    assert!(error.message.contains("HTTP 500"), "{error}");
}

/// A second of a 440 Hz tone at 24 kHz, in 80 ms frames, through an encoder.
fn encoded(format: SpeechFormat, rate: u32, streaming: bool) -> (Vec<u8>, Encoder) {
    let mut encoder = Encoder::new(format, rate, streaming).unwrap();
    let tone: Vec<f32> = (0..TTS_RATE as usize)
        .map(|at| 0.3 * (std::f32::consts::TAU * 440.0 * at as f32 / TTS_RATE as f32).sin())
        .collect();
    let mut out = Vec::new();
    for frame in tone.chunks(FRAME) {
        out.extend(encoder.push(frame).unwrap());
    }
    (out, encoder)
}

#[test]
fn each_format_decodes_back_to_the_length_spoken() {
    // Ogg Opus at 48 kHz, a page at a time
    let (mut ogg, encoder) = encoded(SpeechFormat::OggOpus, 24_000, true);
    assert_eq!((encoder.rate(), encoder.media_type().as_str()), (48_000, "audio/ogg"));
    assert_eq!(encoder.duration_ms(), 1_000);
    ogg.extend(encoder.finish().unwrap());
    let decoded = moqui_audio::ogg::decode_opus(&ogg, 10).unwrap();
    assert!(
        (47_000..=50_000).contains(&decoded.len()),
        "{} samples at 48 kHz",
        decoded.len()
    );
    // a whole WAV at 48 kHz holds everything to the end, with its lengths
    let (held, encoder) = encoded(SpeechFormat::Wav, 48_000, false);
    assert!(held.is_empty());
    let wav = encoder.finish().unwrap();
    let read = moqui_audio::wav::read(&wav, 10).unwrap();
    assert_eq!((read.rate, read.samples.len()), (48_000, 48_000));
    // a streamed WAV at 16 kHz starts with its header at once, naming no length
    let (mut streamed, encoder) = encoded(SpeechFormat::Wav, 16_000, true);
    assert_eq!(&streamed[..4], b"RIFF");
    assert_eq!(&streamed[4..8], &u32::MAX.to_le_bytes());
    streamed.extend(encoder.finish().unwrap());
    assert_eq!(streamed.len(), 44 + 16_000 * 2);
    // raw PCM at 24 kHz is the samples as they are
    let (mut pcm, encoder) = encoded(SpeechFormat::Pcm, 24_000, true);
    assert_eq!(encoder.media_type(), "audio/pcm;rate=24000");
    pcm.extend(encoder.finish().unwrap());
    assert_eq!(pcm.len(), 24_000 * 2);
    assert_eq!(
        Encoder::new(SpeechFormat::Wav, 96_000, false).err().unwrap().code,
        "invalid"
    );
}

#[test]
fn a_wav_answer_is_read_across_any_split_and_a_bad_one_is_refused() {
    let wav = moqui_audio::wav::write(&vec![1000_i16; 4_800], 48_000);
    for split in [1, 7, 44, 45, 1000] {
        let mut decoder = PcmDecoder::wav();
        let mut out = Vec::new();
        for chunk in wav.chunks(split) {
            decoder.push(chunk, &mut out).unwrap();
        }
        decoder.finish(&mut out).unwrap();
        assert_eq!(out.len(), 2_400, "split {split}");
    }
    let mut decoder = PcmDecoder::wav();
    assert!(decoder.push(b"OggS....not a wav..", &mut Vec::new()).is_err());
}

// ---------------------------------------------------------------------------------------------------------------------
// The server's call, through the hook

const CONF: &str = r#"<moqui-conf><llm-facade enabled="true">
    <limits user-daily-tokens="50"/>
    <endpoint id="local" protocol="local" local="true"/>
    <model id="tts" endpoint="local" name="fake:tts"/>
    <model id="stt" endpoint="local" name="fake:stt"/>
    <model id="slow-tts" endpoint="local" name="fake:slow"><api-config>{"frame_ms": 100}</api-config></model>
    <model id="real-tts" endpoint="local" name="qwen3-tts-0.6b-customvoice"/>
    BINDING
</llm-facade></moqui-conf>"#;

/// A test factory with `binding` in the conf, entered, and its entity facade.
fn test_factory(binding: &str) -> (moqui_core::context::ExecutionContext, moqui_core::entity::EntityFacade) {
    moqui_core::script::clear_context_stack();
    let context =
        moqui_core::context::ExecutionContextFactory::test_context_with_conf(&CONF.replace("BINDING", binding));
    let facade = moqui_core::testing::open();
    context.factory().set_entity(facade.clone());
    (context, facade)
}

fn request<'a>(text: &'a str, format: SpeechFormat, user_id: Option<&'a str>) -> SpeakRequest<'a> {
    SpeakRequest {
        text,
        format,
        user_id,
        purpose: "test",
        ..SpeakRequest::default()
    }
}

/// A user holding EXTERNAL_USER, in `facade`.
fn external_user(facade: &moqui_core::entity::EntityFacade, user_id: &str) {
    let group = format!("{user_id}_GROUP");
    let username = user_id.to_lowercase();
    for (entity, fields) in [
        (
            "moqui.security.UserAccount",
            vec![("userId", user_id), ("username", username.as_str())],
        ),
        ("moqui.security.UserGroup", vec![("userGroupId", group.as_str())]),
        (
            "moqui.security.UserGroupMember",
            vec![("userGroupId", group.as_str()), ("userId", user_id)],
        ),
        (
            "moqui.security.UserGroupPermission",
            vec![("userGroupId", group.as_str()), ("userPermissionId", "EXTERNAL_USER")],
        ),
    ] {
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

#[test]
fn speak_text_encodes_the_bound_model_s_speech_and_keeps_the_call() {
    let (context, facade) = test_factory(r#"<bind feature="speak" model="tts"/>"#);
    let _entered = context.enter();
    let factory = context.factory();
    let text = "Thank you for calling.";
    let spoken = speak_text(factory, &request(text, SpeechFormat::OggOpus, None)).unwrap();
    let expected_ms = (fake_samples(text) * 1000 / TTS_RATE as usize) as u64;
    assert_eq!(spoken.spoken.duration_ms, expected_ms);
    assert_eq!(spoken.spoken.media_type, "audio/ogg");
    assert_eq!(spoken.spoken.provider.label, "local (fake:tts)");
    assert!(spoken.spoken.provider.local);
    let decoded = moqui_audio::decode::decode(&spoken.audio, 24_000, 60).unwrap();
    let expected = fake_samples(text);
    assert!(
        decoded.len().abs_diff(expected) < 1_500,
        "{} decoded, {expected} spoken",
        decoded.len()
    );
    for (format, rate) in [(SpeechFormat::Wav, 16_000), (SpeechFormat::Pcm, 24_000)] {
        let asked = SpeakRequest {
            rate: Some(rate),
            ..request(text, format, None)
        };
        let spoken = speak_text(factory, &asked).unwrap();
        let samples = expected * rate as usize / TTS_RATE as usize;
        let length = if format == SpeechFormat::Wav {
            moqui_audio::wav::read(&spoken.audio, 60).unwrap().samples.len()
        } else {
            spoken.audio.len() / 2
        };
        assert_eq!(length, samples, "{format:?}");
    }
    let calls = facade
        .find("moqui.llm.LlmCall")
        .unwrap()
        .eq("clientId", Value::string("test"))
        .list()
        .unwrap();
    assert_eq!(calls.len(), 3);
    assert!(calls
        .iter()
        .all(|call| call.get("modelId").map(moqui_lib::object::to_plain_string).as_deref() == Some("tts")));
}

#[test]
fn speak_refuses_with_no_binding_a_model_not_built_in_a_refused_user_and_a_spent_quota() {
    let (context, facade) = test_factory("");
    let _entered = context.enter();
    let error = speak_text(context.factory(), &request("Hi", SpeechFormat::Wav, None)).unwrap_err();
    assert_eq!(error.code, "notConfigured", "{error}");
    drop(_entered);

    let (context, facade2) = test_factory(r#"<bind feature="speak" model="real-tts"/>"#);
    let _entered = context.enter();
    let error = speak_text(context.factory(), &request("Hi", SpeechFormat::Wav, None)).unwrap_err();
    assert_eq!(error.code, "notBuiltIn", "{error}");
    drop((_entered, facade, facade2));

    let (context, facade) =
        test_factory(r#"<bind feature="speak" model="tts"/><bind feature="transcribe" model="stt"/>"#);
    let _entered = context.enter();
    external_user(&facade, "SPK_EXT");
    crate::run::test_support::grant(&facade, "SPK_SAM", moqui_core::user::GUARDED_ACCOUNT);
    for user in ["SPK_EXT", "SPK_SAM"] {
        let error = speak_text(context.factory(), &request("Hi", SpeechFormat::Wav, Some(user))).unwrap_err();
        assert_eq!(error.code, "refused", "{user}: {error}");
    }
    // nor has that user a recording as text, whole or stretch by stretch
    let wav = moqui_audio::wav::write(&[4_000_i16; 16_000], 16_000);
    let asked = |user_id: Option<&'static str>| moqui_core::llm_hooks::SpeechRequest {
        audio: &wav,
        media_type: "audio/wav",
        language: None,
        prompt: None,
        user_id,
        purpose: "test",
        feature: "",
        timeout: None,
        max_seconds: None,
        progress: None,
    };
    let heard = crate::speech::transcribe(context.factory(), &asked(None)).unwrap();
    assert!(heard.starts_with("Fake transcript"), "{heard}");
    for user in ["SPK_EXT", "SPK_SAM"] {
        let error = crate::speech::transcribe(context.factory(), &asked(Some(user))).unwrap_err();
        assert_eq!(error.code, "refused", "{user}: {error}");
    }

    // a user whose day's tokens are spent (the conf's 50)
    let registry = crate::facade(context.factory()).registry(&facade);
    let bound = registry.resolve_feature(FEATURE).unwrap();
    let mut spent = CallRecord::new(CallSource::Api, &bound);
    spent.user_id = Some("SPK_SPENT".to_string());
    spent.usage.input = 500;
    crate::usage::record_call(&facade, &Default::default(), &Default::default(), &spent).unwrap();
    let error = speak_text(context.factory(), &request("Hi", SpeechFormat::Wav, Some("SPK_SPENT"))).unwrap_err();
    assert_eq!(error.code, "quota", "{error}");
}

/// The call agent's worker keeps each sentence and turn as an `LlmCall` with its estimated use and no price on the
/// built-in engine, counted against the user's quota, which the cached check then refuses.
#[test]
fn a_call_agent_s_speech_calls_are_kept_and_its_quota_is_checked() {
    use crate::speech::{quota_exceeded, record_speech_call, SpeechCall, SpeechUse};
    let (context, facade) = test_factory(r#"<bind feature="speak" model="tts"/>"#);
    let _entered = context.enter();
    let factory = context.factory();
    let target = crate::facade(factory)
        .registry(&facade)
        .resolve_feature(FEATURE)
        .unwrap();
    let failed = SpeechError::new("failed", "the model failed");
    for (used, outcome) in [
        (
            SpeechUse::Spoken {
                chars: 20,
                audio_ms: 1_500,
            },
            Ok(()),
        ),
        (
            SpeechUse::Heard {
                audio_ms: 5_000,
                chars: 40,
            },
            Ok(()),
        ),
        (SpeechUse::Spoken { chars: 8, audio_ms: 0 }, Err(&failed)),
    ] {
        let call = SpeechCall {
            target: &target,
            user_id: Some("AGENT_SPEAKS"),
            client_id: "call-agent:CS1",
            used,
            took: Duration::from_millis(300),
            outcome,
        };
        // one of them for a paired node's call: its row names the node
        if outcome.is_err() {
            let node = moqui_core::edge::owner::Owner::paired("local-a");
            moqui_core::edge::owner::with(node, || record_speech_call(factory, &call));
        } else {
            record_speech_call(factory, &call);
        }
    }
    let calls = facade
        .find("moqui.llm.LlmCall")
        .unwrap()
        .eq("clientId", Value::string("call-agent:CS1"))
        .list()
        .unwrap();
    assert_eq!(calls.len(), 3);
    let field = |call: &moqui_core::entity::EntityValue, name: &str| {
        call.get(name)
            .map(moqui_lib::object::to_plain_string)
            .unwrap_or_default()
    };
    let mut inputs: Vec<String> = calls.iter().map(|call| field(call, "inputTokens")).collect();
    inputs.sort();
    assert_eq!(
        inputs,
        ["160", "2", "5"],
        "chars / 4, and the audio heard at 32 bytes a millisecond / 1000"
    );
    assert!(calls.iter().all(|call| field(call, "userId") == "AGENT_SPEAKS"));
    assert!(calls.iter().any(|call| field(call, "errorClass") == "server"));
    let nodes = |call| (field(call, "errorClass"), field(call, "pairedNodeId"));
    assert!(calls
        .iter()
        .map(nodes)
        .all(|(class, node)| node == if class == "server" { "local-a" } else { "" }));
    // the calls count against the user's quota (the conf's 50 tokens a day): spent, while another user is not
    assert_eq!(quota_exceeded(factory, "AGENT_FRESH").unwrap(), None);
    assert!(quota_exceeded(factory, "AGENT_SPEAKS").unwrap().is_some());
}

/// A text of this run's own, so a cache left by an earlier run is not found.
fn unique(text: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("{text} ({nanos}).")
}

/// A live call's prompt request (it does not wait), or a background fill's.
fn prompt<'a>(text: &'a str, voice: Option<&'a str>, wait: bool) -> PromptRequest<'a> {
    PromptRequest {
        text,
        voice,
        purpose: "prompt:test",
        timeout: Some(Duration::from_secs(10)),
        wait,
        ..PromptRequest::default()
    }
}

/// Removes the prompt files a test made.
fn remove_prompts(factory: &moqui_core::context::ExecutionContextFactory, locations: &[&str]) {
    for location in locations {
        let name = location.trim_start_matches("runtime://");
        let _ = std::fs::remove_file(factory.runtime_dir().join(name));
    }
}

#[test]
fn a_prompt_from_text_is_spoken_once_and_again_for_another_voice() {
    let (context, _facade) = test_factory(r#"<bind feature="speak" model="tts"/>"#);
    let _entered = context.enter();
    let factory = context.factory();
    let text = unique("Press one for sales");
    let first = text_prompt(factory, &prompt(&text, None, false)).unwrap();
    assert!(first.made);
    assert!(
        first.location.starts_with("runtime://tmp/speech-prompts/"),
        "{}",
        first.location
    );
    let read = moqui_audio::wav::read(&first.wav, 60).unwrap();
    assert_eq!(read.rate, 48_000);
    assert_eq!(read.samples.len(), fake_samples(&text) * 2);
    let again = text_prompt(factory, &prompt(&text, None, false)).unwrap();
    assert!(!again.made, "the second time comes from the cache");
    assert_eq!(
        (again.location.as_str(), again.wav.len()),
        (first.location.as_str(), first.wav.len())
    );
    let other = text_prompt(factory, &prompt(&text, Some("fake-b"), false)).unwrap();
    assert!(other.made);
    assert_ne!(other.location, first.location);
    // a bound on its length: the model stops there
    let long = unique(&"A long greeting that goes on. ".repeat(5));
    let bounded = text_prompt(
        factory,
        &PromptRequest {
            max_seconds: Some(1),
            ..prompt(&long, None, false)
        },
    )
    .unwrap();
    let samples = moqui_audio::wav::read(&bounded.wav, 60).unwrap().samples.len();
    assert!(
        (48_000..=48_000 + 2 * 2 * FRAME_SAMPLES).contains(&samples),
        "{samples}"
    );
    remove_prompts(factory, &[&first.location, &other.location, &bounded.location]);
    drop(_entered);
    // nothing bound: an answer the engine falls back from (its tones or recording)
    let (context, _facade) = test_factory("");
    let _entered = context.enter();
    let error = text_prompt(context.factory(), &prompt(&text, None, false)).unwrap_err();
    assert_eq!(error.code, "notConfigured");
}

/// A live call never waits long for a prompt: past its timeout it plays the fallback, and the failure is remembered so
/// the next calls do not try again for a few minutes; a background fill does.
#[test]
fn a_live_prompt_falls_back_within_its_timeout_and_its_failure_is_remembered() {
    let (context, _facade) = test_factory(r#"<bind feature="speak" model="slow-tts"/>"#);
    let _entered = context.enter();
    let factory = context.factory();
    // 40 characters: 30 frames at 100 ms each, three seconds
    let text = unique("Your call is important to us, hold on");
    let started = Instant::now();
    let error = text_prompt(
        factory,
        &PromptRequest {
            timeout: Some(Duration::from_millis(300)),
            ..prompt(&text, None, false)
        },
    )
    .unwrap_err();
    assert_eq!(error.code, "timeout", "{error}");
    assert!(
        started.elapsed() < Duration::from_millis(1_500),
        "{:?}",
        started.elapsed()
    );
    let started = Instant::now();
    let error = text_prompt(factory, &prompt(&text, None, false)).unwrap_err();
    assert!(error.message.contains("not tried again"), "{error}");
    assert!(
        started.elapsed() < Duration::from_millis(100),
        "{:?}",
        started.elapsed()
    );
}

/// Two calls that want the same prompt at once: the second gets the fallback at once rather than waiting for the first.
#[test]
fn a_second_live_request_for_a_prompt_being_spoken_falls_back_at_once() {
    let (context, _facade) = test_factory(r#"<bind feature="speak" model="slow-tts"/>"#);
    let _entered = context.enter();
    let factory = std::sync::Arc::clone(context.factory());
    // 8 frames at 100 ms each
    let text = unique("Hi");
    let filling = {
        let (factory, text) = (std::sync::Arc::clone(&factory), text.clone());
        std::thread::spawn(move || {
            let context = factory.new_context();
            let _entered = context.enter();
            text_prompt(&factory, &prompt(&text, None, true)).map(|spoken| (spoken.made, spoken.location))
        })
    };
    std::thread::sleep(Duration::from_millis(150));
    let started = Instant::now();
    let error = text_prompt(&factory, &prompt(&text, None, false)).unwrap_err();
    assert_eq!(error.code, "busy", "{error}");
    assert!(
        started.elapsed() < Duration::from_millis(100),
        "{:?}",
        started.elapsed()
    );
    let (made, location) = filling.join().unwrap().unwrap();
    assert!(made);
    let cached = text_prompt(&factory, &prompt(&text, None, false)).unwrap();
    assert!(!cached.made);
    remove_prompts(&factory, &[&location]);
}

/// A user's text is spoken as theirs: an external user's is refused, and the call is kept under their id.
#[test]
fn a_prompt_counts_against_the_user_it_is_spoken_for() {
    let (context, facade) = test_factory(r#"<bind feature="speak" model="tts"/>"#);
    let _entered = context.enter();
    external_user(&facade, "SPK_PEXT");
    let text = unique("Leave a message after the tone");
    let error = text_prompt(
        context.factory(),
        &PromptRequest {
            user_id: Some("SPK_PEXT"),
            ..prompt(&text, None, false)
        },
    )
    .unwrap_err();
    assert_eq!(error.code, "refused", "{error}");
    let spoken = text_prompt(
        context.factory(),
        &PromptRequest {
            user_id: Some("SPK_OWNER"),
            ..prompt(&text, None, false)
        },
    )
    .unwrap();
    let calls = facade
        .find("moqui.llm.LlmCall")
        .unwrap()
        .eq("userId", Value::string("SPK_OWNER"))
        .list()
        .unwrap();
    assert_eq!(calls.len(), 1);
    remove_prompts(context.factory(), &[&spoken.location]);
}

/// With a transaction open the call is refused unless the caller opts in, then made with it suspended; a slow model
/// past the request's timeout answers `timeout`.
#[test]
fn speak_refuses_in_a_transaction_unless_it_opts_in_and_ends_at_its_timeout() {
    let (context, facade) = test_factory(r#"<bind feature="speak" model="tts"/>"#);
    let _entered = context.enter();
    let transactions = facade.transactions_for("moqui.llm.LlmCall").unwrap();
    let ran: Result<(), moqui_lib::error::Error> =
        transactions.run(moqui_core::transaction::TransactionAttribute::UseOrBegin, None, || {
            facade.find("moqui.basic.Enumeration")?.limit(1).list()?;
            let refused = speak_text(context.factory(), &request("Hi", SpeechFormat::Pcm, None)).unwrap_err();
            assert_eq!(refused.code, "refused");
            assert!(refused.message.contains(crate::provider::IN_TRANSACTION), "{refused}");
            let opted = SpeakRequest {
                allow_in_transaction: true,
                ..request("Hi", SpeechFormat::Pcm, None)
            };
            let spoken = speak_text(context.factory(), &opted).unwrap();
            assert_eq!(spoken.audio.len(), fake_samples("Hi") * 2);
            assert!(transactions.in_transaction(), "the transaction is back after the call");
            Ok(())
        });
    ran.unwrap();
    drop(_entered);
    let (context, _facade) = test_factory(r#"<bind feature="speak" model="slow-tts"/>"#);
    let _entered = context.enter();
    let slow = SpeakRequest {
        timeout: Some(Duration::from_millis(200)),
        ..request("A sentence that takes a while", SpeechFormat::Pcm, None)
    };
    let started = Instant::now();
    let error = speak_text(context.factory(), &slow).unwrap_err();
    assert_eq!(error.code, "timeout", "{error}");
    assert!(started.elapsed() < Duration::from_millis(1_000));
}

/// An endpoint that never stops sending audio: the call fails at ten minutes of it rather than holding on.
#[test]
fn an_endpoint_that_streams_forever_is_cut_off() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else { return };
        let mut request = [0_u8; 4096];
        let _ = stream.read(&mut request);
        let mut header = moqui_audio::wav::write(&[], 24_000);
        header[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        header[40..44].copy_from_slice(&u32::MAX.to_le_bytes());
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nConnection: close\r\n\r\n"
        );
        let _ = stream.write_all(&header);
        let silence = vec![0_u8; 256 * 1024];
        while stream.write_all(&silence).is_ok() {}
    });
    let remote = target(ProtocolId::ChatCompletions, &url, "tts-1", None);
    let error = speak_with(
        &remote,
        &speech("Hi"),
        &mut |_| true,
        &Call::within(Duration::from_secs(60)),
    )
    .unwrap_err();
    assert_eq!(error.code, "failed");
    // the bytes of ten minutes are near the most a response may have: a machine under load reads that far ahead first
    assert!(
        error.message.contains("10 minutes") || error.message.contains("larger than the limit"),
        "{error}"
    );
}

#[test]
fn a_wav_answer_s_data_ends_where_its_chunk_says() {
    let mut wav = moqui_audio::wav::write(&vec![1000_i16; 2_400], 24_000);
    wav.extend_from_slice(b"LIST");
    wav.extend_from_slice(&100_u32.to_le_bytes());
    wav.extend_from_slice(&[0x55; 100]);
    let mut decoder = PcmDecoder::wav();
    let mut out = Vec::new();
    for chunk in wav.chunks(333) {
        decoder.push(chunk, &mut out).unwrap();
    }
    decoder.finish(&mut out).unwrap();
    assert_eq!(out.len(), 2_400, "the LIST chunk is not audio");
}
