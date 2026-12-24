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

use std::io::Write;

use super::*;
use crate::resource::source::MemorySource;

const LINKS_ONLY: Rules = Rules {
    refuse_archive_links: true,
    remove_image_metadata: false,
};
const METADATA_ONLY: Rules = Rules {
    refuse_archive_links: false,
    remove_image_metadata: true,
};

fn check(rules: Rules, bytes: &[u8]) -> Result<Option<Vec<u8>>, Refusal> {
    let content: Arc<dyn ByteSource> = Arc::new(MemorySource::new(bytes.to_vec()));
    rules.check(&content)
}

fn zip_of(link: bool) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file("a.txt", options).unwrap();
    zip.write_all(b"a").unwrap();
    if link {
        zip.add_symlink("b", "/etc/passwd", options).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn tar_of(kind: Option<tar::EntryType>) -> Vec<u8> {
    let mut tar = tar::Builder::new(Vec::new());
    let mut header = tar::Header::new_gnu();
    header.set_size(1);
    header.set_mode(0o644);
    tar.append_data(&mut header, "a.txt", &b"a"[..]).unwrap();
    if let Some(kind) = kind {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(kind);
        header.set_size(0);
        tar.append_link(&mut header, "b", "/etc/passwd").unwrap();
    }
    tar.into_inner().unwrap()
}

fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gzip.write_all(bytes).unwrap();
    gzip.finish().unwrap()
}

/// v5.0.0-5.2.5 (docs/security/proofs/V5-File-Handling.md): with the rule on, a zip, tar or tar.gz that holds a link is
/// refused, and the same without one, or a file that is no archive, is kept as it came. It does not prove what an archive
/// of another format, or one in an archive, holds.
#[test]
fn an_archive_with_a_link_is_refused_and_one_without_is_kept() {
    for (what, bytes) in [
        ("zip", zip_of(true)),
        ("tar", tar_of(Some(tar::EntryType::Symlink))),
        ("a hard link", tar_of(Some(tar::EntryType::Link))),
        ("tar.gz", gzip(&tar_of(Some(tar::EntryType::Symlink)))),
        ("a zip cut short", zip_of(false)[..40].to_vec()),
    ] {
        assert_eq!(check(LINKS_ONLY, &bytes), Err(Refusal::Links), "{what}");
        assert_eq!(check(METADATA_ONLY, &bytes), Ok(None), "{what}: the rule is off");
    }
    for (what, bytes) in [
        ("zip", zip_of(false)),
        ("tar", tar_of(None)),
        ("tar.gz", gzip(&tar_of(None))),
        ("gz", gzip(b"a text")),
        ("text", b"PK is no archive".to_vec()),
        ("empty", Vec::new()),
    ] {
        assert_eq!(check(LINKS_ONLY, &bytes), Ok(None), "{what}");
    }
}

/// An EXIF block's TIFF part with a way up and a secret, in either byte order.
fn exif(orientation: u16, little: bool) -> Vec<u8> {
    let short = |n: u16| if little { n.to_le_bytes() } else { n.to_be_bytes() };
    let long = |n: u32| if little { n.to_le_bytes() } else { n.to_be_bytes() };
    let mut out = if little { b"II*\0".to_vec() } else { b"MM\0*".to_vec() };
    out.extend(long(8));
    out.extend(short(2));
    // the artist, then the orientation
    for (tag, kind, count) in [(0x013b_u16, 2_u16, 4_u32), (0x0112, 3, 1)] {
        out.extend(short(tag));
        out.extend(short(kind));
        out.extend(long(count));
        if tag == 0x0112 {
            out.extend(short(orientation));
            out.extend([0, 0]);
        } else {
            out.extend(b"Pat\0");
        }
    }
    out.extend(long(0));
    out.extend(b"SECRET");
    out
}

fn has(bytes: &[u8], text: &[u8]) -> bool {
    bytes.windows(text.len()).any(|window| window == text)
}

/// A jpeg segment.
fn segment(code: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![0xff, code];
    out.extend(u16::try_from(body.len() + 2).unwrap().to_be_bytes());
    out.extend(body);
    out
}

