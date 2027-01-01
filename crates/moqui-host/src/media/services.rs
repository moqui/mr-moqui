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

//! `org.moqui.media.MediaServices` (plans/archive/Media.md §2.3 "Services"; MediaServices.xml has each one's contract): a
//! probe, a thumbnail, a transcode, a variant, the status and the readiness check. The same file in a build with the
//! `media` feature and without it (`media_off.rs`, whose jobs all answer not available).
//!
//! - **Access first.** A source named by its drive and path is checked as `get#Preview` checks it,
//!   `FileServices.get#DriveAccess` at view level, before anything else; one the caller cannot view is "File not found".
//!   A source named by its location (a recording, a voicemail) is taken only from a caller with authorization disabled,
//!   which has checked its own access; so is a transcode's output location.
//! - **Refusals and outcomes.** A request this side refuses (no source, a file not found, a location from a caller with
//!   authorization on, a preset that is not one) adds an error and answers its `reasonCode`. A job that cannot run or
//!   fails (`notAvailable`, `busy`, `timeout`, `memory`, `stuck`, `crashed`, `badInput`, `unsupported`, `refused`,
//!   `failed`) answers its `reasonCode` and `message` with no error, so a caller such as a preview goes on without it.
//! - **No request names a helper path, an FFmpeg option or a filter**: the parameters are a source, a preset by name and
//!   typed numbers.

use std::collections::BTreeMap;

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;
use moqui_core::extension::RustServiceFn;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::{is_empty, to_plain_string, Value, ValueMap};

use super::{FramesAt, JobError, KnownContent, MediaParams, MediaSource, MediaStatus, StoredMedia};

moqui_core::extension::submit! {
    moqui_core::extension::Extension {
        register_services,
        ..moqui_core::extension::Extension::EMPTY
    }
}

fn register_services(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    moqui_core::rust_service!(map, probe_media)?;
    moqui_core::rust_service!(map, make_thumbnail)?;
    moqui_core::rust_service!(map, get_video_frames)?;
    moqui_core::rust_service!(map, get_sound_part)?;
    moqui_core::rust_service!(map, transcode_media)?;
    moqui_core::rust_service!(map, get_media_variant)?;
    moqui_core::rust_service!(map, copy_media_without_metadata)?;
    moqui_core::rust_service!(map, prepare_web_video)?;
    moqui_core::rust_service!(map, prepare_subtitles)?;
    moqui_core::rust_service!(map, get_media_peaks)?;
    moqui_core::rust_service!(map, get_media_status)?;
    moqui_core::rust_service!(map, check_media_readiness)?;
    moqui_core::rust_service!(map, expire_media_variants)?;
    moqui_core::rust_service!(map, compose_recording)?;
    moqui_core::rust_service!(map, remove_media_variants)?;
    moqui_core::rust_service!(map, drain_recording_exports)?;
    moqui_core::rust_service!(map, drain_videos)?;
    Ok(())
}

type Out = Result<BTreeMap<String, Value>, LibError>;
type Parameters = BTreeMap<String, Value>;

/// The readiness provider of the media helper.
const READINESS: &str = "media.helper";

fn factory() -> Result<std::sync::Arc<ExecutionContextFactory>, LibError> {
    ExecutionContext::with_current(|ec| std::sync::Arc::clone(ec.factory()))
        .ok_or_else(|| LibError::new("a media service needs an execution context"))
}

/// A refusal of the request: an error, and its reason code.
fn refuse(reason_code: &str, message: &str) -> Out {
    let message = message.to_string();
    ExecutionContext::with_current(|ec| ec.message().add_error(message));
    Ok(BTreeMap::from([("reasonCode".to_string(), Value::string(reason_code))]))
}

/// A job that did not run or failed: its reason code and a fixed message, no error (a refusal of the request is one).
/// The detail (which may name a path or carry the helper's words) goes to the log and the Monitor's failures only.
fn outcome(error: &JobError) -> Out {
    match error {
        JobError::NotFound => refuse("notFound", "File not found"),
        JobError::UnknownPreset(_) => refuse("unknownPreset", error.caller_message()),
        _ => {
            tracing::debug!("media: a job answered {}: {}", error.reason_code(), error.message());
            Ok(BTreeMap::from([
                ("reasonCode".to_string(), Value::string(error.reason_code())),
                ("message".to_string(), Value::string(error.caller_message())),
            ]))
        }
    }
}

fn param(parameters: &Parameters, key: &str) -> String {
    parameters
        .get(key)
        .filter(|value| !is_empty(value))
        .map(to_plain_string)
        .unwrap_or_default()
        .trim()
        .to_string()
}

fn number(parameters: &Parameters, key: &str) -> Result<Option<u64>, String> {
    let text = param(parameters, key);
    if text.is_empty() {
        return Ok(None);
    }
    // a whole number given as a decimal (`320.0`) is taken
    let text = text.strip_suffix(".0").unwrap_or(&text);
    text.parse::<u64>()
        .map(Some)
        .map_err(|_| format!("{key} is not a whole number"))
}

fn small(parameters: &Parameters, key: &str) -> Result<Option<u32>, String> {
    number(parameters, key)?
        .map(|value| u32::try_from(value).map_err(|_| format!("{key} is too large")))
        .transpose()
}

fn flag(parameters: &Parameters, key: &str) -> bool {
    matches!(
        param(parameters, key).to_ascii_lowercase().as_str(),
        "y" | "true" | "on" | "1"
    )
}

fn authz_disabled() -> bool {
    ExecutionContext::with_current(ExecutionContext::authz_disabled).unwrap_or(false)
}

