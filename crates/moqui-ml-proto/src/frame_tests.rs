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

use std::io::{Cursor, Read};

use super::*;

/// A reader that gives at most `step` bytes a read, and an interruption before each.
struct Trickle {
    bytes: Vec<u8>,
    at: usize,
    step: usize,
    interrupt: bool,
}

impl Trickle {
    fn new(bytes: Vec<u8>, step: usize) -> Trickle {
        Trickle {
            bytes,
            at: 0,
            step,
            interrupt: false,
        }
    }
}

impl Read for Trickle {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.interrupt = !self.interrupt;
        if self.interrupt {
            return Err(io::Error::from(io::ErrorKind::Interrupted));
        }
        let n = self.step.min(buf.len()).min(self.bytes.len() - self.at);
        buf[..n].copy_from_slice(&self.bytes[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

fn framed(frames: &[(&[u8], &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    for (header, payload) in frames {
        write_frame(&mut out, header, payload).expect("writes");
    }
    out
}

#[test]
fn frames_round_trip_with_their_payloads_byte_for_byte() {
    let payload: Vec<u8> = (0..=255u8).cycle().take(70_000).collect();
    let bytes = framed(&[(b"{\"a\":1}", &payload), (b"{}", b"")]);
    assert_eq!(&bytes[..4], &7u32.to_le_bytes());
    assert_eq!(&bytes[4..8], &70_000u32.to_le_bytes());
    let mut input = Cursor::new(bytes);
    let first = read_frame(&mut input).expect("reads").expect("a frame");
    assert_eq!(first.header, b"{\"a\":1}");
    assert_eq!(first.payload, payload);
    let second = read_frame(&mut input).expect("reads").expect("a frame");
    assert_eq!((second.header.as_slice(), second.payload.len()), (&b"{}"[..], 0));
    assert_eq!(read_frame(&mut input).expect("the end"), None);
}

/// A reader that gives a byte at a time, interrupted between, reads the same frames.
#[test]
fn partial_and_interrupted_reads_make_whole_frames() {
    let payload = vec![7u8; 1000];
    let bytes = framed(&[(b"{\"x\":true}", &payload), (b"{\"y\":2}", b"ab")]);
    let mut input = Trickle::new(bytes, 1);
    let first = read_frame(&mut input).expect("reads").expect("a frame");
    assert_eq!(
        (first.header.as_slice(), first.payload),
        (&b"{\"x\":true}"[..], payload)
    );
    let second = read_frame(&mut input).expect("reads").expect("a frame");
    assert_eq!(second.payload, b"ab");
    assert_eq!(read_frame(&mut input).expect("the end"), None);
}

/// A stream that ends in a prefix, a header or a payload is an error at once, not a wait.
#[test]
fn a_truncated_frame_is_an_error() {
    let bytes = framed(&[(b"{\"x\":1}", b"0123456789")]);
    for cut in [1, PREFIX_LEN, PREFIX_LEN + 3, bytes.len() - 1] {
        let error = read_frame(&mut Cursor::new(bytes[..cut].to_vec())).unwrap_err();
        assert_eq!(
            error,
            ProtoError::Truncated {
                expected: if cut < PREFIX_LEN {
                    PREFIX_LEN as u64
                } else {
                    bytes.len() as u64
                },
                got: cut as u64
            },
            "cut at {cut}"
        );
    }
    let mut decoder = FrameDecoder::new();
    assert!(decoder.feed(&bytes[..bytes.len() - 1]).expect("feeds").is_empty());
    assert!(matches!(decoder.finish(), Err(ProtoError::Truncated { .. })));
}

/// Over a limit, a frame is refused before a byte is written, and a prefix that says so before its bytes are read.
#[test]
fn an_oversize_frame_is_refused_both_ways() {
    let big = vec![0u8; MAX_PAYLOAD + 1];
    let mut out = Vec::new();
    let error = write_frame(&mut out, b"{}", &big).unwrap_err();
    assert!(matches!(error, ProtoError::TooLarge { part: "payload", .. }), "{error}");
    assert!(out.is_empty());
    assert!(matches!(write_frame(&mut out, b"", b""), Err(ProtoError::Frame(_))));
    assert!(out.is_empty());
    // a prefix claiming a header over the limit: refused with no header bytes there to read
    let mut prefix = Vec::new();
    prefix.extend_from_slice(&(MAX_HEADER as u32 + 1).to_le_bytes());
    prefix.extend_from_slice(&0u32.to_le_bytes());
    let error = read_frame(&mut Cursor::new(prefix.clone())).unwrap_err();
    assert!(matches!(error, ProtoError::TooLarge { part: "header", .. }), "{error}");
    // stray text on the stream reads as an absurd length, not as a frame
    let error = read_frame(&mut Cursor::new(b"Hello, world".to_vec())).unwrap_err();
    assert!(matches!(error, ProtoError::TooLarge { .. }), "{error}");
    // the decoder too, and it stays refused
    let mut decoder = FrameDecoder::new();
    assert!(decoder.feed(&prefix).is_err());
    assert!(decoder.feed(&framed(&[(b"{}", b"")])).is_err());
}

/// Bytes fed in any pieces make the frames written, payloads intact.
#[test]
fn the_decoder_makes_frames_of_bytes_in_any_pieces() {
    let payload: Vec<u8> = (0..5000u32).flat_map(|n| (n as f32).to_le_bytes()).collect();
    let bytes = framed(&[(b"{\"a\":1}", &payload), (b"{\"b\":2}", b""), (b"{\"c\":3}", b"xyz")]);
    for step in [1, 3, 8, 1000, bytes.len()] {
        let mut decoder = FrameDecoder::new();
        let mut frames = Vec::new();
        for piece in bytes.chunks(step) {
            frames.extend(decoder.feed(piece).expect("feeds"));
        }
        decoder.finish().expect("ends between frames");
        assert_eq!(frames.len(), 3, "step {step}");
        assert_eq!(frames[0].payload, payload);
        assert_eq!(frames[2].payload, b"xyz");
        assert_eq!(decoder.buffered(), 0);
    }
}
