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

//! Media jobs on the server (plans/archive/Media.md §2.3, docs/interfaces/Media-Helper.md "The server's side"): the media
//! helper, `moqui-gpl-helper media` (a separate GPL-3.0 program that links FFmpeg; nothing of it is linked here), driven
//! over moqui-media's protocol by a pool of helpers on moqui-helper's supervisor ([`pool`]), with each job's directories
//! ([`jobdir`]), its source given in windows ([`window`]) and its output stored ([`jobs`], [`resources`]), the variants made
//! once and kept ([`variant`]), what a player waits for ([`wanted`]), the settings ([`settings`]) and `org.moqui.media.MediaServices` ([`services`]).
//!
//! - **One pool** for the settings of now: started at boot when `media@enabled` (so the status and the readiness check
//!   know whether a helper is there), or at the first job; started again when what it runs with changes (the helper's
//!   program, the workers, the limits, the presets), its jobs finishing on the old one.
//! - **The in-process API** ([`probe`], [`thumbnail`], [`variant`], [`transcode`], [`status`]) checks no access: the
//!   services check the caller's view of the source first, as `get#Preview` does, and code of the server that calls
//!   these has checked its own.
//! - **Without a helper** (none installed, one without the `media` subcommand, `media@enabled` false) every job answers
//!   [`JobError::NotAvailable`]; nothing else of the server waits on it. A helper known to have no `media` subcommand
//!   ([`subcommand`]) is not started at all, so no pool starts it again and again; it is asked again when it changes.

pub(crate) mod cards;
pub(crate) mod compose;
pub(crate) mod drain;
pub(crate) mod expire;
pub(crate) mod jobdir;
pub(crate) mod jobs;
pub(crate) mod memory;
pub(crate) mod plain;
pub(crate) mod pool;
pub(crate) mod probe_cache;
pub(crate) mod resources;
pub(crate) mod services;
pub(crate) mod settings;
pub(crate) mod subcommand;
pub(crate) mod types;
pub(crate) mod variant;
pub(crate) mod waits;
pub(crate) mod wanted;
pub(crate) mod window;

use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use moqui_core::context::ExecutionContextFactory;
use moqui_helper::process::{Backoff, CommandSpawn, Spawn};
use moqui_media::proto::{
    AdminPreset, ClientHello, FrameAt, ImageFormat, MediaInfo, Preset, StreamKind, TranscodeParams, WebFormat,
};

use pool::{Availability, Pool, PoolConfig, PoolStatus};
use resources::ResourceStore;
use settings::MediaSettings;
pub use types::{
    FramesAt, JobError, KnownContent, Look, Made, MediaParams, MediaSettingsView, MediaSource, MediaStatus,
    PeaksResult, PoolStatusView, ProbeResult, StoredMedia, Transcoded, VariantState, Wanted, PEAKS_DEFAULT, PEAKS_MAX,
    PEAKS_MIN, QUEUE_WAIT_SECONDS,
};
use variant::{variant_base, variant_key, Got, VariantStore, Variants};
// a call recording composed into one video or its sound (plans/archive/Media.md §2.4), and its playback variants removed
pub use cards::FONT_LICENSE;
pub use compose::compose;
pub use plain::plain_copy;
pub use types::{PartKind, ProgressHook, RecordingExport, RecordingPart, RecordingPeriod, RecordingPerson};
pub use wanted::{subtitles, web_video};

/// This build has the media jobs.
pub const BUILT: bool = true;
/// A job with no progress event for this long is stuck.
const QUIET: Duration = Duration::from_secs(60);
/// How long a helper has to answer its hello.
const HELLO_WAIT: Duration = Duration::from_secs(10);
/// How long a job's caller waits for a pool still starting to say whether it has a helper.
pub(crate) const SETTLE: Duration = Duration::from_secs(5);
/// The thumbnail box when a caller names none, and the largest.
pub(crate) const THUMBNAIL_SIDE: u32 = 320;
pub(crate) const THUMBNAIL_MAX_SIDE: u32 = 2048;
/// The box of a film's frame for a model when a caller names none, and the largest.
pub(crate) const FRAME_SIDE: u32 = 672;
const FRAME_MAX_SIDE: u32 = 1280;
/// The longest part of a sound that is given at once.
pub(crate) const SOUND_MOST_MS: u64 = 300_000;
/// The boxes a thumbnail is made in: a size asked for is the next of them up, so a file has a few pictures at most.
const THUMBNAIL_SIDES: [u32; 7] = [160, 320, 480, 640, 960, 1280, THUMBNAIL_MAX_SIDE];

/// The box a thumbnail of `side` is made in.
fn thumbnail_side(side: u32) -> u32 {
    let up = THUMBNAIL_SIDES.into_iter().find(|step| *step >= side);
    up.unwrap_or(THUMBNAIL_MAX_SIDE)
}
/// The part of a video a thumbnail's best frame is picked from when no time is named.
const BEST_OF_MS: u64 = 10_000;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a pool runs with: a change starts a new one.
#[derive(Clone, Debug, PartialEq, Eq)]
struct PoolKey {
    program: String,
    require_sandbox: bool,
    workers: usize,
    threads: u32,
    queue: usize,
    job_timeout: Duration,
    memory_limit_mb: u64,
    hwaccel: Vec<String>,
    presets: Vec<AdminPreset>,
}

struct Current {
    key: PoolKey,
    pool: Arc<Pool>,
}

