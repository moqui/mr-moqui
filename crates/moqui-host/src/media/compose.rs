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

//! A call recording as the helper's `compose` request (plans/archive/Media.md §2.4, docs/interfaces/Media-Helper.md
//! `compose`): its periods in order, each segment placed at its `startOffsetMs`, a person's camera one tile (by
//! participant, its cuts together), a screen share its own, the mix the sound; and for each tile the pictures the
//! server draws ([`super::cards`]): a label of the segment's name and a card of the person. Microphones are not sent:
//! a person is heard in the mix, and has a tile only with a camera or a screen share. A period's length is the end of
//! its last segment; a period with nothing stored is left out. For the sound alone only the mix is sent. Names lose
//! their control characters. No framework here: the files are put in the job's directory by an [`Inputs`], so the
//! tests build a request with no helper; [`compose`] sends the periods in a file of the job (`periods_file`), so a long
//! recording's are not held to a line.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use moqui_core::context::ExecutionContextFactory;
use moqui_media::proto::{
    Command, Compose, FromHelper, JobDirs, Layout, Period, Preset, Progress, Segment, SegmentKind, TranscodeParams,
    WebFormat, MAX_NAME, MAX_TILES,
};

use super::cards;
use super::jobdir::JobDir;
use super::jobs::{self, SourceInput};
use super::pool::{JobError, ProgressFn};
use super::resources::{self, ResourceStore};
use super::settings::MediaSettings;
use super::types::{MediaSource, PartKind, ProgressHook, RecordingExport, Transcoded};

/// Where the request's files go: each source copied once, each picture written, under the job's input directory.
pub(crate) trait Inputs {
    /// The job's copy of the file at `location`: its path.
    fn source(&mut self, location: &str) -> Result<String, JobError>;
    /// A picture written as `name.png`: its path.
    fn picture(&mut self, name: &str, png: &[u8]) -> Result<String, JobError>;
}

/// `text` with its control characters made spaces, trimmed, cut to at most `max` bytes on a character boundary.
pub(crate) fn clean(text: &str, max: usize) -> String {
    let text: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let text = text.trim();
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].trim_end().to_string()
}

/// The most a composed recording may last: its time limit (three times its length and five minutes) stays within a day.
pub const MAX_COMPOSE_MS: u64 = (24 * 3600 * 1000 - 5 * 60 * 1000) / 3;

/// The time limit of a compose of `total_ms`: three times its length and five minutes, at least the job time limit,
/// at most a day.
pub fn compose_time_limit(total_ms: u64, job_timeout: std::time::Duration) -> std::time::Duration {
    let scaled = std::time::Duration::from_millis(total_ms.saturating_mul(3).saturating_add(5 * 60 * 1000));
    scaled.max(job_timeout).min(std::time::Duration::from_secs(24 * 3600))
}

/// How long an export waits in the queue for a helper: its drain tries it again later when it is busy.
const EXPORT_QUEUE_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

fn kind_of(kind: PartKind) -> SegmentKind {
    match kind {
        PartKind::Camera => SegmentKind::Camera,
        PartKind::Screen => SegmentKind::Screen,
        PartKind::Audio => SegmentKind::Audio,
        PartKind::Mix => SegmentKind::Mix,
    }
}

