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

use serde_json::json;

use super::*;
use crate::types::{
    Aside, Classification, DeviceKind, DownloadPolicy, EmbedKind, ErrorKind, FileLoad, GpuHeld, Isolation, PlanReport,
    Refusal, Segment, SpeechEvent, Transcript, Word,
};

/// A directory of its own for a test, removed when it drops.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("moqui-ml-proto-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a scratch directory");
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn round_trip(message: &Envelope) -> Envelope {
    let mut out = Vec::new();
    write_message(&mut out, message, None).expect("writes");
    let mut input = Cursor::new(out);
    let back = read_message(&mut input, None).expect("reads").expect("a message");
    assert_eq!(read_message(&mut input, None).expect("the end"), None);
    back
}

fn need() -> Need {
    Need {
        weights_bytes: 1_191_586_416,
        working_bytes: 300 << 20,
        exact: false,
    }
}

fn config() -> EngineConfig {
    EngineConfig {
        enabled: true,
        models_location: PathBuf::from("/srv/moqui/runtime/models"),
        model_roots: vec![PathBuf::from("/data/models")],
        download: DownloadPolicy::Auto,
        threads: 6,
        max_concurrent: 4,
        max_memory_mb: 16_384,
        idle_unload_minutes: 15,
        engine: EngineName::Candle,
        device: DeviceKind::Vulkan(1),
        isolation: Isolation::InProcess,
        queue_depth: 32,
        caller_queue_share: 4,
        caller_session_share: 0,
        queue_timeout: Duration::from_secs(60),
        call_timeout: Duration::from_millis(120_500),
        load_timeout: Duration::from_secs(600),
        stop_grace: Duration::from_nanos(2_000_000_123),
        heap_floor_mb: 256,
        map_weights: false,
    }
}

fn spec() -> ModelSpec {
    ModelSpec {
        id: "qwen3-tts-0.6b-customvoice".to_string(),
        mode: Mode::Tts,
        script: PathBuf::from("/srv/moqui/runtime/components/base/framework/ml/qwen3_tts.js"),
        script_sha256: Some("ab".repeat(32)),
        settings: json!({"quantize": "q8_0", "temperature": 0.9, "big": 12345678901234567890u64, "list": [1, 2.5]}),
        dir: PathBuf::from("/srv/moqui/runtime/models/qwen3-tts"),
        files: vec![
            "model.safetensors".to_string(),
            "speech_tokenizer/model.safetensors".to_string(),
        ],
        file_sha256: vec![("model.safetensors".to_string(), "cd".repeat(32))],
        file_loads: vec![(
            "speech_tokenizer/model.safetensors".to_string(),
            FileLoad {
                only: Some("decoder.".to_string()),
                quantize: false,
                ..FileLoad::default()
            },
        )],
        need: need(),
        dtype: Some("bf16".to_string()),
        device: Some(DeviceKind::Cuda(0)),
        lib_roots: vec![PathBuf::from("/srv/moqui/runtime/components/base/framework/ml")],
    }
}

fn transcript() -> Transcript {
    Transcript {
        language: Some("en".to_string()),
        segments: vec![Segment {
            start: 0.0,
            end: 1.28,
            text: "Hello there.".to_string(),
            words: vec![
                Word {
                    start: 0.0,
                    end: 0.4,
                    text: "Hello".to_string(),
                },
                Word {
                    start: 0.5,
                    end: 1.28,
                    text: "there.".to_string(),
                },
            ],
        }],
        text: None,
    }
}

