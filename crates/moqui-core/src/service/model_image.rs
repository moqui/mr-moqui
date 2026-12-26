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
//! An image made fit to send to a model (`plans/archive/Assist-Upgrades.md`, part E): upright, its long side at most a limit,
//! encoded again with none of its metadata (a phone's GPS position and time), through the bounded decoder and the image
//! slots of the image services. A screenshot's text must stay legible, so an image that came lossless stays lossless
//! (PNG) while that is small, and is a JPEG of a good quality otherwise. The same bytes and limit give the same image,
//! but a caller that must send the same bytes again keeps what it was given: another release may encode differently.
//!
//! A build without the `image` feature makes none: [`render`] says so, and its callers send no picture.

use moqui_lib::error::Error as LibError;

/// An image for a model: its bytes, `image/png` or `image/jpeg`, and its size in pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelImage {
    pub bytes: Vec<u8>,
    pub media_type: &'static str,
    pub width: u32,
    pub height: u32,
}

/// Why there is no image.
#[derive(Clone, Debug)]
pub enum RenderError {
    /// No image slot came free in time: the same image may be made later.
    Busy(String),
    /// The bytes are no image the server reads, are past its limits, or it has no image decoder.
    Refused(String),
}

impl std::fmt::Display for RenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (RenderError::Busy(why) | RenderError::Refused(why)) = self;
        f.write_str(why)
    }
}

impl From<RenderError> for LibError {
    fn from(error: RenderError) -> Self {
        LibError::new(error.to_string())
    }
}

#[cfg(feature = "image")]
impl From<LibError> for RenderError {
    fn from(error: LibError) -> Self {
        RenderError::Refused(error.message().to_string())
    }
}

/// The size of an image of `width` by `height` with its long side at most `max_side`: the same when it fits, else
/// scaled down with its proportions, no side under 1.
pub fn fitted(width: u32, height: u32, max_side: u32) -> (u32, u32) {
    let (long, max_side) = (width.max(height), max_side.max(1));
    if long <= max_side {
        return (width.max(1), height.max(1));
    }
    let scaled = |side: u32| {
        let side = (u64::from(side) * u64::from(max_side) + u64::from(long) / 2) / u64::from(long);
        u32::try_from(side).unwrap_or(max_side).clamp(1, max_side)
    };
    (scaled(width), scaled(height))
}

/// What reading an image's header may take.
#[cfg(feature = "image")]
const HEADERS: u64 = 8 << 20;

/// The width and height an image's header gives, as it would be shown upright or not; `None` when the bytes are no image
/// the server reads, and in a build without the `image` feature. No pixel is decoded.
#[cfg(feature = "image")]
pub fn size_of(bytes: &[u8]) -> Option<(u32, u32)> {
    header(bytes).map(|decoder| ::image::ImageDecoder::dimensions(&decoder))
}

/// An image read as far as its header, a color profile past [`HEADERS`] left out.
#[cfg(feature = "image")]
fn header(bytes: &[u8]) -> Option<impl ::image::ImageDecoder + '_> {
    let mut reader = ::image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    // a PNG's color profile is inflated with its header, up to the reader's own 512 MiB
    let mut limits = ::image::Limits::default();
    limits.max_alloc = Some(HEADERS);
    reader.limits(limits);
    reader.into_decoder().ok()
}

/// [`size_of`] in a build with no image decoder: nothing.
#[cfg(not(feature = "image"))]
pub fn size_of(_bytes: &[u8]) -> Option<(u32, u32)> {
    None
}

/// The image in `bytes` (JPEG, PNG, GIF, TIFF, WebP or BMP, and HEIC with that feature; the first picture of an
/// animation) for a model, its long side at most `max_side`. It waits for an image slot.
///
/// # Errors
///
/// Returns an error when the bytes are not an image the server reads or are past its limits, when no slot came free,
/// and in a build without the `image` feature.
#[cfg(feature = "image")]
pub fn render(bytes: &[u8], max_side: u32) -> Result<ModelImage, RenderError> {
    render_with(bytes, max_side, LOSSLESS_MAX)
}

/// [`render`] in a build with no image decoder: an error.
///
/// # Errors
///
/// Always.
#[cfg(not(feature = "image"))]
pub fn render(_bytes: &[u8], _max_side: u32) -> Result<ModelImage, RenderError> {
    Err(RenderError::Refused(
        "no image decoder is built into this server (the image feature)".to_string(),
    ))
}

/// The pixels of an image: RGB bytes, row by row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pixels {
    pub rgb: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// The pixels of the image in `bytes`, upright and on white where it is transparent, for a caller that writes a file of its own. It waits for an image slot.
///
/// # Errors
///
/// As [`render`].
#[cfg(feature = "image")]
pub fn pixels(bytes: &[u8]) -> Result<Pixels, RenderError> {
    let _slot = slot()?;
    let (image, _) = super::images::decode(bytes)?;
    let rgb = if image.color().has_alpha() {
        super::images::on_white(&image).into_rgb8()
    } else {
        image.into_rgb8()
    };
    let (width, height) = rgb.dimensions();
    Ok(Pixels {
        rgb: rgb.into_raw(),
        width,
        height,
    })
}

/// [`pixels`] in a build with no image decoder: an error.
///
/// # Errors
///
/// Always.
#[cfg(not(feature = "image"))]
pub fn pixels(_bytes: &[u8]) -> Result<Pixels, RenderError> {
    Err(RenderError::Refused(
        "no image decoder is built into this server (the image feature)".to_string(),
    ))
}

