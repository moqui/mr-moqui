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

use serde_json::{json, Value as Json};

use super::*;

fn text_fields(fields: &[(&str, &str)]) -> Vec<(String, String)> {
    fields
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect()
}

fn file(size: u64) -> FilePart<'static> {
    FilePart {
        field_name: "file",
        size,
    }
}

fn error_of(error: ApiError) -> (u16, Json) {
    (error.status, error.json())
}

/// A transcription form's parts: its fields checked and kept as JSON, the audio's type found by its bytes, and the
/// refusals of the parts (too many, a field not taken, no file, two files, a file not named file, too large, empty)
/// and of the fields (a bad language, format or temperature, a field given twice, no model).
#[test]
fn a_transcription_form_is_read_with_its_limits() {
    let fields = text_fields(&[
        ("model", " stt "),
        ("language", "en"),
        ("prompt", "Moqui"),
        ("response_format", "verbose_json"),
        ("temperature", "0.2"),
        ("timestamp_granularities[]", "segment"),
        ("timestamp_granularities[]", "word"),
    ]);
    assert_eq!(check_parts(&fields, &[file(100)], 1000), Ok(0));
    let request = read_transcription(&fields, b"RIFF\0\0\0\0WAVEfmt ".to_vec(), "application/octet-stream").unwrap();
    assert_eq!((request.kind, request.model.as_str()), (Kind::Transcriptions, "stt"));
    assert_eq!(request.prompt_chars, 5);
    assert_eq!(request.fields["language"], "en");
    assert_eq!(request.fields["temperature"], 0.2);
    assert_eq!(request.fields["timestamp_granularities"], json!(["segment", "word"]));
    assert!(wants_words(&request.fields));
    assert_eq!(TextFormat::of(&request.fields), TextFormat::Verbose);
    let audio = request.audio.as_ref().unwrap();
    assert_eq!(audio.media_type.as_deref(), Some("audio/wav"));
    assert!(audio.local_readable());
    // a part's declared type is kept but not believed
    let mp3 = read_transcription(
        &text_fields(&[("model", "stt")]),
        b"ID3\x04 an mp3".to_vec(),
        "audio/wav",
    )
    .unwrap();
    let mp3 = mp3.audio.unwrap();
    assert_eq!(
        (mp3.media_type.as_deref(), mp3.declared.as_str()),
        (Some("audio/mpeg"), "audio/wav")
    );
    assert!(!mp3.local_readable());

    let model = text_fields(&[("model", "stt")]);
    let many = text_fields(&[("prompt", "p"); MAX_FORM_PARTS]);
    let (_, body) = error_of(check_parts(&many, &[file(1)], 1000).unwrap_err());
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("more than 16 parts"),
        "{body}"
    );
    let (_, body) = error_of(check_parts(&text_fields(&[("base_url", "x")]), &[file(1)], 1000).unwrap_err());
    assert_eq!(
        (body["error"]["code"].as_str(), body["error"]["param"].as_str()),
        (Some("unsupported_parameter"), Some("base_url"))
    );
    let (_, body) = error_of(check_parts(&model, &[], 1000).unwrap_err());
    assert_eq!(body["error"]["param"], "file");
    let (_, body) = error_of(check_parts(&model, &[file(1), file(1)], 1000).unwrap_err());
    assert_eq!(body["error"]["param"], "file");
    let prompt_file = FilePart {
        field_name: "prompt",
        size: 1,
    };
    let (_, body) = error_of(check_parts(&model, &[file(1), prompt_file], 1000).unwrap_err());
    assert_eq!(body["error"]["param"], "prompt");
    let (status, body) = error_of(check_parts(&model, &[file(1001)], 1000).unwrap_err());
    assert_eq!((status, body["error"]["code"].as_str()), (413, Some("file_too_large")));
    let (_, body) = error_of(check_parts(&model, &[file(0)], 1000).unwrap_err());
    assert!(body["error"]["message"].as_str().unwrap().contains("empty"), "{body}");

    for (fields, param) in [
        (&[("model", "stt"), ("language", "en;x")][..], "language"),
        (&[("model", "stt"), ("response_format", "srt")][..], "response_format"),
        (&[("model", "stt"), ("temperature", "3")][..], "temperature"),
        (&[("model", "stt"), ("prompt", "a"), ("prompt", "b")][..], "prompt"),
        (&[("model", "stt"), ("file", "x")][..], "file"),
        (&[("language", "en")][..], "model"),
        (&[("model", "stt"), ("base_url", "x")][..], "base_url"),
    ] {
        let (status, body) = error_of(read_transcription(&text_fields(fields), vec![1], "").unwrap_err());
        assert_eq!((status, body["error"]["param"].as_str()), (400, Some(param)), "{body}");
    }
    let long = "p".repeat(MAX_TRANSCRIPTION_PROMPT_CHARS + 1);
    let (_, body) =
        error_of(read_transcription(&text_fields(&[("model", "stt"), ("prompt", &long)]), vec![1], "").unwrap_err());
    assert_eq!(body["error"]["param"], "prompt", "{body}");
    assert!(check_form_type(Kind::Transcriptions, Some("multipart/form-data; boundary=x")).is_ok());
    assert_eq!(
        check_form_type(Kind::Transcriptions, Some("application/json"))
            .unwrap_err()
            .status,
        400
    );
}

