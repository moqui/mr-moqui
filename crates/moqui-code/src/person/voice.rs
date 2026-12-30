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

//! Voice (plan 08 §11, P8s): dictation upload, live stream grants, transcript cleanup, server model management and
//! the user's language preference. The speech engine is a caller-given function, so tests run without a provider.

use moqui_core::entity::EntityFacade;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::json;

use super::{preference, set_preference, thread_owner, Refusal, VOICE_MODEL, VOICE_STREAM};
use crate::automation::random_hex;
use crate::support::{in_tx, int_of, millis_of, stamp, text_of};

pub const LANGUAGE_KEY: &str = "code.voice.language";
pub const DEFAULT_LANGUAGE: &str = "en";
pub const UPLOAD_MAX: usize = 25 * 1024 * 1024;
pub const STREAM_TTL_MS: i64 = 5 * 60_000;

/// Markers speech engines put in place of silence or noise.
const MARKERS: [&str; 6] = [
    "[BLANK_AUDIO]",
    "[MUSIC]",
    "[NOISE]",
    "(silence)",
    "[inaudible]",
    "[SOUND]",
];

/// A speech engine: `(audio, language)` to raw text, or the engine's error.
pub type Engine = dyn Fn(&[u8], &str) -> Result<String, String>;

/// Clean a raw transcript: drop engine markers, join lines and collapse spaces.
#[must_use]
pub fn clean_transcript(raw: &str) -> String {
    let mut text = raw.to_string();
    for marker in MARKERS {
        text = text.replace(marker, " ");
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A language tag: two or three lowercase letters, then an optional `-` and region of two letters or three digits.
fn valid_language(tag: &str) -> bool {
    let (lang, region) = tag.split_once('-').map_or((tag, None), |(l, r)| (l, Some(r)));
    let lang_ok = (2..=3).contains(&lang.len()) && lang.bytes().all(|b| b.is_ascii_lowercase());
    let region_ok = region.is_none_or(|r| {
        (r.len() == 2 && r.bytes().all(|b| b.is_ascii_uppercase()))
            || (r.len() == 3 && r.bytes().all(|b| b.is_ascii_digit()))
    });
    lang_ok && region_ok
}

/// The user's dictation language.
///
/// # Errors
///
/// A database error.
pub fn language(facade: &EntityFacade, user: &str) -> Result<String, Error> {
    Ok(preference(facade, user, LANGUAGE_KEY)?.unwrap_or_else(|| DEFAULT_LANGUAGE.into()))
}

/// Set a dictation language. A user sets only their own.
///
/// # Errors
///
/// A database error.
pub fn set_language(
    facade: &EntityFacade,
    user: &str,
    target_user: &str,
    tag: &str,
) -> Result<Result<(), Refusal>, Error> {
    if user != target_user {
        return Ok(Err(Refusal::Forbidden));
    }
    if !valid_language(tag) {
        return Ok(Err(Refusal::Invalid("language")));
    }
    set_preference(facade, user, LANGUAGE_KEY, tag).map(Ok)
}

/// Transcribe one recorded clip for a thread the user owns. `engine(audio, language)` returns the raw text.
///
/// # Errors
///
/// A database error.
pub fn upload(
    facade: &EntityFacade,
    user: &str,
    conversation_id: &str,
    audio: &[u8],
    engine: &Engine,
) -> Result<Result<String, Refusal>, Error> {
    if thread_owner(facade, conversation_id)?.as_deref() != Some(user) {
        return Ok(Err(Refusal::Forbidden));
    }
    if audio.is_empty() || audio.len() > UPLOAD_MAX {
        return Ok(Err(Refusal::Invalid("audio")));
    }
    let lang = language(facade, user)?;
    Ok(engine(audio, &lang)
        .map(|raw| clean_transcript(&raw))
        .map_err(|_| Refusal::Unsupported))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    pub grant_id: String,
    pub language: String,
    pub expire_ms: i64,
}

/// Open a live dictation stream for a thread the user owns.
///
/// # Errors
///
/// A database error.
pub fn open_stream(
    facade: &EntityFacade,
    user: &str,
    conversation_id: &str,
    now: i64,
) -> Result<Result<Grant, Refusal>, Error> {
    if thread_owner(facade, conversation_id)?.as_deref() != Some(user) {
        return Ok(Err(Refusal::Forbidden));
    }
    let lang = language(facade, user)?;
    let id = format!("vg{}", random_hex(8)?);
    let mut row = facade.make_value(VOICE_STREAM)?;
    row.set("grantId", Value::string(&id));
    row.set("userId", Value::string(user));
    row.set("conversationId", Value::string(conversation_id));
    row.set("language", Value::string(&lang));
    row.set("createdDate", stamp(now));
    row.set("expireDate", stamp(now + STREAM_TTL_MS));
    row.create(facade)?;
    Ok(Ok(Grant {
        grant_id: id,
        language: lang,
        expire_ms: now + STREAM_TTL_MS,
    }))
}

/// May a stream frame from `user` go through on this grant? No once it ended or expired.
///
/// # Errors
///
/// A database error.
pub fn deliver(facade: &EntityFacade, grant_id: &str, user: &str, now: i64) -> Result<bool, Error> {
    let row = facade
        .find(VOICE_STREAM)?
        .eq("grantId", Value::string(grant_id))
        .disable_authz()
        .one()?;
    Ok(row.is_some_and(|r| {
        text_of(&r, "userId").as_deref() == Some(user)
            && millis_of(&r, "endedDate").is_none()
            && millis_of(&r, "expireDate").is_some_and(|e| e > now)
    }))
}

/// End a stream.
///
/// # Errors
///
/// A database error.
pub fn end_stream(facade: &EntityFacade, grant_id: &str, user: &str, now: i64) -> Result<Result<(), Refusal>, Error> {
    in_tx(facade, VOICE_STREAM, || {
        let Some(mut row) = facade
            .find(VOICE_STREAM)?
            .eq("grantId", Value::string(grant_id))
            .for_update(true)
            .disable_authz()
            .one()?
        else {
            return Ok(Err(Refusal::NotFound));
        };
        if text_of(&row, "userId").as_deref() != Some(user) {
            return Ok(Err(Refusal::Forbidden));
        }
        if millis_of(&row, "endedDate").is_none() {
            row.set("endedDate", stamp(now));
            row.update(facade)?;
        }
        Ok(Ok(()))
    })
}

/// The server's speech models.
///
/// # Errors
///
/// A database error.
pub fn models(facade: &EntityFacade) -> Result<Vec<serde_json::Value>, Error> {
    let rows = facade
        .find(VOICE_MODEL)?
        .order_by("modelKey", false)
        .disable_authz()
        .list()?
        .into_values();
    Ok(rows
        .iter()
        .map(|r| {
            json!({
                "modelKey": text_of(r, "modelKey"),
                "state": text_of(r, "stateEnumId"),
                "tier": text_of(r, "tierEnumId"),
                "sizeBytes": int_of(r, "sizeBytes"),
                "selected": text_of(r, "selected").as_deref() == Some("Y"),
            })
        })
        .collect())
}

/// Select the server's speech model. Admin only, and only an installed model.
///
/// # Errors
///
/// A database error.
pub fn select_model(facade: &EntityFacade, admin: bool, model_key: &str) -> Result<Result<(), Refusal>, Error> {
    if !admin {
        return Ok(Err(Refusal::Forbidden));
    }
    in_tx(facade, VOICE_MODEL, || {
        let rows = facade
            .find(VOICE_MODEL)?
            .for_update(true)
            .disable_authz()
            .list()?
            .into_values();
        let Some(chosen) = rows
            .iter()
            .find(|r| text_of(r, "modelKey").as_deref() == Some(model_key))
        else {
            return Ok(Err(Refusal::NotFound));
        };
        if text_of(chosen, "stateEnumId").as_deref() != Some("installed") {
            return Ok(Err(Refusal::Invalid("state")));
        }
        for mut row in rows {
            let pick = text_of(&row, "modelKey").as_deref() == Some(model_key);
            let flag = if pick { "Y" } else { "N" };
            if text_of(&row, "selected").as_deref() != Some(flag) {
                row.set("selected", Value::string(flag));
                row.update(facade)?;
            }
        }
        Ok(Ok(()))
    })
}
