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

//! A media job from its source to its stored output (plans/archive/Media.md §2.2 "Files in and out"): a helper held first (a
//! caller refused `busy` or waiting in the queue copies nothing, so the disk the jobs take is bounded by the workers),
//! then the job's directories made under that helper's root with the free disk space checked, the source given to the
//! helper in windows ([`super::window`]; copied in for one that reads none), the command run, the output the helper names
//! checked and handed to the caller's store under the kind its bytes say it is, and the directories removed, done or
//! failed. No framework here: the source is a [`ByteSource`], the store a closure, so the tests run it on the fake
//! helper.

use std::io::Read;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use moqui_core::resource::source::ByteSource;
use moqui_media::proto::{
    Command, Encoded, FrameAt, Frames, FromHelper, ImageFormat, MediaInfo, Pcm, Preset, Probe, Strip, Subtitles,
    Thumbnail, Thumbnailed, Transcode, TranscodeParams, Waveform, MAX_SUBTITLES_BYTES, MAX_WINDOW, PCM_RATE,
};

use super::jobdir::{too_large, JobDir};
use super::pool::{Held, JobError, Pool, ProgressFn, Turn};
use super::types::{FramesAt, Look};
use super::window::LocalFile;

/// The disk a job leaves free beyond its input, for its output and the server's own.
pub(crate) const DISK_MARGIN: u64 = 256 * 1024 * 1024;

/// The disk left free while a job runs: one that writes past it is ended.
pub(crate) const DISK_FLOOR: u64 = 64 * 1024 * 1024;
/// The most a job writes that makes a picture, or answers figures alone.
const PICTURE_MOST: u64 = 64 * 1024 * 1024;

/// The most a transcode writes of a source of `input` bytes: four times it and 1 GiB, so a long recording kept small
/// (speech of ten hours in 100 MB) is made whole in any preset's rate.
pub(crate) fn transcoded_most(input: u64) -> u64 {
    input.saturating_mul(4).saturating_add(1024 * 1024 * 1024)
}

/// The most a compose of `total_ms` writes: 1 MiB for each second, twice what 1080p takes, and 1 GiB.
pub(crate) fn composed_most(total_ms: u64) -> u64 {
    (total_ms / 1000)
        .saturating_mul(1024 * 1024)
        .saturating_add(1024 * 1024 * 1024)
}

/// A job's source: its bytes, one version of them, and its extension (the helper's demuxers read the content, the
/// extension is a hint).
pub(crate) struct SourceInput {
    pub source: Arc<dyn ByteSource>,
    pub extension: String,
}

impl SourceInput {
    /// The local file at `path`, as it is now ([`LocalFile`]).
    pub(crate) fn file(path: &Path) -> Result<SourceInput, JobError> {
        let extension = path.extension().unwrap_or_default().to_string_lossy();
        Ok(SourceInput {
            source: Arc::new(LocalFile::open(path)?),
            extension: extension.into_owned(),
        })
    }
}

