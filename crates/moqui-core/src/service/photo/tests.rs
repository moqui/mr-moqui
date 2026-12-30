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

//! Photos made here, each with the metadata a test is about. The places are made up.

use std::io::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};

use super::parts::Kind;
use super::tiff::tag;
use super::*;
use crate::resource::source::MemorySource;

/// A value of a directory.
enum Is<'a> {
    Text(&'a str),
    Byte(u8),
    Short(u16),
    Long(u32),
    Ratios(&'a [(u32, u32)]),
    Bytes(Vec<u8>),
}
use Is::{Byte, Bytes, Long, Ratios, Short, Text};

type Said<'a> = &'a [(u16, Is<'a>)];

/// A TIFF structure of a first directory and the EXIF and GPS ones, with `after` at its end.
fn tiff(little: bool, first: Said<'_>, exif: Said<'_>, gps: Said<'_>, after: &[u8]) -> Vec<u8> {
    let short = |n: u16| if little { n.to_le_bytes() } else { n.to_be_bytes() };
    let long = |n: usize| {
        let n = u32::try_from(n).unwrap();
        if little {
            n.to_le_bytes()
        } else {
            n.to_be_bytes()
        }
    };
    let mut out = if little { b"II*\0".to_vec() } else { b"MM\0*".to_vec() };
    out.extend_from_slice(&long(8));
    let mut leads = Vec::new();
    for (index, directory) in [first, exif, gps].into_iter().enumerate() {
        let more = if index == 0 { 2 } else { 0 };
        let start = out.len();
        if index > 0 {
            let lead: usize = leads[index - 1];
            out[lead..lead + 4].copy_from_slice(&long(start));
        }
        let entries = directory.len() + more;
        let mut values = Vec::new();
        let values_at = start + 2 + entries * 12 + 4;
        out.extend_from_slice(&short(u16::try_from(entries).unwrap()));
        for (tag, value) in directory {
            let (kind, count, bytes) = match value {
                Text(text) => (2, text.len() + 1, [text.as_bytes(), b"\0"].concat()),
                Byte(n) => (1, 1, vec![*n]),
                Short(n) => (3, 1, short(*n).to_vec()),
                Long(n) => (4, 1, long(*n as usize).to_vec()),
                Ratios(all) => {
                    let both = all.iter().flat_map(|(a, b)| [long(*a as usize), long(*b as usize)]);
                    (5, all.len(), both.flatten().collect())
                }
                Bytes(bytes) => (1, bytes.len(), bytes.clone()),
            };
            out.extend_from_slice(&short(*tag));
            out.extend_from_slice(&short(kind));
            out.extend_from_slice(&long(count));
            if bytes.len() <= 4 {
                let mut held = bytes;
                held.resize(4, 0);
                out.extend_from_slice(&held);
            } else {
                out.extend_from_slice(&long(values_at + values.len()));
                values.extend_from_slice(&bytes);
                values.resize(values.len().next_multiple_of(2), 0);
            }
        }
        if index == 0 {
            for tag in [tag::EXIF, tag::GPS] {
                out.extend_from_slice(&[short(tag), short(4)].concat());
                out.extend_from_slice(&long(1));
                leads.push(out.len());
                out.extend_from_slice(&[0; 4]);
            }
        }
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&values);
    }
    out.extend_from_slice(after);
    out
}

/// 12°30' south, 45°15'36" east, 20.5 m below the sea.
const GPS: Said<'static> = &[
    (tag::NORTH_SOUTH, Text("S")),
    (tag::LATITUDE, Ratios(&[(12, 1), (30, 1), (0, 1)])),
    (tag::EAST_WEST, Text("E")),
    (tag::LONGITUDE, Ratios(&[(45, 1), (156, 10), (0, 1)])),
    (tag::BELOW_SEA, Byte(1)),
    (tag::ALTITUDE, Ratios(&[(41, 2)])),
];
const SERIAL: &str = "SERIAL-0042";

fn exif(little: bool) -> Vec<u8> {
    tiff(
        little,
        &[
            (tag::DESCRIPTION, Text("A gate")),
            (tag::MAKE, Text("Maker")),
            (tag::MODEL, Text("Model 1 ")),
            (tag::ORIENTATION, Short(6)),
            (tag::RATING, Short(4)),
        ],
        &[
            (tag::EXPOSURE, Ratios(&[(1, 250)])),
            (tag::APERTURE, Ratios(&[(28, 10)])),
            (tag::ISO, Short(200)),
            (tag::TAKEN, Text("2026:07:04 23:30:05")),
            (tag::TAKEN_ZONE, Text("+02:00")),
            (tag::TAKEN_FRACTION, Text("12")),
            (tag::FLASH, Short(0x18)),
            (tag::FOCAL_LENGTH, Ratios(&[(50, 1)])),
            (tag::FOCAL_LENGTH_35, Short(75)),
            (0xa431, Text(SERIAL)),
            (tag::LENS, Text("Lens 50")),
        ],
        GPS,
        b"",
    )
}

fn xmp(attributes: &str, inside: &str) -> Vec<u8> {
    format!(
        "<?xpacket begin='\u{feff}'?><x:xmpmeta xmlns:x='adobe:ns:meta/'><r:RDF xmlns:r='{}'>\
         <r:Description xmlns:dc='http://purl.org/dc/elements/1.1/' xmlns:xmp='http://ns.adobe.com/xap/1.0/' \
         xmlns:e='http://ns.adobe.com/exif/1.0/' xmlns:ps='http://ns.adobe.com/photoshop/1.0/' {attributes}>{inside}\
         </r:Description></r:RDF></x:xmpmeta><?xpacket end='w'?>",
        "http://www.w3.org/1999/02/22-rdf-syntax-ns#"
    )
    .into_bytes()
}

fn iptc(datasets: &[(u8, &str)]) -> Vec<u8> {
    let mut data = Vec::new();
    for (number, value) in datasets {
        data.extend_from_slice(&[0x1c, 2, *number]);
        data.extend_from_slice(&u16::try_from(value.len()).unwrap().to_be_bytes());
        data.extend_from_slice(value.as_bytes());
    }
    let mut block = b"8BIM\x04\x0b\0\0\0\0\0\x01x\0".to_vec();
    block.extend_from_slice(b"8BIM\x04\x04\0\0");
    block.extend_from_slice(&u32::try_from(data.len()).unwrap().to_be_bytes());
    block.extend_from_slice(&data);
    block
}

fn segment(code: u8, parts: &[&[u8]]) -> Vec<u8> {
    let body = parts.concat();
    let size = u16::try_from(body.len() + 2).unwrap();
    [&[0xff, code][..], &size.to_be_bytes(), &body].concat()
}

/// A jpeg with these segments after its start, of 3 by 2 pixels by its header and with no picture's data worth decoding.
fn jpeg_of(segments: &[Vec<u8>]) -> Vec<u8> {
    let frame = segment(0xc0, &[&[8, 0, 2, 0, 3, 1, 1, 0x11, 0]]);
    let scan = segment(0xda, &[&[1, 1, 0, 0, 63, 0]]);
    [
        &[0xff, 0xd8][..],
        &segments.concat(),
        &frame,
        &scan,
        &[1, 2, 0xff, 0xd9],
    ]
    .concat()
}

fn exif_segment(tiff: &[u8]) -> Vec<u8> {
    segment(0xe1, &[b"Exif\0\0", tiff])
}

fn xmp_segment(xmp: &[u8]) -> Vec<u8> {
    segment(0xe1, &[b"http://ns.adobe.com/xap/1.0/\0", xmp])
}

fn read(file: &[u8]) -> Result<(Kind, Details), Fault> {
    details_of(&MemorySource::new(file.to_vec()))
}

fn out(file: &[u8]) -> BTreeMap<String, Value> {
    let (kind, details) = read(file).unwrap();
    answer(kind, details)
}

fn text(out: &BTreeMap<String, Value>, name: &str) -> String {
    out.get(name).map(to_plain_string).unwrap_or_default()
}

#[test]
fn a_photo_says_when_where_and_with_what_it_was_taken() {
    for little in [true, false] {
        let file = jpeg_of(&[exif_segment(&exif(little))]);
        let out = out(&file);
        for (name, value) in [
            ("contentType", "image/jpeg"),
            // as shown: turned a quarter
            ("width", "2"),
            ("height", "3"),
            ("orientation", "6"),
            ("takenDay", "2026-07-04"),
            ("takenLocal", "2026-07-04T23:30:05.12"),
            ("takenZone", "+02:00"),
            ("takenSource", "exifOriginal"),
            ("latitude", "-12.5"),
            ("longitude", "45.26"),
            ("altitude", "-20.5"),
            ("positionSource", "exif"),
            ("cameraMake", "Maker"),
            ("cameraModel", "Model 1"),
            ("lens", "Lens 50"),
            ("exposureSeconds", "0.004"),
            ("aperture", "2.8"),
            ("iso", "200"),
            ("focalLength35", "75"),
            ("flash", "false"),
            ("rating", "4"),
            ("caption", "A gate"),
            ("captionSource", "exif"),
        ] {
            assert_eq!(text(&out, name), value, "{name}");
        }
        assert!(matches!(out["takenDate"], Value::Timestamp(at) if at.to_string() == "2026-07-04T21:30:05.12Z"));
        assert!(!format!("{out:?}").contains(SERIAL));
        assert_eq!(crate::apart::tests::apart(|| read(&file)), read(&file));
    }
}

/// With no zone the day is the clock's, and there is no instant; a zone said beside the same time elsewhere is taken.
#[test]
fn a_date_without_a_zone_keeps_its_day() {
    let taken = |date: &str, xmp_date: &str| {
        let exif = tiff(
            true,
            &[(tag::MODIFIED, Text("2026:12:01 08:00:00"))],
            &[(tag::TAKEN, Text(date))],
            &[],
            b"",
        );
        let xmp = xmp(&format!("ps:DateCreated='{xmp_date}'"), "");
        let out = out(&jpeg_of(&[exif_segment(&exif), xmp_segment(&xmp)]));
        assert_eq!(out.contains_key("takenDate"), out.contains_key("takenZone"));
        ["takenDay", "takenLocal", "takenZone", "takenSource"].map(|name| text(&out, name))
    };
    let is = |found: [String; 4], expected: [&str; 4]| assert_eq!(found, expected);
    let night = "2026-07-04T23:59:59";
    is(
        taken("2026:07:04 23:59:59", ""),
        ["2026-07-04", night, "", "exifOriginal"],
    );
    is(
        taken("2026:07:04 23:59:59", "2026-07-04T23:59:59-05:30"),
        ["2026-07-04", night, "-05:30", "exifOriginal"],
    );
    is(
        taken("2026:07:04 23:59:59", "2026-07-05T01:00:00Z"),
        ["2026-07-04", night, "", "exifOriginal"],
    );
    // a camera whose clock was never set, and a scan of which the day alone is known
    is(
        taken("0000:00:00 00:00:00", "1974-05-06"),
        ["1974-05-06", "", "", "xmpCreated"],
    );
    is(
        taken("    :  :     :  :  ", "1974"),
        ["2026-12-01", "2026-12-01T08:00:00", "", "exifModified"],
    );
}

#[test]
fn words_come_from_xmp_then_iptc_then_exif() {
    let exif = tiff(
        true,
        &[(tag::DESCRIPTION, Text("SONY DSC")), (tag::RATING, Short(2))],
        &[],
        &[],
        b"",
    );
    let iptc = segment(
        0xed,
        &[
            b"Photoshop 3.0\0",
            &iptc(&[
                (5, "Old title"),
                (25, "gate"),
                (25, "red"),
                (120, "Its caption"),
                (55, "20260704"),
                (60, "183005+0200"),
            ]),
        ],
    );
    let bare = out(&jpeg_of(&[exif_segment(&exif), iptc.clone()]));
    assert_eq!(
        [
            "title",
            "titleSource",
            "caption",
            "rating",
            "takenLocal",
            "takenZone",
            "takenSource"
        ]
        .map(|name| text(&bare, name)),
        [
            "Old title",
            "iptc",
            "Its caption",
            "2",
            "2026-07-04T18:30:05",
            "+02:00",
            "iptcCreated"
        ]
    );
    let xmp = xmp(
        "xmp:Rating='5' e:GPSLatitude='12,30.0S' e:GPSLongitude='45,15,36E'",
        "<dc:title><r:Alt><r:li xml:lang='x-default'>Gate &amp; wall &#x2014; 1</r:li><r:li xml:lang='de'>Tor</r:li></r:Alt></dc:title>\
         <dc:subject><r:Bag><r:li>wall</r:li><r:li> </r:li><r:li>wall</r:li><r:li>stone</r:li></r:Bag></dc:subject>\
         <ps:History><r:Description dc:description='not the photo&apos;s'/></ps:History>",
    );
    let both = out(&jpeg_of(&[exif_segment(&exif), xmp_segment(&xmp), iptc]));
    assert_eq!(
        [
            "title",
            "titleSource",
            "captionSource",
            "rating",
            "latitude",
            "longitude",
            "positionSource",
            "keywordSource"
        ]
        .map(|name| text(&both, name)),
        ["Gate & wall — 1", "xmp", "iptc", "5", "-12.5", "45.26", "xmp", "xmp"]
    );
    let words = |out: &BTreeMap<String, Value>| match &out["keywordList"] {
        Value::List(words) => words.iter().map(to_plain_string).collect::<Vec<_>>(),
        _ => Vec::new(),
    };
    assert_eq!(
        (words(&bare), words(&both)),
        (vec!["gate".into(), "red".into()], vec!["wall".into(), "stone".into()])
    );
}

/// A file that counts what is read of it.
struct Counted(MemorySource, AtomicU64);

impl ByteSource for Counted {
    fn len(&self) -> u64 {
        self.0.len()
    }

    fn read_at(&self, offset: u64, max: usize) -> Result<Vec<u8>, LibError> {
        let read = self.0.read_at(offset, max)?;
        self.1.fetch_add(read.len() as u64, Ordering::Relaxed);
        Ok(read)
    }
}

/// Of a tiff the parts with metadata are read, and not its picture; a raw file's preview is not taken for its size.
#[test]
fn a_tiff_is_read_in_part() {
    let picture = vec![7; 4_000_000];
    let sized = |kind: u32| {
        let first = [
            (tag::SUBFILE, Long(kind)),
            (tag::WIDTH, Long(6000)),
            (tag::HEIGHT, Short(4000)),
            (tag::XMP, Bytes(xmp("xmp:Rating='3'", ""))),
            (tag::IPTC, Bytes(iptc(&[(5, "Tiff")]))),
        ];
        tiff(
            false,
            &first,
            &[(tag::TAKEN, Text("2026:07:04 10:00:00"))],
            GPS,
            &picture,
        )
    };
    let file = Counted(MemorySource::new(sized(0)), AtomicU64::new(0));
    let (kind, details) = details_of(&file).unwrap();
    assert!(file.1.load(Ordering::Relaxed) < 200_000);
    let here = answer(kind, details);
    assert_eq!(
        [
            "contentType",
            "width",
            "height",
            "takenDay",
            "latitude",
            "rating",
            "title"
        ]
        .map(|name| text(&here, name)),
        ["image/tiff", "6000", "4000", "2026-07-04", "-12.5", "3", "Tiff"]
    );
    assert_eq!(crate::apart::tests::apart(|| read(&sized(0))), read(&sized(0)));
    let raw = out(&sized(1));
    assert!(!raw.contains_key("width") && raw.contains_key("takenDay"));
}

fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut crc = flate2::Crc::new();
    crc.update(kind);
    crc.update(data);
    let size = u32::try_from(data.len()).unwrap().to_be_bytes();
    [&size[..], kind, data, &crc.sum().to_be_bytes()].concat()
}