/// The helper's request for `export`, its files put by `inputs`.
pub(crate) fn request(
    export: &RecordingExport,
    inputs: &mut dyn Inputs,
    dirs: JobDirs,
    output: String,
    preset: Preset,
    params: TranscodeParams,
) -> Result<Compose, JobError> {
    let mut sources: HashMap<String, String> = HashMap::new();
    let mut label_paths: HashMap<String, String> = HashMap::new();
    let mut card_paths: HashMap<String, String> = HashMap::new();
    let layout = if export.screen_large {
        Layout::ScreenLarge
    } else {
        Layout::Grid
    };
    let mut periods = Vec::new();
    for period in &export.periods {
        // the sound alone: the mix; a video: the cameras, the screen shares and the mix (microphones are in the mix)
        let parts: Vec<_> = period
            .parts
            .iter()
            .filter(|part| part.kind == PartKind::Mix || (!export.audio_only && part.kind != PartKind::Audio))
            .collect();
        let mut tiles: Vec<(String, bool)> = Vec::new();
        for part in &parts {
            if part.kind != PartKind::Mix {
                let who = part.participant.clone().unwrap_or_else(|| part.name.clone());
                let tile = (who, part.kind == PartKind::Screen);
                if !tiles.contains(&tile) {
                    tiles.push(tile);
                }
            }
        }
        if tiles.len() > MAX_TILES {
            return Err(JobError::Refused(format!(
                "a period has {} people with a camera or a screen share, over the {MAX_TILES} a video lays out",
                tiles.len()
            )));
        }
        let duration_ms = parts
            .iter()
            .map(|part| part.start_offset_ms.saturating_add(part.duration_ms))
            .max()
            .unwrap_or(0);
        if duration_ms == 0 {
            continue;
        }
        let mut segments = Vec::with_capacity(parts.len());
        for part in parts {
            let input = match sources.get(&part.location) {
                Some(path) => path.clone(),
                None => {
                    let path = inputs.source(&part.location)?;
                    sources.insert(part.location.clone(), path.clone());
                    path
                }
            };
            let name = clean(&part.name, MAX_NAME);
            let who = clean(part.participant.as_deref().unwrap_or(&part.name), MAX_NAME);
            let (label, avatar) = if part.kind == PartKind::Mix || export.audio_only {
                (None, None)
            } else {
                let label = match label_paths.get(&name) {
                    Some(path) => path.clone(),
                    None => {
                        let path = inputs.picture(&format!("label-{}", label_paths.len()), &cards::label_png(&name))?;
                        label_paths.insert(name.clone(), path.clone());
                        path
                    }
                };
                let card = match card_paths.get(&who) {
                    Some(path) => path.clone(),
                    None => {
                        let person = part.participant.as_ref().and_then(|id| export.people.get(id));
                        let person_name = person.map_or_else(
                            || name.split(" · ").next().unwrap_or(&name).to_string(),
                            |person| clean(&person.name, MAX_NAME),
                        );
                        let png = cards::card_png(&person_name, person.and_then(|person| person.avatar.as_deref()));
                        let path = inputs.picture(&format!("card-{}", card_paths.len()), &png)?;
                        card_paths.insert(who.clone(), path.clone());
                        path
                    }
                };
                (Some(label), Some(card))
            };
            segments.push(Segment {
                input,
                kind: kind_of(part.kind),
                name,
                start_offset_ms: part.start_offset_ms,
                duration_ms: part.duration_ms,
                label,
                avatar,
                participant: Some(who),
            });
        }
        periods.push(Period {
            duration_ms,
            layout,
            segments,
        });
    }
    if periods.is_empty() {
        return Err(JobError::Refused(if export.audio_only {
            "the recording has no mixed sound to export".to_string()
        } else {
            "the recording has nothing stored to compose".to_string()
        }));
    }
    Ok(Compose {
        dirs,
        periods,
        audio: None,
        width: export.width / 2 * 2,
        height: export.height / 2 * 2,
        frame_rate: None,
        periods_file: None,
        preset,
        params,
        output,
    })
}

/// The job's directory as [`Inputs`]: each source copied in (`source-<n>.<extension>`), each picture written.
struct DirInputs<'a> {
    factory: &'a ExecutionContextFactory,
    dir: &'a JobDir,
    max_input: u64,
    copied: usize,
    /// The caller's cancel, checked before each file is copied in.
    cancel: Option<&'a AtomicBool>,
}

fn cancelled() -> JobError {
    JobError::Helper {
        code: "cancelled".to_string(),
        message: "the job was cancelled before it started".to_string(),
    }
}

impl Inputs for DirInputs<'_> {
    fn source(&mut self, location: &str) -> Result<String, JobError> {
        if self.cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed)) {
            return Err(cancelled());
        }
        let name = format!("source-{}", self.copied);
        self.copied += 1;
        let source = MediaSource {
            location: location.to_string(),
            ..MediaSource::default()
        };
        match resources::source_input(self.factory, &source, self.max_input)? {
            SourceInput::File(path) => self.dir.copy_in_as(&path, &name),
            SourceInput::Stream {
                mut reader, extension, ..
            } => self.dir.spool_as(&mut reader, &name, &extension),
        }
    }

    fn picture(&mut self, name: &str, png: &[u8]) -> Result<String, JobError> {
        self.dir.spool_as(&mut &png[..], name, "png")
    }
}

