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

//! Number, currency, and date formatting with the Java `DecimalFormat` and date pattern subset
//! that screens use.
//!
//! Number patterns: `#`, `0`, `,` grouping, `.` decimal, literal prefix and suffix, quotes,
//! `%` and per-mille scaling, `\u{a4}` for the currency symbol, and a `;` negative sub-pattern.
//! Rounding is `HALF_EVEN`, as Java does, so 0.125 at two places is 0.12. An exponent pattern is
//! an error. Date patterns are in [`crate::datefmt`]. Separators come from a small language
//! table, not from CLDR, and a language that is not in it uses the English ones.
//!
//! The shared vectors are in `testdata/format-vectors.json`. The browser formatter is checked
//! against the same file.

use jiff::civil::{Date, DateTime, Time};
use jiff::tz::TimeZone;
use jiff::{Timestamp, ZonedDateTime};
pub use rust_decimal::prelude::ToPrimitive;
pub use rust_decimal::{Decimal, RoundingStrategy};

use crate::error::Error;

const DEFAULT_MAX_FRACTION: usize = 12;
const CURRENCY_SIGN: char = '\u{a4}';

/// The Spanish of Latin America (`419`) and of the countries that write numbers as it does, `1,234.5`, in the JDK's CLDR
/// data. Spain, and the countries not here (Argentina, Chile, Colombia), write `1.234,5`.
fn spanish_with_point(region: &str) -> bool {
    matches!(
        region,
        "419" | "BR" | "BZ" | "CU" | "DO" | "GT" | "HN" | "MX" | "NI" | "PA" | "PE" | "PR" | "SV" | "US"
    )
}

/// Grouping and decimal separators for a locale such as `en_US`, `de` or `fr-CA`.
pub fn separators(locale: &str) -> (&'static str, &'static str) {
    let language = locale.split(['_', '-']).next().unwrap_or("");
    let region = locale.split(['_', '-']).nth(1).unwrap_or("");
    match (language, region) {
        ("de" | "it", "CH") | ("de", "LI") => ("\u{2019}", "."),
        ("fr", "CH") => ("\u{202f}", ","),
        ("es", _) if spanish_with_point(region) => (",", "."),
        ("de" | "es" | "it" | "nl" | "pt" | "id" | "tr" | "da" | "el" | "ro" | "hr" | "sl", _) => (".", ","),
        ("fr", _) => ("\u{202f}", ","),
        ("ru" | "pl" | "cs" | "sk" | "sv" | "fi" | "nb" | "no" | "uk" | "bg" | "hu" | "lt" | "lv", _) => {
            ("\u{a0}", ",")
        }
        _ => (",", "."),
    }
}

/// The currency pattern of a locale, as the JDK's CLDR data has it. `number` is the digits
/// part, such as `#,##0.00`.
fn currency_pattern(locale: &str, number: &str) -> String {
    let language = locale.split(['_', '-']).next().unwrap_or("");
    let region = locale.split(['_', '-']).nth(1).unwrap_or("");
    match (language, region) {
        ("nl", "NL") => format!("{CURRENCY_SIGN}\u{a0}{number};{CURRENCY_SIGN}\u{a0}-{number}"),
        ("de" | "it", "CH") => format!("{CURRENCY_SIGN}\u{a0}{number};{CURRENCY_SIGN}-{number}"),
        ("pt", "BR") => format!("{CURRENCY_SIGN}\u{a0}{number}"),
        ("es", "PE") => format!("{CURRENCY_SIGN}\u{a0}{number}"),
        ("es", _) if spanish_with_point(region) => format!("{CURRENCY_SIGN}{number}"),
        _ if currency_suffix(language) => format!("{number}\u{a0}{CURRENCY_SIGN}"),
        _ => format!("{CURRENCY_SIGN}{number}"),
    }
}

