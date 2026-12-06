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
//! are read and written by moqui-audio (plans/Machine-Learning.md §2.1.1: `moqui_audio::decode`, `moqui_audio::ogg`). A
//! message is recorded as Ogg Opus (`voicemail.rs`); a greeting is uploaded as WAV or Ogg Opus and kept as Ogg Opus,
//! which the browser plays and the engine decodes for a caller. `org.moqui.call.VoicemailServices.convert#GreetingAudio`
//! is the conversion, a Rust service this module registers as a framework extension (the `sip` feature).

use std::collections::BTreeMap;

use moqui_audio::decode::decode_48k;
use moqui_audio::ogg::encode_opus;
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

fn under(root: &str, location: &str) -> bool {
    location.strip_prefix(root).is_some_and(|rest| {
        !rest.is_empty()
            && !rest
                .split('/')
                .any(|part| part.is_empty() || part == "." || part == "..")
    })
}

/// `convert#GreetingAudio`: the greeting at `sourceLocation` (WAV or Ogg Opus) as Ogg Opus at `targetLocation`, both
/// under the greetings' root; audio that does not read is the answer `badAudio`, not an error.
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
    let pcm = match decode_48k(&bytes, MAX_GREETING_SECONDS) {
        Ok(pcm) if !pcm.is_empty() => pcm,
        Ok(_) => {
            out.insert("reasonCode".to_string(), Value::string("badAudio"));
            out.insert("errorText".to_string(), Value::string("no audio in it"));
            return Ok(out);
        }
        Err(err) => {
            out.insert("reasonCode".to_string(), Value::string("badAudio"));
            out.insert("errorText".to_string(), Value::string(&err));
            return Ok(out);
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
