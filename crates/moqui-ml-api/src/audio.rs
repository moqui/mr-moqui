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

//! The audio routes' requests and answers (plans/archive/Machine-Learning.md §2.6; docs/ai/Gateway.md, "Audio").
//!
//! - **A transcription** is OpenAI's `multipart/form-data` form, which the caller parses (its own reader, within
//!   [`MAX_FORM_FIELD`] and [`MAX_FORM_FIELDS`]): its type checked ([`check_form_type`]), its parts counted before the
//!   parse ([`check_part_count`]), then its parts checked ([`check_parts`]: at most [`MAX_FORM_PARTS`], the allowlist
//!   of [`Kind::fields`], one `file` part of at most the caller's limit) and read ([`read_transcription`]: the text
//!   fields as JSON, the model, the audio's type by its first bytes, [`audio_signature`]). The answer is OpenAI's JSON
//!   ([`transcript_json`]) or its text ([`transcription_text`]).
//! - **A speech request** is OpenAI's JSON ([`check_speech`]: the text, at most [`MAX_SPEECH_CHARS`], a voice's name,
//!   a [`SpeechFormat`] and a speed from 0.25 to 4), read as a [`Speech`].

use serde_json::{json, Map, Value as Json};

use crate::request::{model_of, string_chars, Kind, Request};
use crate::ApiError;

/// The most parts of a transcription form.
pub const MAX_FORM_PARTS: usize = 16;
/// The longest text field of a transcription form, in bytes.
pub const MAX_FORM_FIELD: usize = 4096;
/// The bytes of a transcription form's text fields (and part names) together.
pub const MAX_FORM_FIELDS: usize = 16 * 1024;

/// The most bytes of a form's text: of one field, and of all of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FormText {
    pub field: usize,
    pub all: usize,
}

/// A transcription's.
pub const FORM: FormText = FormText {
    field: MAX_FORM_FIELD,
    all: MAX_FORM_FIELDS,
};
/// The audio types an OpenAI-shaped server takes (OpenAI's list); the built-in engine reads WAV and Ogg Opus only.
pub const UPSTREAM_AUDIO: &str = "flac, mp3, mp4, m4a, ogg, wav or webm";
/// The most characters spoken in one call (`speak#Text`'s limit too).
pub const MAX_SPEECH_CHARS: usize = 4_000;

/// A voice's name: 1 to 64 letters, digits, `.`, `_` or `-`.
pub fn plain_voice(voice: &str) -> bool {
    (1..=64).contains(&voice.len())
        && voice
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
}

/// A language tag such as `en` or `pt-BR`: at most 8 letters, digits or `-`.
pub fn plain_language(language: &str) -> bool {
    !language.is_empty() && language.len() <= 8 && language.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
}

/// A transcription's audio: the file's bytes, the media type its first bytes show ([`audio_signature`]; only that
/// decides where it may go), and the type its part declared (for a log).
#[derive(Clone, PartialEq, Eq)]
pub struct Audio {
    pub bytes: Vec<u8>,
    pub media_type: Option<String>,
    pub declared: String,
}

impl std::fmt::Debug for Audio {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Audio")
            .field("bytes", &self.bytes.len())
            .field("media_type", &self.media_type)
            .field("declared", &self.declared)
            .finish()
    }
}

impl Audio {
    /// The built-in engine reads it: a WAV or an Ogg file.
    pub fn local_readable(&self) -> bool {
        matches!(self.media_type.as_deref(), Some("audio/wav" | "audio/ogg"))
    }
}

/// The media type of an audio file by its first bytes: WAV, Ogg, FLAC, MP3, WebM or MP4. A part's declared type is
/// not believed: a file with none of these signatures goes nowhere.
pub fn audio_signature(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WAVE" {
        Some("audio/wav")
    } else if bytes.starts_with(b"OggS") {
        Some("audio/ogg")
    } else if bytes.starts_with(b"fLaC") {
        Some("audio/flac")
    } else if bytes.starts_with(b"ID3") || (bytes.len() >= 2 && bytes[0] == 0xff && bytes[1] & 0xe0 == 0xe0) {
        Some("audio/mpeg")
    } else if bytes.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
        Some("audio/webm")
    } else if bytes.len() >= 8 && &bytes[4..8] == b"ftyp" {
        Some("audio/mp4")
    } else {
        None
    }
}

