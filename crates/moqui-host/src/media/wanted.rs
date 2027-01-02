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

//! What a player waits for (`prepare#WebVideo`, `prepare#Subtitles`; docs/interfaces/Media-Helper.md, "What a player waits
//! for"): a film made into one that every browser plays, which takes minutes or hours, and the subtitles inside a film, for which
//! all of it is read once.
//!
//! - **Never made in the request.** Who asks is answered that it is being made, how far it is, and whether it waits its turn;
//!   and asks again. One job makes it for all who ask. What it makes is a variant ([`super::variant`]), kept as the others are.
//! - **A few at a time.** `media@conversions` pictures of films are coded anew at once, fewer than there are helpers, so that a
//!   small picture or a length does not wait for a film; the others wait in their order. A film that keeps its picture, and
//!   needs a sound alone, waits for none of them.
//! - **Broken off when nobody waits.** Each ask counts. Without one for `media@conversion-idle-minutes` the job is cancelled, and
//!   what it had made goes.
//! - **As little as is needed.** A picture or a sound that the player can play is kept as it is, where a web container holds
//!   it: a film with another sound is ready in the time of reading it. If the helper cannot, all of it is converted.
//! - **A failure** is answered again for a while ([`probe_cache`]): six hours for what the file is to blame for, else ten minutes.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use moqui_core::context::{framework_thread, ExecutionContext, ExecutionContextFactory};
use moqui_media::proto::{MediaInfo, Preset, StreamKind, TranscodeParams, WebFormat};

use super::pool::{JobError, ProgressFn};
use super::resources::{self, ResourceStore};
use super::settings::MediaSettings;
use super::types::{MediaParams, MediaSource, StoredMedia, VariantState, Wanted};
use super::variant::{variant_base, variant_key, SourceVersion, VariantStore};
use super::{jobs, lock, probe_cache};

/// The things being made or waiting at a time, and those of one user.
const MOST: usize = 16;
const MOST_OF_USER: usize = 4;
/// How long a failure that is not the file's own is answered again.
const FAILED_FOR: Duration = Duration::from_secs(10 * 60);
/// The longest that a film is converted: a slow server takes hours for a long one.
const LONGEST: Duration = Duration::from_secs(24 * 3600);
/// The extensions a converted film may have, and what the lines of its subtitles are kept as.
const FILMS: [&str; 3] = ["webm", "mp4", "mkv"];
const LINES: &str = "lines";

/// One that is being made.
struct One {
    who: String,
    /// Its picture is coded anew, which takes one of the few places of conversions.
    is_coded: bool,
    /// Its turn in the order of asking.
    number: u64,
    asked: Instant,
    fraction: Option<f32>,
    is_begun: bool,
    cancel: Arc<AtomicBool>,
}

#[derive(Default)]
struct Now {
    ones: HashMap<String, One>,
    next: u64,
}

/// What is being made in this process, by its place in the store of variants; and what failed lately.
#[derive(Default)]
pub(super) struct Wanting {
    now: Mutex<Now>,
    changed: Condvar,
    failed: Mutex<HashMap<String, (Instant, JobError)>>,
}

impl Wanting {
    /// What is being made at `base`, of which this is an ask: how far it is, and whether it waits its turn.
    fn state(&self, base: &str) -> Option<VariantState> {
        let mut now = lock(&self.now);
        let one = now.ones.get_mut(base)?;
        one.asked = Instant::now();
        Some(VariantState::Wanted(Wanted {
            fraction: one.fraction,
            is_waiting: !one.is_begun,
        }))
    }

    /// Takes the making of `base` for `who`: what is to cancel it, or none when it is being made.
    fn take(&self, base: &str, who: &str, is_coded: bool) -> Result<Option<Arc<AtomicBool>>, JobError> {
        let mut now = lock(&self.now);
        if now.ones.contains_key(base) {
            return Ok(None);
        }
        if now.ones.len() >= MOST || now.ones.values().filter(|one| one.who == who).count() >= MOST_OF_USER {
            return Err(JobError::Busy);
        }
        now.next += 1;
        let cancel = Arc::new(AtomicBool::new(false));
        let one = One {
            who: who.to_string(),
            is_coded,
            number: now.next,
            asked: Instant::now(),
            fraction: None,
            is_begun: false,
            cancel: Arc::clone(&cancel),
        };
        now.ones.insert(base.to_string(), one);
        Ok(Some(cancel))
    }

    /// One whose picture was to be kept, and is coded anew after all, takes its turn as the others do.
    fn is_coded_after_all(&self, base: &str) {
        if let Some(one) = lock(&self.now).ones.get_mut(base) {
            if !one.is_coded {
                (one.is_coded, one.is_begun, one.fraction) = (true, false, None);
            }
        }
    }

