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

//! The JPEG rendition of a chat file most browsers cannot show: a HEIC or HEIF photo (plans/archive/Media.md §2.1). It is made
//! when the file is stored (`upload#Attachment`, `store#BridgeMedia`, a forward's copy), kept beside the original as
//! `<file name>.jpg` and named by `ChatAttachment.renditionLocation`; the room shows it and the original downloads as it
//! came. It is upright, in sRGB, at most [`RENDITION_MAX_SIDE`](super::images::RENDITION_MAX_SIDE) a side, with no EXIF.
//! An encrypted room's file is the browser's ciphertext and gets none. A rendition that cannot be made is logged and the
//! file stays as it is (the failure tolerance rule); a build without the `image` feature makes none.
//!
//! Its bytes count as stored bytes (`ChatAttachment.renditionSize`): against its uploader's
//! `chat@attachment-daily-bytes`, and for a bridge's file against `channels@inbound-media-bytes-per-day` when that is
//! set; a rendition past what is left is not made. It waits at most a few seconds for an image slot and is skipped when
//! none comes free, so the caller's transaction never waits long (`images::jpeg_rendition`).

use std::collections::BTreeMap;

use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;

use super::util::{field_text, param_text};
use crate::context::ExecutionContext;
use crate::entity::{Condition, EntityFacade};
use crate::user::{now_millis, stamp_value};

const ATTACHMENT: &str = "moqui.chat.ChatAttachment";
/// `chat@attachment-daily-bytes` when the conf leaves it out: 1 GB, as `upload#Attachment` reads it.
const DEFAULT_DAILY_BYTES: u64 = 1_073_741_824;

pub(in crate::service) fn register(
    map: &mut BTreeMap<&'static str, crate::service::rust_services::RustServiceFn>,
) -> Result<(), String> {
    rust_service!(map, make_attachment_rendition)?;
    Ok(())
}

/// Whether a chat file named `file_name`, of `content_type`, is a HEIC or HEIF by its type or its name. Its bytes decide
/// whether it is one.
pub(crate) fn wants_rendition(file_name: &str, content_type: &str) -> bool {
    let content_type = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let extension = file_name
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .unwrap_or_default();
    matches!(
        content_type.as_str(),
        "image/heic" | "image/heif" | "image/heic-sequence" | "image/heif-sequence"
    ) || matches!(extension.as_str(), "heic" | "heif")
}

/// Whether a chat file named `file_name`, of `content_type`, is a sound or a video, by its type or its name: one that
/// moqui-host's chat media (`make#AttachmentMedia`, plans/archive/Media.md §2.5) gives a length, a waveform or a poster, and a
/// variant a browser plays when it is AMR or 3GP.
pub fn wants_media(file_name: &str, content_type: &str) -> bool {
    let content_type = content_type.trim().to_ascii_lowercase();
    let extension = file_name
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .unwrap_or_default();
    content_type.starts_with("audio/")
        || content_type.starts_with("video/")
        || MEDIA_EXTENSIONS.contains(&extension.as_str())
}

/// The names of sounds and videos whose type a sender left out (upload#Attachment checks the same list).
const MEDIA_EXTENSIONS: [&str; 18] = [
    "mp3", "m4a", "aac", "ogg", "opus", "oga", "wav", "flac", "amr", "weba", "webm", "mp4", "m4v", "mov", "mkv", "avi",
    "3gp", "3g2",
];

/// Where the rendition of chat file `attachment_id` of room `room`, named `file_name`, is kept: beside the original
/// under the chat root (`chat@attachment-root`), as `<file name>.jpg`, so it never takes the original's name.
fn rendition_location(room: &str, attachment_id: &str, file_name: &str) -> String {
    let root = Some(crate::context::conf_env::setting("chat@attachment-root"))
        .filter(|root| !root.trim().is_empty())
        .unwrap_or_else(|| "dbresource://chat".to_string());
    format!("{}/{room}/{attachment_id}/{file_name}.jpg", root.trim_end_matches('/'))
}

/// A rendition written: where, and its bytes.
pub(crate) struct Made {
    pub(crate) location: String,
    pub(crate) size: u64,
}

/// The rendition of chat file `attachment_id` of room `room`, named `file_name`, made from its `bytes` and written when
/// it is at most `left` bytes (with a limit). None, logged, when the bytes do not decode, no slot came free, it is past
/// `left`, or it is not written.
pub(crate) fn make_rendition(
    bytes: &[u8],
    room: &str,
    attachment_id: &str,
    file_name: &str,
    left: Option<u64>,
) -> Option<Made> {
    let skipped = |why: &str| {
        tracing::warn!("Chat file {attachment_id} ({file_name}) of room {room} gets no JPEG rendition: {why}");
        None
    };
    let rendition = match jpeg_rendition(bytes) {
        Ok(rendition) => rendition,
        Err(err) => return skipped(err.message()),
    };
    let size = u64::try_from(rendition.len()).unwrap_or(u64::MAX);
    if let Some(left) = left.filter(|left| size > *left) {
        return skipped(&format!("its {size} bytes are past the {left} left of the day's limit"));
    }
    let location = rendition_location(room, attachment_id, file_name);
    let written = ExecutionContext::with_current(|ctx| ctx.factory().resource().write_bytes(&location, &rendition));
    match written {
        Some(Ok(())) => Some(Made { location, size }),
        Some(Err(err)) => skipped(&format!("it was not written to {location}: {}", err.message())),
        None => skipped("no execution context is entered to write it"),
    }
}