/// The file name extension of a media type (`bin` for one that is not audio OpenAI's API takes).
pub fn audio_extension(media_type: &str) -> &'static str {
    match media_type {
        "audio/wav" | "audio/x-wav" | "audio/wave" | "audio/vnd.wave" => "wav",
        "audio/ogg" | "audio/opus" => "ogg",
        "audio/flac" | "audio/x-flac" => "flac",
        "audio/mpeg" | "audio/mp3" => "mp3",
        "audio/mp4" | "audio/m4a" | "audio/x-m4a" => "m4a",
        "audio/webm" | "video/webm" => "webm",
        _ => "bin",
    }
}

/// A speech call's audio format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpeechFormat {
    /// 24 kHz mono 16-bit WAV (the default).
    Wav,
    /// 24 kHz mono 16-bit little-endian samples with no header, streamed from the built-in engine as it speaks.
    Pcm,
    /// Ogg Opus.
    Opus,
    /// Passed to an endpoint only (the built-in engine does not encode them).
    Mp3,
    Aac,
    Flac,
}

impl SpeechFormat {
    /// A request's `response_format` (none is WAV).
    ///
    /// # Errors
    ///
    /// The 400 of a format that is none of these.
    pub fn parse(value: Option<&Json>) -> Result<Self, ApiError> {
        Ok(match value.and_then(Json::as_str) {
            None if value.is_none_or(Json::is_null) => SpeechFormat::Wav,
            Some("wav") => SpeechFormat::Wav,
            Some("pcm") => SpeechFormat::Pcm,
            Some("opus") => SpeechFormat::Opus,
            Some("mp3") => SpeechFormat::Mp3,
            Some("aac") => SpeechFormat::Aac,
            Some("flac") => SpeechFormat::Flac,
            _ => {
                return Err(ApiError::invalid(
                    Some("response_format"),
                    "unsupported_value",
                    "response_format is wav (the default), pcm, opus, or for a model on an endpoint mp3, aac or flac",
                ))
            }
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            SpeechFormat::Wav => "wav",
            SpeechFormat::Pcm => "pcm",
            SpeechFormat::Opus => "opus",
            SpeechFormat::Mp3 => "mp3",
            SpeechFormat::Aac => "aac",
            SpeechFormat::Flac => "flac",
        }
    }

    /// The formats the built-in engine's speech is given in.
    pub fn local(self) -> bool {
        matches!(self, SpeechFormat::Wav | SpeechFormat::Pcm | SpeechFormat::Opus)
    }

    pub fn content_type(self) -> &'static str {
        match self {
            SpeechFormat::Wav => "audio/wav",
            SpeechFormat::Pcm => "audio/pcm",
            SpeechFormat::Opus => "audio/ogg; codecs=opus",
            SpeechFormat::Mp3 => "audio/mpeg",
            SpeechFormat::Aac => "audio/aac",
            SpeechFormat::Flac => "audio/flac",
        }
    }
}

/// A transcription's answer format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextFormat {
    Json,
    Text,
    Verbose,
}

impl TextFormat {
    /// A transcription's `response_format`: `json` (the default), `text` or `verbose_json`.
    pub fn of(fields: &Map<String, Json>) -> Self {
        match fields.get("response_format").and_then(Json::as_str) {
            Some("text") => TextFormat::Text,
            Some("verbose_json") => TextFormat::Verbose,
            _ => TextFormat::Json,
        }
    }
}

/// A speech request's fields, held to `speak#Text`'s own limits: the text to speak (at most [`MAX_SPEECH_CHARS`]
/// characters), a voice's name ([`plain_voice`]), a format and a speed from 0.25 to 4.
///
/// # Errors
///
/// The 400 naming the field at fault.
pub fn check_speech(fields: &Map<String, Json>) -> Result<(), ApiError> {
    let input = fields
        .get("input")
        .and_then(Json::as_str)
        .filter(|text| !text.trim().is_empty());
    let Some(input) = input else {
        return Err(ApiError::invalid(
            Some("input"),
            "invalid_value",
            "input must be the text to speak",
        ));
    };
    let max = MAX_SPEECH_CHARS;
    if input.chars().count() > max {
        return Err(ApiError::invalid(
            Some("input"),
            "invalid_value",
            &format!("input is at most {max} characters"),
        ));
    }
    match fields.get("voice") {
        None | Some(Json::Null) => {}
        Some(Json::String(voice)) if plain_voice(voice) => {}
        Some(_) => {
            return Err(ApiError::invalid(
                Some("voice"),
                "invalid_value",
                "voice must name a voice: 1 to 64 letters, digits, '.', '_' or '-'",
            ))
        }
    }
    SpeechFormat::parse(fields.get("response_format"))?;
    match fields.get("speed") {
        None | Some(Json::Null) => Ok(()),
        Some(speed) if speed.as_f64().is_some_and(|speed| (0.25..=4.0).contains(&speed)) => Ok(()),
        Some(_) => Err(ApiError::invalid(
            Some("speed"),
            "invalid_value",
            "speed is a number from 0.25 to 4",
        )),
    }
}

