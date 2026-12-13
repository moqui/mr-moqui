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

//! Framing on a byte stream (serial and TCP): a marker byte, `<` to the radio and `>` from it, a 2-byte
//! little-endian length and the payload (`ArduinoSerialInterface.cpp`, `wifi/SerialWifiInterface.cpp`). Bluetooth
//! needs none of this: one characteristic write or notification is one frame.

use super::consts::{MARKER_FROM_RADIO, MARKER_TO_RADIO, MAX_FRAME_SIZE};

/// Which way a frame goes, which fixes its marker byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// App to radio, `<`.
    ToRadio,
    /// Radio to app, `>`.
    FromRadio,
}

impl Direction {
    pub fn marker(self) -> u8 {
        match self {
            Direction::ToRadio => MARKER_TO_RADIO,
            Direction::FromRadio => MARKER_FROM_RADIO,
        }
    }
}

/// A payload longer than [`MAX_FRAME_SIZE`], which the radio refuses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameTooLong(pub usize);

impl std::fmt::Display for FrameTooLong {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "frame of {} bytes is over the companion limit of {MAX_FRAME_SIZE}",
            self.0
        )
    }
}

impl std::error::Error for FrameTooLong {}

/// One payload as stream bytes: marker, length (LSB first) and payload.
pub fn encode_frame(direction: Direction, payload: &[u8]) -> Result<Vec<u8>, FrameTooLong> {
    if payload.len() > MAX_FRAME_SIZE {
        return Err(FrameTooLong(payload.len()));
    }
    let mut out = Vec::with_capacity(payload.len() + 3);
    out.push(direction.marker());
    out.extend_from_slice(&(payload.len() as u16).to_le_bytes());
    out.extend_from_slice(payload);
    Ok(out)
}

enum State {
    /// Looking for the marker; any other byte is skipped (a serial port can carry a boot banner or CLI text).
    Hunting,
    LengthLow,
    LengthHigh(u8),
    Payload(usize),
}

/// Splits a byte stream into frames, whatever the reads' boundaries: a frame across several reads, or several frames
/// in one. A length of zero is ignored, as the firmware ignores it; a length over [`MAX_FRAME_SIZE`] is taken for a
/// false marker and the hunt starts again at the byte after it.
pub struct FrameDecoder {
    marker: u8,
    state: State,
    buf: Vec<u8>,
    skipped: u64,
}

impl FrameDecoder {
    /// A decoder for frames coming the given way: [`Direction::FromRadio`] in an app, [`Direction::ToRadio`] in a
    /// radio (the fake).
    pub fn new(direction: Direction) -> Self {
        FrameDecoder {
            marker: direction.marker(),
            state: State::Hunting,
            buf: Vec::new(),
            skipped: 0,
        }
    }

    /// Feeds bytes and returns every frame they complete, in order.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<Vec<u8>> {
        let mut frames = Vec::new();
        let mut rest = bytes;
        while let Some((&byte, tail)) = rest.split_first() {
            match self.state {
                State::Hunting => {
                    if byte == self.marker {
                        self.state = State::LengthLow;
                    } else {
                        self.skipped += 1;
                    }
                    rest = tail;
                }
                State::LengthLow => {
                    self.state = State::LengthHigh(byte);
                    rest = tail;
                }
                State::LengthHigh(low) => {
                    let len = usize::from(u16::from_le_bytes([low, byte]));
                    rest = tail;
                    if len == 0 {
                        self.state = State::Hunting;
                    } else if len > MAX_FRAME_SIZE {
                        // A false marker: count the three bytes as skipped and hunt from the next one. The two
                        // length bytes are not searched again; a marker inside them is lost, as one inside junk is.
                        self.skipped += 3;
                        self.state = State::Hunting;
                    } else {
                        self.buf.clear();
                        self.state = State::Payload(len);
                    }
                }
                State::Payload(len) => {
                    let want = len - self.buf.len();
                    let (take, after) = rest.split_at(want.min(rest.len()));
                    self.buf.extend_from_slice(take);
                    rest = after;
                    if self.buf.len() == len {
                        frames.push(std::mem::take(&mut self.buf));
                        self.state = State::Hunting;
                    }
                }
            }
        }
        frames
    }

    /// Bytes thrown away while looking for a frame: junk, and false markers.
    pub fn skipped(&self) -> u64 {
        self.skipped
    }

    /// Forgets a partial frame, as after a reconnect.
    pub fn reset(&mut self) {
        self.state = State::Hunting;
        self.buf.clear();
    }
}
