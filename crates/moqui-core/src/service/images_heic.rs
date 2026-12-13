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

//! HEIC and HEIF read for the image module (plans/archive/Media.md §2.1), on heifer: the primary image, or the first image of a
//! sequence, decoded to 8-bit RGBA with its alpha, upright and in sRGB. Read only: nothing here writes a HEIC.
//!
//! - The size is read first (`heifer::read_info`: for a single image the smaller of its `ispe` and its coded stream's,
//!   for a grid the grid's declared size, for a sequence its track's) and checked against the module's input limits
//!   before any pixel is decoded (SEC-SCR-85); heifer's own `max_pixels` and `max_memory_bytes` hold the decode to the
//!   same size.
//! - Everything that reads the file's bytes (the size, the decode, the item properties, the metadata and EXIF, and
//!   moxcms on the ICC profile) runs inside `catch_unwind`: a panic in it is an error of this image only.
//! - Threads: a still image's grid tiles decode on at most [`STILL_THREADS`] scoped threads, which end with the call;
//!   a sequence decodes on the caller's thread alone ([`decode_options`]), since heifer's parallel sequence decode
//!   starts detached threads that would outlive the image slot.
//! - heifer applies `clap`, `irot` and `imir`. The EXIF orientation applies only when the image has no `irot` or
//!   `imir`, as Apple's ImageIO does (iOS 11 files); recent iPhone files carry both, and are not turned twice.
//! - The pixels come as coded and go to sRGB through the file's ICC profile with moxcms (Display P3 on an iPhone), not
//!   heifer's `decode_srgb*`, which misrenders Samsung files with no colour box (M0a). With no profile they are taken
//!   as sRGB. The HDR gain map is ignored: the SDR base image is shown.
//! - Memory: a still image is decoded to 8-bit RGBA (4 bytes a pixel), turned to sRGB in place a row block at a time,
//!   and an opaque one packed to RGB in place, so the peak past heifer's own decode is the one canvas (an orientation
//!   that turns it copies it once). A sequence's frame comes at 16 bits (8 bytes a pixel) and is converted to 8 bits,
//!   so its peak is 12 bytes a pixel for that moment.

use std::panic::AssertUnwindSafe;

use ::image::metadata::Orientation;
use ::image::{DynamicImage, RgbImage, RgbaImage};
use heifer_isobmff::boxes::Property;
use moqui_lib::error::Error as LibError;
use moxcms::{ColorProfile, Layout, TransformOptions};

/// The threads a still image's grid tiles decode on: two, so the two image slots take at most four cores.
const STILL_THREADS: usize = 2;
/// The pixels moxcms transforms at a time, so the transform needs a small buffer, not a second canvas.
const ICC_BLOCK_PIXELS: usize = 16 * 1024;

/// The primary image of a HEIC or HEIF in `bytes` (the first image of a sequence when it has none), and its suffix
/// (`heic`, or `heif` for a generic one): refused before any decode when a side is past `max_side` or its pixels past
/// `max_pixels`. A panic anywhere in the reading is this image's error.
pub(super) fn decode(bytes: &[u8], max_side: u32, max_pixels: u64) -> Result<(DynamicImage, &'static str), LibError> {
    std::panic::catch_unwind(AssertUnwindSafe(|| decode_unguarded(bytes, max_side, max_pixels)))
        .unwrap_or_else(|_| Err(LibError::new("Could not read image: the HEIC decoder failed on it")))
}

/// heifer's options for a decode within `max_pixels`. The memory limit is what the largest accepted image needs in
/// heifer's model of a derived image (4 samples, three times over: 12 bytes a pixel at 8 bits, 24 at the 16 bits of a
/// sequence's frame), so the pixel limit is the one that applies, for a still image and a sequence alike. A sequence
/// decodes on one thread, which turns heifer's parallel (detached) decode off; a still image on [`STILL_THREADS`].
fn decode_options(max_pixels: u64, sequence: bool) -> heifer::Options {
    let (bytes_per_pixel, threads) = if sequence { (24, 1) } else { (12, STILL_THREADS) };
    heifer::Options::new()
        .with_max_pixels(max_pixels)
        .with_max_memory_bytes(max_pixels.saturating_mul(bytes_per_pixel))
        .with_max_threads(threads)
}