/// What a checked speech request asks to be spoken.
#[derive(Clone, Debug, PartialEq)]
pub struct Speech<'a> {
    pub text: &'a str,
    /// A voice of the model; `None` is its default.
    pub voice: Option<&'a str>,
    /// 1.0 is the model's own.
    pub speed: Option<f32>,
    pub format: SpeechFormat,
}

impl<'a> Speech<'a> {
    /// The speech of a request's fields ([`check_speech`] passed them).
    pub fn of(fields: &'a Map<String, Json>) -> Self {
        Speech {
            text: fields.get("input").and_then(Json::as_str).unwrap_or_default(),
            voice: fields.get("voice").and_then(Json::as_str),
            speed: fields.get("speed").and_then(Json::as_f64).map(|speed| speed as f32),
            format: SpeechFormat::parse(fields.get("response_format")).unwrap_or(SpeechFormat::Wav),
        }
    }
}

/// The `Content-Type` of a request that is a form, a transcription's or an image edit's: `multipart/form-data`.
///
/// # Errors
///
/// The 400 of another type.
pub fn check_form_type(kind: Kind, content_type: Option<&str>) -> Result<&str, ApiError> {
    let content_type = content_type.unwrap_or_default();
    if !content_type
        .trim_start()
        .to_ascii_lowercase()
        .starts_with("multipart/form-data")
    {
        return Err(ApiError::invalid(
            None,
            "invalid_value",
            if kind == Kind::ImageEdits {
                "an image edit is a multipart/form-data request with the image in its image part"
            } else {
                "a transcription is a multipart/form-data request with the audio in its file part"
            },
        ));
    }
    Ok(content_type)
}

/// The refusal of a form of more than [`MAX_FORM_PARTS`] parts.
pub fn too_many_parts() -> ApiError {
    ApiError::invalid(
        None,
        "invalid_value",
        &format!("the form has more than {MAX_FORM_PARTS} parts"),
    )
}

/// The times `needle` is in `haystack`, counted up to `most`.
fn delimiters(haystack: &[u8], needle: &[u8], most: usize) -> usize {
    let Some((&first, _)) = needle.split_first() else {
        return 0;
    };
    let (mut found, mut at) = (0, 0);
    while found < most {
        let Some(offset) = haystack
            .get(at..)
            .and_then(|rest| rest.iter().position(|byte| *byte == first))
        else {
            break;
        };
        at += offset;
        if haystack[at..].starts_with(needle) {
            found += 1;
            at += needle.len();
        } else {
            at += 1;
        }
    }
    found
}

/// A form's parts counted by their delimiters (of `boundary`) before it is parsed, so a form of many parts is refused
/// at once.
///
/// # Errors
///
/// [`too_many_parts`].
pub fn check_part_count(body: &[u8], boundary: &str) -> Result<(), ApiError> {
    if delimiters(body, format!("\r\n--{boundary}").as_bytes(), MAX_FORM_PARTS + 2) > MAX_FORM_PARTS + 1 {
        return Err(too_many_parts());
    }
    Ok(())
}

/// The most characters of a transcription's `prompt` (OpenAI's is about 224 tokens): a form's longest text field.
pub const MAX_TRANSCRIPTION_PROMPT_CHARS: usize = MAX_FORM_FIELD;

