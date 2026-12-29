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

//! A picture's colors taken to sRGB by its ICC profile, with moxcms. What the image module makes of a picture (a thumbnail,
//! a rendition, a converted file) is then right in anything that shows it, whether or not it reads a profile, and needs
//! none in the file. A phone's photo is in Display P3 and a camera's may be in Adobe RGB: with the profile dropped and the
//! numbers left, both would show pale.

use std::panic::AssertUnwindSafe;

use ::image::DynamicImage;
use moxcms::{CmsError, ColorProfile, DataColorSpace, Layout, TransformExecutor, TransformOptions};

/// The pixels moxcms transforms at a time, so the transform needs a small buffer, not a second canvas.
pub(super) const BLOCK_PIXELS: usize = 16 * 1024;

/// What the colors of a decoded picture are to be in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Colors {
    /// sRGB, with no profile beside it.
    Srgb,
    /// As stored, with the file's profile beside it.
    Stored,
}

/// `image` taken from the color space of the ICC `profile` to sRGB. A profile moxcms cannot read or transform, or one of
/// another kind of samples, leaves the picture as coded, as one that says it is sRGB does.
pub(super) fn to_srgb(image: &mut DynamicImage, profile: &[u8]) {
    let done = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let source = ColorProfile::new_from_slice(profile)?;
        match image {
            DynamicImage::ImageRgb8(image) => color8(&source, image.as_flat_samples_mut().samples, Layout::Rgb),
            DynamicImage::ImageRgba8(image) => color8(&source, image.as_flat_samples_mut().samples, Layout::Rgba),
            DynamicImage::ImageRgb16(image) => color16(&source, image.as_flat_samples_mut().samples, Layout::Rgb),
            DynamicImage::ImageRgba16(image) => color16(&source, image.as_flat_samples_mut().samples, Layout::Rgba),
            DynamicImage::ImageLuma8(image) => gray8(&source, image.as_flat_samples_mut().samples, Layout::Gray),
            DynamicImage::ImageLumaA8(image) => gray8(&source, image.as_flat_samples_mut().samples, Layout::GrayAlpha),
            DynamicImage::ImageLuma16(image) => gray16(&source, image.as_flat_samples_mut().samples, Layout::Gray),
            DynamicImage::ImageLumaA16(image) => {
                gray16(&source, image.as_flat_samples_mut().samples, Layout::GrayAlpha)
            }
            // samples in floating point are linear light, whatever the profile says
            _ => Ok(()),
        }
    }));
    told(done);
}

/// The same for the samples of a picture in 8-bit RGBA.
#[cfg(feature = "heic")]
pub(super) fn rgba_to_srgb(rgba: &mut [u8], profile: &[u8]) {
    told(std::panic::catch_unwind(AssertUnwindSafe(|| {
        color8(&ColorProfile::new_from_slice(profile)?, rgba, Layout::Rgba)
    })));
}

fn told(done: std::thread::Result<Result<(), CmsError>>) {
    match done {
        Ok(Ok(())) => {}
        Ok(Err(err)) => tracing::debug!("A picture's color profile was not applied: {err}"),
        Err(_) => tracing::debug!("A picture's color profile was not applied: its reader failed on it"),
    }
}

/// Whether `profile` is of the kind of samples `image` was decoded to: the profile of a CMYK file is not, as its decoder
/// makes color of it.
pub(super) fn fits(profile: &[u8], image: &DynamicImage) -> bool {
    match profile.get(16..20) {
        Some(b"GRAY") => !image.color().has_color(),
        Some(b"RGB ") => image.color().has_color(),
        Some(b"CMYK" | b"CMY " | b"Lab " | b"YCbr" | b"XYZ ") => false,
        _ => true,
    }
}

