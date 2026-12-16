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

use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder};
use sha2::{Digest, Sha256};

use crate::tensor::DType;

use super::{prepare, prepare_rgb, target_grid, ImageLimits, MOST_TOKENS, TOKEN_SIDE};

const LIMITS: ImageLimits = ImageLimits {
    bytes: 1 << 20,
    pixels: 4_000_000,
    side: 30_000,
    memory: 64 << 20,
    min_tokens: 8,
    max_tokens: 46 * 46,
};

/// An image with edges everywhere, so that the filter's negative weights and the clamps count.
fn pattern(width: usize, height: usize) -> Vec<u8> {
    let at = |x: usize, y: usize, c: usize| ((x * 7 + y * 13 + c * 50 + (x * y) % 31 * 3) % 256) as u8;
    (0..height * width * 3)
        .map(|i| at(i / 3 % width, i / 3 / width, i % 3))
        .collect()
}

/// The hashes are of llama.cpp's prepared pixels for the same images: one enlarged to the least tokens, one wider and
/// lower, one shrunk to the most.
#[test]
fn resampling_gives_llama_cpps_pixels() {
    let recorded = [
        (
            100,
            70,
            (3, 4),
            "2ac48483be74bc0631b21e973f948279df91fbf908b1e1f66d2718d3237ccfa3",
        ),
        (
            150,
            130,
            (4, 5),
            "8af726967c34fae92b8fcef887502c604e5a57565a68df06e782ef24f4cf77fa",
        ),
        (
            1900,
            1400,
            (39, 53),
            "a9f6c83510ead5c16adb0a1d1adbaaf6d6bc3e3b4795a6f3d0529f318b263096",
        ),
    ];
    for (width, height, grid, want) in recorded {
        let image = prepare_rgb(pattern(width, height), width, height, &LIMITS).unwrap();
        assert_eq!(image.grid(), grid, "{width} by {height}");
        let hash: String = Sha256::digest(image.rgb().2)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(hash, want, "{width} by {height}");
    }
}

/// llama.cpp's grids for images of these sizes.
#[test]
fn sizes_are_llama_cpps() {
    let recorded = [
        ((640, 480), (15, 20)),
        ((1920, 1080), (34, 60)),
        ((3840, 2160), (34, 61)),
        ((4032, 3024), (39, 53)),
        ((1472, 1472), (46, 46)),
        ((300, 2000), (62, 9)),
        ((30000, 100), (2, 796)),
        // halves to even, and the least tokens
        ((272, 240), (8, 8)),
        ((80, 80), (3, 3)),
        ((112, 16), (2, 8)),
        ((1, 239), (44, 1)),
        ((1, 1), (3, 3)),
    ];
    for ((width, height), grid) in recorded {
        assert_eq!(target_grid(width, height, &LIMITS), grid, "{width} by {height}");
    }
}

#[test]
fn no_image_is_over_its_tokens() {
    for max_tokens in [0, 1, 7, 64, 2116, usize::MAX] {
        let limits = ImageLimits { max_tokens, ..LIMITS };
        for (width, height) in [(1, 1), (1, 30_000), (30_000, 10), (30_000, 130), (2000, 2000), (33, 31)] {
            let (rows, cols) = target_grid(width, height, &limits);
            let most = max_tokens.clamp(1, MOST_TOKENS);
            assert!(
                rows * cols >= 1 && rows * cols <= most,
                "{width} by {height} at {max_tokens}: {rows} by {cols}"
            );
        }
    }
}

fn png(pixels: &[u8], width: u32, height: u32, color: ExtendedColorType) -> Vec<u8> {
    let mut out = Vec::new();
    PngEncoder::new(&mut out)
        .write_image(pixels, width, height, color)
        .unwrap();
    out
}

