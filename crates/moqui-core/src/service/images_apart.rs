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

//! The pixels of a picture that someone else made, decoded in a process of their own ([`crate::apart`]), which holds the
//! picture to the same limits as a decode here. What comes back is the pixels, which the caller scales and encodes here:
//! in sRGB, or as they were with the color profile, which is written again as it was.

use std::io;
use std::time::Duration;

use ::image::metadata::Orientation;
use ::image::{ColorType, DynamicImage, ImageBuffer};
use moqui_helper::process::apart::Frames;
use moqui_lib::error::Error as LibError;
use serde_json::{json, Value as Json};

use super::{
    color, decode_with_metadata_here, format_of, heic, is_heif, suffix_of, Colors, Decoded, MAX_INPUT_PIXELS,
    MAX_INPUT_SIDE,
};
use crate::apart;

/// The work's name.
pub(crate) const APART: &str = "picture";
/// The longest a picture takes to decode.
const TIME: Duration = Duration::from_secs(60);

/// A picture as its process gave it: turned already when it is a HEIC, by its orientation yet when not.
pub(super) struct Picture {
    pub(super) image: DynamicImage,
    pub(super) suffix: String,
    pub(super) orientation: Orientation,
    pub(super) icc_profile: Option<Vec<u8>>,
}

pub(super) fn picture(bytes: &[u8], colors: Colors) -> Result<Picture, LibError> {
    let garbled = || LibError::from(apart::Failed::Garbled);
    let mut reading = apart::read(APART, &json!({"srgb": colors == Colors::Srgb}), bytes, TIME, None)?;
    let answer = reading.answer()?;
    let side = |name: &str| {
        answer[name]
            .as_u64()
            .and_then(|side| u32::try_from(side).ok())
            .filter(|side| (1..=MAX_INPUT_SIDE).contains(side))
    };
    let (width, height) = side("width").zip(side("height")).ok_or_else(garbled)?;
    if u64::from(width) * u64::from(height) > MAX_INPUT_PIXELS {
        return Err(garbled());
    }
    let icc_profile = match answer["profile"] == true {
        true => Some(reading.bytes()?),
        false => None,
    };
    let pixels = reading.bytes()?;
    Ok(Picture {
        image: image_of(answer["color"].as_str().unwrap_or_default(), width, height, pixels).ok_or_else(garbled)?,
        suffix: answer["suffix"].as_str().ok_or_else(garbled)?.to_string(),
        orientation: answer["orientation"]
            .as_u64()
            .and_then(|turn| u8::try_from(turn).ok())
            .and_then(Orientation::from_exif)
            .unwrap_or(Orientation::NoTransforms),
        icc_profile,
    })
}

/// [`picture`] as the module's own decoder answers.
pub(super) fn decoded(bytes: &[u8]) -> Result<Decoded, LibError> {
    let picture = picture(bytes, Colors::Stored)?;
    Ok(Decoded {
        format: format_of(&picture.suffix).ok_or(apart::Failed::Garbled)?,
        image: picture.image,
        orientation: picture.orientation,
        icc_profile: picture.icc_profile,
    })
}

/// A picture as it is read: its suffix, how it is yet to be turned, and its color profile where that is not applied.
pub(super) type Read = (DynamicImage, &'static str, Orientation, Option<Vec<u8>>);

/// Decode the picture in this process.
pub(super) fn read_here(file: &[u8], colors: Colors) -> Result<Read, LibError> {
    if is_heif(file) {
        return heic::decode(file, MAX_INPUT_SIDE, MAX_INPUT_PIXELS, colors)
            .map(|(image, suffix, profile)| (image, suffix, Orientation::NoTransforms, profile));
    }
    let mut read = decode_with_metadata_here(file)?;
    if let (Colors::Srgb, Some(profile)) = (colors, read.icc_profile.as_deref()) {
        color::to_srgb(&mut read.image, profile);
        read.icc_profile = None;
    }
    Ok((read.image, suffix_of(read.format), read.orientation, read.icc_profile))
}

/// The other side: decode the picture in this process.
pub(crate) fn work_apart(args: &Json, file: &[u8], out: &mut Frames<'_>) -> io::Result<()> {
    let colors = if args["srgb"] == true {
        Colors::Srgb
    } else {
        Colors::Stored
    };
    let (image, suffix, orientation, profile) = match read_here(file, colors) {
        Ok(read) => read,
        Err(refused) => return apart::refuse(out, refused.message()),
    };
    let Some(color) = name_of(image.color()) else {
        return apart::refuse(out, "Could not read image: its colors are of a kind that is not read");
    };
    apart::answer(
        out,
        &json!({"width": image.width(), "height": image.height(), "color": color, "suffix": suffix,
            "orientation": orientation.to_exif(), "profile": profile.is_some()}),
    )?;
    if let Some(profile) = profile {
        out.send(&profile)?;
    }
    // as the machine has them: both sides are the same program on it
    out.send(image.as_bytes())
}

/// The kinds of pixels that `image` decodes to.
const COLORS: [(&str, ColorType); 10] = [
    ("l8", ColorType::L8),
    ("la8", ColorType::La8),
    ("rgb8", ColorType::Rgb8),
    ("rgba8", ColorType::Rgba8),
    ("l16", ColorType::L16),
    ("la16", ColorType::La16),
    ("rgb16", ColorType::Rgb16),
    ("rgba16", ColorType::Rgba16),
    ("rgb32f", ColorType::Rgb32F),
    ("rgba32f", ColorType::Rgba32F),
];

pub(super) fn name_of(color: ColorType) -> Option<&'static str> {
    COLORS
        .iter()
        .find_map(|(name, known)| (*known == color).then_some(*name))
}

pub(super) fn image_of(color: &str, width: u32, height: u32, bytes: Vec<u8>) -> Option<DynamicImage> {
    let color = COLORS
        .iter()
        .find_map(|(name, known)| (*name == color).then_some(*known))?;
    let size = u64::from(width) * u64::from(height) * u64::from(color.bytes_per_pixel());
    if bytes.len() as u64 != size {
        return None;
    }
    let shorts = |bytes: &[u8]| -> Vec<u16> {
        let (pairs, _) = bytes.as_chunks::<2>();
        pairs.iter().map(|pair| u16::from_ne_bytes(*pair)).collect()
    };
    let floats = |bytes: &[u8]| -> Vec<f32> {
        let (fours, _) = bytes.as_chunks::<4>();
        fours.iter().map(|four| f32::from_ne_bytes(*four)).collect()
    };
    macro_rules! made {
        ($kind:ident, $samples:expr) => {
            ImageBuffer::from_raw(width, height, $samples).map(DynamicImage::$kind)
        };
    }
    match color {
        ColorType::L8 => made!(ImageLuma8, bytes),
        ColorType::La8 => made!(ImageLumaA8, bytes),
        ColorType::Rgb8 => made!(ImageRgb8, bytes),
        ColorType::Rgba8 => made!(ImageRgba8, bytes),
        ColorType::L16 => made!(ImageLuma16, shorts(&bytes)),
        ColorType::La16 => made!(ImageLumaA16, shorts(&bytes)),
        ColorType::Rgb16 => made!(ImageRgb16, shorts(&bytes)),
        ColorType::Rgba16 => made!(ImageRgba16, shorts(&bytes)),
        ColorType::Rgb32F => made!(ImageRgb32F, floats(&bytes)),
        ColorType::Rgba32F => made!(ImageRgba32F, floats(&bytes)),
        _ => None,
    }
}