/// Every request, chunk, response and error a call can carry.
fn calls() -> Vec<Body> {
    let call = |request| Body::Call {
        request,
        timeout: Some(Duration::from_millis(1500)),
    };
    let mut bodies = vec![
        call(Request::Embed {
            texts: vec!["a".to_string(), "b c".to_string()],
            kind: EmbedKind::Query,
        }),
        call(Request::Classify {
            text: "is this spam?".to_string(),
            labels: vec!["spam".to_string(), "ham".to_string()],
            schema: Some(json!({"type": "boolean"})),
        }),
        call(Request::Labels),
        call(Request::Transcribe {
            pcm: Pcm::F32(vec![0.0, -1.0, 1.0, 0.123_456_78, f32::MIN_POSITIVE, -0.0]),
            language: Some("en".to_string()),
            timestamps: true,
        }),
        call(Request::OpenStream {
            options: json!({"language": null, "partials": true}),
        }),
        call(Request::Push {
            pcm: Pcm::I16(vec![i16::MIN, -1, 0, 1, i16::MAX]),
        }),
        call(Request::Hear {
            pcm: Pcm::F32(vec![0.5, -0.5]),
            notes: json!([{"tell": "user", "text": "hello"}, {"see": false}]),
        }),
        call(Request::See {
            picture: vec![0xff, 0xd8, 0, 7],
        }),
        call(Request::Finish),
        call(Request::Voices),
        call(Request::Speak {
            text: "Good morning.".to_string(),
            voice: Some("ryan".to_string()),
            rate: Some(1.25),
        }),
        call(Request::Info),
        Body::Call {
            request: Request::Generate {
                messages: json!([{"role": "user", "content": "hi"}]),
                options: json!({"max_tokens": 64, "temperature": 0.7}),
                images: Vec::new(),
            },
            timeout: None,
        },
        call(Request::Generate {
            messages: json!([{"role": "user", "content": [crate::image::part(0), crate::image::part(1)]}]),
            options: json!({}),
            images: vec![vec![0x89, b'P', 0, 255], vec![7; 3]],
        }),
        call(Request::GenerateImage {
            prompt: "Make it snow".to_string(),
            options: json!({"seed": 7}),
            images: vec![vec![0x89, b'P', 0, 255], vec![7; 3]],
        }),
        call(Request::GenerateVideo {
            prompt: "A fox runs".to_string(),
            options: json!({"frames": 25}),
        }),
        Body::Chunk(Chunk::Frame {
            pcm: (0..1920).map(|n| (n as f32 * 0.01).sin()).collect(),
            timings: json!({"words": [{"text": "Good", "start": 0.0}]}),
        }),
        Body::Chunk(Chunk::Token { token: json!("Hel") }),
        Body::Taken { chunks: u64::MAX },
        Body::Done(Response::Embeddings {
            vectors: vec![vec![0.1, 0.2, 0.3], vec![], vec![-4.5]],
        }),
        Body::Done(Response::Classification(Classification {
            label: json!("spam"),
            scores: BTreeMap::from([("spam".to_string(), 0.93), ("ham".to_string(), 0.07)]),
        })),
        Body::Done(Response::Labels(vec!["yes".to_string(), "no".to_string()])),
        Body::Done(Response::Transcript(transcript())),
        Body::Done(Response::StreamOpened),
        Body::Done(Response::Speech(vec![SpeechEvent {
            speech: true,
            start: 0.25,
            end: 1.5,
        }])),
        Body::Done(Response::Voices(vec![json!({"id": "ryan", "language": "en"})])),
        Body::Done(Response::Spoken {
            frames: 42,
            stopped: true,
        }),
        Body::Done(Response::Info(json!({"contextLength": 32768}))),
        Body::Done(Response::Generated {
            tokens: 7,
            stopped: false,
            result: json!({"text": "Hello!", "finish_reason": "stop"}),
        }),
        Body::Chunk(Chunk::Step {
            step: json!({"step": 1, "steps": 8}),
        }),
        Body::Chunk(Chunk::Pictures {
            frames: 2,
            width: 2,
            height: 1,
            pixels: (0..12).collect(),
        }),
        Body::Done(Response::Video {
            stopped: false,
            result: json!({"seed": 9}),
        }),
        Body::Done(Response::Image {
            pixels: (0..24).collect(),
            width: 4,
            height: 2,
            stopped: false,
            result: json!({"seed": 9}),
        }),
        Body::Done(Response::Image {
            pixels: Vec::new(),
            width: 4,
            height: 2,
            stopped: true,
            result: json!({}),
        }),
    ];
    let kinds = vec![
        ErrorKind::Config("the engine is off (ml@enabled)".to_string()),
        ErrorKind::Busy("the queue is full".to_string()),
        ErrorKind::Admission(Refusal {
            need: need(),
            need_now: 300 << 20,
            available: Some(1 << 30),
            limit: None,
            held: 0,
            gpu: None,
        }),
        ErrorKind::Admission(Refusal {
            need: need(),
            need_now: 300 << 20,
            available: Some(1 << 30),
            limit: None,
            held: 0,
            gpu: Some(Box::new(crate::types::OnGpu {
                device: "cuda:0".to_string(),
                available: Some(100 << 20),
            })),
        }),
        ErrorKind::Load("no such file".to_string()),
        ErrorKind::Script("TypeError: x is undefined".to_string()),
        ErrorKind::Interrupted("the deadline passed".to_string()),
        ErrorKind::Panic("index out of bounds".to_string()),
        ErrorKind::Contract("not a tts model".to_string()),
        ErrorKind::Closed("the engine has shut down".to_string()),
    ];
    for kind in kinds {
        bodies.push(Body::Failed(SessionError {
            model: "qwen3-asr-0.6b".to_string(),
            mode: Mode::Stt,
            kind,
        }));
    }
    bodies
}

