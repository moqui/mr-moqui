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

//! Sound files made here of a few bytes, each with the metadata a test is about. Titles and names are made up.

use super::details::Chapter;
use super::*;
use crate::resource::source::MemorySource;

const COVER: &[u8] = b"\x89PNG\r\n\x1a\n of a cover";

fn read(bytes: Vec<u8>) -> Result<Details, Fault> {
    details_of(&MemorySource::new(bytes)).map(|(_, details)| details)
}

fn tags(details: &Details) -> Vec<String> {
    details
        .tags
        .iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect()
}

fn cover_in(bytes: Vec<u8>) -> Option<Vec<u8>> {
    cover(&MemorySource::new(bytes)).unwrap()
}

fn long(size: usize) -> [u8; 4] {
    u32::try_from(size).unwrap().to_be_bytes()
}

fn safe(size: usize) -> [u8; 4] {
    [21, 14, 7, 0].map(|by| u8::try_from((size >> by) & 0x7f).unwrap())
}

/// A frame of an ID3 tag of version 3 or 4.
fn frame(version: u8, id: &str, body: &[u8]) -> Vec<u8> {
    let size = if version == 4 {
        safe(body.len())
    } else {
        long(body.len())
    };
    [id.as_bytes(), &size, &[0, 0], body].concat()
}

fn text(version: u8, id: &str, text: &str) -> Vec<u8> {
    frame(version, id, &[&[3], text.as_bytes()].concat())
}

fn id3(version: u8, flags: u8, frames: &[Vec<u8>]) -> Vec<u8> {
    let frames = frames.concat();
    [b"ID3", &[version, 0, flags][..], &safe(frames.len()), &frames].concat()
}

/// Frames of silence of an MP3 of 128 kbit and 44100 a second, of 417 bytes each.
fn mpeg(count: usize) -> Vec<u8> {
    let frame = [&[0xff, 0xfb, 0x90, 0x00][..], &[0; 413]].concat();
    frame.repeat(count)
}

fn picture(shows: u8, bytes: &[u8]) -> Vec<u8> {
    [b"\0image/png\0", &[shows, 0][..], bytes].concat()
}

#[test]
fn an_mp3_says_its_song_in_the_encodings_there_are() {
    let wide = [
        &[1, 0xff, 0xfe][..],
        &"Žluť".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>(),
    ]
    .concat();
    let tag = id3(
        3,
        0,
        &[
            frame(3, "TIT2", &wide),
            // it says that it is Latin-1, and is UTF-8
            frame(3, "TPE1", "\0Čapek".as_bytes()),
            frame(3, "TPE2", b"\0Bj\xf6rn & Co"),
            text(3, "TALB", "The\u{7} Road\n"),
            text(3, "TCON", "(17)(8)Quiet"),
            text(3, "TRCK", "3/12"),
            text(3, "TXXX", "nobody asked"),
            frame(3, "APIC", &picture(4, b"the back")),
            frame(3, "APIC", &picture(3, COVER)),
        ],
    );
    let file = [tag, mpeg(100)].concat();
    let details = read(file.clone()).unwrap();
    assert_eq!(
        tags(&details),
        [
            "album=The Road",
            "album_artist=Björn & Co",
            "artist=Čapek",
            "genre=Rock; Jazz; Quiet",
            "title=Žluť",
            "track=3/12"
        ]
    );
    assert_eq!((details.duration_ms, details.has_cover), (Some(2606), true));
    assert_eq!(cover_in(file).as_deref(), Some(COVER));
}

