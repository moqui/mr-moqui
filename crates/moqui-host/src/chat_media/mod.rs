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

//! The media of chat files (plans/Media.md §2.5 "Chat"), `org.moqui.chat.ChatServices.make#AttachmentMedia`: a
//! sound's length and waveform, a video's length, size and poster, a variant a browser plays of AMR audio or 3GP video
//! (MMS, docs/interfaces/SMS.md), and a voice note kept as Ogg Opus with its peaks (docs/tools/Comms.md).
//!
//! - **In process where it can be**: a voice note's WebM is remuxed to Ogg Opus, and a WAV's or Ogg Opus file's
//!   waveform read, by moqui-audio (a build with it, the `rtc` feature; `audio_off.rs` otherwise). Everything else
//!   goes to the media helper (`crate::media`: `voice-ogg`, the peaks, a probe, a poster, `web-audio` and `web-video`);
//!   without one those are left out and the file is shown as before.
//! - **Never in an encrypted room**, whose files are the browsers' ciphertext; never twice for a file.
//! - **Counted.** A poster's and a variant's bytes (`mediaSize`) count against the uploader's
//!   `chat@attachment-daily-bytes`, or a bridged file's against `channels@inbound-media-bytes-per-day` when it is set,
//!   as a HEIC's rendition does; one past what is left is not made.
//! - **Never failing its caller**: what goes wrong is logged and the file stays as it came. `upload#Attachment` calls
//!   it at once for a voice note (in process it takes milliseconds; a helper job waits at most a few seconds for a
//!   helper) and after its commit for any other file, as `store#BridgeMedia` does, so no upload waits on a video.

mod process;

#[cfg(feature = "rtc")]
mod audio;
#[cfg(not(feature = "rtc"))]
#[path = "audio_off.rs"]
mod audio;

use std::collections::BTreeMap;

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;
use moqui_core::extension::RustServiceFn;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::{is_empty, to_plain_string, Value};

use crate::media::{JobError, MediaParams, MediaSource, PeaksResult, ProbeResult, StoredMedia, Transcoded};
use process::{File, Media, Ops};

moqui_core::extension::submit! {
    moqui_core::extension::Extension {
        features: &["chat-media"],
        register_services,
        ..moqui_core::extension::Extension::EMPTY
    }
}

fn register_services(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    moqui_core::rust_service!(map, make_attachment_media)?;
    Ok(())
}

const ATTACHMENT: &str = "moqui.chat.ChatAttachment";
/// How long a voice note, which its sender waits for, waits for a free media helper.
const VOICE_WAIT_SECONDS: u64 = 5;

/// The resource facade and the media jobs of the server.
struct HostOps<'a> {
    factory: &'a ExecutionContextFactory,
    queue_wait_seconds: Option<u64>,
}

impl HostOps<'_> {
    fn source(&self, location: &str) -> MediaSource {
        MediaSource {
            location: location.to_string(),
            version_name: None,
            queue_wait_seconds: self.queue_wait_seconds,
        }
    }
}

