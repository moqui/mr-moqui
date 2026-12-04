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

//! The phone's copy of the user's Blocked list (plans/archive/Comms-Messaging2.md §3, Screening and the Blocked list), for the
//! phone APK's call screening (it answers within five seconds, so never asks the server) and its texts (a blocked
//! sender's text is not notified, §2). Kept here, behind the plugins' `SimHost::screening`, so a build with one plugin
//! has it.
//!
//! - **The copy** is each signed-in account's `CallerList` `CltBlocked` entries (an E.164 number, or a prefix ending
//!   in `*`) and its `silenceUnknown`, as the server's `/qapps/phoneScreening` answers them with the device key
//!   (`{blockedList: [{phoneNumber}], silenceUnknown}`), kept in `screening.json` of the client's directory. Every
//!   signed-in account's list applies; an account signed out is dropped at the next refresh.
//! - **Refreshed** ([`refresh`]) at the start, when the app comes to the front, right after a block or unblock made on
//!   the phone, and every 6 hours by the plugins' WorkManager job; an account whose server does not answer keeps the
//!   copy it had (logged), and the others go on.
//! - **The rules** ([`screened`]): a number is blocked when an entry is it (both made E.164 by [`e164`]) or a prefix
//!   of it; whether unknown callers are silenced is any account's `silenceUnknown` (the phone decides which numbers are
//!   unknown: none of its contacts and not in its log of 90 days).
// The Blocked list's copy is read by the phone APK's plugins (through crate::sim's host): an Android build with neither
// plugin (the store APK) has no reader of it.
#![cfg_attr(
    all(target_os = "android", not(any(feature = "sim-sms", feature = "sim-dialer"))),
    allow(dead_code)
)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::Value;

use crate::calls::{Asked, Poster};

/// The server's transition of the Blocked list for the phone (a device key only).
pub(crate) const SCREENING_PATH: &str = "/qapps/phoneScreening";

/// The most entries kept of one account's list.
const ENTRIES_MAX: usize = 5000;

/// One change of `screening.json` at a time.
static FILE: Mutex<()> = Mutex::new(());

/// What the copy says of a number.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Screened {
    /// On an account's Blocked list.
    pub(crate) blocked: bool,
    /// An account silences unknown callers.
    pub(crate) silence_unknown: bool,
}

/// One account's copy, as its server answered it.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct AccountCopy {
    /// The entries: E.164 numbers, and prefixes (`+1555*`).
    #[serde(default)]
    pub(crate) blocked: Vec<String>,
    #[serde(default, rename = "silenceUnknown")]
    pub(crate) silence_unknown: bool,
    /// When it was fetched, ms since the epoch.
    #[serde(default, rename = "fetchedMs")]
    pub(crate) fetched_ms: i64,
}

impl AccountCopy {
    /// The copy of a `/qapps/phoneScreening` answer at `now`: its entries that are an E.164 number or a prefix, made
    /// plain; none for an answer that is not one.
    pub(crate) fn of(answer: &Value, now: i64) -> Option<Self> {
        let list = answer.get("blockedList")?.as_array()?;
        let mut blocked: Vec<String> = list
            .iter()
            .filter_map(|entry| {
                entry
                    .get("phoneNumber")
                    .and_then(Value::as_str)
                    .or_else(|| entry.as_str())
            })
            .filter_map(entry)
            .take(ENTRIES_MAX)
            .collect();
        blocked.sort();
        blocked.dedup();
        Some(Self {
            blocked,
            silence_unknown: answer.get("silenceUnknown").and_then(Value::as_bool) == Some(true),
            fetched_ms: now,
        })
    }

    /// Whether this list blocks `number` (already made E.164).
    fn blocks(&self, number: &str) -> bool {
        self.blocked.iter().any(|entry| matches(entry, number))
    }
}

/// Every account's copy, by account id.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Copies {
    #[serde(default)]
    pub(crate) accounts: BTreeMap<String, AccountCopy>,
}

impl Copies {
    fn file(dir: &Path) -> PathBuf {
        dir.join("screening.json")
    }

