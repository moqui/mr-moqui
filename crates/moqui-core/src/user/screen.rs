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

//! The screening of a new password (OWASP ASVS 5.0.0 6.2.4, 6.2.11, 6.2.12): what is refused although it is long
//! enough, because it is easy to guess. `update#PasswordInternal` asks it (`ec.user.passwordRefused`), which every
//! service that sets an account's password calls, and [`super::change_password`]. A sign-in never does: a password
//! set before the rule still signs in. Everything is checked offline, and a password is only compared, never changed.

use std::collections::{BTreeMap, BTreeSet};

use moqui_lib::object::{to_plain_string, Value};
use sha2::{Digest, Sha256};
use unicode_normalization::UnicodeNormalization;

use super::login::entity_facade;
use super::policy;
use crate::context::{Error, ExecutionContext};

/// The common and breached passwords: the UK NCSC's 100,000 most used of Have I Been Pwned, those of 8 characters or
/// more, lower-cased, each the first [`HASH_BYTES`] of its SHA-256, sorted (`scripts/common-passwords.py` makes it).
static COMMON: &[u8] = include_bytes!("../../data/common_passwords.bin");
const HASH_BYTES: usize = 5;

/// The fewest characters of a name that count: a password may hold "Al" or "Kim", or few would be left.
const MIN_NAME: usize = 4;
/// The fewest characters of a `password@refuse-words` word that count.
const MIN_WORD: usize = 3;
/// The product's own name, a context word everywhere.
const PRODUCT: &str = "moqui";
const WEBAPP: &str = "webroot";

const REFUSED_COMMON: &str = "That password is on the list of common and breached passwords; choose another";
const REFUSED_OWN: &str = "The password may not contain your user name, email name or name; choose another";
const REFUSED_SYSTEM: &str = "The password may not contain the name of this system or its organization; choose another";
const REFUSED_WORD: &str = "The password contains a word that is not allowed in a password here; choose another";

/// Why `password` may not become the password of `user_id`, as the message to show, or `None` when it may: it is common
/// or breached, contains a name of the account or of the instance or its organization (`password@screen`, on by
/// default), or contains a word of `password@refuse-words`. The length and the character minimums are
/// [`super::password_acceptable`]'s.
///
/// # Errors
///
/// Returns a storage error when the account cannot be read.
pub fn password_refused(password: &str, user_id: &str) -> Result<Option<String>, Error> {
    // as written, and as the same letters are spelled plainly: full-width ones, or an accent apart from its letter
    let spellings = [password.to_lowercase(), folded(password)];
    let contains = |words: &BTreeSet<String>| {
        words
            .iter()
            .any(|word| spellings.iter().any(|password| password.contains(word.as_str())))
    };
    let refused = |message: &str| {
        Ok(Some(
            crate::l10n::localize(message).unwrap_or_else(|_| message.to_string()),
        ))
    };
    if policy::password_screen() {
        if spellings.iter().any(|password| common(password)) {
            return refused(REFUSED_COMMON);
        }
        if contains(&account_words(user_id)?) {
            return refused(REFUSED_OWN);
        }
        if contains(&system_words(user_id)) {
            return refused(REFUSED_SYSTEM);
        }
    }
    if contains(&conf_words(&policy::password_refuse_words())) {
        return refused(REFUSED_WORD);
    }
    Ok(None)
}

/// `text` in lower case with one spelling for the same letters (NFKC), for the comparisons alone.
fn folded(text: &str) -> String {
    text.nfkc().collect::<String>().to_lowercase().nfkc().collect()
}

/// Whether `lower`, a lower-cased password, is in the list ([`COMMON`]).
fn common(lower: &str) -> bool {
    let digest = Sha256::digest(lower.as_bytes());
    let (entries, _) = COMMON.as_chunks::<HASH_BYTES>();
    entries
        .binary_search_by(|entry| entry.as_slice().cmp(&digest[..HASH_BYTES]))
        .is_ok()
}

/// The names in `text` (a user name, a full name): the whole, and each run of letters and digits, of [`MIN_NAME`]
/// characters or more, lower-cased.
fn names_in(text: &str) -> BTreeSet<String> {
    let lower = folded(text.trim());
    let mut names: BTreeSet<String> = lower
        .split(|ch: char| !ch.is_alphanumeric())
        .map(str::to_string)
        .collect();
    names.insert(lower);
    names.retain(|name| name.chars().count() >= MIN_NAME);
    names
}

/// The names of an organization: the whole as written and without its separators, and its first word that counts, so
/// "Ironstone Supply Company" refuses "ironstone" and not every password with "company" in it.
fn organization_names(text: &str) -> BTreeSet<String> {
    let lower = folded(text.trim());
    let mut words = lower.split(|ch: char| !ch.is_alphanumeric());
    let first = words.clone().find(|word| word.chars().count() >= MIN_NAME);
    let mut names = BTreeSet::from([words.by_ref().collect::<String>()]);
    names.extend(first.map(str::to_string));
    names.insert(lower.clone());
    names.retain(|name| name.chars().count() >= MIN_NAME);
    names
}

