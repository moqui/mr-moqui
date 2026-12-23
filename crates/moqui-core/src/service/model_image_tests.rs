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
//! Images for a model: their size, and what they are encoded as.

use super::*;

#[test]
fn an_image_is_scaled_by_its_long_side_only_when_it_is_over_the_limit() {
    assert_eq!(fitted(1200, 800, 1568), (1200, 800));
    assert_eq!(fitted(1920, 1080, 1568), (1568, 882));
    assert_eq!(fitted(1080, 1920, 1568), (882, 1568));
    assert_eq!(fitted(30_000, 2, 1568), (1568, 1));
    assert_eq!(fitted(0, 0, 0), (1, 1));
}

/// A screen stays a PNG, upright, scaled and with no metadata; one whose PNG is large is a JPEG, and a JPEG stays one.
#[cfg(feature = "image")]
#[test]
fn a_screenshot_stays_lossless_and_a_photo_is_a_jpeg() {
    use ::image::{DynamicImage, ImageFormat, RgbaImage};
    use std::io::Cursor;

    let mut screen = RgbaImage::from_pixel(400, 200, ::image::Rgba([255, 255, 255, 255]));
    for x in 40..360 {
        screen.put_pixel(x, 100, ::image::Rgba([0, 0, 0, 255]));
        // a transparent line is white to the model
        screen.put_pixel(x, 150, ::image::Rgba([0, 0, 0, 0]));
    }
    let screen = DynamicImage::ImageRgba8(screen);
    let written = |format: ImageFormat, image: &DynamicImage| {
        let mut out = Cursor::new(Vec::new());
        image.write_to(&mut out, format).unwrap();
        out.into_inner()
    };
    let png = written(ImageFormat::Png, &screen);
    let kept = render(&png, 1568).unwrap();
    assert_eq!((kept.media_type, kept.width, kept.height), ("image/png", 400, 200));
    let pixels = ::image::load_from_memory(&kept.bytes).unwrap().to_rgb8();
    assert_eq!(pixels.get_pixel(100, 100).0, [0, 0, 0]);
    assert_eq!(pixels.get_pixel(100, 150).0, [255, 255, 255]);
    let small = render(&png, 100).unwrap();
    assert_eq!((small.media_type, small.width, small.height), ("image/png", 100, 50));
    assert_eq!(render(&png, 100).unwrap(), small, "the same each time");

    // past the size a PNG may have, and from a JPEG
    let lossy = render_with(&png, 1568, 10).unwrap();
    assert_eq!(lossy.media_type, "image/jpeg");
    assert!(lossy.bytes.starts_with(&[0xff, 0xd8]));
    let photo = render(
        &written(ImageFormat::Jpeg, &DynamicImage::ImageRgb8(screen.to_rgb8())),
        1568,
    )
    .unwrap();
    assert_eq!(photo.media_type, "image/jpeg");

    assert!(matches!(render(b"not an image", 1568), Err(RenderError::Refused(_))));
}

#[cfg(not(feature = "image"))]
#[test]
fn a_build_with_no_decoder_says_so() {
    assert!(render(b"", 1568).unwrap_err().to_string().contains("image feature"));
}

/// Reading a size holds little: a color profile of zeros, some kilobytes in the file, would be inflated whole.
#[cfg(feature = "image")]
#[test]
fn a_size_is_read_without_a_profile_that_inflates() {
    use ::image::{codecs::png::PngEncoder, ExtendedColorType, ImageDecoder, ImageEncoder};

    let written = |profile: usize| {
        let mut out = Vec::new();
        let mut encoder = PngEncoder::new(&mut out);
        encoder.set_icc_profile(vec![0; profile]).unwrap();
        encoder.write_image(&[0; 48], 4, 4, ExtendedColorType::Rgb8).unwrap();
        out
    };
    let held = |file: &[u8]| header(file).unwrap().icc_profile().unwrap().map(|p| p.len());
    let (small, large) = (written(4096), written(20 << 20));
    assert!(large.len() < 1 << 20);
    assert_eq!((held(&small), held(&large)), (Some(4096), None));
    assert_eq!((size_of(&small), size_of(&large)), (Some((4, 4)), Some((4, 4))));
}
