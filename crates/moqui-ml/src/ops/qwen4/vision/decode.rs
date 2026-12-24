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

//! An encoded image's pixels, on the repository's `image` crate. What decoding takes is known from the file's headers
//! and bounded twice before anything is allocated: for one image ([`ImageLimits::memory`]), and for all the process
//! decodes at once ([`Budget`]).

use std::io::Cursor;
use std::time::Duration;

use image::metadata::Orientation;
use image::{ColorType, DynamicImage, ImageDecoder, ImageFormat, ImageReader, RgbImage};

use super::budget::{Budget, Permit};
use super::frame::{frame, Frame};
use super::prepare::{check_size, target_grid, ImageLimits, OP, TOKEN_SIDE};
use super::Pixels;
use crate::error::{Error, Result};

/// What all the images decoded at once may take: two of the largest, or some hundred screenshots.
static DECODING: Budget = Budget::new(1 << 30);
/// What reading an image's headers may take.
const HEADERS: u64 = 8 << 20;
/// How long an image waits for the others.
const WAIT: Duration = Duration::from_secs(10);

/// The pixels of the PNG, JPEG, GIF or WebP `bytes`, upright, on white where they are transparent, and the permit for the
/// memory, to hold until they are resampled.
pub(super) fn decode(bytes: &[u8], limits: &ImageLimits) -> Result<(Pixels, Permit<'static>)> {
    decode_within(bytes, limits, &DECODING, WAIT)
}

/// As [`decode`], for a resampling that takes what `resampling` says for an upright width and height, the pixels
/// themselves counted.
pub(super) fn decode_for(
    bytes: &[u8],
    limits: &ImageLimits,
    resampling: &dyn Fn(usize, usize) -> u64,
) -> Result<(Pixels, Permit<'static>)> {
    decode_resampled(bytes, limits, &DECODING, WAIT, resampling)
}

fn decode_within<'a>(
    bytes: &[u8],
    limits: &ImageLimits,
    budget: &'a Budget,
    wait: Duration,
) -> Result<(Pixels, Permit<'a>)> {
    decode_resampled(bytes, limits, budget, wait, &|_, _| 0)
}

/// The upright width and height of the image `bytes`, from its headers: nothing of its pixels is read.
pub(super) fn upright_size(bytes: &[u8], limits: &ImageLimits) -> Result<(usize, usize)> {
    let (decoder, _, orientation, _) = open(bytes, limits)?;
    let (width, height) = upright(decoder.dimensions(), orientation);
    Ok((width as usize, height as usize))
}

fn upright((width, height): (u32, u32), orientation: Orientation) -> (u32, u32) {
    if is_quarter(orientation) {
        (height, width)
    } else {
        (width, height)
    }
}

fn is_quarter(orientation: Orientation) -> bool {
    use Orientation::{Rotate270, Rotate270FlipH, Rotate90, Rotate90FlipH};
    matches!(orientation, Rotate90 | Rotate270 | Rotate90FlipH | Rotate270FlipH)
}

fn read_error(e: image::ImageError) -> Error {
    Error::invalid(OP, format!("the image does not read: {e}"))
}

/// An image's headers read, its sides within `limits`: its decoder, its inner frame, its orientation and the bounds the
/// decoder has.
fn open<'b>(
    bytes: &'b [u8],
    limits: &ImageLimits,
) -> Result<(impl ImageDecoder + 'b, Frame, Orientation, image::Limits)> {
    if bytes.len() > limits.bytes {
        let message = format!("{} bytes is too large: at most {}", bytes.len(), limits.bytes);
        return Err(Error::invalid(OP, message));
    }
    let format = image::guess_format(bytes).ok().filter(|f| {
        use ImageFormat::{Gif, Jpeg, Png, WebP};
        matches!(f, Png | Jpeg | Gif | WebP)
    });
    let Some(format) = format else {
        return Err(Error::invalid(OP, "not a PNG, JPEG, GIF or WebP image"));
    };
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut bounds = image::Limits::default();
    bounds.max_image_width = Some(limits.side);
    bounds.max_image_height = Some(limits.side);
    // before the permit a PNG's color profile is unpacked, which a small file can make as large as it is let
    bounds.max_alloc = Some(HEADERS);
    reader.limits(bounds.clone());
    let mut decoder = reader.into_decoder().map_err(read_error)?;
    let (width, height) = decoder.dimensions();
    check_size(width.into(), height.into(), limits)?;
    let frame = frame(format, bytes).map_err(|why| Error::invalid(OP, why))?;
    if let Some((w, h)) = frame.size {
        // a GIF's frame may reach past its screen; a WebP's is never larger than the image
        let larger = format == ImageFormat::WebP && (w > width || h > height);
        if larger {
            let message = format!("the image says it is {width} by {height} pixels, and holds one of {w} by {h}");
            return Err(Error::invalid(OP, message));
        }
        if w > 0 && h > 0 {
            check_size(w.into(), h.into(), limits)?;
        }
    }
    // an image with no orientation, or one that does not read, is as it is
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    Ok((decoder, frame, orientation, bounds))
}