#[test]
fn an_image_is_refused_before_it_is_decoded() {
    let error = |bytes: &[u8], limits: &ImageLimits| prepare(bytes, limits).unwrap_err().to_string();
    let small = png(&pattern(64, 64), 64, 64, ExtendedColorType::Rgb8);
    assert!(prepare(&small, &LIMITS).is_ok());
    assert!(error(
        &small,
        &ImageLimits {
            bytes: small.len() - 1,
            ..LIMITS
        }
    )
    .contains("bytes is too large"));
    assert!(error(
        &small,
        &ImageLimits {
            pixels: 64 * 63,
            ..LIMITS
        }
    )
    .contains("too large"));
    assert!(error(b"not an image", &LIMITS).contains("not a PNG"));
    // a format the crate reads and an image here may not be
    assert!(error(b"II*\0\x08\0\0\0\0\0", &LIMITS).contains("not a PNG"));
    assert!(error(&small[..small.len() / 2], &LIMITS).contains("does not read"));
    assert!(prepare_rgb(vec![0; 10], 64, 64, &LIMITS).is_err());
    assert!(prepare_rgb(Vec::new(), 0, 64, &LIMITS).is_err());

    // a few bytes that say they are 29,000 by 29,000 pixels (a PNG's IHDR, its checksum made again)
    let mut bomb = small.clone();
    bomb[16..20].copy_from_slice(&29_000u32.to_be_bytes());
    bomb[20..24].copy_from_slice(&29_000u32.to_be_bytes());
    let crc = crc32(&bomb[12..29]);
    bomb[29..33].copy_from_slice(&crc.to_be_bytes());
    assert!(error(&bomb, &LIMITS).contains("29000 by 29000 pixels is too large"));
}

fn crc32(bytes: &[u8]) -> u32 {
    let step = |crc: u32, _: i32| {
        if crc & 1 == 1 {
            (crc >> 1) ^ 0xedb8_8320
        } else {
            crc >> 1
        }
    };
    !bytes
        .iter()
        .fold(!0u32, |crc, b| (0..8).fold(crc ^ u32::from(*b), step))
}

#[test]
fn what_is_transparent_is_white() {
    let side = 4 * TOKEN_SIDE;
    // black: opaque, half and not at all, in turn
    let alphas = [255, 128, 0];
    let pixels: Vec<u8> = (0..side * side).flat_map(|i| [0, 0, 0, alphas[i % 3]]).collect();
    let image = prepare(
        &png(&pixels, side as u32, side as u32, ExtendedColorType::Rgba8),
        &LIMITS,
    )
    .unwrap();
    let want: Vec<u8> = (0..side * side).flat_map(|i| [[0, 127, 255][i % 3]; 3]).collect();
    assert!(image.rgb().2 == want);
}

#[test]
fn a_photo_is_upright() {
    let (width, height) = (5 * TOKEN_SIDE, 3 * TOKEN_SIDE);
    // the left half dark, the right half light
    let pixels: Vec<u8> = (0..width * height * 3)
        .map(|i| if i / 3 % width < width / 2 { 20 } else { 230 })
        .collect();
    // EXIF's orientation 6: the camera was turned, so the picture is turned a quarter clockwise to see it
    let exif = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0".to_vec();
    let mut bytes = Vec::new();
    let mut encoder = JpegEncoder::new(&mut bytes);
    encoder.set_exif_metadata(exif).unwrap();
    encoder
        .write_image(&pixels, width as u32, height as u32, ExtendedColorType::Rgb8)
        .unwrap();
    let image = prepare(&bytes, &LIMITS).unwrap();
    assert_eq!(image.grid(), (5, 3));
    let (w, h, rgb) = image.rgb();
    let at = |x: usize, y: usize| rgb[(y * w + x) * 3];
    assert!(at(0, 0) < 40 && at(w - 1, 0) < 40, "the left is now the top");
    assert!(at(0, h - 1) > 210 && at(w - 1, h - 1) > 210, "and the right the bottom");
}

#[test]
fn an_images_hash_is_its_pixels_its_shape_its_tower_and_the_towers_dtype() {
    let side = 4 * TOKEN_SIDE;
    let of = |pixels: Vec<u8>, w: usize, h: usize| prepare_rgb(pixels, w, h, &LIMITS).unwrap();
    let image = of(vec![9; side * side * 3], side, side);
    let (f32, f16) = (DType::F32, DType::F16);
    let hash = image.hash(&[1; 32], f32);
    assert_eq!(hash, of(vec![9; side * side * 3], side, side).hash(&[1; 32], f32));
    assert_ne!(hash, image.hash(&[2; 32], f32), "another tower");
    assert_ne!(hash, image.hash(&[1; 32], f16), "another dtype");
    assert_ne!(
        hash,
        of(vec![9; side * side * 3], side * 2, side / 2).hash(&[1; 32], f32),
        "another shape"
    );
    let mut other = vec![9; side * side * 3];
    other[100] = 10;
    assert_ne!(hash, of(other, side, side).hash(&[1; 32], f32), "another pixel");
}
