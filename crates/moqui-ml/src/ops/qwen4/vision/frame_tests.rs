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

use super::*;

fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = [&kind[..], &(data.len() as u32).to_le_bytes(), data].concat();
    out.resize(out.len().next_multiple_of(2), 0);
    out
}

/// The first bytes of a lossy bitstream of `width` by `height`.
fn lossy(width: u16, height: u16) -> Vec<u8> {
    let start = [0, 0, 0, 0x9d, 0x01, 0x2a];
    chunk(
        b"VP8 ",
        &[&start[..], &width.to_le_bytes(), &height.to_le_bytes()].concat(),
    )
}

#[test]
fn a_webps_frames_say_their_size() {
    let file = |chunks: &[Vec<u8>]| [&b"RIFF____WEBP"[..], &chunks.concat()].concat();
    let of = |chunks: &[Vec<u8>]| webp(&file(chunks));
    assert_eq!(of(&[lossy(640, 480)]).size, Some((640, 480)));
    let lossless = chunk(b"VP8L", &[&[0x2f][..], &(299u32 | 199 << 14).to_le_bytes()].concat());
    assert_eq!(of(std::slice::from_ref(&lossless)).size, Some((300, 200)));
    // after a header and chunks that say nothing, with transparency
    let parts = [
        chunk(b"VP8X", &[0; 10]),
        chunk(b"ICCP", &[0; 7]),
        chunk(b"ALPH", &[0; 3]),
        lossy(14_000, 9),
    ];
    assert_eq!(
        of(&parts),
        Frame {
            size: Some((14_000, 9)),
            bytes: 11
        }
    );
    // in the second frame of an animation, and in a chunk after one whose own chunks do not add up
    let animated = |inner: &[u8]| chunk(b"ANMF", &[&[0; 16][..], inner].concat());
    let parts = [animated(&lossless), animated(&lossy(5, 14_000))];
    assert_eq!(
        of(&parts),
        Frame {
            size: Some((300, 14_000)),
            bytes: 15
        }
    );
    let odd = animated(&[&b"JUNK"[..], &u32::MAX.to_le_bytes()].concat());
    assert_eq!(of(&[odd, lossy(9_000, 9_000)]).size, Some((9_000, 9_000)));
    // frames in frames, which a file of 20 MB has room for half a million of
    let mut deep = Vec::new();
    for _ in 0..1000 {
        deep = animated(&deep);
    }
    assert_eq!(of(&[deep]).size, Some((0, 0)));
}

#[test]
fn a_gifs_first_frame_says_its_size() {
    // a screen of 1 by 1 with a table of 4 colors, a comment, then a frame
    let mut bytes = b"GIF89a\x01\0\x01\0\x81\0\0".to_vec();
    bytes.extend([0; 12]);
    bytes.extend(b"\x21\xfe\x03abc\x02de\0\x2c\0\0\0\0");
    bytes.extend([11_000u16.to_le_bytes(), 300u16.to_le_bytes()].concat());
    assert_eq!(gif(&bytes).unwrap().size, Some((11_000, 300)));
    bytes.truncate(bytes.len() - 1);
    assert_eq!(gif(&bytes), None);
}

#[test]
fn a_jpeg_is_read_to_its_end() {
    let frame = |kind: u8| [&[0xff, kind, 0, 17, 8, 1, 0, 1, 0, 3][..], &[0; 9]].concat();
    let scan = |components: u8| [&[0xff, 0xda, 0, 3, components][..], b"data\xff\0data\xff\xd3data"].concat();
    // a thumbnail in its metadata, end and all, is not its own
    let thumbnail = b"\xff\xe1\0\x08\xff\xd8\xff\xd9ab".to_vec();
    let of = |parts: &[Vec<u8>]| jpeg(&[&[0xff, 0xd8][..], &parts.concat()].concat()).map(|f| f.bytes);
    let end = b"\xff\xff\xd9".to_vec();
    assert_eq!(of(&[thumbnail.clone(), frame(0xc0), scan(3), end.clone()]), Ok(3));
    assert_eq!(
        of(&[frame(0xc2), scan(3), scan(1), end.clone()]),
        Ok(9),
        "coefficients kept between scans"
    );
    assert_eq!(
        of(&[frame(0xc0), scan(1), scan(1), scan(1), end]),
        Ok(9),
        "and for components apart"
    );
    for cut in [
        &[thumbnail, frame(0xc0), scan(3)][..],
        &[frame(0xc0)],
        &[vec![0xff, 0xc0, 0xff]],
        &[],
    ] {
        assert!(of(cut).unwrap_err().contains("cut"));
    }
}