#[derive(Default)]
struct Media {
    current: Mutex<Option<Current>>,
    variants: Variants,
    plain: plain::Making,
    wanting: wanted::Wanting,
}

fn media() -> &'static Media {
    static MEDIA: OnceLock<Media> = OnceLock::new();
    MEDIA.get_or_init(Media::default)
}

/// The admin's presets of the running conf, read again after a conf reload.
struct Presets(Vec<AdminPreset>);

/// The most each of them may make, where it says so.
struct PresetLimits(std::collections::BTreeMap<String, u64>);

fn presets(factory: &ExecutionContextFactory) -> Vec<AdminPreset> {
    factory
        .conf_derived(|factory| Presets(settings::admin_presets(&factory.conf_text())))
        .0
        .clone()
}

/// The most the output of `preset` may be, where it is an administrator's that says so (`media/preset@max-output-mb`).
fn preset_most(factory: &ExecutionContextFactory, preset: &Preset) -> Option<u64> {
    let Preset::Admin(name) = preset else { return None };
    factory
        .conf_derived(|factory| PresetLimits(settings::preset_limits(&factory.conf_text())))
        .0
        .get(name)
        .copied()
}

/// The key of the variants' names: from the server's own secret (`entity-facade@crypt-pass`), so only this server
/// can work out where a file's variant is; with no secret (a command before any boot) a key of this process's own,
/// whose variants are made again after a restart.
fn name_key() -> Vec<u8> {
    static PROCESS_KEY: OnceLock<Vec<u8>> = OnceLock::new();
    match moqui_core::context::conf_env::secret("entity-facade@crypt-pass").filter(|secret| !secret.is_empty()) {
        Some(secret) => {
            let mut derived = b"moqui media variant names\n".to_vec();
            derived.extend_from_slice(secret.as_bytes());
            aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, &derived)
                .as_ref()
                .to_vec()
        }
        None => PROCESS_KEY
            .get_or_init(|| {
                let mut key = vec![0u8; 32];
                if aws_lc_rs::rand::fill(&mut key).is_err() {
                    tracing::error!("No random key for the media variants' names: they are named with a fixed one");
                }
                key
            })
            .clone(),
    }
}

/// The job directories' base, `runtime/tmp/media`, made and resolved (no link): each worker's root is under it.
fn job_root(factory: &ExecutionContextFactory) -> std::path::PathBuf {
    let base = job_base(factory);
    if let Err(error) = std::fs::create_dir_all(&base) {
        tracing::error!("The media job directory {} was not made: {error}", base.display());
    }
    base.canonicalize().unwrap_or(base)
}

/// The pool config for `settings` and `presets`, its workers' roots under `root_base`.
fn pool_config(settings: &MediaSettings, presets: Vec<AdminPreset>, root_base: std::path::PathBuf) -> PoolConfig {
    let mut hello = ClientHello::new("mr-moqui", env!("CARGO_PKG_VERSION"));
    hello.hwaccel = settings.hwaccel.clone();
    hello.memory_limit_mb = Some(settings.memory_limit_mb);
    hello.threads = Some(settings.threads).filter(|threads| *threads > 0);
    hello.presets = presets;
    PoolConfig {
        workers: settings.workers,
        queue: settings.queue,
        job_timeout: settings.job_timeout,
        answer_slack: pool::ANSWER_SLACK,
        quiet: QUIET,
        memory_limit: Some(settings.memory_limit_mb.saturating_mul(1024 * 1024)),
        watch_memory: memory::watched_here(),
        hello,
        backoff: Backoff::new(Duration::from_secs(1), Duration::from_secs(60)),
        hello_wait: HELLO_WAIT,
        thread: "moqui-media-helper".to_string(),
        root_base: Some(root_base),
        require_sandbox: settings.require_sandbox,
        user_waits: Arc::clone(&media().variants.user_waits),
    }
}

/// The helper's program for `settings`, as looked up.
fn helper_program(settings: &MediaSettings) -> String {
    moqui_helper::lookup::helper_command(&settings.helper_command, moqui_helper::lookup::GPL_HELPER)
}

/// Why no pool is started though `media@enabled`: the helper's program has no `media` subcommand.
fn without_media(settings: &MediaSettings) -> Option<String> {
    settings
        .enabled
        .then(|| subcommand::missing(&helper_program(settings)))
        .flatten()
}

/// The pool for the settings of now, started (or started again) as they ask; `None` with `media@enabled` false, or
/// with a helper that has no `media` subcommand ([`without_media`]).
fn current_pool(factory: &ExecutionContextFactory, settings: &MediaSettings) -> Option<Arc<Pool>> {
    let program = helper_program(settings);
    // asked before the lock: asking a changed program waits up to its answer, and status and jobs take the lock too
    let missing = settings.enabled && subcommand::missing(&program).is_some();
    let mut slot = lock(&media().current);
    if !settings.enabled || missing {
        let old = slot.take();
        drop(slot);
        drop(old);
        return None;
    }
    let presets = presets(factory);
    let key = PoolKey {
        program,
        require_sandbox: settings.require_sandbox,
        workers: settings.workers,
        threads: settings.threads,
        queue: settings.queue,
        job_timeout: settings.job_timeout,
        memory_limit_mb: settings.memory_limit_mb,
        hwaccel: settings.hwaccel.clone(),
        presets: presets.clone(),
    };
    if let Some(current) = slot.as_ref().filter(|current| current.key == key) {
        return Some(Arc::clone(&current.pool));
    }
    tracing::info!(
        "Media helpers: starting {} of {} (media@helper-command)",
        settings.workers,
        key.program
    );
    let spawn: Arc<dyn Spawn> = Arc::new(CommandSpawn {
        program: key.program.clone(),
        env: Vec::new(),
    });
    let pool = Arc::new(Pool::start(
        pool_config(settings, presets, job_root(factory)),
        spawn,
        Arc::new(memory::SystemMemory::new()),
    ));
    let old = slot.replace(Current {
        key,
        pool: Arc::clone(&pool),
    });
    drop(slot);
    // the old pool's helpers stop once its last job is done (its jobs hold it)
    drop(old);
    Some(pool)
}

