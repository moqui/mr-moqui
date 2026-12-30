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

//! What a photo says of itself, and a copy of it that says nothing: `org.moqui.media.MediaServices` `read#ImageInfo` and
//! `copy#ImageWithoutMetadata` (their contract is in MediaServices.xml).
//!
//! - [`parts`] finds the blocks of metadata in the file without reading them, and [`away`] has a process of its own read
//!   them ([`details`]: [`tiff`] for EXIF, [`xmp`], [`iptc`], and [`heic`] for a HEIC's container).
//! - [`strip`] makes the copy, and reads it again before it gives it out.
//! - **Access** is as the other services of MediaServices have it: a file by its drive and path is asked of
//!   `FileServices.get#DriveAccess` at view level, and one the caller cannot view is "File not found"; a location is taken
//!   only from a caller with authorization disabled, which has checked its own access.
//! - **Refusals** of the request are errors with a `reasonCode`; a file that cannot be read or copied answers its
//!   `reasonCode` and `message` with no error, so a scan of many goes on.

mod away;
mod details;
#[cfg(feature = "heic")]
mod heic;
#[cfg(not(feature = "heic"))]
#[path = "heic_off.rs"]
mod heic;
mod iptc;
mod parts;
mod strip;
mod tiff;
mod when;
mod xmp;

use std::collections::BTreeMap;
use std::sync::Arc;

use jiff::civil::{Date, DateTime};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::{to_plain_string, Value};

use super::util::param_text;
use crate::context::ExecutionContext;
use crate::entity::EntityFacade;
use crate::resource::source::ByteSource;
use details::Details;

pub(crate) use away::{work_apart, APART};
#[cfg(feature = "image")]
pub(in crate::service) use parts::is_heif;

pub(in crate::service) type Parameters = BTreeMap<String, Value>;
pub(in crate::service) type Out = Result<BTreeMap<String, Value>, LibError>;

pub(in crate::service) fn register(
    map: &mut BTreeMap<&'static str, crate::service::rust_services::RustServiceFn>,
) -> Result<(), String> {
    rust_service!(map, read_image_info)?;
    rust_service!(map, copy_image_without_metadata)?;
    Ok(())
}

/// Why a photo is not read or copied.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Fault {
    /// No photo of a kind that is read.
    Unsupported,
    /// Of a kind that this build does not read.
    NotAvailable,
    BadInput,
    TooLarge,
    /// The server could not: why, for the log.
    Failed(String),
}

impl Fault {
    fn code(&self) -> &'static str {
        match self {
            Self::Unsupported => "unsupported",
            Self::NotAvailable => "notAvailable",
            Self::BadInput => "badInput",
            Self::TooLarge => "refused",
            Self::Failed(_) => "failed",
        }
    }

    fn of_code(code: &str) -> Self {
        [Self::Unsupported, Self::NotAvailable, Self::BadInput, Self::TooLarge]
            .into_iter()
            .find(|fault| fault.code() == code)
            .unwrap_or_else(|| Self::Failed("the photo's reader gave no reason".to_string()))
    }

    fn message(&self) -> &'static str {
        match self {
            Self::Unsupported => "The file is not a photo of a kind that is read here",
            Self::NotAvailable => "Photos of this kind are not read by this server",
            Self::BadInput => "The photo is damaged and cannot be read",
            Self::TooLarge => "The photo is too large",
            Self::Failed(_) => "The photo could not be read",
        }
    }

    /// The service's answer: no error, as another file may go well.
    fn answer(&self) -> Out {
        if let Self::Failed(why) = self {
            tracing::warn!("A photo was not read: {why}");
        }
        Ok(values([
            ("reasonCode", Some(Value::string(self.code()))),
            ("message", Some(Value::string(self.message()))),
        ]))
    }
}

impl From<LibError> for Fault {
    fn from(err: LibError) -> Self {
        Self::Failed(format!("the photo could not be read: {}", err.message()))
    }
}

pub(in crate::service) fn values<const N: usize>(named: [(&str, Option<Value>); N]) -> BTreeMap<String, Value> {
    named
        .into_iter()
        .filter_map(|(name, value)| Some((name.to_string(), value?)))
        .collect()
}

/// A text of a file: UTF-8, else Latin-1, as older programs write.
fn text_of(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_string(),
        Err(_) => bytes.iter().map(|byte| char::from(*byte)).collect(),
    }
}

