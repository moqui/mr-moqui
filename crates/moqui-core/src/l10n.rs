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

//! `ec.l10n`: localized messages and formatting in the session locale and time zone.
//!
//! The formatters are in `moqui_lib::format`. The locale is the session locale, else the request's
//! `Accept-Language`, else the locale `instance@default-locale` names at start (MoquiDefaultConf's `en_US`).
//! The time zone is the session time zone (the user's `UserAccount.timeZone`), else the server's: the zone
//! `instance@default-time-zone` names at start (MoquiDefaultConf's `UTC`), as Java's `TimeZone.setDefault` makes it the JVM
//! default that `ec.user.getTimeZone()` falls back to. Those two attributes are the system's defaults: work with no person
//! (a job, its cron, a semaphore, a day of usage) is in the server's zone and locale, never the machine's.
//!
//! Timestamp text without an offset is read in the session time zone wherever text becomes a timestamp, as Java's
//! `ec.l10n.parseTimestamp` does for a parameter, a field set from text, a data file and a data check:
//! [`basic_convert`] and [`convert_checked`] are `moqui_lib`'s conversions in that zone. Only text a database driver
//! gives back is read in UTC (`moqui_lib::object::basic_convert`). Dates and times are civil values with no zone.

use std::sync::RwLock;

use jiff::tz::TimeZone;
use moqui_lib::format;
use moqui_lib::format::Decimal;
use moqui_lib::object::{to_plain_string, Converted, Value};
use moqui_lib::sync::{read, write};

use crate::context::{Error, ExecutionContext};

mod legacy_zones;

const LOCALIZED_MESSAGE: &str = "moqui.basic.LocalizedMessage";
const MAX_ORIGINAL: usize = 255;
const DEFAULT_LOCALE: &str = "en_US";

/// The session locale such as `en_US`, else the request's `Accept-Language`, else the server's ([`server_locale`]).
/// Java's `UserFacade.getLocale` takes the request locale before its own fallback the same way; the server locale is
/// what `instance@default-locale` named at start.
pub fn locale() -> String {
    crate::user::locale()
        .ok()
        .flatten()
        .filter(|text| !text.is_empty())
        .or_else(crate::web::request_locale)
        .unwrap_or_else(server_locale)
        .replace('-', "_")
}

/// The server's locale once [`init_server_locale`] has read it.
static SERVER_LOCALE: RwLock<Option<String>> = RwLock::new(None);

#[cfg(test)]
thread_local! {
    /// A server locale this test holds, over the process's, so a `zh` here stays on this thread.
    static HELD_SERVER_LOCALE: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// `name` as a stored locale: trimmed, with `-` written as `_` (`zh-CN` is `zh_CN`). Empty after trimming is none.
fn locale_name(name: &str) -> Option<String> {
    let name = name.trim().replace('-', "_");
    if name.is_empty() {
        None
    } else {
        Some(name)
    }
}

/// The start, which keeps the locale the conf's `instance` `default-locale` names (`name`), `en_US` from
/// MoquiDefaultConf unless the runtime names another. An empty name leaves the locale as it was. A hyphen becomes
/// an underscore (`zh-CN` is stored as `zh_CN`).
pub fn init_server_locale(name: &str) {
    let Some(name) = locale_name(name) else {
        return;
    };
    *write(&SERVER_LOCALE) = Some(name.clone());
    tracing::info!("Default locale {name}");
}

/// The locale a session with no user locale and no `Accept-Language` is in: what `instance@default-locale` named at
/// start, else `en_US`. A unit test with no start has `en_US`, MoquiDefaultConf's default.
pub fn server_locale() -> String {
    #[cfg(test)]
    if let Some(held) = HELD_SERVER_LOCALE.with(|held| held.borrow().clone()) {
        return held;
    }
    read(&SERVER_LOCALE)
        .clone()
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| DEFAULT_LOCALE.to_string())
}

/// Run `body` with [`server_locale`] answering `name` on this thread. An empty name holds nothing, so the process
/// locale, else `en_US`, answers. Tests use it so one thread's deployment locale stays off the others.
#[cfg(test)]
pub(crate) fn with_server_locale<T>(name: &str, body: impl FnOnce() -> T) -> T {
    struct Restore(Option<String>);
    impl Drop for Restore {
        fn drop(&mut self) {
            HELD_SERVER_LOCALE.with(|held| *held.borrow_mut() = self.0.take());
        }
    }
    let previous = HELD_SERVER_LOCALE.with(|held| std::mem::replace(&mut *held.borrow_mut(), locale_name(name)));
    let _restore = Restore(previous);
    body()
}

thread_local! {
    /// The zone [`with_time_zone`] holds for its body, over the session's.
    static HELD_ZONE: std::cell::RefCell<Option<TimeZone>> = const { std::cell::RefCell::new(None) };
}

/// Run `body` with [`time_zone`] answering `zone` (an IANA name) on this thread, so the text it reads as timestamps
/// (a data file's records) is read as another user read it: Dev AIDE's Load the changed records reads a file's base
/// and its text in the zone of the load that made the base. An unknown zone leaves the session's. Not Java's.
pub fn with_time_zone<T>(zone: &str, body: impl FnOnce() -> T) -> T {
    struct Restore(Option<TimeZone>);
    impl Drop for Restore {
        fn drop(&mut self) {
            HELD_ZONE.with(|held| *held.borrow_mut() = self.0.take());
        }
    }
    let Some(zone) = zone_by_name(zone) else {
        return body();
    };
    let _restore = Restore(HELD_ZONE.with(|held| held.borrow_mut().replace(zone)));
    body()
}