/// The source the request names, its access checked: a drive and path the caller may view (`get#DriveAccess`, as
/// `get#Preview` checks it), or a location from a caller with authorization disabled. A refusal is the service's
/// answer.
fn source(parameters: &Parameters) -> Result<MediaSource, Out> {
    let location = param(parameters, "location");
    let drive_id = param(parameters, "driveId");
    let path = param(parameters, "path");
    let version_name = Some(param(parameters, "versionName")).filter(|version| !version.is_empty());
    let queue_wait_seconds = match number(parameters, "queueWaitSeconds") {
        Ok(wait) => wait,
        Err(why) => return Err(refuse("badRequest", &why)),
    };
    if !location.is_empty() {
        if !drive_id.is_empty() || !path.is_empty() {
            return Err(refuse("badRequest", "Name a drive and path, or a location, not both"));
        }
        if !authz_disabled() {
            return Err(refuse(
                "notAllowed",
                "A location is taken only from a caller that checked its access (authorization disabled); name a drive and path",
            ));
        }
        return Ok(MediaSource {
            location,
            version_name,
            queue_wait_seconds,
            content: known_content(parameters),
        });
    }
    if drive_id.is_empty() || path.is_empty() {
        return Err(refuse("badRequest", "Name the drive and path of a file"));
    }
    let clean: Vec<&str> = path
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    if path.split('/').any(|part| part == "..") || clean.is_empty() {
        return Err(refuse("notFound", "File not found"));
    }
    let path = clean.join("/");
    let access = moqui_core::service::call::sync_with_owned(
        "org.moqui.resource.FileServices.get#DriveAccess",
        BTreeMap::from([
            ("driveId".to_string(), Value::string(&drive_id)),
            ("path".to_string(), Value::string(&path)),
        ]),
        &moqui_core::service::call::CallOptions::default(),
    );
    let root = match &access {
        Ok(access) => {
            let level = access.get("level").map(to_plain_string).unwrap_or_default();
            let viewer = level.parse::<f64>().is_ok_and(|level| level >= 1.0);
            match access.get("drive") {
                Some(Value::Map(drive)) if viewer => drive.get("rootLocation").map(to_plain_string).unwrap_or_default(),
                _ => String::new(),
            }
        }
        Err(error) => {
            tracing::debug!("media: the drive access of {drive_id} was not read: {error}");
            String::new()
        }
    };
    if root.is_empty() {
        return Err(refuse("notFound", "File not found"));
    }
    Ok(MediaSource {
        location: format!("{}/{path}", root.trim_end_matches('/')),
        version_name,
        queue_wait_seconds,
        content: None,
    })
}

/// What a caller with authorization disabled knows the content of its location by (`define#KnownContent`).
fn known_content(parameters: &Parameters) -> Option<KnownContent> {
    let given = |name: &str| Some(param(parameters, name)).filter(|value| !value.is_empty());
    Some(KnownContent {
        name: given("contentName")?,
        tag: given("contentTag")?,
        quick_tag: given("quickTag"),
    })
}

/// The typed parameters of a transcode or a variant.
fn media_params(parameters: &Parameters) -> Result<MediaParams, String> {
    Ok(MediaParams {
        max_width: small(parameters, "maxWidth")?,
        max_height: small(parameters, "maxHeight")?,
        video_kbps: small(parameters, "videoKbps")?,
        audio_kbps: small(parameters, "audioKbps")?,
        start_ms: number(parameters, "startMs")?,
        end_ms: number(parameters, "endMs")?,
        sample_rate: small(parameters, "sampleRate")?,
        loudness: flag(parameters, "loudness"),
        tags: BTreeMap::new(),
    })
}

fn optional<T: Into<i64>>(value: Option<T>) -> Value {
    value.map_or(Value::Null, |value| Value::I64(value.into()))
}

fn big(value: u64) -> Value {
    Value::I64(i64::try_from(value).unwrap_or(i64::MAX))
}

fn stored(media: &StoredMedia, location_field: &str) -> BTreeMap<String, Value> {
    BTreeMap::from([
        (location_field.to_string(), Value::string(&media.location)),
        ("contentType".to_string(), Value::string(&media.content_type)),
        ("made".to_string(), Value::Bool(media.made)),
        ("width".to_string(), optional(media.width)),
        ("height".to_string(), optional(media.height)),
        ("durationMs".to_string(), media.duration_ms.map_or(Value::Null, big)),
        ("atMs".to_string(), media.at_ms.map_or(Value::Null, big)),
    ])
}

/// `probe#Media`.
fn probe_media(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    let source = match source(parameters) {
        Ok(source) => source,
        Err(refused) => return refused,
    };
    match super::probe(&*factory()?, &source) {
        Ok(probed) => Ok(BTreeMap::from([
            ("info".to_string(), moqui_lib::json::from_json(&probed.info)),
            ("durationMs".to_string(), probed.duration_ms.map_or(Value::Null, big)),
            ("hasVideo".to_string(), Value::Bool(probed.has_video)),
            ("hasAudio".to_string(), Value::Bool(probed.has_audio)),
            ("width".to_string(), optional(probed.width)),
            ("height".to_string(), optional(probed.height)),
        ])),
        Err(error) => outcome(&error),
    }
}

/// `make#Thumbnail`.
fn make_thumbnail(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    let source = match source(parameters) {
        Ok(source) => source,
        Err(refused) => return refused,
    };
    let (at_ms, side) = match (number(parameters, "atMs"), small(parameters, "size")) {
        (Ok(at_ms), Ok(side)) => (at_ms, side.unwrap_or(super::THUMBNAIL_SIDE)),
        (Err(why), _) | (_, Err(why)) => return refuse("badRequest", &why),
    };
    let format = match param(parameters, "format").to_ascii_lowercase().as_str() {
        "" | "jpeg" | "jpg" => "jpeg",
        "png" => "png",
        "webp" => "webp",
        _ => return refuse("badRequest", "format is jpeg, png or webp"),
    };
    match super::thumbnail(&*factory()?, &source, at_ms, side, format) {
        Ok(made) => Ok(stored(&made, "thumbnailLocation")),
        Err(error) => outcome(&error),
    }
}

