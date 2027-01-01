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

//! The media module's API types, the same in a build with the `media` feature and without it (`media_off.rs`), so
//! the services ([`super::services`]) and their callers need no `cfg` of their own.

/// Why a media job failed, or did not run; [`JobError::reason_code`] is what a service answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JobError {
    /// No helper can take it: off, not installed, refused, not in this build (why).
    NotAvailable(String),
    /// The queue is full.
    Busy,
    /// Past its time limit, or waited past it in the queue.
    Timeout(String),
    /// The helper went over its memory limit.
    Memory(String),
    /// No progress for the quiet time.
    Stuck(String),
    /// The helper ended while it ran.
    Crashed(String),
    /// The helper answered an error: its code (docs/interfaces/Media-Helper.md "Errors") and message.
    Helper { code: String, message: String },
    /// A preset that is neither a built-in nor an admin's in the conf.
    UnknownPreset(String),
    /// The source is not there (or not a file).
    NotFound,
    /// Too little free disk space under the helpers' root for the source and a margin.
    NoSpace,
    /// This side refused it: an input too large, an output outside the work directory.
    Refused(String),
    /// Anything else on this side (a directory not made, a file not stored).
    Failed(String),
}

impl JobError {
    /// The service's `reasonCode`.
    pub fn reason_code(&self) -> &'static str {
        match self {
            JobError::NotAvailable(_) => "notAvailable",
            JobError::Busy => "busy",
            JobError::Timeout(_) => "timeout",
            JobError::Memory(_) => "memory",
            JobError::Stuck(_) => "stuck",
            JobError::Crashed(_) => "crashed",
            JobError::Helper { code, .. } => match code.as_str() {
                "bad_input" => "badInput",
                "unsupported" | "not_available" => "unsupported",
                "refused" | "bad_request" => "refused",
                "busy" => "busy",
                "timeout" => "timeout",
                "cancelled" => "cancelled",
                _ => "failed",
            },
            JobError::UnknownPreset(_) => "unknownPreset",
            JobError::NotFound => "notFound",
            JobError::NoSpace => "noSpace",
            JobError::Refused(_) => "refused",
            JobError::Failed(_) => "failed",
        }
    }

    /// The fixed message a service's caller is given for its reason code: nothing of the server's paths, locations or
    /// the helper's own words, which stay in the log and System › Monitor › Media's failures ([`JobError::message`]).
    pub fn caller_message(&self) -> &'static str {
        match self.reason_code() {
            "notAvailable" => "Media processing is not available on this server",
            "busy" => "Media processing is busy; try again later",
            "timeout" => "The media job took longer than its time limit",
            "memory" => "The media job went over its memory limit",
            "stuck" => "The media job stopped making progress",
            "crashed" => "The media job ended unexpectedly",
            "badInput" => "The file is not media this server can read",
            "unsupported" => "This server's media processing cannot make that",
            "cancelled" => "The media job was cancelled",
            "unknownPreset" => "That is not a media preset of this server",
            "notFound" => "File not found",
            "noSpace" => "There is not enough free disk space for the media job",
            "refused" => "The media job was refused",
            _ => "The media job failed",
        }
    }

    /// The message for the log and the Monitor's failures: the rule broken; a caller is given [`caller_message`].
    ///
    /// [`caller_message`]: JobError::caller_message
    pub fn message(&self) -> String {
        match self {
            JobError::NotAvailable(why) => format!("Media processing is not available: {why}"),
            JobError::Busy => "Media processing is busy: too many jobs are waiting; try again later".to_string(),
            JobError::Timeout(why)
            | JobError::Memory(why)
            | JobError::Stuck(why)
            | JobError::Crashed(why)
            | JobError::Refused(why)
            | JobError::Failed(why) => why.clone(),
            JobError::Helper { code, message } => format!("The media helper failed the job ({code}): {message}"),
            JobError::UnknownPreset(name) => format!("{name} is not a media preset of this server"),
            JobError::NotFound => "File not found".to_string(),
            JobError::NoSpace => "there is not enough free disk space under the media helpers' root".to_string(),
        }
    }
}

impl std::fmt::Display for JobError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}

/// A media job's source: a resource location, and the version to read where the storage keeps versions (its current
/// one when none is named).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MediaSource {
    pub location: String,
    pub version_name: Option<String>,
    /// How long the caller waits in the queue for a helper, seconds (held to the job time limit); 30 when none. A
    /// long job is run asynchronously by its caller rather than waited for.
    pub queue_wait_seconds: Option<u64>,
    /// What the caller knows the content by; what is made of it is kept by that and not by the location.
    pub content: Option<KnownContent>,
}