/// A form's part names, each of the allowlist ([`Kind::fields`]).
pub(crate) fn check_names<'a>(kind: Kind, names: impl Iterator<Item = &'a str>) -> Result<(), ApiError> {
    let allowed = kind.fields();
    for name in names {
        if !allowed.contains(&name) {
            let shown: String = name.chars().take(60).collect();
            return Err(ApiError::invalid(
                Some(&shown),
                "unsupported_parameter",
                &format!("{shown} is not taken"),
            ));
        }
    }
    Ok(())
}

/// A file part of a parsed form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FilePart<'a> {
    pub field_name: &'a str,
    pub size: u64,
}

/// A parsed transcription form's parts: at most [`MAX_FORM_PARTS`], each of the allowlist ([`Kind::fields`]), and one
/// `file` part of 1 to `max_audio` bytes. The index in `files` of the audio's part.
///
/// # Errors
///
/// The 400 naming what is wrong (413 for a file over `max_audio`).
pub fn check_parts(fields: &[(String, String)], files: &[FilePart<'_>], max_audio: u64) -> Result<usize, ApiError> {
    if fields.len() + files.len() > MAX_FORM_PARTS {
        return Err(too_many_parts());
    }
    check_names(
        Kind::Transcriptions,
        fields
            .iter()
            .map(|(name, _)| name.as_str())
            .chain(files.iter().map(|file| file.field_name)),
    )?;
    let mut audio = files.iter().enumerate().filter(|(_, file)| file.field_name == "file");
    let (Some((at, file)), None) = (audio.next(), audio.next()) else {
        return Err(ApiError::invalid(
            Some("file"),
            "invalid_value",
            "the form needs one file part named file: the audio",
        ));
    };
    if let Some(other) = files.iter().find(|file| file.field_name != "file") {
        return Err(ApiError::invalid(
            Some(other.field_name),
            "invalid_value",
            &format!("{} is a text field, not a file", other.field_name),
        ));
    }
    if file.size > max_audio {
        return Err(ApiError::new(
            413,
            "invalid_request_error",
            Some("file_too_large"),
            Some("file"),
            &format!("the audio is over {max_audio} bytes"),
        ));
    }
    if file.size == 0 {
        return Err(ApiError::invalid(
            Some("file"),
            "invalid_value",
            "the audio file is empty",
        ));
    }
    Ok(at)
}

/// The text fields of a transcription form, as JSON: `language` (a plain tag), `prompt`, `response_format` (`json`,
/// `text` or `verbose_json`), `temperature` (0 to 1) and `timestamp_granularities` (`segment`, `word`).
fn transcription_fields(form: &[(String, String)]) -> Result<Map<String, Json>, ApiError> {
    let mut fields = Map::new();
    let mut granularities = Vec::new();
    for (name, value) in form {
        if name == "timestamp_granularities[]" {
            if !matches!(value.as_str(), "segment" | "word") {
                return Err(ApiError::invalid(
                    Some(name),
                    "invalid_value",
                    "timestamp_granularities[] is segment or word",
                ));
            }
            granularities.push(Json::String(value.clone()));
            continue;
        }
        if fields.contains_key(name) {
            return Err(ApiError::invalid(
                Some(name),
                "invalid_value",
                &format!("{name} is given twice"),
            ));
        }
        let value = value.trim();
        let checked = match name.as_str() {
            "language" if plain_language(value) => Json::String(value.to_string()),
            "language" => {
                return Err(ApiError::invalid(
                    Some(name),
                    "invalid_value",
                    "language is a language tag such as en or pt-BR",
                ))
            }
            "response_format" if matches!(value, "json" | "text" | "verbose_json") => Json::String(value.to_string()),
            "response_format" => {
                return Err(ApiError::invalid(
                    Some(name),
                    "unsupported_value",
                    "response_format is json (the default), text or verbose_json",
                ))
            }
            "temperature" => match value.parse::<f64>() {
                Ok(temperature) if (0.0..=1.0).contains(&temperature) => json!(temperature),
                _ => {
                    return Err(ApiError::invalid(
                        Some(name),
                        "invalid_value",
                        "temperature is a number from 0 to 1",
                    ))
                }
            },
            "file" => {
                return Err(ApiError::invalid(
                    Some(name),
                    "invalid_value",
                    "file must be a file part (an audio file), not a text field",
                ))
            }
            _ => Json::String(value.to_string()),
        };
        fields.insert(name.clone(), checked);
    }
    if !granularities.is_empty() {
        fields.insert("timestamp_granularities".to_string(), Json::Array(granularities));
    }
    Ok(fields)
}

/// A transcription form's request (its parts as [`check_parts`] passed them): its text fields of the allowlist checked
/// and kept as JSON, a `prompt` of at most [`MAX_TRANSCRIPTION_PROMPT_CHARS`], its model, and the audio's `bytes` with
/// the type its signature shows and the type its part `declared`.
///
/// # Errors
///
/// The 400 naming the field at fault.
pub fn read_transcription(form: &[(String, String)], bytes: Vec<u8>, declared: &str) -> Result<Request, ApiError> {
    check_names(Kind::Transcriptions, form.iter().map(|(name, _)| name.as_str()))?;
    let mut fields = transcription_fields(form)?;
    let model = model_of(&mut fields)?;
    let prompt_chars = fields.get("prompt").map_or(0, string_chars);
    if prompt_chars > MAX_TRANSCRIPTION_PROMPT_CHARS {
        return Err(ApiError::invalid(
            Some("prompt"),
            "invalid_value",
            &format!("prompt is at most {MAX_TRANSCRIPTION_PROMPT_CHARS} characters"),
        ));
    }
    let media_type = audio_signature(&bytes).map(str::to_string);
    let declared: String = declared.chars().take(100).collect();
    Ok(Request {
        kind: Kind::Transcriptions,
        model,
        stream: false,
        include_usage: false,
        effort: None,
        fields,
        prompt_chars,
        audio: Some(Audio {
            bytes,
            media_type,
            declared,
        }),
        images: Vec::new(),
    })
}

/// Whether a transcription asks for its words' times (`timestamp_granularities` with `word`).
pub fn wants_words(fields: &Map<String, Json>) -> bool {
    fields
        .get("timestamp_granularities")
        .and_then(Json::as_array)
        .is_some_and(|items| items.iter().any(|item| item.as_str() == Some("word")))
}

/// A word of a transcript, its times in seconds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Word {
    pub start: f32,
    pub end: f32,
    pub text: String,
}

