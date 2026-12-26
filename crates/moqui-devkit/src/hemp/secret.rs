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

//! What looks like a secret in prose (plans/Dev-HEMP.md H38): a deployment plan names its environments and says what they
//! are for, and is read by everyone who reads the repository, so a password, a key or an address with one has no place
//! in it. The names that name a secret are the framework's one list ([`moqui_core::context::secret_parameter`], what the
//! HTTP log and request details leave out). A heuristic for a warning: it says what it saw, never the value.

use moqui_core::context::secret_parameter;

/// Why a text looks like it holds a secret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Looks {
    /// An address with a user's password in it (`https://user:...@host`).
    Address,
    /// A name of a secret with a value (`password=...`, `api_key: ...`).
    Named,
    /// A private key's block.
    PrivateKey,
    /// A long word of letters and digits, as a key or a token is.
    Key,
}

impl Looks {
    /// What was seen, as a message names it.
    #[must_use]
    pub fn text(self) -> &'static str {
        match self {
            Self::Address => "an address with a password in it",
            Self::Named => "a secret by its name, with a value",
            Self::PrivateKey => "a private key",
            Self::Key => "a key or a token",
        }
    }
}

/// The shortest run of letters and digits that looks like a key or a token.
const KEY_LENGTH: usize = 24;

/// Names the framework's list has for a request's parameters that prose uses of other things ("postal code: 84097").
const PROSE: &[&str] = &["code", "sql", "ticket", "arguments", "locals"];

/// Whether `name`, a word beside a value with the signs around it, names a secret.
fn names_secret(name: &str) -> bool {
    let name = name.trim_matches(|ch: char| !ch.is_alphanumeric() && ch != '_');
    secret_parameter(name) && !PROSE.iter().any(|word| name.eq_ignore_ascii_case(word))
}

/// What in `text` looks like a secret, the first found; `None` for none.
#[must_use]
pub fn looks_secret(text: &str) -> Option<Looks> {
    if text.contains("PRIVATE KEY-----") {
        return Some(Looks::PrivateKey);
    }
    let words: Vec<&str> = text.split_whitespace().collect();
    words.iter().enumerate().find_map(|(at, word)| {
        if has_password(word) {
            Some(Looks::Address)
        } else if names_value(word, words.get(at + 1).copied()) {
            Some(Looks::Named)
        } else {
            is_key(word).then_some(Looks::Key)
        }
    })
}

/// Whether `word` is an address whose user part has a password: `scheme://user:password@host`.
fn has_password(word: &str) -> bool {
    let Some((_, rest)) = word.split_once("://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    authority
        .rsplit_once('@')
        .and_then(|(user, _)| user.split_once(':'))
        .is_some_and(|(_, password)| !password.is_empty())
}

/// Whether `word` gives a value to a name that names a secret: `name=value`, in a query too, or `name:` with a value
/// that no word of prose is (it has a digit or a sign), in the same word or the next ("password: ask the administrator"
/// is prose).
fn names_value(word: &str, next: Option<&str>) -> bool {
    let assigned = word.split(['?', '&', ';', ',']).any(|part| {
        part.split_once('=')
            .is_some_and(|(name, value)| names_secret(name) && value.contains(char::is_alphanumeric))
    });
    if assigned {
        return true;
    }
    let Some((name, value)) = word.split_once(':').filter(|(_, value)| !value.starts_with("//")) else {
        return false;
    };
    let value = if value.is_empty() {
        next.unwrap_or_default()
    } else {
        value
    };
    let value = value.trim_end_matches(['.', ',', ';', ')', '"', '\'']);
    names_secret(name)
        && value
            .chars()
            .any(|ch| !ch.is_alphabetic() && !matches!(ch, '-' | '/' | '(' | '"' | '\''))
}

/// Whether a part of `word` between the signs of a path, a host or an artifact's name is a run of [`KEY_LENGTH`] letters
/// and digits or more with digits in two places or more among the letters, as a key or a token has: a long name has a
/// number at most (`ManufacturingRoutingSeedData2`).
fn is_key(word: &str) -> bool {
    word.split(|ch: char| !(ch.is_ascii_alphanumeric() || matches!(ch, '+' | '=' | '_' | '$')))
        .any(|part| {
            let numbers = part
                .split(|ch: char| !ch.is_ascii_digit())
                .filter(|number| !number.is_empty());
            part.len() >= KEY_LENGTH && numbers.count() >= 2
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_looks_like_a_secret_is_told_and_prose_is_not() {
        for (text, looks) in [
            ("https://deploy:hunter2@erp.example.com/apps", Looks::Address),
            ("set db_password=example before the load", Looks::Named),
            ("https://erp.example.com/rest?api_key=example", Looks::Named),
            ("The password: example-1", Looks::Named),
            ("-----BEGIN PRIVATE KEY----- MIIE", Looks::PrivateKey),
            ("use 0123456789abcdef0123456789abcdef to sign in", Looks::Key),
        ] {
            assert_eq!(looks_secret(text), Some(looks), "{text}");
        }
        for text in [
            "The shop's staff work here; the password: ask the administrator.",
            "https://erp.example.com/qapps/marble, reached by the office network only",
            "postgres on db1.internal.example.com, version 18, behind the proxy",
            "component://mr-boss/data/ManufacturingRoutingSeedData2.xml loads the routings",
            "The postal code: 84097 is the warehouse's.",
            "The API key is kept in the vault, as Run-Deploy says.",
            "service:mantle.work.TaskServices.import#TasksFromSpreadsheet of the 2nd round",
        ] {
            assert_eq!(looks_secret(text), None, "{text}");
        }
    }
}