/// A pool that can take a job now: started, and settled on whether it has a helper.
fn ready_pool(factory: &ExecutionContextFactory, settings: &MediaSettings) -> Result<Arc<Pool>, JobError> {
    let Some(pool) = current_pool(factory, settings) else {
        return Err(JobError::NotAvailable(without_media(settings).unwrap_or_else(|| {
            "it is turned off on this server (media@enabled)".to_string()
        })));
    };
    match pool.settle(SETTLE) {
        Availability::Unavailable(why) => Err(JobError::NotAvailable(why)),
        Availability::Ready | Availability::Starting => Ok(pool),
    }
}

/// Starts the media helpers at boot when `media@enabled`, so the status and the readiness check say at once whether
/// one is there. Nothing fails the boot: a helper not installed is said in System › Monitor › Media and the readiness
/// check, and looked for again with the backoff; a helper without the `media` subcommand is not started, and the
/// report says so.
pub fn install(factory: &Arc<ExecutionContextFactory>) {
    let settings = MediaSettings::current();
    let state = if !settings.enabled {
        moqui_core::startup::State::off("media@enabled is false")
    } else if without_media(&settings).is_some() {
        moqui_core::startup::State::failed(format!(
            "{} has no media subcommand (built without FFmpeg)",
            moqui_helper::lookup::GPL_HELPER
        ))
    } else {
        current_pool(factory, &settings);
        moqui_core::startup::State::on(format!("{} media helpers started", settings.workers))
    };
    moqui_core::startup::integration(factory, "Media helpers", state);
}

/// Stops the media helpers (the factory's shutdown).
pub fn stop() {
    let old = lock(&media().current).take();
    if let Some(old) = old {
        old.pool.close();
    }
}

fn view(status: PoolStatus) -> PoolStatusView {
    let hello = status.hello.unwrap_or_default();
    PoolStatusView {
        state: status.state,
        reason: status.reason,
        tags: hello.takes_tags(),
        strips: hello.strips(),
        subtitles: hello.has_subtitles(),
        frames: hello.has_frames(),
        helper: hello.helper,
        helper_version: hello.helper_version,
        ffmpeg: hello.ffmpeg,
        decoders: hello.decoders,
        encoders: hello.encoders,
        hwaccels: hello.hwaccels,
        presets: hello.presets,
        missing: hello.missing,
        workers: status.workers,
        ready_workers: status.ready_workers,
        running: status.running,
        queued: status.queued,
        completed: status.completed,
        failed: status.failed,
        failures: status
            .failures
            .into_iter()
            .map(|failure| (failure.at, failure.kind, failure.message))
            .collect(),
        log: status.log,
    }
}

/// What the media jobs say of themselves; with `settle`, a pool still starting is waited for up to [`SETTLE`].
pub fn status(factory: &ExecutionContextFactory, settle: bool) -> MediaStatus {
    let settings = MediaSettings::current();
    let pool = current_pool(factory, &settings);
    if settle {
        if let Some(pool) = &pool {
            pool.settle(SETTLE);
        }
    }
    MediaStatus {
        built: BUILT,
        enabled: settings.enabled,
        program: helper_program(&settings),
        pool: pool.map(|pool| view(pool.status())).or_else(|| {
            without_media(&settings).map(|why| PoolStatusView {
                state: "unavailable".to_string(),
                reason: Some(why),
                workers: settings.workers,
                ..PoolStatusView::default()
            })
        }),
        settings: Some(MediaSettingsView {
            workers: settings.workers,
            queue: settings.queue,
            job_timeout_seconds: settings.job_timeout.as_secs(),
            memory_limit_mb: settings.memory_limit_mb,
            max_input_mb: settings.max_input_mb,
            hwaccel: settings.hwaccel.clone(),
            web_format: match settings.web_format {
                WebFormat::Webm => "webm",
                WebFormat::Mp4 => "mp4",
            }
            .to_string(),
            variant_location: settings.variant_location.clone(),
            variant_days: settings.variant_days,
            conversions: settings.films_at_once(),
            conversion_idle_minutes: settings.conversion_idle.as_secs() / 60,
        }),
    }
}

/// Whether a job could run now: `Ok` with a helper ready (or starting), else why not.
pub fn available(factory: &ExecutionContextFactory) -> Result<(), JobError> {
    ready_pool(factory, &MediaSettings::current()).map(|_| ())
}

/// The job directories' base: `runtime://tmp/media`.
fn job_base(factory: &ExecutionContextFactory) -> std::path::PathBuf {
    factory.runtime_dir().join("tmp").join("media")
}

