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

//! The media of chat files (plans/archive/Media.md §2.5 "Chat"), `org.moqui.chat.ChatServices.make#AttachmentMedia`: a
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
//!   it at once for a voice note with only the work done in process (a WebM remuxed, a waveform read: milliseconds),
//!   and after its commit for anything else (Safari's voice note converted then, which the message plays as it came
//!   until it is), as `store#BridgeMedia` does, so no upload waits on the media helper.
//! - **Nothing left in the media cache.** What the helper made (a probe, a poster, a variant, peaks) is kept under
//!   `media@variant-location` until the chat's own copies are beside the file, then taken away
//!   ([`crate::media::forget`]); `forget#AttachmentMedia` does the same when the file goes.

mod process;
mod turns;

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

use crate::media::{JobError, Made, MediaParams, MediaSource, PeaksResult, ProbeResult, StoredMedia, Transcoded};
use process::{File, Media, Ops};

moqui_core::extension::submit! {
    moqui_core::extension::Extension {
        features: &["chat-media"],
        register_services,
        after_boot: give_again_on_ticks,
        before_shutdown: forget_waiting,
        ..moqui_core::extension::Extension::EMPTY
    }
}

fn register_services(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    moqui_core::rust_service!(map, make_attachment_media)?;
    moqui_core::rust_service!(map, forget_attachment_media)?;
    Ok(())
}

const ATTACHMENT: &str = "moqui.chat.ChatAttachment";
const MAKE: &str = "org.moqui.chat.ChatServices.make#AttachmentMedia";

/// How long a job waits for the media helper each time, in seconds: a few of a user's jobs hold a service worker
/// ([`TURNS`]), so one waits longer than a caller whom a person waits for. The time limit of a job (`media`
/// `job-timeout-seconds`) holds it too.
const HELPER_WAIT_SECONDS: u64 = 600;

/// Whose jobs after an upload hold a service worker.
static TURNS: turns::Turns<(String, Asked), moqui_core::service::HeldCall> = turns::Turns::new();

/// The resource facade and the media jobs of the server.
struct HostOps<'a> {
    factory: &'a ExecutionContextFactory,
}

