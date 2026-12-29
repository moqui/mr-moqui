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

use std::sync::Arc;

use super::super::super::source::MemorySource;
use super::super::{Refusal, Rules};
use super::*;

fn of_bytes(bytes: &[u8]) -> Pixels {
    of(&bytes[..bytes.len().min(512)], &MemorySource::new(bytes.to_vec()))
}

fn container(name: &[u8], body: &[u8]) -> Vec<u8> {
    [&u32::try_from(body.len() + 8).unwrap().to_be_bytes(), name, body].concat()
}

/// A picture of a brand with an `ispe` for each size.
fn heif_of(brand: &[u8], sizes: &[(u32, u32)]) -> Vec<u8> {
    let sizes: Vec<u8> = sizes
        .iter()
        .flat_map(|(width, height)| {
            container(
                b"ispe",
                &[&[0; 4][..], &width.to_be_bytes(), &height.to_be_bytes()].concat(),
            )
        })
        .collect();
    let properties = container(b"iprp", &container(b"ipco", &sizes));
    let meta = [&[0; 4][..], &container(b"hdlr", &[0; 24]), &properties].concat();
    [
        container(b"ftyp", &[brand, &[0; 4], b"mif1"].concat()),
        container(b"meta", &meta),
        container(b"mdat", b"pixels"),
    ]
    .concat()
}

fn rules(most: u64) -> Rules {
    Rules {
        refuse_archive_links: false,
        remove_image_metadata: false,
        image_max_pixels: Some(most),
    }
}

/// v5.0.0-5.2.6 (docs/security/proofs/V5-File-Handling.md): with the rule on, a picture of more pixels than it takes is
/// refused by its header, one of as many is kept as it came, one whose size cannot be read is refused, and a file that is
/// no picture is not asked.
#[test]
fn a_picture_of_too_many_pixels_is_refused_from_its_header() {
    let check = |most: u64, bytes: &[u8]| {
        let content: Arc<dyn ByteSource> = Arc::new(MemorySource::new(bytes.to_vec()));
        rules(most).check(&content)
    };
    // 50,000 by 50,000 in a hundred bytes
    let bomb = [
        super::super::PNG_MAGIC,
        &container(b"IHDR", &[0, 0, 0xc3, 0x50, 0, 0, 0xc3, 0x50, 8, 6, 0, 0, 0]),
    ]
    .concat();
    // the length of a png's chunk is without its name
    assert_eq!(of_bytes(&bomb), Pixels::Count(2_500_000_000));
    assert_eq!(check(64_000_000, &bomb), Err(Refusal::Pixels(64_000_000)));
    assert_eq!(check(2_500_000_000, &bomb), Ok(None));
    assert_eq!(check(2_499_999_999, &bomb), Err(Refusal::Pixels(2_499_999_999)));
    assert_eq!(
        check(64_000_000, &bomb[..20]),
        Err(Refusal::Pixels(64_000_000)),
        "cut short"
    );
    for other in [
        &b"%PDF-1.7"[..],
        b"BMW and other makes",
        b"",
        b"\0\0\0\x18ftypisom\0\0\0\0",
    ] {
        assert_eq!(check(1, other), Ok(None), "{other:?}");
    }
}

/// A picture is one by what its readers go by: any brand it is compatible with, and a bmp whatever its spare bytes hold.
#[test]
fn a_picture_that_does_not_look_like_one_at_first_is_measured() {
    assert_eq!(of_bytes(&heif_of(b"MA1A", &[(4000, 3000)])), Pixels::Count(12_000_000));
    assert_eq!(of_bytes(&heif_of(b"zzzz", &[(4000, 3000)])), Pixels::Count(12_000_000));
    let bmp = [
        &b"BM"[..],
        &[0x36, 0, 0, 0, 1, 2, 3, 4, 0x36, 0, 0, 0, 40, 0, 0, 0],
        &4000_u32.to_le_bytes(),
        &3000_u32.to_le_bytes(),
    ]
    .concat();
    assert_eq!(of_bytes(&bmp), Pixels::Count(12_000_000));
}