    /// The copies kept in `dir` (the client's directory), or none.
    pub(crate) fn load(dir: &Path) -> Self {
        std::fs::read(Self::file(dir))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// Keep them.
    pub(crate) fn save(&self, dir: &Path) -> Result<(), String> {
        let bytes = serde_json::to_vec(self).map_err(|err| err.to_string())?;
        std::fs::create_dir_all(dir).map_err(|err| format!("{}: {err}", dir.display()))?;
        let path = Self::file(dir);
        let temp = path.with_extension("json.part");
        std::fs::write(&temp, bytes).map_err(|err| format!("{}: {err}", temp.display()))?;
        std::fs::rename(&temp, &path).map_err(|err| format!("{}: {err}", path.display()))
    }
}

/// `number` as E.164 (`+15551234567`): its spaces, dashes, dots, slashes and brackets dropped, a leading `00` read as
/// `+`; none for one that is not `+` and 2 to 15 digits (a national number, whose country the phone knows: it makes
/// the number E.164 itself before asking).
pub(crate) fn e164(number: &str) -> Option<String> {
    let plain: String = number
        .trim()
        .chars()
        .filter(|c| !matches!(c, ' ' | '-' | '.' | '/' | '(' | ')'))
        .collect();
    let digits = plain.strip_prefix('+').or_else(|| plain.strip_prefix("00"))?;
    ((2..=15).contains(&digits.len()) && !digits.starts_with('0') && digits.bytes().all(|c| c.is_ascii_digit()))
        .then(|| format!("+{digits}"))
}

/// A Blocked list entry as the copy keeps it: an E.164 number, or a prefix (`+` and 1 to 14 digits, then `*`); none for
/// anything else.
pub(crate) fn entry(raw: &str) -> Option<String> {
    let raw = raw.trim();
    match raw.strip_suffix('*') {
        Some(prefix) => {
            let digits = prefix.strip_prefix('+')?;
            ((1..=14).contains(&digits.len()) && digits.bytes().all(|c| c.is_ascii_digit())).then(|| raw.to_string())
        }
        None => e164(raw),
    }
}

/// Whether the entry (a number, or a prefix ending in `*`) holds `number`, as the server's `CallHandling.js` matches.
pub(crate) fn matches(entry: &str, number: &str) -> bool {
    match entry.strip_suffix('*') {
        Some(prefix) => number.starts_with(prefix),
        None => entry == number,
    }
}

/// What the copies of the `signed_in` accounts say of `number`: blocked by any one's list, silenced when any one
/// silences unknown callers. A number that is not E.164 is blocked by no entry.
pub(crate) fn screened(copies: &Copies, signed_in: &[String], number: &str) -> Screened {
    let number = e164(number);
    let mut screened = Screened::default();
    for (account, copy) in &copies.accounts {
        if !signed_in.contains(account) {
            continue;
        }
        screened.silence_unknown |= copy.silence_unknown;
        screened.blocked |= number.as_deref().is_some_and(|number| copy.blocks(number));
    }
    screened
}

/// What the copy kept in `dir` says of `number` for the `signed_in` accounts.
pub(crate) fn screened_in(dir: &Path, signed_in: &[String], number: &str) -> Screened {
    screened(&Copies::load(dir), signed_in, number)
}

/// Fetch each account's list again (`/qapps/phoneScreening` with its device key) and keep the copies in `dir`, at
/// `now`: an account whose server did not answer (or refused) keeps the copy it had, and an account no longer signed in
/// is dropped. The posts go with no lock held. Gives how many accounts answered.
pub(crate) fn refresh(dir: &Path, accounts: &[Asked], poster: &dyn Poster, now: i64) -> usize {
    let mut fetched = BTreeMap::new();
    for asked in accounts {
        let id = &asked.account.id;
        match poster.post(&asked.account, &asked.key, SCREENING_PATH, &[]) {
            Ok((status, answer)) if (200..300).contains(&status) => match AccountCopy::of(&answer, now) {
                Some(copy) => {
                    fetched.insert(id.clone(), copy);
                }
                None => log::warn!("Screening: the Blocked list of {id} is not one; its copy stays"),
            },
            Ok((status, _)) => log::info!("Screening: {id} answered HTTP {status}; its copy stays"),
            Err(err) => log::info!("Screening: {id} was not reached: {err}; its copy stays"),
        }
    }
    let answered = fetched.len();
    let _one = moqui_lib::sync::lock(&FILE);
    let mut copies = Copies::load(dir);
    copies
        .accounts
        .retain(|id, _| accounts.iter().any(|asked| &asked.account.id == id));
    copies.accounts.extend(fetched);
    if let Err(err) = copies.save(dir) {
        log::error!("Screening: the Blocked list's copy was not kept: {err}");
    }
    answered
}

#[cfg(test)]
#[path = "screening_tests.rs"]
mod tests;