/// Every message crosses and comes back equal, its call and session with it.
#[test]
fn every_message_round_trips() {
    let device = DeviceInfo {
        kind: DeviceKind::Cuda(0).into(),
        name: "NVIDIA GeForce RTX 4090".to_string(),
        total_bytes: Some(24_564 << 20),
        free_bytes: Some(23_000 << 20),
        bf16: Some(true),
        integrated: None,
        beats_cpu: None,
    };
    let memory = Memory {
        total_bytes: Some(64 << 30),
        available_bytes: Some(40 << 30),
    };
    let mut bodies = vec![
        Body::Hello(Hello {
            protocol: (1, 3),
            version: "0.0.1".to_string(),
            revision: Some("4644703bb0c1".to_string()),
            engine: EngineName::Candle,
            built_with: vec!["cpu".to_string(), "cuda".to_string()],
            devices: vec![device.clone()],
            memory,
        }),
        Body::Welcome { protocol: 1 },
        Body::Refused {
            reason: "versions 2..3 do not meet 1..1".to_string(),
        },
        Body::Configure(Configure {
            engine: config(),
            lib_roots: vec![PathBuf::from("/srv/moqui/runtime/components/base/framework/ml")],
            script_roots: vec![PathBuf::from("/srv/moqui/runtime/components/base/framework/ml/models")],
            kernel_cache: Some(PathBuf::from("/srv/moqui/runtime/models/.kernels")),
            spill: Some(PathBuf::from("/srv/moqui/runtime/tmp/ml-helper")),
            files_locations: vec![PathBuf::from("/mnt/models/qwen4")],
        }),
        Body::Open {
            spec: spec(),
            caller: "user-100000".to_string(),
            options: json!({"voice": "ryan"}),
            bounds: OpenBounds {
                wait: Some(Duration::from_millis(250)),
                affinity: Some("conversation-7".to_string()),
                checked: Vec::new(),
            },
        },
        Body::Opened,
        Body::Cancel { ask: true },
        Body::Close,
        Body::AskFit {
            model: "qwen3-asr-0.6b".to_string(),
            need: need(),
        },
        Body::Fit(Fit::TooLarge),
        Body::AskPlace { spec: Box::new(spec()) },
        Body::Placed(FitReport {
            fit: Fit::Tight,
            device: Some("cuda:0".to_string()),
            need: need(),
            free: Some(2 << 30),
            total: Some(16 << 30),
            note: None,
            plan: Some(PlanReport {
                device: "cuda:0".to_string(),
                budget: 15 << 30,
                layers: 40,
                device_layers: 21,
                second_device: Some("cuda:1".to_string()),
                second_layers: 19,
                contexts: 2,
                contexts_chosen: true,
                context: 131072,
                kv_cache: "f16".to_string(),
                text: "budget 15.0 GB: …".to_string(),
                ..PlanReport::default()
            }),
        }),
        Body::Unload {
            model: "qwen3-asr-0.6b".to_string(),
        },
        Body::Unloaded { sessions: 2 },
        Body::AskStatus,
        Body::Status(Status {
            loaded: vec![LoadedModel {
                id: "qwen3-asr-0.6b".to_string(),
                mode: Mode::Stt,
                busy: 1,
                idle: 2,
                bytes: 900 << 20,
                gpus: vec![GpuHeld {
                    device: "cuda:0".to_string(),
                    bytes: 800 << 20,
                    movable: 700 << 20,
                    steps: 100 << 20,
                    back: 0,
                }],
                aside: Some(Aside {
                    layers: 2,
                    of: 40,
                    ..Aside::default()
                }),
            }],
            queued: vec![Queued {
                mode: Mode::Chat,
                waiting: 3,
            }],
            memory,
            devices: vec![device],
            held: Some("held to its directories".to_string()),
        }),
        Body::Log(LogRecord {
            level: LogLevel::Warn,
            model: Some("qwen3-tts".to_string()),
            message: "slow \"frame\"\nsecond line".to_string(),
        }),
        Body::Error {
            message: "not a message".to_string(),
        },
        Body::Shutdown,
    ];
    bodies.extend(calls());
    for (n, body) in bodies.into_iter().enumerate() {
        let message = Envelope {
            call: Some(n as u64 * 1_000_003),
            session: (n % 2 == 0).then_some(n as u64),
            body,
        };
        assert_eq!(round_trip(&message), message);
    }
    assert_eq!(
        round_trip(&Envelope::new(Body::Shutdown)),
        Envelope::new(Body::Shutdown)
    );
}

