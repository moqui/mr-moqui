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

//! A picture in several sizes, from one decode, for the store of derived pictures ([`crate::service::derived`]): upright, in
//! sRGB, with nothing of the file's metadata, and never larger than the file's own.
//!
//! - The process that decodes the picture ([`crate::apart`]) scales it too, so the server never holds the canvas of a whole
//!   photo (36 MB for 12 megapixels). What comes back is pixels, held to the sizes that were asked for, and they are
//!   encoded here: no file that a stranger's bytes could have shaped is passed on.
//! - The largest size is made of the photo and each smaller one of the one before it, with a triangle filter.
//! - A picture is a jpeg, or a lossless webp where some of it is transparent. An alpha channel that says nothing (a
//!   screenshot's) is dropped. A lossy webp would take about half of a jpeg's bytes, but only C libraries write one
//!   (docs/interfaces/Media-Helper.md, Derived pictures, has the measurements).

use std::io;
use std::time::Duration;

use ::image::codecs::jpeg::JpegEncoder;
use ::image::codecs::webp::WebPEncoder;
use ::image::imageops::FilterType;
use ::image::metadata::Orientation;
use ::image::{DynamicImage, ImageFormat, ImageReader, RgbaImage};
use moqui_helper::process::apart::{Frames, Over};
use serde_json::{json, Value as Json};

use super::away::{image_of, name_of, read_here};
use super::color::Colors;
use super::{heic, is_heif, on_white, MAX_INPUT_PIXELS, MAX_INPUT_SIDE};
use crate::apart;

/// The work's name.
pub(crate) const APART: &str = "picture sizes";
/// The longest a picture takes to decode and scale.
const TIME: Duration = Duration::from_secs(60);
/// The quality of a jpeg. The writer keeps the colors at full size, so it looks as 80 does from one that halves them.
const JPEG_QUALITY: u8 = 75;

/// What the first bytes of a file say of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::service) enum Kind {
    Picture,
    /// A picture of a kind that this build does not read.
    NotBuilt,
    Other,
}

pub(in crate::service) fn kind(head: &[u8]) -> Kind {
    if is_heif(head) {
        return match cfg!(feature = "heic") {
            true => Kind::Picture,
            false => Kind::NotBuilt,
        };
    }
    match ::image::guess_format(head) {
        Ok(format) if format.reading_enabled() => Kind::Picture,
        _ => Kind::Other,
    }
}

/// Why a picture has no sizes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::service) enum Refused {
    TooLarge,
    Damaged,
    /// No process could be started to read it, which says nothing of the picture.
    NotStarted,
}

impl Refused {
    fn of(failed: apart::Failed) -> Self {
        match failed {
            apart::Failed::NotStarted | apart::Failed::Over(Over::Stopped) => Self::NotStarted,
            apart::Failed::Over(Over::TooMuch) => Self::TooLarge,
            apart::Failed::Over(Over::Ended) | apart::Failed::Garbled => Self::Damaged,
        }
    }
}

/// A picture in the sizes asked for, encoded.
pub(in crate::service) struct Scaled {
    /// The width and height of the picture it was made of, as shown.
    pub(in crate::service) source: (u32, u32),
    /// A few colors of it, as text ([`placeholder`]).
    pub(in crate::service) placeholder: String,
    /// `jpg` or `webp`.
    pub(in crate::service) suffix: &'static str,
    /// Each size with its bytes.
    pub(in crate::service) pictures: Vec<(u32, Vec<u8>)>,
}

/// The width and height that fit within `side` a side, the proportions kept; the picture's own when they fit already.
pub(in crate::service) fn fit((width, height): (u32, u32), side: u32) -> (u32, u32) {
    let longest = width.max(height).max(1);
    if longest <= side {
        return (width, height);
    }
    let scaled = |of: u32| {
        let rounded = (u64::from(of) * u64::from(side) * 2 + u64::from(longest)) / (u64::from(longest) * 2);
        u32::try_from(rounded).unwrap_or(side).max(1)
    };
    (scaled(width), scaled(height))
}