    /// Waits until fewer than `most` pictures of films are being coded and none that asked before waits, or until nobody asked for
    /// `idle`, or `stops`.
    fn wait_turn(&self, base: &str, most: usize, idle: Duration, stops: impl Fn() -> bool) -> Result<(), JobError> {
        let mut now = lock(&self.now);
        loop {
            let Some(one) = now.ones.get(base) else {
                return Err(cancelled());
            };
            if one.asked.elapsed() >= idle || stops() {
                return Err(cancelled());
            }
            let (is_coded, number) = (one.is_coded, one.number);
            let coded = || now.ones.values().filter(|one| one.is_coded);
            let at_work = coded().filter(|one| one.is_begun).count();
            let is_first = !coded().any(|one| !one.is_begun && one.number < number);
            if one.is_begun || !is_coded || (at_work < most && is_first) {
                if let Some(one) = now.ones.get_mut(base) {
                    one.is_begun = true;
                }
                self.changed.notify_all();
                return Ok(());
            }
            let waited = self.changed.wait_timeout(now, Duration::from_secs(1));
            now = waited.unwrap_or_else(PoisonError::into_inner).0;
        }
    }

    /// How far it is; and its job is cancelled when nobody asked for `idle`.
    fn went(&self, base: &str, fraction: Option<f32>, idle: Duration) {
        if let Some(one) = lock(&self.now).ones.get_mut(base) {
            one.fraction = fraction.or(one.fraction);
            if one.asked.elapsed() >= idle {
                one.cancel.store(true, Ordering::Relaxed);
            }
        }
    }

    fn done(&self, base: &str, outcome: Result<(), JobError>) {
        lock(&self.now).ones.remove(base);
        self.changed.notify_all();
        let Err(error) = outcome else { return };
        if matches!(error, JobError::Busy | JobError::NotFound) || error.reason_code() == "cancelled" {
            return;
        }
        let mut failed = lock(&self.failed);
        failed.retain(|_, (at, _)| at.elapsed() < FAILED_FOR);
        failed.insert(base.to_string(), (Instant::now(), error));
    }

    fn failed_lately(&self, base: &str) -> Option<JobError> {
        let failed = lock(&self.failed);
        let (at, error) = failed.get(base)?;
        (at.elapsed() < FAILED_FOR).then(|| error.clone())
    }
}

fn cancelled() -> JobError {
    JobError::Helper {
        code: "cancelled".to_string(),
        message: "nobody waits for it any more".to_string(),
    }
}

/// The making of one, given back when it ends, whatever way.
struct Turn {
    base: String,
    outcome: Option<Result<(), JobError>>,
}

impl Drop for Turn {
    fn drop(&mut self) {
        let stopped = || Err(JobError::Failed("the job stopped".to_string()));
        super::media()
            .wanting
            .done(&self.base, self.outcome.take().unwrap_or_else(stopped));
    }
}

/// What is wanted of a film.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum What {
    /// One that a browser plays, its picture or its sound as they are where the player can play them.
    Film {
        keep_video: bool,
        keep_audio: bool,
    },
    Subtitles,
}

/// Where it is kept, without its extension, and the mark of its failure.
struct Place {
    base: String,
    mark: String,
    extensions: Vec<&'static str>,
}

