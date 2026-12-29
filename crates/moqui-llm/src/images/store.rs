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
//! The images of the conversations, stored: a new `AgentArtifact` of kind `image` ([`store`]), or beside an attached
//! file ([`store_beside`]). Each is bound to its conversation and run, so it goes with them
//! ([`crate::retention`]).
//!
//! An image is stored once, at [`STORED_SIDE`], and a smaller one for a model that takes less is made the first time it
//! is sent and stored beside it, as the part whose number is its long side ([`rendition`]). So a conversation may
//! change models, and every call sends the same bytes, on every node and after an upgrade whose encoder differs: other bytes
//! would lose the provider's cache and refuse the reasoning bound to them.

use moqui_core::context::ResourceFacade;
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_core::service::model_image::{self, ModelImage, RenderError};
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use moqui_ml_api::making::{self, Mark};
use serde_json::{json, Value as Json};

use super::{ImageRef, ToolImage, MAX_RESULT_IMAGES, STORED_SIDE};
use crate::run::{in_tx, now_millis, quietly, stamp};
use crate::text_of;

const ARTIFACT: &str = "moqui.agent.AgentArtifact";
const ARTIFACT_PART: &str = "moqui.agent.AgentArtifactPart";
/// The longest name kept.
const NAME_CHARS: usize = 200;

/// Whose a new image is, and what it goes with.
#[derive(Clone, Copy, Debug, Default)]
pub struct Place<'a> {
    pub user_id: &'a str,
    pub conversation_id: Option<&'a str>,
    pub run_id: Option<&'a str>,
}

/// Store the image in `bytes` (an upload, a screenshot) as an artifact of its own: upright, its long side at most
/// [`STORED_SIDE`], with no metadata.
///
/// # Errors
///
/// Returns an error when the bytes are no image the server reads (or it has no image decoder), or nothing could be
/// written.
pub fn store(
    resources: &ResourceFacade,
    facade: &EntityFacade,
    place: &Place<'_>,
    name: &str,
    bytes: &[u8],
) -> Result<ImageRef, Error> {
    // decoded before the transaction: it may wait for an image slot
    store_made(
        resources,
        facade,
        place,
        name,
        &model_image::render(bytes, STORED_SIDE)?,
    )
}

/// [`store`] of a picture a chat room's file holds, which goes when that file does (`AgentArtifact.chatAttachmentId`,
/// ChatServices remove#AttachmentFile).
///
/// # Errors
///
/// As [`store`].
pub fn store_of_chat(
    resources: &ResourceFacade,
    facade: &EntityFacade,
    place: &Place<'_>,
    chat_attachment_id: &str,
    name: &str,
    bytes: &[u8],
) -> Result<ImageRef, Error> {
    let image = model_image::render(bytes, STORED_SIDE)?;
    quietly(|| {
        in_tx(facade, || {
            // the file's row is held till this commits, as its removal holds it: a copy is either seen by the removal, or
            // not made of a file that went meanwhile
            facade
                .find("moqui.chat.ChatAttachment")?
                .eq("chatAttachmentId", Value::string(chat_attachment_id))
                .for_update(true)
                .disable_authz()
                .one()?
                .ok_or_else(|| Error::new("the chat file was removed meanwhile"))?;
            let stored = store_made(resources, facade, place, name, &image)?;
            facade
                .find(ARTIFACT)?
                .eq("agentArtifactId", Value::string(&stored.artifact_id))
                .disable_authz()
                .update_all([("chatAttachmentId".to_string(), Value::string(chat_attachment_id))])?;
            Ok(stored)
        })
    })
}

/// Delete the images of the artifacts `artifact_ids` with their files: what was stored for a message or an answer that
/// was not taken. One that fails is logged.
pub fn forget(resources: &ResourceFacade, facade: &EntityFacade, artifact_ids: &[&str]) {
    for id in artifact_ids {
        let files = quietly(|| {
            in_tx(facade, || -> Result<Vec<String>, Error> {
                let parts = facade
                    .find(ARTIFACT_PART)?
                    .eq("agentArtifactId", Value::string(*id))
                    .disable_authz();
                let files = parts.clone().list()?;
                let files = files.iter().filter_map(|part| text_of(part, "fileLocation")).collect();
                parts.delete_all()?;
                facade
                    .find(ARTIFACT)?
                    .eq("agentArtifactId", Value::string(*id))
                    .disable_authz()
                    .delete_all()?;
                Ok(files)
            })
        });
        match files {
            Ok(files) => crate::retention::remove_files(Some(resources), files),
            Err(error) => tracing::error!("the image {id}, of no use now, was not deleted: {error}"),
        }
    }
}