/// The words of `password@refuse-words`, comma separated.
fn conf_words(text: &str) -> BTreeSet<String> {
    text.split(',')
        .map(|word| folded(word.trim()))
        .filter(|word| word.chars().count() >= MIN_WORD)
        .collect()
}

/// The user name, the name of the email address and the full name of the account.
fn account_words(user_id: &str) -> Result<BTreeSet<String>, Error> {
    let _authz = ExecutionContext::with_current(|ctx| ctx.disable_authz());
    let account = entity_facade()?
        .find("moqui.security.UserAccount")?
        .eq("userId", Value::string(user_id))
        .use_cache(false)
        .one()?;
    let text = |name: &str| {
        account
            .as_ref()
            .and_then(|account| account.get(name))
            .map(to_plain_string)
            .unwrap_or_default()
    };
    let email_name = |address: String| {
        address
            .split_once('@')
            .map_or(address.clone(), |(name, _)| name.to_string())
    };
    let mut words = names_in(&email_name(text("username")));
    words.extend(names_in(&email_name(text("emailAddress"))));
    words.extend(names_in(&text("userFullName")));
    Ok(words)
}

/// The product's name, the name in each of the instance's host names (the conf's, else the request's), and the
/// organization names `password@refuse-words-service` answers.
fn system_words(user_id: &str) -> BTreeSet<String> {
    let hosts = ExecutionContext::with_current(|ctx| {
        ["http-host", "https-host"]
            .map(|name| ctx.factory().webapp_setting(WEBAPP, name))
            .to_vec()
    })
    .unwrap_or_default();
    let mut hosts: Vec<String> = hosts.into_iter().filter(|host| !host.trim().is_empty()).collect();
    if hosts.is_empty() && crate::web::current_request().is_some() {
        hosts.push(crate::web::host_name(false));
    }
    let mut words = BTreeSet::from([PRODUCT.to_string()]);
    for host in &hosts {
        words.extend(host_word(host));
    }
    for name in organizations(user_id) {
        words.extend(organization_names(&name));
    }
    words
}

/// The labels that countries sell names under, before their own (`acme.co.uk`).
const SECOND_LEVEL: [&str; 13] = [
    "ac", "co", "com", "edu", "go", "gob", "gov", "mil", "ne", "net", "nom", "or", "org",
];

/// The name in a host name: the label the domain was registered by, so `shop.acme.co.uk` gives `acme`, and not every
/// password with "shop" in it is refused. None when it is under [`MIN_NAME`] characters (`shop.ibm.com`), nor of an
/// address or a local host.
fn host_word(host: &str) -> Option<String> {
    let host = host.trim().to_lowercase();
    if host.parse::<std::net::IpAddr>().is_ok() {
        return None;
    }
    let (labels, top) = host.rsplit_once('.').unwrap_or((&host, ""));
    if top == "localhost" || labels == "localhost" {
        return None;
    }
    let mut labels = labels.rsplit('.');
    let last = labels.next()?;
    let own = match labels.next() {
        Some(before) if top.len() == 2 && SECOND_LEVEL.contains(&last) => before,
        _ => last,
    };
    (own.chars().count() >= MIN_NAME).then(|| own.to_string())
}

/// The `words` the conf's `password@refuse-words-service` answers for `user_id`, with authorization disabled. A failure
/// is logged and adds none: the rest of the screening stands.
fn organizations(user_id: &str) -> Vec<String> {
    let service = policy::password_refuse_words_service();
    if service.is_empty() {
        return Vec::new();
    }
    let _authz = ExecutionContext::with_current(|ctx| ctx.disable_authz());
    let mark = ExecutionContext::with_current(|ec| ec.message().error_mark());
    let answered = crate::service::sync(
        &service,
        &BTreeMap::from([("userId".to_string(), Value::string(user_id))]),
    );
    let errors = mark
        .and_then(|mark| ExecutionContext::with_current(|ec| ec.message().take_errors_since(mark)))
        .unwrap_or_default();
    match answered {
        Ok(out) if errors.is_empty() => match out.get("words") {
            Some(Value::List(words)) => words.iter().map(to_plain_string).collect(),
            _ => Vec::new(),
        },
        Ok(_) => {
            tracing::error!("password@refuse-words-service {service} failed, its words were not checked: {errors:?}");
            Vec::new()
        }
        Err(err) => {
            tracing::error!("password@refuse-words-service {service} failed, its words were not checked: {err}");
            Vec::new()
        }
    }
}

#[cfg(test)]
#[path = "screen_tests.rs"]
mod tests;
