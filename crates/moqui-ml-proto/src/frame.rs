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

//! Frames (plans/archive/ML-Helper.md §2.1): an 8-byte prefix, the header's length and the payload's (each a
//! little-endian u32), then the header (one JSON object) and the payload (raw bytes, samples as little-endian f32 or
//! i16). A header is at most [`MAX_HEADER`] bytes and a payload at most [`MAX_PAYLOAD`]; a longer one is refused before
//! a byte of it is written or read (the reader then cannot find the next frame, and the link ends). A stream that ends
//! inside a frame is [`ProtoError::Truncated`], never a wait for bytes that will not come; one that ends between frames
//! is the end.

use std::io::{self, Read, Write};

use crate::ProtoError;

/// The prefix: the header's length and the payload's.
pub const PREFIX_LEN: usize = 8;
/// The longest header: a conversation's messages, a transcript's segments and their words.
pub const MAX_HEADER: usize = 16 * 1024 * 1024;
/// The longest payload: about 17 minutes of 16 kHz f32 speech, or 64 MiB of embeddings. A longer input crosses as a
/// file (`message::Envelope::to_frame`).
pub const MAX_PAYLOAD: usize = 64 * 1024 * 1024;

/// One frame: its header (JSON) and its payload.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Frame {
    pub header: Vec<u8>,
    pub payload: Vec<u8>,
}

/// `header` and `payload` as one frame, refused whole when either is over its limit or the header is empty; flushed,
/// so a streamed frame of speech is not held in a buffer.
pub fn write_frame<W: Write>(out: &mut W, header: &[u8], payload: &[u8]) -> Result<(), ProtoError> {
    let (header_len, payload_len) = (header.len() as u64, payload.len() as u64);
    check(header_len, payload_len)?;
    let mut prefix = [0u8; PREFIX_LEN];
    let (head, tail) = prefix.split_at_mut(4);
    head.copy_from_slice(&u32_len("header", header_len)?.to_le_bytes());
    tail.copy_from_slice(&u32_len("payload", payload_len)?.to_le_bytes());
    out.write_all(&prefix)?;
    out.write_all(header)?;
    out.write_all(payload)?;
    out.flush()?;
    Ok(())
}

/// The next frame, or `None` when the stream ends between frames.
pub fn read_frame<R: Read>(input: &mut R) -> Result<Option<Frame>, ProtoError> {
    let mut prefix = [0u8; PREFIX_LEN];
    match read_full(input, &mut prefix)? {
        0 => return Ok(None),
        PREFIX_LEN => {}
        got => {
            return Err(ProtoError::Truncated {
                expected: PREFIX_LEN as u64,
                got: got as u64,
            })
        }
    }
    let (header_len, payload_len) = lengths(&prefix)?;
    let expected = (PREFIX_LEN + header_len + payload_len) as u64;
    let mut header = vec![0u8; header_len];
    let got = read_full(input, &mut header)?;
    if got < header_len {
        return Err(ProtoError::Truncated {
            expected,
            got: (PREFIX_LEN + got) as u64,
        });
    }
    let mut payload = vec![0u8; payload_len];
    let got = read_full(input, &mut payload)?;
    if got < payload_len {
        return Err(ProtoError::Truncated {
            expected,
            got: (PREFIX_LEN + header_len + got) as u64,
        });
    }
    Ok(Some(Frame { header, payload }))
}

/// Frames out of bytes as they come, with no I/O of its own: for a caller that reads on its own terms (an async
/// driver's pipe, a test). It holds at most one frame and the bytes of one read past it; after an error the stream is
/// out of step, and every later feed is refused.
#[derive(Debug, Default)]
pub struct FrameDecoder {
    buf: Vec<u8>,
    broken: Option<ProtoError>,
}

impl FrameDecoder {
    pub fn new() -> FrameDecoder {
        FrameDecoder::default()
    }