impl Ops for HostOps<'_> {
    fn read(&self, location: &str) -> Option<Vec<u8>> {
        match self.factory.resource().location_bytes(location) {
            Ok(bytes) => bytes,
            Err(error) => {
                tracing::warn!("Chat media: {location} was not read: {}", error.message());
                None
            }
        }
    }

    fn write(&self, location: &str, bytes: &[u8]) -> Result<(), String> {
        self.factory
            .resource()
            .write_bytes(location, bytes)
            .map_err(|error| error.message().to_string())
    }

    fn delete(&self, location: &str) {
        if let Err(error) = self.factory.resource().delete(location) {
            tracing::error!("Chat media: {location} was not deleted: {}", error.message());
        }
    }

    fn probe(&self, location: &str) -> Result<ProbeResult, JobError> {
        crate::media::probe(self.factory, &self.source(location))
    }

    fn poster(&self, location: &str) -> Result<StoredMedia, JobError> {
        crate::media::thumbnail(self.factory, &self.source(location), None, process::POSTER_SIDE, "jpeg")
    }

    fn variant(&self, location: &str, preset: &str) -> Result<StoredMedia, JobError> {
        crate::media::variant(self.factory, &self.source(location), preset, &MediaParams::default())
    }

    fn transcode(&self, location: &str, preset: &str, output: &str) -> Result<Transcoded, JobError> {
        crate::media::transcode(
            self.factory,
            &self.source(location),
            preset,
            &MediaParams::default(),
            output,
        )
    }

    fn peaks(&self, location: &str, count: u32) -> Result<PeaksResult, JobError> {
        crate::media::peaks(self.factory, &self.source(location), count)
    }

    fn remux_webm(&self, bytes: &[u8]) -> Result<Vec<u8>, String> {
        audio::remux_webm(bytes)
    }

    fn waveform(&self, bytes: &[u8], count: u32) -> Result<(Vec<u8>, u64), String> {
        audio::waveform(bytes, count, process::IN_PROCESS_SECONDS)
    }
}

fn param(parameters: &BTreeMap<String, Value>, key: &str) -> String {
    parameters
        .get(key)
        .filter(|value| !is_empty(value))
        .map(to_plain_string)
        .unwrap_or_default()
        .trim()
        .to_string()
}

fn text(row: &moqui_core::entity::EntityValue, key: &str) -> String {
    row.get(key)
        .filter(|value| !is_empty(value))
        .map(to_plain_string)
        .unwrap_or_default()
}

fn number(value: Option<u64>) -> Value {
    value.map_or(Value::Null, |value| {
        Value::I64(i64::try_from(value).unwrap_or(i64::MAX))
    })
}

/// The answer: the file as it is now and its media.
fn answer(row: &moqui_core::entity::EntityValue) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    for key in ["chatAttachmentId", "location", "fileName", "contentType", "peaks"] {
        let value = text(row, key);
        out.insert(
            key.to_string(),
            if value.is_empty() {
                Value::Null
            } else {
                Value::string(value)
            },
        );
    }
    for (key, field) in [
        ("fileSize", "fileSize"),
        ("durationMs", "durationMs"),
        ("width", "mediaWidth"),
        ("height", "mediaHeight"),
    ] {
        out.insert(key.to_string(), number(text(row, field).parse::<u64>().ok()));
    }
    out.insert(
        "poster".to_string(),
        Value::Bool(!text(row, "posterLocation").is_empty()),
    );
    out.insert(
        "variant".to_string(),
        Value::Bool(!text(row, "variantLocation").is_empty()),
    );
    out
}

/// Whether the row has its media already.
fn done(row: &moqui_core::entity::EntityValue) -> bool {
    ["durationMs", "peaks", "posterLocation", "variantLocation"]
        .iter()
        .any(|key| !text(row, key).is_empty())
}

/// `make#AttachmentMedia` (internal): the media of chat file `chatAttachmentId` (`voiceNote`: kept as Ogg Opus), with
/// `chatBridgeId` for a bridged file, recorded on its row. Out: the file as it is now (its location, name, type and
/// bytes, a voice note's changed to Ogg Opus) and durationMs, width, height, peaks, poster and variant. It never fails
/// its caller.
fn make_attachment_media(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let id = param(parameters, "chatAttachmentId");
    if id.is_empty() {
        return Ok(BTreeMap::new());
    }
    let voice_note = matches!(
        param(parameters, "voiceNote").to_ascii_lowercase().as_str(),
        "true" | "y"
    );
    let bridge = param(parameters, "chatBridgeId");
    attachment_media(facade, &id, voice_note, &bridge).or_else(|error| {
        tracing::error!("Chat file {id} gets no media: {}", error.message());
        Ok(BTreeMap::new())
    })
}

