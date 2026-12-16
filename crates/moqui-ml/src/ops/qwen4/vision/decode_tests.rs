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
use image::codecs::webp::WebPEncoder;
use image::{ExtendedColorType, ImageEncoder};

use super::*;

const NOW: Duration = Duration::ZERO;

fn png(pixels: &[u8], width: u32, height: u32, color: ExtendedColorType) -> Vec<u8> {
    let mut out = Vec::new();
    PngEncoder::new(&mut out)
        .write_image(pixels, width, height, color)
        .unwrap();
    out
}

/// Every kind of pixel is made RGB as the image crate makes it, then put on white.
#[test]
fn each_kind_of_pixel_is_rgb_on_white() {
    let kinds = [
        (ExtendedColorType::L8, 1),
        (ExtendedColorType::La8, 2),
        (ExtendedColorType::Rgb8, 3),
        (ExtendedColorType::Rgba8, 4),
        (ExtendedColorType::L16, 2),
        (ExtendedColorType::La16, 4),
        (ExtendedColorType::Rgb16, 6),
        (ExtendedColorType::Rgba16, 8),
    ];
    for (color, bytes) in kinds {
        let data: Vec<u8> = (0..40 * 30 * bytes).map(|i| (i * 151 % 256) as u8).collect();
        let file = png(&data, 40, 30, color);
        let (got, _) = decode(&file, &ImageLimits::default()).unwrap();
        let wide = image::load_from_memory(&file).unwrap().into_rgba8();
        let on_white = |p: &image::Rgba<u8>| {
            let [r, g, b, a] = p.0.map(u32::from);
            [r, g, b].map(|c| ((c * a + 255 * (255 - a) + 127) / 255) as u8)
        };
        assert!(
            got.rgb == wide.pixels().flat_map(on_white).collect::<Vec<u8>>(),
            "{color:?}"
        );
        assert_eq!((got.width, got.height), (40, 30));
    }
}

/// The most memory a kind of image takes, each copy of it counted, for 1000 by 1000 pixels that are not resampled much.
#[test]
fn every_copy_is_counted() {
    let of = |of_pixel, of_frame, orientation| {
        let limits = ImageLimits::default();
        needed(
            1_000_000,
            1_000_000,
            of_pixel,
            of_frame,
            orientation,
            (1000, 1000),
            &limits,
        )
    };
    use Orientation::{NoTransforms, Rotate180, Rotate90};
    // the pixels beside the first pass of the resampling, or the first beside the second
    let resampled = 3 * (992 * 1000 + 1_000_000);
    assert_eq!(of(3, 0, NoTransforms), resampled);
    assert_eq!(of(3, 0, Rotate90), 6_000_000, "and a turned copy");
    assert_eq!(of(3, 0, Rotate180), resampled, "turned in place");
    assert_eq!(
        of(8, 0, Rotate90),
        8_000_000,
        "16 bit RGBA is made 8 bit RGB in place, then turned"
    );
    assert_eq!(of(1, 0, NoTransforms), resampled);
    assert_eq!(of(3, 9, NoTransforms), 9_000_000, "a progressive JPEG's coefficients");
    assert_eq!(of(4, 15, NoTransforms), 15_000_000, "an animated WebP's canvas");
}

#[test]
fn memory_is_taken_before_an_image_is_read() {
    let file = png(&[9; 64 * 64 * 4], 64, 64, ExtendedColorType::Rgba8);
    let need = {
        let probe = Budget::new(1 << 30);
        let (_, permit) = decode_within(&file, &ImageLimits::default(), &probe, NOW).unwrap();
        // enlarged to 96 by 96
        assert_eq!(permit.bytes(), 3 * (96 * 64 + 96 * 96) + file.len() as u64);
        permit.bytes()
    };
    let read = |limits: &ImageLimits, budget: &Budget| decode_within(&file, limits, budget, NOW).map(|_| ());
    let limits = |memory| ImageLimits {
        memory,
        ..ImageLimits::default()
    };
    let budget = Budget::new(need);
    assert!(read(&limits(need), &budget).is_ok());
    assert!(read(&limits(need - 1), &budget)
        .unwrap_err()
        .to_string()
        .contains("to read: at most"));
    let held = budget.take(1, NOW).unwrap();
    assert!(read(&limits(need), &budget)
        .unwrap_err()
        .to_string()
        .contains("too many images"));
    drop(held);
    assert!(read(&limits(need), &budget).is_ok());
}

/// Half a JPEG would be half grey, and a WebP whose header says 16 by 16 would be decoded at the size it is.
#[test]
fn a_cut_or_lying_file_is_refused() {
    let error = |bytes: &[u8]| {
        decode(bytes, &ImageLimits::default())
            .map(|_| ())
            .unwrap_err()
            .to_string()
    };
    let pixels: Vec<u8> = (0..200 * 150 * 3u64).map(|i| (i * i % 251) as u8).collect();
    let mut jpeg = Vec::new();
    let encoder = JpegEncoder::new(&mut jpeg);
    encoder.write_image(&pixels, 200, 150, ExtendedColorType::Rgb8).unwrap();
    assert!(decode(&jpeg, &ImageLimits::default()).is_ok());
    assert!(error(&jpeg[..jpeg.len() / 2]).contains("the file is cut"));
    assert!(error(&jpeg[..jpeg.len() - 1]).contains("the file is cut"));

    let mut webp = Vec::new();
    let encoder = WebPEncoder::new_lossless(&mut webp);
    encoder.write_image(&pixels, 200, 150, ExtendedColorType::Rgb8).unwrap();
    assert!(decode(&webp, &ImageLimits::default()).is_ok());
    assert!(error(&webp[..webp.len() / 2]).contains("does not read"));
    // an extended header of 16 by 16 before the same bitstream
    let mut lying = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\0\0\0\0\x0f\0\0\x0f\0\0".to_vec();
    lying.extend(&webp[12..]);
    let length = lying.len() as u32 - 8;
    lying[4..8].copy_from_slice(&length.to_le_bytes());
    assert!(error(&lying).contains("says it is 16 by 16 pixels, and holds one of 200 by 150"));
}