/// Samples cross as raw little-endian bytes in the payload: every bit of an f32 (a NaN's too) and every i16.
#[test]
fn samples_cross_bit_for_bit_in_the_payload() {
    let odd = [
        f32::NAN,
        f32::INFINITY,
        -f32::INFINITY,
        f32::from_bits(0x7fc0_1234),
        1e-45,
        -0.0,
    ];
    let frame = Envelope::of_call(
        1,
        Body::Chunk(Chunk::Frame {
            pcm: odd.to_vec(),
            timings: Value::Null,
        }),
    );
    let bytes = frame.to_frame(None).expect("frames");
    assert_eq!(bytes.payload.len(), odd.len() * 4);
    assert_eq!(&bytes.payload[..4], &f32::NAN.to_le_bytes());
    let header: Value = serde_json::from_slice(&bytes.header).expect("JSON");
    assert_eq!(header["blob"], json!({"kind": "f32", "len": 6}));
    assert!(header["body"]["chunk"]["frame"].get("pcm").is_none(), "{header}");
    let Body::Chunk(Chunk::Frame { pcm, .. }) = Envelope::from_frame(&bytes, None).expect("reads").body else {
        panic!("a frame");
    };
    let bits: Vec<u32> = pcm.iter().map(|s| s.to_bits()).collect();
    assert_eq!(bits, odd.iter().map(|s| s.to_bits()).collect::<Vec<_>>());
    // embeddings: one payload, the vectors' lengths in the header
    let vectors = vec![vec![1.0, 2.0], vec![3.0; 1024]];
    let done = Envelope::of_call(2, Body::Done(Response::Embeddings { vectors }));
    let bytes = done.to_frame(None).expect("frames");
    let header: Value = serde_json::from_slice(&bytes.header).expect("JSON");
    assert_eq!(header["blob"]["rows"], json!([2, 1024]));
    assert_eq!(bytes.payload.len(), 1026 * 4);
}

/// A payload that does not match its header, a header that is not a message, and a body this side does not know are
/// errors naming the call, so the error can be answered to it.
#[test]
fn a_bad_message_is_an_error_with_its_call() {
    let message = Envelope::of_call(
        9,
        Body::Call {
            request: Request::Push {
                pcm: Pcm::F32(vec![0.5; 10]),
            },
            timeout: None,
        },
    );
    let mut frame = message.to_frame(None).expect("frames");
    frame.payload.pop();
    let error = Envelope::from_frame(&frame, None).unwrap_err();
    assert_eq!(error.call(), Some(9), "{error}");
    frame.payload.clear();
    assert_eq!(Envelope::from_frame(&frame, None).unwrap_err().call(), Some(9));
    let unknown = Frame {
        header: br#"{"call": 12, "body": {"teleport": {}}}"#.to_vec(),
        payload: Vec::new(),
    };
    let error = Envelope::from_frame(&unknown, None).unwrap_err();
    assert_eq!(error.call(), Some(12), "{error}");
    let stray = Frame {
        header: br#"{"call": 13, "body": "shutdown"}"#.to_vec(),
        payload: b"extra".to_vec(),
    };
    assert_eq!(Envelope::from_frame(&stray, None).unwrap_err().call(), Some(13));
    let not_json = Frame {
        header: b"not json".to_vec(),
        payload: Vec::new(),
    };
    assert_eq!(Envelope::from_frame(&not_json, None).unwrap_err().call(), None);
    // embeddings whose lengths do not add up
    let bad_rows = Frame {
        header:
            br#"{"call": 14, "body": {"done": {"embeddings": {}}}, "blob": {"kind": "f32", "len": 2, "rows": [3]}}"#
                .to_vec(),
        payload: vec![0; 8],
    };
    assert_eq!(Envelope::from_frame(&bad_rows, None).unwrap_err().call(), Some(14));
}