/// A text with no blanks around it and no control character but a new line in it, of `most` characters at most; none when
/// nothing is left.
fn limited(text: &str, most: usize) -> Option<String> {
    let kept: String = text
        .trim()
        .chars()
        .filter(|c| *c == '\n' || !c.is_control())
        .take(most)
        .collect();
    (!kept.trim().is_empty()).then_some(kept)
}

/// A refusal of the request: an error, and its reason code.
pub(in crate::service) fn refuse(reason_code: &str, message: &str) -> Out {
    ExecutionContext::with_current(|ec| ec.message().add_error(message.to_string()));
    Ok(values([("reasonCode", Some(Value::string(reason_code)))]))
}

pub(in crate::service) fn authz_disabled() -> bool {
    ExecutionContext::with_current(ExecutionContext::authz_disabled).unwrap_or(false)
}

/// The location of the file the request names, its access checked, with `#` and the version when it names one; else the
/// refusal. As moqui-host's `media/services.rs` `source`, which is over this crate.
pub(in crate::service) fn location(parameters: &Parameters) -> Result<String, Out> {
    let [location, drive_id, path, version] =
        ["location", "driveId", "path", "versionName"].map(|name| param_text(parameters, name).trim().to_string());
    let of_version = |location: String| match version.as_str() {
        "" => location,
        version => format!("{location}#{version}"),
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
        return Ok(of_version(location));
    }
    if drive_id.is_empty() || path.is_empty() {
        return Err(refuse("badRequest", "Name the drive and path of a file"));
    }
    let not_found = || refuse("notFound", "File not found");
    let clean: Vec<&str> = path
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    if clean.is_empty() || clean.contains(&"..") {
        return Err(not_found());
    }
    let path = clean.join("/");
    let access = super::call::sync_with_owned(
        "org.moqui.resource.FileServices.get#DriveAccess",
        BTreeMap::from([
            ("driveId".to_string(), Value::string(&drive_id)),
            ("path".to_string(), Value::string(&path)),
        ]),
        &super::call::CallOptions::default(),
    );
    let access = access.map_err(|err| {
        tracing::debug!("The drive access of {drive_id} was not read: {err}");
        not_found()
    })?;
    let level = access.get("level").map(to_plain_string).unwrap_or_default();
    let root = match access.get("drive") {
        Some(Value::Map(drive)) if level.parse::<f64>().is_ok_and(|level| level >= 1.0) => {
            drive.get("rootLocation").map(to_plain_string).unwrap_or_default()
        }
        _ => String::new(),
    };
    if root.is_empty() {
        return Err(not_found());
    }
    Ok(of_version(format!("{}/{path}", root.trim_end_matches('/'))))
}

/// The file at `location`, to be read a part at a time.
pub(in crate::service) fn open(location: &str) -> Result<Arc<dyn ByteSource>, Out> {
    let opened = ExecutionContext::with_current(|ctx| ctx.factory().resource().open(location))
        .ok_or_else(|| Err(LibError::new("no execution context is entered")))?;
    match opened {
        Ok(Some(opened)) => Ok(opened.source),
        Ok(None) => Err(refuse("notFound", "File not found")),
        Err(err) => Err(Fault::Failed(format!("{location}: {}", err.message())).answer()),
    }
}

/// What `content` says of itself.
fn details_of(content: &dyn ByteSource) -> Result<(parts::Kind, Details), Fault> {
    let head = content
        .read_at(0, 512)
        .map_err(|err| Fault::Failed(err.message().to_string()))?;
    let read = || {
        let parts = parts::of(content)?;
        Ok((parts.kind, away::details(parts)?))
    };
    // a HEIC is held whole, as one that is decoded is
    match parts::Kind::of(&head) {
        Some(parts::Kind::Heic) => super::in_image_slot(read),
        _ => read(),
    }
}

/// `read#ImageInfo`: what a photo's metadata says of it.
fn read_image_info(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    let content = match location(parameters).and_then(|location| open(&location)) {
        Ok(content) => content,
        Err(refused) => return refused,
    };
    match details_of(&*content) {
        Ok((kind, details)) => Ok(answer(kind, details)),
        Err(fault) => fault.answer(),
    }
}

