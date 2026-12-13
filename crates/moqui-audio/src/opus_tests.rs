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

//! The Opus codec (plans/archive/Comms-Framework.md §6.2, the M0 gate): a round trip at the tone's level, loss
//! concealment and FEC recovery, the packet check before the library reads a packet (SEC-COM-87), and a panic in the
//! library caught as one dropped packet.

use super::{packet_valid, OpusDecoder, OpusEncoder, VOICE_BITRATE};
use crate::test_util::{best_correlation, tone};
use crate::{level_dbov, FRAME};

/// SEC-COM-87: a panic in the opus library on a packet is caught on the decoding thread: that packet is undecodable,
/// the decoder is made anew and decodes the next one.
#[test]
fn a_panic_in_the_opus_decoder_drops_one_packet() {
    let pcm = tone(440.0, 8_000.0, 48_000, 48_000);
    let mut encoder = OpusEncoder::new(VOICE_BITRATE).expect("an encoder");
    let mut decoder = OpusDecoder::new().expect("a decoder");
    let caught = decoder.guarded(|_, _| -> usize { panic!("a hostile packet") });
    assert_eq!(caught, None);
    let packet = encoder.encode(&pcm[..FRAME]).expect("encoded").to_vec();
    let mut back = Vec::new();
    assert_eq!(decoder.decode(&packet, &mut back).expect("decoded"), FRAME);
}

/// SEC-COM-87: a packet is checked against RFC 6716 §3.4 before the library reads it; real ones pass, and a frame
/// count, a length or a padding past the packet is refused (and so is a leg past its failures).
#[test]
fn an_opus_packet_is_checked_before_it_is_decoded() {
    let pcm = tone(440.0, 8_000.0, 48_000, 48_000);
    let mut encoder = OpusEncoder::new(VOICE_BITRATE).expect("an encoder");
    let packet = encoder.encode(&pcm[..FRAME]).expect("encoded").to_vec();
    assert!(packet_valid(&packet));
    assert!(!packet_valid(&[]));
    // code 0: one frame of at most 1275 bytes
    assert!(packet_valid(&[0x78, 1, 2, 3]));
    assert!(!packet_valid(&[vec![0x78], vec![0; 1276]].concat()));
    // code 1: two equal frames
    assert!(!packet_valid(&[0x79, 1, 2, 3]));
    // code 2: a first frame's length past the packet
    assert!(!packet_valid(&[0x7a, 200, 1, 2]));
    assert!(packet_valid(&[0x7a, 2, 1, 2, 3]));
    // code 3: no frames, too long in all, padding past the end, a VBR length past the end
    assert!(!packet_valid(&[0x7b, 0x00]));
    assert!(!packet_valid(&[0x7b, 0x3f, 0]));
    assert!(!packet_valid(&[0x7b, 0x42, 200, 1]));
    assert!(!packet_valid(&[0x7b, 0x82, 250, 1, 2]));
    assert!(packet_valid(&[0x7b, 0x02, 1, 2]));
    let mut decoder = OpusDecoder::new().expect("a decoder");
    let mut back = Vec::new();
    for _ in 0..100 {
        assert!(decoder.decode(&[0x7a, 200, 1, 2], &mut back).is_err());
    }
    assert!(decoder.stopped(), "a leg past its failures is no longer decoded");
    assert!(decoder.decode(&packet, &mut back).is_err());
}

#[test]
fn opus_round_trips_a_tone_at_its_level() {
    let pcm = tone(440.0, 8_000.0, 48_000, 48_000);
    let mut encoder = OpusEncoder::new(VOICE_BITRATE).expect("an encoder");
    let mut decoder = OpusDecoder::new().expect("a decoder");
    let mut back = Vec::new();
    let mut bytes = 0;
    for frame in pcm.as_chunks::<FRAME>().0 {
        let packet = encoder.encode(frame).expect("encoded").to_vec();
        bytes += packet.len();
        decoder.decode(&packet, &mut back).expect("decoded");
    }
    assert_eq!(back.len(), pcm.len());
    let (corr, lag) = best_correlation(&pcm, &back, 1_200);
    assert!(corr > 0.99, "opus tone correlation {corr:.4} at lag {lag}");
    let level = level_dbov(&back[9_600..]) - level_dbov(&pcm[9_600..]);
    assert!(level.abs() < 1.0, "opus level moved {level:.2} dB");
    // VBR keeps near its 32 kbit/s budget for a tone
    assert!(bytes * 8 < 64_000, "opus spent {} bits a second", bytes * 8);
}

#[test]
fn opus_conceals_and_recovers_a_lost_frame() {
    let pcm = tone(300.0, 8_000.0, 48_000, 48_000);
    let mut encoder = OpusEncoder::new(VOICE_BITRATE).expect("an encoder");
    let packets: Vec<Vec<u8>> = pcm
        .as_chunks::<FRAME>()
        .0
        .iter()
        .map(|f| encoder.encode(f).expect("encoded").to_vec())
        .collect();
    let mut decoder = OpusDecoder::new().expect("a decoder");
    let mut out = Vec::new();
    for (i, p) in packets.iter().enumerate() {
        if i == 20 {
            decoder.recover(&packets[21], FRAME, &mut out);
        } else if i == 30 {
            decoder.conceal(FRAME, &mut out);
        } else {
            decoder.decode(p, &mut out).expect("decoded");
        }
    }
    assert_eq!(out.len(), pcm.len(), "a lost frame still fills its 20 ms");
    for lost in [20, 30] {
        let frame = &out[lost * FRAME..(lost + 1) * FRAME];
        assert!(level_dbov(frame) > -30.0, "frame {lost} is not a dropout");
    }
}
