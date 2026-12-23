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

//! A video of JPEG frames in an AVI file (RIFF, Motion JPEG), which is what the media helper is given to make a WebM of:
//! frames are written as they come, and no video encoder is needed here.

use std::io::{self, Seek, SeekFrom, Write};

/// The most bytes of a file: its sizes are 32 bits, and some readers take them as signed.
const MAX_BYTES: u64 = 1 << 30;
/// The bytes before the first frame.
const HEADER: usize = 224;

/// An AVI file being written.
pub struct Avi<W: Write + Seek> {
    out: W,
    width: u32,
    height: u32,
    fps: u32,
    /// Where each frame's chunk starts, from the `movi` list's name, and its bytes.
    index: Vec<(u32, u32)>,
    /// The next chunk's place, as in `index`.
    at: u32,
}

fn past() -> io::Error {
    io::Error::other("the video is too large for its file")
}

impl<W: Write + Seek> Avi<W> {
    /// A file of `width` by `height` at `fps` frames a second, written to `out` from its start.
    ///
    /// # Errors
    ///
    /// When it cannot be written.
    pub fn new(mut out: W, width: u32, height: u32, fps: u32) -> io::Result<Self> {
        out.write_all(&[0; HEADER])?;
        Ok(Avi {
            out,
            width,
            height,
            fps,
            index: Vec::new(),
            at: 4,
        })
    }

    /// The next frame, a JPEG file.
    ///
    /// # Errors
    ///
    /// When it cannot be written, or the file would be too large.
    pub fn frame(&mut self, jpeg: &[u8]) -> io::Result<()> {
        let length = u32::try_from(jpeg.len()).map_err(|_| past())?;
        // a chunk starts at an even place
        let next = u64::from(self.at) + 8 + u64::from(length) + u64::from(length % 2);
        if next > MAX_BYTES {
            return Err(past());
        }
        self.out.write_all(b"00dc")?;
        self.out.write_all(&length.to_le_bytes())?;
        self.out.write_all(jpeg)?;
        if length % 2 == 1 {
            self.out.write_all(&[0])?;
        }
        self.index.push((self.at, length));
        self.at = u32::try_from(next).map_err(|_| past())?;
        Ok(())
    }

    /// The end of the file: its index, and then its header, which has the sizes.
    ///
    /// # Errors
    ///
    /// When it cannot be written.
    pub fn finish(mut self) -> io::Result<W> {
        let count = u32::try_from(self.index.len()).map_err(|_| past())?;
        self.out.write_all(b"idx1")?;
        self.out.write_all(&(16 * count).to_le_bytes())?;
        for (at, length) in &self.index {
            self.out.write_all(b"00dc")?;
            // every frame is a key frame
            for number in [0x10, *at, *length] {
                self.out.write_all(&number.to_le_bytes())?;
            }
        }
        self.out.seek(SeekFrom::Start(0))?;
        self.out.write_all(&self.header(count))?;
        self.out.flush()?;
        Ok(self.out)
    }

    fn header(&self, count: u32) -> Vec<u8> {
        let largest = self.index.iter().map(|(_, length)| *length).max().unwrap_or(0);
        let mut bytes = Vec::with_capacity(HEADER);
        let mut put = |name: &[u8; 4], numbers: &[u32]| {
            bytes.extend_from_slice(name);
            numbers
                .iter()
                .for_each(|number| bytes.extend_from_slice(&number.to_le_bytes()));
        };
        let list = u32::from_le_bytes(*b"LIST");
        let name = |name: &[u8; 4]| u32::from_le_bytes(*name);
        let (width, height, fps) = (self.width, self.height, self.fps.max(1));
        // all but the first 8 bytes: the header, the frames, and the index with its own 8
        let whole = HEADER as u32 - 8 + (self.at - 4) + 8 + 16 * count;
        put(b"RIFF", &[whole, name(b"AVI "), list, 192, name(b"hdrl")]);
        let per_second = largest.saturating_mul(fps);
        // it has an index; one stream
        put(
            b"avih",
            &[
                56,
                1_000_000 / fps,
                per_second,
                0,
                0x10,
                count,
                0,
                1,
                largest,
                width,
                height,
                0,
                0,
                0,
                0,
            ],
        );
        put(b"LIST", &[116, name(b"strl")]);
        let shape = (height & 0xffff) << 16 | (width & 0xffff);
        put(
            b"strh",
            &[
                56,
                name(b"vids"),
                name(b"MJPG"),
                0,
                0,
                0,
                1,
                fps,
                0,
                count,
                largest,
                u32::MAX,
                0,
                0,
                shape,
            ],
        );
        let raw = width.saturating_mul(height).saturating_mul(3);
        // one plane of 24 bits
        put(
            b"strf",
            &[40, 40, width, height, 24 << 16 | 1, name(b"MJPG"), raw, 0, 0, 0, 0],
        );
        put(b"LIST", &[self.at, name(b"movi")]);
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn number(bytes: &[u8], at: usize) -> usize {
        u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize
    }

    #[test]
    fn the_sizes_and_the_index_lead_to_each_frame() {
        let mut avi = Avi::new(io::Cursor::new(Vec::new()), 832, 480, 24).unwrap();
        let frames: [&[u8]; 3] = [b"odd", b"even", b"longer"];
        for frame in frames {
            avi.frame(frame).unwrap();
        }
        let bytes = avi.finish().unwrap().into_inner();
        assert_eq!((&bytes[..4], &bytes[8..12]), (&b"RIFF"[..], &b"AVI "[..]));
        assert_eq!(number(&bytes, 4), bytes.len() - 8);
        // the lists and their chunks one after another, to the end
        let (mut at, mut names) = (12, Vec::new());
        while at < bytes.len() {
            names.push(String::from_utf8_lossy(&bytes[at..at + 4]).into_owned());
            at += 8 + number(&bytes, at + 4);
        }
        assert_eq!((at, names.join(" ").as_str()), (bytes.len(), "LIST LIST idx1"));
        assert_eq!(&bytes[HEADER - 4..HEADER], b"movi");
        let index = bytes.len() - 48;
        for (n, frame) in frames.iter().enumerate() {
            let entry = index + 16 * n;
            let start = HEADER - 4 + number(&bytes, entry + 8);
            assert_eq!(&bytes[start..start + 4], b"00dc");
            assert_eq!(number(&bytes, start + 4), number(&bytes, entry + 12));
            assert_eq!(&bytes[start + 8..start + 8 + frame.len()], *frame);
        }
    }

    #[test]
    fn a_file_past_its_bound_is_refused() {
        let mut avi = Avi::new(io::Cursor::new(Vec::new()), 832, 480, 24).unwrap();
        avi.at = MAX_BYTES as u32 - 10;
        assert!(avi.frame(b"four").is_err());
    }
}
