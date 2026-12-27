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

//! What looks like a secret in prose (plans/archive/Dev-HEMP.md H38): a deployment plan names its environments and says
//! what they are for, and is read by everyone who reads the repository, so a password, a key or an address with one has
//! no place in it. The names that name a secret are the framework's one list
//! ([`moqui_core::context::secret_parameter`], what the HTTP log and request details leave out), and the shapes of
//! known tokens the one the log of model calls uses ([`moqui_lib::string::token_shaped`]). A heuristic for a warning:
//! it says what it saw, never the value. A plan is made of dated files, database names, commits and places, so what
//! those look like is no secret.

use moqui_core::context::secret_parameter;
use moqui_lib::string::token_shaped;

/// Why a text looks like it holds a secret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Looks {
    /// An address with a user's password in it (`https://user:...@host`).
    Address,
    /// A name of a secret with a value (`password=...`, `api_key: ...`).
    Named,
    /// A private key's block.
    PrivateKey,
    /// A word with the shape of a known token, or a long word of letters and digits as a key is.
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

/// The length of a commit's id, a run of hex digits that is no key.
const COMMIT_LENGTH: usize = 40;

/// Names the framework's list has for a request's parameters that prose uses of other things ("postal code: 84097").
const PROSE: &[&str] = &["code", "sql", "ticket", "arguments", "locals"];

/// Short names of a password that the framework's list has not, since they are parts of other words.
const SHORT: &[&str] = &["pwd", "pass"];

/// Values that say there is none, or whether there is one.
const NO_VALUE: &[&str] = &["none", "null", "true", "false"];

/// Whether `name`, a word beside a value with the signs around it, names a secret.
fn names_secret(name: &str) -> bool {
    let name = bare(name);
    (secret_parameter(name) && !PROSE.iter().any(|word| name.eq_ignore_ascii_case(word))) || is_short(name)
}

/// `name` without the signs around it.
fn bare(name: &str) -> &str {
    name.trim_matches(|ch: char| !ch.is_alphanumeric() && ch != '_')
}

/// Whether `name` is one of [`SHORT`], or ends in one after a sign (`db_pass`).
fn is_short(name: &str) -> bool {
    name.rsplit(['_', '-', '.'])
        .next()
        .is_some_and(|last| SHORT.iter().any(|short| last.eq_ignore_ascii_case(short)))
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
        } else if names_value(&words, at) {
            Some(Looks::Named)
        } else {
            let after_bearer = at > 0 && bare(words[at - 1]).eq_ignore_ascii_case("bearer");
            (is_token(word, after_bearer) || is_key(word)).then_some(Looks::Key)
        }
    })
}

/// Whether `value` stands for a secret that is somewhere else: `${DB_PASSWORD}`, `<the password>`.
fn is_placeholder(value: &str) -> bool {
    value.starts_with("${") || value.starts_with('<')
}

/// Whether `word` is an address whose user part has a password: `scheme://user:password@host`. A user's name alone
/// (`sftp://deploy@host`) is none.
fn has_password(word: &str) -> bool {
    let Some((_, rest)) = word.split_once("://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    authority
        .rsplit_once('@')
        .and_then(|(user, _)| user.split_once(':'))
        .is_some_and(|(_, password)| !password.is_empty() && !is_placeholder(password))
}

/// Whether the word at `at` gives a value to a name that names a secret: `name=value`, in a query too, with any value;
/// or `name: value`, `name = value` and a short name's (`pass`), which prose writes too, with one that no word of prose
/// is ([`is_value`]).
fn names_value(words: &[&str], at: usize) -> bool {
    let word = words[at];
    let assigned = word.split(['?', '&', ';', ',']).any(|part| {
        part.split_once('=').is_some_and(|(name, value)| {
            names_secret(name)
                && if is_short(bare(name)) {
                    is_value(value)
                } else {
                    value.contains(char::is_alphanumeric) && !is_placeholder(value) && !says_none(value)
                }
        })
    });
    assigned || given(words, at).is_some_and(|(name, value)| names_secret(name) && is_value(value))
}

/// The name and the value of `name: value` or `name = value` at the word `at`, the sign in the name's word, in the
/// value's, or between them.
fn given<'a>(words: &[&'a str], at: usize) -> Option<(&'a str, &'a str)> {
    let word = |at: usize| words.get(at).copied().unwrap_or_default();
    match words[at].split_once(['=', ':']) {
        Some((name, "")) => Some((name, word(at + 1))),
        Some((name, value)) => Some((name, value)),
        None => {
            let value = word(at + 1).strip_prefix(['=', ':'])?;
            Some((words[at], if value.is_empty() { word(at + 2) } else { value }))
        }
    }
}

/// Whether `value` is one of [`NO_VALUE`].
fn says_none(value: &str) -> bool {
    NO_VALUE.iter().any(|none| bare(value).eq_ignore_ascii_case(none))
}

/// Whether `value`, after a name of a secret, is one rather than a word of prose or the place the secret is kept: it has
/// a letter and a digit or a sign, and is no address, path or host (`https://vault.example.com/erp`,
/// `vault1.example.com`), nor the password manager 1Password.
fn is_value(value: &str) -> bool {
    let value = value.trim_matches(['.', ',', ';', '(', ')', '{', '}', '"', '\'']);
    let is_host = || {
        let labels: Vec<&str> = value.split('.').collect();
        labels.len() > 2
            && labels
                .last()
                .is_some_and(|last| last.chars().all(|ch| ch.is_ascii_lowercase()))
            && labels.iter().all(|label| {
                !label.is_empty()
                    && label
                        .chars()
                        .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
            })
    };
    value.contains(char::is_alphabetic)
        && value
            .chars()
            .any(|ch| !ch.is_alphabetic() && !matches!(ch, '.' | '-' | '/' | '(' | '"' | '\''))
        && !value.contains("://")
        && !is_placeholder(value)
        && !value.eq_ignore_ascii_case("1Password")
        && !is_host()
}

