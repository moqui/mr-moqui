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

//! What a chat file's media are, worked out over [`Ops`] (the resource facade and the media jobs, or a test's fake):
//! a voice note kept as Ogg Opus, a sound's length and waveform, a video's length, size and poster, and a variant a
//! browser plays of AMR or 3GP. Each step that fails is logged and the next goes on; the file stays as it came.

use base64::Engine;

use crate::media::{JobError, PeaksResult, ProbeResult, StoredMedia, Transcoded};

/// The peaks a chat sound keeps: enough bars for a message's player, and 88 characters of base64.
pub(crate) const PEAK_COUNT: u32 = 64;
/// The box a video's poster fits in: twice the room's widest picture.
pub(crate) const POSTER_SIDE: u32 = 640;
/// The longest sound whose waveform is read in process, and the longest voice note kept as Ogg Opus: a voice note is
/// at most ten minutes (Chat.qvue VOICE_MAX_MS); a longer recording is kept as an ordinary sound, its waveform the
/// media helper's.
pub(crate) const IN_PROCESS_SECONDS: usize = 15 * 60;
/// [`IN_PROCESS_SECONDS`] in milliseconds.
const VOICE_MAX_MS: u64 = IN_PROCESS_SECONDS as u64 * 1000;

/// The resources and media jobs the steps use.
pub(crate) trait Ops {
    fn read(&self, location: &str) -> Option<Vec<u8>>;
    /// The bytes of a file, without reading it.
    fn size(&self, location: &str) -> Option<u64>;
    fn write(&self, location: &str, bytes: &[u8]) -> Result<(), String>;
    fn delete(&self, location: &str);
    fn probe(&self, location: &str) -> Result<ProbeResult, JobError>;
    /// A frame of a video as a JPEG within [`POSTER_SIDE`], kept under `media@variant-location`.
    fn poster(&self, location: &str) -> Result<StoredMedia, JobError>;
    fn variant(&self, location: &str, preset: &str) -> Result<StoredMedia, JobError>;
    fn transcode(&self, location: &str, preset: &str, output: &str) -> Result<Transcoded, JobError>;
    fn peaks(&self, location: &str, count: u32) -> Result<PeaksResult, JobError>;
    /// A WebM's Opus as Ogg Opus, and its length, in process (moqui-audio, a build with it).
    fn remux_webm(&self, bytes: &[u8]) -> Result<(Vec<u8>, u64), String>;
    /// A WAV's or Ogg Opus file's peaks and length, in process.
    fn waveform(&self, bytes: &[u8], count: u32) -> Result<(Vec<u8>, u64), String>;
}

/// A chat file to work on.
#[derive(Clone, Debug, Default)]
pub(crate) struct File {
    pub(crate) id: String,
    pub(crate) location: String,
    pub(crate) file_name: String,
    pub(crate) content_type: String,
    /// Where what is made of it goes: its folder under the chat root, `<root>/<room>/<attachment>` (a file put over XMPP
    /// lies under the upload root, so never beside it).
    pub(crate) folder: String,
    /// A voice note recorded in the room: kept as Ogg Opus.
    pub(crate) voice_note: bool,
    /// Only what is done in process, as during an upload: no media helper job (a WebM voice note remuxed, a WAV's or
    /// Ogg Opus file's waveform); the rest is the job after the commit.
    pub(crate) in_process_only: bool,
}

/// A file made beside the chat file: where, and its bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Derived {
    pub(crate) location: String,
    pub(crate) size: u64,
}

/// What a chat file's media are.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Media {
    /// The voice note as Ogg Opus, in place of what was uploaded (its location, name and bytes).
    pub(crate) converted: Option<(Derived, String)>,
    pub(crate) duration_ms: Option<u64>,
    pub(crate) width: Option<u32>,
    pub(crate) height: Option<u32>,
    /// The waveform's peaks as base64.
    pub(crate) peaks: Option<String>,
    pub(crate) poster: Option<Derived>,
    pub(crate) variant: Option<Derived>,
}

impl Media {
    /// The bytes of the poster and the variant, which count against the day's limit.
    pub(crate) fn derived_size(&self) -> u64 {
        self.poster
            .iter()
            .chain(&self.variant)
            .map(|derived| derived.size)
            .sum()
    }
}

fn extension(name: &str) -> String {
    name.rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .unwrap_or_default()
}

