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

//! Keybindings (plan 08 §11, P8s): each user's rules, stored as the `code.keybindings` user preference. A write is
//! checked whole; a malformed rule set or a write for another user changes nothing.

use moqui_core::entity::EntityFacade;
use moqui_lib::error::Error;

use super::{preference, set_preference, Refusal};

pub const KEY: &str = "code.keybindings";
pub const MAX_RULES: usize = 200;
/// The `preferenceValue` field holds at most this many characters.
pub const MAX_BYTES: usize = 4000;

fn command_ok(command: &str) -> bool {
    !command.is_empty()
        && command.len() <= 128
        && command
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-' | b'+'))
}

/// Check a rule set: an array of `{key, command, when?}` with no other fields.
///
/// # Errors
///
/// The reason the rule set is refused.
pub fn check(rules: &serde_json::Value) -> Result<(), Refusal> {
    let list = rules.as_array().ok_or(Refusal::Invalid("rules"))?;
    if list.len() > MAX_RULES {
        return Err(Refusal::Invalid("count"));
    }
    for rule in list {
        let map = rule.as_object().ok_or(Refusal::Invalid("rule"))?;
        if map.keys().any(|k| !matches!(k.as_str(), "key" | "command" | "when")) {
            return Err(Refusal::Invalid("field"));
        }
        let key = map.get("key").and_then(serde_json::Value::as_str).unwrap_or_default();
        if key.trim().is_empty() || key.len() > 64 {
            return Err(Refusal::Invalid("key"));
        }
        let command = map
            .get("command")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        let command = command.strip_prefix('-').unwrap_or(command);
        if !command_ok(command) {
            return Err(Refusal::Invalid("command"));
        }
        match map.get("when") {
            None => {}
            Some(serde_json::Value::String(when)) if when.len() <= 256 => {}
            Some(_) => return Err(Refusal::Invalid("when")),
        }
    }
    if rules.to_string().len() > MAX_BYTES {
        return Err(Refusal::Invalid("size"));
    }
    Ok(())
}

/// The user's rules; an empty list when none are stored.
///
/// # Errors
///
/// A database error.
pub fn get(facade: &EntityFacade, user: &str) -> Result<serde_json::Value, Error> {
    Ok(preference(facade, user, KEY)?
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_else(|| serde_json::json!([])))
}

/// Replace the user's rules. A user writes only their own.
///
/// # Errors
///
/// A database error.
pub fn set(
    facade: &EntityFacade,
    user: &str,
    target_user: &str,
    rules: &serde_json::Value,
) -> Result<Result<(), Refusal>, Error> {
    if user != target_user {
        return Ok(Err(Refusal::Forbidden));
    }
    if let Err(refusal) = check(rules) {
        return Ok(Err(refusal));
    }
    set_preference(facade, user, KEY, &rules.to_string()).map(Ok)
}