/// `get#VideoFrames`.
fn get_video_frames(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    let source = match source(parameters) {
        Ok(source) => source,
        Err(refused) => return refused,
    };
    let (at, side) = match frames_asked(parameters).and_then(|at| Ok((at, small(parameters, "size")?))) {
        Ok((at, side)) => (at, side.unwrap_or(super::FRAME_SIDE)),
        Err(why) => return refuse("badRequest", &why),
    };
    match super::frames(&*factory()?, &source, &at, side) {
        Ok((looks, duration_ms)) => {
            let looks = looks.into_iter().map(|look| {
                Value::Map(ValueMap::from_iter([
                    ("atMs".to_string(), big(look.at_ms)),
                    ("width".to_string(), optional(Some(look.width))),
                    ("height".to_string(), optional(Some(look.height))),
                    ("content".to_string(), Value::Bytes(look.bytes)),
                ]))
            });
            Ok(BTreeMap::from([
                ("frameList".to_string(), Value::List(looks.collect())),
                ("durationMs".to_string(), duration_ms.map_or(Value::Null, big)),
            ]))
        }
        Err(error) => outcome(&error),
    }
}

/// The most frames of a call, as the helper's protocol has it.
const FRAMES_MOST: u32 = 64;

fn frames_asked(parameters: &Parameters) -> Result<FramesAt, String> {
    let (start_ms, end_ms) = (number(parameters, "startMs")?, number(parameters, "endMs")?);
    let count = small(parameters, "count")?;
    let most = || format!("At most {FRAMES_MOST} frames are given at once");
    if let Some(Value::List(times)) = parameters.get("timesMs") {
        if count.is_some() || start_ms.is_some() || end_ms.is_some() {
            return Err("Name timesMs, or a count and a part".to_string());
        }
        let times = times.iter().map(|time| to_plain_string(time).parse::<u64>());
        let mut times: Vec<u64> = times
            .collect::<Result<_, _>>()
            .map_err(|_| "timesMs are whole numbers".to_string())?;
        times.sort_unstable();
        times.dedup();
        if times.is_empty() || times.len() > FRAMES_MOST as usize {
            return Err(most());
        }
        return Ok(FramesAt::Times(times));
    }
    let count = count.unwrap_or(8);
    if count == 0 || count > FRAMES_MOST {
        return Err(most());
    }
    if end_ms.is_some_and(|end| end <= start_ms.unwrap_or(0)) {
        return Err("The part ends before it starts".to_string());
    }
    Ok(FramesAt::Even {
        count,
        start_ms,
        end_ms,
    })
}

/// The length of a piece of [`get_sound_part`]: a model may cite each with its time.
const PIECE_MS: u64 = 10_000;
/// The rate of [`super::sound`]'s samples.
const PCM_RATE: u32 = 16_000;

/// `get#SoundPart`.
fn get_sound_part(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    let source = match source(parameters) {
        Ok(source) => source,
        Err(refused) => return refused,
    };
    let part = number(parameters, "startMs").and_then(|start| Ok((start.unwrap_or(0), number(parameters, "endMs")?)));
    let (start_ms, end_ms) = match part {
        Ok((start, Some(end))) if end > start && end - start <= super::SOUND_MOST_MS => (start, end),
        Ok(_) => {
            let most = super::SOUND_MOST_MS / 1000;
            return refuse(
                "badRequest",
                &format!("Name a part of at most {most} seconds, startMs to endMs"),
            );
        }
        Err(why) => return refuse("badRequest", &why),
    };
    match super::sound(&*factory()?, &source, start_ms, end_ms) {
        Ok(samples) => {
            let bytes_in_ms = PCM_RATE as usize * 2 / 1000;
            let pieces = samples
                .chunks(PIECE_MS as usize * bytes_in_ms)
                .enumerate()
                .map(|(at, piece)| {
                    let from = start_ms + at as u64 * PIECE_MS;
                    Value::Map(ValueMap::from_iter([
                        ("startMs".to_string(), big(from)),
                        (
                            "endMs".to_string(),
                            big(from + (piece.len() / bytes_in_ms).max(1) as u64),
                        ),
                        ("content".to_string(), Value::Bytes(wav(piece))),
                    ]))
                });
            Ok(BTreeMap::from([(
                "soundList".to_string(),
                Value::List(pieces.collect()),
            )]))
        }
        Err(error) => outcome(&error),
    }
}

/// `samples` ([`super::sound`]'s) as a WAV file.
fn wav(samples: &[u8]) -> Vec<u8> {
    let size = samples.len() as u32;
    let mut file = Vec::with_capacity(44 + samples.len());
    file.extend_from_slice(b"RIFF");
    file.extend_from_slice(&(36 + size).to_le_bytes());
    file.extend_from_slice(b"WAVEfmt ");
    file.extend_from_slice(&16u32.to_le_bytes());
    // PCM, one channel
    file.extend_from_slice(&1u16.to_le_bytes());
    file.extend_from_slice(&1u16.to_le_bytes());
    file.extend_from_slice(&PCM_RATE.to_le_bytes());
    file.extend_from_slice(&(PCM_RATE * 2).to_le_bytes());
    file.extend_from_slice(&2u16.to_le_bytes());
    file.extend_from_slice(&16u16.to_le_bytes());
    file.extend_from_slice(b"data");
    file.extend_from_slice(&size.to_le_bytes());
    file.extend_from_slice(samples);
    file
}