fn answer(kind: parts::Kind, details: Details) -> BTreeMap<String, Value> {
    let number = |number: Option<f64>| number.filter(|number| number.is_finite()).map(Value::F64);
    let whole = |number: Option<u32>| number.and_then(|number| i32::try_from(number).ok()).map(Value::I32);
    let text = |text: Option<String>| text.map(Value::String);
    let said = |found: Option<details::Found<String>>| match found {
        Some(found) => (Some(Value::String(found.value)), Some(Value::String(found.source))),
        None => (None, None),
    };
    let (title, title_source) = said(details.title);
    let (caption, caption_source) = said(details.caption);
    let taken = details.taken.as_ref();
    let local = taken.and_then(|taken| taken.value.local.clone());
    let zone = taken.and_then(|taken| taken.value.zone.clone());
    // the instant, only where the zone is known
    let instant = local.as_deref().zip(zone.as_deref()).and_then(|(local, zone)| {
        let local: DateTime = local.parse().ok()?;
        when::offset_of(zone)?.to_timestamp(local).ok()
    });
    // as text: a script has a date as an instant, which would be another day in another zone
    let day = taken.and_then(|taken| taken.value.day.parse::<Date>().ok());
    let position = details.position.as_ref().map(|position| position.value);
    values([
        ("contentType", Some(Value::string(kind.content_type()))),
        ("width", whole(details.sides.map(|(width, _)| width))),
        ("height", whole(details.sides.map(|(_, height)| height))),
        ("orientation", Some(Value::I32(details.orientation.into()))),
        ("takenDay", day.map(|day| Value::String(day.to_string()))),
        ("takenLocal", text(local)),
        ("takenZone", text(zone)),
        ("takenDate", instant.map(Value::Timestamp)),
        ("takenSource", taken.map(|taken| Value::string(&taken.source))),
        ("latitude", number(position.map(|position| position.latitude))),
        ("longitude", number(position.map(|position| position.longitude))),
        ("altitude", number(position.and_then(|position| position.altitude))),
        (
            "positionSource",
            details
                .position
                .as_ref()
                .map(|position| Value::string(&position.source)),
        ),
        ("cameraMake", text(details.make)),
        ("cameraModel", text(details.model)),
        ("lens", text(details.lens)),
        ("exposureSeconds", number(details.exposure_seconds)),
        ("aperture", number(details.aperture)),
        ("iso", whole(details.iso)),
        ("focalLength", number(details.focal_length)),
        ("focalLength35", whole(details.focal_length_35)),
        ("flash", details.flash.map(Value::Bool)),
        (
            "rating",
            details.rating.as_ref().map(|rating| Value::I32(rating.value.into())),
        ),
        (
            "ratingSource",
            details.rating.map(|rating| Value::String(rating.source)),
        ),
        (
            "keywordList",
            Some(Value::List(details.keywords.as_ref().map_or_else(Vec::new, |words| {
                words.value.iter().map(Value::string).collect()
            }))),
        ),
        (
            "keywordSource",
            details.keywords.map(|words| Value::String(words.source)),
        ),
        ("title", title),
        ("titleSource", title_source),
        ("caption", caption),
        ("captionSource", caption_source),
    ])
}

/// `copy#ImageWithoutMetadata`: the photo written to `outputLocation` with nothing but its picture.
fn copy_image_without_metadata(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    let output = param_text(parameters, "outputLocation").trim().to_string();
    if output.is_empty() {
        return refuse("badRequest", "Name the location of the copy");
    }
    if !authz_disabled() {
        return refuse(
            "notAllowed",
            "The copy's location is taken only from a caller that checked where it may go (authorization disabled)",
        );
    }
    let from = match location(parameters) {
        Ok(from) => from,
        Err(refused) => return refused,
    };
    if from.split('#').next() == output.split('#').next() {
        return refuse("badRequest", "The copy cannot take the place of the photo");
    }
    let content = match open(&from) {
        Ok(content) => content,
        Err(refused) => return refused,
    };
    let copy = match strip::copy(&content) {
        Ok(copy) => copy,
        Err(fault) => return fault.answer(),
    };
    let written = ExecutionContext::with_current(|ctx| ctx.factory().resource().write_bytes(&output, &copy.bytes))
        .ok_or_else(|| LibError::new("no execution context is entered"))?;
    if let Err(err) = written {
        return Fault::Failed(format!("its copy was not written to {output}: {}", err.message())).answer();
    }
    let size = i64::try_from(copy.bytes.len()).unwrap_or(i64::MAX);
    let side = |side: u32| i32::try_from(side).ok().map(Value::I32);
    Ok(values([
        ("outputLocation", Some(Value::String(output))),
        ("contentType", Some(Value::string(copy.content_type))),
        ("bytes", Some(Value::I64(size))),
        ("width", side(copy.sides.0)),
        ("height", side(copy.sides.1)),
        ("redrawn", Some(Value::Bool(copy.redrawn))),
    ]))
}

#[cfg(test)]
mod tests;