/// The session time zone, else the server's ([`server_time_zone`]): Java's `ec.user.getTimeZone()`. Within
/// [`with_time_zone`], the zone it holds.
pub fn time_zone() -> TimeZone {
    if let Some(held) = HELD_ZONE.with(|held| held.borrow().clone()) {
        return held;
    }
    crate::user::time_zone()
        .ok()
        .flatten()
        .filter(|name| !name.trim().is_empty())
        .and_then(|name| user_zone(name.trim()))
        .unwrap_or_else(server_time_zone)
}

/// The zone a user's stored name names ([`zone_by_name`]). One this machine does not know is logged, once for each name,
/// since the user's times are then read and shown in the server's zone.
fn user_zone(name: &str) -> Option<TimeZone> {
    static UNKNOWN: std::sync::Mutex<std::collections::BTreeSet<String>> =
        std::sync::Mutex::new(std::collections::BTreeSet::new());
    if let Some(zone) = zone_by_name(name) {
        return Some(zone);
    }
    if moqui_lib::sync::lock(&UNKNOWN).insert(name.to_string()) {
        let err = TimeZone::get(name)
            .err()
            .map_or_else(|| "not a time zone name".to_string(), |err| err.to_string());
        tracing::error!("The time zone {name} of a user is not known on this machine ({err}); the server's is used");
    }
    None
}

/// The zone a time zone name names: a current IANA name, else one of the tzdata backward links the separate
/// `tzdata-legacy` package holds (`US/Central` is `America/Chicago`), else `None`.
pub fn zone_by_name(name: &str) -> Option<TimeZone> {
    let name = name.trim();
    if let Some(canonical) = legacy_zones::canonical(name) {
        if let Ok(zone) = TimeZone::get(canonical) {
            return Some(zone);
        }
    }
    TimeZone::get(name).ok()
}

/// The names [`zone_by_name`] knows, sorted: the time zone database's, and the legacy names of its zones where the
/// machine has no `tzdata-legacy`, so that a list to choose from and a check against it have a stored `US/Central`.
pub fn zone_names() -> Vec<String> {
    legacy_zones::with_legacy(jiff::tz::db().available().map(|name| name.to_string()).collect())
}

/// The server's zone once [`init_server_time_zone`] has read it.
static SERVER_TIME_ZONE: RwLock<Option<TimeZone>> = RwLock::new(None);

/// Java's start, which sets the JVM default zone (`TimeZone.setDefault`) to the one the conf's `instance`
/// `default-time-zone` names (`name`), `UTC` from MoquiDefaultConf unless the runtime names another. An unknown name is
/// logged and leaves the zone as it was. Also registers [`time_zone`] as the zone `moqui_lib` reads timestamp text in
/// where it converts a person's or a script's text (a condition value against a timestamp column).
pub fn init_server_time_zone(name: &str) {
    moqui_lib::object::set_text_time_zone(time_zone);
    let name = name.trim();
    if name.is_empty() {
        return;
    }
    match zone_by_name(name) {
        Some(zone) => {
            *write(&SERVER_TIME_ZONE) = Some(zone);
            tracing::info!("Default time zone {name}");
        }
        None => tracing::error!("Error setting default time zone to {name}: it is not known"),
    }
}

/// The zone a session with no user zone is in, and the server's own (a job and its cron, a semaphore's time stamp): what
/// `instance@default-time-zone` named at start, else UTC, MoquiDefaultConf's default. The machine's zone is not used, so
/// a server reads the same on any machine.
pub fn server_time_zone() -> TimeZone {
    #[cfg(test)]
    if let Some(held) = HELD_SERVER_ZONE.with(|held| held.borrow().clone()) {
        return held;
    }
    read(&SERVER_TIME_ZONE).clone().unwrap_or(TimeZone::UTC)
}

#[cfg(test)]
thread_local! {
    /// A server zone this test holds, over the process's, so one test's deployment zone stays on its thread.
    static HELD_SERVER_ZONE: std::cell::RefCell<Option<TimeZone>> = const { std::cell::RefCell::new(None) };
}

/// Run `body` with [`server_time_zone`] answering `name` (an IANA name) on this thread, for tests.
///
/// # Panics
///
/// When `name` is not a known zone.
#[cfg(test)]
pub(crate) fn with_server_time_zone<T>(name: &str, body: impl FnOnce() -> T) -> T {
    struct Restore(Option<TimeZone>);
    impl Drop for Restore {
        fn drop(&mut self) {
            HELD_SERVER_ZONE.with(|held| *held.borrow_mut() = self.0.take());
        }
    }
    let zone = TimeZone::get(name).expect("a known zone");
    let _restore = Restore(HELD_SERVER_ZONE.with(|held| held.borrow_mut().replace(zone)));
    body()
}

/// The server zone's name for `ec.user.timeZone` with no user zone: the IANA name, else `UTC`.
pub fn server_time_zone_name() -> String {
    server_time_zone().iana_name().unwrap_or("UTC").to_string()
}