#[test]
fn a_tag_of_each_version_is_read() {
    // of 2.2, whose names have three letters
    let old = [
        &b"ID3\x02\0\0"[..],
        &safe(12 + 6 + 6 + COVER.len()),
        b"TT2\0\0\x06\0Dawn\0",
        b"PIC\0\0",
        &[u8::try_from(6 + COVER.len()).unwrap()],
        b"\0PNG\x03\0",
        COVER,
    ]
    .concat();
    assert_eq!(tags(&read(old.clone()).unwrap()), ["title=Dawn"]);
    assert_eq!(cover_in(old).as_deref(), Some(COVER));
    // several values, and a chapter with a title in it
    let chapter = |start: u32, end: u32, title: &str| {
        let times = [start, end, u32::MAX, u32::MAX].map(u32::to_be_bytes).concat();
        frame(4, "CHAP", &[b"c\0", times.as_slice(), &text(4, "TIT2", title)].concat())
    };
    let frames = [
        text(4, "TPE1", "Bob Jones\0Carol Jones"),
        chapter(1000, 2000, "Two"),
        chapter(0, 1500, "One"),
    ];
    let details = read([id3(4, 0, &frames), mpeg(100)].concat()).unwrap();
    assert_eq!(tags(&details), ["artist=Bob Jones; Carol Jones"]);
    let chapter = |start_ms: u64, end_ms: u64, title: &str| Chapter {
        start_ms,
        end_ms: Some(end_ms),
        title: title.to_string(),
    };
    assert_eq!(details.chapters, [chapter(0, 1000, "One"), chapter(1000, 2000, "Two")]);
    // the 128 bytes of old say what the new one does not
    let mut end = [&b"TAG"[..], &[0; 125]].concat();
    end[3..8].copy_from_slice(b"Other");
    end[33..36].copy_from_slice(b"Sam");
    end[126] = 7;
    end[127] = 8;
    let details = read([id3(3, 0, &[text(3, "TIT2", "Kept")]), mpeg(3), end].concat()).unwrap();
    assert_eq!(tags(&details), ["artist=Sam", "genre=Jazz", "title=Kept", "track=7"]);
}

#[test]
fn a_tag_made_safe_as_a_whole_is_put_right_first() {
    let inside = [0xff, 0xe0, 1, 2, 0xff, 0, 3];
    let frames = [frame(3, "APIC", &picture(3, &inside)), text(3, "TIT2", "After it")].concat();
    let mut escaped = Vec::new();
    for (at, byte) in frames.iter().enumerate() {
        escaped.push(*byte);
        if *byte == 0xff && frames.get(at + 1).is_some_and(|next| *next == 0 || *next >= 0xe0) {
            escaped.push(0);
        }
    }
    let file = [&b"ID3\x03\0\x80"[..], &safe(escaped.len()), &escaped].concat();
    let details = read(file.clone()).unwrap();
    assert_eq!(
        (tags(&details), details.has_cover),
        (vec!["title=After it".to_string()], true)
    );
    assert_eq!(cover_in(file).as_deref(), Some(&inside[..]));
}

#[test]
fn sizes_that_are_wrong_cost_their_own_part_alone() {
    // a frame that says it is larger than its tag, after one that is right
    let mut lying = text(3, "TALB", "Never");
    lying[4..8].copy_from_slice(&[0x7f, 0xff, 0xff, 0xff]);
    let file = [id3(3, 0, &[text(3, "TIT2", "Right"), lying]), mpeg(3)].concat();
    assert_eq!(tags(&read(file).unwrap()), ["title=Right"]);
    // a tag of version 4 with sizes as version 3 has them
    let mut other = frame(4, "TIT2", &[&[3][..], &[b'a'; 199]].concat());
    other[4..8].copy_from_slice(&long(200));
    let details = read(id3(4, 0, &[other, text(4, "TALB", "Found")])).unwrap();
    assert_eq!(details.tags["album"], "Found");
    assert_eq!(details.tags["title"].len(), 199);
    // a tag that is larger than its file, and one with nothing in it
    let file = [&b"ID3\x04\0\0\x7f\x7f\x7f\x7f"[..], &text(4, "TIT2", "Cut")].concat();
    assert_eq!(tags(&read(file).unwrap()), ["title=Cut"]);
    assert_eq!(read(b"ID3\x04\0\0\0\0\0\0".to_vec()).unwrap(), Details::default());
    // a compressed frame that grows past every bound
    let mut packed = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    std::io::Write::write_all(&mut packed, &vec![b'x'; 8 << 20]).unwrap();
    let mut bomb = frame(3, "TIT2", &[&long(8 << 20)[..], &packed.finish().unwrap()].concat());
    bomb[9] = 0x80;
    let title = read(id3(3, 0, &[bomb])).unwrap().tags["title"].len();
    assert!(title <= 1000, "{title}");
}

