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

use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::PathBuf;
use std::time::Duration;

use moqui_ml_proto::message::{read_message, write_message, Envelope};
use serde_json::json;

use super::*;
use crate::catalog::{FileLoad, Mode};
use crate::device::DeviceKind;
use crate::session::{Aside, GpuHeld};
use crate::store::need::Need;

/// `body` written as a frame and read back.
fn crossed(body: Body) -> Body {
    let mut out = Vec::new();
    write_message(&mut out, &Envelope::of_call(7, body), None).expect("writes");
    let message = read_message(&mut Cursor::new(out), None)
        .expect("reads")
        .expect("a message");
    assert_eq!(message.call, Some(7));
    message.body
}

fn need() -> Need {
    Need {
        weights_bytes: 1 << 30,
        working_bytes: 256 << 20,
        exact: true,
    }
}

/// Every request crosses as a call and comes back as the session's own, samples included.
#[test]
fn requests_round_trip() {
    let requests = vec![
        Request::Embed {
            texts: vec!["one".to_string(), "two".to_string()],
            kind: EmbedKind::Document,
        },
        Request::Classify {
            text: "x".to_string(),
            labels: vec!["a".to_string()],
            schema: Some(json!({"enum": ["a", "b"]})),
        },
        Request::Labels,
        Request::Transcribe {
            pcm: Pcm::F32(vec![0.25; 16_000]),
            language: Some("de".to_string()),
            timestamps: true,
        },
        Request::OpenStream {
            options: json!({"partials": false}),
        },
        Request::Push {
            pcm: Pcm::I16(vec![-32768, 0, 32767]),
        },
        Request::Finish,
        Request::Voices,
        Request::Speak {
            text: "Hi.".to_string(),
            voice: None,
            rate: Some(0.9),
        },
        Request::Info,
        Request::Generate {
            messages: json!([{"role": "system", "content": "Be brief."}]),
            options: json!({"tools": [], "seed": 18446744073709551615u64}),
            images: Vec::new(),
        },
    ];
    for request in requests {
        let body = Body::Call {
            request: request.clone().into(),
            timeout: Some(Duration::from_secs(3)),
        };
        let Body::Call { request: back, timeout } = crossed(body) else {
            panic!("a call");
        };
        assert_eq!(timeout, Some(Duration::from_secs(3)));
        assert_eq!(Request::from(back), request);
    }
}

/// Every event of a call (chunks, each response, each error kind) crosses and comes back the same event.
#[test]
fn events_round_trip() {
    let error = |kind| SessionError {
        model: "m".to_string(),
        mode: Mode::Chat,
        kind,
    };
    let events = vec![
        Event::Chunk(Chunk::Frame {
            pcm: (0..1920).map(|n| n as f32 / 1920.0).collect(),
            timings: json!({"visemes": [1, 2]}),
        }),
        Event::Chunk(Chunk::Token {
            token: json!({"tool": "x"}),
        }),
        Event::Done(Ok(Response::Embeddings(vec![vec![0.5; 1024], vec![-0.5; 1024]]))),
        Event::Done(Ok(Response::Classification(Classification {
            label: json!(true),
            scores: BTreeMap::from([("yes".to_string(), 0.75)]),
        }))),
        Event::Done(Ok(Response::Labels(vec!["a".to_string()]))),
        Event::Done(Ok(Response::Transcript(Transcript {
            language: Some("en".to_string()),
            segments: vec![Segment {
                start: 0.5,
                end: 2.25,
                text: "Hello.".to_string(),
                words: vec![Word {
                    start: 0.5,
                    end: 1.0,
                    text: "Hello.".to_string(),
                }],
            }],
            text: Some("Hello.".to_string()),
        }))),
        Event::Done(Ok(Response::StreamOpened)),
        Event::Done(Ok(Response::Heard {
            said: json!({"events": [{"type": "speech", "reply": 1, "samples": 3}], "slots": 9, "used": 2}),
            pcm: vec![0.25, -1.0, 1.0],
        })),
        Event::Done(Ok(Response::Heard {
            said: json!({"events": []}),
            pcm: Vec::new(),
        })),
        Event::Done(Ok(Response::Speech(vec![SpeechEvent {
            speech: false,
            start: 0.0,
            end: 0.3,
        }]))),
        Event::Done(Ok(Response::Voices(vec![json!("ryan")]))),
        Event::Done(Ok(Response::Spoken {
            frames: 12,
            stopped: false,
        })),
        Event::Done(Ok(Response::Info(json!({"name": "qwen3"})))),
        Event::Done(Ok(Response::Generated {
            tokens: 3,
            stopped: true,
            result: json!({"text": "ok"}),
        })),
        Event::Done(Err(error(ErrorKind::Config("c".to_string())))),
        Event::Done(Err(error(ErrorKind::Busy("b".to_string())))),
        Event::Done(Err(error(ErrorKind::Admission(Refusal {
            need: need(),
            need_now: 5,
            available: None,
            limit: Some(1 << 33),
            held: 7,
            gpu: Some(Box::new(crate::session::OnGpu {
                device: "cuda:1".to_string(),
                available: Some(9),
            })),
        })))),
        Event::Done(Err(error(ErrorKind::Load("l".to_string())))),
        Event::Done(Err(error(ErrorKind::Script("s".to_string())))),
        Event::Done(Err(error(ErrorKind::Interrupted("i".to_string())))),
        Event::Done(Err(error(ErrorKind::Panic("p".to_string())))),
        Event::Done(Err(error(ErrorKind::Contract("k".to_string())))),
        Event::Done(Err(error(ErrorKind::Closed("x".to_string())))),
    ];
    for event in events {
        // a failure says on the server what the engine says (the protocol's Display mirrors the engine's)
        if let Event::Done(Err(error)) = &event {
            let wire: w::SessionError = error.clone().into();
            assert_eq!(wire.to_string(), error.to_string());
        }
        let back = body_event(crossed(event_body(event.clone()))).expect("an event");
        assert_eq!(back, event);
    }
    assert!(body_event(Body::Close).is_none());
}