/// `moqui_lib::object::basic_convert` with timestamp text that has no offset read in the session time zone, as Java's
/// `EntityValue.setString`, `setFields` and `ParameterInfo.convertType` read it through `ec.l10n.parseTimestamp`. The
/// zone is looked up only for timestamp text.
pub fn basic_convert(value: &Value, java_type: &str) -> Converted {
    if is_timestamp_text(value, java_type) {
        moqui_lib::object::basic_convert_in(value, java_type, &time_zone())
    } else {
        moqui_lib::object::basic_convert(value, java_type)
    }
}

/// `moqui_lib::object::convert_checked` in the session time zone, as [`basic_convert`].
pub fn convert_checked(value: &Value, java_type: &str) -> Option<Value> {
    if is_timestamp_text(value, java_type) {
        moqui_lib::object::convert_checked_in(value, java_type, &time_zone())
    } else {
        moqui_lib::object::convert_checked(value, java_type)
    }
}

/// `moqui_lib::object::compare` (`if-compare` with a `type`) in the session time zone, as [`basic_convert`].
///
/// # Errors
///
/// Returns an error for values an ordered operator cannot order, or a bad `matches` pattern.
pub fn compare(
    field: &Value,
    operator: &str,
    to_field: &Value,
    java_type: &str,
) -> Result<bool, moqui_lib::error::Error> {
    if is_timestamp_text(field, java_type) || is_timestamp_text(to_field, java_type) {
        moqui_lib::object::compare_in(field, operator, to_field, java_type, &time_zone())
    } else {
        moqui_lib::object::compare(field, operator, to_field, java_type)
    }
}

fn is_timestamp_text(value: &Value, java_type: &str) -> bool {
    matches!(value, Value::String(_)) && java_type.rsplit('.').next() == Some("Timestamp")
}

/// The text of `original` in the session locale. With no `LocalizedMessage` row the text is returned as is, minus any
/// `##` suffix used to tell two uses of the same words apart. A text longer than 255 characters cannot be a
/// `LocalizedMessage.original`, so it is returned unchanged (logged at debug): a long paragraph a screen passes through
/// `localize` shows as written, where Java threw.
///
/// # Errors
///
/// Returns an error when the message cache fails.
pub fn localize(original: &str) -> Result<String, Error> {
    localize_in(original, &locale())
}

/// [`localize`] in `locale`.
///
/// # Errors
///
/// Same as [`localize`].
pub fn localize_in(original: &str, locale: &str) -> Result<String, Error> {
    if original.is_empty() {
        return Ok(String::new());
    }
    let length = original.chars().count();
    if length > MAX_ORIGINAL {
        tracing::debug!(length, "text of more than {MAX_ORIGINAL} characters is not localized");
        return Ok(original.to_string());
    }
    let cache = ExecutionContext::with_current(|ec| ec.factory().cache().get("l10n.message"))
        .and_then(Result::ok)
        .flatten();
    if let Some(cache) = &cache {
        clear_after_message_write(cache)?;
        // the key is made in a buffer the thread keeps: a hit, the common case, allocates none
        // (plans/archive/Profiling3.md W15)
        thread_local! {
            static KEY: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
        }
        let found = KEY.with_borrow_mut(|key| {
            key.clear();
            key.push_str(original);
            key.push_str("::");
            key.push_str(locale);
            cache.get(key)
        })?;
        if let Some(found) = found {
            return Ok(moqui_lib::object::to_plain_string(&found));
        }
    }
    let (result, store) = lookup(original, locale);
    if store {
        if let Some(cache) = &cache {
            cache.put(format!("{original}::{locale}"), Value::string(&result))?;
        }
    }
    Ok(result)
}

/// The `LocalizedEntityField`/`LocalizedMessage` write count the message cache was last filled at, kept with the entity
/// facade.
#[derive(Default)]
struct MessageGeneration(std::sync::atomic::AtomicU64);

/// Clear the message cache once a `LocalizedMessage` has been written since it was filled, here or on a cluster peer, so
/// a translation loaded or edited on a running server shows without waiting for the cache to expire (an original with
/// no row is cached as itself).
fn clear_after_message_write(cache: &moqui_lib::cache::MCache<String, Value>) -> Result<(), Error> {
    let Some(facade) = ExecutionContext::with_current(|ec| ec.factory().entity()).flatten() else {
        return Ok(());
    };
    let generation = crate::entity::cache::localized_generation(&facade);
    let seen = facade.with_slot_read(MessageGeneration::default, |seen| {
        seen.0.swap(generation, std::sync::atomic::Ordering::AcqRel)
    });
    if seen != generation {
        cache.clear()?;
    }
    Ok(())
}

