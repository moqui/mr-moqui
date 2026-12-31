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

//! The media helper protocol (`cargo test -p moqui-media --features helper-proto --lib proto`): every command and
//! line round-tripped, the wire form, unknown fields and types, the paths held to the job's directories, the bounds of
//! each message, errors that echo no values.

use super::*;

/// An absolute path on this system for `rel` (`jobs/1/in.mp4`).
fn abs(rel: &str) -> String {
    if cfg!(windows) {
        format!("C:\\{}", rel.replace('/', "\\"))
    } else {
        format!("/{rel}")
    }
}

fn dirs() -> JobDirs {
    JobDirs {
        inputs: vec![abs("drive/files")],
        work: abs("tmp/media/7"),
        max_input_bytes: Some(1 << 30),
        max_output_bytes: Some(1 << 31),
        windowed: None,
    }
}

fn round_trip(request: Request) {
    let line = request.encode().unwrap();
    assert!(!line.contains('\n'));
    assert_eq!(Request::decode(&line).unwrap(), request, "{line}");
}

fn reply_round_trip(line: FromHelper) {
    let text = line.encode().unwrap();
    assert_eq!(FromHelper::decode(&text).unwrap(), line, "{text}");
}

fn transcode() -> Transcode {
    Transcode {
        dirs: dirs(),
        input: abs("drive/files/clip.mov"),
        preset: Preset::WebVideo,
        params: TranscodeParams {
            max_width: Some(1280),
            max_height: Some(720),
            video_kbps: Some(2500),
            audio_kbps: Some(128),
            start_ms: Some(1000),
            end_ms: Some(9000),
            web_format: Some(WebFormat::Webm),
            sample_rate: None,
            loudness: false,
            tags: [("comment".to_string(), "Made by an AI model: ë".to_string())].into(),
            keep_video: true,
            keep_audio: false,
        },
        output: abs("tmp/media/7/out.webm"),
    }
}

fn compose() -> Compose {
    let segment = |name: &str, kind: SegmentKind, offset: u64| Segment {
        input: abs(&format!("tmp/media/7/{name}.webm")),
        kind,
        name: name.to_string(),
        start_offset_ms: offset,
        duration_ms: 60_000,
        label: Some(abs(&format!("tmp/media/7/{name}-label.png"))),
        avatar: Some(abs(&format!("tmp/media/7/{name}-avatar.png"))),
        participant: Some(name.trim_end_matches("-screen").to_string()),
    };
    Compose {
        dirs: dirs(),
        periods: vec![
            Period {
                duration_ms: 120_000,
                layout: Layout::Grid,
                segments: vec![
                    segment("ann", SegmentKind::Camera, 0),
                    segment("bob", SegmentKind::Camera, 1500),
                ],
            },
            Period {
                duration_ms: 60_000,
                layout: Layout::ScreenLarge,
                segments: vec![segment("ann-screen", SegmentKind::Screen, 0)],
            },
        ],
        audio: Some(abs("tmp/media/7/mixed.ogg")),
        width: 1280,
        height: 720,
        frame_rate: Some(30),
        periods_file: None,
        preset: Preset::WebVideo,
        params: TranscodeParams::default(),
        output: abs("tmp/media/7/recording.webm"),
    }
}

fn admin_preset() -> AdminPreset {
    AdminPreset {
        name: "archive-av1".to_string(),
        container: "webm".to_string(),
        video_codec: Some("libsvtav1".to_string()),
        audio_codec: Some("libopus".to_string()),
        options: [
            ("crf".to_string(), "35".to_string()),
            ("preset".to_string(), "8".to_string()),
        ]
        .into(),
        filter: Some("scale=-2:720".to_string()),
    }
}

fn info() -> MediaInfo {
    MediaInfo {
        container: "mov,mp4,m4a,3gp,3g2,mj2".to_string(),
        duration_ms: Some(12_345),
        bit_rate: Some(4_000_000),
        streams: vec![
            StreamInfo {
                index: 0,
                kind: StreamKind::Video,
                codec: "hevc".to_string(),
                width: Some(1920),
                height: Some(1080),
                rotation: Some(90),
                frame_rate: Some(29.97),
                bit_rate: Some(3_800_000),
                duration_ms: Some(12_345),
                codec_string: Some("hvc1.1.6.L93.B0".to_string()),
                ..StreamInfo::default()
            },
            StreamInfo {
                index: 1,
                kind: StreamKind::Audio,
                codec: "aac".to_string(),
                sample_rate: Some(48_000),
                channels: Some(2),
                language: Some("eng".to_string()),
                title: Some("Commentary".to_string()),
                is_default: true,
                ..StreamInfo::default()
            },
        ],
        tags: [("title".to_string(), "Launch".to_string())].into(),
        chapters: vec![Chapter {
            start_ms: 0,
            end_ms: 6000,
            title: Some("Intro".to_string()),
        }],
        cover_art: true,
    }
}

