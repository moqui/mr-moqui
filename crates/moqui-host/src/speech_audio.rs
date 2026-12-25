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

//! A file's audio as speech to text reads a whole recording (plans/archive/Machine-Learning.md §2.9, "Made from a
//! file"; plans/archive/Media.md §2.5), `org.moqui.call.SpeechServices.prepare#SpeechAudio`: a WAV or an Ogg Opus file is read
//! in process as it is; any other audio or video goes through the media helper, which makes a 16 kHz mono WAV of its
//! sound (`phone-wav` at 16 kHz, its loudness made even) at a temporary location the caller removes; with no helper
//! (none installed, `media@enabled` false, a build without the `media` feature) it is refused `notAvailable`, as
//! phone audio's uploads are (Voicemail.js `convertUpload`). In every build: the helper's part answers not available
//! where it is not built.
//!
//! Speech to text reads what it transcribes into memory, so what it is given is held to a byte cap
//! (`calls/transcript@max-file-mb`): a file's type is told from its first bytes and its size from its stat, never by
//! reading it; a WAV or Ogg Opus file over the cap goes through the helper too, whose WAV is cut at the length that fits
//! (and at `maxSeconds`); one still over it, or with no helper, is refused `tooLarge`.

use std::collections::BTreeMap;

use moqui_core::context::ExecutionContextFactory;
use moqui_core::entity::EntityFacade;
use moqui_core::extension::RustServiceFn;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::{is_empty, to_plain_string, Value};

use crate::media::{JobError, MediaParams, MediaSource};

moqui_core::extension::submit! {
    moqui_core::extension::Extension {
        features: &[],
        register_services,
        ..moqui_core::extension::Extension::EMPTY
    }
}

fn register_services(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    moqui_core::rust_service!(map, prepare_speech_audio)?;
    moqui_core::rust_service!(map, drain_recording_transcripts)?;
    moqui_core::rust_service!(map, drain_file_transcripts)?;
    Ok(())
}

/// `drain#RecordingTranscripts`: wakes the drain that makes the call recordings' transcripts
/// ([`crate::media::drain::TRANSCRIPTS`]), started on a thread of its own when it is not running; answers at once. Only
/// for a caller with authorization disabled (CallTranscriptServices, after a transcript is asked for, and the hourly
/// `expire#Recordings`).
fn drain_recording_transcripts(
    _parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    Ok(wake_drain(crate::media::drain::wake_transcripts))
}

/// `drain#FileTranscripts`: wakes the drain that makes the transcripts of files in Files
/// ([`crate::media::drain::FILE_TRANSCRIPTS`]), as [`drain_recording_transcripts`] does the recordings'. Only for a
/// caller with authorization disabled (`transcribe#File` after its commit, the hourly `expire#Recordings`).
fn drain_file_transcripts(
    _parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    Ok(wake_drain(crate::media::drain::wake_file_transcripts))
}

/// A transcripts' drain woken by `wake`, for a caller with authorization disabled; `notAllowed` for any other.
fn wake_drain(wake: fn(&std::sync::Arc<ExecutionContextFactory>)) -> BTreeMap<String, Value> {
    let factory = moqui_core::context::ExecutionContext::with_current(|ec| {
        ec.authz_disabled().then(|| std::sync::Arc::clone(ec.factory()))
    })
    .flatten();
    let Some(factory) = factory else {
        moqui_core::context::ExecutionContext::with_current(|ec| {
            ec.message().add_error(
                "The transcripts' drain is woken only by the transcript services (authorization disabled)".to_string(),
            );
        });
        return BTreeMap::from([("reasonCode".to_string(), Value::string("notAllowed"))]);
    };
    wake(&factory);
    BTreeMap::new()
}

/// The rate speech to text hears a recording at.
pub(crate) const SPEECH_RATE: u32 = 16_000;
/// The preset the helper makes the sound with: 16-bit PCM WAV, mono, at [`SPEECH_RATE`].
pub(crate) const PRESET: &str = "phone-wav";
/// Where the helper's WAVs wait for the transcription; the caller removes each, `expire#MediaVariants` does not.
const TEMP_ROOT: &str = "runtime://tmp/speech-audio";
/// The file names read in process when their bytes say WAV or Ogg Opus.
const IN_PROCESS_EXTENSIONS: [&str; 4] = ["wav", "ogg", "opus", "oga"];
/// The first bytes read to tell a file's type.
const HEAD_BYTES: usize = 96;
/// The bytes a second of the helper's WAV takes: 16-bit mono at [`SPEECH_RATE`].
const WAV_BYTES_PER_SECOND: u64 = SPEECH_RATE as u64 * 2;
/// `calls/transcript@max-file-mb` when it is empty or not a number.
pub(crate) const DEFAULT_MAX_FILE_MB: u64 = 256;
/// The longest sound made when the caller does not say: four hours.
const DEFAULT_MAX_SECONDS: u64 = 4 * 3_600;