/// Whether the currency symbol follows the number in this language. `currency_pattern` handles
/// the regions that differ.
fn currency_suffix(language: &str) -> bool {
    matches!(
        language,
        "de" | "fr"
            | "es"
            | "it"
            | "nl"
            | "pt"
            | "ru"
            | "pl"
            | "cs"
            | "sk"
            | "sv"
            | "fi"
            | "nb"
            | "no"
            | "da"
            | "uk"
            | "bg"
            | "hu"
            | "lt"
            | "lv"
            | "ro"
            | "hr"
            | "sl"
            | "el"
    )
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Layout {
    prefix: String,
    suffix: String,
    min_int: usize,
    min_frac: usize,
    max_frac: usize,
    group: usize,
    scale: i32,
}

fn parse_pattern(pattern: &str, symbol: &str) -> Result<(Layout, Option<Layout>), Error> {
    let mut halves = split_negative(pattern);
    let positive = parse_half(&halves.remove(0), symbol, pattern)?;
    let negative = match halves.pop() {
        Some(half) => {
            let mut parsed = parse_half(&half, symbol, pattern)?;
            // The negative sub-pattern only supplies the affixes.
            parsed.min_int = positive.min_int;
            parsed.min_frac = positive.min_frac;
            parsed.max_frac = positive.max_frac;
            parsed.group = positive.group;
            parsed.scale = positive.scale;
            Some(parsed)
        }
        None => None,
    };
    Ok((positive, negative))
}

fn split_negative(pattern: &str) -> Vec<String> {
    let mut halves = vec![String::new()];
    let mut quoted = false;
    for ch in pattern.chars() {
        if ch == '\'' {
            quoted = !quoted;
        }
        if ch == ';' && !quoted && halves.len() == 1 {
            halves.push(String::new());
            continue;
        }
        if let Some(last) = halves.last_mut() {
            last.push(ch);
        }
    }
    halves
}

fn parse_half(half: &str, symbol: &str, whole: &str) -> Result<Layout, Error> {
    let mut layout = Layout::default();
    let mut section = 0; // 0 prefix, 1 number, 2 suffix
    let mut in_fraction = false;
    let mut last_group_at: Option<usize> = None;
    let mut int_digits = 0;
    let chars: Vec<char> = half.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        index += 1;
        if ch == '\'' {
            let mut literal = String::new();
            if chars.get(index) == Some(&'\'') {
                literal.push('\'');
                index += 1;
            } else {
                while index < chars.len() {
                    if chars[index] == '\'' {
                        if chars.get(index + 1) != Some(&'\'') {
                            break;
                        }
                        index += 1;
                    }
                    literal.push(chars[index]);
                    index += 1;
                }
                index += 1;
            }
            push_affix(&mut layout, &mut section, &literal);
            continue;
        }
        let number_char = matches!(ch, '#' | '0' | ',' | '.');
        if number_char && section < 2 {
            section = 1;
            match ch {
                '#' => {
                    if in_fraction {
                        layout.max_frac += 1;
                    } else {
                        int_digits += 1;
                    }
                }
                '0' => {
                    if in_fraction {
                        layout.max_frac += 1;
                        layout.min_frac += 1;
                    } else {
                        int_digits += 1;
                        layout.min_int += 1;
                    }
                }
                ',' => last_group_at = Some(int_digits),
                _ => in_fraction = true,
            }
            continue;
        }
        if ch == 'E' && section == 1 {
            return Err(Error::new(format!("exponent number pattern is not supported: {whole}")));
        }
        let text = match ch {
            CURRENCY_SIGN => symbol.to_string(),
            '%' => {
                layout.scale = 2;
                "%".to_string()
            }
            '\u{2030}' => {
                layout.scale = 3;
                "\u{2030}".to_string()
            }
            other => other.to_string(),
        };
        push_affix(&mut layout, &mut section, &text);
    }
    if let Some(at) = last_group_at {
        layout.group = int_digits - at;
    }
    Ok(layout)
}