/// `transcode#Media`.
fn transcode_media(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    let source = match source(parameters) {
        Ok(source) => source,
        Err(refused) => return refused,
    };
    let output_location = param(parameters, "outputLocation");
    if output_location.is_empty() {
        return refuse("badRequest", "Name the outputLocation the file goes to");
    }
    if !authz_disabled() {
        return refuse(
            "notAllowed",
            "An output location is taken only from a caller that checked where the file may go (authorization disabled)",
        );
    }
    let mut params = match media_params(parameters) {
        Ok(params) => params,
        Err(why) => return refuse("badRequest", &why),
    };
    if let Some(Value::Map(tags)) = parameters.get("tags") {
        params.tags = tags
            .iter()
            .map(|(name, value)| (name.clone(), moqui_lib::object::to_plain_string(value)))
            .collect();
    }
    match super::transcode(
        &*factory()?,
        &source,
        &param(parameters, "preset"),
        &params,
        &output_location,
    ) {
        Ok(made) => Ok(BTreeMap::from([
            ("outputLocation".to_string(), Value::string(&output_location)),
            ("contentType".to_string(), Value::string(&made.content_type)),
            ("bytes".to_string(), big(made.bytes)),
            ("durationMs".to_string(), made.duration_ms.map_or(Value::Null, big)),
            ("width".to_string(), optional(made.width)),
            ("height".to_string(), optional(made.height)),
            ("container".to_string(), Value::string(&made.container)),
            (
                "videoCodec".to_string(),
                made.video_codec.as_deref().map_or(Value::Null, Value::string),
            ),
            (
                "audioCodec".to_string(),
                made.audio_codec.as_deref().map_or(Value::Null, Value::string),
            ),
        ])),
        Err(error) => outcome(&error),
    }
}

/// `get#MediaPeaks`.
fn get_media_peaks(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    let source = match source(parameters) {
        Ok(source) => source,
        Err(refused) => return refused,
    };
    let count = match small(parameters, "count") {
        Ok(count) => count.unwrap_or(super::PEAKS_DEFAULT),
        Err(why) => return refuse("badRequest", &why),
    };
    match super::peaks(&*factory()?, &source, count) {
        Ok(made) => Ok(BTreeMap::from([
            (
                "peaks".to_string(),
                Value::List(made.peaks.iter().map(|peak| Value::I64(i64::from(*peak))).collect()),
            ),
            ("durationMs".to_string(), big(made.duration_ms)),
            ("made".to_string(), Value::Bool(made.made)),
        ])),
        Err(error) => outcome(&error),
    }
}

/// `get#MediaVariant`.
fn get_media_variant(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    let source = match source(parameters) {
        Ok(source) => source,
        Err(refused) => return refused,
    };
    let params = match media_params(parameters) {
        Ok(params) => params,
        Err(why) => return refuse("badRequest", &why),
    };
    if flag(parameters, "keptOnly") {
        // what the variant is now, with no job: a player asks before it starts one and while it waits
        return match super::variant_state(&*factory()?, &source, &param(parameters, "preset"), &params) {
            Ok(super::VariantState::Kept(kept)) => Ok(stored(&kept, "variantLocation")),
            Ok(super::VariantState::Making | super::VariantState::Wanted(_)) => {
                not_yet("preparing", "The media file is being made")
            }
            Ok(super::VariantState::Failed(error) | super::VariantState::Absent(Some(error))) | Err(error) => {
                outcome(&error)
            }
            Ok(super::VariantState::Absent(None)) => not_yet("notReady", "The media file is not made yet"),
        };
    }
    match super::variant(&*factory()?, &source, &param(parameters, "preset"), &params) {
        Ok(made) => Ok(stored(&made, "variantLocation")),
        Err(error) => outcome(&error),
    }
}

/// What is to be waited for, or was not asked to begin: a reason and no error.
fn not_yet(reason_code: &str, message: &str) -> Out {
    Ok(BTreeMap::from([
        ("reasonCode".to_string(), Value::string(reason_code)),
        ("message".to_string(), Value::string(message)),
    ]))
}

/// `copy#MediaWithoutMetadata`.
fn copy_media_without_metadata(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    let source = match source(parameters) {
        Ok(source) => source,
        Err(refused) => return refused,
    };
    match super::plain_copy(&factory()?, &source, flag(parameters, "start")) {
        Ok(super::VariantState::Kept(kept)) => Ok(BTreeMap::from([
            ("copyLocation".to_string(), Value::string(&kept.location)),
            ("contentType".to_string(), Value::string(&kept.content_type)),
        ])),
        Ok(super::VariantState::Making | super::VariantState::Wanted(_)) => {
            not_yet("preparing", "The copy is being made")
        }
        Ok(super::VariantState::Absent(None)) => not_yet("notReady", "The copy is not made yet"),
        Ok(super::VariantState::Failed(error) | super::VariantState::Absent(Some(error))) | Err(error) => {
            outcome(&error)
        }
    }
}

/// `prepare#WebVideo`.
fn prepare_web_video(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    let source = match source(parameters) {
        Ok(source) => source,
        Err(refused) => return refused,
    };
    let is = |name: &str| flag(parameters, name);
    let state = super::web_video(&factory()?, &source, is("keepVideo"), is("keepAudio"), is("start"));
    prepared(state, "videoLocation")
}

/// `prepare#Subtitles`.
fn prepare_subtitles(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    let source = match source(parameters) {
        Ok(source) => source,
        Err(refused) => return refused,
    };
    prepared(
        super::subtitles(&factory()?, &source, flag(parameters, "start")),
        "subtitlesLocation",
    )
}

