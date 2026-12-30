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

//! Voicemail's audio files (plans/archive/Comms-Framework.md §5.3, V2; docs/interfaces/Voicemail.md): Ogg Opus and WAV
//! are read and written by moqui-audio (plans/archive/Machine-Learning.md §2.1.1: `moqui_audio::decode`,
//! `moqui_audio::ogg`). A message is recorded as Ogg Opus (`voicemail.rs`); a greeting, an IVR prompt or a queue's
//! audio is uploaded as WAV or Ogg Opus and kept as Ogg Opus, which the browser plays and the engine decodes for a
//! caller. With the media helper (plans/archive/Media.md §2.5 "Phone audio") any other audio file is converted by it to Ogg
//! Opus (`voice-ogg`, its loudness made even); without it such a file is answered `notAvailable` and the upload
//! refused, as before. `org.moqui.call.VoicemailServices.convert#GreetingAudio` is the conversion, a Rust service this
//! module registers as a framework extension (the `sip` feature).

use std::collections::BTreeMap;

use moqui_audio::decode::decode_48k;
use moqui_audio::ogg::encode_opus;
use moqui_core::context::ExecutionContextFactory;
use moqui_core::entity::EntityFacade;
use moqui_core::extension::RustServiceFn;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::{is_empty, to_plain_string, Value};

/// The rate everything here is in.
const RATE: usize = 48_000;
/// The longest greeting kept; longer is cut.
pub(crate) const MAX_GREETING_SECONDS: usize = 60;
/// Where greetings are kept; the conversion reads and writes nowhere else.
const GREETING_ROOT: &str = "dbresource://moqui/call/voicemail/greeting/";

moqui_core::extension::submit! {
    moqui_core::extension::Extension {
        features: &["sip"],
        register_services,
        ..moqui_core::extension::Extension::EMPTY
    }
}

fn register_services(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    moqui_core::rust_service!(map, convert_greeting_audio)?;
    Ok(())
}

/// Where the admin's IVR prompts and hold music are kept (V5, Ivr.js PROMPT_ROOT); converted as greetings are.
const PROMPT_ROOT: &str = "dbresource://moqui/call/prompt/";

/// A greeting's or prompt's location: what the SIP engine of an edge node may get from its local node and keep (E8).
pub(super) fn greeting_location(location: &str) -> bool {
    [GREETING_ROOT, PROMPT_ROOT].iter().any(|root| under(root, location))
}

/// Whether `location` is a file below `root` (which ends with `/`), with no part that leads elsewhere.
pub(super) fn under(root: &str, location: &str) -> bool {
    location.strip_prefix(root).is_some_and(|rest| {
        !rest.is_empty()
            && !rest
                .split(['/', '\\'])
                .any(|part| part.is_empty() || part == "." || part == "..")
    })
}

/// How long an upload waits for a free media helper before it is answered busy (`mediaFailed`). The conversion runs in
/// the upload's transaction, which holds the uploaded file (Voicemail.js `convertUpload`), so it is kept short: with the
/// first minute converted, the job itself takes seconds, well inside the transaction's minute.
const HELPER_WAIT_SECONDS: u64 = 5;

/// Whether `bytes` are what this module reads itself: a WAV, or Ogg with Opus in it (the uploads' rule without the media
/// helper, Voicemail.js and Ivr.js `audioKind`).
pub(crate) fn in_process(bytes: &[u8]) -> bool {
    let wav = bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WAVE");
    let head = bytes.get(..96).unwrap_or(bytes);
    let opus = bytes.starts_with(b"OggS")
        && head
            .windows(8)
            .position(|window| window == b"OpusHead")
            .is_some_and(|at| at < 80);
    wav || opus
}

/// Why a file the media helper was to convert was not: the answer's reason code and its text, with nothing of the
/// server's paths or the helper's words (those are in the log and System › Monitor › Media).
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Refusal {
    pub(crate) reason: &'static str,
    pub(crate) text: String,
}

/// The answer for a media job that did not make the file: `notAvailable` with no helper (the upload is refused under
/// today's rule), `badAudio` for a file that is not sound it reads, `mediaFailed` for the rest (busy, a time limit).
pub(crate) fn refusal_of(error: &crate::media::JobError) -> Refusal {
    let reason = match error.reason_code() {
        "notAvailable" => "notAvailable",
        "badInput" | "unsupported" | "notFound" => "badAudio",
        _ => "mediaFailed",
    };
    Refusal {
        reason,
        text: error.caller_message().to_string(),
    }
}

/// How an upload is converted.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Route {
    /// Read here: its 48 kHz audio.
    Encode(Vec<i16>),
    /// By the media helper; `unread` is why this reader refused a WAV or Ogg Opus (none for any other file).
    Helper { unread: Option<String> },
}

/// The route of an upload from what this reader made of it (`decoded`: none for a file that is not WAV or Ogg Opus): a
/// WAV it refuses (mu-law, A-law, 24-bit, float, over 48 kHz, over two channels) goes to the helper as any other audio.
pub(crate) fn route(decoded: Option<Result<Vec<i16>, String>>) -> Route {
    match decoded {
        Some(Ok(pcm)) if !pcm.is_empty() => Route::Encode(pcm),
        Some(Ok(_)) => Route::Helper {
            unread: Some("no audio in it".to_string()),
        },
        Some(Err(why)) => Route::Helper { unread: Some(why) },
        None => Route::Helper { unread: None },
    }
}