fn attachment_media(
    facade: &EntityFacade,
    id: &str,
    voice_note: bool,
    bridge: &str,
) -> Result<BTreeMap<String, Value>, LibError> {
    // the framework's own derived files of a row its caller wrote
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let Some(mut row) = facade
        .find(ATTACHMENT)?
        .eq("chatAttachmentId", Value::string(id))
        .one()?
    else {
        return Ok(BTreeMap::new());
    };
    let root = Some(moqui_core::context::conf_env::setting("chat@attachment-root"))
        .filter(|root| !root.trim().is_empty())
        .unwrap_or_else(|| "dbresource://chat".to_string());
    let file = File {
        id: id.to_string(),
        location: text(&row, "location"),
        file_name: text(&row, "fileName"),
        content_type: text(&row, "contentType"),
        folder: format!("{}/{}/{id}", root.trim_end_matches('/'), text(&row, "chatRoomId")),
        voice_note,
    };
    if file.location.is_empty()
        || done(&row)
        || !moqui_core::service::chat_wants_media(&file.file_name, &file.content_type)
    {
        return Ok(answer(&row));
    }
    let sealed = facade
        .find("moqui.chat.ChatRoom")?
        .eq("chatRoomId", Value::string(text(&row, "chatRoomId")))
        .select_field("encrypted")
        .one()?
        .is_some_and(|room| text(&room, "encrypted") == "Y");
    if sealed {
        return Ok(BTreeMap::new());
    }
    let uploader = text(&row, "uploadedByUserId");
    let left = if !uploader.is_empty() {
        Some(moqui_core::service::chat_daily_bytes_left(facade, &uploader)?)
    } else if !bridge.is_empty() {
        moqui_core::service::chat_bridge::bridge_media_left(facade, bridge)?
    } else {
        None
    };
    let factory = ExecutionContext::with_current(|ec| std::sync::Arc::clone(ec.factory()))
        .ok_or_else(|| LibError::new("make#AttachmentMedia needs an execution context"))?;
    let ops = HostOps {
        factory: &factory,
        queue_wait_seconds: voice_note.then_some(VOICE_WAIT_SECONDS),
    };
    let media = process::process(&ops, &file, left);
    if media == Media::default() {
        return Ok(answer(&row));
    }
    record(&mut row, &media);
    if let Err(error) = row.update(facade) {
        let made = media
            .poster
            .iter()
            .chain(&media.variant)
            .chain(media.converted.iter().map(|(made, _)| made));
        for derived in made {
            ops.delete(&derived.location);
        }
        return Err(error);
    }
    if media.converted.is_some() {
        ops.delete(&file.location);
    }
    let size = media.derived_size();
    if uploader.is_empty() && !bridge.is_empty() && size > 0 {
        moqui_core::service::chat_bridge::count_media_day(facade, bridge, i64::try_from(size).unwrap_or(i64::MAX));
    }
    Ok(answer(&row))
}

/// The row's fields for `media`.
fn record(row: &mut moqui_core::entity::EntityValue, media: &Media) {
    if let Some((converted, name)) = &media.converted {
        row.set("location", Value::string(&converted.location));
        row.set("fileName", Value::string(name));
        row.set("contentType", Value::string("audio/ogg"));
        row.set("fileSize", number(Some(converted.size)));
    }
    row.set("durationMs", number(media.duration_ms));
    row.set("mediaWidth", number(media.width.map(u64::from)));
    row.set("mediaHeight", number(media.height.map(u64::from)));
    row.set("peaks", media.peaks.as_deref().map_or(Value::Null, Value::string));
    row.set(
        "posterLocation",
        media
            .poster
            .as_ref()
            .map_or(Value::Null, |poster| Value::string(&poster.location)),
    );
    row.set(
        "variantLocation",
        media
            .variant
            .as_ref()
            .map_or(Value::Null, |variant| Value::string(&variant.location)),
    );
    let size = media.derived_size();
    row.set("mediaSize", if size > 0 { number(Some(size)) } else { Value::Null });
}

// the tests make Opus and Ogg with moqui-audio
#[cfg(all(test, feature = "rtc"))]
mod tests;
