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

//! The HEIC reader on small fixtures (testdata/heic, their sources and licences in its NOTICE).

use std::collections::BTreeMap;
use std::io::Cursor;

use ::image::{GenericImageView, ImageFormat};
use moqui_lib::object::Value;

use super::super::color::{rgba_to_srgb, Colors, BLOCK_PIXELS};
use super::super::{
    convert_image, decode, encode_image, image_reader_file_suffixes, image_reader_mime_types,
    image_writer_file_suffixes, image_writer_mime_types, is_heif, jpeg_rendition, written_format, MAX_INPUT_PIXELS,
    MAX_INPUT_SIDE,
};
use super::decode as heic_decode;

/// A 2x2 grid of 512 px tiles, as an iPhone lays out a photo.
const CHECKER: &[u8] = include_bytes!("testdata/heic/checker-1024.heic");
/// 10-bit 4:2:2, a grid.
const TEN_BIT: &[u8] = include_bytes!("testdata/heic/grid-422-10bit.heic");
/// An alpha plane.
const ALPHA: &[u8] = include_bytes!("testdata/heic/RGBA_8__29x100.heif");
/// `irot` 3 and `imir` with an odd `clap`: 33x17 coded, 17x33 shown.
const TURNED: &[u8] = include_bytes!("testdata/heic/transforms-odd.heic");

#[test]
fn a_grid_decodes_at_its_size() {
    assert!(is_heif(CHECKER));
    let (image, suffix) = decode(CHECKER).unwrap();
    assert_eq!(suffix, "heic");
    assert_eq!(image.dimensions(), (1024, 1024));
    assert!(!image.color().has_alpha());
    // a checker board: not one color
    let rgb = image.to_rgb8();
    let first = *rgb.get_pixel(0, 0);
    assert!(rgb
        .pixels()
        .any(|pixel| pixel.0.iter().zip(first.0).any(|(a, b)| a.abs_diff(b) > 64)));
}

#[test]
fn a_10_bit_image_decodes_to_8_bits() {
    assert_eq!(heifer::read_info(TEN_BIT).unwrap().bit_depth, 10);
    let (image, _) = decode(TEN_BIT).unwrap();
    assert_eq!(image.dimensions(), (192, 128));
    assert!(matches!(image, ::image::DynamicImage::ImageRgb8(_)));
}

#[test]
fn an_alpha_plane_is_kept() {
    let (image, suffix) = decode(ALPHA).unwrap();
    assert_eq!(image.dimensions(), (29, 100));
    assert!(image.color().has_alpha());
    assert!(suffix == "heif" || suffix == "heic", "{suffix}");
    assert!(
        image.to_rgba8().pixels().any(|pixel| pixel[3] < 255),
        "some pixel is not opaque"
    );
}

/// heifer applies the crop, the rotation and the mirror; the size is the shown one, and the EXIF orientation is not
/// applied again (the pixels are not compared: decoders differ by one pixel in an odd crop, M0a).
#[test]
fn irot_and_imir_turn_the_image() {
    let info = heifer::read_info(TURNED).unwrap();
    assert_eq!((info.width, info.height), (17, 33));
    let (image, _) = decode(TURNED).unwrap();
    assert_eq!(image.dimensions(), (17, 33));
}

/// The box around the `mdat`: its offset and size.
fn mdat(bytes: &[u8]) -> (usize, usize) {
    let mut at = 0;
    while at + 8 <= bytes.len() {
        let size = u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        if &bytes[at + 4..at + 8] == b"mdat" {
            return (at, size);
        }
        at += size.max(8);
    }
    panic!("no mdat");
}

#[test]
fn a_truncated_file_is_a_clean_error() {
    let (at, size) = mdat(CHECKER);
    for cut in [200, at + size / 2, CHECKER.len() - 1] {
        let err = decode(&CHECKER[..cut]).unwrap_err();
        assert!(
            err.message().starts_with("Could not read image"),
            "cut at {cut}: {}",
            err.message()
        );
    }
    // not even a box
    assert!(decode(b"\0\0\0\x18ftypheic").is_err());
}