/// What a player is answered of what it waits for.
fn prepared(state: Result<super::VariantState, JobError>, location_field: &str) -> Out {
    let wanted = match state {
        Ok(super::VariantState::Kept(kept)) => {
            return Ok(BTreeMap::from([
                (location_field.to_string(), Value::string(&kept.location)),
                ("contentType".to_string(), Value::string(&kept.content_type)),
            ]))
        }
        Ok(super::VariantState::Wanted(wanted)) => wanted,
        Ok(super::VariantState::Making) => super::Wanted::default(),
        Ok(super::VariantState::Absent(None)) => return not_yet("notReady", "It is not made yet"),
        Ok(super::VariantState::Failed(error) | super::VariantState::Absent(Some(error))) | Err(error) => {
            return outcome(&error)
        }
    };
    let mut answer = not_yet("preparing", "It is being made")?;
    answer.insert("isWaiting".to_string(), Value::Bool(wanted.is_waiting));
    if let Some(fraction) = wanted.fraction {
        answer.insert("fraction".to_string(), Value::F64(f64::from(fraction.clamp(0.0, 1.0))));
    }
    Ok(answer)
}

fn strings(list: &[String]) -> Value {
    Value::List(list.iter().map(Value::string).collect())
}

/// The status as a map for a screen.
fn status_value(status: &MediaStatus) -> Value {
    let mut map = ValueMap::default();
    map.insert("built".to_string(), Value::Bool(status.built));
    map.insert("enabled".to_string(), Value::Bool(status.enabled));
    map.insert("program".to_string(), Value::string(&status.program));
    let pool = status.pool.clone().unwrap_or_default();
    let state = if !status.built {
        "notBuilt"
    } else if !status.enabled {
        "off"
    } else {
        pool.state.as_str()
    };
    map.insert("state".to_string(), Value::string(state));
    map.insert(
        "found".to_string(),
        Value::Bool(status.pool.as_ref().is_some_and(|pool| pool.state == "ready")),
    );
    map.insert(
        "reason".to_string(),
        pool.reason.as_deref().map_or(Value::Null, Value::string),
    );
    for (key, value) in [
        ("helper", &pool.helper),
        ("helperVersion", &pool.helper_version),
        ("ffmpeg", &pool.ffmpeg),
    ] {
        map.insert(key.to_string(), Value::string(value));
    }
    for (key, value) in [
        ("decoders", &pool.decoders),
        ("encoders", &pool.encoders),
        ("hwaccels", &pool.hwaccels),
        ("presets", &pool.presets),
        ("log", &pool.log),
    ] {
        map.insert(key.to_string(), strings(value));
    }
    map.insert("tags".to_string(), Value::Bool(pool.tags));
    map.insert("strips".to_string(), Value::Bool(pool.strips));
    map.insert("subtitles".to_string(), Value::Bool(pool.subtitles));
    map.insert("frames".to_string(), Value::Bool(pool.frames));
    for (key, value) in [
        ("workers", pool.workers),
        ("readyWorkers", pool.ready_workers),
        ("running", pool.running),
        ("queued", pool.queued),
    ] {
        map.insert(key.to_string(), big(value as u64));
    }
    map.insert("completed".to_string(), big(pool.completed));
    map.insert("failed".to_string(), big(pool.failed));
    let failures = pool
        .failures
        .iter()
        .rev()
        .map(|(at, kind, message)| {
            let mut row = ValueMap::default();
            row.insert("date".to_string(), moqui_core::user::stamp_value(*at));
            row.insert("kind".to_string(), Value::string(kind));
            row.insert("message".to_string(), Value::string(message));
            Value::Map(row)
        })
        .collect();
    map.insert("failures".to_string(), Value::List(failures));
    if let Some(settings) = &status.settings {
        let mut row = ValueMap::default();
        for (key, value) in [
            ("workers", settings.workers as u64),
            ("queue", settings.queue as u64),
            ("jobTimeoutSeconds", settings.job_timeout_seconds),
            ("memoryLimitMb", settings.memory_limit_mb),
            ("maxInputMb", settings.max_input_mb),
            ("variantDays", settings.variant_days),
            ("conversions", settings.conversions as u64),
            ("conversionIdleMinutes", settings.conversion_idle_minutes),
        ] {
            row.insert(key.to_string(), big(value));
        }
        row.insert("hwaccel".to_string(), strings(&settings.hwaccel));
        row.insert("webFormat".to_string(), Value::string(&settings.web_format));
        row.insert("variantLocation".to_string(), Value::string(&settings.variant_location));
        map.insert("settings".to_string(), Value::Map(row));
    }
    Value::Map(map)
}

/// `get#MediaStatus`.
fn get_media_status(_parameters: &Parameters, _facade: &EntityFacade) -> Out {
    let status = super::status(&*factory()?, true);
    Ok(BTreeMap::from([("status".to_string(), status_value(&status))]))
}