fn store_made(
    resources: &ResourceFacade,
    facade: &EntityFacade,
    place: &Place<'_>,
    name: &str,
    image: &ModelImage,
) -> Result<ImageRef, Error> {
    let name = clean(name);
    quietly(|| {
        in_tx(facade, || {
            let now = now_millis();
            let mut row = facade.make_value(ARTIFACT)?;
            row.set_sequenced_id_primary(facade)?;
            let artifact_id = text_of(&row, "agentArtifactId").unwrap_or_default();
            row.set("artifactKind", Value::string("image"));
            row.set("artifactName", Value::string(&name));
            if let Some(id) = place.conversation_id {
                row.set("conversationId", Value::string(id));
            }
            if let Some(id) = place.run_id {
                row.set("agentRunId", Value::string(id));
            }
            row.set("versionNum", Value::I64(1));
            row.set("createdDate", stamp(now));
            row.set("lastUpdatedDate", stamp(now));
            row.create(facade)?;
            write_part(
                resources,
                facade,
                &artifact_id,
                1,
                STORED_SIDE,
                place.user_id,
                &name,
                image,
            )
        })
    })
}

/// Store the image of an attached file beside it, as a part of its artifact `artifact_id`; the one stored before when
/// there is one.
///
/// # Errors
///
/// As [`store`].
pub fn store_beside(
    resources: &ResourceFacade,
    facade: &EntityFacade,
    artifact_id: &str,
    user_id: &str,
    name: &str,
    bytes: &[u8],
) -> Result<ImageRef, Error> {
    if let Some((image, _)) = part(facade, artifact_id, i64::from(STORED_SIDE))? {
        return Ok(image);
    }
    let image = model_image::render(bytes, STORED_SIDE)?;
    let (name, seq) = (clean(name), i64::from(STORED_SIDE));
    quietly(|| {
        in_tx(facade, || {
            write_part(resources, facade, artifact_id, seq, STORED_SIDE, user_id, &name, &image)
        })
    })
}

/// A copy of the stored `image` for `place`, an artifact of its own: what one conversation has goes with it, and is read
/// from no other.
///
/// # Errors
///
/// Returns an error when its file cannot be read, or the copy not written.
pub fn copy(
    resources: &ResourceFacade,
    facade: &EntityFacade,
    place: &Place<'_>,
    image: &ImageRef,
) -> Result<ImageRef, Error> {
    check_upload(facade, image).map_err(|error| match error {
        Unread::Passing(error) | Unread::Lasting(error) => error,
    })?;
    let (bytes, _) = read(resources, facade, image).map_err(|error| match error {
        Unread::Passing(error) | Unread::Lasting(error) => error,
    })?;
    let media_type = if image.media_type == "image/png" {
        "image/png"
    } else {
        "image/jpeg"
    };
    let made = ModelImage {
        media_type,
        width: image.width,
        height: image.height,
        bytes,
    };
    store_made(resources, facade, place, &image.name, &made)
}

/// The image [`store_beside`] put beside the attached file `artifact_id`, when it did.
///
/// # Errors
///
/// Returns an error when the rows cannot be read.
pub fn beside(facade: &EntityFacade, artifact_id: &str) -> Result<Option<ImageRef>, Error> {
    Ok(part(facade, artifact_id, i64::from(STORED_SIDE))?.map(|(image, _)| image))
}