/// The message, and whether it is safe to cache (false when there was no entity facade).
fn lookup(original: &str, locale: &str) -> (String, bool) {
    // With no facade, or a lookup that fails, the words still show without a `##` suffix.
    let Some(facade) = ExecutionContext::with_current(|ec| ec.factory().entity()).flatten() else {
        return (without_suffix(original).to_string(), false);
    };
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    // A lookup that fails (no database yet, a lost connection) is not a missing message: the result is not cached.
    let failed = std::cell::Cell::new(false);
    let find = |text: &str, locale: &str| -> Option<String> {
        let found = facade.find(LOCALIZED_MESSAGE).and_then(|find| {
            find.eq("original", Value::string(text))
                .eq("locale", Value::string(locale))
                .use_cache(true)
                .one()
        });
        match found {
            Ok(row) => row.and_then(|row| row.get("localized").map(to_plain_string)),
            Err(_) => {
                failed.set(true);
                None
            }
        }
    };
    let in_locale = |text: &str| -> Option<String> {
        find(text, locale)
            .or_else(|| locale.split_once('_').and_then(|(language, _)| find(text, language)))
            .or_else(|| find(text, "default"))
    };
    // an attribute of a screen written over several lines has its line ends here, and spaces for them in a message made
    // with an XML parser, which reads them so (XML 1.0 3.3.3); the translation's expressions are compared with those of
    // the text its row was found by
    let chain = |text: &str| -> Option<String> {
        if let Some(found) = in_locale(text) {
            return Some(kept_placeholders(text, found));
        }
        if !text.contains('\n') {
            return None;
        }
        let spaced = text.replace('\n', " ");
        in_locale(&spaced).map(|found| kept_placeholders(&spaced, found))
    };
    if let Some(found) = chain(original) {
        return (found, true);
    }
    if failed.get() {
        return (without_suffix(original).to_string(), false);
    }
    // Words that precede a `##` suffix are the message when the full text has no row.
    let base = without_suffix(original);
    if base.len() < original.len() {
        let text = chain(base).unwrap_or_else(|| base.to_string());
        return (text, !failed.get());
    }
    (original.to_string(), !failed.get())
}

/// `original` without the `##` suffix that tells two uses of the same words apart (`Book##Hemp` is `Book`), as
/// [`localize`] shows it when no row matches; a `##` before the last `}` (a number pattern in a placeholder) or at the
/// start is not a suffix. For text that is not localized for a session, such as an index kept for every user.
#[must_use]
pub fn without_suffix(original: &str) -> &str {
    let close_curly = original.rfind('}');
    match original
        .rfind("##")
        .filter(|hash| *hash > 0 && close_curly.is_none_or(|close| *hash > close))
    {
        Some(hash) => &original[..hash],
        None => original,
    }
}

/// The `${}` expressions of a template, as written, outside a `\${` escape.
fn placeholders(text: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find("${").map(|at| at + from) {
        let escaped = at > 0 && text.as_bytes()[at - 1] == b'\\';
        match crate::script::template::scan_expression(text, at + 2, b'}') {
            Some(end) => {
                if !escaped {
                    found.push(text[at + 2..end].trim());
                }
                from = end + 1;
            }
            None => {
                // an expression with no end: the whole rest, so it matches nothing of the original
                found.push(text[at + 2..].trim());
                break;
            }
        }
    }
    found
}

/// Whether `original` is a message key (`UserAuthcOtpMessage`, `PostalAddressSimpleTemplate`): no white space and no
/// `${}`. Its `LocalizedMessage` is the template itself, written as code is (seed data, or a holder of `DATABASE_ADMIN`).
fn is_message_key(original: &str) -> bool {
    !original.is_empty() && !original.contains("${") && !original.chars().any(char::is_whitespace)
}

/// Whether `localized` has a `${}` expression that `original` does not, for a text that is not a message key: a
/// translation may reorder or drop the original's placeholders but add none (plans/archive/Security-Review-Medium.md SEC-SCR-06;
/// Admin's store#LocalizedMessage keeps them exactly). A message key's template may hold any.
pub(crate) fn translation_adds_expression(original: &str, localized: &str) -> bool {
    if !localized.contains("${") || is_message_key(original) {
        return false;
    }
    let allowed = placeholders(original);
    !placeholders(localized).iter().all(|body| allowed.contains(body))
}

/// `translation`, unless it adds an expression to `original` ([`translation_adds_expression`]): then `original`, with a
/// warning, so a translator's text never runs as script where the original is expanded.
fn kept_placeholders(original: &str, translation: String) -> String {
    if translation_adds_expression(original, &translation) {
        tracing::warn!("A translation of [{original}] adds an expression to it and is not used");
        original.to_string()
    } else {
        translation
    }
}

fn decimal_of(value: &Value) -> Option<Decimal> {
    match value {
        Value::Decimal(number) => Some(*number),
        Value::I32(number) => Some(Decimal::from(*number)),
        Value::I64(number) => Some(Decimal::from(*number)),
        Value::F64(number) => format!("{number}").parse().ok(),
        // Text as the user's locale writes numbers, as Java's BigDecimalValidator with the locale.
        Value::String(text) => format::parse_decimal(text, &locale()),
        _ => None,
    }
}

/// Whether `pattern` is a Java date pattern (`SimpleDateFormat`, as `L10nFacade` formats with) rather than a
/// `DecimalFormat` number pattern: outside quotes it has a date or time field letter (`G y Y M L w W D d F E u a H
/// k K h m s S z Z X x`) and none of the number pattern's digits `#` and `0`. So `h:mm a`, `mm:ss` and `EEE` are
/// dates, `#,##0.00`, `0.###E0` and `#,##0 'units'` numbers.
pub fn is_date_pattern(pattern: &str) -> bool {
    let mut quoted = false;
    let mut date_letter = false;
    for ch in pattern.chars() {
        if ch == '\'' {
            quoted = !quoted;
        } else if !quoted {
            if ch == '#' || ch == '0' {
                return false;
            }
            date_letter |= "GyYMLwWDdFEuaHkKhmsSzZXx".contains(ch);
        }
    }
    date_letter
}