/// The caller's turn for `source`, in the queue and where another request makes what it asks for.
fn turn_of(settings: &MediaSettings, source: &MediaSource) -> pool::Turn {
    let wait = source.queue_wait_seconds.unwrap_or(types::QUEUE_WAIT_SECONDS);
    pool::Turn {
        wait: Duration::from_secs(wait).min(settings.job_timeout),
        // the callers with no user, a public page's previews among them, share as one user does
        who: Some(moqui_core::user::current_user_id().ok().flatten().unwrap_or_default()),
    }
}

/// The jobs of `pool` for `source`, with the settings' limits and the caller's queue wait.
fn jobs_of<'a>(
    pool: &'a Pool,
    base: &'a std::path::Path,
    settings: &MediaSettings,
    source: &MediaSource,
) -> jobs::Jobs<'a> {
    let turn = turn_of(settings, source);
    jobs::Jobs {
        pool,
        base,
        max_input: settings.max_input_bytes(),
        queue_wait: turn.wait,
        who: turn.who,
        max_output: None,
        room: 0,
        progress: None,
        cancel: None,
        time_limit: None,
        free: jobs::free_bytes,
    }
}

/// What `source` is: its container, duration, streams, tags and chapters; a version probed before is answered from the
/// probe cache ([`probe_cache`]).
///
/// # Errors
///
/// Not available, busy, the source not found or too large, or the job's failure.
pub fn probe(factory: &ExecutionContextFactory, source: &MediaSource) -> Result<ProbeResult, JobError> {
    let settings = MediaSettings::current();
    // a source that is not there is said as such, helper or not
    let version = resources::source_version(factory, source)?;
    let key = name_key();
    let store = ResourceStore { factory };
    let scratch_dir = job_base(factory);
    // a version probed before is answered from the probe cache, one probe for requests at once, and a file the helper
    // could not read is answered so again for a while, with no job
    let mark = probe_cache::mark_location(&settings.variant_location, &key, &version, probe_cache::WHAT);
    let (probed, _) = probe_cache::marked(
        &store,
        &mark,
        &probe_cache::scratch(&scratch_dir, "probe-failed"),
        probe_cache::now_ms(),
        || {
            probe_cache::cached(
                &media().variants,
                &probe_cache::base(&settings.variant_location, &key, &version, probe_cache::WHAT),
                &store,
                &probe_cache::scratch(&scratch_dir, "probe"),
                turn_of(&settings, source),
                || {
                    let pool = ready_pool(factory, &settings)?;
                    let input = resources::source_of_version(factory, source, &version)?;
                    let (info, whole) = jobs_of(&pool, &scratch_dir, &settings, source).probe_told(input)?;
                    Ok((probe_result(&info), whole))
                },
                || {
                    let hello = ready_pool(factory, &settings).ok().and_then(|pool| pool.hello());
                    hello.is_some_and(|hello| hello.has_subtitles())
                },
            )
        },
    )?;
    Ok(probed)
}

/// A probe's answer as the API gives it: the whole of it in camel case, and the figures shown most.
pub(crate) fn probe_result(info: &MediaInfo) -> ProbeResult {
    let video = info.streams.iter().find(|stream| stream.kind == StreamKind::Video);
    ProbeResult {
        info: camel_case(serde_json::to_value(info).unwrap_or_default()),
        duration_ms: info.duration_ms,
        has_video: video.is_some(),
        has_audio: info.streams.iter().any(|stream| stream.kind == StreamKind::Audio),
        width: video.and_then(|stream| stream.width),
        height: video.and_then(|stream| stream.height),
    }
}

/// The keys of `value`'s objects in camel case (`duration_ms` → `durationMs`), as the framework's services name
/// fields. The names of the tags stay as FFmpeg gives them, in lower case (`album_artist`).
fn camel_case(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(fields) => serde_json::Value::Object(
            fields
                .into_iter()
                .map(|(key, value)| {
                    let mut camel = String::with_capacity(key.len());
                    let mut upper = false;
                    for c in key.chars() {
                        if c == '_' {
                            upper = !camel.is_empty();
                        } else if upper {
                            camel.extend(c.to_uppercase());
                            upper = false;
                        } else {
                            camel.push(c);
                        }
                    }
                    let value = if key == "tags" { value } else { camel_case(value) };
                    (camel, value)
                })
                .collect(),
        ),
        serde_json::Value::Array(items) => serde_json::Value::Array(items.into_iter().map(camel_case).collect()),
        other => other,
    }
}