fn mime(content_type: &str) -> String {
    content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

/// A sound, by its type or its name.
pub(crate) fn is_sound(file_name: &str, content_type: &str) -> bool {
    let mime = mime(content_type);
    mime.starts_with("audio/")
        || (!mime.starts_with("video/")
            && matches!(
                extension(file_name).as_str(),
                "mp3" | "m4a" | "aac" | "ogg" | "opus" | "oga" | "wav" | "flac" | "amr" | "weba"
            ))
}

/// A video, by its type or its name.
pub(crate) fn is_video(file_name: &str, content_type: &str) -> bool {
    let mime = mime(content_type);
    mime.starts_with("video/")
        || (!mime.starts_with("audio/")
            && matches!(
                extension(file_name).as_str(),
                "mp4" | "m4v" | "mov" | "mkv" | "avi" | "webm" | "3gp" | "3g2"
            ))
}

/// The preset of the variant a browser plays, for a sound or a video it cannot (AMR, 3GP: what MMS brings,
/// docs/interfaces/SMS.md).
pub(crate) fn variant_preset(file_name: &str, content_type: &str) -> Option<&'static str> {
    let mime = mime(content_type);
    let extension = extension(file_name);
    if matches!(mime.as_str(), "video/3gpp" | "video/3gpp2") || matches!(extension.as_str(), "3gp" | "3g2") {
        return Some(if mime.starts_with("audio/") {
            "web-audio"
        } else {
            "web-video"
        });
    }
    if matches!(
        mime.as_str(),
        "audio/amr" | "audio/amr-wb" | "audio/3gpp" | "audio/3gpp2"
    ) || extension == "amr"
    {
        return Some("web-audio");
    }
    None
}

/// Ogg with Opus in it, by its first bytes.
pub(crate) fn is_ogg_opus(bytes: &[u8]) -> bool {
    let head = bytes.get(..96).unwrap_or(bytes);
    bytes.starts_with(b"OggS") && head.windows(8).any(|window| window == b"OpusHead")
}

fn is_webm(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0x1A, 0x45, 0xDF, 0xA3])
}

/// A voice note's name as Ogg: its own with `.ogg` in place of its extension.
fn ogg_name(file_name: &str) -> String {
    let stem = file_name.rsplit_once('.').map_or(file_name, |(stem, _)| stem).trim();
    let stem = if stem.is_empty() { "voice note" } else { stem };
    format!("{stem}.ogg")
}

/// The voice note `bytes` of `file` as Ogg Opus: remuxed here from WebM, else (not [`File::in_process_only`]) made by
/// the media helper (`voice-ogg`: Safari's MP4 and AAC). None when it is Ogg Opus already, longer than
/// [`IN_PROCESS_SECONDS`] (kept as an ordinary sound), or neither worked, which leaves it as it came.
fn voice_as_ogg(ops: &dyn Ops, file: &File, bytes: &[u8]) -> Option<(Derived, Vec<u8>)> {
    if is_ogg_opus(bytes) {
        return None;
    }
    let mut name = ogg_name(&file.file_name);
    if name == file.file_name {
        name = format!("{}.voice.ogg", name.trim_end_matches(".ogg"));
    }
    let target = format!("{}/{name}", file.folder);
    if is_webm(bytes) {
        match ops.remux_webm(bytes) {
            Ok((_, duration_ms)) if duration_ms > VOICE_MAX_MS => {
                tracing::info!(
                    "Chat voice note {} is longer than a voice note: kept as a sound",
                    file.id
                );
                return None;
            }
            Ok((ogg, _)) => match ops.write(&target, &ogg) {
                Ok(()) => {
                    let size = ogg.len() as u64;
                    return Some((Derived { location: target, size }, ogg));
                }
                Err(why) => tracing::warn!("Chat voice note {}: its Ogg Opus was not written: {why}", file.id),
            },
            Err(why) => tracing::info!("Chat voice note {}: its WebM was not remuxed: {why}", file.id),
        }
    }
    if file.in_process_only {
        return None;
    }
    // a recording longer than a voice note stays as it came, an ordinary sound
    match ops.probe(&file.location) {
        Ok(probed) if probed.duration_ms.is_some_and(|duration| duration > VOICE_MAX_MS) => {
            tracing::info!(
                "Chat voice note {} is longer than a voice note: kept as a sound",
                file.id
            );
            return None;
        }
        Ok(_) => {}
        Err(error) => {
            tracing::info!("Chat voice note {} kept as it came: {}", file.id, error.message());
            return None;
        }
    }
    match ops.transcode(&file.location, "voice-ogg", &target) {
        Ok(_) => match ops.read(&target).filter(|ogg| is_ogg_opus(ogg)) {
            Some(ogg) => {
                let size = ogg.len() as u64;
                Some((Derived { location: target, size }, ogg))
            }
            None => {
                tracing::warn!(
                    "Chat voice note {}: the media helper's Ogg Opus does not read; kept as it came",
                    file.id
                );
                ops.delete(&target);
                None
            }
        },
        Err(error) => {
            tracing::info!("Chat voice note {} kept as it came: {}", file.id, error.message());
            None
        }
    }
}