/// Epoch millis text, as a time stamp reaches a script or a server-static screen's data (a `Timestamp` field is its
/// millis text there): 12 or 13 digits from 2001-09-09 (`1000000000000`) to before 2100. `ec.l10n.format` with no
/// pattern reads such text as the time stamp it was, which Java, holding the `Timestamp`, formats `yyyy-MM-dd HH:mm`.
pub fn epoch_millis_text(text: &str) -> Option<i64> {
    let text = text.trim();
    if !(12..=13).contains(&text.len()) || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse::<i64>()
        .ok()
        .filter(|millis| (1_000_000_000_000..4_102_444_800_000).contains(millis))
}

/// `ec.l10n.format`: a value as text. A string is itself. Dates use the zone and the session locale,
/// numbers use the pattern or the default of grouping with up to twelve fraction digits, and a map or list is JSON.
///
/// # Errors
///
/// Returns an error for a pattern that is not supported.
pub fn format_value(value: &Value, pattern: Option<&str>) -> Result<String, Error> {
    format_value_in(value, pattern, None)
}

/// [`format_value`] in the locale given (`en_US`, `zh_CN`), else the session's. A hyphen is stored as an underscore.
/// The names in a date and its week fields are those of the locale's language ([`moqui_lib::datefmt`]).
///
/// # Errors
///
/// Returns an error for a pattern that is not supported.
pub fn format_value_in(value: &Value, pattern: Option<&str>, in_locale: Option<&str>) -> Result<String, Error> {
    let locale = in_locale
        .filter(|text| !text.trim().is_empty())
        .map_or_else(locale, |text| text.trim().replace('-', "_"));
    let pattern = pattern.filter(|text| !text.is_empty());
    Ok(match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        Value::Bool(flag) => flag.to_string(),
        Value::Timestamp(stamp) => format::format_timestamp(*stamp, pattern, &time_zone(), &locale)?,
        Value::Date(date) => format::format_date(*date, pattern, &locale)?,
        Value::Time(time) => format::format_time(*time, pattern, &locale)?,
        Value::F64(number) => format::format_float(*number, pattern, &locale)?,
        Value::I32(_) | Value::I64(_) | Value::Decimal(_) => {
            let number = decimal_of(value).unwrap_or_default();
            format::format_number(number, pattern, &locale)?
        }
        Value::List(_) | Value::Map(_) => {
            let json = moqui_lib::json::to_json(value).to_string();
            if json.len() > 128 {
                serde_json::to_string_pretty(&moqui_lib::json::to_json(value)).unwrap_or(json)
            } else {
                json
            }
        }
        other => to_plain_string(other),
    })
}

struct CurrencyInfo {
    symbol: String,
    fraction_digits: Option<usize>,
}

/// ISO currencies the framework data uses. Others print their code and two fraction digits.
fn iso_currency(code: &str) -> Option<(&'static str, usize)> {
    Some(match code {
        "USD" => ("$", 2),
        "EUR" => ("\u{20ac}", 2),
        "GBP" => ("\u{a3}", 2),
        "JPY" => ("\u{a5}", 0),
        "CNY" => ("CN\u{a5}", 2),
        "INR" => ("\u{20b9}", 2),
        "CAD" => ("CA$", 2),
        "AUD" => ("A$", 2),
        "MXN" => ("MX$", 2),
        "BRL" => ("R$", 2),
        "CHF" => ("CHF", 2),
        "KRW" => ("\u{20a9}", 0),
        _ => return None,
    })
}

/// The ISO 4217 minor units of a currency, two for a code not listed: Java's `Currency.getDefaultFractionDigits`, which
/// its `roundCurrency` goes by when the currency's `Uom` gives no `fractionDigits`.
#[must_use]
pub fn iso_minor_digits(code: &str) -> usize {
    match code {
        "BHD" | "IQD" | "JOD" | "KWD" | "LYD" | "OMR" | "TND" => 3,
        "BIF" | "CLP" | "DJF" | "GNF" | "ISK" | "JPY" | "KMF" | "KRW" | "PYG" | "RWF" | "UGX" | "UYI" | "VND"
        | "VUV" | "XAF" | "XOF" | "XPF" => 0,
        _ => 2,
    }
}

fn currency_info(uom_id: Option<&str>) -> CurrencyInfo {
    let mut info = CurrencyInfo {
        symbol: String::new(),
        fraction_digits: None,
    };
    let Some(uom_id) = uom_id.filter(|text| !text.is_empty()) else {
        return info;
    };
    let mut symbol = None;
    if let Some(facade) = ExecutionContext::with_current(|ec| ec.factory().entity()).flatten() {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        // From the entity cache: a form-list formats a currency on every row.
        let row = facade.find("moqui.basic.Uom").ok().and_then(|find| {
            find.eq("uomId", Value::string(uom_id))
                .eq("uomTypeEnumId", Value::string("UT_CURRENCY_MEASURE"))
                .use_cache(true)
                .one()
                .ok()
                .flatten()
        });
        if let Some(row) = row {
            symbol = row.get("symbol").map(to_plain_string).filter(|text| !text.is_empty());
            info.fraction_digits = row
                .get("fractionDigits")
                .and_then(decimal_of)
                .and_then(|digits| usize::try_from(digits.trunc().mantissa()).ok());
        }
    }
    let iso = iso_currency(uom_id);
    info.symbol = symbol.unwrap_or_else(|| iso.map_or_else(|| uom_id.to_string(), |(symbol, _)| symbol.to_string()));
    if info.fraction_digits.is_none() {
        info.fraction_digits = Some(iso.map_or_else(|| iso_minor_digits(uom_id), |(_, digits)| digits));
    }
    info
}