/// The extensions a picture may have, the one asked for first.
fn picture_extensions(asked: &'static str) -> Vec<&'static str> {
    let mut extensions = vec![asked];
    extensions.extend(
        ["jpg", "png", "webp"]
            .into_iter()
            .filter(|extension| *extension != asked),
    );
    extensions
}

/// Whether the helper can encode WebP: none of the shipped builds can (the helper answers a WebP picture
/// `not_available`), so it is refused before a job.
fn encodes_webp(pool: &Pool) -> bool {
    pool.hello()
        .unwrap_or_default()
        .encoders
        .iter()
        .any(|codec| codec.starts_with("libwebp"))
}

fn no_webp() -> JobError {
    JobError::Helper {
        code: "not_available".to_string(),
        message: "the media helper has no WebP encoder".to_string(),
    }
}

/// A frame of `source` (at `at_ms`, else the best of its first seconds) as a picture within `side` by `side`, or the
/// next larger box of [`THUMBNAIL_SIDES`]: asked
/// for as `jpeg` (the default), `png` or `webp` (refused by a helper with no WebP encoder, as the shipped ones are),
/// kept as what the helper made. Made once for the source's version and kept under `media@variant-location`.
///
/// # Errors
///
/// As [`probe`], and a picture not stored.
pub fn thumbnail(
    factory: &ExecutionContextFactory,
    source: &MediaSource,
    at_ms: Option<u64>,
    side: u32,
    format: &str,
) -> Result<StoredMedia, JobError> {
    let settings = MediaSettings::current();
    let (format, asked) = match format {
        "png" => (ImageFormat::Png, "png"),
        "webp" => (ImageFormat::Webp, "webp"),
        _ => (ImageFormat::Jpeg, "jpg"),
    };
    let side = thumbnail_side(side);
    let what = thumbnail_what(side, at_ms, asked);
    let version = resources::source_version(factory, source)?;
    let base = variant_base(&settings.variant_location, &variant_key(&name_key(), &version, &what));
    let store = ResourceStore { factory };
    let mut made_info = None;
    let (got, location) = media().variants.get_or_make(
        &base,
        &picture_extensions(asked),
        &store,
        turn_of(&settings, source),
        || {
            let pool = ready_pool(factory, &settings)?;
            if format == ImageFormat::Webp && !encodes_webp(&pool) {
                return Err(no_webp());
            }
            let input = resources::source_of_version(factory, source, &version)?;
            let at = at_ms.map_or(FrameAt::BestOfMs(BEST_OF_MS), FrameAt::TimeMs);
            let job_base = job_base(factory);
            let (thumbnailed, extension) = jobs_of(&pool, &job_base, &settings, source).thumbnail(
                input,
                at,
                side,
                format,
                |file, extension| store.put(&format!("{base}.{extension}"), file),
            )?;
            made_info = Some(thumbnailed);
            Ok(extension)
        },
    )?;
    Ok(StoredMedia {
        content_type: jobs::content_type_of(extension_of(&location)).to_string(),
        location,
        made: got == Got::Made,
        width: made_info.as_ref().map(|made| made.width),
        height: made_info.as_ref().map(|made| made.height),
        duration_ms: None,
        at_ms: made_info.map(|made| made.at_ms),
    })
}

/// Frames of the film `source` as JPEGs within `side` by `side` (1280 at most), and its length where it says it. Nothing of
/// them is kept.
///
/// # Errors
///
/// As [`probe`]; a file with no picture (`bad_input`), a helper older than this (not available).
pub fn frames(
    factory: &ExecutionContextFactory,
    source: &MediaSource,
    at: &FramesAt,
    side: u32,
) -> Result<(Vec<Look>, Option<u64>), JobError> {
    let settings = MediaSettings::current();
    let version = resources::source_version(factory, source)?;
    let pool = ready_pool(factory, &settings)?;
    if pool.hello().is_some_and(|hello| !hello.has_frames()) {
        return Err(JobError::NotAvailable(
            "the media helper is older than this server and gives no frames; build or install it again".to_string(),
        ));
    }
    let input = resources::source_of_version(factory, source, &version)?;
    let job_base = job_base(factory);
    jobs_of(&pool, &job_base, &settings, source).frames(input, at, side.clamp(1, FRAME_MAX_SIDE))
}

/// The sound of a film or a sound file from `start_ms` to `end_ms`, at most [`SOUND_MOST_MS`] of it, for a model that hears: 16 kHz
/// mono signed 16-bit little-endian samples. Nothing is kept of it.
///
/// # Errors
///
/// The source cannot be read, or the media helper cannot give it (one older than this server never does).
pub fn sound(
    factory: &ExecutionContextFactory,
    source: &MediaSource,
    start_ms: u64,
    end_ms: u64,
) -> Result<Vec<u8>, JobError> {
    let settings = MediaSettings::current();
    let version = resources::source_version(factory, source)?;
    let pool = ready_pool(factory, &settings)?;
    // an older one would give the sound of the whole film
    if pool.hello().is_some_and(|hello| !hello.has_frames()) {
        return Err(JobError::NotAvailable(
            "the media helper is older than this server and gives no part of a sound; build or install it again"
                .to_string(),
        ));
    }
    let input = resources::source_of_version(factory, source, &version)?;
    let job_base = job_base(factory);
    let end_ms = end_ms.min(start_ms.saturating_add(SOUND_MOST_MS));
    jobs_of(&pool, &job_base, &settings, source).sound(input, start_ms, end_ms)
}

/// What a thumbnail is, in its kept name's key: its box, its frame, its picture's extension.
fn thumbnail_what(side: u32, at_ms: Option<u64>, extension: &str) -> String {
    format!(
        "thumbnail\n{side}\n{}\n{extension}",
        at_ms.map_or("best".to_string(), |at| at.to_string())
    )
}

/// What a variant is, in its kept name's key: its preset and parameters.
fn variant_what(preset: &Preset, params: &TranscodeParams) -> String {
    format!(
        "variant\n{}\n{}",
        preset.name(),
        serde_json::to_string(params).unwrap_or_default()
    )
}

/// What a waveform is, in its kept name's key.
fn peaks_what(count: u32) -> String {
    format!("peaks\n{count}")
}

/// Every extension a variant may be kept with: what its maker answers may be any of them (`output_extensions`), or `bin`
/// for an admin's preset of a container it does not name.
const KEPT_EXTENSIONS: [&str; 12] = [
    "webm", "mkv", "mp4", "m4a", "ogg", "mp3", "wav", "flac", "jpg", "png", "webp", "bin",
];

/// The locations under `root` where what `made` names of `version` would be kept, with its failure marks: every
/// extension it may have, and a variant in either web format, as its maker names them (`key` the names' key).
pub(crate) fn kept_locations(root: &str, key: &[u8], version: &variant::SourceVersion, made: &Made<'_>) -> Vec<String> {
    let at = |what: &str, extensions: &[&str]| -> Vec<String> {
        let base = variant_base(root, &variant_key(key, version, what));
        extensions
            .iter()
            .map(|extension| format!("{base}.{extension}"))
            .collect()
    };
    match made {
        Made::Probe => vec![
            probe_cache::location(root, key, version),
            probe_cache::mark_location(root, key, version, probe_cache::WHAT),
        ],
        Made::Thumbnail { side, format } => {
            let asked = match *format {
                "png" => "png",
                "webp" => "webp",
                _ => "jpg",
            };
            at(
                &thumbnail_what(thumbnail_side(*side), None, asked),
                &picture_extensions(asked),
            )
        }
        Made::Variant { preset, params } => {
            let name = preset.trim();
            let preset = match Preset::parse(name) {
                Some(Preset::Admin(_)) | None => Preset::Admin(name.strip_prefix("admin:").unwrap_or(name).to_string()),
                Some(preset) => preset,
            };
            let mut locations = Vec::new();
            for format in [WebFormat::Webm, WebFormat::Mp4] {
                let mut params = transcode_params(params);
                if matches!(preset, Preset::WebVideo | Preset::WebAudio) {
                    params.web_format = Some(format);
                }
                let what = variant_what(&preset, &params);
                locations.extend(at(&what, &KEPT_EXTENSIONS));
                locations.push(probe_cache::mark_location(root, key, version, &what));
            }
            locations.sort();
            locations.dedup();
            locations
        }
        Made::Peaks { count } => at(&peaks_what((*count).clamp(PEAKS_MIN, PEAKS_MAX)), &["json"]),
    }
}

/// Removes the file at `path` when it is a file or a link (the link itself, never what it points at); whether it went.
pub(crate) fn remove_kept_file(path: &std::path::Path) -> bool {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() || meta.file_type().is_symlink() => match std::fs::remove_file(path) {
            Ok(()) => true,
            Err(error) => {
                tracing::warn!("A kept media file {} was not removed: {error}", path.display());
                false
            }
        },
        _ => false,
    }
}