/// A content as a caller that checked its access knows it: only a caller with authorization disabled says it, as what
/// is kept of a content is answered by its name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KnownContent {
    /// A name that no other content has, wherever it is.
    pub name: String,
    /// The source's tag (`ec.resource.getContentAddress`) while it has that content; with another tag the name is
    /// passed over.
    pub tag: String,
    /// Its [`moqui_core::resource::source::quick_tag`], read again of what a job reads, where a tag may not tell.
    pub quick_tag: Option<String>,
}

/// The queue wait when a caller names none.
pub const QUEUE_WAIT_SECONDS: u64 = 30;

/// The typed parameters of a transcode or a variant (docs/interfaces/Media-Helper.md "Commands", `params`): each left
/// out takes the preset's own. Never an FFmpeg option.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MediaParams {
    pub max_width: Option<u32>,
    pub max_height: Option<u32>,
    pub video_kbps: Option<u32>,
    pub audio_kbps: Option<u32>,
    pub start_ms: Option<u64>,
    pub end_ms: Option<u64>,
    pub sample_rate: Option<u32>,
    pub loudness: bool,
    /// Words for the file's own metadata, by name; of a transcode, never of a variant.
    pub tags: std::collections::BTreeMap<String, String>,
}

/// What a player waits for: how far its job is, 0 to 1 where that is known, and whether it waits for others to end.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Wanted {
    pub fraction: Option<f32>,
    pub is_waiting: bool,
}

/// What a probe found, with the figures a caller shows most.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProbeResult {
    /// The whole answer, camel case: `container`, `durationMs`, `bitRate`, `streams`, `tags`, `chapters`, `coverArt`.
    pub info: serde_json::Value,
    pub duration_ms: Option<u64>,
    pub has_video: bool,
    pub has_audio: bool,
    /// The first video stream's size.
    pub width: Option<u32>,
    pub height: Option<u32>,
}

/// Which frames of a film are asked ([`super::frames`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FramesAt {
    /// Those shown at these times, milliseconds, each later than the one before.
    Times(Vec<u64>),
    /// So many, evenly over the part from `start_ms` to `end_ms` (the film's end when none).
    Even {
        count: u32,
        start_ms: Option<u64>,
        end_ms: Option<u64>,
    },
}

/// A frame of a film as a JPEG.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Look {
    pub at_ms: u64,
    pub width: u32,
    pub height: u32,
    pub bytes: Vec<u8>,
}

/// A thumbnail or a variant kept under `media@variant-location`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StoredMedia {
    pub location: String,
    pub content_type: String,
    /// Made by this call (not found kept, or made by another call it waited for).
    pub made: bool,
    /// What the helper said of it, when this call made it.
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub duration_ms: Option<u64>,
    pub at_ms: Option<u64>,
}

/// A waveform's peaks of a source (`get#MediaPeaks`): each 0 to 255, evenly over the file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PeaksResult {
    pub peaks: Vec<u8>,
    pub duration_ms: u64,
    /// Made by this call; false when kept (or made by another call it waited for).
    pub made: bool,
}

/// What was made of a source and kept under `media@variant-location`, for [`super::forget`] to take away once the
/// caller keeps its own copy (a chat file's poster and playable copy) or the source goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Made<'a> {
    /// Its probe.
    Probe,
    /// A thumbnail within `side`, of the best frame, as `format` (`jpeg`, `png`, `webp`).
    Thumbnail { side: u32, format: &'a str },
    /// A preset's output with `params`, in either web format.
    Variant { preset: &'a str, params: &'a MediaParams },
    /// A waveform of `count` peaks.
    Peaks { count: u32 },
}

/// What a variant is now, with no job run ([`super::variant_state`], `get#MediaVariant` with `keptOnly`): a player asks
/// before it starts one and while it waits.
#[derive(Clone, Debug, PartialEq)]
pub enum VariantState {
    /// It is kept.
    Kept(StoredMedia),
    /// A job of this server is making it.
    Making,
    /// The same of what a player waits for ([`super::web_video`]), with how far it is.
    Wanted(Wanted),
    /// Its job failed lately in a way a retry would not mend (`badInput`, `unsupported`): the failure kept a few hours.
    Failed(JobError),
    /// It is not made, and no helper could make it (`notAvailable`), or none is making it.
    Absent(Option<JobError>),
}