/// `ec.l10n.formatCurrency`. A string amount is parsed, an empty one is empty text. The symbol and
/// fraction digits come from the `Uom` row of type currency, else the ISO table, else two digits.
///
/// # Errors
///
/// Returns an error for an amount that is not a number.
pub fn format_currency(
    amount: &Value,
    uom_id: Option<&str>,
    fraction_digits: Option<usize>,
    hide_symbol: bool,
) -> Result<String, Error> {
    format_currency_in(amount, uom_id, fraction_digits, hide_symbol, None)
}

/// [`format_currency`] in the locale given (`en_US`, `de`), else the session's.
///
/// # Errors
///
/// Returns an error for an amount that is not a number.
pub fn format_currency_in(
    amount: &Value,
    uom_id: Option<&str>,
    fraction_digits: Option<usize>,
    hide_symbol: bool,
    in_locale: Option<&str>,
) -> Result<String, Error> {
    if amount.is_null() || amount.as_str().is_some_and(str::is_empty) {
        return Ok(String::new());
    }
    let number = decimal_of(amount)
        .ok_or_else(|| Error::new(format!("cannot format {} as currency", to_plain_string(amount))))?;
    let info = currency_info(uom_id);
    let digits = fraction_digits.or(info.fraction_digits).unwrap_or(2);
    let symbol = if hide_symbol { "" } else { info.symbol.as_str() };
    let in_locale = in_locale
        .filter(|text| !text.trim().is_empty())
        .map_or_else(locale, |text| text.trim().replace('-', "_"));
    Ok(format::format_currency(number, symbol, digits, &in_locale))
}

/// A time stamp in the session time zone from the usual forms (epoch milliseconds, ISO, `yyyy-MM-dd HH:mm:ss`). None
/// for text that is not a time stamp.
pub fn parse_timestamp(input: &str) -> Option<Value> {
    moqui_lib::object::parse_timestamp(input, &time_zone()).map(Value::Timestamp)
}

/// `ec.l10n.parseTimestamp(input, format)`: by the Java pattern first, in the session time zone unless the text has an
/// offset, then the usual forms, as Java's L10nFacade.
pub fn parse_timestamp_format(input: &str, format: Option<&str>) -> Option<Value> {
    parse_timestamp_format_in(input, format, None)
}

/// [`parse_timestamp_format`] with text that names no offset read in `zone`, else the session time zone (Java's
/// `parseTimestamp(input, format, locale, timeZone)`).
pub fn parse_timestamp_format_in(input: &str, format: Option<&str>, zone: Option<&TimeZone>) -> Option<Value> {
    if input.trim().is_empty() {
        return None;
    }
    let session_zone;
    let zone = match zone {
        Some(zone) => zone,
        None => {
            session_zone = time_zone();
            &session_zone
        }
    };
    if let Some(pattern) = format.filter(|pattern| !pattern.is_empty()) {
        if let Some(stamp) =
            moqui_lib::datefmt::parse(input, pattern).and_then(|parsed| parsed_timestamp(&parsed, zone))
        {
            return Some(Value::Timestamp(stamp));
        }
    }
    moqui_lib::object::parse_timestamp(input, zone).map(Value::Timestamp)
}

fn parsed_timestamp(parsed: &moqui_lib::datefmt::ParsedDate, zone: &TimeZone) -> Option<jiff::Timestamp> {
    let nanos = parsed.millisecond.unwrap_or(0).checked_mul(1_000_000)?;
    let civil = jiff::civil::DateTime::new(
        parsed.year.unwrap_or(1970),
        parsed.month.unwrap_or(1),
        parsed.day.unwrap_or(1),
        parsed.hour.unwrap_or(0),
        parsed.minute.unwrap_or(0),
        parsed.second.unwrap_or(0),
        nanos,
    )
    .ok()?;
    match parsed.offset_seconds {
        Some(seconds) => jiff::tz::Offset::from_seconds(seconds).ok()?.to_timestamp(civil).ok(),
        None => civil
            .to_zoned_datetime(zone.clone())
            .ok()
            .map(|zoned| zoned.timestamp()),
    }
}

/// `ec.l10n.parseDate(input, format)`: the pattern (default `yyyy-MM-dd`), then `MM/dd/yyyy` and ISO, then the usual
/// forms. A date has no time zone, as in Java.
pub fn parse_date_format(input: &str, format: Option<&str>) -> Option<Value> {
    let format = format.filter(|pattern| !pattern.is_empty()).unwrap_or("yyyy-MM-dd");
    for pattern in [format, "MM/dd/yyyy", "yyyy-MM-dd'T'HH:mm:ssZ"] {
        if let Some(parsed) = moqui_lib::datefmt::parse(input, pattern) {
            if let Ok(date) = jiff::civil::Date::new(
                parsed.year.unwrap_or(1970),
                parsed.month.unwrap_or(1),
                parsed.day.unwrap_or(1),
            ) {
                return Some(Value::Date(date));
            }
        }
    }
    moqui_lib::object::parse_date(input).map(Value::Date)
}