/// Takes away what `made` names of `source`'s current version from `media@variant-location`: the probe, thumbnails,
/// variants and peaks, and their failure marks, by the names their makers give them (an HMAC of the source, its version
/// and what was made, so nothing is listed or matched by pattern); a link is removed, never followed. For a caller that
/// keeps its own copy (a chat file's poster or playable copy) or whose source goes. How many files went; a source not
/// there (so no version to name) is none.
pub fn forget(factory: &ExecutionContextFactory, source: &MediaSource, made: &[Made<'_>]) -> usize {
    let settings = MediaSettings::current();
    let Ok(version) = resources::source_version(factory, source) else {
        return 0;
    };
    let key = name_key();
    let resource = factory.resource();
    let mut removed = 0;
    for item in made {
        for location in kept_locations(&settings.variant_location, &key, &version, item) {
            let local = resource
                .get(&location)
                .ok()
                .and_then(|reference| reference.file_path().map(std::path::Path::to_path_buf))
                .filter(|path| !moqui_lib::vfs::is_from_overlay(path));
            let gone = match local {
                Some(path) => remove_kept_file(&path),
                None => matches!(resource.delete(&location), Ok(true)),
            };
            removed += usize::from(gone);
        }
    }
    removed
}

/// The store of copies without metadata within its limit ([`plain`]): the files removed.
pub(crate) fn sweep_plain_copies(factory: &ExecutionContextFactory) -> usize {
    plain::sweep(factory)
}

/// The extension of a location.
fn extension_of(location: &str) -> &str {
    location.rsplit_once('.').map_or("", |(_, extension)| extension)
}

/// The preset a request names: a built-in (`web-video`, `web-audio`, `voice-ogg`, `phone-wav`, `poster`), or an
/// admin's by its name in the conf (`<name>` or `admin:<name>`); any other is [`JobError::UnknownPreset`].
fn preset_named(factory: &ExecutionContextFactory, name: &str) -> Result<Preset, JobError> {
    let name = name.trim();
    let admin = name.strip_prefix("admin:").unwrap_or(name);
    match Preset::parse(name) {
        Some(Preset::Admin(_)) | None => presets(factory)
            .iter()
            .any(|preset| preset.name == admin)
            .then(|| Preset::Admin(admin.to_string()))
            .ok_or_else(|| JobError::UnknownPreset(name.to_string())),
        Some(preset) => Ok(preset),
    }
}

/// The protocol's parameters of `params`.
fn transcode_params(params: &MediaParams) -> TranscodeParams {
    TranscodeParams {
        max_width: params.max_width,
        max_height: params.max_height,
        video_kbps: params.video_kbps,
        audio_kbps: params.audio_kbps,
        start_ms: params.start_ms,
        end_ms: params.end_ms,
        web_format: None,
        sample_rate: params.sample_rate,
        loudness: params.loudness,
        tags: params.tags.clone(),
        keep_video: false,
        keep_audio: false,
    }
}

/// The extensions what `preset` makes may have, the one expected first (the helper's answer decides which it is):
/// a poster is the helper's JPEG.
fn output_extensions(factory: &ExecutionContextFactory, preset: &Preset, web_format: WebFormat) -> Vec<&'static str> {
    let expected = match (preset, web_format) {
        (Preset::WebVideo, WebFormat::Webm) => "webm",
        (Preset::WebVideo, WebFormat::Mp4) => "mp4",
        (Preset::WebAudio, WebFormat::Webm) => "mp3",
        (Preset::WebAudio, WebFormat::Mp4) => "m4a",
        (Preset::VoiceOgg, _) => "ogg",
        (Preset::PhoneWav, _) => "wav",
        (Preset::Poster, _) => "jpg",
        (Preset::Admin(name), _) => {
            let container = presets(factory)
                .into_iter()
                .find(|preset| &preset.name == name)
                .map(|preset| preset.container)
                .unwrap_or_default();
            jobs::extension_of_container(&container).unwrap_or("bin")
        }
    };
    let mut extensions = vec![expected];
    extensions.extend(
        [
            "webm", "mkv", "mp4", "m4a", "ogg", "mp3", "wav", "flac", "jpg", "png", "webp",
        ]
        .into_iter()
        .filter(|extension| *extension != expected),
    );
    extensions
}