fn comments(all: &[&str]) -> Vec<u8> {
    let sized = |text: &str| [&u32::try_from(text.len()).unwrap().to_le_bytes()[..], text.as_bytes()].concat();
    let count = u32::try_from(all.len()).unwrap().to_le_bytes();
    [
        sized("made here"),
        count.to_vec(),
        all.iter().flat_map(|text| sized(text)).collect(),
    ]
    .concat()
}

fn flac_picture(shows: u8, bytes: &[u8]) -> Vec<u8> {
    let sized = |bytes: &[u8]| [&long(bytes.len())[..], bytes].concat();
    [
        vec![0, 0, 0, shows],
        sized(b"image/png"),
        sized(b""),
        vec![0; 16],
        sized(bytes),
    ]
    .concat()
}

#[test]
fn a_flac_says_its_song_its_length_and_its_front_cover() {
    let block = |kind: u8, body: &[u8]| [&[kind][..], &long(body.len())[1..], body].concat();
    // 44100 a second, of two channels and 16 bits, 88200 of them
    let info = [
        &[0; 10][..],
        &((44_100_u64 << 44 | 0x1_f0 << 32) | 88_200).to_be_bytes(),
        &[0; 16],
    ]
    .concat();
    let all = [
        "title=Lanes",
        "ARTIST=Bob",
        "Artist=Carol",
        "DISCNUMBER=2",
        "compilation=1",
        "no value",
    ];
    let file = [
        b"fLaC".to_vec(),
        block(0, &info),
        block(6, &flac_picture(4, b"back")),
        block(4, &comments(&all)),
        block(0x80 | 6, &flac_picture(3, COVER)),
    ]
    .concat();
    let details = read(file.clone()).unwrap();
    assert_eq!(
        tags(&details),
        ["artist=Bob; Carol", "compilation=1", "disc=2", "title=Lanes"]
    );
    assert_eq!((details.duration_ms, details.has_cover), (Some(2000), true));
    assert_eq!(cover_in(file).as_deref(), Some(COVER));
}

/// A page of an Ogg with whole packets, or a part of one that goes on.
fn page(place: u64, packet: &[u8], goes_on: bool) -> Vec<u8> {
    let mut sizes = vec![255; packet.len() / 255];
    if !goes_on {
        sizes.push(u8::try_from(packet.len() % 255).unwrap());
    }
    let count = u8::try_from(sizes.len()).unwrap();
    [
        b"OggS\0\0",
        &place.to_le_bytes()[..],
        b"mine",
        &[0; 8],
        &[count],
        &sizes,
        packet,
    ]
    .concat()
}

#[test]
fn an_opus_file_says_its_song_over_several_pages() {
    use base64::Engine as _;
    let picture = base64::engine::general_purpose::STANDARD.encode(flac_picture(3, COVER));
    let all = [
        &format!("METADATA_BLOCK_PICTURE={picture}"),
        "TITLE=Nets",
        "CHAPTER001=00:00:00.000",
        "CHAPTER001NAME=The start",
        "CHAPTER002=00:00:01.500",
        "CHAPTER002NAME=The end",
        &format!("ALBUM={}", "long ".repeat(200)),
    ];
    let packet = [b"OpusTags".to_vec(), comments(&all)].concat();
    let (first, second) = packet.split_at(510);
    let file = [
        page(0, b"OpusHead\x01\x02\x38\x01\x80\xbb\0\0\0\0\0", false),
        page(u64::MAX, first, true),
        page(0, second, false),
        page(48_000 * 3 + 312, b"sound", false),
    ]
    .concat();
    let details = read(file.clone()).unwrap();
    assert_eq!((details.duration_ms, details.has_cover), (Some(3000), true));
    assert_eq!(
        (details.tags["title"].as_str(), details.tags["album"].len()),
        ("Nets", 999)
    );
    let titles: Vec<_> = details
        .chapters
        .iter()
        .map(|chapter| (chapter.start_ms, chapter.title.as_str()))
        .collect();
    assert_eq!(titles, [(0, "The start"), (1500, "The end")]);
    assert_eq!(cover_in(file).as_deref(), Some(COVER));
}