/// The picture in `bytes` within each of `sides`. The caller holds an image slot.
pub(in crate::service) fn scaled(bytes: &[u8], sides: &[u32]) -> Result<Scaled, Refused> {
    let (source, images) = if apart::on() {
        away(bytes, sides)?
    } else {
        scale(bytes, sides)?
    };
    let smallest = images.last().map(|(_, image)| image).ok_or(Refused::Damaged)?;
    let placeholder = placeholder(smallest);
    let suffix = if smallest.color().has_alpha() { "webp" } else { "jpg" };
    let pictures = images
        .into_iter()
        .map(|(side, image)| Ok((side, encode(&image).ok_or(Refused::Damaged)?)))
        .collect::<Result<_, Refused>>()?;
    Ok(Scaled {
        source,
        placeholder,
        suffix,
        pictures,
    })
}

fn encode(image: &DynamicImage) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let written = if image.color().has_alpha() {
        image.write_with_encoder(WebPEncoder::new_lossless(&mut out))
    } else {
        image.write_with_encoder(JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY))
    };
    if let Err(err) = &written {
        tracing::warn!("A derived picture was not encoded: {err}");
    }
    written.ok().map(|()| out)
}

/// The colors of a picture at up to four by four places, to paint before it is there: `4x3-` and three hex digits (red,
/// green, blue) for each, row by row from the top. What is transparent counts as white.
fn placeholder(image: &DynamicImage) -> String {
    let (width, height) = fit((image.width(), image.height()), 4);
    let tiny = image.resize_exact(width, height, FilterType::Triangle);
    let tiny = if tiny.color().has_alpha() {
        on_white(&tiny)
    } else {
        tiny
    };
    let digits: String = tiny
        .to_rgb8()
        .iter()
        .map(|sample| format!("{:x}", (u16::from(*sample) * 15 + 127) / 255))
        .collect();
    format!("{width}x{height}-{digits}")
}

type Images = ((u32, u32), Vec<(u32, DynamicImage)>);

/// [`scale`] in a process of its own.
fn away(bytes: &[u8], sides: &[u32]) -> Result<Images, Refused> {
    let mut reading = apart::read(APART, &json!({ "sides": sides }), bytes, TIME, None).map_err(Refused::of)?;
    let answer = match reading.answer_while(&|| false).map_err(Refused::of)? {
        Ok(answer) => answer,
        Err(refused) if refused == TOO_LARGE => return Err(Refused::TooLarge),
        Err(_) => return Err(Refused::Damaged),
    };
    let side = |name: &str| answer[name].as_u64().and_then(|side| u32::try_from(side).ok());
    let source = side("width")
        .zip(side("height"))
        .filter(|(width, height)| *width > 0 && *height > 0 && within_limits((*width, *height)))
        .ok_or(Refused::Damaged)?;
    let color = answer["color"].as_str().unwrap_or_default().to_string();
    if !["l8", "rgb8", "rgba8"].contains(&color.as_str()) {
        return Err(Refused::Damaged);
    }
    let images = largest_first(sides)
        .into_iter()
        .map(|side| {
            let (width, height) = fit(source, side);
            let pixels = reading.bytes().map_err(Refused::of)?;
            let image = image_of(&color, width, height, pixels).ok_or(Refused::Damaged)?;
            Ok((side, image))
        })
        .collect::<Result<_, Refused>>()?;
    Ok((source, images))
}

/// The refusal of a picture past the limits, as the process says it.
const TOO_LARGE: &str = "too large";

/// The other side: decode and scale the picture in this process.
pub(crate) fn work_apart(args: &Json, file: &[u8], out: &mut Frames<'_>) -> io::Result<()> {
    let sides: Vec<u32> = serde_json::from_value(args["sides"].clone()).unwrap_or_default();
    let (source, images) = match scale(file, &sides) {
        Ok(scaled) => scaled,
        Err(Refused::TooLarge) => return apart::refuse(out, TOO_LARGE),
        Err(_) => return apart::refuse(out, "damaged"),
    };
    let color = images.first().and_then(|(_, image)| name_of(image.color()));
    apart::answer(out, &json!({ "width": source.0, "height": source.1, "color": color }))?;
    images.iter().try_for_each(|(_, image)| out.send(image.as_bytes()))
}

fn largest_first(sides: &[u32]) -> Vec<u32> {
    let mut sides = sides.to_vec();
    sides.sort_unstable_by(|one, other| other.cmp(one));
    sides.dedup();
    sides
}