/// A png with `chunks` before its end.
fn png_with(png: &[u8], chunks: &[Vec<u8>]) -> Vec<u8> {
    let (before, end) = png.split_at(png.len() - 12);
    [before, &chunks.concat(), end].concat()
}

fn packed_xmp(xmp: &[u8]) -> Vec<u8> {
    let mut packed = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    packed.write_all(xmp).unwrap();
    [&b"XML:com.adobe.xmp\0\x01\0\0\0"[..], &packed.finish().unwrap()].concat()
}

/// No file, whatever its lengths and places say, does more than give nothing or a reason.
#[test]
fn a_damaged_file_gives_what_is_there_or_a_reason() {
    assert_eq!(read(b""), Err(Fault::Unsupported));
    assert_eq!(read(b"GIF89a, no photo here"), Err(Fault::Unsupported));
    assert_eq!(read(b"\xff\xd8\xff\xe1\xff\xff"), Err(Fault::BadInput));
    assert_eq!(read(b"II*\0\xff\xff\xff\xff\0\0\0\0"), Err(Fault::BadInput));
    let whole = exif(true);
    let files = [
        jpeg_of(&[
            exif_segment(&whole),
            xmp_segment(&xmp("xmp:Rating='1'", "<dc:title>x</dc:title>")),
        ]),
        whole.clone(),
        png_with(
            b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x03\0\0\0\x02\x08\0\0\0\0abcd\0\0\0\0IEND1234",
            &[
                png_chunk(b"iTXt", &packed_xmp(&xmp("xmp:Rating='1'", ""))),
                png_chunk(b"eXIf", &whole),
            ],
        ),
    ];
    assert_eq!(text(&out(&files[2]), "rating"), "1");
    for file in &files {
        for end in 0..file.len() {
            let _ = read(&file[..end]);
        }
        // each byte in turn the highest: counts, sizes and places past the end
        for at in 0..file.len() {
            let mut changed = file.clone();
            changed[at] = 0xff;
            let _ = read(&changed);
        }
    }
    // a directory that leads to itself
    let mut round = tiff(true, &[(tag::ORIENTATION, Short(3))], &[], &[], b"");
    for lead in [8 + 2 + 12 + 8, 8 + 2 + 24 + 8] {
        round[lead..lead + 4].copy_from_slice(&8u32.to_le_bytes());
    }
    assert_eq!(read(&round).unwrap().1.orientation, 3);
    // XMP with a document type, or without an end: what came before it
    let nested = "<dc:x>".repeat(100_000);
    for (bad, rating) in [
        ("<!DOCTYPE x [<!ENTITY a 'b'>]><x/>".as_bytes().to_vec(), None),
        (xmp("xmp:Rating='4'", &nested), Some("4")),
        (xmp("xmp:Rating='4'", "<dc:title>&a;</dc:title>"), Some("4")),
    ] {
        let read = super::xmp::read(&bad);
        assert_eq!(read.text(super::xmp::Name::Rating), rating);
    }
}