/// A stretch of a transcript, its times in seconds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Segment {
    pub start: f32,
    pub end: f32,
    pub text: String,
    pub words: Vec<Word>,
}

/// What a model heard.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Transcript {
    pub language: Option<String>,
    pub segments: Vec<Segment>,
}

impl Transcript {
    /// The text of the segments, joined by a space.
    pub fn text(&self) -> String {
        self.segments
            .iter()
            .map(|segment| segment.text.trim())
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// The OpenAI shape of a transcript of `seconds` of audio: `{text, usage}`, or with `verbose_json` the language (the
/// model's, else the one asked for), duration, segments and (`words`) words.
pub fn transcript_json(
    transcript: &Transcript,
    seconds: f32,
    format: TextFormat,
    words: bool,
    asked_language: Option<&str>,
) -> Json {
    let text = transcript.text();
    let usage = json!({"type": "duration", "seconds": seconds.ceil() as u64});
    if format != TextFormat::Verbose {
        return json!({"text": text, "usage": usage});
    }
    let segments: Vec<Json> = transcript
        .segments
        .iter()
        .enumerate()
        .map(|(id, segment)| {
            json!({"id": id, "seek": 0, "start": segment.start, "end": segment.end, "text": segment.text,
                "tokens": [], "temperature": 0.0, "avg_logprob": 0.0, "compression_ratio": 0.0, "no_speech_prob": 0.0})
        })
        .collect();
    let mut out = json!({
        "task": "transcribe",
        "language": transcript.language.as_deref().or(asked_language).unwrap_or_default(),
        "duration": seconds,
        "text": text,
        "segments": segments,
        "usage": usage,
    });
    if words {
        out["words"] = transcript
            .segments
            .iter()
            .flat_map(|segment| &segment.words)
            .map(|word| json!({"word": word.text, "start": word.start, "end": word.end}))
            .collect();
    }
    out
}

/// The `text/plain` body of a transcription asked for as `text` (its JSON's `text` and a line end); `None` for the
/// JSON formats.
pub fn transcription_text(json: &Json, format: TextFormat) -> Option<String> {
    (format == TextFormat::Text).then(|| format!("{}\n", json.get("text").and_then(Json::as_str).unwrap_or_default()))
}

#[cfg(test)]
#[path = "audio_tests.rs"]
mod tests;