fn within_limits((width, height): (u32, u32)) -> bool {
    width.max(height) <= MAX_INPUT_SIDE && u64::from(width) * u64::from(height) <= MAX_INPUT_PIXELS
}

/// The sides that a picture's header says it has.
fn sides_of(bytes: &[u8]) -> Option<(u32, u32)> {
    if is_heif(bytes) {
        return heic::sides(bytes);
    }
    let mut reader = ImageReader::new(io::Cursor::new(bytes)).with_guessed_format().ok()?;
    // only the header is read, and what it says is compared
    reader.no_limits();
    reader.into_dimensions().ok()
}

/// The picture in `bytes` within each of `sides`, the largest first: gray or color of 8 bits, with alpha only when some of
/// it is transparent; and the picture's own width and height as shown.
fn scale(bytes: &[u8], sides: &[u32]) -> Result<Images, Refused> {
    if sides_of(bytes).is_some_and(|sides| !within_limits(sides)) {
        return Err(Refused::TooLarge);
    }
    let (image, _, orientation, _) = read_here(bytes, Colors::Srgb).map_err(|refused| {
        tracing::debug!("A picture was not read: {}", refused.message());
        Refused::Damaged
    })?;
    let (mut from, transparent) = plain(image);
    let stored = (from.width(), from.height());
    if stored.0 == 0 || stored.1 == 0 {
        return Err(Refused::Damaged);
    }
    let mut images = Vec::new();
    for side in largest_first(sides) {
        let (width, height) = fit(stored, side);
        if (width, height) != (from.width(), from.height()) {
            from = from.resize_exact(width, height, FilterType::Triangle);
        }
        // to 8 bits once it is small
        from = match from {
            DynamicImage::ImageLuma8(_) | DynamicImage::ImageRgb8(_) | DynamicImage::ImageRgba8(_) => from,
            other if other.color().has_color() => DynamicImage::ImageRgb8(other.into_rgb8()),
            other => DynamicImage::ImageLuma8(other.into_luma8()),
        };
        let mut image = from.clone();
        if transparent {
            if let DynamicImage::ImageRgba8(image) = &mut image {
                undo_alpha(image);
            }
        }
        image.apply_orientation(orientation);
        images.push((side, image));
    }
    let source = match orientation {
        Orientation::Rotate90 | Orientation::Rotate270 | Orientation::Rotate90FlipH | Orientation::Rotate270FlipH => {
            (stored.1, stored.0)
        }
        _ => stored,
    };
    Ok((source, images))
}

/// `image` without an alpha channel that says nothing; else in RGBA with its colors multiplied by their alpha, so that a
/// color which is not seen does not show at the edges once it is scaled, and `true`.
fn plain(image: DynamicImage) -> (DynamicImage, bool) {
    if !image.color().has_alpha() {
        return (image, false);
    }
    let mut rgba = image.into_rgba8();
    if rgba.pixels().all(|pixel| pixel[3] == u8::MAX) {
        return (
            DynamicImage::ImageRgb8(DynamicImage::ImageRgba8(rgba).into_rgb8()),
            false,
        );
    }
    for pixel in rgba.pixels_mut() {
        let alpha = u16::from(pixel[3]);
        for sample in &mut pixel.0[..3] {
            *sample = u8::try_from((u16::from(*sample) * alpha + 127) / 255).unwrap_or(u8::MAX);
        }
    }
    (DynamicImage::ImageRgba8(rgba), true)
}

fn undo_alpha(image: &mut RgbaImage) {
    for pixel in image.pixels_mut() {
        let alpha = u16::from(pixel[3]);
        if alpha == 0 {
            continue;
        }
        for sample in &mut pixel.0[..3] {
            *sample = u8::try_from((u16::from(*sample) * 255 + alpha / 2) / alpha).unwrap_or(u8::MAX);
        }
    }
}

/// The content type of a derived picture by its suffix.
pub(in crate::service) fn content_type(suffix: &str) -> &'static str {
    match suffix {
        "webp" => ImageFormat::WebP.to_mime_type(),
        _ => ImageFormat::Jpeg.to_mime_type(),
    }
}