/// The engine's settings, a model spec, an open's bounds, a fit, the loaded models and a log level cross and come
/// back the same.
#[test]
fn the_engine_s_types_round_trip() {
    let config = EngineConfig {
        models_location: PathBuf::from("/runtime/models"),
        model_roots: vec![PathBuf::from("/data")],
        download: DownloadPolicy::Never,
        threads: 3,
        device: DeviceKind::Metal(0),
        isolation: Isolation::Worker,
        stop_grace: Duration::from_millis(1500),
        ..EngineConfig::default()
    };
    let Body::Configure(back) = crossed(Body::Configure(moqui_ml_proto::message::Configure::of(
        config.clone().into(),
    ))) else {
        panic!("a configure");
    };
    assert_eq!(format!("{:?}", EngineConfig::from(back.engine)), format!("{config:?}"));
    // the protocol's defaults are the engine's, so a server without the engine configures it as the engine would
    assert_eq!(
        format!("{:?}", EngineConfig::from(w::EngineConfig::default())),
        format!("{:?}", EngineConfig::default())
    );

    let spec = ModelSpec {
        id: "qwen3-asr-0.6b".to_string(),
        mode: Mode::Stt,
        script: PathBuf::from("/ml/qwen3_asr.js"),
        script_sha256: None,
        settings: json!({"quantize": "q8_0"}),
        dir: PathBuf::from("/runtime/models/qwen3-asr-0.6b"),
        files: vec!["model.safetensors".to_string()],
        file_sha256: vec![("model.safetensors".to_string(), "0".repeat(64))],
        file_loads: vec![(
            "model.safetensors".to_string(),
            FileLoad {
                only: Some("thinker.".to_string()),
                quantize: true,
                ..FileLoad::default()
            },
        )],
        need: need(),
        dtype: None,
        device: Some(DeviceKind::Cpu),
        lib_roots: vec![PathBuf::from("/ml")],
    };
    let give_up = || false;
    let bounds = OpenBounds {
        wait: Some(Duration::from_millis(40)),
        give_up: Some(&give_up),
        affinity: Some("conv-1"),
        checked: &[],
    };
    let body = Body::Open {
        spec: spec.clone().into(),
        caller: "u1".to_string(),
        options: json!({}),
        bounds: (&bounds).into(),
    };
    let Body::Open {
        spec: back,
        bounds: wire_bounds,
        ..
    } = crossed(body)
    else {
        panic!("an open");
    };
    assert_eq!(format!("{:?}", ModelSpec::from(back)), format!("{spec:?}"));
    let cancelled = || true;
    let back = open_bounds(&wire_bounds, Some(&cancelled));
    assert_eq!((back.wait, back.affinity), (bounds.wait, bounds.affinity));
    assert!(back.give_up.is_some_and(|give_up| give_up()));

    let Body::Fit(fit) = crossed(Body::Fit(Fit::Tight.into())) else {
        panic!("a fit");
    };
    assert_eq!(Fit::from(fit), Fit::Tight);
    let loaded = LoadedModel {
        id: "m".to_string(),
        mode: Mode::Embed,
        busy: 1,
        idle: 0,
        bytes: 42,
        gpus: vec![GpuHeld {
            device: "cuda:0".to_string(),
            bytes: 40,
            movable: 30,
            steps: 3,
            back: 2,
        }],
        aside: Some(Aside {
            layers: 2,
            of: 40,
            rate: Some(70),
            rate_before: Some(90),
            model: Some("tts".to_string()),
        }),
    };
    assert_eq!(LoadedModel::from(w::LoadedModel::from(loaded.clone())), loaded);
    for level in [
        LogLevel::Trace,
        LogLevel::Debug,
        LogLevel::Info,
        LogLevel::Warn,
        LogLevel::Error,
    ] {
        assert_eq!(LogLevel::from(WireLogLevel::from(level)), level);
    }
}