#[cfg(feature = "image")]
mod pictures {
    use std::io::Cursor;

    use ::image::codecs::{jpeg::JpegEncoder, png::PngEncoder, tiff::TiffEncoder, webp::WebPEncoder};
    use ::image::{DynamicImage, ImageDecoder, ImageEncoder, ImageReader, Rgb, RgbImage};

    use super::*;

    /// 16 by 8, its left half red and its right blue, with a color profile, and in the other kinds than tiff EXIF.
    fn picture(kind: Kind) -> Vec<u8> {
        let half = |x: u32, _| if x < 8 { Rgb([200, 30, 30]) } else { Rgb([30, 30, 200]) };
        let image = DynamicImage::ImageRgb8(RgbImage::from_fn(16, 8, half));
        let mut out = Cursor::new(Vec::new());
        macro_rules! write {
            ($encoder:expr) => {{
                let mut encoder = $encoder;
                encoder.set_icc_profile(profile()).unwrap();
                if kind != Kind::Tiff {
                    encoder.set_exif_metadata(exif(true)).unwrap();
                }
                image.write_with_encoder(encoder).unwrap();
            }};
        }
        match kind {
            Kind::Jpeg => write!(JpegEncoder::new_with_quality(&mut out, 95)),
            Kind::Png => write!(PngEncoder::new(&mut out)),
            Kind::Webp => write!(WebPEncoder::new_lossless(&mut out)),
            _ => write!(TiffEncoder::new(&mut out)),
        }
        out.into_inner()
    }