/// The images of a tool's result, stored, at most [`MAX_RESULT_IMAGES`]; and the lines that say which were not kept and
/// why. A stored one must be of the same user and conversation. One that fails is logged, and the others are kept.
pub fn keep(
    resources: &ResourceFacade,
    facade: &EntityFacade,
    place: &Place<'_>,
    images: Vec<ToolImage>,
) -> (Vec<ImageRef>, String) {
    let mut kept = Vec::new();
    let mut notes = String::new();
    // the reason the model and the user read: of the image itself, never the text of a failed write
    let failed = |name: &str, error: &dyn std::fmt::Display, why: String| {
        tracing::error!("the image {name} of a tool result was not kept: {error}");
        why
    };
    let unstored = || "it could not be stored".to_string();
    for image in images {
        if kept.len() >= MAX_RESULT_IMAGES {
            let (ToolImage::Stored(ImageRef { name, .. })
            | ToolImage::Taken { name, .. }
            | ToolImage::Made { name, .. }) = image;
            let name = clean(&name);
            notes.push_str(&format!(
                "\n[image {name}: not kept, a result keeps at most {MAX_RESULT_IMAGES} images]"
            ));
            continue;
        }
        let (name, stored) = match image {
            ToolImage::Stored(image) => {
                let stored = match owned(facade, place, &image.artifact_id, image.part_seq) {
                    Ok(Some(found)) => Ok(found),
                    Ok(None) => Err("it is not of this conversation".to_string()),
                    Err(error) => Err(failed(&image.name, &error, unstored())),
                };
                (image.name, stored)
            }
            ToolImage::Taken { name, bytes } => {
                let stored = match model_image::render(&bytes, STORED_SIDE) {
                    Ok(made) => store_made(resources, facade, place, &name, &made)
                        .map_err(|error| failed(&name, &error, unstored())),
                    Err(error) => Err(failed(&name, &error, error.to_string())),
                };
                (name, stored)
            }
            ToolImage::Made {
                name,
                bytes,
                model,
                seed,
            } => {
                let stored = match made_by(&bytes, &Mark { model: &model, seed }) {
                    Ok(made) => store_made(resources, facade, place, &name, &made)
                        .map_err(|error| failed(&name, &error, unstored())),
                    Err(error) => Err(failed(&name, &error, error.to_string())),
                };
                (name, stored)
            }
        };
        let why = match stored {
            Ok(image) => {
                kept.push(image);
                continue;
            }
            Err(why) => why,
        };
        notes.push_str(&format!("\n[image {}: not kept, {why}]", clean(&name)));
    }
    (kept, notes)
}

/// The image a model made, as one is stored, saying so again: what [`model_image::render`] gives has no metadata.
fn made_by(bytes: &[u8], mark: &Mark<'_>) -> Result<ModelImage, RenderError> {
    let mut image = model_image::render(bytes, STORED_SIDE)?;
    let marked = if image.media_type == "image/png" {
        let pixels = model_image::pixels(&image.bytes)?;
        making::png(&pixels.rgb, pixels.width, pixels.height, mark).ok()
    } else {
        making::mark_jpeg(&image.bytes, mark)
    };
    image.bytes =
        marked.ok_or_else(|| RenderError::Refused("it could not be marked as made by a model".to_string()))?;
    Ok(image)
}

/// A name as kept: one line, at most [`NAME_CHARS`], with none of the brackets of the line that names it.
fn clean(name: &str) -> String {
    let name: String = crate::prompt::one_line(name, NAME_CHARS)
        .chars()
        .map(|ch| match ch {
            '[' => '(',
            ']' => ')',
            ch => ch,
        })
        .collect();
    if name.is_empty() {
        "image".to_string()
    } else {
        name
    }
}

/// Write `image` as part `part_seq` of the artifact, its long side limited to `side`. Its data has what an attached
/// file's part has, so a client reads it the same way.
#[allow(clippy::too_many_arguments)]
fn write_part(
    resources: &ResourceFacade,
    facade: &EntityFacade,
    artifact_id: &str,
    part_seq: i64,
    side: u32,
    user_id: &str,
    name: &str,
    image: &ModelImage,
) -> Result<ImageRef, Error> {
    let suffix = if image.media_type == "image/png" { "png" } else { "jpg" };
    let location = format!(
        "{}/{user_id}/{artifact_id}/image/{side}.{suffix}",
        crate::assist::files::root()
    );
    let reference = ImageRef {
        artifact_id: artifact_id.to_string(),
        part_seq,
        name: name.to_string(),
        media_type: image.media_type.to_string(),
        width: image.width,
        height: image.height,
        size: image.bytes.len() as u64,
        sha256: moqui_core::resource::blob::blob_id(&image.bytes),
        gone: None,
    };
    resources.write_bytes(&location, &image.bytes)?;
    let data = json!({
        "attachmentId": artifact_id,
        "ref": reference.reference(),
        "fileName": name,
        "mediaType": reference.media_type,
        "size": reference.size,
        "readable": false,
        "location": location,
        "userId": user_id,
        "sha256": reference.sha256,
        "width": reference.width,
        "height": reference.height,
    });
    let mut row = facade.make_value(ARTIFACT_PART)?;
    row.set("agentArtifactId", Value::string(artifact_id));
    row.set("partSeq", Value::I64(part_seq));
    row.set("partKindEnumId", Value::string("AgpkFile"));
    row.set("dataJson", Value::string(data.to_string()));
    row.set("mediaType", Value::string(&reference.media_type));
    row.set("fileName", Value::string(name));
    row.set("fileLocation", Value::string(&location));
    row.create(facade)?;
    Ok(reference)
}