/// Samples past the payload's limit cross as a file in the spill directory, read from there and removed; a file
/// outside the directory, or with no directory to read from, is refused.
#[test]
fn large_samples_cross_as_a_file_under_the_spill_directory() {
    let spill = Scratch::new("spill");
    let samples: Vec<f32> = (0..1000).map(|n| n as f32 / 7.0).collect();
    let message = Envelope::on_session(
        Some(3),
        5,
        Body::Call {
            request: Request::Transcribe {
                pcm: Pcm::F32(samples.clone()),
                language: None,
                timestamps: false,
            },
            timeout: None,
        },
    );
    assert!(matches!(
        message.to_frame_within(None, 1000),
        Err(ProtoError::TooLarge { part: "payload", .. })
    ));
    let (frame, _) = message.to_frame_within(Some(&spill.0), 1000).expect("spills");
    assert!(frame.payload.is_empty());
    let header: Value = serde_json::from_slice(&frame.header).expect("JSON");
    let file = PathBuf::from(header["blob"]["file"].as_str().expect("a file"));
    assert!(file.starts_with(&spill.0) && file.is_file(), "{file:?}");
    // no directory to read from, and another directory: refused, the file left alone
    assert!(matches!(
        Envelope::from_frame(&frame, None),
        Err(ProtoError::File { .. })
    ));
    let elsewhere = Scratch::new("elsewhere");
    assert!(matches!(
        Envelope::from_frame(&frame, Some(&elsewhere.0)),
        Err(ProtoError::File { .. })
    ));
    let back = Envelope::from_frame(&frame, Some(&spill.0)).expect("reads the file");
    assert_eq!(back, message);
    assert!(!file.exists(), "the file is removed once read");
    // a path that climbs out of the directory to a real file is refused, and the file left alone
    let target = elsewhere.0.join("x.bin");
    std::fs::write(&target, [0u8; 4]).expect("writes");
    let climbing = spill
        .0
        .join("..")
        .join(elsewhere.0.file_name().expect("a name"))
        .join("x.bin");
    let outside = Frame {
        header: serde_json::to_vec(&json!({"call": 4, "session": 5,
            "body": {"call": {"request": {"push": {}}, "timeout": null}},
            "blob": {"kind": "f32", "len": 1, "file": climbing}}))
        .expect("JSON"),
        payload: Vec::new(),
    };
    let error = Envelope::from_frame(&outside, Some(&spill.0)).unwrap_err();
    assert!(error.to_string().contains("not in"), "{error}");
    assert!(target.is_file());
}

/// The server agrees on the highest version both speak and refuses a hello whose versions do not meet; a helper takes
/// only a welcome within its own.
#[test]
fn the_handshake_refuses_versions_that_do_not_meet() {
    let hello = Hello::new("0.0.1");
    assert_eq!(agree(&hello), Ok(PROTOCOL.1));
    let newer = Hello {
        protocol: (PROTOCOL.1 + 1, PROTOCOL.1 + 2),
        ..hello.clone()
    };
    let error = agree(&newer).unwrap_err();
    assert!(matches!(error, ProtoError::Version { .. }), "{error}");
    let wider = Hello {
        protocol: (0, PROTOCOL.1 + 5),
        ..hello
    };
    assert_eq!(agree(&wider), Ok(PROTOCOL.1));
    assert_eq!(check_welcome(PROTOCOL.0), Ok(PROTOCOL.0));
    assert!(check_welcome(PROTOCOL.1 + 1).is_err());
}

/// A helper of each version this side speaks is agreed with at its own, and what it does is told by the version.
#[test]
fn a_helper_of_an_older_version_is_agreed_with_at_its_own() {
    assert_eq!(PROTOCOL, (1, 8));
    let current = Hello::new("0.0.1");
    assert_eq!(current.engine, EngineName::Candle);
    assert_eq!(agree(&current), Ok(crate::LIVE));
    assert!(reads_files_locations(&current));
    // a helper of version 4 says its status once ready (plans/archive/Candle-Vulkan.md V6); one welcomed before it does not
    assert!(says_ready_status(crate::READY_STATUS) && !says_ready_status(crate::FILES_LOCATIONS));
    // one of version 4 takes no images
    assert!(takes_images(crate::IMAGES) && !takes_images(crate::READY_STATUS));
    // and one of version 5 makes none
    assert!(makes_images(crate::MAKES_IMAGES) && !makes_images(crate::IMAGES));
    assert!(paces_chunks(crate::PACES_CHUNKS) && !paces_chunks(crate::MAKES_IMAGES));
    assert!(converses(crate::LIVE) && !converses(crate::PACES_CHUNKS));
    // a helper of version 2 does not read the files locations
    let two = Hello {
        protocol: (1, 2),
        ..current.clone()
    };
    assert!(!reads_files_locations(&two));
    let older = Hello {
        protocol: (1, 1),
        ..current.clone()
    };
    assert_eq!(agree(&older), Ok(1));
    // a helper this side refuses reads nothing
    let newer = Hello {
        protocol: (PROTOCOL.1 + 1, PROTOCOL.1 + 2),
        ..current
    };
    assert!(!reads_files_locations(&newer));
    // the helper takes a version 1 server's welcome
    assert_eq!(check_welcome(1), Ok(1));
}