/// A form of many tiny parts is refused by its count of parts, before it is parsed.
#[test]
fn a_form_of_many_parts_is_refused_by_its_count() {
    let mut body = Vec::new();
    for _ in 0..20 {
        body.extend_from_slice(b"\r\n--XyZ\r\nContent-Disposition: form-data; name=\"prompt\"\r\n\r\np");
    }
    assert!(check_part_count(&body, "XyZ").is_err());
    assert!(check_part_count(&body[..body.len() / 4], "XyZ").is_ok());
}

/// The types an audio file's first bytes show, and their file name extensions.
#[test]
fn audio_is_known_by_its_signature() {
    assert_eq!(audio_signature(b"OggS\0\0"), Some("audio/ogg"));
    assert_eq!(audio_signature(b"RIFF\0\0\0\0WAVEfmt "), Some("audio/wav"));
    assert_eq!(audio_signature(b"fLaC"), Some("audio/flac"));
    assert_eq!(audio_signature(b"\0\0\0\x20ftypM4A "), Some("audio/mp4"));
    assert_eq!(audio_signature(b"????"), None);
    assert_eq!(audio_extension("audio/mpeg"), "mp3");
    assert_eq!(audio_extension("text/plain"), "bin");
}

/// A transcript as OpenAI's JSON (its text and duration), as `verbose_json` (the language, segments and words), and as
/// text.
#[test]
fn a_transcript_is_written_as_asked() {
    let transcript = Transcript {
        language: None,
        segments: vec![
            Segment {
                start: 0.0,
                end: 1.5,
                text: " Hello".to_string(),
                words: vec![Word {
                    start: 0.0,
                    end: 0.5,
                    text: "Hello".to_string(),
                }],
            },
            Segment {
                start: 1.5,
                end: 2.0,
                text: "there ".to_string(),
                words: Vec::new(),
            },
        ],
    };
    let plain = transcript_json(&transcript, 2.25, TextFormat::Json, false, Some("en"));
    assert_eq!(
        plain,
        json!({"text": "Hello there", "usage": {"type": "duration", "seconds": 3}})
    );
    let verbose = transcript_json(&transcript, 2.25, TextFormat::Verbose, true, Some("en"));
    assert_eq!(verbose["language"], "en");
    assert_eq!(verbose["segments"].as_array().map(Vec::len), Some(2));
    assert_eq!(verbose["words"], json!([{"word": "Hello", "start": 0.0, "end": 0.5}]));
    assert_eq!(
        transcription_text(&plain, TextFormat::Text).as_deref(),
        Some("Hello there\n")
    );
    assert_eq!(transcription_text(&plain, TextFormat::Json), None);
}
