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

//! Opus out of a WebM (plans/archive/Media.md §2.5): a recorder's live file (a Segment and Clusters of unknown size, no lacing)
//! and a muxer's (known sizes, a BlockGroup, Xiph and EBML lacing) read to the same packets, written as Ogg Opus that
//! decodes to the tone it was, its OpusHead kept; what is not a WebM, has no Opus track or is cut short.

use super::{opus_track, to_ogg_opus};
use crate::ogg::{decode_opus, packets};
use crate::opus::OpusEncoder;
use crate::test_util::{best_correlation, tone};
use crate::FRAME;

fn id(value: u32) -> Vec<u8> {
    let bytes = value.to_be_bytes();
    let skip = bytes.iter().take_while(|byte| **byte == 0).count();
    bytes[skip..].to_vec()
}

fn size(value: usize) -> Vec<u8> {
    // eight bytes: one rule for every size here
    let mut out = (value as u64).to_be_bytes().to_vec();
    out[0] = 0x01;
    out
}

const UNKNOWN: [u8; 8] = [0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF];

fn element(element_id: u32, body: &[u8]) -> Vec<u8> {
    [id(element_id), size(body.len()), body.to_vec()].concat()
}

fn live(element_id: u32) -> Vec<u8> {
    [id(element_id), UNKNOWN.to_vec()].concat()
}

fn head(channels: u8, pre_skip: u16) -> Vec<u8> {
    let mut head = b"OpusHead".to_vec();
    head.push(1);
    head.push(channels);
    head.extend_from_slice(&pre_skip.to_le_bytes());
    head.extend_from_slice(&48_000u32.to_le_bytes());
    head.extend_from_slice(&0i16.to_le_bytes());
    head.push(0);
    head
}

fn ebml_header() -> Vec<u8> {
    element(super::EBML, &element(super::DOC_TYPE, b"webm"))
}

fn tracks(opus_head: &[u8]) -> Vec<u8> {
    // a video track first, which is passed over, then the Opus one as track 2
    let video = element(
        super::TRACK_ENTRY,
        &[element(super::TRACK_NUMBER, &[1]), element(super::CODEC_ID, b"V_VP8")].concat(),
    );
    let audio = element(
        super::TRACK_ENTRY,
        &[
            element(super::TRACK_NUMBER, &[2]),
            element(super::CODEC_ID, b"A_OPUS"),
            element(super::CODEC_PRIVATE, opus_head),
        ]
        .concat(),
    );
    element(super::TRACKS, &[video, audio].concat())
}

fn simple_block(track: u8, frame: &[u8]) -> Vec<u8> {
    element(super::SIMPLE_BLOCK, &[&[0x80 | track, 0, 0, 0x80][..], frame].concat())
}

/// Two seconds of a tone as Opus packets, and the tone.
fn encoded() -> (Vec<Vec<u8>>, Vec<i16>) {
    let pcm = tone(440.0, 8_000.0, 48_000, 48_000 * 2);
    let mut encoder = OpusEncoder::new(32_000).unwrap();
    let packets = pcm
        .chunks(FRAME)
        .map(|frame| encoder.encode(frame).unwrap().to_vec())
        .collect();
    (packets, pcm)
}

fn recorder_file(packets: &[Vec<u8>]) -> Vec<u8> {
    let mut file = ebml_header();
    file.extend(live(super::SEGMENT));
    file.extend(element(0x1549_A966, &element(0x2A_D7B1, &[0x0F, 0x42, 0x40])));
    file.extend(tracks(&head(1, 312)));
    for (index, chunk) in packets.chunks(25).enumerate() {
        file.extend(live(super::CLUSTER));
        file.extend(element(0xE7, &[(index * 2) as u8]));
        for packet in chunk {
            // a video frame between, of the other track
            file.extend(simple_block(1, &[9, 9, 9]));
            file.extend(simple_block(2, packet));
        }
    }
    file
}

#[test]
fn a_recorders_live_webm_is_written_as_ogg_opus_that_plays_the_same() {
    let (packets, pcm) = encoded();
    let file = recorder_file(&packets);
    let track = opus_track(&file).unwrap();
    assert_eq!(track.packets, packets);
    assert_eq!(track.head, head(1, 312));

    let remuxed = to_ogg_opus(&file, 7).unwrap();
    assert!(remuxed.duration_ms.abs_diff(2_000) <= 20, "{} ms", remuxed.duration_ms);
    let ogg = remuxed.ogg;
    let read = crate::ogg::packets(&ogg).collect::<Result<Vec<_>, _>>().unwrap();
    assert_eq!(read[0], head(1, 312), "the OpusHead kept");
    assert_eq!(&read[2..], &packets[..]);
    let decoded = decode_opus(&ogg, 10).unwrap();
    assert!(decoded.len().abs_diff(pcm.len()) <= FRAME, "{} samples", decoded.len());
    let (correlation, _) = best_correlation(&pcm[4_800..9_600], &decoded[4_800..], 960);
    assert!(correlation > 0.9, "correlation {correlation}");
}