    fn profile() -> Vec<u8> {
        moxcms::ColorProfile::new_display_p3().encode().unwrap()
    }

    fn copied(file: &[u8]) -> Result<strip::Copy, Fault> {
        let content: Arc<dyn ByteSource> = Arc::new(MemorySource::new(file.to_vec()));
        strip::copy(&content)
    }

    /// The copy has the picture the way up it is shown, its color profile, and nothing that was said of it.
    fn check(file: &[u8], redrawn: bool, sides: (u32, u32)) -> Vec<u8> {
        let copy = copied(file).unwrap();
        assert_eq!((copy.redrawn, copy.sides), (redrawn, sides));
        let (_, said) = read(&copy.bytes).unwrap();
        let nothing = Details {
            sides: said.sides,
            orientation: said.orientation,
            ..Details::default()
        };
        assert_eq!(said, nothing);
        for secret in [SERIAL, "Maker", "2026", "SMALL"] {
            let there = copy.bytes.windows(secret.len()).any(|at| at == secret.as_bytes());
            assert!(!there, "{secret} in the copy of a {}", copy.content_type);
        }
        copy.bytes
    }

    #[test]
    fn a_copy_has_the_picture_and_nothing_that_was_said_of_it() {
        for kind in [Kind::Jpeg, Kind::Png, Kind::Webp] {
            let mut file = picture(kind);
            assert_eq!(text(&out(&file), "latitude"), "-12.5", "{kind:?}");
            if kind == Kind::Jpeg {
                // a small picture in the first header, words, and a film after the picture's end
                let small = segment(0xe0, &[b"JFIF\0\x01\x02\0\0\x01\0\x01\x02\x01", b"SMALL!"]);
                let words = segment(0xfe, &[b"by Maker"]);
                file = [&file[..2], &small, &words, &file[2..], b"ftyp 2026 SMALL"].concat();
            }
            let copy = check(&file, false, (8, 16));
            let mut decoder = ImageReader::new(Cursor::new(&copy))
                .with_guessed_format()
                .unwrap()
                .into_decoder()
                .unwrap();
            assert_eq!(decoder.icc_profile().unwrap(), Some(profile()), "{kind:?}");
            let (shown, _) = crate::service::images::decode(&copy).unwrap();
            assert_eq!(shown, crate::service::images::decode(&file).unwrap().0, "{kind:?}");
            // nothing is left to take off
            assert_eq!(copied(&copy).unwrap().bytes, copy);
        }
    }