fn inside(name: &str, body: &[&[u8]]) -> Vec<u8> {
    let body = body.concat();
    let name: Vec<u8> = name.chars().map(|c| u8::try_from(u32::from(c)).unwrap()).collect();
    [&long(body.len() + 8)[..], &name, &body].concat()
}

fn movie(parts: &[&[u8]]) -> Vec<u8> {
    let clock = [&[0; 12][..], &long(1000), &long(9000)].concat();
    let parts = parts.concat();
    [
        inside("ftyp", &[b"M4B \0\0\0\0"]),
        inside("moov", &[&inside("mvhd", &[&clock]), &parts]),
    ]
    .concat()
}

#[test]
fn an_m4b_says_its_book_and_its_chapters_as_nero_lists_them() {
    let item = |name: &str, value: &[u8]| inside(name, &[&inside("data", &[&[0; 8], value])]);
    let list = inside(
        "ilst",
        &[
            &item("\u{a9}nam", "Čas".as_bytes()),
            &item("aART", b"Carol Jones"),
            &item("trkn", &[0, 0, 0, 3, 0, 12, 0, 0]),
            &item("gnre", &[0, 9]),
            &item("cpil", &[1]),
            &item("covr", COVER),
        ],
    );
    let chapters = [
        &[1, 0, 0, 0, 0, 0, 0, 0, 2][..],
        &0_u64.to_be_bytes(),
        b"\x03One",
        &40_000_000_u64.to_be_bytes(),
        b"\x03Two",
    ]
    .concat();
    let meta = inside("meta", &[&[0; 4], &list]);
    let file = movie(&[&inside("udta", &[&inside("chpl", &[&chapters]), &meta])]);
    let details = read(file.clone()).unwrap();
    assert_eq!(
        tags(&details),
        [
            "album_artist=Carol Jones",
            "compilation=1",
            "genre=Jazz",
            "title=Čas",
            "track=3/12"
        ]
    );
    let found: Vec<_> = details
        .chapters
        .iter()
        .map(|c| (c.start_ms, c.end_ms, c.title.as_str()))
        .collect();
    assert_eq!(found, [(0, Some(4000), "One"), (4000, Some(9000), "Two")]);
    assert_eq!(details.duration_ms, Some(9000));
    assert_eq!(cover_in(file).as_deref(), Some(COVER));
}

/// A movie whose chapters are a track of text, with their names after it.
fn with_text_track(count: u32, first_at: Option<u32>) -> Vec<u8> {
    let names: Vec<Vec<u8>> = vec![
        b"\0\x03One".to_vec(),
        [&b"\0\x08\xfe\xff"[..], &[0, b'T', 0, b'w', 0, b'o']].concat(),
    ];
    let make = |at: u32| {
        let table = |numbers: &[u32]| -> Vec<u8> { numbers.iter().flat_map(|number| number.to_be_bytes()).collect() };
        let sizes = names.iter().map(|name| u32::try_from(name.len()).unwrap());
        let tables = inside(
            "stbl",
            &[
                &inside("stts", &[&table(&[0, 1, 2, 250])]),
                &inside(
                    "stsz",
                    &[&table(&[&[0, 0, count][..], &sizes.collect::<Vec<_>>()].concat())],
                ),
                &inside("stsc", &[&table(&[0, 1, 1, 2, 1])]),
                &inside("stco", &[&table(&[0, 1, at])]),
            ],
        );
        let media = inside(
            "mdia",
            &[
                &inside("mdhd", &[&[0; 12], &long(100), &long(500)]),
                &inside("hdlr", &[&[0; 8], b"text", &[0; 12]]),
                &inside("minf", &[&tables]),
            ],
        );
        let sound = inside(
            "trak",
            &[
                &inside("tkhd", &[&[0; 12], &long(1)]),
                &inside("tref", &[&inside("chap", &[&long(2)])]),
            ],
        );
        movie(&[
            &sound,
            &inside("trak", &[&inside("tkhd", &[&[0; 12], &long(2)]), &media]),
        ])
    };
    let end = u32::try_from(make(0).len()).unwrap();
    [make(first_at.unwrap_or(end)), names.concat()].concat()
}