fn push_affix(layout: &mut Layout, section: &mut usize, text: &str) {
    if *section == 0 {
        layout.prefix.push_str(text);
    } else {
        *section = 2;
        layout.suffix.push_str(text);
    }
}

/// Digits of `value` rounded half-even to `max_frac` places, as `(integer, fraction)` text.
fn digits(value: Decimal, layout: &Layout) -> (String, String) {
    let mut value = value.abs();
    for _ in 0..layout.scale {
        value = value.checked_mul(Decimal::TEN).unwrap_or(value);
    }
    let max_frac = u32::try_from(layout.max_frac).unwrap_or(u32::MAX).min(28);
    let rounded = value.round_dp_with_strategy(max_frac, RoundingStrategy::MidpointNearestEven);
    // with no precision: `Decimal` panics on one that takes it past the digits it can hold
    let text = rounded.to_string();
    let (int_part, frac_part) = text.split_once('.').unwrap_or((text.as_str(), ""));
    let mut frac = frac_part.trim_end_matches('0').to_string();
    while frac.len() < layout.min_frac {
        frac.push('0');
    }
    let mut int_text = int_part.trim_start_matches('0').to_string();
    while int_text.len() < layout.min_int {
        int_text.insert(0, '0');
    }
    // Java prints a zero integer digit when the pattern asks for none, so `#.##` gives 0.5 and 0.
    if int_text.is_empty() {
        int_text.push('0');
    }
    (int_text, frac)
}

fn group_digits(int_text: &str, size: usize, separator: &str) -> String {
    if size == 0 || int_text.len() <= size {
        return int_text.to_string();
    }
    let mut out = String::new();
    let lead = int_text.len() % size;
    if lead > 0 {
        out.push_str(&int_text[..lead]);
    }
    let mut at = lead;
    while at < int_text.len() {
        if !out.is_empty() {
            out.push_str(separator);
        }
        out.push_str(&int_text[at..at + size]);
        at += size;
    }
    out
}

fn render(value: Decimal, positive: &Layout, negative: Option<&Layout>, locale: &str) -> String {
    let (group_sep, decimal_sep) = separators(locale);
    let (int_text, frac) = digits(value, positive);
    let zero = int_text.chars().all(|c| c == '0') && frac.chars().all(|c| c == '0');
    let negative_value = value.is_sign_negative() && !zero;
    let used = if negative_value { negative } else { None };
    let (prefix, suffix) = match used {
        Some(layout) => (layout.prefix.clone(), layout.suffix.clone()),
        None if negative_value => (format!("-{}", positive.prefix), positive.suffix.clone()),
        None => (positive.prefix.clone(), positive.suffix.clone()),
    };
    let mut out = prefix;
    out.push_str(&group_digits(&int_text, positive.group, group_sep));
    if !frac.is_empty() {
        out.push_str(decimal_sep);
        out.push_str(&frac);
    }
    out.push_str(&suffix);
    out
}

/// A number as a program, or a browser's number input in any locale, writes it: digits with a `.` before the fraction
/// (`65000.5`, `.5`). None for other text, and for one that is as well a number grouped by `.` where `grouping` is that
/// (`1.234`, and not `12.34`, `0.125` or `1.2340`).
fn plain_decimal(text: &str, grouping: &str) -> Option<Decimal> {
    let all_digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    let (whole, fraction) = text.strip_prefix(['-', '+']).unwrap_or(text).split_once('.')?;
    if fraction.is_empty() || !all_digits(whole) || !all_digits(fraction) {
        return None;
    }
    let grouped = fraction.len() == 3 && matches!(whole.len(), 1..=3) && !whole.starts_with('0');
    if grouped && grouping.contains('.') {
        return None;
    }
    text.parse().ok()
}