/// The free bytes of the file system `path` is on, where it can be read (Unix); none elsewhere, and the check is
/// passed over.
pub(crate) fn free_bytes(path: &Path) -> Option<u64> {
    #[cfg(unix)]
    {
        let stat = rustix::fs::statvfs(path).ok()?;
        Some(stat.f_bavail.saturating_mul(stat.f_frsize))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

/// The jobs of a pool, their directories under each helper's root (`base` for a pool with none).
pub(crate) struct Jobs<'a> {
    pub pool: &'a Pool,
    pub base: &'a Path,
    /// The most bytes of a source that is copied, for a helper that reads no windows.
    pub max_input: u64,
    /// The longest a caller waits in the queue for a helper.
    pub queue_wait: Duration,
    /// The user the job is for, whose jobs take a part of the queue only ([`Turn`]).
    pub who: Option<String>,
    /// The most a transcode writes, where an administrator's preset says it; else what the source's size allows.
    pub max_output: Option<u64>,
    /// The disk a transcode is to have beside the margin, for one whose output is as large as its source.
    pub room: u64,
    pub progress: Option<ProgressFn>,
    /// Once set the job is cancelled, in the queue too.
    pub cancel: Option<Arc<AtomicBool>>,
    /// The job's time limit in place of the pool's.
    pub time_limit: Option<Duration>,
    /// The free bytes under a root; [`free_bytes`] but in the tests.
    pub free: fn(&Path) -> Option<u64>,
}

impl Jobs<'_> {
    /// The source copied without its metadata, handed to `store` with the extension of what the helper made, before the job's
    /// directory goes. The copy is as large as its source, whatever that is, and the disk has to have room for it here and
    /// in the store.
    pub(crate) fn strip(
        &self,
        input: SourceInput,
        store: impl FnOnce(&Path, &str) -> Result<(), JobError>,
    ) -> Result<(), JobError> {
        let most = super::plain::most(input.source.len());
        let mut asked = String::new();
        let (dir, answer) = self.run_writing(input, most, most.saturating_mul(2), |dir, path| {
            asked = dir.output("plain", "");
            Command::Strip(Strip {
                dirs: dir.dirs(),
                input: path,
                output: asked.clone(),
            })
        })?;
        let FromHelper::Encoded(made) = answer else {
            return Err(unexpected(&answer));
        };
        let file = dir.take_output(&made.output, &asked)?;
        let extension = extension_of_container(&made.container)
            .ok_or_else(|| JobError::Refused("the media helper's copy is in no container it may be in".to_string()))?;
        store(&file, extension)
    }

    /// The subtitles inside the source that are text, handed to `store` before the job's directory goes.
    pub(crate) fn subtitles(
        &self,
        input: SourceInput,
        store: impl FnOnce(&Path) -> Result<(), JobError>,
    ) -> Result<(), JobError> {
        let mut asked = String::new();
        let (dir, answer) = self.run(
            input,
            |_| MAX_SUBTITLES_BYTES + PICTURE_MOST,
            |dir, path| {
                asked = dir.output("subtitles", "");
                Command::Subtitles(Subtitles {
                    dirs: dir.dirs(),
                    input: path,
                    output: asked.clone(),
                })
            },
        )?;
        let FromHelper::Encoded(made) = answer else {
            return Err(unexpected(&answer));
        };
        store(&dir.take_output(&made.output, &asked)?)
    }

    /// Runs the command `command` builds from the job's directory and its source's path, its source given in windows, or
    /// copied in under the held helper's root for a helper that reads none: the job's directory (removed when dropped)
    /// and the helper's answer. The job writes at most what `most` says of the source's size, one over `max_input` counted
    /// as that.
    fn run(
        &self,
        input: SourceInput,
        most: impl FnOnce(u64) -> u64,
        command: impl FnOnce(&JobDir, String) -> Command,
    ) -> Result<(JobDir, FromHelper), JobError> {
        let most = most(input.source.len().min(self.max_input));
        self.run_writing(input, most, 0, command)
    }

    /// [`Jobs::run`] for a job that writes at most `most`, for which the disk is to have `room` beside the margin.
    fn run_writing(
        &self,
        input: SourceInput,
        most: u64,
        room: u64,
        command: impl FnOnce(&JobDir, String) -> Command,
    ) -> Result<(JobDir, FromHelper), JobError> {
        let size = input.source.len();
        let copies = |windows: bool| {
            if !windows && size > self.max_input {
                return Err(too_large(self.max_input));
            }
            Ok(())
        };
        // said before a wait in the queue where it is known, and again of the helper held
        copies(self.pool.hello().is_none_or(|hello| hello.reads_windows()))?;
        self.pool.run_cancellable(
            Turn {
                wait: self.queue_wait,
                who: self.who.clone(),
            },
            self.base,
            |held: &Held<'_>| {
                copies(held.reads_windows)?;
                let taken = if held.reads_windows {
                    u64::from(MAX_WINDOW)
                } else {
                    size
                };
                if (self.free)(held.root)
                    .is_some_and(|free| free < taken.saturating_add(room).saturating_add(DISK_MARGIN))
                {
                    return Err(JobError::NoSpace);
                }
                let mut dir = JobDir::new(held.root, self.max_input)?.writing_at_most(most);
                let path = if held.reads_windows {
                    dir.give_windows(input)?
                } else {
                    dir.copy_in(input, "input")?
                };
                let command = command(&dir, path);
                Ok((dir, command))
            },
            self.progress.clone(),
            self.cancel.clone(),
            self.time_limit,
        )
    }

    /// What the source is.
    #[cfg(test)]
    pub(crate) fn probe(&self, input: SourceInput) -> Result<MediaInfo, JobError> {
        self.probe_told(input).map(|(info, _)| info)
    }

    /// What the source is, and whether the helper that said so tells all a probe has: one that knows subtitles also tells
    /// what a browser is asked of a stream, and one before it does not.
    pub(crate) fn probe_told(&self, input: SourceInput) -> Result<(MediaInfo, bool), JobError> {
        let whole = std::cell::Cell::new(false);
        let (_dir, answer) = self.run(
            input,
            |_| PICTURE_MOST,
            |dir, path| {
                let dirs = dir.dirs();
                let says_all = self.pool.hello().is_some_and(|hello| hello.has_subtitles());
                whole.set(dirs.windowed.is_some() && says_all);
                Command::Probe(Probe { dirs, input: path })
            },
        )?;
        match answer {
            FromHelper::Probed(probed) => Ok((probed.info, whole.get())),
            other => Err(unexpected(&other)),
        }
    }

    /// The source's audio as `count` peaks (each 0 to 255, evenly over the file) and its duration.
    pub(crate) fn waveform(&self, input: SourceInput, count: u32) -> Result<(Vec<u8>, u64), JobError> {
        let (_dir, answer) = self.run(
            input,
            |_| PICTURE_MOST,
            |dir, path| {
                Command::Waveform(Waveform {
                    dirs: dir.dirs(),
                    input: path,
                    peaks: count,
                })
            },
        )?;
        match answer {
            FromHelper::Peaks(peaks) => Ok((peaks.peaks, peaks.duration_ms.unwrap_or(0))),
            other => Err(unexpected(&other)),
        }
    }

    /// A frame of the source as a picture within `side` by `side`, handed to `store` with the extension its bytes
    /// say it is (`jpg`, `png`, `webp`) before the job's directory goes. What the helper said, and that extension.
    pub(crate) fn thumbnail(
        &self,
        input: SourceInput,
        at: FrameAt,
        side: u32,
        format: ImageFormat,
        store: impl FnOnce(&Path, &str) -> Result<(), JobError>,
    ) -> Result<(Thumbnailed, String), JobError> {
        let asked_extension = match format {
            ImageFormat::Webp => "webp",
            ImageFormat::Jpeg => "jpg",
            ImageFormat::Png => "png",
        };
        let mut asked = String::new();
        let (dir, answer) = self.run(
            input,
            |_| PICTURE_MOST,
            |dir, path| {
                asked = dir.output("thumbnail", asked_extension);
                Command::Thumbnail(Thumbnail {
                    dirs: dir.dirs(),
                    input: path,
                    at,
                    max_width: side,
                    max_height: side,
                    format,
                    output: asked.clone(),
                })
            },
        )?;
        let FromHelper::Thumbnailed(made) = answer else {
            return Err(unexpected(&answer));
        };
        let file = dir.take_output(&made.output, &asked)?;
        let extension = sniff(&file)
            .ok_or_else(|| JobError::Refused("the media helper's picture is not a JPEG, PNG or WebP".to_string()))?;
        store(&file, extension)?;
        Ok((made, extension.to_string()))
    }

    /// Frames of the source as JPEGs within `side` by `side`, and its length where it says it.
    pub(crate) fn frames(
        &self,
        input: SourceInput,
        at: &FramesAt,
        side: u32,
    ) -> Result<(Vec<Look>, Option<u64>), JobError> {
        let (times_ms, count, start_ms, end_ms) = match at {
            FramesAt::Times(times) => (times.clone(), 0, None, None),
            FramesAt::Even {
                count,
                start_ms,
                end_ms,
            } => (Vec::new(), *count, *start_ms, *end_ms),
        };
        let mut asked = String::new();
        let (dir, answer) = self.run(
            input,
            |_| PICTURE_MOST,
            |dir, path| {
                asked = dir.output("frames", "");
                Command::Frames(Frames {
                    dirs: dir.dirs(),
                    input: path,
                    times_ms,
                    count,
                    start_ms,
                    end_ms,
                    max_width: side,
                    max_height: side,
                    output: asked.clone(),
                })
            },
        )?;
        let FromHelper::Framed(made) = answer else {
            return Err(unexpected(&answer));
        };
        let file = dir.take_output(&made.output, &asked)?;
        let refused = |why: &str| JobError::Refused(format!("the media helper's frames {why}"));
        let size = std::fs::metadata(&file)
            .map_err(|_| refused("could not be read"))?
            .len();
        if size > PICTURE_MOST {
            return Err(refused("are more than a job may write"));
        }
        let all = std::fs::read(&file).map_err(|_| refused("could not be read"))?;
        let mut rest = all.as_slice();
        let mut looks = Vec::with_capacity(made.frames.len());
        for frame in &made.frames {
            let bytes = usize::try_from(frame.bytes)
                .ok()
                .and_then(|length| rest.split_off(..length))
                .filter(|bytes| bytes.starts_with(&[0xff, 0xd8, 0xff]))
                .ok_or_else(|| refused("are not the JPEGs it says"))?;
            looks.push(Look {
                at_ms: frame.at_ms,
                width: frame.width,
                height: frame.height,
                bytes: bytes.to_vec(),
            });
        }
        Ok((looks, made.duration_ms))
    }

    /// The sound of the source from `start_ms` to `end_ms`, as 16 kHz mono signed 16-bit little-endian samples.
    pub(crate) fn sound(&self, input: SourceInput, start_ms: u64, end_ms: u64) -> Result<Vec<u8>, JobError> {
        let bytes_in = |ms: u64| ms.saturating_mul(u64::from(PCM_RATE) * 2) / 1000;
        // a second more than is asked, as a codec's last frame may go past the end
        let most = bytes_in(end_ms.saturating_sub(start_ms).saturating_add(1000));
        let mut asked = String::new();
        let (dir, answer) = self.run(
            input,
            |_| most,
            |dir, path| {
                asked = dir.output("sound", "pcm");
                Command::Pcm(Pcm {
                    dirs: dir.dirs(),
                    input: path,
                    start_ms: Some(start_ms),
                    end_ms: Some(end_ms),
                    output: asked.clone(),
                })
            },
        )?;
        let FromHelper::Encoded(made) = answer else {
            return Err(unexpected(&answer));
        };
        let file = dir.take_output(&made.output, &asked)?;
        let refused = |why: &str| JobError::Refused(format!("the media helper's sound {why}"));
        let size = std::fs::metadata(&file)
            .map_err(|_| refused("could not be read"))?
            .len();
        if size > most {
            return Err(refused("is longer than what was asked"));
        }
        let mut samples = std::fs::read(&file).map_err(|_| refused("could not be read"))?;
        samples.truncate(samples.len() & !1);
        Ok(samples)
    }

    /// The source made into `preset`'s output, asked for as `extension`, handed to `store` with the extension the
    /// helper's answer (its container) or the file's bytes say it is, before the job's directory goes. What the helper
    /// said, and that extension.
    pub(crate) fn transcode(
        &self,
        input: SourceInput,
        preset: Preset,
        params: TranscodeParams,
        extension: &str,
        store: impl FnOnce(&Path, &str) -> Result<(), JobError>,
    ) -> Result<(Encoded, String), JobError> {
        let mut asked = String::new();
        let size = input.source.len().min(self.max_input);
        let most = self.max_output.unwrap_or_else(|| transcoded_most(size));
        let (dir, answer) = self.run_writing(input, most, self.room, |dir, path| {
            asked = dir.output("output", extension);
            Command::Transcode(Transcode {
                dirs: dir.dirs(),
                input: path,
                preset,
                params,
                output: asked.clone(),
            })
        })?;
        let FromHelper::Encoded(made) = answer else {
            return Err(unexpected(&answer));
        };
        let file = dir.take_output(&made.output, &asked)?;
        let actual = extension_of_container(&made.container)
            .or_else(|| sniff(&file))
            .unwrap_or(extension)
            .to_string();
        store(&file, &actual)?;
        Ok((made, actual))
    }
}