#[test]
fn chapters_that_are_a_track_of_text_are_read_by_its_tables() {
    let chapters = |file| -> Vec<(u64, String)> {
        let found = read(file).unwrap().chapters;
        found
            .into_iter()
            .map(|chapter| (chapter.start_ms, chapter.title))
            .collect()
    };
    let both = [(0, "One".to_string()), (2500, "Two".to_string())];
    assert_eq!(chapters(with_text_track(2, None)), both);
    // tables that say more than there is, and a place outside the file
    assert_eq!(chapters(with_text_track(u32::MAX, None)), both);
    assert_eq!(
        chapters(with_text_track(2, Some(u32::MAX))),
        [(0, String::new()), (2500, String::new())]
    );
}

#[test]
fn a_wav_and_an_aiff_say_what_they_can() {
    let little = |size: usize| u32::try_from(size).unwrap().to_le_bytes();
    let chunk = |name: &[u8], body: &[u8]| {
        let odd: &[u8] = if body.len() % 2 == 1 { &[0] } else { &[] };
        [name, &little(body.len()), body, odd].concat()
    };
    let format = [&[1, 0, 1, 0][..], &little(8000), &little(8000), &[1, 0, 8, 0]].concat();
    let list = [b"INFO".to_vec(), chunk(b"INAM", b"Bell\0"), chunk(b"IART", b"Sam")].concat();
    let sound = [&b"data"[..], &little(16_000), &[128; 16_000]].concat();
    let tag = id3(3, 0, &[text(3, "TIT2", "The whole title of the bell")]);
    let file = |after: Vec<u8>| {
        [
            b"RIFF\0\0\0\0WAVE".to_vec(),
            chunk(b"fmt ", &format),
            chunk(b"LIST", &list),
            after,
        ]
        .concat()
    };
    let details = read(file(sound.clone())).unwrap();
    assert_eq!(
        (tags(&details), details.duration_ms),
        (vec!["artist=Sam".to_string(), "title=Bell".to_string()], Some(2000))
    );
    // a tag of its own says more
    let details = read(file([sound, chunk(b"id3 ", &tag)].concat())).unwrap();
    assert_eq!(tags(&details), ["artist=Sam", "title=The whole title of the bell"]);
    let chunk = |name: &[u8], body: &[u8]| [name, &long(body.len()), body].concat();
    // 22050 a second, as a number of 80 bits
    let common = [
        &[0, 1][..],
        &long(44_100),
        &[0, 16],
        &[0x40, 0x0d, 0xac, 0x44, 0, 0, 0, 0, 0, 0],
    ]
    .concat();
    let details = read(
        [
            b"FORM\0\0\0\0AIFF".to_vec(),
            chunk(b"COMM", &common),
            chunk(b"NAME", b"Gong"),
        ]
        .concat(),
    )
    .unwrap();
    assert_eq!(
        (tags(&details), details.duration_ms),
        (vec!["title=Gong".to_string()], Some(2000))
    );
}

#[test]
fn what_is_no_sound_is_not_read_and_no_cut_or_change_does_harm() {
    assert_eq!(read(b"a text".to_vec()), Err(Fault::Unsupported));
    assert_eq!(read(Vec::new()), Err(Fault::Unsupported));
    assert_eq!(cover_in(mpeg(3)), None);
    let tag = id3(4, 0, &[text(4, "TIT2", "Title"), frame(4, "APIC", &picture(3, COVER))]);
    for file in [[tag, mpeg(3)].concat(), with_text_track(2, None)] {
        for at in 0..file.len().min(900) {
            let _ = read(file[..at].to_vec());
            let mut other = file.clone();
            other[at] = 0xff;
            let _ = read(other.clone());
            let _ = cover(&MemorySource::new(other));
        }
    }
}