/// The `plain` text of a number (`65000.5`) as a form or a link sends it for [`parse_decimal`] to read in `locale`: as it
/// is, but for the one form that is another number there, `1.234` where `.` groups, which gets a zero (`1.2340`).
pub fn sent_decimal(plain: String, locale: &str) -> String {
    let (grouping, _) = separators(locale);
    if plain_decimal(&plain, "").is_some() && plain_decimal(&plain, grouping).is_none() {
        plain + "0"
    } else {
        plain
    }
}

/// Whether [`sent_decimal`] changes any number in `locale`: whether it groups digits with a `.`.
pub fn groups_with_point(locale: &str) -> bool {
    separators(locale).0.contains('.')
}

/// A number written for `locale`, as Java's `BigDecimalValidator` reads it: the locale's grouping separator (or a
/// space) is dropped and its decimal separator is the point. A leading `-` or `+` is the sign. None for text that is
/// not a number. Unlike Java, text that is a number only with a `.` before its fraction is that number where `.` groups
/// too: a browser's number input sends `65000.5` in every locale, and Java reads it as 650005 in a German one.
pub fn parse_decimal(text: &str, locale: &str) -> Option<Decimal> {
    let (grouping, decimal) = separators(locale);
    if let Some(plain) = plain_decimal(text.trim(), grouping) {
        return Some(plain);
    }
    let mut plain = String::with_capacity(text.len());
    for ch in text.trim().chars() {
        if grouping.contains(ch) || matches!(ch, '\u{a0}' | '\u{202f}' | ' ') && !decimal.contains(ch) {
            continue;
        }
        if decimal.contains(ch) {
            plain.push('.');
        } else {
            plain.push(ch);
        }
    }
    if plain.is_empty() || plain.matches('.').count() > 1 {
        return None;
    }
    plain.parse().ok()
}

/// [`parse_decimal`] of a number written as one: its grouping separators stand between groups, so `1,5` is none where a
/// comma groups, and not 15; and one with no separator but a `.` (`1234.5`) is read as a program writes it, where a `.`
/// between groups does not say otherwise.
pub fn parse_decimal_strict(text: &str, locale: &str) -> Option<Decimal> {
    let text = text.trim();
    let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
    let (grouping, decimal) = separators(locale);
    let all_digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    let (whole, fraction) = digits
        .split_once(|ch| decimal.contains(ch))
        .map_or((digits, None), |(whole, fraction)| (whole, Some(fraction)));
    let is_group = |ch: char| grouping.contains(ch) || matches!(ch, '\u{a0}' | '\u{202f}' | ' ');
    let groups: Vec<&str> = whole.split(is_group).collect();
    let grouped = match groups.as_slice() {
        [whole] => all_digits(whole),
        [first, between @ .., last] => {
            all_digits(first)
                && first.len() <= 3
                && between
                    .iter()
                    .all(|group| all_digits(group) && matches!(group.len(), 2 | 3))
                && all_digits(last)
                && last.len() == 3
        }
        [] => false,
    };
    if grouped && fraction.is_none_or(all_digits) {
        return parse_decimal(text, locale);
    }
    let plain = digits
        .split_once('.')
        .is_some_and(|(whole, part)| all_digits(whole) && all_digits(part));
    if plain {
        text.parse().ok()
    } else {
        None
    }
}

/// The digits of `body`, `decimal` before the fraction and `grouping` (none when it is empty) between groups. None for
/// text with anything else.
fn locale_digits(body: &str, grouping: &str, decimal: &str) -> Option<Decimal> {
    let mut plain = String::with_capacity(body.len());
    for ch in body.chars() {
        if ch.is_ascii_digit() {
            plain.push(ch);
        } else if decimal.contains(ch) {
            plain.push('.');
        } else if !grouping.is_empty() && (grouping.contains(ch) || matches!(ch, '\u{a0}' | '\u{202f}')) {
            continue;
        } else {
            return None;
        }
    }
    if plain.is_empty() || plain == "." || plain.matches('.').count() > 1 {
        return None;
    }
    plain.parse().ok()
}

