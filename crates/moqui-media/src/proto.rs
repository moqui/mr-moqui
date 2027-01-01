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

//! The media helper protocol (plans/archive/Media.md §2.2, docs/interfaces/Media-Helper.md): JSON lines between mr-moqui and
//! the media helper, `moqui-gpl-helper media`, which links FFmpeg. mr-moqui writes [`Request`]s, each a [`Command`] with
//! the job id its answers carry; the helper writes [`FromHelper`] lines: the hello, a job's progress, its result or its
//! typed error.
//!
//! - **Jobs and their directories.** Every request carries a job id. A job's files are absolute paths inside the
//!   directories the request declares ([`JobDirs`]: the inputs read, the work directory written), which the helper
//!   holds itself to (Landlock on Linux, plans/archive/Media.md D27). A line naming a path outside them, a relative path or one
//!   with `..` is refused as it is read; the helper checks the files themselves again (links) before it opens them.
//! - **Sources in windows.** A job may name an input that is not a file ([`Windowed`]): the helper asks for bytes at an
//!   offset ([`ReadWindow`]), the server puts them in the job's window file and says so ([`Window`]). The bytes never
//!   go on a line.
//! - **Presets, not FFmpeg options** (D5): a transcode names a built-in [`Preset`] with a few typed parameters
//!   ([`TranscodeParams`]), or an admin's preset, defined in the conf and sent in the hello ([`AdminPreset`]). No
//!   request carries an FFmpeg option or a filter.
//! - **Bounded.** Every string and list has its most ([`MAX_NAME`], [`MAX_TEXT`], [`MAX_PATH`] and the rest), checked
//!   when a line is read ([`Check`]); a line is at most [`MAX_LINE`] bytes.
//!
//! Only serde, serde_json and moqui-helper's framing, so the helper links this module alone (`moqui-media` with default
//! features off and `helper-proto` on). The dispatch on `type` is written out, as moqui-mesh's is, since serde's tagged
//! enums do not read numbers back under serde_json's `arbitrary_precision`.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Component, Path};

use moqui_helper::proto::{decode_body, encode_line, object, parse_line, Check};
pub use moqui_helper::proto::{
    logged, negotiate, read_line, write_line, LineSplitter, ProtoError, ReadLine, EXIT_VERSION, MAX_LINE,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

/// The protocol version this module speaks; the hello agrees on one both sides know. 2 has `tags` ([`TAGS_VERSION`]), 3
/// sources in windows ([`WINDOWS_VERSION`]), 4 the copy without metadata ([`STRIP_VERSION`]), 5 subtitles and streams kept
/// as they are ([`SUBTITLES_VERSION`]), 6 the frames of a film ([`FRAMES_VERSION`]).
pub const PROTOCOL_VERSION: u32 = 6;
/// The version from which a helper puts `tags` ([`TranscodeParams`]) into its output; one of an older passes them over.
pub const TAGS_VERSION: u32 = 2;
/// The version from which a helper reads a source in windows ([`Windowed`]); one of an older is given a copy of it.
pub const WINDOWS_VERSION: u32 = 3;
/// The version from which a helper copies a file without its metadata ([`Strip`]).
pub const STRIP_VERSION: u32 = 4;
/// The version from which a helper takes the subtitles out of a film ([`Subtitles`]), keeps streams as they are in a
/// transcode ([`TranscodeParams::keep_video`]), and says of a stream what a browser is asked ([`StreamInfo::codec_string`]).
pub const SUBTITLES_VERSION: u32 = 5;
/// The version from which a helper gives many frames of a film at once ([`Frames`]), and the sound of a part ([`Pcm::start_ms`]).
pub const FRAMES_VERSION: u32 = 6;
/// The oldest version this module still speaks.
pub const MIN_PROTOCOL_VERSION: u32 = 1;
/// The most bytes of a name: a helper's name or version, a container, a preset, a hardware acceleration, a stream's
/// language, a tag's key, a person's name under a tile.
pub const MAX_NAME: usize = 64;
/// The most bytes of a codec's name (FFmpeg's are short: `libvpx-vp9`, `h264`).
pub const MAX_CODEC: usize = 32;
/// The most bytes of a text: an error's message, a tag's value, a chapter's title, an admin preset's option value.
pub const MAX_TEXT: usize = 1024;
/// The most bytes of a tag's value or a chapter's title in a probe's answer.
pub const MAX_TAG_VALUE: usize = 256;
/// The most bytes of a path.
pub const MAX_PATH: usize = 4096;
/// The most bytes of a window: what the helper asks for at a time, and so the most the window file holds.
pub const MAX_WINDOW: u32 = 1024 * 1024;
/// The most input directories of a job.
pub const MAX_DIRS: usize = 16;
/// The most codecs a hello lists, of each of decoders and encoders.
pub const MAX_CODECS: usize = 256;
/// The entries of a hello's `missing`, and the bytes of each.
pub const MAX_MISSING: usize = 16;
pub const MAX_MISSING_TEXT: usize = 200;
/// The most presets or hardware accelerations a hello lists, and the most admin presets.
pub const MAX_PRESETS: usize = 64;
/// The most options of an admin's preset.
pub const MAX_OPTIONS: usize = 32;
/// The most bytes of an admin preset's filter.
pub const MAX_FILTER: usize = 1024;
/// The most streams, tags and chapters of a probe's answer.
pub const MAX_STREAMS: usize = 64;
pub const MAX_TAGS: usize = 64;
pub const MAX_CHAPTERS: usize = 128;
/// The most periods of a composed recording, and segments in all its periods: eight cameras and a screen share for
/// four hours, cut every five minutes (a 64 MiB segment of video), with the mix.
pub const MAX_PERIODS: usize = 64;
pub const MAX_SEGMENTS: usize = 1024;
/// The most bytes of a compose's `periods_file`.
pub const MAX_PERIODS_FILE: u64 = 4 * 1024 * 1024;
/// The most tiles of a composed period (a person's camera and microphone are one tile, a screen share another).
pub const MAX_TILES: usize = 16;
/// The highest frame rate of a composed video.
pub const MAX_COMPOSE_FPS: u32 = 60;
/// The most peaks a waveform asks for.
pub const MAX_PEAKS: u32 = 4000;
/// The longest side of an output picture.
pub const MAX_SIDE: u32 = 7680;
/// The most kilobits a second of a stream an output asks for.
pub const MAX_KBPS: u32 = 100_000;
/// The most threads a job may be given.
pub const MAX_THREADS: u32 = 256;
/// The rate of `pcm`'s output: 16 kHz, mono, signed 16-bit little-endian, with no header.
pub const PCM_RATE: u32 = 16_000;

// ---- Values ----

moqui_helper::open_enum! {
    /// Why a job failed, or what went wrong in the helper.
    ErrorCode {
        /// The line could not be read: not JSON, not an object, a field missing or of the wrong kind, or a path outside
        /// the job's directories.
        BadRequest = "bad_request",
        /// No version both sides speak; the helper ends with exit code 2 after saying so.
        Version = "version",
        /// The helper runs another job (one at a time).
        Busy = "busy",
        /// The helper refused the job: a file its sandbox does not reach, a playlist in a file, a protocol it does not
        /// open (the message says which).
        Refused = "refused",
        /// The job passed its time limit.
        Timeout = "timeout",
        /// What the job needs is not in this helper's build (an encoder, a hardware acceleration).
        NotAvailable = "not_available",
        /// The input could not be read as media: truncated, corrupt, or no stream of the kind asked for.
        BadInput = "bad_input",
        /// A command, a preset or a parameter this helper does not offer.
        Unsupported = "unsupported",
        /// The job was cancelled.
        Cancelled = "cancelled",
        /// Anything else: a fault in the helper or in FFmpeg.
        Internal = "internal",
    }
}

moqui_helper::open_enum! {
    /// What a stream carries, as FFmpeg names it.
    #[derive(Default)]
    StreamKind {
        Video = "video",
        Audio = "audio",
        Subtitle = "subtitle",
        #[default]
        Data = "data",
        Attachment = "attachment",
    }
}

/// A preset: what a transcode makes. The built-ins are mr-moqui's (plans/archive/Media.md §2.2); an admin's is defined in the
/// conf and sent in the hello ([`AdminPreset`]). On the line a string: `web-video`, ..., or `admin:<name>`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Preset {
    /// A video any browser plays: WebM with VP9 and Opus, or MP4 with H.264 and AAC where the helper has them and the
    /// server asks for it ([`TranscodeParams::web_format`]).
    WebVideo,
    /// Audio any browser plays: MP3, or M4A (AAC) where the helper has it and the server asks for it.
    WebAudio,
    /// Voice as Ogg Opus (voicemail, voice notes).
    VoiceOgg,
    /// 16-bit PCM WAV at the rate the phone engine uses ([`TranscodeParams::sample_rate`]).
    PhoneWav,
    /// One frame as a picture (a poster), as WebP or JPEG.
    Poster,
    /// An admin's own preset, by its name in the conf.
    Admin(String),
}