/// The size is the one the decoders of the image module find, in each kind they write.
#[cfg(feature = "image")]
#[test]
fn the_size_of_each_kind_is_what_its_decoder_reads() {
    use image::ImageFormat::{Bmp, Gif, Jpeg, Png, Tiff, WebP};
    let picture = image::DynamicImage::new_rgb8(301, 7);
    for format in [Bmp, Gif, Jpeg, Png, Tiff, WebP] {
        let mut out = std::io::Cursor::new(Vec::new());
        picture.write_to(&mut out, format).unwrap();
        let bytes = out.into_inner();
        assert_eq!(of_bytes(&bytes), Pixels::Count(301 * 7), "{format:?}");
        // a gif's sides are its bytes 6 to 10
        let cut = if format == Gif { 9 } else { 13 };
        assert_eq!(of_bytes(&bytes[..cut]), Pixels::Unread, "{format:?} cut short");
    }
}

/// What a header may do to be read as smaller than it is, or to be read for ever.
#[test]
fn a_size_said_late_or_twice_is_found_and_a_loop_ends() {
    // a jpeg's frame after a long segment, fill bytes and a table that is no frame
    let frame = [0xff, 0xc2, 0, 11, 8, 0x4e, 0x20, 0x75, 0x30, 1, 1, 0x11, 0];
    let long = [vec![0xff, 0xe1, 0xff, 0xff], vec![0; 0xfffd]].concat();
    let table = [0xff, 0xc4, 0, 4, 0, 0];
    let jpeg = [&[0xff, 0xd8][..], &long, &[0xff, 0xff], &table, &frame].concat();
    assert_eq!(of_bytes(&jpeg), Pixels::Count(30_000 * 20_000));
    assert_eq!(
        of_bytes(&[&[0xff, 0xd8][..], &[0xff, 0xda, 0, 2], &frame].concat()),
        Pixels::Unread,
        "no frame before the scan"
    );
    let flat = [&[0xff, 0xd8][..], &frame[..5], &[0, 0], &frame[7..]].concat();
    assert_eq!(
        of_bytes(&flat),
        Pixels::Unread,
        "a height that is told after the picture"
    );
    // a tiff's second page is the large one; a chain that comes back to its start ends
    let page = |width: u16, height: u16, next: u32| {
        let entry = |tag: u16, value: u16| {
            [
                &tag.to_le_bytes()[..],
                &3u16.to_le_bytes(),
                &1u32.to_le_bytes(),
                &value.to_le_bytes(),
                &[0, 0],
            ]
            .concat()
        };
        [
            &2u16.to_le_bytes()[..],
            &entry(256, width),
            &entry(257, height),
            &next.to_le_bytes(),
        ]
        .concat()
    };
    let tiff = |next: u32| [b"II*\0\x08\0\0\0".to_vec(), page(2, 3, 38), page(40_000, 50_000, next)].concat();
    assert_eq!(of_bytes(&tiff(0)), Pixels::Count(2_000_000_000));
    assert_eq!(of_bytes(&tiff(8)), Pixels::Unread);
    // a heic of a picture and its thumbnail, an avif, and boxes that say more than there is
    assert_eq!(
        of_bytes(&heif_of(b"heic", &[(160, 120), (9_000, 8_000)])),
        Pixels::Count(72_000_000)
    );
    assert_eq!(of_bytes(&heif_of(b"avif", &[(30, 20)])), Pixels::Count(600));
    assert_eq!(of_bytes(&heif_of(b"heic", &[])), Pixels::Unread);
    let whole = heif_of(b"heic", &[(160, 120)]);
    assert_eq!(of_bytes(&whole[..whole.len() - 1]), Pixels::Unread);
}