/// A number written by the `DecimalFormat` `pattern` for `locale`, as Java's `BigDecimalValidator.validate(text,
/// pattern, locale)` reads it: the pattern's prefix and suffix around the digits (the negative sub-pattern's, else `-`
/// before the prefix, for a negative number), the locale's decimal separator, its grouping separator only when the
/// pattern groups, and a `%` or per-mille pattern scaled back. Digits with a `.` before the fraction read as
/// [`parse_decimal`] reads them. None for text the pattern does not read.
pub fn parse_decimal_pattern(text: &str, pattern: &str, locale: &str) -> Option<Decimal> {
    let (positive, negative) = parse_pattern(pattern, "").ok()?;
    let text = text.trim();
    let implicit = Layout {
        prefix: format!("-{}", positive.prefix),
        ..positive.clone()
    };
    let negative = negative.unwrap_or(implicit);
    let strip = |layout: &Layout| {
        text.strip_prefix(layout.prefix.as_str())
            .and_then(|rest| rest.strip_suffix(layout.suffix.as_str()))
    };
    // The longer prefix first, so `-` is not read as part of the digits.
    let (body, negate) = match (strip(&negative), strip(&positive)) {
        (Some(body), _) if negative.prefix.len() >= positive.prefix.len() => (body, true),
        (_, Some(body)) => (body, false),
        (Some(body), None) => (body, true),
        (None, None) => return None,
    };
    let (grouping, decimal) = separators(locale);
    let grouping = if positive.group > 0 { grouping } else { "" };
    let mut value = match plain_decimal(body, grouping) {
        Some(plain) if !body.starts_with(['-', '+']) => plain,
        _ => locale_digits(body, grouping, decimal)?,
    };
    for _ in 0..positive.scale {
        value = value.checked_div(Decimal::TEN)?;
    }
    Some(if negate { -value } else { value })
}

/// A number as text. With no `pattern` it has grouping, at least one integer digit and up to 12
/// fraction digits, which is what `L10nFacade.format` does for a number with no format.
///
/// # Errors
///
/// Returns an error for a pattern with an exponent.
pub fn format_number(value: Decimal, pattern: Option<&str>, locale: &str) -> Result<String, Error> {
    let pattern = match pattern.filter(|text| !text.is_empty()) {
        Some(text) => text.to_string(),
        None => format!("#,##0.{}", "#".repeat(DEFAULT_MAX_FRACTION)),
    };
    let (positive, negative) = parse_pattern(&pattern, "")?;
    Ok(render(value, &positive, negative.as_ref(), locale))
}

/// A number from a float, using the shortest decimal text for it as Java does.
///
/// # Errors
///
/// Same as [`format_number`], and an error for NaN or infinity.
pub fn format_float(value: f64, pattern: Option<&str>, locale: &str) -> Result<String, Error> {
    if !value.is_finite() {
        return Err(Error::new("cannot format a number that is not finite"));
    }
    let decimal = format!("{value}")
        .parse::<Decimal>()
        .or_else(|_| format!("{value:e}").parse::<Decimal>())
        .map_err(|err| Error::new(format!("cannot format {value}: {err}")))?;
    format_number(decimal, pattern, locale)
}

/// Currency text. `symbol` is the currency symbol or empty to hide it. The fraction digit count
/// is both the minimum and the maximum.
pub fn format_currency(value: Decimal, symbol: &str, fraction_digits: usize, locale: &str) -> String {
    let frac = if fraction_digits > 0 {
        format!(".{}", "0".repeat(fraction_digits))
    } else {
        String::new()
    };
    let number = format!("#,##0{frac}");
    let pattern = if symbol.is_empty() {
        number
    } else {
        currency_pattern(locale, &number)
    };
    match parse_pattern(&pattern, symbol) {
        Ok((positive, negative)) => render(value, &positive, negative.as_ref(), locale),
        Err(_) => value.to_string(),
    }
}

