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

//! Media jobs when this build has no `media` feature (Lite; plans/archive/Media.md §2.3 "Without the helper", D23): no helper
//! is started, and `org.moqui.media.MediaServices` (the same `media/services.rs`) checks the caller's access to the
//! source as it does with the feature, then answers `notAvailable`; the status says not built and the readiness check
//! is ready. Everything else works as it does without media processing.

#[path = "media/drain.rs"]
pub(crate) mod drain;
#[path = "media/expire.rs"]
pub(crate) mod expire;
#[path = "media/probe_cache.rs"]
pub(crate) mod probe_cache;
#[path = "media/services.rs"]
pub(crate) mod services;
#[path = "media/types.rs"]
pub(crate) mod types;

use moqui_core::context::ExecutionContextFactory;

pub use types::{
    FramesAt, JobError, KnownContent, Look, Made, MediaParams, MediaSettingsView, MediaSource, MediaStatus,
    PeaksResult, PoolStatusView, ProbeResult, StoredMedia, Transcoded, VariantState, Wanted, PEAKS_DEFAULT, PEAKS_MAX,
    PEAKS_MIN, QUEUE_WAIT_SECONDS,
};
pub use types::{PartKind, ProgressHook, RecordingExport, RecordingPart, RecordingPeriod, RecordingPerson};

/// This build has no media jobs.
pub const BUILT: bool = false;
/// The thumbnail box when a caller names none.
pub(crate) const THUMBNAIL_SIDE: u32 = 320;
/// The box of a frame when a caller names none.
pub(crate) const FRAME_SIDE: u32 = 672;
/// The longest part of a sound that is given at once.
pub(crate) const SOUND_MOST_MS: u64 = 300_000;

fn not_built() -> JobError {
    JobError::NotAvailable("this build has no media processing (the media feature; not in Lite)".to_string())
}

/// Nothing to start; the startup report says why.
pub fn install(factory: &std::sync::Arc<ExecutionContextFactory>) {
    moqui_core::startup::integration(
        factory,
        "Media helpers",
        moqui_core::startup::State::off("not in this build (the media feature)"),
    );
}

/// Nothing to stop.
pub fn stop() {}

/// Not built.
pub fn status(_factory: &ExecutionContextFactory, _settle: bool) -> MediaStatus {
    MediaStatus {
        built: false,
        enabled: moqui_core::context::conf_env::setting("media@enabled") != "false",
        ..MediaStatus::default()
    }
}

/// Not built.
///
/// # Errors
///
/// Always: not available.
pub fn available(_factory: &ExecutionContextFactory) -> Result<(), JobError> {
    Err(not_built())
}

/// Not built.
///
/// # Errors
///
/// Always: not available.
pub fn probe(_factory: &ExecutionContextFactory, _source: &MediaSource) -> Result<ProbeResult, JobError> {
    Err(not_built())
}

/// Not built.
///
/// # Errors
///
/// Always: not available.
pub fn thumbnail(
    _factory: &ExecutionContextFactory,
    _source: &MediaSource,
    _at_ms: Option<u64>,
    _side: u32,
    _format: &str,
) -> Result<StoredMedia, JobError> {
    Err(not_built())
}

/// Not built.
///
/// # Errors
///
/// Always: not available.
pub fn frames(
    _factory: &ExecutionContextFactory,
    _source: &MediaSource,
    _at: &FramesAt,
    _side: u32,
) -> Result<(Vec<Look>, Option<u64>), JobError> {
    Err(not_built())
}

/// Not built.
///
/// # Errors
///
/// Always: not available.
pub fn sound(
    _factory: &ExecutionContextFactory,
    _source: &MediaSource,
    _start_ms: u64,
    _end_ms: u64,
) -> Result<Vec<u8>, JobError> {
    Err(not_built())
}

/// Not built.
///
/// # Errors
///
/// Always: not available.
pub fn variant(
    _factory: &ExecutionContextFactory,
    _source: &MediaSource,
    _preset: &str,
    _params: &MediaParams,
) -> Result<StoredMedia, JobError> {
    Err(not_built())
}

/// Not built.
///
/// # Errors
///
/// Always: not available.
pub fn transcode(
    _factory: &ExecutionContextFactory,
    _source: &MediaSource,
    _preset: &str,
    _params: &MediaParams,
    _output_location: &str,
) -> Result<Transcoded, JobError> {
    Err(not_built())
}

/// Not built.
///
/// # Errors
///
/// Always: not available.
pub fn peaks(_factory: &ExecutionContextFactory, _source: &MediaSource, _count: u32) -> Result<PeaksResult, JobError> {
    Err(not_built())
}

/// Not built.
///
/// # Errors
///
/// Always: not available.
pub fn variant_state(
    _factory: &ExecutionContextFactory,
    _source: &MediaSource,
    _preset: &str,
    _params: &MediaParams,
) -> Result<VariantState, JobError> {
    Err(not_built())
}

/// Not built.
///
/// # Errors
///
/// Always: not available.
pub fn compose(
    _factory: &ExecutionContextFactory,
    _export: &RecordingExport,
    _output_location: &str,
    _progress: Option<ProgressHook>,
    _cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    _max_bytes: Option<u64>,
) -> Result<Transcoded, JobError> {
    Err(not_built())
}

/// Not built.
///
/// # Errors
///
/// Always: not available.
pub fn plain_copy(
    _factory: &std::sync::Arc<ExecutionContextFactory>,
    _source: &MediaSource,
    _start: bool,
) -> Result<VariantState, JobError> {
    Err(not_built())
}

/// Not built.
///
/// # Errors
///
/// Always: not available.
pub fn web_video(
    _factory: &std::sync::Arc<ExecutionContextFactory>,
    _source: &MediaSource,
    _keep_video: bool,
    _keep_audio: bool,
    _start: bool,
) -> Result<VariantState, JobError> {
    Err(not_built())
}

/// Not built.
///
/// # Errors
///
/// Always: not available.
pub fn subtitles(
    _factory: &std::sync::Arc<ExecutionContextFactory>,
    _source: &MediaSource,
    _start: bool,
) -> Result<VariantState, JobError> {
    Err(not_built())
}

/// Nothing is kept without media processing.
pub(crate) fn sweep_plain_copies(_factory: &ExecutionContextFactory) -> usize {
    0
}

/// Nothing is kept without media processing.
pub fn forget(_factory: &ExecutionContextFactory, _source: &MediaSource, _made: &[Made<'_>]) -> usize {
    0
}