/// The readiness of the media helper: its state (`ready` or `warning`), reason code and message. What does not hold the
/// helper on this system is told, and is a warning in `production` only: a developer's machine may have none of it.
pub(crate) fn readiness_of(status: &MediaStatus, production: bool) -> (&'static str, Option<&'static str>, String) {
    if !status.built {
        return (
            "ready",
            None,
            "Media processing is not in this build; video and audio previews and variants are left out".to_string(),
        );
    }
    if !status.enabled {
        return ("ready", None, "Media processing is off (media@enabled)".to_string());
    }
    let pool = status.pool.clone().unwrap_or_default();
    match pool.state.as_str() {
        "ready" => {
            let answers = format!(
                "The media helper answers: {} {}, FFmpeg {}",
                pool.helper, pool.helper_version, pool.ffmpeg
            );
            if pool.missing.is_empty() {
                return ("ready", None, answers);
            }
            let message = format!(
                "{answers}. This system does not hold it to all of its limits: {}. Run it on Linux with Landlock and seccomp, \
                 or have it convert nothing without them (media@require-sandbox)",
                pool.missing.join("; ")
            );
            if production {
                ("warning", Some("HELPER_NOT_HELD"), message)
            } else {
                ("ready", None, message)
            }
        }
        "starting" => ("ready", None, "The media helpers are starting".to_string()),
        _ => (
            "warning",
            Some("NO_HELPER"),
            format!(
                "media@enabled is on but no media helper answers ({}): build it with ./moq build, or put an \
                 moqui-gpl-helper with its media subcommand beside moqui or on the PATH (media@helper-command)",
                pool.reason.unwrap_or_else(|| "not found".to_string())
            ),
        ),
    }
}

/// `check#MediaReadiness`, the readiness provider `media.helper` (`ADMIN_OVERVIEW_VIEW`): one check, a warning when
/// `media@enabled` is on and no helper answers, and in production when the system does not hold the one that does.
fn check_media_readiness(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    if param(parameters, "providerKey") != READINESS {
        return Err(LibError::new(format!(
            "Unknown media readiness check {}",
            param(parameters, "providerKey")
        )));
    }
    if !moqui_core::user::has_permission("ADMIN_OVERVIEW_VIEW").unwrap_or(false) {
        // a refusal of the caller (403), not a fault; Readiness.js reads its reason code
        return Err(moqui_core::context::Error::of_kind(
            moqui_core::context::ErrorKind::Unauthorized,
            "PERMISSION_DENIED: ADMIN_OVERVIEW_VIEW is required",
        )
        .into());
    }
    let status = super::status(&*factory()?, true);
    let (state, reason, message) = readiness_of(&status, moqui_core::web::is_production());
    let mut check = ValueMap::default();
    check.insert("checkKey".to_string(), Value::string(READINESS));
    check.insert("title".to_string(), Value::string("Media helper"));
    check.insert("state".to_string(), Value::string(state));
    check.insert("reasonCode".to_string(), reason.map_or(Value::Null, Value::string));
    check.insert("message".to_string(), Value::string(message));
    check.insert("subject".to_string(), Value::string("Instance"));
    if reason.is_some() {
        check.insert("fixRoute".to_string(), Value::string("monitorMedia"));
    }
    Ok(BTreeMap::from([(
        "checks".to_string(),
        Value::List(vec![Value::Map(check)]),
    )]))
}

/// How long a variant's temporary name or a job's directory is kept before the sweep takes it as left by a crash.
const LEFT_OVER: std::time::Duration = std::time::Duration::from_secs(24 * 3600);

/// `expire#MediaVariants` (the daily `expire_MediaVariants_daily`): the variants made more than `media@variant-days`
/// ago, temporary names and job directories a crash left (a day old), each removal failure logged and the rest gone on
/// with ([`super::expire`]: no link followed, only this module's names). A variant location off the local disk
/// (`dbresource://`) is swept through the resource facade, by the same names. Then the store of derived pictures, which is
/// held to its size and not to an age, is brought within its limit, and so is that of copies without metadata.
fn expire_media_variants(_parameters: &Parameters, _facade: &EntityFacade) -> Out {
    let factory = factory()?;
    let now = std::time::SystemTime::now();
    let days = moqui_core::context::conf_env::setting("media@variant-days")
        .trim()
        .parse::<u64>()
        .unwrap_or(30)
        .max(1);
    let before = now - std::time::Duration::from_secs(days * 24 * 3600);
    let parts_before = now - LEFT_OVER;
    let mut removed = super::expire::sweep_jobs(&factory.runtime_dir().join("tmp").join("media"), parts_before);
    let root = match moqui_core::context::conf_env::setting("media@variant-location").trim() {
        "" => "runtime://tmp/media-variant".to_string(),
        location => location.trim_end_matches('/').to_string(),
    };
    let resource = factory.resource();
    let local = resource
        .get(&root)
        .ok()
        .and_then(|reference| reference.file_path().map(std::path::Path::to_path_buf))
        .filter(|path| !moqui_lib::vfs::is_from_overlay(path));
    match local {
        Some(path) => removed += super::expire::sweep_variants(&path, before, parts_before),
        None => removed += sweep_stored_variants(&factory, &root, before, parts_before),
    }
    removed += moqui_core::service::sweep_derived_pictures();
    removed += super::sweep_plain_copies(&factory);
    Ok(BTreeMap::from([(
        "removedCount".to_string(),
        Value::I64(i64::try_from(removed).unwrap_or(i64::MAX)),
    )]))
}

/// The sweep of variants kept through the resource facade off the local disk: the `<2 hex>` folders' variants and
/// temporary names past their age. How many went.
fn sweep_stored_variants(
    factory: &ExecutionContextFactory,
    root: &str,
    before: std::time::SystemTime,
    parts_before: std::time::SystemTime,
) -> usize {
    let resource = factory.resource();
    let millis = |at: std::time::SystemTime| {
        at.duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| i64::try_from(since.as_millis()).unwrap_or(i64::MAX))
    };
    let (before, parts_before) = (millis(before), millis(parts_before));
    let mut removed = 0;
    for shard in resource.list(root).unwrap_or_default() {
        let is_shard = shard.name.len() == 2
            && shard
                .name
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
        if !is_shard || shard.is_file {
            continue;
        }
        for entry in resource.list(&shard.location).unwrap_or_default() {
            if !entry.is_file {
                continue;
            }
            let cutoff = if entry.name.contains(super::expire::PART) {
                parts_before
            } else if super::expire::variant_name(&entry.name) {
                before
            } else {
                continue;
            };
            let old = resource
                .stat(&entry.location)
                .ok()
                .flatten()
                .and_then(|stat| stat.last_modified)
                .is_some_and(|modified| modified < cutoff);
            if !old {
                continue;
            }
            match resource.delete(&entry.location) {
                Ok(_) => removed += 1,
                Err(error) => tracing::warn!("A media variant {} was not removed: {error}", entry.location),
            }
        }
    }
    removed
}