/// A time stamp in `zone` and `locale`. The default pattern is `yyyy-MM-dd HH:mm`. A language of
/// `zh` prints `1月` and `周一` and counts weeks from Monday. Any other locale uses English names
/// and weeks from Sunday.
///
/// # Errors
///
/// Returns an error for a date pattern letter that is not supported.
pub fn format_timestamp(
    value: Timestamp,
    pattern: Option<&str>,
    zone: &TimeZone,
    locale: &str,
) -> Result<String, Error> {
    let zoned: ZonedDateTime = value.to_zoned_datetime(zone.clone());
    crate::datefmt::format_in(
        &zoned,
        pattern.filter(|text| !text.is_empty()).unwrap_or("yyyy-MM-dd HH:mm"),
        locale,
    )
}

/// A date in `locale`. Dates have no zone, so the civil date is formatted as is. Default `yyyy-MM-dd`.
/// A language of `zh` prints `1月` and `周一` and counts weeks from Monday.
///
/// # Errors
///
/// Returns an error for a date pattern letter that is not supported.
pub fn format_date(value: Date, pattern: Option<&str>, locale: &str) -> Result<String, Error> {
    let zoned = value
        .to_datetime(Time::midnight())
        .to_zoned_datetime(TimeZone::UTC)
        .map_err(|err| Error::new(err.to_string()))?;
    crate::datefmt::format_in(
        &zoned,
        pattern.filter(|text| !text.is_empty()).unwrap_or("yyyy-MM-dd"),
        locale,
    )
}