/// `ec.l10n.parseTime(input, format)`: the pattern (default `HH:mm:ss.SSS`), then `HH:mm:ss`, `HH:mm`, `h:mm a` and
/// `h:mm:ss a`, then the usual forms.
pub fn parse_time_format(input: &str, format: Option<&str>) -> Option<Value> {
    let format = format.filter(|pattern| !pattern.is_empty()).unwrap_or("HH:mm:ss.SSS");
    for pattern in [format, "HH:mm:ss", "HH:mm", "h:mm a", "h:mm:ss a"] {
        if let Some(parsed) = moqui_lib::datefmt::parse(input, pattern) {
            let nanos = parsed.millisecond.unwrap_or(0).saturating_mul(1_000_000);
            if let Ok(time) = jiff::civil::Time::new(
                parsed.hour.unwrap_or(0),
                parsed.minute.unwrap_or(0),
                parsed.second.unwrap_or(0),
                nanos,
            ) {
                return Some(Value::Time(time));
            }
        }
    }
    moqui_lib::object::parse_time(input).map(Value::Time)
}

/// `ec.l10n.parseNumber(input, format)`: a number as the session locale writes it. None for text that is not one.
pub fn parse_number(input: &str) -> Option<Value> {
    format::parse_decimal(input, &locale()).map(Value::Decimal)
}

/// The text of `value` in a hidden input or a link: [`moqui_lib::object::to_plain_string`], a number written so that the
/// request that comes back with it reads the same one in the user's locale ([`format::sent_decimal`]).
pub fn sent_text(value: &Value) -> String {
    let text = moqui_lib::object::to_plain_string(value);
    if matches!(value, Value::Decimal(_) | Value::F64(_)) {
        format::sent_decimal(text, &locale())
    } else {
        text
    }
}

/// [`parse_number`] by the Java `DecimalFormat` pattern `format` when there is one, as `ec.l10n.parseNumber(input,
/// format)`. None for text the pattern does not read.
pub fn parse_number_format(input: &str, format: Option<&str>) -> Option<Value> {
    match format.filter(|pattern| !pattern.is_empty()) {
        Some(pattern) => format::parse_decimal_pattern(input, pattern, &locale()).map(Value::Decimal),
        None => parse_number(input),
    }
}

/// `ec.l10n.roundCurrency(amount, uomId, precise)`: rounded half up to the currency's fraction digits (one more when
/// `precise`), from its `Uom` row, else ISO 4217, as Java does.
///
/// # Errors
///
/// Returns an error for an amount that is not a number.
pub fn round_currency(amount: &Value, uom_id: &str, precise: bool) -> Result<Value, Error> {
    round_currency_with(amount, uom_id, precise, format::RoundingStrategy::MidpointAwayFromZero)
}

/// [`round_currency`] with the rounding mode of Java's four-argument form.
///
/// # Errors
///
/// Returns an error for an amount that is not a number.
pub fn round_currency_with(
    amount: &Value,
    uom_id: &str,
    precise: bool,
    strategy: format::RoundingStrategy,
) -> Result<Value, Error> {
    if amount.is_null() {
        return Ok(Value::Null);
    }
    let number = decimal_of(amount)
        .ok_or_else(|| Error::new(format!("cannot round {} as currency", to_plain_string(amount))))?;
    let digits = currency_info(Some(uom_id)).fraction_digits.unwrap_or(2) + usize::from(precise);
    let digits = u32::try_from(digits).unwrap_or(2);
    Ok(Value::Decimal(number.round_dp_with_strategy(digits, strategy)))
}

/// A unit of [`add_period`]: exact units are fixed lengths of time, calendar units are counted on the calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeriodUnit {
    Millisecond,
    Second,
    Minute,
    Hour,
    Day,
    Week,
    Month,
    Year,
}

impl PeriodUnit {
    /// The unit a `TF_*` time unit id (`TF_day`, `TF_mon`) or a period word (`day`, `month`) names, as
    /// `getPeriodRange` and the time UOMs name them.
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name.trim() {
            "TF_ms" | "ms" | "millisecond" => Self::Millisecond,
            "TF_s" | "second" => Self::Second,
            "TF_min" | "minute" => Self::Minute,
            "TF_hr" | "hour" => Self::Hour,
            "TF_day" | "day" => Self::Day,
            "TF_wk" | "week" => Self::Week,
            "TF_mon" | "month" => Self::Month,
            "TF_yr" | "year" => Self::Year,
            _ => return None,
        })
    }

    /// The length of an exact unit in milliseconds; none for a calendar unit.
    fn exact_millis(self) -> Option<f64> {
        match self {
            Self::Millisecond => Some(1.0),
            Self::Second => Some(1_000.0),
            Self::Minute => Some(60_000.0),
            Self::Hour => Some(3_600_000.0),
            Self::Day | Self::Week | Self::Month | Self::Year => None,
        }
    }

    /// The span of `whole` calendar units.
    fn calendar_span(self, whole: i64) -> Result<jiff::Span, jiff::Error> {
        match self {
            Self::Day => jiff::Span::new().try_days(whole),
            Self::Week => jiff::Span::new().try_weeks(whole),
            Self::Month => jiff::Span::new().try_months(whole),
            Self::Year => jiff::Span::new().try_years(whole),
            Self::Millisecond | Self::Second | Self::Minute | Self::Hour => Ok(jiff::Span::new()),
        }
    }
}

