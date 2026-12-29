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

//! The image module's HEIC reader in a build without the `heic` feature: a HEIC or HEIF is refused, by name.

use ::image::DynamicImage;
use moqui_lib::error::Error as LibError;

pub(super) fn decode(
    _bytes: &[u8],
    _max_side: u32,
    _max_pixels: u64,
    _colors: super::color::Colors,
) -> Result<(DynamicImage, &'static str, Option<Vec<u8>>), LibError> {
    Err(LibError::new(
        "No reader for the image: HEIC and HEIF are not built into this server (the heic feature)",
    ))
}

pub(super) fn sides(_bytes: &[u8]) -> Option<(u32, u32)> {
    None
}