/// A time of day in `locale`. Default `HH:mm:ss`. A language of `zh` prints `周一` for a weekday letter.
///
/// # Errors
///
/// Returns an error for a date pattern letter that is not supported.
pub fn format_time(value: Time, pattern: Option<&str>, locale: &str) -> Result<String, Error> {
    let zoned = DateTime::from_parts(Date::constant(1970, 1, 1), value)
        .to_zoned_datetime(TimeZone::UTC)
        .map_err(|err| Error::new(err.to_string()))?;
    crate::datefmt::format_in(
        &zoned,
        pattern.filter(|text| !text.is_empty()).unwrap_or("HH:mm:ss"),
        locale,
    )
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use jiff::tz::TimeZone;
    use jiff::Timestamp;
    use rust_decimal::Decimal;

    use super::*;

    #[test]
    fn a_strict_number_is_grouped_as_numbers_are() {
        let read =
            |text: &str, locale: &str| super::parse_decimal_strict(text, locale).map(|number| number.to_string());
        for (text, locale, number) in [
            ("1234.5", "en_US", "1234.5"),
            ("-1,234.50", "en_US", "-1234.50"),
            ("1.234,5", "de", "1234.5"),
            ("1234.5", "de", "1234.5"),
            ("12,34,567", "en_IN", "1234567"),
            ("1 234,5", "fr", "1234.5"),
            ("+7", "en_US", "7"),
        ] {
            assert_eq!(read(text, locale).as_deref(), Some(number), "{text} {locale}");
        }
        for text in [
            "1,5", "1,2345", ",5", "1,,234", "1.2.3", "12a", "", "-", "$5", "1,234,5",
        ] {
            assert_eq!(read(text, "en_US"), None, "{text}");
        }
    }

    #[test]
    fn shared_vectors() {
        let text = include_str!("../testdata/format-vectors.json");
        let vectors: serde_json::Value = serde_json::from_str(text).expect("vectors parse");
        let list = vectors.as_array().expect("vectors are a list");
        assert!(list.len() > 20);
        for vector in list {
            let kind = vector["kind"].as_str().unwrap_or("");
            let expect = vector["expect"].as_str().expect("expect");
            let locale = vector["locale"].as_str().unwrap_or("en_US");
            let pattern = vector["pattern"].as_str();
            let got = match kind {
                "number" => {
                    let value = Decimal::from_str(vector["value"].as_str().expect("value")).expect("decimal");
                    format_number(value, pattern, locale).expect("number")
                }
                "currency" => {
                    let value = Decimal::from_str(vector["value"].as_str().expect("value")).expect("decimal");
                    let digits = usize::try_from(vector["fractionDigits"].as_u64().unwrap_or(2)).unwrap_or(2);
                    format_currency(value, vector["symbol"].as_str().unwrap_or(""), digits, locale)
                }
                "timestamp" => {
                    let value = Timestamp::from_str(vector["value"].as_str().expect("value")).expect("timestamp");
                    let zone = TimeZone::get(vector["tz"].as_str().unwrap_or("UTC")).expect("zone");
                    format_timestamp(value, pattern, &zone, locale).expect("timestamp")
                }
                "date" => {
                    let value = Date::from_str(vector["value"].as_str().expect("value")).expect("date");
                    format_date(value, pattern, locale).expect("date")
                }
                "time" => {
                    let value = Time::from_str(vector["value"].as_str().expect("value")).expect("time");
                    format_time(value, pattern, locale).expect("time")
                }
                other => panic!("unknown vector kind {other}"),
            };
            assert_eq!(got, expect, "{vector}");
        }
    }

    #[test]
    fn half_even_rounding() {
        let value = Decimal::from_str("0.125").unwrap();
        assert_eq!(format_number(value, Some("0.00"), "en_US").unwrap(), "0.12");
        let value = Decimal::from_str("0.135").unwrap();
        assert_eq!(format_number(value, Some("0.00"), "en_US").unwrap(), "0.14");
        let value = Decimal::from_str("2.5").unwrap();
        assert_eq!(format_number(value, Some("0"), "en_US").unwrap(), "2");
    }

    #[test]
    fn a_number_has_as_many_digits_as_a_decimal_holds() {
        let shown = |text: &str, pattern: Option<&str>| {
            format_number(Decimal::from_str(text).unwrap(), pattern, "en_US").unwrap()
        };
        let twenty = "12345678901234567890";
        assert_eq!(shown(twenty, None), "12,345,678,901,234,567,890");
        assert_eq!(shown(twenty, Some("0.00")), "12345678901234567890.00");
        assert_eq!(shown(&format!("-{twenty}.5"), None), "-12,345,678,901,234,567,890.5");
        // half-even, to the even digit below and above
        assert_eq!(shown(&format!("{twenty}.125"), Some("0.00")), "12345678901234567890.12");
        assert_eq!(shown(&format!("{twenty}.135"), Some("0.00")), "12345678901234567890.14");
        assert_eq!(shown(&format!("{twenty}.5"), Some("0")), twenty);
        let most = "1234567890123456789012345678";
        assert_eq!(shown(most, None), "1,234,567,890,123,456,789,012,345,678");
        assert_eq!(shown(most, Some("0.00")), format!("{most}.00"));
        assert_eq!(
            shown("123456789012345678901234567.5", Some("0")),
            "123456789012345678901234568"
        );
        assert_eq!(
            shown("79228162514264337593543950335", Some("0.0")),
            "79228162514264337593543950335.0"
        );
    }

    #[test]
    fn floats_use_their_shortest_text() {
        assert_eq!(format_float(0.125, Some("0.00"), "en_US").unwrap(), "0.12");
        assert_eq!(format_float(1234.5, None, "en_US").unwrap(), "1,234.5");
        assert!(format_float(f64::NAN, None, "en_US").is_err());
    }

    #[test]
    fn an_exponent_pattern_is_an_error() {
        assert!(format_number(Decimal::ONE, Some("0.###E0"), "en_US").is_err());
    }

    /// `BigDecimalValidator.validate(text, pattern, locale)`: the pattern's affixes, the locale's separators, grouping
    /// only when the pattern groups, and a percent scaled back.
    #[test]
    fn a_number_reads_by_its_pattern() {
        let read = |text: &str, pattern: &str, locale: &str| parse_decimal_pattern(text, pattern, locale);
        let decimal = |text: &str| Some(Decimal::from_str(text).unwrap());
        assert_eq!(read("1,234.50", "#,##0.00", "en_US"), decimal("1234.50"));
        assert_eq!(read("1.234,5", "#,##0.00", "de"), decimal("1234.5"));
        assert_eq!(read("-12.5", "0.00", "en_US"), decimal("-12.5"));
        assert_eq!(read("(12.5)", "0.00;(0.00)", "en_US"), decimal("-12.5"));
        assert_eq!(read("$12", "'$'0", "en_US"), decimal("12"));
        assert_eq!(read("50%", "0%", "en_US"), decimal("0.5"));
        // no grouping in the pattern, no prefix in the text, and text that is not a number do not read
        assert_eq!(read("1,234", "0", "en_US"), None);
        assert_eq!(read("12", "'$'0", "en_US"), None);
        assert_eq!(read("abc", "0.00", "en_US"), None);
        // what a number input sends, where a comma is the decimal separator
        assert_eq!(read("65000.5", "#,##0.00", "de"), decimal("65000.5"));
        assert_eq!(read("1.234", "#,##0.00", "de"), decimal("1234"));
        assert_eq!(read("1.234", "0.000", "de"), decimal("1.234"));
        assert_eq!(read("-65000.5", "#,##0.00", "fr"), decimal("-65000.5"));
        assert_eq!(read("--5.5", "0.00", "en_US"), None);
    }

    /// A number input sends `65000.5` in every locale; a number a person writes reads by the locale.
    #[test]
    fn a_plain_decimal_reads_as_one_in_every_locale() {
        let read = |text: &str, locale: &str| parse_decimal(text, locale).map(|number| number.normalize().to_string());
        for locale in ["en_US", "de_DE", "fr_FR", "pt_BR", "de_CH"] {
            for (text, number) in [
                ("65000", "65000"),
                ("65000.5", "65000.5"),
                ("-65000.50", "-65000.5"),
                ("12.34", "12.34"),
                (".5", "0.5"),
                ("0.125", "0.125"),
                ("1234.567", "1234.567"),
                // the zero a page sends after a decimal of three places
                ("1.2340", "1.234"),
            ] {
                assert_eq!(read(text, locale).as_deref(), Some(number), "{text} {locale}");
            }
        }
        for (text, locale, number) in [
            ("65.000", "de_DE", "65000"),
            ("-1.234", "de_DE", "-1234"),
            ("1.234.567", "de_DE", "1234567"),
            ("65.000,5", "de_DE", "65000.5"),
            ("1.234", "en_US", "1.234"),
            ("1.234", "fr_FR", "1.234"),
            ("65,000", "en_US", "65000"),
        ] {
            assert_eq!(read(text, locale).as_deref(), Some(number), "{text} {locale}");
        }
        for text in ["", ".", "12a.5"] {
            assert_eq!(read(text, "de_DE"), None, "{text}");
        }
        // Spanish by country, and what a page sends of a number for each to read
        for (locale, grouped, sent) in [
            ("es", "65.000,5", "1.2340"),
            ("es_ES", "65.000,5", "1.2340"),
            ("es_AR", "65.000,5", "1.2340"),
            ("es_US", "65,000.5", "1.234"),
            ("es_419", "65,000.5", "1.234"),
            ("es_MX", "65,000.5", "1.234"),
            ("de_LI", "65\u{2019}000.5", "1.234"),
            ("fr_FR", "65\u{202f}000,5", "1.234"),
        ] {
            assert_eq!(read(grouped, locale).as_deref(), Some("65000.5"), "{locale}");
            assert_eq!(sent_decimal("1.234".into(), locale), sent, "{locale}");
            assert_eq!(read(sent, locale).as_deref(), Some("1.234"), "{locale}");
            for same in ["65000", "0.125", "1234.567", "12.5", "text"] {
                assert_eq!(sent_decimal(same.into(), locale), same, "{locale}");
            }
        }
    }
}
