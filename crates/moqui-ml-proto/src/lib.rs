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

//! The protocol between the server and a helper process that hosts the built-in machine learning engine
//! (plans/archive/ML-Helper.md §2.1, H-3): one `moqui_ml::session::Engine` per helper, many sessions over one
//! connection (the helper's standard input and output).
//!
//! - [`frame`]: length-prefixed frames, each a JSON header and a raw binary payload, read and written over
//!   `std::io::Read` and `Write` or fed as bytes arrive ([`frame::FrameDecoder`]). Not JSON lines: an 80 ms frame of
//!   speech is 7.7 KB of f32 and a whole transcription's input reaches 115 MB, so samples cross as raw little-endian
//!   f32 or i16, and an input past [`frame::MAX_PAYLOAD`] crosses as a file under the runtime named in its header.
//! - [`types`]: the engine's messages as they cross: requests, responses, streamed frames and tokens, errors, the
//!   model spec and the engine's settings. They mirror `moqui_ml::session`'s (whose conversions are `moqui_ml::wire`,
//!   so this crate has no candle); the model's mode, its memory need, how a file loads, device names and host memory
//!   are moqui-ml-meta's own types.
//! - [`image`]: the images of a chat request: their limits, in one place for both sides, and the tokens one makes.
//! - [`message`]: the envelope (a call id that a request's answer, its chunks and a cancel of it carry, and a session
//!   id), the message bodies, the helper's hello (protocol versions, its version, engine, build, devices and host
//!   memory), status, log records, and the version agreement: a helper whose versions do not meet the server's is
//!   refused and exits with [`EXIT_VERSION`].

// hemp: framework:interface/MlHelper
pub mod frame;
pub mod image;
pub mod message;
pub mod types;

use std::fmt;
use std::path::PathBuf;

pub use frame::{read_frame, write_frame, Frame, FrameDecoder};
pub use message::{read_message, write_message, Body, Envelope, Hello};
/// The exit code of a helper whose protocol versions do not meet the server's (every helper protocol's).
pub use moqui_helper::proto::EXIT_VERSION;

/// The protocol versions this side speaks, `(lowest, highest)`. Version 2 (plans/archive/ML-Helper.md H7) ran each
/// session on its device's engine when the configure said `per_device`, which no server says since there is one
/// engine (plans/archive/ML-Burn-Engine.md). Version 3 reads the configure's
/// `files_locations` ([`FILES_LOCATIONS`]); a helper before it cannot read a model kept in one. Version 4 says its
/// status once its engine is ready after the configure ([`READY_STATUS`]), with an integrated GPU's probe. Version 5
/// takes images with a chat request ([`IMAGES`]). Version 6 makes images and videos ([`MAKES_IMAGES`]). Version 7
/// paces a call's chunks by what its caller took ([`PACES_CHUNKS`]). Version 8 has live conversations ([`LIVE`]).
pub const PROTOCOL: (u32, u32) = (1, 8);

/// The first protocol version whose helper has the mode `live` (`types::Request::Hear` and `See`). An earlier one cannot read a
/// message that names it, so the server sends it none ([`message::converses`]).
pub const LIVE: u32 = 8;

/// The first protocol version whose helper sends a call's chunks no further ahead of its caller than
/// [`message::CHUNKS_AHEAD`] and [`message::CHUNK_BYTES_AHEAD`], by the server's [`message::Body::Taken`]. The server
/// sends an earlier one none, which would not read it.
pub const PACES_CHUNKS: u32 = 7;

/// The first protocol version whose helper has the modes `image` and `video` (`types::Request::GenerateImage`, `GenerateVideo`). An
/// earlier one cannot read a message that names either, so the server sends it none ([`message::makes_images`]).
pub const MAKES_IMAGES: u32 = 6;

/// How long an image or a video may take. Its calls have a deadline of their own: a GPU makes one in seconds, a CPU in many minutes.
pub const IMAGE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30 * 60);

/// The first protocol version whose helper takes the images of a chat request (`types::Request::Generate`). The server
/// sends an earlier one none, and says so to the caller ([`message::takes_images`]).
pub const IMAGES: u32 = 5;

/// The first protocol version whose helper reads the configure's `files_locations`, the catalog models' own files
/// locations ([`message::reads_files_locations`]).
pub const FILES_LOCATIONS: u32 = 3;

/// The first protocol version whose helper says its status, unasked, once its engine is ready after the configure
/// (plans/archive/Candle-Vulkan.md V6): its devices as `ml@device` `auto` weighs them, an integrated GPU's probe against the CPU
/// with them ([`message::DeviceInfo::beats_cpu`]), which the server waits for before it takes the helper as ready.
pub const READY_STATUS: u32 = 4;

/// Why a frame or a message could not be read or written. After any but [`ProtoError::Message`] and
/// [`ProtoError::File`] the stream is no longer in step and the link is ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtoError {
    /// Reading or writing the stream failed.
    Io { kind: std::io::ErrorKind, message: String },
    /// A frame's header or payload over its limit, refused before it is read or written.
    TooLarge { part: &'static str, len: u64, max: u64 },
    /// The stream ended inside a frame.
    Truncated { expected: u64, got: u64 },
    /// A frame that is not one (no header).
    Frame(String),
    /// A frame whose header is not a message this side reads, or whose payload does not match it; `call` when the
    /// header had one, to answer the error to.
    Message { call: Option<u64>, message: String },
    /// A payload's file that could not be written or read.
    File { path: PathBuf, message: String },
    /// The two sides' protocol versions do not meet.
    Version { ours: (u32, u32), theirs: (u32, u32) },
    /// The server refused the helper's hello.
    Refused(String),
}

impl ProtoError {
    /// The call a message error answers to, when its header named one.
    pub fn call(&self) -> Option<u64> {
        match self {
            ProtoError::Message { call, .. } => *call,
            _ => None,
        }
    }
}

impl fmt::Display for ProtoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProtoError::Io { message, .. } => write!(f, "the helper's stream: {message}"),
            ProtoError::TooLarge { part, len, max } => write!(f, "a frame's {part} of {len} bytes is over {max}"),
            ProtoError::Truncated { expected, got } => {
                write!(f, "the stream ended inside a frame: {got} of {expected} bytes")
            }
            ProtoError::Frame(message) => write!(f, "not a frame: {message}"),
            ProtoError::Message { message, .. } => write!(f, "not a message: {message}"),
            ProtoError::File { path, message } => write!(f, "{}: {message}", path.display()),
            ProtoError::Version { ours, theirs } => write!(
                f,
                "protocol versions {}..{} do not meet this side's {}..{}",
                theirs.0, theirs.1, ours.0, ours.1
            ),
            ProtoError::Refused(reason) => write!(f, "refused: {reason}"),
        }
    }
}

impl std::error::Error for ProtoError {}

impl From<std::io::Error> for ProtoError {
    fn from(error: std::io::Error) -> Self {
        ProtoError::Io {
            kind: error.kind(),
            message: error.to_string(),
        }
    }
}