/// The prefix of an admin's preset on the line.
const ADMIN_PREFIX: &str = "admin:";

impl Preset {
    /// Its name on the line.
    pub fn name(&self) -> String {
        match self {
            Preset::WebVideo => "web-video".to_string(),
            Preset::WebAudio => "web-audio".to_string(),
            Preset::VoiceOgg => "voice-ogg".to_string(),
            Preset::PhoneWav => "phone-wav".to_string(),
            Preset::Poster => "poster".to_string(),
            Preset::Admin(name) => format!("{ADMIN_PREFIX}{name}"),
        }
    }

    /// The preset a name on the line names; `None` for one this side does not know.
    pub fn parse(text: &str) -> Option<Preset> {
        Some(match text {
            "web-video" => Preset::WebVideo,
            "web-audio" => Preset::WebAudio,
            "voice-ogg" => Preset::VoiceOgg,
            "phone-wav" => Preset::PhoneWav,
            "poster" => Preset::Poster,
            _ => Preset::Admin(text.strip_prefix(ADMIN_PREFIX)?.to_string()),
        })
    }

    /// The built-ins.
    pub const BUILT_IN: [Preset; 5] = [
        Preset::WebVideo,
        Preset::WebAudio,
        Preset::VoiceOgg,
        Preset::PhoneWav,
        Preset::Poster,
    ];
}

impl Serialize for Preset {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.name())
    }
}

impl<'de> Deserialize<'de> for Preset {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Preset::parse(&text).ok_or_else(|| serde::de::Error::custom("a preset this side does not know"))
    }
}

impl fmt::Display for Preset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name())
    }
}

/// A picture's format. The shipped helper's build has no WebP encoder: it answers a `webp` thumbnail `not_available`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageFormat {
    Webp,
    #[default]
    Jpeg,
    Png,
}

/// The container of a `web-video` or `web-audio` output, where the server asks for one (`media@web-format`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WebFormat {
    /// WebM (VP9, Opus) for video, MP3 for audio: royalty-free, what the shipped helper makes (D22).
    Webm,
    /// MP4 (H.264, AAC) for video, M4A for audio: only from a helper built with them.
    Mp4,
}

/// Which frame a thumbnail is. On the line `{"time_ms": 5000}` or `{"best_of_ms": 10000}`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FrameAt {
    /// The frame at this time, milliseconds from the start.
    TimeMs(u64),
    /// The best frame of the first milliseconds (not black, not blurred).
    BestOfMs(u64),
}

/// How a period's tiles are laid out in a composed recording (plans/archive/Media.md §2.4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    /// The cameras in a grid.
    #[default]
    Grid,
    /// A screen share large, the cameras in a strip.
    ScreenLarge,
}

/// What a recording's segment is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SegmentKind {
    /// A person's camera: a tile.
    Camera,
    /// A screen share: a tile of its own, the large one of a `screen_large` period.
    Screen,
    /// A person's microphone: no picture of its own, but a person with sound and no camera has a tile (their card).
    Audio,
    /// The mixed sound of everyone: the video's sound, placed in its period as the others are.
    Mix,
}

/// The directories of a job: what it may read and where it writes. Absolute paths with no `..`; neither is the root.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobDirs {
    /// Directories read only: a resource read in place (`file://`), the server's spool of the others.
    #[serde(default)]
    pub inputs: Vec<String>,
    /// The job's own directory, read and written: its outputs, and inputs the server put there.
    pub work: String,
    /// The most bytes an input file may be (`media@max-input-mb`): the helper refuses a larger one. It does not hold for
    /// a source in windows, which is not copied. None: no limit said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_input_bytes: Option<u64>,
    /// The most bytes the job's output may have: the helper writes none past them and answers `unsupported`. None: no
    /// limit said. A helper that does not know it writes on, and the server ends the job.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_bytes: Option<u64>,
    /// The input the helper reads in windows, when one is ([`WINDOWS_VERSION`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub windowed: Option<Windowed>,
}

/// An input there is no file of: the command names its path (`input`) as any other's, and the helper reads it by asking
/// the server for bytes at an offset ([`ReadWindow`]), one window at a time, each at most [`MAX_WINDOW`]. The server writes
/// them to the start of `file` and answers [`Window`]; it writes the next only when the helper asks for it, so the helper
/// has taken what it needs of the file by then.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Windowed {
    /// The path the command names, inside an input directory.
    pub input: String,
    /// The size of the whole.
    pub bytes: u64,
    /// The job's window file, inside an input directory, there before the job is sent.
    pub file: String,
}

impl JobDirs {
    /// `path` is a file the job may read: inside an input directory or the work directory (lexically; the helper
    /// checks links when it opens it).
    pub fn holds_input(&self, path: &str) -> bool {
        let path = Path::new(path);
        self.inputs
            .iter()
            .chain(std::iter::once(&self.work))
            .any(|dir| path != Path::new(dir) && path.starts_with(dir))
    }

    /// `path` is a file the job may write: inside the work directory.
    pub fn holds_output(&self, path: &str) -> bool {
        let path = Path::new(path);
        path != Path::new(&self.work) && path.starts_with(&self.work)
    }
}

// ---- mr-moqui to the helper ----

/// An admin's own preset (`<media><preset .../></media>` in the conf, plans/archive/Media.md §2.2): FFmpeg's own options,
/// applied by the helper through FFmpeg's typed option calls, never a command line. It names no input or output.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdminPreset {
    /// Its name: letters, digits, `-` and `_`.
    pub name: String,
    /// The muxer (`webm`, `mp4`, `ogg`).
    pub container: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_codec: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_codec: Option<String>,
    /// Option names (letters, digits, `-`, `_`, `:`) and their values.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub options: BTreeMap<String, String>,
    /// A filter graph, held to the codecs and protocols the helper was built with and to the job's directories.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<String>,
}