/// A copy beside the chat file of `stored` (a poster or a variant under `media@variant-location`), named
/// `<file name>.<suffix>.<its extension>`, when it fits in `left`.
fn copy_beside(ops: &dyn Ops, file: &File, stored: &StoredMedia, suffix: &str, left: Option<u64>) -> Option<Derived> {
    let size = ops.size(&stored.location)?;
    if left.is_some_and(|left| size > left) {
        tracing::warn!(
            "Chat file {}: its {suffix} of {size} bytes is past the {} left of the day's limit",
            file.id,
            left.unwrap_or(0)
        );
        return None;
    }
    let bytes = ops.read(&stored.location)?;
    let extension = extension(&stored.location);
    let name = &file.file_name;
    let location = format!("{}/{name}.{suffix}.{extension}", file.folder);
    match ops.write(&location, &bytes) {
        Ok(()) => Some(Derived { location, size }),
        Err(why) => {
            tracing::warn!("Chat file {}: its {suffix} was not written: {why}", file.id);
            None
        }
    }
}

fn peaks_text(peaks: &[u8]) -> Option<String> {
    (!peaks.is_empty()).then(|| base64::engine::general_purpose::STANDARD.encode(peaks))
}

/// The media of `file`, with at most `left` bytes made beside it (a poster, a variant); none when it is neither a sound
/// nor a video. With [`File::in_process_only`] only what is done here (a WebM voice note remuxed, a WAV's or Ogg Opus
/// file's waveform), never a media helper job. Every step that fails is logged and left out.
pub(crate) fn process(ops: &dyn Ops, file: &File, left: Option<u64>) -> Media {
    let mut media = Media::default();
    let sound = is_sound(&file.file_name, &file.content_type);
    let video = !sound && is_video(&file.file_name, &file.content_type);
    if !sound && !video {
        return media;
    }
    let mut current = file.clone();
    if sound {
        let mut bytes = ops.read(&file.location);
        if file.voice_note {
            if let Some((converted, ogg)) = bytes.as_deref().and_then(|bytes| voice_as_ogg(ops, file, bytes)) {
                let name = converted
                    .location
                    .rsplit_once('/')
                    .map_or("", |(_, name)| name)
                    .to_string();
                current.location = converted.location.clone();
                current.file_name = name.clone();
                current.content_type = "audio/ogg".to_string();
                media.converted = Some((converted, name));
                bytes = Some(ogg);
            }
        }
        let in_process = bytes.as_deref().map(|bytes| ops.waveform(bytes, PEAK_COUNT));
        // the helper reads the file itself: its job waits with none of it held here
        drop(bytes);
        match in_process {
            Some(Ok((peaks, duration_ms))) => {
                media.peaks = peaks_text(&peaks);
                media.duration_ms = Some(duration_ms);
            }
            _ if file.in_process_only => {}
            _ => match ops.peaks(&current.location, PEAK_COUNT) {
                Ok(made) => {
                    media.peaks = peaks_text(&made.peaks);
                    media.duration_ms = Some(made.duration_ms).filter(|duration| *duration > 0);
                }
                Err(error) => tracing::debug!("Chat file {}: no waveform: {}", file.id, error.message()),
            },
        }
    }
    if file.in_process_only {
        return media;
    }
    if video {
        match ops.probe(&file.location) {
            Ok(probed) => {
                media.duration_ms = probed.duration_ms;
                media.width = probed.width;
                media.height = probed.height;
            }
            Err(error) => tracing::debug!("Chat file {}: not probed: {}", file.id, error.message()),
        }
        match ops.poster(&file.location) {
            Ok(stored) => media.poster = copy_beside(ops, file, &stored, "poster", left),
            Err(error) => tracing::debug!("Chat file {}: no poster: {}", file.id, error.message()),
        }
    }
    if let Some(preset) = variant_preset(&file.file_name, &file.content_type) {
        let left = left.map(|left| left.saturating_sub(media.derived_size()));
        match ops.variant(&file.location, preset) {
            Ok(stored) => media.variant = copy_beside(ops, file, &stored, "play", left),
            Err(error) => tracing::debug!("Chat file {}: no playable variant: {}", file.id, error.message()),
        }
    }
    media
}