/// The size is read and checked before any pixel is decoded (SEC-SCR-85): a limit below the checker's 1024x1024 refuses
/// it with the module's own message, not the decoder's.
#[test]
fn an_image_past_the_limits_is_refused_before_its_decode() {
    let err = heic_decode(CHECKER, MAX_INPUT_SIDE, 1000, Colors::Srgb).unwrap_err();
    assert!(
        err.message().contains("1024x1024 is more than 1000 pixels"),
        "{}",
        err.message()
    );
    let err = heic_decode(CHECKER, 512, MAX_INPUT_PIXELS, Colors::Srgb).unwrap_err();
    assert!(err.message().contains("past 512 pixels a side"), "{}", err.message());
    assert!(heic_decode(CHECKER, MAX_INPUT_SIDE, MAX_INPUT_PIXELS, Colors::Srgb).is_ok());
}

/// A HEVC brand is read by heifer; an AVIF, which is `mif1` too, is not.
#[test]
fn the_brand_decides_the_reader() {
    let ftyp = |major: &[u8; 4], compatible: &[&[u8; 4]]| {
        let mut bytes = (u32::try_from(16 + 4 * compatible.len()).unwrap())
            .to_be_bytes()
            .to_vec();
        bytes.extend_from_slice(b"ftyp");
        bytes.extend_from_slice(major);
        bytes.extend_from_slice(&[0, 0, 0, 0]);
        for brand in compatible {
            bytes.extend_from_slice(*brand);
        }
        bytes
    };
    assert!(is_heif(&ftyp(b"heic", &[b"mif1"])));
    assert!(is_heif(&ftyp(b"heix", &[])));
    assert!(is_heif(&ftyp(b"msf1", &[b"hevc"])));
    assert!(is_heif(&ftyp(b"mif1", &[b"mif1", b"heic"])));
    // a 64-bit size: 1, then the size after the type
    let mut large = 1u32.to_be_bytes().to_vec();
    large.extend_from_slice(b"ftyp");
    large.extend_from_slice(&32u64.to_be_bytes());
    large.extend_from_slice(b"mif1\0\0\0\0mif1heic");
    assert!(is_heif(&large));
    assert!(!is_heif(&large[..12]), "a 64-bit size cut short");
    assert!(!is_heif(&ftyp(b"mif1", &[b"mif1", b"avif", b"miaf"])));
    assert!(!is_heif(&ftyp(b"avif", &[b"mif1"])));
    assert!(!is_heif(&ftyp(b"isom", &[b"mp41"])));
    assert!(!is_heif(b"\x89PNG\r\n\x1a\n"));
    assert!(!is_heif(b"\0\0"));
}

fn listed(out: BTreeMap<String, Value>) -> Vec<String> {
    match out.into_values().next() {
        Some(Value::List(items)) => items.iter().map(moqui_lib::object::to_plain_string).collect(),
        other => panic!("{other:?}"),
    }
}