/// The image of part `part_seq` of the artifact, and its data; `None` when there is no such part or it is no image.
fn part(facade: &EntityFacade, artifact_id: &str, part_seq: i64) -> Result<Option<(ImageRef, Json)>, Error> {
    let row = quietly(|| {
        facade
            .find(ARTIFACT_PART)?
            .eq("agentArtifactId", Value::string(artifact_id))
            .eq("partSeq", Value::I64(part_seq))
            .disable_authz()
            .one()
    })?;
    Ok(row.and_then(|row| read_part(&row, artifact_id, part_seq)))
}

fn read_part(row: &EntityValue, artifact_id: &str, part_seq: i64) -> Option<(ImageRef, Json)> {
    let data: Json = serde_json::from_str(&text_of(row, "dataJson")?).ok()?;
    let text = |key: &str| data.get(key).and_then(Json::as_str).map(str::to_string);
    let side = |key: &str| {
        data.get(key)
            .and_then(Json::as_u64)
            .and_then(|side| u32::try_from(side).ok())
    };
    let image = ImageRef {
        artifact_id: artifact_id.to_string(),
        part_seq,
        name: text("fileName")?,
        media_type: text("mediaType")?,
        width: side("width")?,
        height: side("height")?,
        size: data.get("size").and_then(Json::as_u64)?,
        sha256: text("sha256")?,
        gone: None,
    };
    Some((image, data))
}

/// The image `name` (`F12`) of the conversation `conversation_id` that belongs to `user_id`: the way in for a name given
/// from outside, a model's or a client's. `None` when there is no such image, or it is another's.
///
/// # Errors
///
/// Returns an error when the rows cannot be read.
pub fn of_conversation(
    facade: &EntityFacade,
    user_id: &str,
    conversation_id: &str,
    name: &str,
) -> Result<Option<ImageRef>, Error> {
    let name = name.trim();
    let id = name.strip_prefix(['F', 'f']).unwrap_or(name);
    let place = Place {
        user_id,
        conversation_id: Some(conversation_id),
        run_id: None,
    };
    // an attached file's own part is first, and its image beside it
    for part_seq in [i64::from(STORED_SIDE), 1] {
        if let Some(image) = owned(facade, &place, id, part_seq)? {
            return Ok(Some(image));
        }
    }
    Ok(None)
}

/// The image of part `part_seq` of the artifact, when it is `place`'s: the same user's, and the same conversation's
/// (or with none, the same run's).
fn owned(
    facade: &EntityFacade,
    place: &Place<'_>,
    artifact_id: &str,
    part_seq: i64,
) -> Result<Option<ImageRef>, Error> {
    let row = quietly(|| {
        facade
            .find(ARTIFACT)?
            .eq("agentArtifactId", Value::string(artifact_id))
            .disable_authz()
            .one()
    })?;
    let (field, id) = match place.conversation_id {
        Some(id) => ("conversationId", Some(id)),
        None => ("agentRunId", place.run_id),
    };
    let bound = row.as_ref().and_then(|row| text_of(row, field));
    if id.is_none() || bound.as_deref() != id {
        return Ok(None);
    }
    match row.and_then(|row| text_of(&row, "artifactKind")).as_deref() {
        Some("image") => {}
        Some("file") => {
            let Some(conversation) = place.conversation_id else {
                return Ok(None);
            };
            if quietly(|| crate::assist::files::sent_upload(facade, place.user_id, conversation, artifact_id))?
                .is_none()
            {
                return Ok(None);
            }
        }
        _ => return Ok(None),
    }
    let image = part(facade, artifact_id, part_seq)?;
    Ok(image
        .filter(|(_, data)| data.get("userId").and_then(Json::as_str) == Some(place.user_id))
        .map(|(image, _)| image))
}