/// A hello of another protocol is refused for its versions however the rest of it has changed: a device kind, an
/// engine and fields this side does not know, a field gone, a field of another kind. At this side's version, a device
/// or an engine it does not know reads as an open name (the server passes over it), and a hello whose fields do not
/// read is refused for them.
#[test]
fn a_hello_is_agreed_on_its_versions_before_the_rest_of_it_reads() {
    let frame_of = |header: Value| Frame {
        header: serde_json::to_vec(&header).expect("JSON"),
        payload: Vec::new(),
    };
    let theirs = (PROTOCOL.1 + 1, PROTOCOL.1 + 2);
    let newer = frame_of(
        json!({"body": {"hello": {"protocol": [theirs.0, theirs.1], "version": "0.2.0",
        "engine": "onnx", "devices": [{"kind": "rocm:0", "name": "AMD Radeon", "vram": 1}], "memory": "lots"}}}),
    );
    let error = read_hello(&newer).unwrap_err();
    assert_eq!(error, ProtoError::Version { ours: PROTOCOL, theirs });
    assert_eq!(Envelope::from_frame(&newer, None).unwrap_err(), error);
    let reason = format!(
        "protocol versions {}..{} do not meet this side's {}..{}",
        theirs.0, theirs.1, PROTOCOL.0, PROTOCOL.1
    );
    assert_eq!(refusal(&error), Body::Refused { reason: reason.clone() });
    assert_eq!(
        round_trip(&Envelope::new(refusal(&error))).body,
        Body::Refused { reason }
    );

    // this side's version: the device and the engine it does not know are kept by name, and a field it does not know
    // passed over
    let current = json!({"body": {"hello": {"protocol": [PROTOCOL.0, PROTOCOL.1], "version": "0.1.0",
        "engine": "onnx", "built_with": ["cpu", "rocm"],
        "devices": [
            {"kind": "cpu", "name": "x86_64", "total_bytes": null, "free_bytes": null},
            {"kind": "rocm:0", "name": "AMD Radeon", "total_bytes": 17_179_869_184u64, "free_bytes": null}],
        "memory": {"total_bytes": null, "available_bytes": null}, "later": true}}});
    let (hello, agreed) = read_hello(&frame_of(current.clone())).expect("reads");
    assert_eq!(agreed, PROTOCOL.1);
    assert_eq!(hello.engine, EngineName::Other("onnx".to_string()));
    assert!(!hello.engine.known() && EngineName::Candle.known());
    // a helper from before the hello carried its revision: unknown, and written back without one
    assert_eq!(hello.revision, None);
    assert_eq!(hello.devices[0].kind.known(), Some(DeviceKind::Cpu));
    assert_eq!(hello.devices[1].kind, DeviceName::Other("rocm:0".to_string()));
    assert_eq!(hello.devices[1].kind.known(), None);
    // written back as it came
    let back = round_trip(&Envelope::new(Body::Hello(hello.clone())));
    assert_eq!(back.body, Body::Hello(hello));

    // this side's version with a field that does not read: refused for it, not for the versions
    let mut bad = current;
    bad["body"]["hello"]["memory"] = json!("lots");
    let error = read_hello(&frame_of(bad)).unwrap_err();
    assert!(matches!(error, ProtoError::Message { .. }), "{error}");
    let Body::Refused { reason } = refusal(&error) else {
        panic!("a refusal");
    };
    assert!(reason.starts_with("not a message"), "{reason}");
    // a first message that is not a hello
    let shutdown = Envelope::new(Body::Shutdown).to_frame(None).expect("frames");
    let error = read_hello(&shutdown).unwrap_err();
    assert!(error.to_string().contains("not its hello"), "{error}");
}