/// Delete a rendition written for a row that was then not kept.
pub(crate) fn remove_rendition(location: &str) {
    let removed = ExecutionContext::with_current(|ctx| ctx.factory().resource().delete(location));
    if let Some(Err(err)) = removed {
        tracing::error!(
            "The chat rendition {location} of a file not kept was not deleted: {}",
            err.message()
        );
    }
}

#[cfg(feature = "image")]
fn jpeg_rendition(bytes: &[u8]) -> Result<Vec<u8>, LibError> {
    let rendition = super::images::jpeg_rendition(bytes, super::images::RENDITION_MAX_SIDE)?;
    tracing::debug!(
        "A chat file's JPEG rendition: {}x{}, {} bytes",
        rendition.width,
        rendition.height,
        rendition.jpeg.len()
    );
    Ok(rendition.jpeg)
}

#[cfg(not(feature = "image"))]
fn jpeg_rendition(_bytes: &[u8]) -> Result<Vec<u8>, LibError> {
    Err(LibError::new(
        "no image decoder is built into this server (the image feature)",
    ))
}

/// `make#AttachmentRendition` (internal): the rendition of chat file `chatAttachmentId` when it is a HEIC or HEIF of a
/// room that is not encrypted and has none yet, recorded on its row. Out: renditionLocation, or none. It never fails
/// its caller: what goes wrong is logged and the file stays as it is.
fn make_attachment_rendition(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let id = param_text(parameters, "chatAttachmentId");
    let made = if id.is_empty() {
        None
    } else {
        attachment_rendition(facade, &id).unwrap_or_else(|err| {
            tracing::error!("Chat file {id} gets no JPEG rendition: {}", err.message());
            None
        })
    };
    Ok(BTreeMap::from([(
        "renditionLocation".to_string(),
        made.map_or(Value::Null, Value::string),
    )]))
}

fn attachment_rendition(facade: &EntityFacade, id: &str) -> Result<Option<String>, LibError> {
    // the framework's own derived file of a row its caller just wrote
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let Some(mut row) = facade
        .find(ATTACHMENT)?
        .eq("chatAttachmentId", Value::string(id))
        .one()?
    else {
        return Ok(None);
    };
    let (room, location, file_name) = (
        field_text(&row, "chatRoomId"),
        field_text(&row, "location"),
        field_text(&row, "fileName"),
    );
    if location.is_empty()
        || !field_text(&row, "renditionLocation").is_empty()
        || !wants_rendition(&file_name, &field_text(&row, "contentType"))
    {
        return Ok(None);
    }
    let sealed = facade
        .find("moqui.chat.ChatRoom")?
        .eq("chatRoomId", Value::string(&room))
        .select_field("encrypted")
        .one()?
        .is_some_and(|room| field_text(&room, "encrypted") == "Y");
    if sealed {
        return Ok(None);
    }
    let bytes = ExecutionContext::with_current(|ctx| ctx.factory().resource().location_bytes(&location))
        .ok_or_else(|| LibError::new("no execution context is entered"))?
        .map_err(|err| LibError::new(err.message()))?;
    let Some(bytes) = bytes else {
        return Ok(None);
    };
    let uploader = field_text(&row, "uploadedByUserId");
    let left = if uploader.is_empty() {
        None
    } else {
        Some(daily_bytes_left(facade, &uploader)?)
    };
    let Some(made) = make_rendition(&bytes, &room, id, &file_name, left) else {
        return Ok(None);
    };
    row.set("renditionLocation", Value::string(&made.location));
    row.set(
        "renditionSize",
        Value::I64(i64::try_from(made.size).unwrap_or(i64::MAX)),
    );
    if let Err(err) = row.update(facade) {
        remove_rendition(&made.location);
        return Err(err);
    }
    Ok(Some(made.location))
}

/// What `user` may still upload to chat today: `chat@attachment-daily-bytes` less the bytes of the files and
/// renditions, posters and variants (`mediaSize`, moqui-host's chat media) of theirs uploaded in the last day, as
/// `upload#Attachment` counts them (SEC-COM-03).
pub fn daily_bytes_left(facade: &EntityFacade, user: &str) -> Result<u64, LibError> {
    let daily = crate::context::conf_env::setting("chat@attachment-daily-bytes")
        .trim()
        .parse::<u64>()
        .ok()
        .filter(|daily| *daily > 0)
        .unwrap_or(DEFAULT_DAILY_BYTES);
    let rows = facade
        .find(ATTACHMENT)?
        .eq("uploadedByUserId", Value::string(user))
        .condition(Condition::greater_equal(
            "uploadedDate",
            stamp_value(now_millis() - 86_400_000),
        ))
        .select_field("fileSize")
        .select_field("renditionSize")
        .select_field("mediaSize")
        .list()?;
    let used: u64 = rows
        .values()
        .iter()
        .flat_map(|row| {
            [
                field_text(row, "fileSize"),
                field_text(row, "renditionSize"),
                field_text(row, "mediaSize"),
            ]
        })
        .filter_map(|size| size.parse::<u64>().ok())
        .sum();
    Ok(daily.saturating_sub(used))
}