/// The first command: what mr-moqui speaks, and how the helper is to run.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientHello {
    /// The highest protocol version mr-moqui speaks.
    pub protocol: u32,
    /// The lowest.
    pub min_protocol: u32,
    /// `mr-moqui` and its version.
    #[serde(default)]
    pub client: String,
    #[serde(default)]
    pub client_version: String,
    /// The hardware accelerations the helper may use (`media@hwaccel`): none when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hwaccel: Vec<String>,
    /// The helper's memory limit, MiB, which it sets on itself where the system allows (`setrlimit` on Linux).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_limit_mb: Option<u64>,
    /// The threads a job may use (`media@threads`); none for FFmpeg's own choice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threads: Option<u32>,
    /// The admin's presets.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub presets: Vec<AdminPreset>,
}

impl ClientHello {
    /// This module's versions, from a client with this name and version.
    pub fn new(client: &str, client_version: &str) -> ClientHello {
        ClientHello {
            protocol: PROTOCOL_VERSION,
            min_protocol: MIN_PROTOCOL_VERSION,
            client: client.to_string(),
            client_version: client_version.to_string(),
            ..ClientHello::default()
        }
    }
}

/// What a file is: answered by `probed`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Probe {
    pub dirs: JobDirs,
    pub input: String,
}

/// A frame as a picture, within a box: answered by `thumbnailed`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Thumbnail {
    pub dirs: JobDirs,
    pub input: String,
    pub at: FrameAt,
    /// The box the picture fits in, its aspect kept.
    pub max_width: u32,
    pub max_height: u32,
    #[serde(default)]
    pub format: ImageFormat,
    pub output: String,
}

/// The most frames of one [`Frames`] job.
pub const MAX_FRAMES: u32 = 64;

/// Frames of a film as JPEGs, for a model that sees pictures: at the times asked, or `count` of them evenly over the part
/// from `start_ms` to `end_ms`. Answered by `framed`; its `output` has the pictures one after the other.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Frames {
    pub dirs: JobDirs,
    pub input: String,
    /// The times asked, each later than the one before, at most [`MAX_FRAMES`]; none to have `count` frames.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub times_ms: Vec<u64>,
    /// How many frames, each from the middle of its share of the part, at most [`MAX_FRAMES`]. 0 with `times_ms`.
    #[serde(default)]
    pub count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_ms: Option<u64>,
    /// The end of the part, the film's when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_ms: Option<u64>,
    /// The box each picture fits in, its aspect kept.
    pub max_width: u32,
    pub max_height: u32,
    pub output: String,
}

/// The most tags a caller gives an output, and the most characters of one.
pub const MAX_OUTPUT_TAGS: usize = 8;
pub const MAX_OUTPUT_TAG: usize = 500;

/// The few typed parameters of a transcode; each left out takes the preset's own.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscodeParams {
    /// The box the picture fits in, its aspect kept; never scaled up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_kbps: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_kbps: Option<u32>,
    /// The part kept: from `start_ms`, to `end_ms`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_ms: Option<u64>,
    /// `web-video` and `web-audio`'s container.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_format: Option<WebFormat>,
    /// An audio output's rate (`phone-wav`: the phone engine's).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_rate: Option<u32>,
    /// Loudness made even (EBU R128), for phone audio.
    #[serde(default, skip_serializing_if = "is_false")]
    pub loudness: bool,
    /// Words of the caller's for the output's own metadata, by name (`comment`, `title`), beside none of the input's: a
    /// container keeps those it knows. A helper from before them passes them over.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tags: BTreeMap<String, String>,
    /// `web-video` only: the picture is copied as it is coded, not coded again, into `web_format`'s container
    /// ([`SUBTITLES_VERSION`]). `unsupported` where that does not hold it, and with a trim.
    #[serde(default, skip_serializing_if = "is_false")]
    pub keep_video: bool,
    /// The same of the sound.
    #[serde(default, skip_serializing_if = "is_false")]
    pub keep_audio: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// A file made into another by a preset: answered by `encoded`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transcode {
    pub dirs: JobDirs,
    pub input: String,
    pub preset: Preset,
    #[serde(default)]
    pub params: TranscodeParams,
    pub output: String,
}

/// One track of a recording placed in its period (plans/archive/Media.md §2.4, from `find#Recordings`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Segment {
    pub input: String,
    pub kind: SegmentKind,
    /// Whose it is, for the log; the name under the tile is `label`'s picture.
    #[serde(default)]
    pub name: String,
    /// Where it starts in its period.
    pub start_offset_ms: u64,
    pub duration_ms: u64,
    /// A PNG of the name under the tile, made by the server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// A PNG card shown where the person has no picture (a gap), made by the server; never made-up frames.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
    /// Whose tile it is: segments with the same participant (a camera cut in two, its microphone) are one tile, a
    /// screen share's its own. Left out: the name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub participant: Option<String>,
}

impl Segment {
    /// The tile it is laid in: its participant (else its name), and whether it is a screen share. A mix has none.
    pub fn tile(&self) -> Option<(&str, bool)> {
        let who = self.participant.as_deref().unwrap_or(&self.name);
        match self.kind {
            SegmentKind::Camera | SegmentKind::Audio => Some((who, false)),
            SegmentKind::Screen => Some((who, true)),
            SegmentKind::Mix => None,
        }
    }
}

/// A period of a recording: its tiles laid out one way.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Period {
    pub duration_ms: u64,
    #[serde(default)]
    pub layout: Layout,
    #[serde(default)]
    pub segments: Vec<Segment>,
}

/// A recording's tracks laid out into one video: answered by `encoded`. The periods follow one another; each segment is
/// placed at its `start_offset_ms` in its period plus the time inside its file. With an audio preset (`web-audio`) the
/// sound alone is made, and the picture's size is not used.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Compose {
    pub dirs: JobDirs,
    pub periods: Vec<Period>,
    /// The mixed audio as one file for the whole video, from its start, where the periods have no `mix` segments.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<String>,
    /// The picture's size, each even.
    pub width: u32,
    pub height: u32,
    /// Frames a second, 1 to [`MAX_COMPOSE_FPS`]; left out, the helper's own (30).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_rate: Option<u32>,
    /// The periods as a JSON array in a file of the job's inputs, at most [`MAX_PERIODS_FILE`] bytes, for a recording
    /// whose periods do not fit a line; `periods` is then empty and the helper reads them with
    /// [`Compose::load_periods`], which checks them as a line's are checked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub periods_file: Option<String>,
    /// What it is encoded as: `web-video` (its `web_format`), or an admin's.
    pub preset: Preset,
    #[serde(default)]
    pub params: TranscodeParams,
    pub output: String,
}

impl Compose {
    /// The periods read from the bytes of its `periods_file` (a JSON array of periods), then the whole request checked
    /// as a line's is: its paths inside the job's directories, its bounds, its tiles.
    ///
    /// # Errors
    ///
    /// The rule broken; never a value of the file.
    pub fn load_periods(&mut self, bytes: &[u8]) -> Result<(), &'static str> {
        if bytes.len() as u64 > MAX_PERIODS_FILE {
            return Err("a compose's periods file is over the most");
        }
        let periods: Vec<Period> =
            serde_json::from_slice(bytes).map_err(|_| "a compose's periods file is not a list of periods")?;
        self.periods = periods;
        self.periods_file = None;
        self.check()
    }
}

