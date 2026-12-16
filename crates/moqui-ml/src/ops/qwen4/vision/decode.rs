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

//! An encoded image's pixels, on the repository's `image` crate, within [`ImageLimits`] before anything is allocated.

use std::io::Cursor;

use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};

use super::prepare::{check_size, ImageLimits, OP};
use super::Pixels;
use crate::error::{Error, Result};

/// The pixels of the PNG, JPEG, GIF or WebP `bytes`, upright, on white where they are transparent.
pub(super) fn decode(bytes: &[u8], limits: &ImageLimits) -> Result<Pixels> {
    if bytes.len() > limits.bytes {
        let message = format!("{} bytes is too large: at most {}", bytes.len(), limits.bytes);
        return Err(Error::invalid(OP, message));
    }
    let fail = |e: image::ImageError| Error::invalid(OP, format!("the image does not read: {e}"));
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
    // a pixel's 8 bytes at most (16 bit RGBA)
    bounds.max_alloc = Some(limits.pixels.saturating_mul(8));
    reader.limits(bounds);
    let mut decoder = reader.into_decoder().map_err(fail)?;
    let (width, height) = decoder.dimensions();
    check_size(width.into(), height.into(), limits)?;
    // an image with no orientation, or one that does not read, is as it is
    let orientation = decoder.orientation().ok();
    let mut image = DynamicImage::from_decoder(decoder).map_err(fail)?;
    if let Some(orientation) = orientation {
        image.apply_orientation(orientation);
    }
    let (width, height) = (image.width() as usize, image.height() as usize);
    let rgb = if image.color().has_alpha() {
        let on_white = |[r, g, b, a]: [u8; 4]| {
            let a = u32::from(a);
            [r, g, b].map(|c| ((u32::from(c) * a + 255 * (255 - a) + 127) / 255) as u8)
        };
        let mut rgb = Vec::with_capacity(width * height * 3);
        rgb.extend(image.into_rgba8().pixels().flat_map(|p| on_white(p.0)));
        rgb
    } else {
        image.into_rgb8().into_raw()
    };
    Ok(Pixels { rgb, width, height })
}