    /// The frames `bytes` complete.
    pub fn feed(&mut self, bytes: &[u8]) -> Result<Vec<Frame>, ProtoError> {
        if let Some(error) = &self.broken {
            return Err(error.clone());
        }
        self.buf.extend_from_slice(bytes);
        let mut frames = Vec::new();
        let mut at = 0;
        while let Some(prefix) = self.buf.get(at..at + PREFIX_LEN) {
            let prefix: [u8; PREFIX_LEN] = prefix.try_into().expect("a slice of PREFIX_LEN bytes");
            let (header_len, payload_len) = match lengths(&prefix) {
                Ok(lengths) => lengths,
                Err(error) => {
                    self.buf.clear();
                    self.broken = Some(error.clone());
                    return Err(error);
                }
            };
            let start = at + PREFIX_LEN;
            let end = start + header_len + payload_len;
            let Some(body) = self.buf.get(start..end) else {
                break;
            };
            let (header, payload) = body.split_at(header_len);
            frames.push(Frame {
                header: header.to_vec(),
                payload: payload.to_vec(),
            });
            at = end;
        }
        self.buf.drain(..at);
        Ok(frames)
    }

    /// The bytes held of a frame not yet complete.
    pub fn buffered(&self) -> usize {
        self.buf.len()
    }

    /// At the end of the stream: an error when it ended inside a frame.
    pub fn finish(&self) -> Result<(), ProtoError> {
        if self.buf.is_empty() {
            return Ok(());
        }
        let expected = match self
            .buf
            .get(..PREFIX_LEN)
            .map(|p| p.try_into().expect("PREFIX_LEN bytes"))
        {
            Some(prefix) => lengths(&prefix).map_or(PREFIX_LEN, |(h, p)| PREFIX_LEN + h + p),
            None => PREFIX_LEN,
        };
        Err(ProtoError::Truncated {
            expected: expected as u64,
            got: self.buf.len() as u64,
        })
    }
}

/// The header's and payload's lengths of a prefix, checked against their limits.
fn lengths(prefix: &[u8; PREFIX_LEN]) -> Result<(usize, usize), ProtoError> {
    let (head, tail) = prefix.split_at(4);
    let header_len = u32::from_le_bytes(head.try_into().expect("4 bytes"));
    let payload_len = u32::from_le_bytes(tail.try_into().expect("4 bytes"));
    check(u64::from(header_len), u64::from(payload_len))?;
    // within the limits checked just above, which fit in a usize on every target this builds for
    let header = usize::try_from(header_len).map_err(|e| ProtoError::Frame(e.to_string()))?;
    let payload = usize::try_from(payload_len).map_err(|e| ProtoError::Frame(e.to_string()))?;
    Ok((header, payload))
}

fn check(header_len: u64, payload_len: u64) -> Result<(), ProtoError> {
    if header_len == 0 {
        return Err(ProtoError::Frame("a frame has a header".to_string()));
    }
    if header_len > MAX_HEADER as u64 {
        return Err(ProtoError::TooLarge {
            part: "header",
            len: header_len,
            max: MAX_HEADER as u64,
        });
    }
    if payload_len > MAX_PAYLOAD as u64 {
        return Err(ProtoError::TooLarge {
            part: "payload",
            len: payload_len,
            max: MAX_PAYLOAD as u64,
        });
    }
    Ok(())
}

fn u32_len(part: &'static str, len: u64) -> Result<u32, ProtoError> {
    u32::try_from(len).map_err(|_| ProtoError::TooLarge {
        part,
        len,
        max: u64::from(u32::MAX),
    })
}

/// Reads until `buf` is full or the stream ends; the bytes read. A short read is waited past, an interrupted one
/// retried.
fn read_full<R: Read>(input: &mut R, buf: &mut [u8]) -> io::Result<usize> {
    let mut got = 0;
    while got < buf.len() {
        match input.read(&mut buf[got..]) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(got)
}

#[cfg(test)]
#[path = "frame_tests.rs"]
mod tests;
