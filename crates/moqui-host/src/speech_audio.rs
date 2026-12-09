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

//! A file's audio as speech to text reads a whole recording (plans/Machine-Learning.md §2.9, "Made from a file";
//! plans/Media.md §2.5), `org.moqui.call.SpeechServices.prepare#SpeechAudio`: a WAV or an Ogg Opus file is read in
//! process as it is; any other audio or video goes through the media helper, which makes a 16 kHz mono WAV of its
//! sound (`phone-wav` at 16 kHz, its loudness made even) at a temporary location the caller removes; with no helper
//! (none installed, `media@enabled` false, a build without the `media` feature) it is refused `notAvailable`, as
//! phone audio's uploads are (Voicemail.js `convertUpload`). In every build: the helper's part answers not available
//! where it is not built.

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
    Ok(())
}

/// The rate speech to text hears a recording at.
pub(crate) const SPEECH_RATE: u32 = 16_000;
/// The preset the helper makes the sound with: 16-bit PCM WAV, mono, at [`SPEECH_RATE`].
pub(crate) const PRESET: &str = "phone-wav";
/// Where the helper's WAVs wait for the transcription; the caller removes each, `expire#MediaVariants` does not.
const TEMP_ROOT: &str = "runtime://tmp/speech-audio";
/// The file names read in process when their bytes say WAV or Ogg Opus.
const IN_PROCESS_EXTENSIONS: [&str; 4] = ["wav", "ogg", "opus", "oga"];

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
    fn read(&self, location: &str) -> Option<Vec<u8>>;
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

/// The audio of `location` (named `name`) as speech to text reads it: in place when it is WAV or Ogg Opus, else a WAV
/// the media helper made of it.
pub(crate) fn prepare(ops: &dyn Ops, location: &str, name: &str) -> Result<Prepared, Refusal> {
    let named = if name.trim().is_empty() { location } else { name };
    if IN_PROCESS_EXTENSIONS.contains(&extension(named).as_str()) {
        let Some(bytes) = ops.read(location) else {
            return Err(Refusal {
                reason: "notFound",
                text: "File not found".to_string(),
            });
        };
        if let Some(media_type) = in_process_type(&bytes) {
            return Ok(Prepared {
                location: location.to_string(),
                media_type,
                temporary: false,
            });
        }
    }
    let output = format!("{TEMP_ROOT}/{}.wav", ops.temp_name());
    let params = MediaParams {
        sample_rate: Some(SPEECH_RATE),
        loudness: true,
        ..MediaParams::default()
    };
    match ops.transcode(location, PRESET, &params, &output) {
        Ok(()) => match ops.read(&output).as_deref().and_then(in_process_type) {
            Some(media_type) => Ok(Prepared {
                location: output,
                media_type,
                temporary: true,
            }),
            None => {
                tracing::warn!("The media helper's WAV of {location} does not read as one");
                ops.delete(&output);
                Err(Refusal {
                    reason: "badAudio",
                    text: "The sound of the file could not be read".to_string(),
                })
            }
        },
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
    fn read(&self, location: &str) -> Option<Vec<u8>> {
        match self.factory.resource().location_bytes(location) {
            Ok(bytes) => bytes,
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
/// `audioLocation` and `mediaType`, `temporary` when the helper made it; else `reasonCode` and `errorText`, no error.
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
    let location = text("location");
    if location.is_empty() {
        return Err(LibError::new("prepare#SpeechAudio needs a location"));
    }
    let factory = moqui_core::context::ExecutionContext::with_current(|ec| std::sync::Arc::clone(ec.factory()))
        .ok_or_else(|| LibError::new("prepare#SpeechAudio needs an execution context"))?;
    Ok(
        match prepare(&HostOps { factory: &factory }, &location, &text("fileName")) {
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
