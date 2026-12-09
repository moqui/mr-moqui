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

//! A call recording as the helper's `compose` request (plans/Media.md §2.4, docs/interfaces/Media-Helper.md
//! `compose`): its periods in order, each segment placed at its `startOffsetMs`, a person's camera and microphone one
//! tile (by participant), a screen share its own, the mix the sound; and for each tile the pictures the server draws
//! ([`super::cards`]): a label of the segment's name and a card of the person. A period's length is the end of its
//! last segment; a period with nothing stored is left out. For the sound alone only the mix is sent. No framework here:
//! the files are put in the job's directory by an [`Inputs`], so the tests build a request with no helper.

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use moqui_core::context::ExecutionContextFactory;
use moqui_media::proto::{
    Command, Compose, FromHelper, JobDirs, Layout, Period, Preset, Progress, Segment, SegmentKind, TranscodeParams,
    WebFormat, MAX_NAME,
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

/// `text` cut to at most `max` bytes on a character boundary.
fn cut(text: &str, max: usize) -> String {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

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
        let parts: Vec<_> = period
            .parts
            .iter()
            .filter(|part| !export.audio_only || part.kind == PartKind::Mix)
            .collect();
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
            let who = part.participant.clone().unwrap_or_else(|| part.name.clone());
            let (label, avatar) = if part.kind == PartKind::Mix || export.audio_only {
                (None, None)
            } else {
                let label = match label_paths.get(&part.name) {
                    Some(path) => path.clone(),
                    None => {
                        let path =
                            inputs.picture(&format!("label-{}", label_paths.len()), &cards::label_png(&part.name))?;
                        label_paths.insert(part.name.clone(), path.clone());
                        path
                    }
                };
                let card = match card_paths.get(&who) {
                    Some(path) => path.clone(),
                    None => {
                        let person = part.participant.as_ref().and_then(|id| export.people.get(id));
                        let name = person.map_or_else(
                            || part.name.split(" · ").next().unwrap_or(&part.name).to_string(),
                            |person| person.name.clone(),
                        );
                        let png = cards::card_png(&name, person.and_then(|person| person.avatar.as_deref()));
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
                name: cut(&part.name, MAX_NAME),
                start_offset_ms: part.start_offset_ms,
                duration_ms: part.duration_ms,
                label,
                avatar,
                participant: Some(cut(&who, MAX_NAME)),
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
}

impl Inputs for DirInputs<'_> {
    fn source(&mut self, location: &str) -> Result<String, JobError> {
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
/// and checked it). Every source is copied into the job's directory once a helper is free, with the free disk space
/// for them all checked first; `progress` hears the job's progress, and setting `cancel` cancels it. The job waits in
/// the queue up to the job time limit: it is run asynchronously by its caller. What was made.
///
/// # Errors
///
/// Not available (or no H.264 and AAC for an MP4), busy, a source not found or too large, no disk space, cancelled, or
/// the job's failure.
pub fn compose(
    factory: &ExecutionContextFactory,
    export: &RecordingExport,
    output_location: &str,
    progress: Option<ProgressHook>,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<Transcoded, JobError> {
    let settings = MediaSettings::current();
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
        .filter(|part| !export.audio_only || part.kind == PartKind::Mix)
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
    let (dir, answer) = pool.run_cancellable(
        settings.job_timeout,
        &base,
        |root| {
            if jobs::free_bytes(root).is_some_and(|free| free < total.saturating_add(jobs::DISK_MARGIN)) {
                return Err(JobError::NoSpace);
            }
            let dir = JobDir::new(root, max_input)?;
            asked = dir.output("recording", extension);
            let mut inputs = DirInputs {
                factory,
                dir: &dir,
                max_input,
                copied: 0,
            };
            let request = request(export, &mut inputs, dir.dirs(), asked.clone(), preset, params)?;
            Ok((dir, Command::Compose(request)))
        },
        heard,
        cancel,
    )?;
    let FromHelper::Encoded(made) = answer else {
        return Err(JobError::Failed(format!(
            "the media helper answered a {} the job did not ask for",
            answer.type_name()
        )));
    };
    let file = dir.take_output(&made.output, &asked)?;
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