/// How often `compose#Recording` tells its caller's progress service how far it is, and asks whether to go on.
const PROGRESS_EVERY: std::time::Duration = std::time::Duration::from_secs(2);
/// The most bytes of an avatar in a manifest, as base64 (2 MiB decoded, what a card decodes at most).
const AVATAR_MAX_BASE64: usize = 2 * 1024 * 1024 / 3 * 4 + 4;

/// A recording's manifest as `compose#Recording` takes it (JSON; CallRecordings.js builds it from its segments):
/// `periods` in order, each `segments` with `location`, `kind` (`camera`, `screen`, `audio`, `mix`), `name`,
/// `participant`, `startOffsetMs` and `durationMs`; and `people`, by participant, each `name` and `avatar` (base64).
pub(crate) fn recording_manifest(
    text: &str,
) -> Result<
    (
        Vec<super::RecordingPeriod>,
        std::collections::BTreeMap<String, super::RecordingPerson>,
    ),
    String,
> {
    use base64::Engine as _;
    let json: serde_json::Value = serde_json::from_str(text).map_err(|_| "the manifest is not JSON".to_string())?;
    let text_of = |value: &serde_json::Value, key: &str| {
        value
            .get(key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    let number_of = |value: &serde_json::Value, key: &str| {
        value
            .get(key)
            .and_then(|number| {
                number
                    .as_u64()
                    .or_else(|| number.as_f64().filter(|f| *f >= 0.0).map(|f| f as u64))
            })
            .unwrap_or(0)
    };
    let mut periods = Vec::new();
    for period in json
        .get("periods")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
    {
        let mut parts = Vec::new();
        for segment in period
            .get("segments")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
        {
            let kind = match text_of(segment, "kind").as_str() {
                "camera" => super::PartKind::Camera,
                "screen" => super::PartKind::Screen,
                "audio" => super::PartKind::Audio,
                "mix" => super::PartKind::Mix,
                _ => return Err("a segment's kind is not camera, screen, audio or mix".to_string()),
            };
            let location = text_of(segment, "location");
            if location.is_empty() {
                return Err("a segment has no location".to_string());
            }
            parts.push(super::RecordingPart {
                location,
                kind,
                name: text_of(segment, "name"),
                participant: Some(text_of(segment, "participant")).filter(|id| !id.is_empty()),
                start_offset_ms: number_of(segment, "startOffsetMs"),
                duration_ms: number_of(segment, "durationMs"),
            });
        }
        periods.push(super::RecordingPeriod { parts });
    }
    let mut people = std::collections::BTreeMap::new();
    if let Some(map) = json.get("people").and_then(serde_json::Value::as_object) {
        for (id, person) in map {
            let avatar = person
                .get("avatar")
                .and_then(serde_json::Value::as_str)
                .filter(|data| !data.is_empty() && data.len() <= AVATAR_MAX_BASE64)
                .and_then(|data| base64::engine::general_purpose::STANDARD.decode(data.trim()).ok());
            people.insert(
                id.clone(),
                super::RecordingPerson {
                    name: text_of(person, "name"),
                    avatar,
                },
            );
        }
    }
    Ok((periods, people))
}

/// `compose#Recording`: a call recording composed into one video, or its sound alone, stored at `outputLocation`.
/// Only for a caller with authorization disabled, which checked the recording's access and where the file goes. The
/// job runs on a thread of its own while this one tells `progressService` (with `progressParameters` and `fraction`)
/// how far it is every few seconds; an answer of `cancel` true cancels the job.
fn compose_recording(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    if !authz_disabled() {
        return refuse(
            "notAllowed",
            "A recording is composed only for a caller that checked its access (authorization disabled)",
        );
    }
    let output_location = param(parameters, "outputLocation");
    if output_location.is_empty() {
        return refuse("badRequest", "Name the outputLocation the file goes to");
    }
    let (periods, people) = match recording_manifest(&param(parameters, "manifest")) {
        Ok(manifest) => manifest,
        Err(why) => return refuse("badRequest", &why),
    };
    let (width, height) = match (small(parameters, "width"), small(parameters, "height")) {
        (Ok(width), Ok(height)) => (width.unwrap_or(1280), height.unwrap_or(720)),
        (Err(why), _) | (_, Err(why)) => return refuse("badRequest", &why),
    };
    if !(16..=3840).contains(&width) || !(16..=2160).contains(&height) {
        return refuse("badRequest", "width and height are 16 to 3840 by 16 to 2160");
    }
    let export = super::RecordingExport {
        periods,
        people,
        audio_only: param(parameters, "kind") == "audio",
        screen_large: param(parameters, "layout") == "screenLarge",
        mp4: param(parameters, "format") == "mp4",
        width,
        height,
    };
    let max_bytes = match number(parameters, "maxBytes") {
        Ok(most) => most,
        Err(why) => return refuse("badRequest", &why),
    };
    let progress_service = param(parameters, "progressService");
    let progress_parameters: BTreeMap<String, Value> = match parameters.get("progressParameters") {
        Some(Value::Map(map)) => map.iter().map(|(key, value)| (key.clone(), value.clone())).collect(),
        _ => BTreeMap::new(),
    };
    let factory = factory()?;
    let fraction = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let hook: super::ProgressHook = {
        let fraction = std::sync::Arc::clone(&fraction);
        std::sync::Arc::new(move |heard: f32| fraction.store(heard.to_bits(), std::sync::atomic::Ordering::Relaxed))
    };
    let (sender, receiver) = std::sync::mpsc::channel();
    let job_cancel = std::sync::Arc::clone(&cancel);
    let job_factory = std::sync::Arc::clone(&factory);
    let job_output = output_location.clone();
    let spawned = std::thread::Builder::new()
        .name("moqui-media-compose".to_string())
        .spawn(moqui_core::context::framework_thread(move || {
            let made = super::compose(
                &job_factory,
                &export,
                &job_output,
                Some(hook),
                Some(job_cancel),
                max_bytes,
            );
            let _ = sender.send(made);
        }));
    if let Err(error) = spawned {
        return outcome(&JobError::Failed(format!(
            "the compose job's thread did not start: {error}"
        )));
    }
    let made = loop {
        match receiver.recv_timeout(PROGRESS_EVERY) {
            Ok(made) => break made,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                break Err(JobError::Failed(
                    "the compose job's thread ended with no answer".to_string(),
                ));
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if progress_service.is_empty() {
                    continue;
                }
                let mut told = progress_parameters.clone();
                let heard = f32::from_bits(fraction.load(std::sync::atomic::Ordering::Relaxed));
                told.insert("fraction".to_string(), Value::F64(f64::from(heard)));
                match moqui_core::service::call::sync_apart(
                    &progress_service,
                    told,
                    &moqui_core::service::call::CallOptions::default(),
                ) {
                    Ok(answer) if answer.get("cancel").is_some_and(flag_of) => {
                        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                    Ok(_) => {}
                    Err(error) => tracing::warn!("media: the compose job's progress was not told: {error}"),
                }
            }
        }
    };
    match made {
        Ok(made) => Ok(BTreeMap::from([
            ("outputLocation".to_string(), Value::string(&output_location)),
            ("contentType".to_string(), Value::string(&made.content_type)),
            ("bytes".to_string(), big(made.bytes)),
            ("durationMs".to_string(), made.duration_ms.map_or(Value::Null, big)),
            ("width".to_string(), optional(made.width)),
            ("height".to_string(), optional(made.height)),
            ("container".to_string(), Value::string(&made.container)),
            (
                "videoCodec".to_string(),
                made.video_codec.as_deref().map_or(Value::Null, Value::string),
            ),
            (
                "audioCodec".to_string(),
                made.audio_codec.as_deref().map_or(Value::Null, Value::string),
            ),
        ])),
        Err(error) => outcome(&error),
    }
}

/// A value read as a flag.
fn flag_of(value: &Value) -> bool {
    matches!(value, Value::Bool(true))
        || matches!(to_plain_string(value).to_ascii_lowercase().as_str(), "y" | "true" | "1")
}

/// `remove#MediaVariants`: the playback variants (`presetList`, by default `web-audio` and `web-video`) made of a
/// source, removed by [`super::forget`] (a call recording's, when it is deleted).
fn remove_media_variants(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    if !authz_disabled() {
        return refuse(
            "notAllowed",
            "Variants are removed only for a caller that checked its access (authorization disabled)",
        );
    }
    let source = match source(parameters) {
        Ok(source) => source,
        Err(refused) => return refused,
    };
    let presets: Vec<String> = match parameters.get("presetList") {
        Some(Value::List(list)) => list.iter().map(to_plain_string).collect(),
        Some(value) if !is_empty(value) => to_plain_string(value)
            .split(',')
            .map(|preset| preset.trim().to_string())
            .collect(),
        _ => vec!["web-audio".to_string(), "web-video".to_string()],
    };
    // what get#MediaVariant made of it, by the names its maker gives them (media::forget)
    let defaults = super::MediaParams::default();
    let made: Vec<super::Made<'_>> = presets
        .iter()
        .map(String::as_str)
        .filter(|name| !name.is_empty())
        .map(|preset| super::Made::Variant {
            preset,
            params: &defaults,
        })
        .collect();
    let removed = super::forget(&*factory()?, &source, &made);
    Ok(BTreeMap::from([(
        "removedCount".to_string(),
        Value::I64(i64::try_from(removed).unwrap_or(i64::MAX)),
    )]))
}

/// `drain#Videos`: wakes the drain that makes the videos asked of a model ([`super::drain`]), as
/// [`drain_recording_exports`] does the exports'. Only for a caller with authorization disabled (VideoServices).
fn drain_videos(_parameters: &Parameters, _facade: &EntityFacade) -> Out {
    if !authz_disabled() {
        return refuse(
            "notAllowed",
            "The videos' drain is woken only by the video services (authorization disabled)",
        );
    }
    super::drain::wake_videos(&factory()?);
    Ok(BTreeMap::new())
}

/// `drain#RecordingExports`: wakes the drain that runs the call recordings' exports ([`super::drain`]), started on a
/// thread of its own when it is not running; answers at once. Only for a caller with authorization disabled
/// (CallRecordingServices, after an export is asked for, and its hourly job).
fn drain_recording_exports(_parameters: &Parameters, _facade: &EntityFacade) -> Out {
    if !authz_disabled() {
        return refuse(
            "notAllowed",
            "The exports' drain is woken only by the recording services (authorization disabled)",
        );
    }
    super::drain::wake(&factory()?);
    Ok(BTreeMap::new())
}