/// A call recording composed into one video (`web-video`: WebM, VP9 and Opus; MP4 where asked and the helper has
/// H.264 and AAC), or its mixed sound alone (`web-audio`: MP3, or M4A), stored at `output_location` (the caller chose
/// and checked it), streamed from the job's directory. Every source is copied into the job's directory once a helper is
/// free, with the free disk space for them all checked first, and the periods go in a file of the job. `progress`
/// hears the job's progress, and setting `cancel` cancels it, in the queue, between the files copied in, or at the
/// helper's next progress. The job waits in the queue at most a minute (its caller tries it again later), and its
/// time limit is three times the recording's length and five minutes, at least `media@job-timeout-seconds`, at most a
/// day; a recording too long for that is refused. A file over `max_bytes` (the room left in its drive) is refused
/// before it is stored. What was made.
///
/// # Errors
///
/// Not available (or no H.264 and AAC for an MP4), busy, too long, too many people, a source not found or too large,
/// no disk space, cancelled, over `max_bytes`, or the job's failure.
pub fn compose(
    factory: &ExecutionContextFactory,
    export: &RecordingExport,
    output_location: &str,
    progress: Option<ProgressHook>,
    cancel: Option<Arc<AtomicBool>>,
    max_bytes: Option<u64>,
) -> Result<Transcoded, JobError> {
    let total_ms: u64 = export
        .periods
        .iter()
        .map(|period| {
            period
                .parts
                .iter()
                .map(|part| part.start_offset_ms.saturating_add(part.duration_ms))
                .max()
                .unwrap_or(0)
        })
        .fold(0u64, u64::saturating_add);
    if total_ms > MAX_COMPOSE_MS {
        return Err(JobError::Refused(format!(
            "the recording is over the {} hours a compose may last",
            MAX_COMPOSE_MS / 3_600_000
        )));
    }
    let settings = MediaSettings::current();
    let time_limit = compose_time_limit(total_ms, settings.job_timeout);
    let pool = super::ready_pool(factory, &settings)?;
    let wanted = if export.mp4 { WebFormat::Mp4 } else { WebFormat::Webm };
    let format = super::web_format(&pool, wanted);
    if format != wanted {
        return Err(JobError::NotAvailable(
            "the media helper has no H.264 and AAC encoders for an MP4".to_string(),
        ));
    }
    let preset = if export.audio_only {
        Preset::WebAudio
    } else {
        Preset::WebVideo
    };
    let params = TranscodeParams {
        web_format: Some(format),
        ..TranscodeParams::default()
    };
    let extension = super::output_extensions(factory, &preset, format)[0];
    // the disk the copies take, each source once
    let mut locations: Vec<&str> = export
        .periods
        .iter()
        .flat_map(|period| &period.parts)
        .filter(|part| part.kind == PartKind::Mix || (!export.audio_only && part.kind != PartKind::Audio))
        .map(|part| part.location.as_str())
        .collect();
    locations.sort_unstable();
    locations.dedup();
    let mut total = 0u64;
    for location in &locations {
        let source = MediaSource {
            location: (*location).to_string(),
            ..MediaSource::default()
        };
        total = total.saturating_add(resources::source_version(factory, &source)?.size.unwrap_or(0));
    }
    let base = super::job_base(factory);
    let max_input = settings.max_input_bytes();
    let heard: Option<ProgressFn> = progress.map(|hook| {
        let heard: ProgressFn = Arc::new(move |line: &Progress| hook(line.fraction.unwrap_or(0.0)));
        heard
    });
    let mut asked = String::new();
    let flag = cancel.clone();
    let (dir, answer) = pool.run_cancellable(
        EXPORT_QUEUE_WAIT,
        &base,
        |root| {
            if jobs::free_bytes(root).is_some_and(|free| free < total.saturating_add(jobs::DISK_MARGIN)) {
                return Err(JobError::NoSpace);
            }
            let dir = JobDir::new(root, max_input)?.writing_at_most(jobs::composed_most(total_ms));
            asked = dir.output("recording", extension);
            let mut inputs = DirInputs {
                factory,
                dir: &dir,
                max_input,
                copied: 0,
                cancel: flag.as_deref(),
            };
            let mut request = request(export, &mut inputs, dir.dirs(), asked.clone(), preset, params)?;
            // the periods in a file of the job, so a long recording's are not held to a line
            let periods = serde_json::to_vec(&request.periods)
                .map_err(|error| JobError::Failed(format!("the periods were not written: {error}")))?;
            request.periods_file = Some(dir.spool_as(&mut &periods[..], "periods", "json")?);
            request.periods = Vec::new();
            Ok((dir, Command::Compose(request)))
        },
        heard,
        cancel,
        Some(time_limit),
    )?;
    let FromHelper::Encoded(made) = answer else {
        return Err(JobError::Failed(format!(
            "the media helper answered a {} the job did not ask for",
            answer.type_name()
        )));
    };
    let file = dir.take_output(&made.output, &asked)?;
    let bytes = std::fs::metadata(&file).map_or(made.bytes, |meta| meta.len());
    if max_bytes.is_some_and(|most| bytes > most) {
        return Err(JobError::Refused(format!(
            "the composed file of {bytes} bytes is over the room left where it goes"
        )));
    }
    let actual = jobs::extension_of_container(&made.container)
        .or_else(|| jobs::sniff(&file))
        .unwrap_or(extension);
    ResourceStore { factory }.put_file(output_location, &file)?;
    Ok(Transcoded {
        content_type: jobs::content_type_of(actual).to_string(),
        bytes: made.bytes,
        duration_ms: made.duration_ms,
        width: made.width,
        height: made.height,
        container: made.container,
        video_codec: made.video_codec,
        audio_codec: made.audio_codec,
    })
}

#[cfg(test)]
#[path = "compose_tests.rs"]
mod tests;