#[test]
fn every_command_round_trips() {
    let mut hello = ClientHello::new("mr-moqui", "1.0");
    hello.hwaccel = vec!["vaapi".to_string()];
    hello.memory_limit_mb = Some(2048);
    hello.threads = Some(4);
    hello.presets = vec![admin_preset()];
    round_trip(Request::new(1, Command::Hello(hello)));
    round_trip(Request::new(
        2,
        Command::Probe(Probe {
            dirs: dirs(),
            input: abs("drive/files/clip.mov"),
        }),
    ));
    for at in [FrameAt::TimeMs(5000), FrameAt::BestOfMs(10_000)] {
        round_trip(Request::new(
            3,
            Command::Thumbnail(Thumbnail {
                dirs: dirs(),
                input: abs("drive/files/clip.mov"),
                at,
                max_width: 320,
                max_height: 320,
                format: ImageFormat::Jpeg,
                output: abs("tmp/media/7/poster.jpg"),
            }),
        ));
    }
    round_trip(Request::new(4, Command::Transcode(transcode())));
    for preset in Preset::BUILT_IN
        .into_iter()
        .chain([Preset::Admin("archive-av1".to_string())])
    {
        let mut body = transcode();
        body.preset = preset;
        round_trip(Request::new(4, Command::Transcode(body)));
    }
    round_trip(Request::new(5, Command::Compose(compose())));
    round_trip(Request::new(
        6,
        Command::Waveform(Waveform {
            dirs: dirs(),
            input: abs("drive/files/voice.ogg"),
            peaks: 800,
        }),
    ));
    round_trip(Request::new(
        7,
        Command::Pcm(Pcm {
            dirs: dirs(),
            input: abs("drive/files/voice.m4a"),
            output: abs("tmp/media/7/voice.pcm"),
            start_ms: Some(2000),
            end_ms: Some(9000),
        }),
    ));
    round_trip(Request::new(7, Command::Frames(frames())));
    round_trip(Request::new(
        7,
        Command::Frames(Frames {
            times_ms: vec![0, 40, 9000],
            count: 0,
            start_ms: None,
            end_ms: None,
            ..frames()
        }),
    ));
    round_trip(Request::new(
        7,
        Command::Strip(Strip {
            dirs: dirs(),
            input: abs("drive/files/trip.mov"),
            output: abs("tmp/media/7/copy"),
        }),
    ));
    round_trip(Request::new(
        7,
        Command::Subtitles(Subtitles {
            dirs: dirs(),
            input: abs("drive/files/film.mkv"),
            output: abs("tmp/media/7/subtitles"),
        }),
    ));
    let mut in_windows = transcode();
    in_windows.dirs.windowed = Some(Windowed {
        input: in_windows.input.clone(),
        bytes: 1 << 40,
        file: abs("drive/files/window"),
    });
    round_trip(Request::new(4, Command::Transcode(in_windows)));
    for bytes in [Some(MAX_WINDOW), Some(0), None] {
        round_trip(Request::new(4, Command::Window(Window { read: 9, bytes })));
    }
    round_trip(Request::new(5, Command::Cancel));
    round_trip(Request::new(8, Command::Shutdown));
}

fn frames() -> Frames {
    Frames {
        dirs: dirs(),
        input: abs("drive/files/film.mkv"),
        times_ms: Vec::new(),
        count: 12,
        start_ms: Some(60_000),
        end_ms: Some(120_000),
        max_width: 672,
        max_height: 672,
        output: abs("tmp/media/7/frames"),
    }
}

#[test]
fn frames_are_asked_by_times_or_by_a_count_of_a_part() {
    let refused = |change: &dyn Fn(&mut Frames)| {
        let mut body = frames();
        change(&mut body);
        let line = Request::new(7, Command::Frames(body)).encode().unwrap();
        Request::decode(&line).is_err()
    };
    assert!(!refused(&|_| ()));
    assert!(refused(&|body| body.count = 0));
    assert!(refused(&|body| body.count = MAX_FRAMES + 1));
    assert!(refused(&|body| body.end_ms = body.start_ms));
    assert!(refused(&|body| body.times_ms = vec![1]));
    let at = |times: &[u64], body: &mut Frames| {
        (body.count, body.start_ms, body.end_ms) = (0, None, None);
        body.times_ms = times.to_vec();
    };
    assert!(!refused(&|body| at(&[1, 2], body)));
    assert!(refused(&|body| at(&[2, 2], body)));
    let most: Vec<u64> = (0..=u64::from(MAX_FRAMES)).collect();
    assert!(refused(&|body| at(&most, body)));
}