/// The pixels of the image in `bytes` as RGBA bytes, row by row, upright, for a caller that draws it on a picture of its
/// own; nothing when its header gives a side past `max_side` or none. It waits for an image slot.
///
/// # Errors
///
/// As [`render`].
#[cfg(feature = "image")]
pub fn rgba(bytes: &[u8], max_side: u32) -> Result<Option<(u32, u32, Vec<u8>)>, RenderError> {
    if size_of(bytes).is_none_or(|(width, height)| width.max(height) > max_side) {
        return Ok(None);
    }
    let _slot = slot()?;
    let image = super::images::decode(bytes)?.0.into_rgba8();
    Ok(Some((image.width(), image.height(), image.into_raw())))
}

/// [`rgba`] in a build with no image decoder: an error.
///
/// # Errors
///
/// Always.
#[cfg(not(feature = "image"))]
pub fn rgba(_bytes: &[u8], _max_side: u32) -> Result<Option<(u32, u32, Vec<u8>)>, RenderError> {
    Err(RenderError::Refused(
        "no image decoder is built into this server (the image feature)".to_string(),
    ))
}

/// The JPEG file of `rgb`, the RGB bytes of an image of `width` by `height` row by row: a frame of a video being made. It
/// takes no image slot, as nothing of it came from outside.
///
/// # Errors
///
/// Returns an error for bytes that are not such an image, and in a build without the `image` feature.
#[cfg(feature = "image")]
pub fn jpeg(rgb: &[u8], width: u32, height: u32, quality: u8) -> Result<Vec<u8>, LibError> {
    use ::image::ImageEncoder as _;
    if Some(rgb.len() as u64) != (u64::from(width) * u64::from(height)).checked_mul(3) {
        return Err(LibError::new(format!(
            "{} bytes are no image of {width} by {height}",
            rgb.len()
        )));
    }
    let mut bytes = Vec::new();
    ::image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, quality)
        .write_image(rgb, width, height, ::image::ExtendedColorType::Rgb8)
        .map_err(|err| LibError::new(format!("Could not write a JPEG image: {err}")))?;
    Ok(bytes)
}

/// [`jpeg`] in a build with no image encoder: an error.
///
/// # Errors
///
/// Always.
#[cfg(not(feature = "image"))]
pub fn jpeg(_rgb: &[u8], _width: u32, _height: u32, _quality: u8) -> Result<Vec<u8>, LibError> {
    Err(LibError::new(
        "no image encoder is built into this server (the image feature)",
    ))
}

/// The largest PNG kept: about what a full screen of text takes. A larger one (a photo, a map) is a JPEG.
#[cfg(feature = "image")]
const LOSSLESS_MAX: usize = 1024 * 1024;
/// The JPEG qualities tried in turn until the image is at most [`LOSSY_MAX`]; the last is kept whatever its size.
#[cfg(feature = "image")]
const QUALITIES: [u8; 3] = [90, 80, 65];
#[cfg(feature = "image")]
const LOSSY_MAX: usize = 3 * 1024 * 1024;
/// How long an image waits for its slot: it is made outside any transaction, and a caller may try again.
#[cfg(feature = "image")]
const SLOT_WAIT: std::time::Duration = std::time::Duration::from_secs(20);

#[cfg(feature = "image")]
fn slot() -> Result<super::images::Slot, RenderError> {
    super::images::image_slot_within(SLOT_WAIT).ok_or_else(|| {
        RenderError::Busy(format!(
            "no image slot came free in {} s (resource-facade@image-max-concurrent)",
            SLOT_WAIT.as_secs()
        ))
    })
}

#[cfg(feature = "image")]
fn render_with(bytes: &[u8], max_side: u32, lossless_max: usize) -> Result<ModelImage, RenderError> {
    use super::images::{decode, on_white};
    use ::image::codecs::jpeg::JpegEncoder;
    use ::image::codecs::png::{CompressionType, FilterType as PngFilter, PngEncoder};
    use ::image::imageops::FilterType;
    use ::image::DynamicImage;

    let _slot = slot()?;
    let (image, format) = decode(bytes)?;
    let (width, height) = fitted(image.width(), image.height(), max_side);
    let image = if (width, height) == (image.width(), image.height()) {
        image
    } else {
        // sharper than the triangle filter of the thumbnails, for small text
        image.resize_exact(width, height, FilterType::CatmullRom)
    };
    // 8-bit gray or color, on white where it is transparent
    let image = match image {
        image if image.color().has_alpha() => on_white(&image),
        DynamicImage::ImageLuma8(_) | DynamicImage::ImageRgb8(_) => image,
        DynamicImage::ImageLuma16(_) => DynamicImage::ImageLuma8(image.into_luma8()),
        image => DynamicImage::ImageRgb8(image.into_rgb8()),
    };
    let write_error = |err: ::image::ImageError| LibError::new(format!("Could not write image for a model: {err}"));
    let made = |bytes: Vec<u8>, media_type: &'static str| ModelImage {
        bytes,
        media_type,
        width,
        height,
    };
    // a photo came lossy, and is far larger as a PNG
    if !matches!(format.as_str(), "jpg" | "jpeg" | "heic" | "heif") {
        let mut png = Vec::new();
        image
            .write_with_encoder(PngEncoder::new_with_quality(
                &mut png,
                CompressionType::Default,
                PngFilter::Adaptive,
            ))
            .map_err(write_error)?;
        if png.len() <= lossless_max {
            return Ok(made(png, "image/png"));
        }
    }
    let mut jpeg = Vec::new();
    for quality in QUALITIES {
        jpeg.clear();
        image
            .write_with_encoder(JpegEncoder::new_with_quality(&mut jpeg, quality))
            .map_err(write_error)?;
        if jpeg.len() <= LOSSY_MAX {
            break;
        }
    }
    Ok(made(jpeg, "image/jpeg"))
}

#[cfg(test)]
#[path = "model_image_tests.rs"]
mod tests;