/// The peaks a caller gets when it names no count, and the fewest and most it may ask for.
pub const PEAKS_DEFAULT: u32 = 200;
pub const PEAKS_MIN: u32 = 16;
pub const PEAKS_MAX: u32 = 2000;

/// A file a transcode made and stored.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Transcoded {
    pub content_type: String,
    pub bytes: u64,
    pub duration_ms: Option<u64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub container: String,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
}

/// What the media jobs say of themselves (System › Monitor › Media, `get#MediaStatus`).
#[derive(Clone, Debug, Default)]
pub struct MediaStatus {
    /// This build has the `media` feature.
    pub built: bool,
    pub enabled: bool,
    /// The helper's program as looked up.
    pub program: String,
    pub pool: Option<PoolStatusView>,
    pub settings: Option<MediaSettingsView>,
}

/// The pool's status.
#[derive(Clone, Debug, Default)]
pub struct PoolStatusView {
    /// `ready` (a helper said hello), `starting` or `unavailable`.
    pub state: String,
    pub reason: Option<String>,
    pub helper: String,
    pub helper_version: String,
    pub ffmpeg: String,
    pub decoders: Vec<String>,
    pub encoders: Vec<String>,
    pub hwaccels: Vec<String>,
    pub presets: Vec<String>,
    /// What of its limits on itself does not hold on this system.
    pub missing: Vec<String>,
    /// It puts a transcode's `tags` into the output.
    pub tags: bool,
    /// It copies a film or a sound without its metadata; one that is older does not.
    pub strips: bool,
    /// It takes the subtitles out of a film, and keeps streams as they are; one that is older does not.
    pub subtitles: bool,
    /// It gives many frames of a film at once; one that is older does not.
    pub frames: bool,
    pub workers: usize,
    pub ready_workers: usize,
    pub running: usize,
    pub queued: usize,
    pub completed: u64,
    pub failed: u64,
    /// `(milliseconds since the epoch, kind, message)`, oldest first.
    pub failures: Vec<(i64, String, String)>,
    pub log: Vec<String>,
}

/// The settings the status shows.
#[derive(Clone, Debug, Default)]
pub struct MediaSettingsView {
    pub workers: usize,
    pub queue: usize,
    pub job_timeout_seconds: u64,
    pub memory_limit_mb: u64,
    pub max_input_mb: u64,
    pub hwaccel: Vec<String>,
    pub web_format: String,
    pub variant_location: String,
    pub variant_days: u64,
    pub conversions: usize,
    pub conversion_idle_minutes: u64,
}

/// What a part of a recording is, as a composed video lays it (plans/archive/Media.md §2.4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PartKind {
    /// A person's camera: a tile.
    Camera,
    /// A screen share: a tile of its own, large in the screen-large layout.
    Screen,
    /// A person's microphone: their tile shows their card when they have no camera.
    #[default]
    Audio,
    /// The mixed sound of everyone: the video's sound.
    Mix,
}

/// A stored segment of a recording: its file's location, what it is, whose, and where it starts in its period.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecordingPart {
    pub location: String,
    pub kind: PartKind,
    /// The name under its tile (`Ann`, `Ann · screen`).
    pub name: String,
    /// Whose it is: the key of [`RecordingExport::people`]; a person's camera and microphone share one tile.
    pub participant: Option<String>,
    pub start_offset_ms: u64,
    pub duration_ms: u64,
}

/// A period of a recording: from its start or a resume to the next pause or its end.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecordingPeriod {
    pub parts: Vec<RecordingPart>,
}

/// A person of a recording, for their card: their name and their avatar's bytes (a PNG or JPEG), when they have one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecordingPerson {
    pub name: String,
    pub avatar: Option<Vec<u8>>,
}

/// A recording to compose (`media::compose`): its periods in order, its people, and what to make.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecordingExport {
    pub periods: Vec<RecordingPeriod>,
    pub people: std::collections::BTreeMap<String, RecordingPerson>,
    /// The mixed sound alone (`web-audio`: MP3, or M4A where the helper has AAC and `mp4` is asked).
    pub audio_only: bool,
    /// A screen share large with the cameras in a strip, in the periods that have one; else a grid.
    pub screen_large: bool,
    /// MP4 (H.264 and AAC) or M4A, only from a helper that has them; else WebM (VP9, Opus) or MP3.
    pub mp4: bool,
    /// The picture's size, each even.
    pub width: u32,
    pub height: u32,
}

/// Hears a long job's progress, 0 to 1.
pub type ProgressHook = std::sync::Arc<dyn Fn(f32) + Send + Sync>;