/// v5.0.0-14.2.8 (docs/security/proofs/V14-Data-Protection.md): with the rule on, a jpeg loses its EXIF, XMP, IPTC, comments and
/// what follows its end, and keeps the picture's own bytes, its color profile and the way up it is shown.
#[test]
fn a_jpeg_keeps_its_picture_and_loses_who_and_where() {
    let scan = [
        segment(0xda, &[1, 1, 0, 0, 63, 0]),
        vec![7, 0xff, 0x00, 8, 0xff, 0xd0, 9],
    ]
    .concat();
    let picture = [
        segment(0xdb, &[1; 65]),
        segment(0xc0, &[8; 9]),
        scan.clone(),
        segment(0xc4, &[2; 20]),
        scan,
    ]
    .concat();
    let jpeg = |little: bool| {
        [
            vec![0xff, 0xd8],
            segment(0xe0, b"JFIF\0\x01\x02\0\0\x01\0\x01\0\0"),
            segment(0xe1, &[EXIF, &exif(6, little)].concat()),
            segment(0xe1, b"http://ns.adobe.com/xap/1.0/\0SECRET"),
            segment(0xe2, b"ICC_PROFILE\0colors"),
            segment(0xe2, b"MPF\0SECRET"),
            segment(0xed, b"Photoshop 3.0\0SECRET"),
            segment(0xfe, b"SECRET"),
            picture.clone(),
            vec![0xff, 0xd9],
            b"SECRET video".to_vec(),
        ]
        .concat()
    };
    for little in [true, false] {
        let kept = check(METADATA_ONLY, &jpeg(little)).unwrap().unwrap();
        assert!(!has(&kept, b"SECRET") && !has(&kept, b"Pat"), "{little}");
        assert!(has(&kept, &picture) && has(&kept, b"colors") && has(&kept, b"JFIF"));
        assert!(has(&kept, &[EXIF, &orientation_only(6)].concat()));
        assert!(kept.ends_with(&[0xff, 0xd9]));
        assert_eq!(
            check(METADATA_ONLY, &kept).unwrap(),
            Some(kept),
            "nothing more to take off"
        );
    }
    assert_eq!(check(LINKS_ONLY, &jpeg(true)), Ok(None), "the rule is off");
    // one whose segments do not hold together cannot be told to be without
    let broken = [vec![0xff, 0xd8, 0xff, 0xe1, 0xff, 0xff], b"Exif".to_vec()].concat();
    assert_eq!(check(METADATA_ONLY, &broken), Err(Refusal::Metadata));
}

/// The same for a png, and for what is no picture.
#[test]
fn a_png_keeps_its_picture_and_loses_its_texts() {
    let chunk = |kind: &[u8], body: &[u8]| {
        let mut crc = flate2::Crc::new();
        crc.update(kind);
        crc.update(body);
        [
            &u32::try_from(body.len()).unwrap().to_be_bytes(),
            kind,
            body,
            &crc.sum().to_be_bytes(),
        ]
        .concat()
    };
    let drawn = |orientation: &[u8]| {
        [
            PNG_MAGIC,
            &chunk(b"IHDR", &[0; 13]),
            &chunk(b"iCCP", b"colors"),
            orientation,
            &chunk(b"IDAT", b"pixels"),
            &chunk(b"IEND", b""),
        ]
        .concat()
    };
    let secrets = [
        chunk(b"tEXt", b"Author\0SECRET"),
        chunk(b"eXIf", &exif(3, false)),
        chunk(b"tIME", &[0; 7]),
        chunk(b"prVt", b"SECRET"),
    ]
    .concat();
    let kept = check(METADATA_ONLY, &[drawn(&secrets), b"SECRET".to_vec()].concat()).unwrap();
    assert_eq!(kept, Some(drawn(&chunk(b"eXIf", &orientation_only(3)))));
    assert_eq!(
        check(METADATA_ONLY, b"%PDF-1.7 SECRET"),
        Ok(None),
        "another kind is kept as it came"
    );
    assert_eq!(check(METADATA_ONLY, &drawn(&secrets)[..60]), Err(Refusal::Metadata));
}

/// The same for a webp.
#[cfg(feature = "image")]
#[test]
fn a_webp_keeps_its_picture_and_loses_who_and_where() {
    let chunk = |kind: &[u8], body: &[u8]| {
        let mut out = [kind, &u32::try_from(body.len()).unwrap().to_le_bytes(), body].concat();
        if body.len() % 2 == 1 {
            out.push(0);
        }
        out
    };
    let webp = |flags: u8, more: Vec<u8>| {
        let body = [
            b"WEBP".to_vec(),
            chunk(b"VP8X", &[flags, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
            chunk(b"VP8 ", b"pixels"),
            more,
        ]
        .concat();
        [
            b"RIFF".to_vec(),
            u32::try_from(body.len()).unwrap().to_le_bytes().to_vec(),
            body,
        ]
        .concat()
    };
    let given = webp(
        0x0c,
        [chunk(b"EXIF", &exif(8, true)), chunk(b"XMP ", b"SECRET")].concat(),
    );
    let kept = check(METADATA_ONLY, &given).unwrap();
    assert_eq!(kept, Some(webp(0x08, chunk(b"EXIF", &orientation_only(8)))));
    let upright = webp(0x08, chunk(b"EXIF", &exif(1, true)));
    assert_eq!(check(METADATA_ONLY, &upright).unwrap(), Some(webp(0, Vec::new())));
}