/// An audio file's peaks for a player: answered by `peaks`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waveform {
    pub dirs: JobDirs,
    pub input: String,
    /// How many, at most [`MAX_PEAKS`].
    pub peaks: u32,
}

/// Any audio as [`PCM_RATE`] mono signed 16-bit little-endian, with no header, for speech to text: answered by
/// `encoded`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pcm {
    pub dirs: JobDirs,
    pub input: String,
    /// The part of it, from [`FRAMES_VERSION`]; an older helper gives the whole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_ms: Option<u64>,
    pub output: String,
}

/// A video or sound file copied, its picture and sound as they are, with nothing that says where, when or with what it was
/// made (docs/interfaces/Media-Helper.md, A copy without metadata): answered by `encoded`, whose `container` says what the
/// copy is, or by an `error` and no file. The helper has read the copy again before it answers.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Strip {
    pub dirs: JobDirs,
    pub input: String,
    pub output: String,
}

/// The subtitles inside a film that are text, all of its tracks in one file of [`SubtitleCue`] lines: answered by
/// `encoded`, whose `container` is `subtitles`. A film without any is an empty file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subtitles {
    pub dirs: JobDirs,
    pub input: String,
    pub output: String,
}

/// The most bytes of a [`Subtitles`] output, and of the text of one cue: what is longer is cut.
pub const MAX_SUBTITLES_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_CUE_TEXT: usize = 8 * 1024;

/// A line of what [`Subtitles`] makes, a JSON object: when a text is shown. The text is as SubRip has it: lines, `<b>`,
/// `<i>` and `<u>`, and `{\an8}` at its start for a place. It is the file's, and to be cleaned as any other.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubtitleCue {
    /// The index of its stream ([`StreamInfo::index`]).
    #[serde(rename = "s")]
    pub stream: u32,
    #[serde(rename = "b")]
    pub start_ms: u64,
    #[serde(rename = "e")]
    pub end_ms: u64,
    #[serde(rename = "t")]
    pub text: String,
}

impl SubtitleCue {
    /// The line, without its newline.
    ///
    /// # Errors
    ///
    /// None that a cue has.
    pub fn encode(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }
}

/// The answer to a job's [`ReadWindow`]: the bytes asked for are at the start of the job's window file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Window {
    /// The `read` this answers.
    pub read: u64,
    /// How many bytes there are: as many as were asked for, fewer only at the source's end. None: the source could not be
    /// read, or is no longer what it was, and the job is to fail.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u32>,
}

/// What mr-moqui asks of the helper.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// Answered by `hello`, or by an `error` with code `version` (and the helper ends with exit code 2).
    Hello(ClientHello),
    Probe(Probe),
    Thumbnail(Thumbnail),
    Transcode(Transcode),
    Compose(Compose),
    Waveform(Waveform),
    Pcm(Pcm),
    Strip(Strip),
    Subtitles(Subtitles),
    Frames(Frames),
    /// The window the running job asked for. Not answered itself.
    Window(Window),
    /// The job of this request's id is cancelled: it ends with an `error` of code `cancelled` (none when it already
    /// ended). Not answered itself.
    Cancel,
    /// Answered by `accepted`; the helper then ends.
    Shutdown,
    /// A command this side does not know: a helper answers it with an `error` of code `unsupported`.
    Unknown {
        type_name: String,
        fields: Map<String, Value>,
    },
}

impl Command {
    /// Its `type` on the line.
    pub fn type_name(&self) -> &str {
        match self {
            Command::Hello(_) => "hello",
            Command::Probe(_) => "probe",
            Command::Thumbnail(_) => "thumbnail",
            Command::Transcode(_) => "transcode",
            Command::Compose(_) => "compose",
            Command::Waveform(_) => "waveform",
            Command::Pcm(_) => "pcm",
            Command::Strip(_) => "strip",
            Command::Subtitles(_) => "subtitles",
            Command::Frames(_) => "frames",
            Command::Window(_) => "window",
            Command::Cancel => "cancel",
            Command::Shutdown => "shutdown",
            Command::Unknown { type_name, .. } => type_name,
        }
    }

    /// The job's directories, for a command that is a job.
    pub fn dirs(&self) -> Option<&JobDirs> {
        match self {
            Command::Probe(body) => Some(&body.dirs),
            Command::Thumbnail(body) => Some(&body.dirs),
            Command::Transcode(body) => Some(&body.dirs),
            Command::Compose(body) => Some(&body.dirs),
            Command::Waveform(body) => Some(&body.dirs),
            Command::Pcm(body) => Some(&body.dirs),
            Command::Strip(body) => Some(&body.dirs),
            Command::Subtitles(body) => Some(&body.dirs),
            Command::Frames(body) => Some(&body.dirs),
            Command::Hello(_) | Command::Window(_) | Command::Cancel | Command::Shutdown | Command::Unknown { .. } => {
                None
            }
        }
    }
}

/// A line mr-moqui writes: a command and the job id its answers carry. Ids are mr-moqui's, unique on one link.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub job: u64,
    pub command: Command,
}

impl Request {
    pub fn new(job: u64, command: Command) -> Request {
        Request { job, command }
    }

    /// The line, without its newline.
    pub fn encode(&self) -> Result<String, ProtoError> {
        let mut fields = match &self.command {
            Command::Hello(body) => object(body),
            Command::Probe(body) => object(body),
            Command::Thumbnail(body) => object(body),
            Command::Transcode(body) => object(body),
            Command::Compose(body) => object(body),
            Command::Waveform(body) => object(body),
            Command::Pcm(body) => object(body),
            Command::Strip(body) => object(body),
            Command::Subtitles(body) => object(body),
            Command::Frames(body) => object(body),
            Command::Window(body) => object(body),
            Command::Cancel | Command::Shutdown => Map::new(),
            Command::Unknown { fields, .. } => fields.clone(),
        };
        fields.insert("job".to_string(), Value::from(self.job));
        encode_line(self.command.type_name(), fields)
    }

    /// A line read from mr-moqui. A known `type` with a field of the wrong kind, or a path outside its job's
    /// directories, is an error that carries the job id when it could be read, so the helper can answer it.
    pub fn decode(text: &str) -> Result<Request, ProtoError> {
        let (type_name, fields) = parse_line(text)?;
        let Some(job) = fields.get("job").and_then(Value::as_u64) else {
            return Err(ProtoError::Field {
                type_name: logged(&type_name),
                id: None,
                message: "no job".to_string(),
            });
        };
        let id = Some(job);
        let command = match type_name.as_str() {
            "hello" => Command::Hello(decode_body(&type_name, id, fields)?),
            "probe" => Command::Probe(decode_body(&type_name, id, fields)?),
            "thumbnail" => Command::Thumbnail(decode_body(&type_name, id, fields)?),
            "transcode" => Command::Transcode(decode_body(&type_name, id, fields)?),
            "compose" => Command::Compose(decode_body(&type_name, id, fields)?),
            "waveform" => Command::Waveform(decode_body(&type_name, id, fields)?),
            "pcm" => Command::Pcm(decode_body(&type_name, id, fields)?),
            "strip" => Command::Strip(decode_body(&type_name, id, fields)?),
            "subtitles" => Command::Subtitles(decode_body(&type_name, id, fields)?),
            "frames" => Command::Frames(decode_body(&type_name, id, fields)?),
            "window" => Command::Window(decode_body(&type_name, id, fields)?),
            "cancel" => Command::Cancel,
            "shutdown" => Command::Shutdown,
            _ => {
                let mut fields = fields;
                fields.remove("type");
                fields.remove("job");
                Command::Unknown {
                    type_name: logged(&type_name),
                    fields,
                }
            }
        };
        Ok(Request { job, command })
    }
}

