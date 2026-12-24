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

//! Ogg Opus (plans/archive/Comms-Framework.md §6.4, plans/archive/Machine-Learning.md §2.1.1): the writer's pages, checksums and
//! granule positions, a gap as a jump at a page boundary, the reader's packets, and a file encoded and decoded back.

use std::borrow::Cow;
use std::io::Cursor;

use super::{
    crc32, decode_opus, decode_opus_timed, encode_opus, opus_packet_samples, packets, OggOpusWriter, OpusFile,
    MAX_PACKET,
};
use crate::test_util::tone;
use crate::FRAME;

struct Page {
    header_type: u8,
    granule: u64,
    serial: u32,
    sequence: u32,
    packets: Vec<Vec<u8>>,
}

/// The pages of an Ogg stream, each checksum checked; panics on a malformed page.
fn pages(data: &[u8]) -> Vec<Page> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let page = &data[at..];
        assert_eq!(&page[..4], b"OggS", "capture pattern at {at}");
        assert_eq!(page[4], 0, "version");
        let count = page[26] as usize;
        let lacing = &page[27..27 + count];
        let body_len: usize = lacing.iter().map(|l| *l as usize).sum();
        let total = 27 + count + body_len;
        let mut copy = page[..total].to_vec();
        let crc = u32::from_le_bytes(copy[22..26].try_into().unwrap());
        copy[22..26].copy_from_slice(&[0; 4]);
        assert_eq!(crc32(&copy), crc, "page checksum at {at}");
        let mut packets = Vec::new();
        let mut current = Vec::new();
        let mut body_at = 27 + count;
        for l in lacing {
            current.extend_from_slice(&page[body_at..body_at + *l as usize]);
            body_at += *l as usize;
            if *l < 255 {
                packets.push(std::mem::take(&mut current));
            }
        }
        out.push(Page {
            header_type: page[5],
            granule: u64::from_le_bytes(page[6..14].try_into().unwrap()),
            serial: u32::from_le_bytes(page[14..18].try_into().unwrap()),
            sequence: u32::from_le_bytes(page[18..22].try_into().unwrap()),
            packets,
        });
        at += total;
    }
    out
}

#[test]
fn opus_packet_samples_follow_the_toc() {
    assert_eq!(opus_packet_samples(&[0x78]), Some(960)); // config 15: hybrid FB 20 ms, one frame
    assert_eq!(opus_packet_samples(&[0xF8]), Some(960)); // config 31: CELT FB 20 ms
    assert_eq!(opus_packet_samples(&[0x08]), Some(960)); // config 1: SILK NB 20 ms
    assert_eq!(opus_packet_samples(&[0x19]), Some(5_760)); // config 3: 60 ms, two frames
    assert_eq!(opus_packet_samples(&[0xFB, 0x03]), Some(2_880)); // three frames of 20 ms
    assert_eq!(opus_packet_samples(&[0x1B, 0x03]), None); // three frames of 60 ms: past 120 ms
    assert_eq!(opus_packet_samples(&[]), None);
}

#[test]
fn ogg_opus_pages_carry_the_headers_checksums_and_granule_positions() {
    let mut writer = OggOpusWriter::new(Cursor::new(Vec::new()), 7, 312).unwrap();
    let packet = vec![0xF8u8; 300]; // two lacing values: 255 and 45
    for n in 0..60u64 {
        assert!(writer.write(n * 960, 960, &packet).unwrap());
    }
    // a late one is dropped, and so is one too big for a page (packets are never continued)
    assert!(!writer.write(10 * 960, 960, &packet).unwrap());
    assert!(!writer.write(60 * 960, 960, &vec![0xF8u8; MAX_PACKET + 1]).unwrap());
    let (out, bytes) = writer.finish().unwrap();
    let data = out.into_inner();
    assert_eq!(bytes, data.len() as u64);
    let pages = pages(&data);
    assert_eq!(pages[0].header_type, 0x02, "the first page begins the stream");
    assert_eq!(&pages[0].packets[0][..8], b"OpusHead");
    assert_eq!(pages[0].packets[0][9], 1, "mono");
    assert_eq!(
        u16::from_le_bytes([pages[0].packets[0][10], pages[0].packets[0][11]]),
        312
    );
    assert_eq!(&pages[1].packets[0][..8], b"OpusTags");
    assert_eq!((pages[0].granule, pages[1].granule), (0, 0));
    assert!(pages.iter().all(|p| p.serial == 7));
    assert!(pages.iter().enumerate().all(|(i, p)| p.sequence == i as u32));
    let audio = &pages[2..];
    assert_eq!(audio.iter().map(|p| p.packets.len()).sum::<usize>(), 60);
    assert!(audio.iter().all(|p| p.packets.iter().all(|x| x.len() == 300)));
    // one second a page: 50 packets, then the 10 left in the last page, which ends the stream
    assert_eq!(audio[0].packets.len(), 50);
    assert_eq!(audio[0].granule, 312 + 50 * 960);
    let last = audio.last().unwrap();
    assert_eq!(last.header_type, 0x04);
    assert_eq!(last.granule, 312 + 60 * 960);
}