fn place(settings: &MediaSettings, version: &SourceVersion, what: &str, extensions: &[&'static str]) -> Place {
    let key = super::name_key();
    Place {
        base: variant_base(&settings.variant_location, &variant_key(&key, version, what)),
        mark: probe_cache::mark_location(&settings.variant_location, &key, version, what),
        extensions: extensions.to_vec(),
    }
}

/// `source` as a film that a browser plays; with `keep_video` or `keep_audio` that part as it is coded, which the player said
/// it can play. It is where it is kept, or being made, which `start` begins, or why there is none.
///
/// # Errors
///
/// The source not found, or too many things being made (`busy`).
pub fn web_video(
    factory: &Arc<ExecutionContextFactory>,
    source: &MediaSource,
    keep_video: bool,
    keep_audio: bool,
    start: bool,
) -> Result<VariantState, JobError> {
    wanted(factory, source, What::Film { keep_video, keep_audio }, start)
}

/// The text subtitles inside `source`, all of its tracks, as [`web_video`]: lines of `moqui-media`'s `SubtitleCue`, which
/// `read#Subtitles` reads.
///
/// # Errors
///
/// As [`web_video`].
pub fn subtitles(
    factory: &Arc<ExecutionContextFactory>,
    source: &MediaSource,
    start: bool,
) -> Result<VariantState, JobError> {
    wanted(factory, source, What::Subtitles, start)
}

fn wanted(
    factory: &Arc<ExecutionContextFactory>,
    source: &MediaSource,
    what: What,
    start: bool,
) -> Result<VariantState, JobError> {
    let settings = MediaSettings::current();
    let version = resources::source_version(factory, source)?;
    let place = match what {
        What::Film {
            keep_video: false,
            keep_audio: false,
        } => {
            // the same that get#MediaVariant makes and answers
            let plan = super::variant_plan(factory, &settings, source, "web-video", &MediaParams::default())?;
            Place {
                base: plan.base,
                mark: plan.mark,
                extensions: plan.extensions,
            }
        }
        What::Film { keep_video, keep_audio } => place(
            &settings,
            &version,
            &format!("kept film\n{keep_video}\n{keep_audio}"),
            &FILMS,
        ),
        What::Subtitles => place(&settings, &version, "subtitles", &[LINES]),
    };
    let store = ResourceStore { factory };
    for extension in &place.extensions {
        let location = format!("{}.{extension}", place.base);
        if store.exists(&location)? {
            return Ok(VariantState::Kept(StoredMedia {
                content_type: jobs::content_type_of(extension).to_string(),
                location,
                ..StoredMedia::default()
            }));
        }
    }
    let wanting = &super::media().wanting;
    if let Some(state) = wanting.state(&place.base) {
        return Ok(state);
    }
    let failed = wanting
        .failed_lately(&place.base)
        .or_else(|| probe_cache::failed_lately(&store, &place.mark, probe_cache::now_ms()));
    if let Some(failed) = failed {
        return Ok(VariantState::Failed(failed));
    }
    let pool = super::ready_pool(factory, &settings).and_then(|pool| {
        let is_older = pool.hello().is_some_and(|hello| !hello.has_subtitles());
        if is_older && what == What::Subtitles {
            return Err(JobError::NotAvailable(
                "the media helper is older than this server and takes no subtitles out of a film; build or install it again"
                    .to_string(),
            ));
        }
        Ok(pool)
    });
    // no read tool of an agent starts one: it is work on another thread that writes, which the read fence would not see
    if let (Err(_), _) | (_, false) = (&pool, start && !moqui_core::entity::fence::active()) {
        return Ok(VariantState::Absent(pool.err()));
    }
    let who = moqui_core::user::current_user_id().ok().flatten().unwrap_or_default();
    let Some(cancel) = wanting.take(&place.base, &who, matches!(what, What::Film { keep_video: false, .. }))? else {
        return Ok(VariantState::Making);
    };
    let turn = Turn {
        base: place.base.clone(),
        outcome: None,
    };
    let making = Making {
        factory: Arc::clone(factory),
        source: source.clone(),
        settings,
        version,
        place,
        who,
        cancel,
    };
    let spawned = std::thread::Builder::new()
        .name("moqui-media-wanted".to_string())
        .spawn(framework_thread(move || {
            let mut turn = turn;
            let factory = Arc::clone(&making.factory);
            let context = factory.new_context();
            let _entered = context.enter();
            // the caller's access to the file is checked before
            let _authz = context.disable_authz();
            let outcome = making.make(what);
            if let Err(error) = &outcome {
                tracing::warn!("A media file was not made ready for a player: {}", error.message());
            }
            turn.outcome = Some(outcome);
        }));
    match spawned {
        Ok(_) => Ok(VariantState::Wanted(Wanted::default())),
        Err(error) => Err(JobError::Failed(format!("no thread for the media job: {error}"))),
    }
}

/// All that a job needs on its thread.
struct Making {
    factory: Arc<ExecutionContextFactory>,
    source: MediaSource,
    settings: MediaSettings,
    version: SourceVersion,
    place: Place,
    who: String,
    cancel: Arc<AtomicBool>,
}

impl Making {
    fn make(&self, what: What) -> Result<(), JobError> {
        let base = &self.place.base;
        let store = ResourceStore { factory: &self.factory };
        self.wait_turn()?;
        let marked = || {
            probe_cache::marked(
                &store,
                &self.place.mark,
                &probe_cache::scratch(&super::job_base(&self.factory), "wanted-failed"),
                probe_cache::now_ms(),
                || self.run(what, &store),
            )
        };
        let made = super::media()
            .variants
            .get_or_make(base, &self.place.extensions, &store, LONGEST, marked);
        made.map(|_| ())
    }

    fn wait_turn(&self) -> Result<(), JobError> {
        let stops = || ExecutionContext::with_current(|ec| ec.factory().is_shutting_down()).unwrap_or(false);
        super::media().wanting.wait_turn(
            &self.place.base,
            self.settings.films_at_once(),
            self.settings.conversion_idle,
            stops,
        )
    }

    /// Before the picture is coded anew, which was to be kept.
    fn codes_picture(&self) -> Result<(), JobError> {
        super::media().wanting.is_coded_after_all(&self.place.base);
        self.wait_turn()
    }

    /// Runs the job, and stores what it made: the extension of that.
    fn run(&self, what: What, store: &ResourceStore<'_>) -> Result<String, JobError> {
        let pool = super::ready_pool(&self.factory, &self.settings)?;
        let jobs_base = super::job_base(&self.factory);
        let (base, idle) = (self.place.base.clone(), self.settings.conversion_idle);
        let progress: ProgressFn = Arc::new(move |progress| {
            super::media().wanting.went(&base, progress.fraction, idle);
        });
        let jobs = || jobs::Jobs {
            // nobody holds a request for it
            queue_wait: LONGEST,
            who: Some(self.who.clone()),
            progress: Some(Arc::clone(&progress)),
            cancel: Some(Arc::clone(&self.cancel)),
            time_limit: Some(LONGEST),
            ..super::jobs_of(&pool, &jobs_base, &self.settings, &self.source)
        };
        let input = || resources::source_of_version(&self.factory, &self.source, &self.version);
        let put =
            |file: &std::path::Path, extension: &str| store.put(&format!("{}.{extension}", self.place.base), file);
        let (keep_video, keep_audio) = match what {
            What::Subtitles => {
                jobs().subtitles(input()?, |file| put(file, LINES))?;
                return Ok(LINES.to_string());
            }
            What::Film { keep_video, keep_audio } => (keep_video, keep_audio),
        };
        if (keep_video || keep_audio) && pool.hello().is_some_and(|hello| hello.has_subtitles()) {
            let (info, _) = jobs().probe_told(input()?)?;
            if let Some(params) = kept(&info, keep_video, keep_audio) {
                if !params.keep_video {
                    self.codes_picture()?;
                }
                let bytes = input()?.source.len();
                let jobs = jobs::Jobs {
                    max_output: Some(super::plain::most(bytes).max(jobs::transcoded_most(bytes))),
                    room: if keep_video {
                        super::plain::most(bytes).saturating_mul(2)
                    } else {
                        0
                    },
                    ..jobs()
                };
                match jobs.transcode(input()?, Preset::WebVideo, params, "webm", put) {
                    Ok((_, extension)) => return Ok(extension),
                    // the container did not take it after all, or it is damaged where it is copied
                    Err(error) if ["unsupported", "badInput"].contains(&error.reason_code()) => {
                        tracing::info!(
                            "A film is converted whole, as its streams are not kept: {}",
                            error.message()
                        );
                    }
                    Err(error) => return Err(error),
                }
            }
        }
        let params = TranscodeParams {
            web_format: Some(super::web_format(&pool, self.settings.web_format)),
            ..TranscodeParams::default()
        };
        super::offered(&pool, &Preset::WebVideo, &params)?;
        self.codes_picture()?;
        let (_, extension) = jobs().transcode(input()?, Preset::WebVideo, params, "webm", put)?;
        Ok(extension)
    }
}

/// The transcode that keeps what is asked of a film's streams, in the container that holds them; none where neither is
/// held.
fn kept(info: &MediaInfo, keep_video: bool, keep_audio: bool) -> Option<TranscodeParams> {
    let codec = |kind| {
        let stream = info.streams.iter().find(|stream| stream.kind == kind);
        stream.map_or("", |stream| stream.codec.as_str())
    };
    let (video, audio) = (codec(StreamKind::Video), codec(StreamKind::Audio));
    let is_mp4 = keep_video && ["h264", "hevc", "av1", "vp9"].contains(&video);
    let keep_video = is_mp4 || (keep_video && video == "vp8");
    let sounds: &[&str] = if is_mp4 {
        &["aac", "mp3", "opus", "flac", "ac3", "eac3"]
    } else {
        &["opus", "vorbis"]
    };
    let keep_audio = keep_audio && sounds.contains(&audio);
    (keep_video || keep_audio).then(|| TranscodeParams {
        web_format: Some(if is_mp4 { WebFormat::Mp4 } else { WebFormat::Webm }),
        keep_video,
        keep_audio,
        ..TranscodeParams::default()
    })
}

#[cfg(test)]
#[path = "wanted_tests.rs"]
mod tests;