/// The container a `web-video` or `web-audio` is made in: `media@web-format` `mp4` only where the helper encodes
/// H.264 and AAC, else WebM (VP9, Opus) and MP3, which every shipped helper makes (D22).
fn web_format(pool: &Pool, wanted: WebFormat) -> WebFormat {
    let hello = pool.hello().unwrap_or_default();
    let h264 = hello.encodes("libx264") || hello.encoders.iter().any(|codec| codec.starts_with("h264_"));
    if wanted == WebFormat::Mp4 && h264 && hello.encodes("aac") {
        WebFormat::Mp4
    } else {
        WebFormat::Webm
    }
}

/// The preset checked against the helper: an admin's preset the helper did not accept is not available.
fn offered(pool: &Pool, preset: &Preset, params: &TranscodeParams) -> Result<(), JobError> {
    let hello = pool.hello().unwrap_or_default();
    // an older helper would leave them out without a word
    if !params.tags.is_empty() && !hello.takes_tags() {
        return Err(JobError::NotAvailable(
            "the media helper is older than this server and puts no tags into a file; build or install it again"
                .to_string(),
        ));
    }
    if matches!(preset, Preset::Admin(_)) && !hello.presets.iter().any(|name| *name == preset.name()) {
        return Err(JobError::NotAvailable(format!(
            "the media helper did not take the preset {}",
            preset.name()
        )));
    }
    Ok(())
}

/// The variant of `source` made by `preset` with `params`, made once for the source's version and kept under
/// `media@variant-location` as what the helper made; requests for one being made share its job.
///
/// # Errors
///
/// As [`probe`], and a variant not stored.
pub fn variant(
    factory: &ExecutionContextFactory,
    source: &MediaSource,
    preset: &str,
    params: &MediaParams,
) -> Result<StoredMedia, JobError> {
    let settings = MediaSettings::current();
    let plan = variant_plan(factory, &settings, source, preset, params)?;
    let (preset, params, base, extensions) = (&plan.preset, &plan.params, &plan.base, &plan.extensions);
    let store = ResourceStore { factory };
    let mut made_info = None;
    let turn = turn_of(&settings, source);
    let (got, location) = media().variants.get_or_make(base, extensions, &store, turn, || {
        // a file the helper could not read, or a preset it cannot make, is answered so again for a while
        probe_cache::marked(
            &store,
            &plan.mark,
            &probe_cache::scratch(&job_base(factory), "variant-failed"),
            probe_cache::now_ms(),
            || {
                let pool = plan.pool.clone()?;
                offered(&pool, preset, params)?;
                let input = resources::source_of_version(factory, source, &plan.version)?;
                let job_base = job_base(factory);
                let jobs = jobs::Jobs {
                    max_output: preset_most(factory, preset),
                    ..jobs_of(&pool, &job_base, &settings, source)
                };
                let (encoded, extension) = jobs.transcode(
                    input,
                    preset.clone(),
                    params.clone(),
                    extensions[0],
                    |file, extension| store.put(&format!("{base}.{extension}"), file),
                )?;
                made_info = Some(encoded);
                Ok(extension)
            },
        )
    })?;
    Ok(StoredMedia {
        content_type: jobs::content_type_of(extension_of(&location)).to_string(),
        location,
        made: got == Got::Made,
        width: made_info.as_ref().and_then(|made| made.width),
        height: made_info.as_ref().and_then(|made| made.height),
        duration_ms: made_info.and_then(|made| made.duration_ms),
        at_ms: None,
    })
}

/// A variant's preset, parameters, the source's version it is of, name (`base`, without its extension), the extensions
/// it may have, its failure mark's location, and the pool or why there is none.
struct VariantPlan {
    preset: Preset,
    params: TranscodeParams,
    version: variant::SourceVersion,
    base: String,
    extensions: Vec<&'static str>,
    mark: String,
    pool: Result<Arc<Pool>, JobError>,
}