/// The answer when the helper did not make a file: a WAV or Ogg Opus this reader refused, with no helper, is `badAudio`
/// with the reader's words, as before the helper; anything else is the helper's refusal.
pub(crate) fn helper_refused(unread: Option<String>, refused: Refusal) -> Refusal {
    match unread {
        Some(why) if refused.reason == "notAvailable" => Refusal {
            reason: "badAudio",
            text: why,
        },
        _ => refused,
    }
}

/// Any audio at `source` as Ogg Opus at `target` by the media helper (`voice-ogg`, its loudness made even, EBU R128;
/// the first minute kept), then read back as the engine reads it: its length in milliseconds. A file the engine cannot
/// play is removed and refused.
fn through_helper(factory: &ExecutionContextFactory, source: &str, target: &str) -> Result<u64, Refusal> {
    let media_source = crate::media::MediaSource {
        location: source.to_string(),
        version_name: None,
        queue_wait_seconds: Some(HELPER_WAIT_SECONDS),
        content: None,
    };
    let params = crate::media::MediaParams {
        end_ms: Some(MAX_GREETING_SECONDS as u64 * 1000),
        loudness: true,
        ..crate::media::MediaParams::default()
    };
    let made = crate::media::transcode(factory, &media_source, "voice-ogg", &params, target).map_err(|error| {
        tracing::info!("The phone audio {source} was not converted: {}", error.message());
        refusal_of(&error)
    })?;
    let played = factory
        .resource()
        .location_bytes(target)
        .ok()
        .flatten()
        .ok_or_else(|| "not stored".to_string())
        .and_then(|bytes| decode_48k(&bytes, MAX_GREETING_SECONDS));
    match played {
        Ok(pcm) if !pcm.is_empty() => Ok(made.duration_ms.unwrap_or((pcm.len() / 48) as u64)),
        other => {
            let why = other.err().unwrap_or_else(|| "no audio in it".to_string());
            tracing::warn!("The media helper's Ogg Opus of {source} does not play here: {why}");
            if let Err(error) = factory.resource().delete(target) {
                tracing::error!("The phone audio {target} was not removed: {}", error.message());
            }
            Err(Refusal {
                reason: "badAudio",
                text: "The converted audio does not play".to_string(),
            })
        }
    }
}

/// `convert#GreetingAudio`: the greeting at `sourceLocation` as Ogg Opus at `targetLocation`, both under the greetings'
/// root: a WAV or Ogg Opus converted here, any other audio by the media helper (`voice-ogg` with its loudness made even)
/// where there is one. Audio that does not read is the answer `badAudio`, no helper `notAvailable`, not an error.
fn convert_greeting_audio(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let text = |key: &str| {
        parameters
            .get(key)
            .filter(|v| !is_empty(v))
            .map(to_plain_string)
            .unwrap_or_default()
    };
    let (source, target) = (text("sourceLocation"), text("targetLocation"));
    // both under one root: a greeting stays a greeting, a prompt a prompt
    let same_root = [GREETING_ROOT, PROMPT_ROOT]
        .iter()
        .any(|root| under(root, &source) && under(root, &target));
    if !greeting_location(&source) || !greeting_location(&target) || !same_root {
        return Err(LibError::new(format!(
            "{source} or {target} is not a voicemail greeting location"
        )));
    }
    let factory = moqui_core::context::ExecutionContext::with_current(|ec| std::sync::Arc::clone(ec.factory()))
        .ok_or_else(|| LibError::new("convert#GreetingAudio needs an execution context"))?;
    let bytes = factory
        .resource()
        .location_bytes(&source)
        .map_err(|e| LibError::new(format!("the greeting {source}: {}", e.message())))?
        .ok_or_else(|| LibError::new(format!("no greeting at {source}")))?;
    let mut out = BTreeMap::new();
    let answer = |mut out: BTreeMap<String, Value>, reason: &str, text: &str| {
        out.insert("reasonCode".to_string(), Value::string(reason));
        out.insert("errorText".to_string(), Value::string(text));
        Ok(out)
    };
    // a WAV or Ogg Opus is converted here; one this reader refuses (mu-law, 24-bit, float, over 48 kHz) and any other
    // audio go to the media helper, its loudness made even (plans/archive/Media.md §2.5 "Phone audio")
    let decoded = in_process(&bytes).then(|| decode_48k(&bytes, MAX_GREETING_SECONDS));
    let pcm = match route(decoded) {
        Route::Encode(pcm) => pcm,
        Route::Helper { unread } => {
            return match through_helper(&factory, &source, &target) {
                Ok(duration_ms) => {
                    out.insert(
                        "durationMs".to_string(),
                        Value::I64(i64::try_from(duration_ms).unwrap_or(i64::MAX)),
                    );
                    Ok(out)
                }
                Err(refused) => {
                    let Refusal { reason, text } = helper_refused(unread, refused);
                    answer(out, reason, &text)
                }
            };
        }
    };
    let pcm = &pcm[..pcm.len().min(MAX_GREETING_SECONDS * RATE)];
    let serial = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(1);
    let ogg = encode_opus(pcm, serial).map_err(LibError::new)?;
    factory
        .resource()
        .write_bytes(&target, &ogg)
        .map_err(|e| LibError::new(format!("the greeting {target} was not stored: {}", e.message())))?;
    out.insert(
        "durationMs".to_string(),
        Value::I64(i64::try_from(pcm.len() / 48).unwrap_or(i64::MAX)),
    );
    Ok(out)
}

#[cfg(test)]
#[path = "audio_tests.rs"]
mod tests;