#[test]
fn an_ape_tag_says_what_the_newer_tag_does_not() {
    let little = |size: usize| u32::try_from(size).unwrap().to_le_bytes();
    let value = |name: &str, kind: usize, value: &[u8]| {
        [&little(value.len())[..], &little(kind), name.as_bytes(), &[0], value].concat()
    };
    let values = [
        value("Title", 0, b"Not this"),
        value("Artist", 0, "Bob Jones\0Čapek".as_bytes()),
        value("Cover Art (Front)", 2, b"a.png\0..."),
        value("Album", 0, b"Harbor"),
    ];
    let marks = |flags: usize| {
        let size = values.concat().len() + 32;
        [
            b"APETAGEX",
            &little(2000)[..],
            &little(size),
            &little(4),
            &little(flags),
            &[0; 8],
        ]
        .concat()
    };
    let mut old = [&b"TAG"[..], &[0; 125]].concat();
    old[63..67].copy_from_slice(b"Harb");
    let file = [
        id3(3, 0, &[text(3, "TIT2", "Nets")]),
        mpeg(100),
        marks(0xa000_0000),
        values.concat(),
        marks(0x8000_0000),
        old,
    ];
    let details = read(file.concat()).unwrap();
    assert_eq!(
        tags(&details),
        ["album=Harbor", "artist=Bob Jones; Čapek", "genre=Blues", "title=Nets"]
    );
    assert_eq!(details.duration_ms, Some(2606));
}

#[test]
fn several_artists_of_an_m4a_are_all_said() {
    let data = |value: &[u8]| inside("data", &[&[0; 8], value]);
    let artists = inside("\u{a9}ART", &[&data(b"Bob Jones"), &data(b"Carol Jones")]);
    let list = inside("ilst", &[&artists]);
    let file = movie(&[&inside("udta", &[&inside("meta", &[&[0; 4], &list])])]);
    assert_eq!(tags(&read(file).unwrap()), ["artist=Bob Jones; Carol Jones"]);
}

fn parts_in(bytes: Vec<u8>) -> parts::Parts {
    parts::of(&MemorySource::new(bytes), Until::after(MOST_TIME)).unwrap()
}

#[test]
fn what_is_looked_at_and_taken_is_counted_for_the_whole_file() {
    // boxes in boxes: together more than there are looks for
    let track = inside("trak", &[&inside("mdia", &[&inside("free", &[]).repeat(20)])]);
    let title = |text: &[u8]| {
        let name = inside("\u{a9}nam", &[&inside("data", &[&[0; 8], text])]);
        inside("udta", &[&inside("meta", &[&[0; 4], &inside("ilst", &[&name])])])
    };
    let file = |tracks: usize| movie(&[&title(b"First"), &track.repeat(tracks), &title(b"Last")]);
    assert_eq!(parts_in(file(10)).blocks.len(), 3);
    assert_eq!(parts_in(file(2000)).blocks.len(), 2);
    // many small blocks, in more than one tag
    let frames = vec![text(3, "TIT2", ""); 3000];
    let file = [id3(3, 0, &frames), id3(3, 0, &frames), mpeg(3)].concat();
    assert_eq!(parts_in(file).blocks.len(), 4096);
}

#[test]
fn a_tag_in_a_chunk_ends_with_the_chunk() {
    let little = |size: usize| u32::try_from(size).unwrap().to_le_bytes();
    let tag = id3(3, 0, &[text(3, "TIT2", "Bell"), text(3, "TALB", "Of the next chunk")]);
    // the chunk has the head of the tag and its first frame
    let size = 10 + 10 + 5 + 1;
    let file = [b"RIFF\0\0\0\0WAVE", &b"id3 "[..], &little(size), &tag].concat();
    let details = read(file).unwrap();
    assert_eq!(tags(&details), ["title=Bell"]);
}

#[test]
fn a_file_is_given_up_when_its_time_is_over() {
    let file = MemorySource::new([id3(3, 0, &[text(3, "TIT2", "Nets")]), mpeg(3)].concat());
    let late = parts::of(&file, Until::after(Duration::ZERO));
    assert!(matches!(late, Err(Fault::Failed(_))));
}