/// serde_json writes a NaN or an infinity as `null`, which does not read back as an `f64`: they cross as 0 and the
/// largest finite number of their sign, so the answer reads.
#[test]
fn numbers_that_are_not_finite_cross_as_finite_ones() {
    let done = |response| Envelope::of_call(1, Body::Done(response));
    let transcript = Transcript {
        language: None,
        segments: vec![Segment {
            start: f64::NAN,
            end: f64::INFINITY,
            text: "a".to_string(),
            words: vec![Word {
                start: f64::NEG_INFINITY,
                end: 0.5,
                text: "a".to_string(),
            }],
        }],
        text: None,
    };
    let Body::Done(Response::Transcript(back)) = round_trip(&done(Response::Transcript(transcript))).body else {
        panic!("a transcript");
    };
    let segment = &back.segments[0];
    assert_eq!((segment.start, segment.end), (0.0, f64::MAX));
    assert_eq!((segment.words[0].start, segment.words[0].end), (f64::MIN, 0.5));
    let scores = BTreeMap::from([("a".to_string(), f64::NAN), ("b".to_string(), f64::INFINITY)]);
    let classification = Response::Classification(Classification {
        label: json!("a"),
        scores,
    });
    let Body::Done(Response::Classification(back)) = round_trip(&done(classification)).body else {
        panic!("a classification");
    };
    assert_eq!(
        back.scores,
        BTreeMap::from([("a".to_string(), 0.0), ("b".to_string(), f64::MAX)])
    );
    let speech = Response::Speech(vec![SpeechEvent {
        speech: true,
        start: f64::NAN,
        end: f64::NEG_INFINITY,
    }]);
    let Body::Done(Response::Speech(back)) = round_trip(&done(speech)).body else {
        panic!("speech");
    };
    assert_eq!((back[0].start, back[0].end), (0.0, f64::MIN));
    let speak = Envelope::of_call(
        2,
        Body::Call {
            request: Request::Speak {
                text: "a".to_string(),
                voice: None,
                rate: Some(f64::NAN),
            },
            timeout: None,
        },
    );
    let Body::Call {
        request: Request::Speak { rate, .. },
        ..
    } = round_trip(&speak).body
    else {
        panic!("a speak");
    };
    assert_eq!(rate, Some(0.0));
}

/// A writer whose link is gone.
struct Closed;

