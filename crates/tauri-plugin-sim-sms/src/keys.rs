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

//! The room keys of the SIM threads, exactly as the server checks them (`Sim.js`, docs/interfaces/SIM.md "Which
//! threads"):
//!
//! - a person: the number in E.164 (`^\+[1-9]\d{4,14}$`), as Android's `PhoneNumberUtils.formatNumberToE164` made it
//!   with the SIM's country (the Kotlin's, handed over with the address); a sender that is no number there (a short
//!   code, a named sender) is `x:` and its own text in lower case (`^x:[a-z0-9][a-z0-9 ._&'+-]{0,49}$`);
//! - a thread of one: the other's key; a group: `g:` and the first 32 hex digits of the SHA-256 of the other members'
//!   keys, deduplicated, sorted and joined by `,`, the SIM's own numbers left out (at most 20 others).

use sha2::{Digest, Sha256};

/// The most other members of a group thread the server takes.
pub const MEMBERS_MAX: usize = 20;

/// Whether `text` is a number in E.164 as the server checks it.
#[must_use]
pub fn is_e164(text: &str) -> bool {
    text.strip_prefix('+').is_some_and(|digits| {
        (5..=15).contains(&digits.len()) && !digits.starts_with('0') && digits.bytes().all(|c| c.is_ascii_digit())
    })
}

/// Whether `text` is a named sender's key (`x:amazon`) as the server checks it.
#[must_use]
pub fn is_named(text: &str) -> bool {
    text.strip_prefix("x:").is_some_and(|name| {
        let mut chars = name.chars();
        chars
            .next()
            .is_some_and(|first| first.is_ascii_lowercase() || first.is_ascii_digit())
            && name.chars().count() <= 50
            && chars.all(named_char)
    })
}

/// Whether `text` is a group's key.
#[must_use]
pub fn is_group(text: &str) -> bool {
    text.strip_prefix("g:")
        .is_some_and(|hash| hash.len() == 32 && hash.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)))
}

/// Whether `text` is a person's key (a number or a named sender).
#[must_use]
pub fn is_person(text: &str) -> bool {
    is_e164(text) || is_named(text)
}

/// Whether `text` is a room's key.
#[must_use]
pub fn is_room(text: &str) -> bool {
    is_person(text) || is_group(text)
}

fn named_char(c: char) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, ' ' | '.' | '_' | '&' | '\'' | '+' | '-')
}

/// The key of a person by their address as the provider has it (`raw`) and Android's E.164 of it with the SIM's
/// country (`e164`, none when it is no number there): the E.164, else a number written with its `+` and separators,
/// else `x:` and the text in lower case, kept to what the server takes (letters, digits, ` ._&'+-`, the first a letter
/// or a digit, at most 50); none for an address with nothing of that.
#[must_use]
pub fn person_key(raw: &str, e164: Option<&str>) -> Option<String> {
    if let Some(e164) = e164.map(str::trim).filter(|e164| is_e164(e164)) {
        return Some(e164.to_string());
    }
    let raw = raw.trim();
    if raw.starts_with('+') {
        let number: String = raw
            .chars()
            .filter(|c| !matches!(c, ' ' | '-' | '.' | '(' | ')'))
            .collect();
        if is_e164(&number) {
            return Some(number);
        }
    }
    let lower = raw.to_lowercase();
    let kept: String = lower
        .chars()
        .filter(|c| named_char(*c))
        .skip_while(|c| !(c.is_ascii_lowercase() || c.is_ascii_digit()))
        .take(50)
        .collect();
    let kept = kept.trim_end();
    (!kept.is_empty()).then(|| format!("x:{kept}"))
}

/// A group's key of its other members' keys: `g:` and the first 32 hex digits of the SHA-256 of them deduplicated,
/// sorted and joined by `,`.
#[must_use]
pub fn group_key(members: &[String]) -> String {
    let sorted = sorted_members(members);
    let digest = Sha256::digest(sorted.join(",").as_bytes());
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("g:{}", &hex[..32])
}

fn sorted_members(members: &[String]) -> Vec<String> {
    let mut sorted: Vec<String> = members.to_vec();
    sorted.sort();
    sorted.dedup();
    sorted
}

/// A thread's room: its key, and a group's members (sorted, deduplicated; empty for a thread of one).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Room {
    pub key: String,
    pub members: Vec<String>,
}

impl Room {
    #[must_use]
    pub fn is_group(&self) -> bool {
        !self.members.is_empty()
    }
}

/// The room of a thread whose people have these keys, the SIM's own numbers (`own`) left out: the other's key for one,
/// a group's key for more; none for a thread of nobody else, or of more than [`MEMBERS_MAX`] others (which the server
/// does not take).
#[must_use]
pub fn room_of(people: &[String], own: &[String]) -> Option<Room> {
    let others: Vec<String> = sorted_members(people)
        .into_iter()
        .filter(|key| is_person(key) && !own.contains(key))
        .collect();
    match others.len() {
        0 => None,
        1 => Some(Room {
            key: others[0].clone(),
            members: Vec::new(),
        }),
        count if count <= MEMBERS_MAX => Some(Room {
            key: group_key(&others),
            members: others,
        }),
        _ => None,
    }
}

/// The numbers a send to a room's people goes to: an E.164 number as it is, a short code's digits (`x:72345` →
/// `72345`), nothing for a named sender (which takes no reply).
#[must_use]
pub fn send_number(key: &str) -> Option<String> {
    if is_e164(key) {
        return Some(key.to_string());
    }
    let named = key.strip_prefix("x:")?;
    (!named.is_empty() && named.bytes().all(|c| c.is_ascii_digit())).then(|| named.to_string())
}