#[test]
fn every_helper_line_round_trips() {
    reply_round_trip(FromHelper::Hello(HelperHello {
        job: 1,
        protocol: PROTOCOL_VERSION,
        helper: "moqui-gpl-helper media".to_string(),
        helper_version: "0.2.0".to_string(),
        ffmpeg: "8.0.1".to_string(),
        decoders: vec!["h264".to_string(), "hevc".to_string(), "opus".to_string()],
        encoders: vec!["libvpx-vp9".to_string(), "libopus".to_string()],
        hwaccels: vec!["vaapi".to_string()],
        presets: Preset::BUILT_IN.iter().map(Preset::name).collect(),
        missing: vec!["not held to its roots by Landlock".into()],
    }));
    reply_round_trip(FromHelper::Progress(Progress {
        job: 4,
        fraction: Some(0.5),
        processed_ms: 6000,
        memory_bytes: Some(300 << 20),
    }));
    let read = FromHelper::Read(ReadWindow {
        job: 4,
        read: 9,
        offset: 1 << 40,
        bytes: MAX_WINDOW,
    });
    assert!(!read.is_final(), "the job goes on");
    reply_round_trip(read);
    reply_round_trip(FromHelper::Probed(Probed { job: 2, info: info() }));
    reply_round_trip(FromHelper::Thumbnailed(Thumbnailed {
        job: 3,
        output: abs("tmp/media/7/poster.jpg"),
        width: 320,
        height: 180,
        at_ms: 4200,
        bytes: 12_000,
    }));
    let picture = FrameInfo {
        at_ms: 40,
        width: 672,
        height: 378,
        bytes: 30_000,
    };
    reply_round_trip(FromHelper::Framed(Framed {
        job: 7,
        output: abs("tmp/media/7/frames"),
        frames: vec![picture; 2],
        duration_ms: Some(8000),
    }));
    reply_round_trip(FromHelper::Encoded(Encoded {
        job: 4,
        output: abs("tmp/media/7/out.webm"),
        bytes: 1 << 20,
        duration_ms: Some(8000),
        width: Some(1280),
        height: Some(720),
        container: "webm".to_string(),
        video_codec: Some("vp9".to_string()),
        audio_codec: Some("opus".to_string()),
    }));
    reply_round_trip(FromHelper::Peaks(Peaks {
        job: 6,
        peaks: vec![0, 128, 255],
        duration_ms: Some(3000),
    }));
    reply_round_trip(FromHelper::Accepted(Accepted { job: 8 }));
    reply_round_trip(FromHelper::error(Some(4), ErrorCode::BadInput, "no video stream"));
    reply_round_trip(FromHelper::error(None, ErrorCode::Internal, "a fault"));
}