impl Write for Closed {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        Err(std::io::ErrorKind::BrokenPipe.into())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn files_in(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .expect("a directory")
        .map(|entry| entry.expect("an entry").path())
        .collect()
}

/// A file spilled for a frame that is not written (the link gone, a header over its limit) is removed.
#[test]
fn a_spilled_file_of_a_frame_not_written_is_removed() {
    let spill = Scratch::new("unsent");
    let push = |language: Option<String>| {
        Envelope::of_call(
            1,
            Body::Call {
                request: Request::Transcribe {
                    pcm: Pcm::F32(vec![0.25; 1000]),
                    language,
                    timestamps: false,
                },
                timeout: None,
            },
        )
    };
    let error = write_message_within(&mut Closed, &push(None), Some(&spill.0), 1000).unwrap_err();
    assert!(matches!(error, ProtoError::Io { .. }), "{error}");
    assert_eq!(files_in(&spill.0), Vec::<PathBuf>::new());
    let long = "x".repeat(crate::frame::MAX_HEADER);
    let error = write_message_within(&mut Vec::new(), &push(Some(long)), Some(&spill.0), 1000).unwrap_err();
    assert!(matches!(error, ProtoError::TooLarge { part: "header", .. }), "{error}");
    assert_eq!(files_in(&spill.0), Vec::<PathBuf>::new());
    // a frame its caller made and could not write: discard removes its file
    let (frame, file) = push(None).to_frame_within(Some(&spill.0), 1000).expect("spills");
    assert!(file.expect("a file").is_file());
    discard(&frame, &spill.0);
    assert_eq!(files_in(&spill.0), Vec::<PathBuf>::new());
}

/// A file in the spill directory is removed when its message is refused: a size that is not the header's, a payload
/// too, samples the body cannot take, a header that does not read.
#[test]
fn a_spilled_file_of_a_refused_message_is_removed() {
    let spill = Scratch::new("refused");
    let file = spill.0.join("x.bin");
    let refused = |header: Value, payload: Vec<u8>| {
        std::fs::write(&file, [0u8; 8]).expect("writes");
        let frame = Frame {
            header: serde_json::to_vec(&header).expect("JSON"),
            payload,
        };
        let error = Envelope::from_frame(&frame, Some(&spill.0)).unwrap_err();
        assert!(!file.exists(), "{error}: the file is removed");
        error
    };
    let push = json!({"call": {"request": {"push": {}}, "timeout": null}});
    let error = refused(
        json!({"call": 1, "body": push, "blob": {"kind": "f32", "len": 1, "file": file}}),
        Vec::new(),
    );
    assert!(error.to_string().contains("not the 4"), "{error}");
    let error = refused(
        json!({"call": 2, "body": push, "blob": {"kind": "f32", "len": 2, "file": file}}),
        vec![0; 8],
    );
    assert!(error.to_string().contains("a payload too"), "{error}");
    let error = refused(
        json!({"call": 3, "body": "shutdown", "blob": {"kind": "f32", "len": 2, "file": file}}),
        Vec::new(),
    );
    assert!(error.to_string().contains("no samples"), "{error}");
    let error = refused(
        json!({"call": 4, "body": push, "blob": {"kind": "f32", "len": u64::MAX, "file": file}}),
        Vec::new(),
    );
    assert!(error.to_string().contains("too large"), "{error}");
    let over = super::MAX_FILE_PAYLOAD / 4 + 1;
    let error = refused(
        json!({"call": 6, "body": push, "blob": {"kind": "f32", "len": over, "file": file}}),
        Vec::new(),
    );
    assert!(error.to_string().contains("of samples are over"), "{error}");
    let error = refused(
        json!({"call": 5, "body": {"teleport": {}}, "blob": {"kind": "f32", "len": 2, "file": file}}),
        Vec::new(),
    );
    assert_eq!(error.call(), Some(5), "{error}");
}

/// A spill opens a new file: never through a link at its name (a stale or a planted one), whose target is left as
/// it was; it goes on to the next name.
#[cfg(unix)]
#[test]
fn a_spill_does_not_follow_a_link_at_its_name() {
    let spill = Scratch::new("link");
    let target = spill.0.join("target");
    std::fs::write(&target, b"keep").expect("writes");
    let link = spill.0.join("link.bin");
    std::os::unix::fs::symlink(&target, &link).expect("links");
    let dangling = spill.0.join("dangling.bin");
    std::os::unix::fs::symlink(spill.0.join("planted"), &dangling).expect("links");
    let fresh = spill.0.join("fresh.bin");
    let path = spill_into(b"samples", [link.clone(), dangling.clone(), fresh.clone()].into_iter()).expect("spills");
    assert_eq!(path, fresh);
    assert_eq!(std::fs::read(&fresh).expect("reads"), b"samples");
    assert_eq!(std::fs::read(&target).expect("reads"), b"keep");
    assert!(!spill.0.join("planted").exists());
    let error = spill_into(b"samples", [link].into_iter()).unwrap_err();
    assert!(matches!(error, ProtoError::File { .. }), "{error}");
    assert_eq!(std::fs::read(&target).expect("reads"), b"keep");
}

/// The configure names the engine, candle, which a helper from before Burn's removal (plans/archive/ML-Burn-Engine.md)
/// reads; a server's configure and spec from before it (`per_device`, a spec's `engine`) read, the fields passed over.
#[test]
fn a_configure_names_candle_and_one_from_before_the_engine_choice_reads() {
    let sent = serde_json::to_value(config()).expect("JSON");
    assert_eq!(sent.get("engine"), Some(&json!("candle")));
    assert!(sent.get("per_device").is_none());
    let mut old = sent.clone();
    old.as_object_mut().expect("an object").remove("engine");
    let read: EngineConfig = serde_json::from_value(old).expect("reads");
    assert_eq!(read.engine, EngineName::Candle);
    let mut old = sent;
    old["per_device"] = json!(true);
    old["engine"] = json!("burn");
    let read: EngineConfig = serde_json::from_value(old).expect("reads");
    assert_eq!(read.engine, EngineName::Other("burn".to_string()));
    let mut old = serde_json::to_value(spec()).expect("JSON");
    old["engine"] = json!("burn");
    let read: ModelSpec = serde_json::from_value(old).expect("reads");
    assert_eq!(read, spec());
    assert!(serde_json::to_value(spec()).expect("JSON").get("engine").is_none());
}

/// A request's images are held to their limits before they are sent, and as they are read.
#[test]
fn a_chats_images_past_the_limits_are_not_sent() {
    let request = |images| {
        Envelope::new(Body::Call {
            request: Request::Generate {
                messages: json!([]),
                options: json!({}),
                images,
            },
            timeout: None,
        })
    };
    let mut sent = Vec::new();
    let many = vec![vec![1]; crate::image::MAX_IMAGES + 1];
    assert!(write_message(&mut sent, &request(many), None).is_err() && sent.is_empty());
    assert!(write_message(&mut sent, &request(vec![vec![1], Vec::new()]), None).is_err());
}