/// The extension of a muxer's name as the helper reports it (`webm`, `matroska,webm`, `mp4`, `jpeg`).
pub(crate) fn extension_of_container(container: &str) -> Option<&'static str> {
    Some(match container.trim().to_ascii_lowercase().as_str() {
        "webm" | "matroska,webm" => "webm",
        "matroska" | "mkv" => "mkv",
        "mp4" | "mov" | "mov,mp4,m4a,3gp,3g2,mj2" => "mp4",
        "ipod" | "m4a" => "m4a",
        "ogg" | "opus" | "oga" => "ogg",
        "mp3" => "mp3",
        "wav" => "wav",
        "flac" => "flac",
        "jpeg" | "jpg" | "mjpeg" | "image2" => "jpg",
        "png" | "apng" => "png",
        "webp" => "webp",
        _ => return None,
    })
}

/// The kind of a file by its first bytes, as an extension: a picture, or a container the presets make.
pub(crate) fn sniff(path: &Path) -> Option<&'static str> {
    let mut head = [0u8; 12];
    let mut file = std::fs::File::open(path).ok()?;
    let read = file.read(&mut head).ok()?;
    let head = &head[..read];
    Some(match head {
        [0xff, 0xd8, 0xff, ..] => "jpg",
        [0x89, b'P', b'N', b'G', ..] => "png",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P'] => "webp",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'A', b'V', b'E'] => "wav",
        [0x1a, 0x45, 0xdf, 0xa3, ..] => "webm",
        [_, _, _, _, b'f', b't', b'y', b'p', ..] => "mp4",
        [b'O', b'g', b'g', b'S', ..] => "ogg",
        [b'f', b'L', b'a', b'C', ..] => "flac",
        [b'I', b'D', b'3', ..] => "mp3",
        [0xff, second, ..] if second & 0xe0 == 0xe0 => "mp3",
        _ => return None,
    })
}

/// The content type of an extension of [`sniff`] and [`extension_of_container`].
pub(crate) fn content_type_of(extension: &str) -> &'static str {
    match extension {
        "jpg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "mp4" => "video/mp4",
        "m4a" => "audio/mp4",
        "ogg" => "audio/ogg",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        _ => "application/octet-stream",
    }
}

fn unexpected(line: &FromHelper) -> JobError {
    JobError::Failed(format!(
        "the media helper answered a {} the job did not ask for",
        line.type_name()
    ))
}