fn decode_resampled<'a>(
    bytes: &[u8],
    limits: &ImageLimits,
    budget: &'a Budget,
    wait: Duration,
    resampling: &dyn Fn(usize, usize) -> u64,
) -> Result<(Pixels, Permit<'a>)> {
    let (mut decoder, frame, orientation, mut bounds) = open(bytes, limits)?;
    let (width, height) = decoder.dimensions();
    let pixels = u64::from(width) * u64::from(height);
    let framed = frame.size.map_or(0, |(w, h)| u64::from(w) * u64::from(h)).max(pixels);
    let color = decoder.color_type();
    let of_pixel = u64::from(color.bytes_per_pixel());
    let (w, h) = upright((width, height), orientation);
    let need = needed(
        framed,
        pixels,
        of_pixel,
        frame.bytes,
        orientation,
        (width, height),
        limits,
    )
    .max(resampling(w as usize, h as usize))
        + bytes.len() as u64;
    if need > limits.memory {
        let message = format!(
            "{width} by {height} pixels of this kind take {} MiB to read: at most {}",
            need >> 20,
            limits.memory >> 20
        );
        return Err(Error::invalid(OP, message));
    }
    let Some(permit) = budget.take(need, wait) else {
        // no fault of the image's
        return Err(Error::op(OP, &[], moqui_ml_proto::image::BUSY));
    };

    bounds.max_alloc = Some(need);
    decoder.set_limits(bounds).map_err(read_error)?;
    // within usize: the need above is, and is more
    let mut data = vec![0u8; (pixels * of_pixel) as usize];
    decoder.read_image(&mut data).map_err(read_error)?;
    let rgb = on_white(data, color).ok_or_else(|| Error::invalid(OP, format!("pixels of {color:?} are not read")))?;
    let image = RgbImage::from_raw(width, height, rgb).ok_or_else(|| Error::invalid(OP, "the image is not whole"))?;
    let mut image = DynamicImage::ImageRgb8(image);
    image.apply_orientation(orientation);
    let (width, height) = (image.width() as usize, image.height() as usize);
    let rgb = image.into_rgb8().into_raw();
    Ok((Pixels { rgb, width, height }, permit))
}

/// The most bytes there are at once from the file to the prepared image, but the file's own: while it is decoded,
/// made 8 bit RGB (in place, or from a grey one beside it), turned, and resampled.
fn needed(
    framed: u64,
    pixels: u64,
    of_pixel: u64,
    of_frame: u64,
    orientation: Orientation,
    size: (u32, u32),
    limits: &ImageLimits,
) -> u64 {
    let decoded = framed * of_frame.max(of_pixel);
    let grey = if of_pixel < 3 { pixels * (of_pixel + 3) } else { 0 };
    let turned = if is_quarter(orientation) { pixels * 6 } else { 0 };
    let (width, height) = upright(size, orientation);
    let (rows, cols) = target_grid(width as usize, height as usize, limits);
    let (w, h) = ((cols * TOKEN_SIDE) as u64, (rows * TOKEN_SIDE) as u64);
    // the pixels and the first pass, then the first pass and the second
    let resampled = 3 * (w * u64::from(height) + pixels.max(w * h));
    decoded.max(grey).max(turned).max(resampled)
}

/// Pixels of `color` as 8 bit RGB, on white where they are transparent: in their own memory, where they are not smaller
/// than that. `None` for a kind no decoder here gives.
fn on_white(mut data: Vec<u8>, color: ColorType) -> Option<Vec<u8>> {
    // 16 bits to 8 as the image crate rounds them
    let narrow = |two: [u8; 2]| ((u32::from(u16::from_ne_bytes(two)) + 128) / 257) as u8;
    let mix = |c: u8, a: u8| ((u32::from(c) * u32::from(a) + 255 * (255 - u32::from(a)) + 127) / 255) as u8;
    let grey = |values: &mut dyn Iterator<Item = u8>, pixels: usize| {
        let mut rgb = Vec::with_capacity(pixels * 3);
        rgb.extend(values.flat_map(|v| [v; 3]));
        Some(rgb)
    };
    /// Each `N` bytes of `data` made 3, in place.
    fn shrink<const N: usize>(data: &mut Vec<u8>, pixel: impl Fn([u8; N]) -> [u8; 3]) {
        let pixels = data.len() / N;
        for i in 0..pixels {
            if let Some(from) = data[i * N..].first_chunk::<N>().copied() {
                data[i * 3..i * 3 + 3].copy_from_slice(&pixel(from));
            }
        }
        data.truncate(pixels * 3);
        data.shrink_to_fit();
    }
    match color {
        ColorType::Rgb8 => {}
        ColorType::Rgba8 => shrink(&mut data, |[r, g, b, a]| [r, g, b].map(|c| mix(c, a))),
        ColorType::Rgb16 => shrink(&mut data, |[r, s, g, h, b, c]| [[r, s], [g, h], [b, c]].map(narrow)),
        ColorType::Rgba16 => shrink(&mut data, |[r, s, g, h, b, c, a, z]| {
            [[r, s], [g, h], [b, c]].map(|v| mix(narrow(v), narrow([a, z])))
        }),
        ColorType::L8 => return grey(&mut data.iter().copied(), data.len()),
        ColorType::La8 => {
            let (two, _) = data.as_chunks::<2>();
            return grey(&mut two.iter().map(|[v, a]| mix(*v, *a)), two.len());
        }
        ColorType::L16 => {
            let (two, _) = data.as_chunks::<2>();
            return grey(&mut two.iter().map(|v| narrow(*v)), two.len());
        }
        ColorType::La16 => shrink(&mut data, |[v, w, a, z]| [mix(narrow([v, w]), narrow([a, z])); 3]),
        _ => return None,
    }
    Some(data)
}

#[cfg(test)]
#[path = "decode_tests.rs"]
mod tests;