// ---- The helper to mr-moqui ----

/// The answer to `hello`: what the helper speaks and what its FFmpeg can do.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelperHello {
    pub job: u64,
    /// The version agreed on ([`negotiate`]).
    pub protocol: u32,
    /// The helper program and its version (`moqui-gpl-helper media`, `0.2.0`).
    #[serde(default)]
    pub helper: String,
    #[serde(default)]
    pub helper_version: String,
    /// The FFmpeg it links (`8.0.1`).
    #[serde(default)]
    pub ffmpeg: String,
    /// The decoders and encoders its build has, by FFmpeg's names: the server offers MP4 only when `libx264` (or
    /// `h264_*`) and `aac` are among the encoders.
    #[serde(default)]
    pub decoders: Vec<String>,
    #[serde(default)]
    pub encoders: Vec<String>,
    /// The hardware accelerations it found working (`vaapi`, `cuda`, `videotoolbox`), of those the hello allowed.
    #[serde(default)]
    pub hwaccels: Vec<String>,
    /// The presets it makes, by their names on the line: the built-ins and the admin's it accepted.
    #[serde(default)]
    pub presets: Vec<String>,
    /// What of its limits on itself does not hold on this system, in the helper's words (no Landlock, no seccomp filter,
    /// core dumps not off, no memory limit). Empty also from a helper that does not tell.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing: Vec<String>,
}

impl HelperHello {
    /// Whether it puts a transcode's `tags` into its output.
    pub fn takes_tags(&self) -> bool {
        self.protocol >= TAGS_VERSION
    }

    /// Whether it reads a source in windows ([`Windowed`]).
    pub fn reads_windows(&self) -> bool {
        self.protocol >= WINDOWS_VERSION
    }

    /// Whether it copies a file without its metadata ([`Strip`]).
    pub fn strips(&self) -> bool {
        self.protocol >= STRIP_VERSION
    }

    /// Whether it takes subtitles out of a film, and keeps streams as they are ([`SUBTITLES_VERSION`]).
    pub fn has_subtitles(&self) -> bool {
        self.protocol >= SUBTITLES_VERSION
    }

    /// Whether it gives many frames of a film at once, and the sound of a part ([`FRAMES_VERSION`]).
    pub fn has_frames(&self) -> bool {
        self.protocol >= FRAMES_VERSION
    }

    /// The version the helper says it agreed on, when it is one this module speaks; a hello with another is refused
    /// and the link ended.
    pub fn agreed(&self) -> Option<u32> {
        moqui_helper::proto::agreed(self.protocol, (MIN_PROTOCOL_VERSION, PROTOCOL_VERSION))
    }

    /// Its encoders have this one.
    pub fn encodes(&self, codec: &str) -> bool {
        self.encoders.iter().any(|known| known == codec)
    }
}

/// How far a job has come: sent as it goes, at least every few seconds, so a helper that says nothing is taken as
/// stuck.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Progress {
    pub job: u64,
    /// 0 to 1, where the helper knows the whole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fraction: Option<f32>,
    /// The media time done.
    #[serde(default)]
    pub processed_ms: u64,
    /// The helper's resident memory, bytes, where it can read it: the server kills one over its limit on a system
    /// that does not enforce it (macOS).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_bytes: Option<u64>,
}

/// A job asks for `bytes` of its source in windows ([`Windowed`]) from `offset`: answered by a [`Window`] with the same
/// `read`. A job has one asked for at a time.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadWindow {
    pub job: u64,
    /// A number of the helper's own, another for each of the job's.
    pub read: u64,
    pub offset: u64,
    /// 1 to [`MAX_WINDOW`].
    pub bytes: u32,
}

/// A stream of a file.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StreamInfo {
    /// Its index in the file.
    pub index: u32,
    pub kind: StreamKind,
    /// FFmpeg's name of its codec (`h264`, `opus`).
    pub codec: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// Degrees clockwise the picture is shown turned (a phone's portrait video): a multiple of 90.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<i32>,
    /// Frames a second.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_rate: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_rate: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channels: Option<u32>,
    /// Bits a second.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bit_rate: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// Its codec as a browser is asked for it (RFC 6381: `avc1.640028`, `mp4a.40.2`), where that is known
    /// ([`SUBTITLES_VERSION`], as the four below).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codec_string: Option<String>,
    /// What its maker calls it (`Commentary`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// It is the one of its kind to begin with.
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_default: bool,
    /// Subtitles of what is said in another language than the film's: for everybody.
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_forced: bool,
    /// Subtitles, or sound, for who hears little.
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_hearing_impaired: bool,
}

/// A chapter of a file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chapter {
    pub start_ms: u64,
    pub end_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// What a file is.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MediaInfo {
    /// The demuxer that read it (`matroska,webm`, `mov,mp4,m4a,3gp,3g2,mj2`).
    pub container: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    /// Bits a second, all streams.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bit_rate: Option<u64>,
    #[serde(default)]
    pub streams: Vec<StreamInfo>,
    /// The file's tags (title, artist, album, date), keys lowercase as FFmpeg gives them: the container's, and those its
    /// audio stream alone has where the file is sound (Ogg and Opus keep them there).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tags: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chapters: Vec<Chapter>,
    /// It has an attached picture (an album's cover).
    #[serde(default, skip_serializing_if = "is_false")]
    pub cover_art: bool,
}

/// The answer to `probe`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Probed {
    pub job: u64,
    pub info: MediaInfo,
}

impl Probed {
    /// The answer within [`MAX_LINE`]: the chapters left out, then the tags, until it fits. A probe's answer is the one
    /// line whose size the file decides.
    pub fn fit(mut self) -> Probed {
        while FromHelper::Probed(self.clone()).encode().is_err() {
            if self.info.chapters.pop().is_none() && self.info.tags.pop_last().is_none() {
                break;
            }
        }
        self
    }
}

/// The answer to `thumbnail`. Its `output` is the helper's word: the server checks it is the path it asked for, inside
/// the job's work directory ([`JobDirs::holds_output`]), before it reads the file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Thumbnailed {
    pub job: u64,
    pub output: String,
    pub width: u32,
    pub height: u32,
    /// The frame's time.
    pub at_ms: u64,
    pub bytes: u64,
}

/// One picture of [`Framed`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameInfo {
    /// The frame's own time.
    pub at_ms: u64,
    pub width: u32,
    pub height: u32,
    /// Its length in the output, after those before it.
    pub bytes: u64,
}

/// The answer to `frames`. Its `output` is the helper's word, as that of [`Thumbnailed`]. Times that fall on one frame are
/// answered once, so there may be fewer than were asked.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Framed {
    pub job: u64,
    pub output: String,
    pub frames: Vec<FrameInfo>,
    /// The film's length, where the file says it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
}

/// The answer to `transcode`, `compose` and `pcm`: the file made. Its `output` is the helper's word: the server checks
/// it is the path it asked for, inside the job's work directory ([`JobDirs::holds_output`]), before it reads the file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Encoded {
    pub job: u64,
    pub output: String,
    pub bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// The muxer and codecs it was made with.
    #[serde(default)]
    pub container: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_codec: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_codec: Option<String>,
}

/// The answer to `waveform`: each peak 0 to 255 (full scale), evenly over the file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Peaks {
    pub job: u64,
    #[serde(default)]
    pub peaks: Vec<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
}