/// `value` moved by `amount` of `unit` (`ec.l10n.addPeriod`). An exact unit (milliseconds to hours) adds its fixed
/// length. A calendar unit counts on the calendar in `zone` (the session's, [`time_zone`], when none): days and weeks
/// keep the wall time across a DST change, months and years keep the day of the month, the last day of a shorter month
/// when it has none (January 31 and a month is February 28), and a time a DST change skips or repeats resolves as jiff's
/// zoned arithmetic does. A fraction of a day or a week is added as exact time after its whole days; a month or a year
/// is moved by whole ones only. A date (a `Date`, or `yyyy-MM-dd` text, given back as text) moves by whole days, weeks,
/// months or years with no zone; another value is a timestamp (epoch millis or timestamp text, read in the session's
/// zone). Null stays null.
pub fn add_period(value: &Value, amount: f64, unit: PeriodUnit, zone: Option<&TimeZone>) -> Result<Value, Error> {
    if !amount.is_finite() {
        return Err(Error::new(format!("{amount} is not an amount of time")));
    }
    let as_date = |date: jiff::civil::Date| -> Result<jiff::civil::Date, Error> {
        if unit.exact_millis().is_some() || amount.fract() != 0.0 {
            return Err(Error::new("A date moves by whole days, weeks, months or years"));
        }
        #[allow(clippy::cast_possible_truncation)] // whole, and the span checks its range
        let span = unit
            .calendar_span(amount as i64)
            .map_err(|err| Error::new(err.to_string()))?;
        date.checked_add(span).map_err(|err| Error::new(err.to_string()))
    };
    match value {
        Value::Null => Ok(Value::Null),
        Value::Date(date) => as_date(*date).map(Value::Date),
        Value::String(text) if text.trim().len() == 10 && text.trim().as_bytes()[4] == b'-' => {
            let date: jiff::civil::Date = text
                .trim()
                .parse()
                .map_err(|_| Error::new(format!("{text} is not a date (yyyy-MM-dd)")))?;
            as_date(date).map(|date| Value::String(date.to_string()))
        }
        Value::Timestamp(stamp) => add_to_timestamp(*stamp, amount, unit, zone).map(Value::Timestamp),
        other => {
            let converted = match other {
                Value::I64(_) | Value::I32(_) | Value::F64(_) => {
                    moqui_lib::object::basic_convert(other, "Timestamp").value
                }
                Value::String(text) => match text.trim().parse::<i64>() {
                    Ok(millis) => moqui_lib::object::basic_convert(&Value::I64(millis), "Timestamp").value,
                    Err(_) => basic_convert(other, "Timestamp").value,
                },
                _ => Value::Null,
            };
            match converted {
                Value::Timestamp(stamp) => add_to_timestamp(stamp, amount, unit, zone).map(Value::Timestamp),
                _ => Err(Error::new(format!(
                    "{} is not a date or a time",
                    to_plain_string(other)
                ))),
            }
        }
    }
}

/// A timestamp moved by `amount` of `unit` ([`add_period`]).
fn add_to_timestamp(
    stamp: jiff::Timestamp,
    amount: f64,
    unit: PeriodUnit,
    zone: Option<&TimeZone>,
) -> Result<jiff::Timestamp, Error> {
    let exact = |millis: f64| -> Result<jiff::SignedDuration, Error> {
        #[allow(clippy::cast_possible_truncation)] // rounded, and far within i64 for any real period
        Ok(jiff::SignedDuration::from_millis(millis.round() as i64))
    };
    if let Some(length) = unit.exact_millis() {
        return stamp
            .checked_add(exact(amount * length)?)
            .map_err(|err| Error::new(err.to_string()));
    }
    let whole = amount.trunc();
    let fraction = amount - whole;
    if fraction != 0.0 && matches!(unit, PeriodUnit::Month | PeriodUnit::Year) {
        return Err(Error::new("A month or a year moves by whole ones"));
    }
    #[allow(clippy::cast_possible_truncation)] // whole, and the span checks its range
    let span = unit
        .calendar_span(whole as i64)
        .map_err(|err| Error::new(err.to_string()))?;
    let zone = zone.cloned().unwrap_or_else(time_zone);
    let moved = stamp
        .to_zoned_datetime(zone)
        .checked_add(span)
        .map_err(|err| Error::new(err.to_string()))?
        .timestamp();
    if fraction == 0.0 {
        return Ok(moved);
    }
    let length = if unit == PeriodUnit::Week {
        604_800_000.0
    } else {
        86_400_000.0
    };
    moved
        .checked_add(exact(fraction * length)?)
        .map_err(|err| Error::new(err.to_string()))
}

#[cfg(test)]
#[path = "l10n_tests.rs"]
mod tests;