/// What preparing is held to: the most bytes speech to text is given, and the longest sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Limits {
    pub max_bytes: u64,
    pub max_seconds: u64,
}

impl Limits {
    /// The cap of `calls/transcript@max-file-mb` (at least 1 MiB) and `max_seconds` (four hours when 0).
    pub(crate) fn of_setting(max_file_mb: &str, max_seconds: u64) -> Limits {
        let mb = max_file_mb
            .trim()
            .parse::<u64>()
            .ok()
            .filter(|mb| *mb > 0)
            .unwrap_or(DEFAULT_MAX_FILE_MB);
        Limits {
            max_bytes: mb.saturating_mul(1024 * 1024),
            max_seconds: if max_seconds == 0 {
                DEFAULT_MAX_SECONDS
            } else {
                max_seconds
            },
        }
    }

    /// The longest sound the helper makes: `max_seconds`, or less when its WAV would pass the cap.
    fn helper_seconds(self) -> u64 {
        self.max_seconds
            .min(self.max_bytes.saturating_sub(64) / WAV_BYTES_PER_SECOND)
            .max(1)
    }
}

/// The audio the caller transcribes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Prepared {
    pub location: String,
    pub media_type: &'static str,
    /// Made by the helper: the caller removes it once transcribed.
    pub temporary: bool,
}

/// Why there is no audio to transcribe: the service's `reasonCode` and a fixed text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refusal {
    pub reason: &'static str,
    pub text: String,
}

/// What preparing needs of the server: its files and its media jobs.
pub(crate) trait Ops {
    /// The size of the file at `location` and its first bytes (at most `max`), the rest not read; none when it is not
    /// there.
    fn head(&self, location: &str, max: usize) -> Option<(u64, Vec<u8>)>;
    fn transcode(&self, location: &str, preset: &str, params: &MediaParams, output: &str) -> Result<(), JobError>;
    fn delete(&self, location: &str);
    fn temp_name(&self) -> String;
}

/// The media type of a WAV or an Ogg Opus file read in process, by its first bytes; none for anything else (an Ogg
/// that is not Opus, a RIFF that is not a WAV).
pub(crate) fn in_process_type(bytes: &[u8]) -> Option<&'static str> {
    let head = bytes.get(..96).unwrap_or(bytes);
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WAVE") {
        Some("audio/wav")
    } else if bytes.starts_with(b"OggS") && head.windows(8).any(|window| window == b"OpusHead") {
        Some("audio/ogg")
    } else {
        None
    }
}

/// The extension of a file's name, lower case.
fn extension(name: &str) -> String {
    let base = name.rsplit('/').next().unwrap_or(name);
    base.rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .unwrap_or_default()
}

fn too_large(limits: Limits) -> Refusal {
    Refusal {
        reason: "tooLarge",
        text: format!(
            "The file is too large to transcribe on this server: its sound must fit in {} MB",
            limits.max_bytes / (1024 * 1024)
        ),
    }
}

/// The audio of `location` (named `name`) as speech to text reads it: in place when it is WAV or Ogg Opus within
/// `limits`, else a WAV the media helper made of it, cut to fit.
pub(crate) fn prepare(ops: &dyn Ops, location: &str, name: &str, limits: Limits) -> Result<Prepared, Refusal> {
    let named = if name.trim().is_empty() { location } else { name };
    // a WAV or Ogg Opus over the cap is made smaller by the helper (16 kHz mono, cut to fit) when there is one
    let mut over_cap = false;
    if IN_PROCESS_EXTENSIONS.contains(&extension(named).as_str()) {
        let Some((size, head)) = ops.head(location, HEAD_BYTES) else {
            return Err(Refusal {
                reason: "notFound",
                text: "File not found".to_string(),
            });
        };
        if let Some(media_type) = in_process_type(&head) {
            if size <= limits.max_bytes {
                return Ok(Prepared {
                    location: location.to_string(),
                    media_type,
                    temporary: false,
                });
            }
            over_cap = true;
        }
    }
    let output = format!("{TEMP_ROOT}/{}.wav", ops.temp_name());
    let params = MediaParams {
        sample_rate: Some(SPEECH_RATE),
        loudness: true,
        start_ms: Some(0),
        end_ms: Some(limits.helper_seconds().saturating_mul(1_000)),
        ..MediaParams::default()
    };
    match ops.transcode(location, PRESET, &params, &output) {
        Ok(()) => match ops.head(&output, HEAD_BYTES) {
            Some((size, _)) if size > limits.max_bytes => {
                tracing::warn!("The media helper's WAV of {location} is {size} bytes, over the cap");
                ops.delete(&output);
                Err(too_large(limits))
            }
            Some((_, head)) if in_process_type(&head).is_some() => Ok(Prepared {
                location: output,
                media_type: in_process_type(&head).unwrap_or("audio/wav"),
                temporary: true,
            }),
            _ => {
                tracing::warn!("The media helper's WAV of {location} does not read as one");
                ops.delete(&output);
                Err(Refusal {
                    reason: "badAudio",
                    text: "The sound of the file could not be read".to_string(),
                })
            }
        },
        Err(JobError::NotAvailable(_)) if over_cap => Err(too_large(limits)),
        Err(error) => {
            tracing::info!(
                "The sound of {location} was not made for speech to text: {}",
                error.message()
            );
            Err(refusal_of(&error))
        }
    }
}