/// The answer to `shutdown`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Accepted {
    pub job: u64,
}

/// A job failed (with its `job`), or the helper reports a fault of its own (no `job`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorReport {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<u64>,
    pub code: ErrorCode,
    #[serde(default)]
    pub message: String,
}

/// A line the helper writes: an answer to a request (with its job), a job's progress, or a fault.
#[derive(Clone, Debug, PartialEq)]
pub enum FromHelper {
    Hello(HelperHello),
    Progress(Progress),
    /// Bytes of the job's source in windows are asked for.
    Read(ReadWindow),
    Probed(Probed),
    Thumbnailed(Thumbnailed),
    Framed(Framed),
    Encoded(Encoded),
    Peaks(Peaks),
    Accepted(Accepted),
    Error(ErrorReport),
    /// A line of a `type` this side does not know, kept whole: mr-moqui logs it and goes on.
    Unknown {
        type_name: String,
        fields: Map<String, Value>,
    },
}

impl FromHelper {
    /// Its `type` on the line.
    pub fn type_name(&self) -> &str {
        match self {
            FromHelper::Hello(_) => "hello",
            FromHelper::Progress(_) => "progress",
            FromHelper::Read(_) => "read",
            FromHelper::Probed(_) => "probed",
            FromHelper::Thumbnailed(_) => "thumbnailed",
            FromHelper::Framed(_) => "framed",
            FromHelper::Encoded(_) => "encoded",
            FromHelper::Peaks(_) => "peaks",
            FromHelper::Accepted(_) => "accepted",
            FromHelper::Error(_) => "error",
            FromHelper::Unknown { type_name, .. } => type_name,
        }
    }

    /// The job this line is of, if it is of one.
    pub fn job(&self) -> Option<u64> {
        match self {
            FromHelper::Hello(body) => Some(body.job),
            FromHelper::Progress(body) => Some(body.job),
            FromHelper::Read(body) => Some(body.job),
            FromHelper::Probed(body) => Some(body.job),
            FromHelper::Thumbnailed(body) => Some(body.job),
            FromHelper::Framed(body) => Some(body.job),
            FromHelper::Encoded(body) => Some(body.job),
            FromHelper::Peaks(body) => Some(body.job),
            FromHelper::Accepted(body) => Some(body.job),
            FromHelper::Error(body) => body.job,
            FromHelper::Unknown { fields, .. } => fields.get("job").and_then(Value::as_u64),
        }
    }

    /// It ends its job: an answer or an error, not progress and not a window asked for.
    pub fn is_final(&self) -> bool {
        let goes_on = matches!(
            self,
            FromHelper::Progress(_) | FromHelper::Read(_) | FromHelper::Unknown { .. }
        );
        !goes_on && self.job().is_some()
    }

    /// The line, without its newline.
    pub fn encode(&self) -> Result<String, ProtoError> {
        let fields = match self {
            FromHelper::Hello(body) => object(body),
            FromHelper::Progress(body) => object(body),
            FromHelper::Read(body) => object(body),
            FromHelper::Probed(body) => object(body),
            FromHelper::Thumbnailed(body) => object(body),
            FromHelper::Framed(body) => object(body),
            FromHelper::Encoded(body) => object(body),
            FromHelper::Peaks(body) => object(body),
            FromHelper::Accepted(body) => object(body),
            FromHelper::Error(body) => object(body),
            FromHelper::Unknown { fields, .. } => fields.clone(),
        };
        encode_line(self.type_name(), fields)
    }

    /// A line read from the helper.
    pub fn decode(text: &str) -> Result<FromHelper, ProtoError> {
        let (type_name, fields) = parse_line(text)?;
        let id = fields.get("job").and_then(Value::as_u64);
        Ok(match type_name.as_str() {
            "hello" => FromHelper::Hello(decode_body(&type_name, id, fields)?),
            "progress" => FromHelper::Progress(decode_body(&type_name, id, fields)?),
            "read" => FromHelper::Read(decode_body(&type_name, id, fields)?),
            "probed" => FromHelper::Probed(decode_body(&type_name, id, fields)?),
            "thumbnailed" => FromHelper::Thumbnailed(decode_body(&type_name, id, fields)?),
            "framed" => FromHelper::Framed(decode_body(&type_name, id, fields)?),
            "encoded" => FromHelper::Encoded(decode_body(&type_name, id, fields)?),
            "peaks" => FromHelper::Peaks(decode_body(&type_name, id, fields)?),
            "accepted" => FromHelper::Accepted(decode_body(&type_name, id, fields)?),
            "error" => FromHelper::Error(decode_body(&type_name, id, fields)?),
            _ => {
                let mut fields = fields;
                fields.remove("type");
                FromHelper::Unknown {
                    type_name: logged(&type_name),
                    fields,
                }
            }
        })
    }

    /// An error of job `job`.
    pub fn error(job: Option<u64>, code: ErrorCode, message: impl Into<String>) -> FromHelper {
        FromHelper::Error(ErrorReport {
            job,
            code,
            message: message.into(),
        })
    }
}

// ---- Checks ----
// What a decoded body must hold beyond its types (moqui-helper's `Check`): paths absolute, with no `..`, inside the
// job's directories; names and texts bounded, with no control characters; lists bounded; numbers in their ranges. A body
// that fails is refused as a [`ProtoError::Field`] naming the rule, never the value.

fn bounded(text: &str, most: usize, what: &'static str) -> Result<(), &'static str> {
    if text.len() > most || text.chars().any(char::is_control) {
        Err(what)
    } else {
        Ok(())
    }
}

fn name(text: &str) -> Result<(), &'static str> {
    bounded(text, MAX_NAME, "a name is too long or has a control character")
}

fn names(texts: &[String], most: usize, each: usize) -> Result<(), &'static str> {
    if texts.len() > most {
        return Err("a list is too long");
    }
    texts.iter().try_for_each(|text| {
        if text.is_empty() {
            Err("a name in a list is empty")
        } else {
            bounded(text, each, "a name in a list is too long or has a control character")
        }
    })
}

/// A word of an admin's preset or option name: letters, digits and the `extra` characters.
fn word(text: &str, extra: &[char]) -> bool {
    !text.is_empty() && text.len() <= MAX_NAME && text.chars().all(|c| c.is_ascii_alphanumeric() || extra.contains(&c))
}

/// An absolute path with no `..`, no NUL or other control character, at most [`MAX_PATH`] bytes.
fn path(text: &str) -> Result<(), &'static str> {
    if text.is_empty() || text.len() > MAX_PATH || text.chars().any(char::is_control) {
        return Err("a path is empty, too long or has a control character");
    }
    let path = Path::new(text);
    if !path.is_absolute() {
        return Err("a path is not absolute");
    }
    if path.components().any(|part| matches!(part, Component::ParentDir)) {
        return Err("a path has ..");
    }
    Ok(())
}

impl Check for JobDirs {
    fn check(&self) -> Result<(), &'static str> {
        if self.inputs.len() > MAX_DIRS {
            return Err("too many input directories");
        }
        for dir in self.inputs.iter().chain(std::iter::once(&self.work)) {
            path(dir)?;
            if Path::new(dir).parent().is_none() {
                return Err("a job's directory is the root");
            }
        }
        self.windowed.as_ref().map_or(Ok(()), |windowed| {
            input(self, &windowed.input)?;
            input(self, &windowed.file)?;
            if windowed.input == windowed.file {
                return Err("a source in windows is its own window file");
            }
            Ok(())
        })
    }
}