/// Whether a part of `word` has the shape of a known token ([`token_shaped`]). Where the shape is only a prefix that a
/// word of prose may have (`sk-`), or its place after "bearer", it has a digit too.
fn is_token(word: &str, after_bearer: bool) -> bool {
    word.split(|ch: char| !(ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.')))
        .map(|part| part.trim_end_matches('.'))
        .any(|part| {
            let digit = part.contains(|ch: char| ch.is_ascii_digit());
            let sure = !after_bearer && !part.starts_with("sk-");
            token_shaped(part, after_bearer) && (digit || sure)
        })
}

/// Whether a part of `word` between the signs of a path, a host, a file's or an artifact's name (`_` and `=` too) is a
/// run of [`KEY_LENGTH`] letters and digits or more with digits in two places or more among the letters, as a key or a
/// token has: a long name has a number at most (`ManufacturingRoutingSeedData2`). A commit's id and an image's digest
/// (`sha256:...`) are none.
fn is_key(word: &str) -> bool {
    let sign = |ch: char| !(ch.is_ascii_alphanumeric() || matches!(ch, '+' | '$'));
    let mut before = "";
    word.split_inclusive(sign).any(|piece| {
        let run = piece.trim_end_matches(sign);
        let digest = std::mem::replace(&mut before, piece) == "sha256:";
        let commit = run.len() == COMMIT_LENGTH && run.chars().all(|ch| ch.is_ascii_hexdigit());
        let numbers = run
            .split(|ch: char| !ch.is_ascii_digit())
            .filter(|number| !number.is_empty());
        run.len() >= KEY_LENGTH && numbers.count() >= 2 && !digest && !commit
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Texts that hold what looks like a secret, every value made up.
    const SECRETS: &[(&str, Looks)] = &[
        ("https://deploy:hunter2@erp.example.com/apps", Looks::Address),
        ("set db_password=example before the load", Looks::Named),
        ("https://erp.example.com/rest?api_key=example", Looks::Named),
        ("The password: example-1", Looks::Named),
        ("password = Example12345", Looks::Named),
        ("password : Example12345", Looks::Named),
        ("password =Example12345", Looks::Named),
        ("aws_secret_access_key = exAmple/K7example/bPxexample", Looks::Named),
        ("pwd: Example123", Looks::Named),
        ("DB_PASS=Example123", Looks::Named),
        ("user: deploy pass: Ex4mple!9", Looks::Named),
        ("{\"password\": \"Example-12\"}", Looks::Named),
        ("-----BEGIN PRIVATE KEY----- MIIE", Looks::PrivateKey),
        ("use 0123456789abcdef0123456789abcdef to sign in", Looks::Key),
        ("the key id is AKIAEXAMPLEEXAMPLE12.", Looks::Key),
        ("cloned with glpat-example1example2", Looks::Key),
        ("send Authorization Bearer example1example2ex", Looks::Key),
    ];

    /// What an ordinary plan says of its environments, its data and where a secret is kept.
    const ORDINARY: &[&str] = &[
        "The shop's staff work here; the password: ask the administrator.",
        "https://erp.example.com/qapps/marble, reached by the office network only",
        "postgres on db1.internal.example.com, version 18, behind the proxy",
        "component://mr-boss/data/ManufacturingRoutingSeedData2.xml loads the routings",
        "The postal code: 84097 is the warehouse's.",
        "The API key is kept in the vault, as Run-Deploy says.",
        "service:mantle.work.TaskServices.import#TasksFromSpreadsheet of the 2nd round",
        "customer_export_2026_12_31.csv from the old system",
        "inventory_count_2026_12_31.xlsx",
        "runtime/db/backup/20261231_235900_moqui_full.dump",
        "the database moqui_prod_2026_eu_west_1 on db1",
        "commit 0123456789abcdef0123456789abcdef01234567 is deployed",
        "the image sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        "GET /rest/orders?orderDateFrom=20261231T000000Z&pageSize=100",
        "The password: https://vault.example.com/erp",
        "Password: vault.example.com, entry ERP",
        "Password: vault1.example.com",
        "The database password: see docs/Run-Deploy.md",
        "Password: 1Password, the ERP vault",
        "Passwords: 12 characters at least",
        "Credentials: 2 accounts",
        "The token: 2026-12-31 is its last day",
        "token=none",
        "db_password=${DB_PASSWORD}",
        "Pass = the totals are the same; first pass: 10% of the orders",
        "order 123e4567-e89b-12d3-a456-426614174000 is the first",
        "sftp://deploy@files.example.com/orders",
        "the sk-bratislava-warehouse site",
        "a bearer certificate-of-origin goes with each shipment",
    ];

    #[test]
    fn what_looks_like_a_secret_is_told_and_what_a_plan_is_made_of_is_not() {
        for (text, looks) in SECRETS {
            assert_eq!(looks_secret(text), Some(*looks), "{text}");
        }
        for text in ORDINARY {
            assert_eq!(looks_secret(text), None, "{text}");
        }
    }
}