    #[test]
    fn a_tiff_is_copied_as_a_jpeg_and_a_raw_files_preview_is_not() {
        let file = picture(Kind::Tiff);
        let copy = check(&file, true, (16, 8));
        let mut decoder = ImageReader::new(Cursor::new(&copy))
            .with_guessed_format()
            .unwrap()
            .into_decoder()
            .unwrap();
        assert_eq!(decoder.icc_profile().unwrap(), Some(profile()));
        let pixels = DynamicImage::from_decoder(decoder).unwrap().to_rgb8();
        assert!(pixels.get_pixel(2, 4).0[0] > 180 && pixels.get_pixel(13, 4).0[2] > 180);
        let apart = crate::apart::tests::apart(|| copied(&file).unwrap().bytes);
        assert_eq!(apart, copy);
        let raw = tiff(
            true,
            &[(tag::SUBFILE, Long(1)), (tag::WIDTH, Long(16)), (tag::HEIGHT, Long(8))],
            &[],
            &[],
            b"",
        );
        assert_eq!(copied(&raw).err(), Some(Fault::Unsupported));
        assert_eq!(copied(&file[..file.len() / 2]).err(), Some(Fault::BadInput));
        assert_eq!(copied(b"no photo").err(), Some(Fault::Unsupported));
    }