/// `input` checked and inside `dirs`.
fn input(dirs: &JobDirs, input: &str) -> Result<(), &'static str> {
    path(input)?;
    if dirs.holds_input(input) {
        Ok(())
    } else {
        Err("an input is outside the job's directories")
    }
}

/// `output` checked and inside the job's work directory.
fn output(dirs: &JobDirs, output: &str) -> Result<(), &'static str> {
    path(output)?;
    if dirs.holds_output(output) {
        Ok(())
    } else {
        Err("an output is outside the job's work directory")
    }
}

fn side(value: Option<u32>) -> Result<(), &'static str> {
    match value {
        Some(value) if value == 0 || value > MAX_SIDE => Err("a size is 0 or over the most"),
        _ => Ok(()),
    }
}

fn kbps(value: Option<u32>) -> Result<(), &'static str> {
    match value {
        Some(value) if value == 0 || value > MAX_KBPS => Err("a bitrate is 0 or over the most"),
        _ => Ok(()),
    }
}

impl Check for Preset {
    fn check(&self) -> Result<(), &'static str> {
        match self {
            Preset::Admin(name) if !word(name, &['-', '_']) => {
                Err("an admin preset's name is not letters, digits, - and _")
            }
            _ => Ok(()),
        }
    }
}

impl Check for AdminPreset {
    fn check(&self) -> Result<(), &'static str> {
        Preset::Admin(self.name.clone()).check()?;
        if !word(&self.container, &['-', '_', ',']) {
            return Err("an admin preset's container is not a muxer's name");
        }
        for codec in [&self.video_codec, &self.audio_codec].into_iter().flatten() {
            if !word(codec, &['-', '_']) || codec.len() > MAX_CODEC {
                return Err("an admin preset's codec is not a codec's name");
            }
        }
        if self.options.len() > MAX_OPTIONS {
            return Err("an admin preset has too many options");
        }
        for (key, value) in &self.options {
            if !word(key, &['-', '_', ':']) {
                return Err("an admin preset's option is not an option's name");
            }
            bounded(value, MAX_TAG_VALUE, "an admin preset's option value is too long")?;
        }
        self.filter.as_deref().map_or(Ok(()), |filter| {
            bounded(filter, MAX_FILTER, "an admin preset's filter is too long")
        })
    }
}

impl Check for ClientHello {
    fn check(&self) -> Result<(), &'static str> {
        if self.min_protocol > self.protocol {
            return Err("the lowest protocol is above the highest");
        }
        name(&self.client)?;
        name(&self.client_version)?;
        names(&self.hwaccel, MAX_PRESETS, MAX_NAME)?;
        if self.memory_limit_mb == Some(0) {
            return Err("a memory limit is 0");
        }
        if self
            .threads
            .is_some_and(|threads| threads == 0 || threads > MAX_THREADS)
        {
            return Err("a thread count is 0 or over the most");
        }
        if self.presets.len() > MAX_PRESETS {
            return Err("too many admin presets");
        }
        self.presets.iter().try_for_each(Check::check)
    }
}

impl Check for Probe {
    fn check(&self) -> Result<(), &'static str> {
        self.dirs.check()?;
        input(&self.dirs, &self.input)
    }
}

impl Check for Thumbnail {
    fn check(&self) -> Result<(), &'static str> {
        self.dirs.check()?;
        input(&self.dirs, &self.input)?;
        output(&self.dirs, &self.output)?;
        side(Some(self.max_width))?;
        side(Some(self.max_height))
    }
}

/// A part that ends after it starts.
fn part(start_ms: Option<u64>, end_ms: Option<u64>) -> Result<(), &'static str> {
    match end_ms {
        Some(end) if end <= start_ms.unwrap_or(0) => Err("a part ends before it starts"),
        _ => Ok(()),
    }
}

impl Check for Frames {
    fn check(&self) -> Result<(), &'static str> {
        self.dirs.check()?;
        input(&self.dirs, &self.input)?;
        output(&self.dirs, &self.output)?;
        side(Some(self.max_width))?;
        side(Some(self.max_height))?;
        part(self.start_ms, self.end_ms)?;
        if self.count > MAX_FRAMES || self.times_ms.len() > MAX_FRAMES as usize {
            return Err("more frames than a job gives");
        }
        if self.times_ms.is_empty() == (self.count == 0) {
            return Err("frames are asked by their times or by their count");
        }
        if !self.times_ms.is_empty() && (self.start_ms.is_some() || self.end_ms.is_some()) {
            return Err("frames at given times are of no part");
        }
        if self.times_ms.windows(2).any(|pair| pair[1] <= pair[0]) {
            return Err("the times of frames do not go up");
        }
        Ok(())
    }
}

impl Check for Framed {
    fn check(&self) -> Result<(), &'static str> {
        path(&self.output)?;
        if self.frames.len() > MAX_FRAMES as usize {
            return Err("more frames than a job gives");
        }
        self.frames.iter().try_for_each(|frame| {
            side(Some(frame.width))?;
            side(Some(frame.height))
        })
    }
}

impl Check for TranscodeParams {
    fn check(&self) -> Result<(), &'static str> {
        side(self.max_width)?;
        side(self.max_height)?;
        kbps(self.video_kbps)?;
        kbps(self.audio_kbps)?;
        if let (Some(start), Some(end)) = (self.start_ms, self.end_ms) {
            if end <= start {
                return Err("a trim ends before it starts");
            }
        }
        if self.tags.len() > MAX_OUTPUT_TAGS {
            return Err("more tags than an output takes");
        }
        for (name, value) in &self.tags {
            if name.is_empty() || name.len() > 32 || !name.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') {
                return Err("a tag's name is not lower case letters");
            }
            if value.chars().count() > MAX_OUTPUT_TAG || value.chars().any(char::is_control) {
                return Err("a tag is too long or has a control character");
            }
        }
        match self.sample_rate {
            Some(rate) if !(8_000..=192_000).contains(&rate) => Err("a sample rate is not within 8 to 192 kHz"),
            _ => Ok(()),
        }
    }
}

impl Check for Transcode {
    fn check(&self) -> Result<(), &'static str> {
        self.dirs.check()?;
        input(&self.dirs, &self.input)?;
        output(&self.dirs, &self.output)?;
        self.preset.check()?;
        self.params.check()
    }
}

impl Check for Compose {
    fn check(&self) -> Result<(), &'static str> {
        self.dirs.check()?;
        output(&self.dirs, &self.output)?;
        self.preset.check()?;
        self.params.check()?;
        if let Some(audio) = &self.audio {
            input(&self.dirs, audio)?;
        }
        side(Some(self.width))?;
        side(Some(self.height))?;
        if !self.width.is_multiple_of(2) || !self.height.is_multiple_of(2) {
            return Err("a composed picture's size is not even");
        }
        if let Some(file) = &self.periods_file {
            input(&self.dirs, file)?;
            if !self.periods.is_empty() {
                return Err("a compose names its periods both in the line and in a file");
            }
            return Ok(());
        }
        if self.periods.is_empty() || self.periods.len() > MAX_PERIODS {
            return Err("a recording has no periods or too many");
        }
        if self.frame_rate.is_some_and(|rate| rate == 0 || rate > MAX_COMPOSE_FPS) {
            return Err("a composed frame rate is 0 or over the most");
        }
        let segments: usize = self.periods.iter().map(|period| period.segments.len()).sum();
        if segments > MAX_SEGMENTS {
            return Err("a recording has too many segments");
        }
        for period in &self.periods {
            let mut tiles: Vec<(&str, bool)> = Vec::new();
            for segment in &period.segments {
                input(&self.dirs, &segment.input)?;
                for picture in [&segment.label, &segment.avatar].into_iter().flatten() {
                    input(&self.dirs, picture)?;
                }
                name(&segment.name)?;
                if let Some(participant) = &segment.participant {
                    name(participant)?;
                }
                if segment.start_offset_ms > period.duration_ms {
                    return Err("a segment starts after its period ends");
                }
                if let Some(tile) = segment.tile() {
                    if !tiles.contains(&tile) {
                        tiles.push(tile);
                    }
                }
            }
            if tiles.len() > MAX_TILES {
                return Err("a period has too many tiles");
            }
        }
        Ok(())
    }
}