fn variant_plan(
    factory: &ExecutionContextFactory,
    settings: &MediaSettings,
    source: &MediaSource,
    preset: &str,
    params: &MediaParams,
) -> Result<VariantPlan, JobError> {
    let preset = preset_named(factory, preset)?;
    let mut params = transcode_params(params);
    let version = resources::source_version(factory, source)?;
    // the web format is the helper's to allow, so it is decided before the name: a helper with H.264 later makes a new
    // variant rather than taking the WebM one; with no helper a WebM one kept is still answered
    let pool = ready_pool(factory, settings);
    let format = match &pool {
        Ok(pool) => web_format(pool, settings.web_format),
        Err(_) => WebFormat::Webm,
    };
    if matches!(preset, Preset::WebVideo | Preset::WebAudio) {
        params.web_format = Some(format);
    }
    let extensions = output_extensions(factory, &preset, format);
    let what = variant_what(&preset, &params);
    let key = name_key();
    Ok(VariantPlan {
        base: variant_base(&settings.variant_location, &variant_key(&key, &version, &what)),
        mark: probe_cache::mark_location(&settings.variant_location, &key, &version, &what),
        version,
        preset,
        params,
        extensions,
        pool,
    })
}

/// What the variant of `source` by `preset` with `params` is now, with no job run: kept, being made by this server,
/// failed lately in a way a retry would not mend, or not made (with why no helper could make it, when none could).
/// A player asks this before it starts a variant and while it waits for one.
///
/// # Errors
///
/// A preset that is not one, or the source not there.
pub fn variant_state(
    factory: &ExecutionContextFactory,
    source: &MediaSource,
    preset: &str,
    params: &MediaParams,
) -> Result<VariantState, JobError> {
    let settings = MediaSettings::current();
    let plan = variant_plan(factory, &settings, source, preset, params)?;
    let store = ResourceStore { factory };
    for extension in &plan.extensions {
        let location = format!("{}.{extension}", plan.base);
        if store.exists(&location)? {
            return Ok(VariantState::Kept(StoredMedia {
                content_type: jobs::content_type_of(extension).to_string(),
                location,
                ..StoredMedia::default()
            }));
        }
    }
    if media().variants.making(&plan.base) {
        return Ok(VariantState::Making);
    }
    if let Some(failed) = probe_cache::failed_lately(&store, &plan.mark, probe_cache::now_ms()) {
        return Ok(VariantState::Failed(failed));
    }
    Ok(VariantState::Absent(plan.pool.err()))
}

/// `source` made by `preset` with `params` and stored at `output_location` (an export to someone's files, which the
/// caller chose and checked): what the helper made, and the output's content type by the helper's answer.
///
/// # Errors
///
/// As [`probe`], and the file not stored.
pub fn transcode(
    factory: &ExecutionContextFactory,
    source: &MediaSource,
    preset: &str,
    params: &MediaParams,
    output_location: &str,
) -> Result<Transcoded, JobError> {
    let settings = MediaSettings::current();
    let preset = preset_named(factory, preset)?;
    let version = resources::source_version(factory, source)?;
    let pool = ready_pool(factory, &settings)?;
    let mut params = transcode_params(params);
    offered(&pool, &preset, &params)?;
    let format = web_format(&pool, settings.web_format);
    if matches!(preset, Preset::WebVideo | Preset::WebAudio) {
        params.web_format = Some(format);
    }
    let expected = output_extensions(factory, &preset, format)[0];
    let input = resources::source_of_version(factory, source, &version)?;
    let store = ResourceStore { factory };
    let job_base = job_base(factory);
    let jobs = jobs::Jobs {
        max_output: preset_most(factory, &preset),
        ..jobs_of(&pool, &job_base, &settings, source)
    };
    let (encoded, extension) = jobs.transcode(input, preset, params, expected, |file, _| {
        store.put_file(output_location, file)
    })?;
    Ok(Transcoded {
        content_type: jobs::content_type_of(&extension).to_string(),
        bytes: encoded.bytes,
        duration_ms: encoded.duration_ms,
        width: encoded.width,
        height: encoded.height,
        container: encoded.container,
        video_codec: encoded.video_codec,
        audio_codec: encoded.audio_codec,
    })
}

/// A waveform's `count` peaks of `source` (held to 16 to 2,000) and its duration, made once for the source's version
/// and kept under `media@variant-location` like a variant (its keyed name with the count, `.json`), expired by the
/// same sweep; requests for peaks being made share the job.
///
/// # Errors
///
/// As [`probe`], and peaks not stored.
pub fn peaks(factory: &ExecutionContextFactory, source: &MediaSource, count: u32) -> Result<PeaksResult, JobError> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let settings = MediaSettings::current();
    let count = count.clamp(PEAKS_MIN, PEAKS_MAX);
    let version = resources::source_version(factory, source)?;
    let base = variant_base(
        &settings.variant_location,
        &variant_key(&name_key(), &version, &peaks_what(count)),
    );
    let store = ResourceStore { factory };
    let scratch_dir = job_base(factory);
    if let Err(error) = std::fs::create_dir_all(&scratch_dir) {
        tracing::error!(
            "The media job directory {} was not made: {error}",
            scratch_dir.display()
        );
    }
    let scratch = scratch_dir.join(format!(
        "peaks-{}-{}.json",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    let (peaks, duration_ms, made) = variant::peaks_cached(
        &media().variants,
        &base,
        &store,
        &scratch,
        turn_of(&settings, source),
        || {
            let pool = ready_pool(factory, &settings)?;
            let input = resources::source_of_version(factory, source, &version)?;
            let job_base = job_base(factory);
            jobs_of(&pool, &job_base, &settings, source).waveform(input, count)
        },
    )?;
    Ok(PeaksResult {
        peaks,
        duration_ms,
        made,
    })
}

#[cfg(test)]
mod tests;