/// A job's failure as the answer: no helper is `notAvailable` (only WAV and Ogg Opus are taken then), a file the
/// helper cannot read `badAudio`, anything else the job's own reason code, each with a fixed text.
pub(crate) fn refusal_of(error: &JobError) -> Refusal {
    match error {
        JobError::NotAvailable(_) => Refusal {
            reason: "notAvailable",
            text: "Only WAV and Ogg Opus files are transcribed on this server: it has no media helper for other files"
                .to_string(),
        },
        JobError::Helper { code, .. } if code == "bad_input" => Refusal {
            reason: "badAudio",
            text: "The file is not media this server can read".to_string(),
        },
        JobError::NotFound => Refusal {
            reason: "notFound",
            text: "File not found".to_string(),
        },
        other => Refusal {
            reason: other.reason_code(),
            text: other.caller_message().to_string(),
        },
    }
}

/// The server's files and media jobs.
struct HostOps<'a> {
    factory: &'a ExecutionContextFactory,
}

impl Ops for HostOps<'_> {
    fn head(&self, location: &str, max: usize) -> Option<(u64, Vec<u8>)> {
        let read = self.factory.resource().open(location).and_then(|opened| match opened {
            Some(opened) => {
                let head = opened
                    .source
                    .read_at(0, max)
                    .map_err(moqui_core::context::Error::from)?;
                Ok(Some((opened.stat.size, head)))
            }
            None => Ok(None),
        });
        match read {
            Ok(found) => found,
            Err(error) => {
                tracing::warn!("Speech audio: {location} was not read: {}", error.message());
                None
            }
        }
    }

    fn transcode(&self, location: &str, preset: &str, params: &MediaParams, output: &str) -> Result<(), JobError> {
        let source = MediaSource {
            location: location.to_string(),
            ..MediaSource::default()
        };
        crate::media::transcode(self.factory, &source, preset, params, output).map(|_| ())
    }

    fn delete(&self, location: &str) {
        if let Err(error) = self.factory.resource().delete(location) {
            tracing::error!("Speech audio: {location} was not deleted: {}", error.message());
        }
    }

    fn temp_name(&self) -> String {
        // only a name apart from the others: the folder is the server's own, never served
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let next = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        format!("{nanos:x}-{}-{next}", std::process::id())
    }
}

/// `prepare#SpeechAudio`: `location` (from a caller with authorization disabled, which checked who may read it) as
/// `audioLocation` and `mediaType`, `temporary` when the helper made it, within `calls/transcript@max-file-mb` and
/// `maxSeconds`; else `reasonCode` (`notAllowed` for any other caller) and `errorText`, no error.
fn prepare_speech_audio(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let text = |name: &str| {
        parameters
            .get(name)
            .filter(|value| !is_empty(value))
            .map(to_plain_string)
            .unwrap_or_default()
    };
    if !moqui_core::context::ExecutionContext::with_current(|ec| ec.authz_disabled()).unwrap_or(false) {
        return Ok(BTreeMap::from([
            ("reasonCode".to_string(), Value::string("notAllowed")),
            (
                "errorText".to_string(),
                Value::string(
                    "A file's audio is prepared only for a caller that checked who may read it (authorization disabled)",
                ),
            ),
        ]));
    }
    let location = text("location");
    if location.is_empty() {
        return Err(LibError::new("prepare#SpeechAudio needs a location"));
    }
    let factory = moqui_core::context::ExecutionContext::with_current(|ec| std::sync::Arc::clone(ec.factory()))
        .ok_or_else(|| LibError::new("prepare#SpeechAudio needs an execution context"))?;
    let max_seconds = text("maxSeconds").trim().parse::<u64>().unwrap_or(0);
    let limits = Limits::of_setting(
        &moqui_core::context::conf_env::setting("calls/transcript@max-file-mb"),
        max_seconds,
    );
    Ok(
        match prepare(&HostOps { factory: &factory }, &location, &text("fileName"), limits) {
            Ok(prepared) => BTreeMap::from([
                ("audioLocation".to_string(), Value::string(prepared.location)),
                ("mediaType".to_string(), Value::string(prepared.media_type)),
                ("temporary".to_string(), Value::Bool(prepared.temporary)),
            ]),
            Err(refusal) => BTreeMap::from([
                ("reasonCode".to_string(), Value::string(refusal.reason)),
                ("errorText".to_string(), Value::string(refusal.text)),
            ]),
        },
    )
}

// the tests build their audio with moqui-audio, which the rtc feature brings
#[cfg(all(test, feature = "rtc"))]
#[path = "speech_audio_tests.rs"]
mod tests;