impl HostOps<'_> {
    fn source(&self, location: &str) -> MediaSource {
        MediaSource {
            location: location.to_string(),
            queue_wait_seconds: Some(HELPER_WAIT_SECONDS),
            ..MediaSource::default()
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

    fn size(&self, location: &str) -> Option<u64> {
        match self.factory.resource().stat(location) {
            Ok(stat) => stat.map(|stat| stat.size),
            Err(error) => {
                tracing::warn!("Chat media: {location} was not found: {}", error.message());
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

    fn remux_webm(&self, bytes: &[u8]) -> Result<(Vec<u8>, u64), String> {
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

/// What the chat media ask of the media helper for a file, kept under `media@variant-location` until the chat's own
/// copies are made ([`crate::media::forget`]).
fn asked_of_helper(params: &MediaParams) -> [Made<'_>; 5] {
    [
        Made::Probe,
        Made::Thumbnail {
            side: process::POSTER_SIDE,
            format: "jpeg",
        },
        Made::Variant {
            preset: "web-audio",
            params,
        },
        Made::Variant {
            preset: "web-video",
            params,
        },
        Made::Peaks {
            count: process::PEAK_COUNT,
        },
    ]
}

/// Takes away what the media helper made of the chat file at `location` and kept under `media@variant-location`: the
/// chat keeps its own copies beside the file, which go with it (`remove#AttachmentFile`), so none outlives it there.
fn forget_kept(factory: &ExecutionContextFactory, location: &str) -> usize {
    let source = MediaSource {
        location: location.to_string(),
        ..MediaSource::default()
    };
    let params = MediaParams::default();
    crate::media::forget(factory, &source, &asked_of_helper(&params))
}

fn flag(parameters: &BTreeMap<String, Value>, key: &str) -> bool {
    matches!(param(parameters, key).to_ascii_lowercase().as_str(), "true" | "y")
}

/// `make#AttachmentMedia` (internal): the media of chat file `chatAttachmentId` (`voiceNote`: kept as Ogg Opus;
/// `inProcessOnly`: only what is done in process, as during an upload), with `chatBridgeId` for a bridged file,
/// recorded on its row. Out: the file as it is now (its location, name, type and bytes, a voice note's changed to Ogg
/// Opus) and durationMs, width, height, peaks, poster and variant. It never fails its caller. A quarter of the service
/// workers at most make those of one user (or of no user), and half of them those of all; past that the file waits its
/// turn, with none held for it, and is answered as it is.
fn make_attachment_media(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let id = param(parameters, "chatAttachmentId");
    if id.is_empty() {
        return Ok(BTreeMap::new());
    }
    let asked = Asked {
        voice_note: flag(parameters, "voiceNote"),
        in_process_only: flag(parameters, "inProcessOnly"),
        bridge: param(parameters, "chatBridgeId"),
    };
    let make = |id: &str, asked: &Asked| {
        attachment_media(facade, id, asked).unwrap_or_else(|error| {
            tracing::error!("Chat file {id} gets no media: {}", error.message());
            BTreeMap::new()
        })
    };
    let factory = ExecutionContext::with_current(|ec| std::sync::Arc::clone(ec.factory()));
    let Some(factory) = factory.filter(|_| !asked.in_process_only) else {
        return Ok(make(&id, &asked));
    };
    // each server of a process has its own workers
    let server = std::sync::Arc::as_ptr(&factory) as usize;
    if factory.is_shutting_down() {
        // no job waits for the helper then, and what needs none is still made
        return Ok(make(&id, &asked));
    }
    let workers: usize = moqui_core::context::conf_env::setting("tools@worker-pool-max")
        .trim()
        .parse()
        .unwrap_or(22);
    let turn = turns::Asked {
        server,
        who: moqui_core::user::current_user_id().ok().flatten().unwrap_or_default(),
        key: (id.clone(), asked.clone()),
    };
    let most = turns::Most {
        each: workers / 4,
        all: workers / 2,
    };
    let made = TURNS.run(
        turn,
        most,
        || {
            moqui_core::service::hold_call(MAKE, parameters).map_err(|error| {
                tracing::error!("Chat file {id} cannot wait for its media, and gets none: {error}");
            })
        },
        || make(&id, &asked),
        hand_on,
    );
    made.map_or_else(|| as_it_is(facade, &id), Ok)
}

/// Gives a file that waited its turn to the service workers. When it is over there, whatever became of it, the next is
/// given.
fn hand_on(ticket: turns::Ticket, next: moqui_core::service::HeldCall) {
    use moqui_core::service::HeldEnd;
    let told = move |end| {
        if let Some((user, count)) = TURNS.over(ticket, end == HeldEnd::Failed, hand_on) {
            tracing::warn!("A chat file of user {user} was refused when its turn came: {count} more of theirs that waited get no media");
        }
    };
    if let Err(error) = next.submit(told) {
        tracing::error!("A chat file that waited gets no media: {error}");
    }
}

fn give_again_on_ticks(factory: &ExecutionContextFactory) {
    let server = std::ptr::from_ref(factory) as usize;
    factory
        .service_pools()
        .add_tick_hook(move || TURNS.give(server, hand_on));
}

fn forget_waiting(factory: &ExecutionContextFactory) {
    let left = TURNS.forget(std::ptr::from_ref(factory) as usize);
    if left > 0 {
        tracing::warn!("The server stops: {left} chat files that waited get no media");
    }
}

/// The answer for a file whose media are made in its turn.
fn as_it_is(facade: &EntityFacade, id: &str) -> Result<BTreeMap<String, Value>, LibError> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let row = facade
        .find(ATTACHMENT)?
        .eq("chatAttachmentId", Value::string(id))
        .one()?;
    Ok(row.as_ref().map(answer).unwrap_or_default())
}

/// What a caller of `make#AttachmentMedia` asked.
#[derive(Clone, PartialEq, Eq)]
struct Asked {
    voice_note: bool,
    in_process_only: bool,
    bridge: String,
}

fn attachment_media(facade: &EntityFacade, id: &str, asked: &Asked) -> Result<BTreeMap<String, Value>, LibError> {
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
        voice_note: asked.voice_note,
        in_process_only: asked.in_process_only,
    };
    // a voice note the upload could not make Ogg Opus is converted by the job after it, whatever the upload found
    let unconverted = asked.voice_note && !asked.in_process_only && file.content_type != "audio/ogg";
    // and AMR or 3GP with no playable copy yet is asked again (the attachment transition, when a player wants it)
    let unplayable = !asked.in_process_only
        && text(&row, "variantLocation").is_empty()
        && process::variant_preset(&file.file_name, &file.content_type).is_some();
    if file.location.is_empty()
        || (done(&row) && !unconverted && !unplayable)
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
    } else if !asked.bridge.is_empty() {
        moqui_core::service::chat_bridge::bridge_media_left(facade, &asked.bridge)?
    } else {
        None
    };
    let factory = ExecutionContext::with_current(|ec| std::sync::Arc::clone(ec.factory()))
        .ok_or_else(|| LibError::new("make#AttachmentMedia needs an execution context"))?;
    let ops = HostOps { factory: &factory };
    let media = process::process(&ops, &file, left);
    if media == Media::default() {
        if !asked.in_process_only {
            forget_kept(&factory, &file.location);
        }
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
    // the chat keeps its own copies now: what the helper kept of the file goes, before the file it names
    forget_kept(&factory, &file.location);
    if let Some((converted, _)) = &media.converted {
        forget_kept(&factory, &converted.location);
        ops.delete(&file.location);
    }
    let size = media.derived_size();
    if uploader.is_empty() && !asked.bridge.is_empty() && size > 0 {
        moqui_core::service::chat_bridge::count_media_day(
            facade,
            &asked.bridge,
            i64::try_from(size).unwrap_or(i64::MAX),
        );
    }
    Ok(answer(&row))
}

/// `forget#AttachmentMedia` (internal; `remove#AttachmentFile`, before the file goes): what the media helper made of
/// chat file `chatAttachmentId` and kept under `media@variant-location` is taken away, so nothing of it is left there.
/// Out: removedCount.
fn forget_attachment_media(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let id = param(parameters, "chatAttachmentId");
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let location = if id.is_empty() {
        String::new()
    } else {
        facade
            .find(ATTACHMENT)?
            .eq("chatAttachmentId", Value::string(&id))
            .select_field("location")
            .one()?
            .map(|row| text(&row, "location"))
            .unwrap_or_default()
    };
    let removed = match ExecutionContext::with_current(|ec| std::sync::Arc::clone(ec.factory())) {
        Some(factory) if !location.is_empty() => forget_kept(&factory, &location),
        _ => 0,
    };
    Ok(BTreeMap::from([(
        "removedCount".to_string(),
        Value::I64(i64::try_from(removed).unwrap_or(i64::MAX)),
    )]))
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