#[test]
fn the_wire_form_is_one_flat_object_with_presets_and_frames_by_name() {
    let line = Request::new(4, Command::Transcode(transcode())).encode().unwrap();
    let value: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(value["type"], "transcode");
    assert_eq!(value["job"], 4);
    assert_eq!(value["preset"], "web-video");
    assert_eq!(value["params"]["web_format"], "webm");
    assert_eq!(value["dirs"]["work"], abs("tmp/media/7"));
    assert_eq!(value["dirs"]["max_input_bytes"], 1u64 << 30);
    // a job with no limit said leaves the field out; a line without it reads as none
    let mut body = transcode();
    assert_eq!(value["dirs"]["max_output_bytes"], 1u64 << 31);
    body.dirs.max_input_bytes = None;
    body.dirs.max_output_bytes = None;
    let unbounded = Request::new(4, Command::Transcode(body));
    let line = unbounded.encode().unwrap();
    assert!(
        !line.contains("max_input_bytes") && !line.contains("max_output_bytes"),
        "{line}"
    );
    assert_eq!(Request::decode(&line).unwrap(), unbounded);
    // a thumbnail's format is JPEG unless asked; PNG is one too
    assert_eq!(ImageFormat::default(), ImageFormat::Jpeg);
    assert_eq!(serde_json::to_string(&ImageFormat::Png).unwrap(), r#""png""#);
    let mut admin = transcode();
    admin.preset = Preset::Admin("archive-av1".to_string());
    let line = Request::new(4, Command::Transcode(admin)).encode().unwrap();
    assert!(line.contains(r#""preset":"admin:archive-av1""#), "{line}");
    let thumbnail = Thumbnail {
        dirs: dirs(),
        input: abs("drive/files/clip.mov"),
        at: FrameAt::BestOfMs(10_000),
        max_width: 320,
        max_height: 240,
        format: ImageFormat::Webp,
        output: abs("tmp/media/7/poster.webp"),
    };
    let line = Request::new(3, Command::Thumbnail(thumbnail)).encode().unwrap();
    assert!(line.contains(r#""at":{"best_of_ms":10000}"#), "{line}");
    assert!(line.contains(r#""format":"webp""#), "{line}");
    let line = Request::new(5, Command::Compose(compose())).encode().unwrap();
    assert!(line.contains(r#""layout":"screen_large""#), "{line}");
    assert!(line.contains(r#""start_offset_ms":1500"#), "{line}");
    // the answers name their job; only answers and errors end it
    let progress = FromHelper::Progress(Progress {
        job: 4,
        ..Progress::default()
    });
    assert_eq!(progress.job(), Some(4));
    assert!(!progress.is_final());
    assert!(FromHelper::Accepted(Accepted { job: 8 }).is_final());
    assert!(!FromHelper::error(None, ErrorCode::Internal, "x").is_final());
}

#[test]
fn unknown_fields_types_and_values_are_kept_not_refused() {
    let line = r#"{"type":"progress","job":4,"processed_ms":10,"eta_ms":20}"#;
    assert!(matches!(FromHelper::decode(line), Ok(FromHelper::Progress(_))));
    let unknown = FromHelper::decode(r#"{"type":"hls_segment","job":9,"n":1}"#).unwrap();
    assert_eq!(unknown.type_name(), "hls_segment");
    assert_eq!(unknown.job(), Some(9));
    let request = Request::decode(r#"{"type":"hls","job":10,"profile":"x"}"#).unwrap();
    assert!(matches!(request.command, Command::Unknown { ref type_name, .. } if type_name == "hls"));
    let error = FromHelper::decode(r#"{"type":"error","job":4,"code":"gpu_lost","message":"x"}"#).unwrap();
    assert!(
        matches!(error, FromHelper::Error(ErrorReport { code: ErrorCode::Other(ref code), .. }) if code == "gpu_lost")
    );
    let stream = r#"{"type":"probed","job":2,"info":{"container":"x","streams":[{"index":0,"kind":"timecode","codec":"none"}]}}"#;
    let FromHelper::Probed(probed) = FromHelper::decode(stream).unwrap() else {
        panic!("a probe's answer")
    };
    assert_eq!(probed.info.streams[0].kind, StreamKind::Other("timecode".to_string()));
    // a preset this side does not know is refused, since a job must not run another's
    let mut fields = serde_json::to_value(transcode()).unwrap();
    fields["preset"] = Value::from("web-video-2");
    fields["type"] = Value::from("transcode");
    fields["job"] = Value::from(4);
    assert!(matches!(
        Request::decode(&fields.to_string()),
        Err(ProtoError::Field { id: Some(4), .. })
    ));
}

/// A request's line with `change` made to its fields, decoded.
fn decoded_with(request: Request, change: impl FnOnce(&mut Value)) -> Result<Request, ProtoError> {
    let mut value: Value = serde_json::from_str(&request.encode().unwrap()).unwrap();
    change(&mut value);
    Request::decode(&value.to_string())
}

#[test]
fn paths_are_absolute_with_no_dot_dot_and_inside_the_jobs_directories() {
    let probe = || {
        Request::new(
            2,
            Command::Probe(Probe {
                dirs: dirs(),
                input: abs("drive/files/clip.mov"),
            }),
        )
    };
    let refused = |result: Result<Request, ProtoError>, rule: &str| match result {
        Err(ProtoError::Field { id, message, .. }) => {
            assert_eq!(id, Some(2), "{message}");
            assert!(message.contains(rule), "{message} is not {rule}");
        }
        other => panic!("not refused: {other:?}"),
    };
    refused(
        decoded_with(probe(), |line| line["input"] = Value::from("drive/files/clip.mov")),
        "not absolute",
    );
    refused(
        decoded_with(probe(), |line| {
            line["input"] = Value::from(abs("drive/files/../../etc/passwd"))
        }),
        "has ..",
    );
    refused(
        decoded_with(probe(), |line| line["input"] = Value::from(abs("etc/passwd"))),
        "outside the job's directories",
    );
    // a directory that only starts with the same text is another directory
    refused(
        decoded_with(probe(), |line| line["input"] = Value::from(abs("drive/files-other/x"))),
        "outside the job's directories",
    );
    refused(
        decoded_with(probe(), |line| line["input"] = Value::from(abs("drive/files"))),
        "outside the job's directories",
    );
    refused(
        decoded_with(probe(), |line| line["dirs"]["work"] = Value::from(abs(""))),
        "the root",
    );
    refused(
        decoded_with(probe(), |line| {
            line["input"] = Value::from(format!("{}\u{0}x", abs("drive/files/a")))
        }),
        "control character",
    );
    refused(
        decoded_with(probe(), |line| {
            line["dirs"]["inputs"] = Value::from(vec![abs("d"); MAX_DIRS + 1])
        }),
        "too many input directories",
    );
    // an output only inside the work directory, never an input directory
    let mut body = transcode();
    body.output = abs("drive/files/out.webm");
    assert!(matches!(
        Request::decode(&Request::new(4, Command::Transcode(body)).encode().unwrap()),
        Err(ProtoError::Field { message, .. }) if message.contains("outside the job's work directory")
    ));
    // a compose's every input, label and avatar
    let mut body = compose();
    body.periods[1].segments[0].avatar = Some(abs("home/someone/avatar.png"));
    assert!(Request::decode(&Request::new(5, Command::Compose(body)).encode().unwrap()).is_err());
    let mut body = compose();
    body.audio = Some(abs("tmp/media/8/mixed.ogg"));
    assert!(Request::decode(&Request::new(5, Command::Compose(body)).encode().unwrap()).is_err());
    // and an input in the work directory is the job's own
    let mut body = transcode();
    body.input = abs("tmp/media/7/spooled.bin");
    round_trip(Request::new(4, Command::Transcode(body)));
}

#[test]
fn every_message_is_bounded() {
    let check = |request: Request| Request::decode(&request.encode().unwrap()).map(|_| ());
    // sizes, bitrates, trims, rates
    for change in [
        (|params: &mut TranscodeParams| params.max_width = Some(0)) as fn(&mut TranscodeParams),
        |params| params.max_height = Some(MAX_SIDE + 1),
        |params| params.video_kbps = Some(MAX_KBPS + 1),
        |params| params.audio_kbps = Some(0),
        |params| params.end_ms = Some(500),
        |params| params.sample_rate = Some(4000),
    ] {
        let mut body = transcode();
        change(&mut body.params);
        assert!(check(Request::new(4, Command::Transcode(body))).is_err());
    }
    // a thumbnail's box
    let thumbnail = |max_width: u32| {
        Request::new(
            3,
            Command::Thumbnail(Thumbnail {
                dirs: dirs(),
                input: abs("drive/files/clip.mov"),
                at: FrameAt::TimeMs(0),
                max_width,
                max_height: 100,
                format: ImageFormat::Webp,
                output: abs("tmp/media/7/t.webp"),
            }),
        )
    };
    assert!(check(thumbnail(0)).is_err());
    assert!(check(thumbnail(MAX_SIDE + 1)).is_err());
    assert!(check(thumbnail(MAX_SIDE)).is_ok());
    // a waveform's peaks
    let waveform = |peaks: u32| {
        Request::new(
            6,
            Command::Waveform(Waveform {
                dirs: dirs(),
                input: abs("drive/files/a.ogg"),
                peaks,
            }),
        )
    };
    assert!(check(waveform(0)).is_err());
    assert!(check(waveform(MAX_PEAKS + 1)).is_err());
    assert!(check(waveform(MAX_PEAKS)).is_ok());
    // a compose's periods, segments, size and offsets
    let mut body = compose();
    body.width = 1281;
    assert!(check(Request::new(5, Command::Compose(body))).is_err());
    let mut body = compose();
    body.periods.clear();
    assert!(check(Request::new(5, Command::Compose(body))).is_err());
    // too many segments for the line itself (the most segments is checked of a periods file, below)
    let mut body = compose();
    let many = body.periods[0].segments[0].clone();
    body.periods[0].segments = vec![many; MAX_SEGMENTS + 1];
    assert!(Request::new(5, Command::Compose(body)).encode().is_err());
    let mut body = compose();
    body.periods[0].segments[0].start_offset_ms = 200_000;
    assert!(check(Request::new(5, Command::Compose(body))).is_err());
    let mut body = compose();
    body.periods[0].segments[0].name = "x".repeat(MAX_NAME + 1);
    assert!(check(Request::new(5, Command::Compose(body))).is_err());
    let mut body = compose();
    body.periods[0].segments[0].participant = Some("x".repeat(MAX_NAME + 1));
    assert!(check(Request::new(5, Command::Compose(body))).is_err());
    for rate in [0, MAX_COMPOSE_FPS + 1] {
        let mut body = compose();
        body.frame_rate = Some(rate);
        assert!(check(Request::new(5, Command::Compose(body))).is_err());
    }
    // at most MAX_TILES tiles a period: a person's camera and microphone are one, a mix is none
    let mut body = compose();
    let template = body.periods[0].segments[0].clone();
    body.periods[0].segments = (0..MAX_TILES)
        .flat_map(|n| {
            let camera = Segment {
                participant: Some(format!("p{n}")),
                ..template.clone()
            };
            let microphone = Segment {
                kind: SegmentKind::Audio,
                ..camera.clone()
            };
            [camera, microphone]
        })
        .chain(std::iter::once(Segment {
            kind: SegmentKind::Mix,
            ..template.clone()
        }))
        .collect();
    assert!(check(Request::new(5, Command::Compose(body.clone()))).is_ok());
    body.periods[0].segments.push(Segment {
        kind: SegmentKind::Screen,
        ..template.clone()
    });
    assert!(check(Request::new(5, Command::Compose(body))).is_err());
    // an admin preset's name, options and filter; no path in a name
    for name in ["../etc", "a/b", "", "x y", &"a".repeat(MAX_NAME + 1)] {
        let mut body = transcode();
        body.preset = Preset::Admin(name.to_string());
        assert!(check(Request::new(4, Command::Transcode(body))).is_err(), "{name}");
    }
    let hello = |change: fn(&mut AdminPreset)| {
        let mut preset = admin_preset();
        change(&mut preset);
        let mut hello = ClientHello::new("mr-moqui", "1");
        hello.presets = vec![preset];
        Request::new(1, Command::Hello(hello))
    };
    assert!(check(hello(|_| {})).is_ok());
    assert!(check(hello(|preset| preset.name = "../x".to_string())).is_err());
    assert!(check(hello(|preset| preset.container = "webm;x".to_string())).is_err());
    assert!(check(hello(|preset| preset.video_codec = Some("a b".to_string()))).is_err());
    assert!(check(hello(|preset| {
        preset.options.insert("-i".to_string(), "x".repeat(MAX_TAG_VALUE + 1));
    }))
    .is_err());
    assert!(check(hello(|preset| {
        preset.options = (0..=MAX_OPTIONS).map(|n| (format!("o{n}"), "1".to_string())).collect();
    }))
    .is_err());
    assert!(check(hello(|preset| preset.filter = Some("x".repeat(MAX_FILTER + 1)))).is_err());
    let mut hello = ClientHello::new("mr-moqui", "1");
    hello.min_protocol = PROTOCOL_VERSION + 1;
    assert!(check(Request::new(1, Command::Hello(hello))).is_err());
    let mut hello = ClientHello::new("mr-moqui", "1");
    hello.memory_limit_mb = Some(0);
    assert!(check(Request::new(1, Command::Hello(hello))).is_err());
    for threads in [0, MAX_THREADS + 1] {
        let mut hello = ClientHello::new("mr-moqui", "1");
        hello.threads = Some(threads);
        assert!(check(Request::new(1, Command::Hello(hello))).is_err(), "{threads}");
    }
    // a window, given or asked for, is at most the most; a source in windows is of the job's inputs, not its window file
    let over = Some(MAX_WINDOW + 1);
    assert!(check(Request::new(1, Command::Window(Window { read: 1, bytes: over }))).is_err());
    for (input, file, taken) in [
        ("drive/files/a.mp4", "drive/files/window", true),
        ("drive/files/a.mp4", "drive/files/a.mp4", false),
        ("elsewhere/a.mp4", "drive/files/window", false),
        ("drive/files/a.mp4", "elsewhere/window", false),
    ] {
        let mut body = transcode();
        body.dirs.windowed = Some(Windowed {
            input: abs(input),
            bytes: 5,
            file: abs(file),
        });
        let checked = check(Request::new(1, Command::Transcode(body)));
        assert_eq!(checked.is_ok(), taken, "{input} {file}");
    }
    // what the helper says: its codec lists, a probe's streams, tags and chapters, progress and peaks
    let decode = |line: FromHelper| FromHelper::decode(&line.encode().unwrap()).map(|_| ());
    let hello = |change: fn(&mut HelperHello)| {
        let mut hello = HelperHello {
            job: 1,
            protocol: 1,
            ..HelperHello::default()
        };
        change(&mut hello);
        FromHelper::Hello(hello)
    };
    for bytes in [0, MAX_WINDOW + 1] {
        let read = ReadWindow {
            bytes,
            ..ReadWindow::default()
        };
        assert!(decode(FromHelper::Read(read)).is_err(), "{bytes}");
    }
    assert!(decode(hello(|_| {})).is_ok());
    assert!(decode(hello(|hello| hello.decoders = vec!["h264".to_string(); MAX_CODECS + 1])).is_err());
    assert!(decode(hello(|hello| hello.encoders = vec!["x".repeat(MAX_CODEC + 1)])).is_err());
    assert!(decode(hello(|hello| hello.encoders = vec![String::new()])).is_err());
    assert!(decode(hello(|hello| hello.ffmpeg = "8\n0".to_string())).is_err());
    let probed = |change: fn(&mut MediaInfo)| {
        let mut info = info();
        change(&mut info);
        FromHelper::Probed(Probed { job: 2, info })
    };
    assert!(decode(probed(|_| {})).is_ok());
    assert!(decode(probed(|info| info.streams[0].rotation = Some(45))).is_err());
    assert!(decode(probed(|info| info.streams[0].frame_rate = Some(0.0))).is_err());
    assert!(decode(probed(|info| info.streams[0].frame_rate = Some(5000.0))).is_err());
    assert!(decode(probed(|info| info.streams[1].channels = Some(65))).is_err());
    assert!(decode(probed(
        |info| info.streams = vec![StreamInfo::default(); MAX_STREAMS + 1]
    ))
    .is_err());
    assert!(decode(probed(|info| {
        info.tags.insert("comment".to_string(), "x".repeat(MAX_TAG_VALUE + 1));
    }))
    .is_err());
    assert!(decode(probed(|info| info.chapters[0].end_ms = 0)).is_ok());
    assert!(decode(probed(|info| {
        info.chapters[0].start_ms = 10;
        info.chapters[0].end_ms = 5;
    }))
    .is_err());
    let progress = |fraction: f32| {
        FromHelper::Progress(Progress {
            job: 4,
            fraction: Some(fraction),
            ..Progress::default()
        })
    };
    assert!(decode(progress(1.0)).is_ok());
    assert!(decode(progress(1.5)).is_err());
    assert!(decode(progress(-0.1)).is_err());
    let peaks = FromHelper::Peaks(Peaks {
        job: 6,
        peaks: vec![1; MAX_PEAKS as usize + 1],
        duration_ms: None,
    });
    assert!(decode(peaks).is_err());
    assert!(decode(FromHelper::error(
        Some(1),
        ErrorCode::Internal,
        "x".repeat(MAX_TEXT + 1)
    ))
    .is_err());
    assert!(decode(FromHelper::error(Some(1), ErrorCode::Internal, "two\nlines")).is_err());
}

#[test]
fn a_probes_answer_is_fitted_within_a_line() {
    // each within its bound, but quotes take two bytes each on the line
    let mut info = info();
    info.tags = (0..MAX_TAGS)
        .map(|n| (format!("tag{n}"), "\"".repeat(MAX_TAG_VALUE)))
        .collect();
    info.chapters = (0..MAX_CHAPTERS as u64)
        .map(|n| Chapter {
            start_ms: n,
            end_ms: n + 1,
            title: Some("\"".repeat(MAX_TAG_VALUE)),
        })
        .collect();
    let whole = Probed { job: 2, info };
    assert!(matches!(
        FromHelper::Probed(whole.clone()).encode(),
        Err(ProtoError::TooLong { .. })
    ));
    let fitted = whole.clone().fit();
    let line = FromHelper::Probed(fitted.clone()).encode().unwrap();
    assert!(line.len() <= MAX_LINE);
    assert_eq!(fitted.info.streams, whole.info.streams, "the streams are kept whole");
    assert!(fitted.info.chapters.len() < MAX_CHAPTERS);
    assert_eq!(FromHelper::decode(&line).unwrap(), FromHelper::Probed(fitted));
}

#[test]
fn bad_lines_are_errors_that_never_echo_what_they_carried() {
    assert!(matches!(Request::decode("not json"), Err(ProtoError::Json(_))));
    assert!(matches!(
        Request::decode(r#"{"type":"probe"}"#),
        Err(ProtoError::Field { id: None, .. })
    ));
    let secret = abs("drive/files/secret-name.mov");
    let line = format!(
        r#"{{"type":"probe","job":3,"dirs":{{"work":"{}"}},"input":"{}"}}"#,
        abs("tmp/media/3").replace('\\', "\\\\"),
        secret.replace('\\', "\\\\")
    );
    let error = Request::decode(&line).unwrap_err();
    assert_eq!(error.request_id(), Some(3));
    assert!(!error.to_string().contains("secret"), "{error}");
    let line = r#"{"type":"thumbnail","job":3,"at":{"time_ms":"secret"}}"#;
    let error = Request::decode(line).unwrap_err();
    assert!(!error.to_string().contains("secret"), "{error}");
    assert!(matches!(
        FromHelper::decode(&format!(
            r#"{{"type":"progress","job":1,"x":"{}"}}"#,
            "y".repeat(MAX_LINE)
        )),
        Err(ProtoError::TooLong { .. })
    ));
}

#[test]
fn the_agreed_version_must_be_ours() {
    let hello = |protocol: u32| HelperHello {
        job: 1,
        protocol,
        ..HelperHello::default()
    };
    assert_eq!(hello(PROTOCOL_VERSION).agreed(), Some(PROTOCOL_VERSION));
    assert_eq!(hello(PROTOCOL_VERSION + 1).agreed(), None);
    assert_eq!(hello(0).agreed(), None);
    assert_eq!(
        negotiate((MIN_PROTOCOL_VERSION, PROTOCOL_VERSION), (1, 9)),
        Some(PROTOCOL_VERSION)
    );
    let mut with = hello(1);
    with.encoders = vec!["libvpx-vp9".to_string()];
    assert!(with.encodes("libvpx-vp9"));
    assert!(!with.encodes("libx264"));
}

#[test]
fn a_composes_periods_come_from_a_file_and_are_checked_as_a_lines_are() {
    let check = |request: Request| Request::decode(&request.encode().unwrap()).map(|_| ());
    let full = compose();
    let periods = serde_json::to_vec(&full.periods).unwrap();
    let mut body = full.clone();
    body.periods = Vec::new();
    body.periods_file = Some(abs("tmp/media/7/periods.json"));
    // the line holds no periods, only the file inside the job's directories
    assert!(check(Request::new(5, Command::Compose(body.clone()))).is_ok());
    let mut outside = body.clone();
    outside.periods_file = Some("/etc/periods.json".to_string());
    assert!(check(Request::new(5, Command::Compose(outside))).is_err());
    let mut both = body.clone();
    both.periods = full.periods.clone();
    assert!(check(Request::new(5, Command::Compose(both))).is_err());
    // loaded, the request is the whole one
    let mut loaded = body.clone();
    loaded.load_periods(&periods).unwrap();
    let mut expected = full.clone();
    expected.periods_file = None;
    assert_eq!(loaded, expected);
    // a file that is not periods, breaks a rule, or is too large is refused
    assert!(body.clone().load_periods(b"{}").is_err());
    let mut bad = full.periods.clone();
    bad[0].segments[0].input = "/etc/passwd".to_string();
    assert!(body.clone().load_periods(&serde_json::to_vec(&bad).unwrap()).is_err());
    let many = vec![full.periods[0].segments[0].clone(); MAX_SEGMENTS + 1];
    let crowded = vec![Period {
        duration_ms: 120_000,
        layout: Layout::Grid,
        segments: many,
    }];
    assert!(body
        .clone()
        .load_periods(&serde_json::to_vec(&crowded).unwrap())
        .is_err());
    assert!(body
        .clone()
        .load_periods(&vec![b' '; MAX_PERIODS_FILE as usize + 1])
        .is_err());
}

#[test]
fn an_outputs_tags_are_few_short_and_plain() {
    let with = |tags: Vec<(String, String)>| {
        let mut asked = transcode();
        asked.params.tags = tags.into_iter().collect();
        asked.params.check()
    };
    let one = |name: &str, value: &str| with(vec![(name.to_string(), value.to_string())]);
    assert_eq!(one("title", "A fox"), Ok(()));
    assert!(one("", "x").is_err());
    assert!(one("a=b", "x").is_err());
    assert!(one("title", "two\nlines").is_err());
    assert!(one("title", &"x".repeat(MAX_OUTPUT_TAG + 1)).is_err());
    let many = (0..=MAX_OUTPUT_TAGS).map(|n| ("t".repeat(n + 1), String::new()));
    assert!(with(many.collect()).is_err());
}