/// Why a stored image was not read.
#[derive(Debug)]
pub enum Unread {
    /// For now (the database did not answer, every image slot is busy): the call fails and may be tried again.
    Passing(Error),
    /// For good (its file is missing or changed, or cannot be scaled).
    Lasting(Error),
}

impl Unread {
    fn lasting(why: String) -> Self {
        Unread::Lasting(Error::new(why))
    }
}

impl From<Error> for Unread {
    fn from(error: Error) -> Self {
        Unread::Passing(error)
    }
}

/// The images (by artifact) whose next read fails for now, for the tests.
#[cfg(test)]
pub(crate) static FAIL_ONCE: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// The bytes of a stored image and its part's data, checked against its hash.
fn read(resources: &ResourceFacade, facade: &EntityFacade, image: &ImageRef) -> Result<(Vec<u8>, Json), Unread> {
    #[cfg(test)]
    {
        let mut failing = moqui_lib::sync::lock(&FAIL_ONCE);
        if let Some(at) = failing.iter().position(|id| *id == image.artifact_id) {
            failing.remove(at);
            return Err(Error::new("a read that fails once").into());
        }
    }
    let named = || format!("{} ({})", image.reference(), image.name);
    let (_, data) = part(facade, &image.artifact_id, image.part_seq)?
        .ok_or_else(|| Unread::lasting(format!("the image {} is not stored", named())))?;
    let location = data.get("location").and_then(Json::as_str).unwrap_or_default();
    let bytes = quietly(|| resources.location_bytes(location))
        .map_err(Error::from)?
        .ok_or_else(|| Unread::lasting(format!("the file of the image {} is missing", named())))?;
    if moqui_core::resource::blob::blob_id(&bytes) != image.sha256 {
        return Err(Unread::lasting(format!(
            "the file of the image {} was changed",
            named()
        )));
    }
    Ok((bytes, data))
}

/// Only store_beside puts a model image in the upload's STORED_SIDE part.
/// Independent chat pictures, screenshots and generated images use part 1.
fn check_upload(facade: &EntityFacade, image: &ImageRef) -> Result<(), Unread> {
    if image.part_seq == i64::from(STORED_SIDE) && !crate::assist::files::permits_rendition(facade, &image.artifact_id)?
    {
        return Err(Unread::lasting(
            "the image attachment is no longer permitted".to_string(),
        ));
    }
    Ok(())
}

/// `image` with its long side at most `side`, as its media type and bytes: itself when it fits, else the one stored for
/// that side, made and stored the first time. Nothing else is ever sent in its place: other bytes would not be what the
/// model was sent before ([`super::steady`]).
///
/// # Errors
///
/// Returns why it was not read or made, for now or for good.
pub fn rendition(
    resources: &ResourceFacade,
    facade: &EntityFacade,
    image: &ImageRef,
    side: u32,
) -> Result<(String, Vec<u8>), Unread> {
    check_upload(facade, image)?;
    if image.width.max(image.height) <= side {
        let (bytes, _) = read(resources, facade, image)?;
        return Ok((image.media_type.clone(), bytes));
    }
    let made_before = || -> Result<Option<(String, Vec<u8>)>, Unread> {
        let Some((scaled, _)) = part(facade, &image.artifact_id, i64::from(side))? else {
            return Ok(None);
        };
        let (bytes, _) = read(resources, facade, &scaled)?;
        Ok(Some((scaled.media_type, bytes)))
    };
    if let Some(made) = made_before()? {
        return Ok(made);
    }
    let (bytes, data) = read(resources, facade, image)?;
    let scaled = model_image::render(&bytes, side).map_err(|error| match error {
        RenderError::Busy(why) => Unread::Passing(Error::new(why)),
        RenderError::Refused(why) => Unread::lasting(format!("{} cannot be scaled: {why}", image.reference())),
    })?;
    // a read tool's own model call writes nothing
    if !moqui_core::entity::fence::active() {
        let user_id = data.get("userId").and_then(Json::as_str).unwrap_or_default();
        let stored = quietly(|| {
            in_tx(facade, || {
                let (id, seq) = (&image.artifact_id, i64::from(side));
                write_part(resources, facade, id, seq, side, user_id, &image.name, &scaled)
            })
        });
        if let Err(error) = stored {
            // another call stored it first: both send the stored one
            return made_before()?.ok_or(Unread::Passing(error));
        }
    }
    Ok((scaled.media_type.to_string(), scaled.bytes))
}