impl Check for Waveform {
    fn check(&self) -> Result<(), &'static str> {
        self.dirs.check()?;
        input(&self.dirs, &self.input)?;
        if self.peaks == 0 || self.peaks > MAX_PEAKS {
            return Err("a waveform's peaks are 0 or over the most");
        }
        Ok(())
    }
}

impl Check for Pcm {
    fn check(&self) -> Result<(), &'static str> {
        self.dirs.check()?;
        part(self.start_ms, self.end_ms)?;
        input(&self.dirs, &self.input)?;
        output(&self.dirs, &self.output)
    }
}

impl Check for Strip {
    fn check(&self) -> Result<(), &'static str> {
        self.dirs.check()?;
        input(&self.dirs, &self.input)?;
        output(&self.dirs, &self.output)
    }
}

impl Check for Subtitles {
    fn check(&self) -> Result<(), &'static str> {
        self.dirs.check()?;
        input(&self.dirs, &self.input)?;
        output(&self.dirs, &self.output)
    }
}

impl Check for Window {
    fn check(&self) -> Result<(), &'static str> {
        match self.bytes {
            Some(bytes) if bytes > MAX_WINDOW => Err("a window is over the most"),
            _ => Ok(()),
        }
    }
}

impl Check for ReadWindow {
    fn check(&self) -> Result<(), &'static str> {
        if self.bytes == 0 || self.bytes > MAX_WINDOW {
            return Err("a window asked for is empty or over the most");
        }
        Ok(())
    }
}

impl Check for HelperHello {
    fn check(&self) -> Result<(), &'static str> {
        name(&self.helper)?;
        name(&self.helper_version)?;
        name(&self.ffmpeg)?;
        names(&self.decoders, MAX_CODECS, MAX_CODEC)?;
        names(&self.encoders, MAX_CODECS, MAX_CODEC)?;
        names(&self.hwaccels, MAX_PRESETS, MAX_NAME)?;
        names(&self.presets, MAX_PRESETS, MAX_NAME + ADMIN_PREFIX.len())?;
        names(&self.missing, MAX_MISSING, MAX_MISSING_TEXT)
    }
}

impl Check for Progress {
    fn check(&self) -> Result<(), &'static str> {
        match self.fraction {
            Some(fraction) if !(fraction.is_finite() && (0.0..=1.0).contains(&fraction)) => {
                Err("a fraction is not within 0 to 1")
            }
            _ => Ok(()),
        }
    }
}

impl Check for StreamInfo {
    fn check(&self) -> Result<(), &'static str> {
        open_value(self.kind.as_str())?;
        bounded(&self.codec, MAX_CODEC, "a codec's name is too long")?;
        self.language.as_deref().map_or(Ok(()), name)?;
        self.title.as_deref().map_or(Ok(()), name)?;
        if let Some(codec) = &self.codec_string {
            // it goes into a type that a page gives to a browser
            if codec.is_empty()
                || codec.len() > MAX_CODEC
                || !codec.bytes().all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
            {
                return Err("a codec string is not one");
            }
        }
        if self.width.is_some_and(|side| side > 65_535) || self.height.is_some_and(|side| side > 65_535) {
            return Err("a stream's size is over 65535");
        }
        if self
            .rotation
            .is_some_and(|degrees| degrees % 90 != 0 || !(-360..=360).contains(&degrees))
        {
            return Err("a rotation is not a multiple of 90 within a turn");
        }
        if self
            .frame_rate
            .is_some_and(|rate| !(rate.is_finite() && rate > 0.0 && rate <= 1000.0))
        {
            return Err("a frame rate is not within 0 to 1000");
        }
        if self.channels.is_some_and(|channels| channels > 64) {
            return Err("a stream has over 64 channels");
        }
        if self.sample_rate.is_some_and(|rate| rate > 768_000) {
            return Err("a sample rate is over 768 kHz");
        }
        Ok(())
    }
}

impl Check for MediaInfo {
    fn check(&self) -> Result<(), &'static str> {
        bounded(&self.container, MAX_NAME, "a container's name is too long")?;
        if self.streams.len() > MAX_STREAMS {
            return Err("too many streams");
        }
        self.streams.iter().try_for_each(Check::check)?;
        if self.tags.len() > MAX_TAGS {
            return Err("too many tags");
        }
        for (key, value) in &self.tags {
            name(key)?;
            bounded(
                value,
                MAX_TAG_VALUE,
                "a tag's value is too long or has a control character",
            )?;
        }
        if self.chapters.len() > MAX_CHAPTERS {
            return Err("too many chapters");
        }
        for chapter in &self.chapters {
            if chapter.end_ms < chapter.start_ms {
                return Err("a chapter ends before it starts");
            }
            if let Some(title) = &chapter.title {
                bounded(
                    title,
                    MAX_TAG_VALUE,
                    "a chapter's title is too long or has a control character",
                )?;
            }
        }
        Ok(())
    }
}

impl Check for Probed {
    fn check(&self) -> Result<(), &'static str> {
        self.info.check()
    }
}

impl Check for Thumbnailed {
    fn check(&self) -> Result<(), &'static str> {
        path(&self.output)?;
        side(Some(self.width))?;
        side(Some(self.height))
    }
}

impl Check for Encoded {
    fn check(&self) -> Result<(), &'static str> {
        path(&self.output)?;
        side(self.width)?;
        side(self.height)?;
        bounded(&self.container, MAX_NAME, "a container's name is too long")?;
        for codec in [&self.video_codec, &self.audio_codec].into_iter().flatten() {
            bounded(codec, MAX_CODEC, "a codec's name is too long")?;
        }
        Ok(())
    }
}

impl Check for Peaks {
    fn check(&self) -> Result<(), &'static str> {
        if self.peaks.len() > MAX_PEAKS as usize {
            return Err("too many peaks");
        }
        Ok(())
    }
}

impl Check for Accepted {
    fn check(&self) -> Result<(), &'static str> {
        Ok(())
    }
}

/// A value of an open set this side does not know: no longer than a name.
fn open_value(value: &str) -> Result<(), &'static str> {
    if value.is_empty() || value.len() > MAX_NAME {
        Err("a code or kind is empty or too long")
    } else {
        Ok(())
    }
}

impl Check for ErrorReport {
    fn check(&self) -> Result<(), &'static str> {
        open_value(self.code.as_str())?;
        bounded(
            &self.message,
            MAX_TEXT,
            "a message is too long or has a control character",
        )
    }
}

#[cfg(test)]
#[path = "proto_tests.rs"]
mod tests;
