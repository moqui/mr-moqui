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

//! A copy of a photo with no metadata: not where or when it was taken, with what or by whom, and no preview of what it was
//! before it was cut. A jpeg, png or webp keeps its picture bit for bit, by the remover of what arrives
//! ([`crate::resource::arrival`]), with its color profile and the way up it is. A HEIC and a tiff are drawn again as a jpeg,
//! upright and with their color profile: heifer can take the metadata off a HEIC's picture, but leaves its previews, its
//! depth and gain maps with metadata of their own, and a film beside it, any of which may say what the copy must not.
//!
//! What was made is read again, and is no copy when it says anything: a caller never gets the photo as it was in its place.

use std::sync::Arc;

use super::parts::{self, Kind};
use super::{details_of, Fault};
use crate::resource::arrival::{Rules, MAX_IMAGE};
use crate::resource::malware::Refusal;
use crate::resource::source::{ByteSource, MemorySource};

pub(super) struct Copy {
    pub(super) bytes: Vec<u8>,
    pub(super) content_type: &'static str,
    /// As shown.
    pub(super) sides: (u32, u32),
    /// Whether it was drawn again as a jpeg.
    pub(super) redrawn: bool,
}

pub(super) fn copy(content: &Arc<dyn ByteSource>) -> Result<Copy, Fault> {
    let (kind, details) = details_of(&**content)?;
    let redrawn = matches!(kind, Kind::Tiff | Kind::Heic);
    let bytes = if redrawn {
        // a raw file's size is not known, and what is drawn of it would be its preview
        let sides = details.sides.ok_or(Fault::Unsupported)?;
        drawn(&**content, sides)?
    } else {
        without_metadata(content, kind)?
    };
    let copy: Arc<dyn ByteSource> = Arc::new(MemorySource::new(bytes.clone()));
    if !parts::of(&*copy)?.says_nothing() {
        return Err(Fault::Failed("its copy still has metadata".to_string()));
    }
    let (kind, details) = details_of(&*copy)?;
    Ok(Copy {
        bytes,
        content_type: kind.content_type(),
        sides: details.sides.ok_or(Fault::BadInput)?,
        redrawn,
    })
}

fn without_metadata(content: &Arc<dyn ByteSource>, kind: Kind) -> Result<Vec<u8>, Fault> {
    if kind == Kind::Webp && !cfg!(feature = "image") {
        return Err(Fault::NotAvailable);
    }
    if content.len() > MAX_IMAGE {
        return Err(Fault::TooLarge);
    }
    let rules = Rules {
        refuse_archive_links: false,
        remove_image_metadata: true,
        image_max_pixels: None,
    };
    match rules.check(content) {
        Ok(Some(bytes)) => Ok(bytes),
        // there was nothing to take off
        Ok(None) => parts::whole(&**content),
        Err(Refusal::Unavailable(why)) => Err(Fault::Failed(why)),
        Err(_) => Err(Fault::BadInput),
    }
}

#[cfg(feature = "image")]
fn drawn(content: &dyn ByteSource, (width, height): (u32, u32)) -> Result<Vec<u8>, Fault> {
    use crate::service::images;
    if content.len() > images::MAX_INPUT_BYTES || u64::from(width) * u64::from(height) > images::MAX_INPUT_PIXELS {
        return Err(Fault::TooLarge);
    }
    crate::service::in_image_slot(|| {
        images::photo_jpeg(&parts::whole(content)?).map_err(|err| {
            tracing::debug!("A photo was not drawn again: {}", err.message());
            Fault::BadInput
        })
    })
}

#[cfg(not(feature = "image"))]
fn drawn(_content: &dyn ByteSource, _sides: (u32, u32)) -> Result<Vec<u8>, Fault> {
    Err(Fault::NotAvailable)
}