    #[cfg(feature = "heic")]
    #[test]
    fn a_heic_is_read_and_is_copied_as_a_jpeg() {
        use heifer::{MetadataAction, MetadataPatch};
        let (exif, xmp) = (exif(false), xmp("xmp:Rating='5'", ""));
        let patch = MetadataPatch::new()
            .with_exif(MetadataAction::Replace(&exif))
            .with_xmp(MetadataAction::Replace(&xmp));
        let said = |file: &[u8]| heifer::remux_metadata(file, &patch).unwrap();
        // 192 by 128, which its EXIF turns a quarter
        let grid = said(include_bytes!("../testdata/heic/grid-422-10bit.heic"));
        let here = out(&grid);
        assert_eq!(
            [
                "contentType",
                "width",
                "orientation",
                "takenLocal",
                "latitude",
                "rating"
            ]
            .map(|name| text(&here, name)),
            ["image/heic", "128", "6", "2026-07-04T23:30:05.12", "-12.5", "5"]
        );
        assert_eq!(crate::apart::tests::apart(|| read(&grid)), read(&grid));
        check(&grid, true, (128, 192));
        // one that its own properties turn is not turned by its EXIF too
        let turned = said(include_bytes!("../testdata/heic/transforms-odd.heic"));
        assert_eq!(
            ["width", "height", "orientation"].map(|name| text(&out(&turned), name)),
            ["17", "33", "1"]
        );
        check(&turned, true, (17, 33));
        assert_eq!(read(&grid[..200]), Err(Fault::BadInput));
    }
}