fn decode_unguarded(bytes: &[u8], max_side: u32, max_pixels: u64) -> Result<(DynamicImage, &'static str), LibError> {
    let info = heifer::read_info(bytes).map_err(read_error)?;
    let (width, height) = (info.width, info.height);
    if width == 0 || height == 0 {
        return Err(LibError::new(format!(
            "Could not read image: its size is {width}x{height}"
        )));
    }
    if width > max_side || height > max_side {
        return Err(LibError::new(format!(
            "Could not read image: {width}x{height} is past {max_side} pixels a side"
        )));
    }
    if u64::from(width) * u64::from(height) > max_pixels {
        return Err(LibError::new(format!(
            "Could not read image: {width}x{height} is more than {max_pixels} pixels"
        )));
    }
    let suffix = match info.kind {
        heifer::FileKind::Heif => "heif",
        _ => "heic",
    };
    let sequence_only = !info.has_primary_image && info.has_sequence;
    let options = decode_options(max_pixels, sequence_only);
    let (width, height, has_alpha, mut rgba) = if sequence_only {
        let frame = heifer::decode_sequence_frame_with_options(bytes, 0, &options).map_err(read_error)?;
        let rgba = frame.to_rgba8();
        (frame.width, frame.height, frame.has_alpha, rgba)
    } else {
        let image = heifer::decode_rgba8(bytes, &options).map_err(read_error)?;
        (image.width, image.height, image.has_alpha, image.data)
    };
    // a file with no still image (a sequence) has no item properties or metadata of its own to read
    let still = (!sequence_only).then(|| heifer::HeifFile::parse(bytes).ok()).flatten();
    let metadata = still
        .as_ref()
        .and_then(|file| heifer::item_metadata(file, file.primary_id).ok());
    if let Some(profile) = metadata.as_ref().and_then(|metadata| metadata.icc_profile.as_deref()) {
        to_srgb(&mut rgba, profile);
    }
    let wrong = || LibError::new("Could not read image: the HEIC decoder gave the wrong number of samples");
    let mut image = if has_alpha {
        DynamicImage::ImageRgba8(RgbaImage::from_raw(width, height, rgba).ok_or_else(wrong)?)
    } else {
        DynamicImage::ImageRgb8(RgbImage::from_raw(width, height, rgba_to_rgb(rgba)).ok_or_else(wrong)?)
    };
    let turned = still.as_ref().is_some_and(|file| {
        file.item_properties(file.primary_id)
            .is_ok_and(|mut properties| properties.any(|p| matches!(p, Property::Rotation(_) | Property::Mirror(_))))
    });
    if !turned {
        let orientation = metadata
            .as_ref()
            .and_then(|metadata| metadata.exif_fields())
            .and_then(|exif| exif.orientation())
            .and_then(|value| u8::try_from(value).ok())
            .and_then(Orientation::from_exif);
        if let Some(orientation) = orientation {
            image.apply_orientation(orientation);
        }
    }
    Ok((image, suffix))
}

/// RGBA samples packed to RGB in their own buffer, the alpha dropped (an opaque image).
fn rgba_to_rgb(mut rgba: Vec<u8>) -> Vec<u8> {
    let pixels = rgba.len() / 4;
    for pixel in 1..pixels {
        rgba.copy_within(pixel * 4..pixel * 4 + 3, pixel * 3);
    }
    rgba.truncate(pixels * 3);
    rgba.shrink_to_fit();
    rgba
}

/// `rgba` taken from the colour space of the ICC `profile` to sRGB, a block of [`ICC_BLOCK_PIXELS`] at a time. A
/// profile moxcms cannot read or transform (a grey one on color samples) leaves the samples as coded.
fn to_srgb(rgba: &mut [u8], profile: &[u8]) {
    let transform = ColorProfile::new_from_slice(profile).and_then(|source| {
        source.create_transform_8bit(
            Layout::Rgba,
            &ColorProfile::new_srgb(),
            Layout::Rgba,
            TransformOptions::default(),
        )
    });
    let transform = match transform {
        Ok(transform) => transform,
        Err(err) => {
            tracing::debug!("A HEIC's color profile was not applied: {err}");
            return;
        }
    };
    let mut converted = vec![0u8; ICC_BLOCK_PIXELS * 4];
    for block in rgba.chunks_mut(ICC_BLOCK_PIXELS * 4) {
        let out = &mut converted[..block.len()];
        if let Err(err) = transform.transform(block, out) {
            tracing::debug!("A HEIC's color profile was not applied: {err}");
            return;
        }
        block.copy_from_slice(out);
    }
}

fn read_error(err: heifer::Error) -> LibError {
    LibError::new(format!("Could not read image: {err}"))
}

#[cfg(test)]
#[path = "images_heic_tests.rs"]
mod tests;