#[test]
fn a_gap_is_a_jump_in_granule_positions_at_a_page_boundary() {
    let mut writer = OggOpusWriter::new(Cursor::new(Vec::new()), 1, 0).unwrap();
    for n in 0..10u64 {
        writer.write(n * 960, 960, &[0xF8, 1, 2]).unwrap();
    }
    // two seconds missing
    for n in 110..115u64 {
        writer.write(n * 960, 960, &[0xF8, 1, 2]).unwrap();
    }
    assert_eq!(writer.duration_ms(), 115 * 20);
    let (out, _) = writer.finish().unwrap();
    let pages = pages(&out.into_inner());
    let audio = &pages[2..];
    assert_eq!(audio.len(), 2, "the gap ends a page");
    assert_eq!((audio[0].packets.len(), audio[0].granule), (10, 10 * 960));
    assert_eq!((audio[1].packets.len(), audio[1].granule), (5, 115 * 960));
    assert_eq!(
        audio.iter().map(|p| p.packets.len()).sum::<usize>(),
        15,
        "no packet made up for the gap"
    );
}

/// Every packet of `bytes`, or the first error.
fn all(bytes: &[u8]) -> Result<Vec<Vec<u8>>, String> {
    packets(bytes).map(|packet| packet.map(Cow::into_owned)).collect()
}

#[test]
fn the_reader_gives_the_first_streams_packets_whole() {
    let mut writer = OggOpusWriter::new(Cursor::new(Vec::new()), 3, 0).unwrap();
    // 600 bytes: three lacing values, 255, 255 and 90, in one page
    let long = vec![0xF8u8; 600];
    writer.write(0, 960, &long).unwrap();
    writer.write(960, 960, &[0xF8, 1]).unwrap();
    let (out, _) = writer.finish().unwrap();
    let mut bytes = out.into_inner();
    let read = all(&bytes).unwrap();
    assert!(read[0].starts_with(b"OpusHead") && read[1].starts_with(b"OpusTags"));
    assert_eq!(&read[2..], &[long.clone(), vec![0xF8, 1]]);
    // a page of another stream is skipped
    let mut other = OggOpusWriter::new(Cursor::new(Vec::new()), 4, 0).unwrap();
    other.write(0, 960, &[0xF8, 9, 9]).unwrap();
    bytes.extend_from_slice(&other.finish().unwrap().0.into_inner());
    assert_eq!(all(&bytes).unwrap().len(), 4);
    assert!(all(b"RIFF not an ogg page at all, nor anything").is_err());
    assert!(all(&bytes[..30]).is_err(), "a short page");
}

/// Voicemail's file: 48 kHz PCM encoded a frame at a time, decoded back about as long, and cut at the longest asked for.
#[test]
fn an_opus_file_decodes_back_to_its_audio() {
    let pcm = tone(440.0, 8_000.0, 48_000, 75 * FRAME);
    let mut file = OpusFile::new(Vec::new(), 9).unwrap();
    for frame in pcm.chunks(FRAME) {
        file.push(frame).unwrap();
    }
    assert_eq!(file.duration_ms(), 1_500);
    let bytes = file.finish().unwrap();
    let read = all(&bytes).unwrap();
    assert!(read[0].starts_with(b"OpusHead") && read[1].starts_with(b"OpusTags"));
    let back = decode_opus(&bytes, 60).unwrap();
    assert!(
        (71_000..=76_000).contains(&back.len()),
        "1.5 s of audio: {} samples",
        back.len()
    );
    let loud = back.iter().filter(|s| s.unsigned_abs() > 2000).count();
    assert!(loud > back.len() / 4, "the tone is in it: {loud} loud samples");
    assert_eq!(decode_opus(&bytes, 1).unwrap().len(), 48_000, "cut at a second");
    assert_eq!(encode_opus(&pcm, 9).unwrap(), bytes, "encode_opus is the same file");
}

/// A recorder's gap comes back as silence on the file's own timeline (a recording's transcript, plans/archive/Machine-Learning.md
/// §2.9): half a second of tone, two seconds missing, half a second of tone, decoded at 16 kHz.
#[test]
fn a_timed_decode_keeps_a_gap_as_silence() {
    let mut encoder = crate::opus::OpusEncoder::new(crate::opus::VOICE_BITRATE).unwrap();
    let pcm = tone(440.0, 8_000.0, 48_000, FRAME);
    let mut writer = OggOpusWriter::new(Cursor::new(Vec::new()), 5, 0).unwrap();
    for n in (0..25u64).chain(125..150) {
        let packet = encoder.encode(&pcm).unwrap().to_vec();
        writer.write(n * FRAME as u64, FRAME as u32, &packet).unwrap();
    }
    let bytes = writer.finish().unwrap().0.into_inner();
    let timed = decode_opus_timed(&bytes, 16_000, 60).unwrap();
    assert_eq!(timed.len(), 150 * 320, "three seconds at 16 kHz, the gap included");
    let loud = |from: usize, to: usize| timed[from..to].iter().filter(|s| s.unsigned_abs() > 1500).count();
    assert!(loud(1_600, 8_000) > 3_000, "the first tone");
    assert_eq!(loud(9_000, 39_000), 0, "the gap is silent");
    assert!(loud(41_600, 48_000) > 3_000, "the second tone, at 2.5 s");
    // the plain decode runs the two halves together
    assert_eq!(decode_opus(&bytes, 60).unwrap().len(), 50 * FRAME);
    assert_eq!(
        decode_opus_timed(&bytes, 16_000, 1).unwrap().len(),
        16_000,
        "cut at a second"
    );
}