/// Whether a profile's colors are sRGB's: what most files with a profile have, which are left bit for bit as they are.
fn is_srgb(source: &ColorProfile) -> Result<bool, CmsError> {
    const STEPS: [u8; 5] = [0, 64, 128, 192, 255];
    let mut coded = Vec::new();
    for red in STEPS {
        for green in STEPS {
            for blue in STEPS {
                coded.extend_from_slice(&[red, green, blue]);
            }
        }
    }
    let mut shown = vec![0; coded.len()];
    source
        .create_transform_8bit(Layout::Rgb, &ColorProfile::new_srgb(), Layout::Rgb, options())?
        .transform(&coded, &mut shown)?;
    Ok(coded.iter().zip(&shown).all(|(a, b)| a.abs_diff(*b) <= 1))
}

fn options() -> TransformOptions {
    TransformOptions::default()
}

fn color8(source: &ColorProfile, samples: &mut [u8], layout: Layout) -> Result<(), CmsError> {
    if source.color_space != DataColorSpace::Rgb {
        return Err(CmsError::InvalidProfile);
    }
    if is_srgb(source)? {
        return Ok(());
    }
    let transform = source.create_transform_8bit(layout, &ColorProfile::new_srgb(), layout, options())?;
    in_blocks(samples, channels(layout), &*transform)
}

fn color16(source: &ColorProfile, samples: &mut [u16], layout: Layout) -> Result<(), CmsError> {
    if source.color_space != DataColorSpace::Rgb {
        return Err(CmsError::InvalidProfile);
    }
    if is_srgb(source)? {
        return Ok(());
    }
    let transform = source.create_transform_16bit(layout, &ColorProfile::new_srgb(), layout, options())?;
    in_blocks(samples, channels(layout), &*transform)
}

fn gray8(source: &ColorProfile, samples: &mut [u8], layout: Layout) -> Result<(), CmsError> {
    if source.color_space != DataColorSpace::Gray {
        return Err(CmsError::InvalidProfile);
    }
    let transform = source.create_transform_8bit(layout, &ColorProfile::new_srgb(), colored(layout), options())?;
    gray_in_blocks(samples, channels(layout), &*transform)
}

fn gray16(source: &ColorProfile, samples: &mut [u16], layout: Layout) -> Result<(), CmsError> {
    if source.color_space != DataColorSpace::Gray {
        return Err(CmsError::InvalidProfile);
    }
    let transform = source.create_transform_16bit(layout, &ColorProfile::new_srgb(), colored(layout), options())?;
    gray_in_blocks(samples, channels(layout), &*transform)
}

fn channels(layout: Layout) -> usize {
    match layout {
        Layout::Gray => 1,
        Layout::GrayAlpha => 2,
        Layout::Rgb => 3,
        _ => 4,
    }
}

/// The layout with color that has alpha where `gray` has.
fn colored(gray: Layout) -> Layout {
    match gray {
        Layout::GrayAlpha => Layout::Rgba,
        _ => Layout::Rgb,
    }
}

fn in_blocks<T: Copy + Default>(
    samples: &mut [T],
    channels: usize,
    transform: &(dyn TransformExecutor<T> + Send + Sync),
) -> Result<(), CmsError> {
    let mut converted = vec![T::default(); BLOCK_PIXELS * channels];
    for block in samples.chunks_mut(BLOCK_PIXELS * channels) {
        let out = &mut converted[..block.len()];
        transform.transform(block, out)?;
        block.copy_from_slice(out);
    }
    Ok(())
}

/// Gray samples through a transform to color, whose three numbers are the same for a gray: the second is taken.
fn gray_in_blocks<T: Copy + Default>(
    samples: &mut [T],
    channels: usize,
    transform: &(dyn TransformExecutor<T> + Send + Sync),
) -> Result<(), CmsError> {
    let mut converted = vec![T::default(); BLOCK_PIXELS * (channels + 2)];
    for block in samples.chunks_mut(BLOCK_PIXELS * channels) {
        let out = &mut converted[..block.len() / channels * (channels + 2)];
        transform.transform(block, out)?;
        for (gray, color) in block.chunks_exact_mut(channels).zip(out.chunks_exact(channels + 2)) {
            gray[0] = color[1];
        }
    }
    Ok(())
}