#[test]
fn a_muxers_webm_with_block_groups_and_lacing_reads_to_the_same_packets() {
    let (packets, _) = encoded();
    let (a, b, c) = (&packets[0], &packets[1], &packets[2]);
    // Xiph lacing of three frames, each size but the last as 255s and a byte
    let xiph_sizes: Vec<u8> = [a.len(), b.len()]
        .iter()
        .flat_map(|len| {
            let mut out = vec![255u8; len / 255];
            out.push((len % 255) as u8);
            out
        })
        .collect();
    let xiph = element(
        super::SIMPLE_BLOCK,
        &[&[0x82, 0, 0, 0x82, 2][..], &xiph_sizes, a, b, c].concat(),
    );
    // EBML lacing: the first size, then the difference (a one-byte signed vint, bias 63)
    let delta = (b.len() as i64 - a.len() as i64 + 63) as u8 | 0x80;
    let ebml_laced = element(
        super::BLOCK_GROUP,
        &element(
            super::BLOCK,
            &[
                &[0x82, 0, 0, 0x06, 2][..],
                &[0x40 | (a.len() >> 8) as u8, a.len() as u8],
                &[delta],
                a,
                b,
                c,
            ]
            .concat(),
        ),
    );
    let mut body = tracks(&head(2, 120));
    body.extend(element(
        super::CLUSTER,
        &[element(0xE7, &[0]), xiph, ebml_laced].concat(),
    ));
    let file = [ebml_header(), element(super::SEGMENT, &body)].concat();
    let track = opus_track(&file).unwrap();
    assert_eq!(track.head, head(2, 120));
    assert_eq!(
        track.packets,
        vec![a.clone(), b.clone(), c.clone(), a.clone(), b.clone(), c.clone()]
    );
    let ogg = to_ogg_opus(&file, 1).unwrap().ogg;
    assert_eq!(packets_of(&ogg)[0][9], 2, "two channels kept");
}

fn packets_of(ogg: &[u8]) -> Vec<Vec<u8>> {
    packets(ogg).map(|packet| packet.unwrap().into_owned()).collect()
}

#[test]
fn a_file_cut_short_keeps_its_frames_and_what_is_not_opus_in_webm_is_refused() {
    let (packets, _) = encoded();
    let file = recorder_file(&packets);
    let cut = &file[..file.len() - 30];
    let track = opus_track(cut).unwrap();
    assert_eq!(track.packets.len(), packets.len() - 1);

    assert!(opus_track(b"OggS not a webm").is_err());
    assert!(opus_track(&element(super::EBML, &element(super::DOC_TYPE, b"qt  "))).is_err());
    // a WebM with no Opus track
    let video_only = [
        ebml_header(),
        element(
            super::SEGMENT,
            &element(
                super::TRACKS,
                &element(
                    super::TRACK_ENTRY,
                    &[element(super::TRACK_NUMBER, &[1]), element(super::CODEC_ID, b"V_VP8")].concat(),
                ),
            ),
        ),
    ]
    .concat();
    assert!(opus_track(&video_only).unwrap_err().contains("no Opus track"));
    // an Opus track with no frames
    let empty = [ebml_header(), element(super::SEGMENT, &tracks(&head(1, 312)))].concat();
    assert!(opus_track(&empty).unwrap_err().contains("no Opus audio"));
}

#[test]
fn an_opus_head_this_server_would_not_read_is_refused() {
    let (packets, _) = encoded();
    let with_head = |opus_head: Vec<u8>| {
        let mut body = tracks(&opus_head);
        body.extend(element(super::CLUSTER, &simple_block(2, &packets[0])));
        [ebml_header(), element(super::SEGMENT, &body)].concat()
    };
    assert!(opus_track(&with_head(head(1, 312))).is_ok());
    // three channels with mapping family 0, a version past 0.x, a head cut short
    assert!(opus_track(&with_head(head(3, 312))).is_err());
    let mut later = head(1, 312);
    later[8] = 0x10;
    assert!(opus_track(&with_head(later)).is_err());
    assert!(opus_track(&with_head(head(1, 312)[..18].to_vec())).is_err());
}