/// HEIC and HEIF are read and never written: the reader lists name them, the writer lists do not, and a write in a
/// HEIC's own format is a jpg (a png with alpha).
#[test]
fn a_heic_is_never_the_format_written() {
    let facade = crate::testing::open();
    let readers = listed(image_reader_file_suffixes(&BTreeMap::new(), &facade).unwrap());
    let writers = listed(image_writer_file_suffixes(&BTreeMap::new(), &facade).unwrap());
    assert!(readers.iter().any(|suffix| suffix == "heic") && readers.iter().any(|suffix| suffix == "heif"));
    assert!(!writers.iter().any(|suffix| suffix.starts_with("hei")), "{writers:?}");
    let reader_types = listed(image_reader_mime_types(&BTreeMap::new(), &facade).unwrap());
    let writer_types = listed(image_writer_mime_types(&BTreeMap::new(), &facade).unwrap());
    assert!(reader_types.iter().any(|kind| kind == "image/heic-sequence"));
    assert!(!writer_types.iter().any(|kind| kind.starts_with("image/hei")));

    let (opaque, input) = decode(CHECKER).unwrap();
    assert_eq!(written_format(&input, &opaque), "jpg");
    let (clear, input) = decode(ALPHA).unwrap();
    assert_eq!(written_format(&input, &clear), "png");
    // asked for a heic, it falls back to the input's format, which is written as a jpg
    let (location, bytes) = encode_image(&opaque, "runtime://tmp/a.heic", "heic", "heic", true).unwrap();
    assert_eq!(location, "runtime://tmp/a.jpg");
    assert_eq!(::image::guess_format(&bytes).unwrap(), ImageFormat::Jpeg);

    // convert#Image of a HEIC, asked for heic: the original and the thumbnail as jpgs, each under the retry's name
    let dir = std::env::temp_dir().join(format!("moqui-image-heic-{}", std::process::id()));
    let ctx = crate::context::ExecutionContextFactory::test_context();
    let _entered = ctx.enter();
    let original = format!("file:{}", dir.join("photo_Original.heic").display());
    let thumbnail = format!("file:{}", dir.join("photo_Thumbnail.heic").display());
    let mut parameters = BTreeMap::new();
    parameters.insert("inputImageStream".to_string(), Value::Bytes(CHECKER.to_vec()));
    parameters.insert("outputImageFormat".to_string(), Value::string("heic"));
    parameters.insert("outputResourceReferenceOriginal".to_string(), Value::string(&original));
    parameters.insert(
        "outputResourceReferenceThumbnail".to_string(),
        Value::string(&thumbnail),
    );
    let out = convert_image(&parameters, &facade).unwrap();
    for (key, name, width) in [
        ("contentLocationOriginal", "photo_Original.jpg", 1024),
        ("contentLocationThumbnail", "photo_Thumbnail.jpg", 165),
    ] {
        let written = format!("file:{}", dir.join(name).display());
        assert_eq!(out.get(key), Some(&Value::String(written)), "{key}");
        let bytes = std::fs::read(dir.join(name)).unwrap();
        assert_eq!(::image::guess_format(&bytes).unwrap(), ImageFormat::Jpeg, "{name}");
        assert_eq!(decode(&bytes).unwrap().0.width(), width, "{name}");
    }
    assert!(!dir.join("photo_Original.heic").exists(), "no jpeg under a .heic name");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The chat rendition: a JPEG, its longest side capped, with no EXIF; alpha on white.
#[test]
fn a_rendition_is_a_capped_jpeg_with_no_exif() {
    let rendition = jpeg_rendition(CHECKER, 256).unwrap();
    assert_eq!((rendition.width, rendition.height), (256, 256));
    assert_eq!(::image::guess_format(&rendition.jpeg).unwrap(), ImageFormat::Jpeg);
    assert!(!rendition.jpeg.windows(6).any(|window| window == b"Exif\0\0"));
    let mut decoder = ::image::codecs::jpeg::JpegDecoder::new(Cursor::new(&rendition.jpeg)).unwrap();
    assert_eq!(::image::ImageDecoder::exif_metadata(&mut decoder).unwrap(), None);
    // a small one keeps its size
    let small = jpeg_rendition(ALPHA, 2560).unwrap();
    assert_eq!((small.width, small.height), (29, 100));
}

/// A sequence decodes on the caller's thread alone, which turns heifer's parallel sequence decode (detached threads
/// that outlive the call) off; a still image on two scoped threads. The memory limit leaves the pixel limit the one
/// that applies at 8 and at 16 bits.
#[test]
fn a_sequence_decodes_on_one_thread() {
    let sequence = super::decode_options(MAX_INPUT_PIXELS, true);
    assert_eq!(sequence.max_threads, 1);
    assert_eq!(sequence.max_pixels, MAX_INPUT_PIXELS);
    assert_eq!(sequence.max_memory_bytes / 24, MAX_INPUT_PIXELS);
    let still = super::decode_options(MAX_INPUT_PIXELS, false);
    assert_eq!(still.max_threads, super::STILL_THREADS);
    assert_eq!(still.max_memory_bytes / 12, MAX_INPUT_PIXELS);
}

/// The ICC transform a block at a time gives what one over the whole canvas gives, and an opaque image packs to RGB
/// in place.
#[test]
fn the_profile_is_applied_in_blocks() {
    let profile = moxcms::ColorProfile::new_display_p3().encode().unwrap();
    let pixels = BLOCK_PIXELS * 2 + 7;
    let coded: Vec<u8> = (0..pixels * 4).map(|at| (at * 37 % 251) as u8).collect();
    let mut blocks = coded.clone();
    rgba_to_srgb(&mut blocks, &profile);
    let whole = moxcms::ColorProfile::new_display_p3()
        .create_transform_8bit(
            moxcms::Layout::Rgba,
            &moxcms::ColorProfile::new_srgb(),
            moxcms::Layout::Rgba,
            moxcms::TransformOptions::default(),
        )
        .unwrap();
    let mut expected = vec![0u8; coded.len()];
    whole.transform(&coded, &mut expected).unwrap();
    assert_eq!(blocks, expected);
    assert_ne!(blocks, coded, "P3 is not sRGB");
    let rgb = super::rgba_to_rgb(vec![1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255]);
    assert_eq!(rgb, [1, 2, 3, 4, 5, 6, 7, 8, 9]);
}
