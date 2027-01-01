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

//! Java `DateTimeFormatter` and `SimpleDateFormat` patterns.
//!
//! The letters are `SimpleDateFormat`'s: `G y Y u M L w W d D F E a h H k K m s S Z X x z`,
//! quoted literals, and `''` for a quote. Any other ASCII letter is an error, so a pattern this
//! does not understand is reported instead of printed wrong. `u` is the year, as `DateTimeFormatter`
//! has it (`SimpleDateFormat`'s day number of the week is not used by the screens). Names and the
//! week fields follow the locale's language, from its table in `LANGUAGES`: English, Chinese and
//! Spanish, and English for any other. Another language is another table, here and in the browser's
//! copy (`DATE_NAMES` in `MoquiL10n.js`). `Y`, `w` and `W` start the week on Sunday, in Chinese on
//! Monday, and week 1 of a year (or month) is the one that holds its first day. `a` is `AM`/`PM`,
//! in Spanish `a. m.`/`p. m.`, and `G` is `AD`/`BC` in every locale. Zone letters follow
//! `SimpleDateFormat`, which `L10nFacade` uses: `z` is the short name (`PST`), `Z` is `-0800` at
//! any count, and `X`, `XX`, `XXX` are `-08`, `-0800`, `-08:00`.

use jiff::civil::Weekday;
use jiff::ZonedDateTime;

use crate::error::Error;

/// The words a language writes in a date, and how it counts weeks.
struct DateNames {
    /// The language code a locale starts with (`es` of `es_MX`).
    language: &'static str,
    months: [&'static str; 12],
    short_months: [&'static str; 12],
    /// From Sunday.
    weekdays: [&'static str; 7],
    short_weekdays: [&'static str; 7],
    /// Other names of a weekday that [`parse`] reads and nothing writes.
    read_weekdays: &'static [&'static str],
    /// Before noon, and from noon.
    day_periods: [&'static str; 2],
    /// Whether the week fields count from Monday rather than Sunday.
    monday_weeks: bool,
}

/// English first: a locale of a language with no table here uses it. [`parse`] reads the names of all of them, so a
/// name that two languages write has to be the same month in both.
static LANGUAGES: [DateNames; 3] = [
    DateNames {
        language: "en",
        months: [
            "January",
            "February",
            "March",
            "April",
            "May",
            "June",
            "July",
            "August",
            "September",
            "October",
            "November",
            "December",
        ],
        short_months: [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ],
        weekdays: [
            "Sunday",
            "Monday",
            "Tuesday",
            "Wednesday",
            "Thursday",
            "Friday",
            "Saturday",
        ],
        short_weekdays: ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"],
        read_weekdays: &[],
        day_periods: ["AM", "PM"],
        monday_weeks: false,
    },
    DateNames {
        language: "zh",
        months: [
            "1月", "2月", "3月", "4月", "5月", "6月", "7月", "8月", "9月", "10月", "11月", "12月",
        ],
        short_months: [
            "1月", "2月", "3月", "4月", "5月", "6月", "7月", "8月", "9月", "10月", "11月", "12月",
        ],
        weekdays: ["周日", "周一", "周二", "周三", "周四", "周五", "周六"],
        short_weekdays: ["周日", "周一", "周二", "周三", "周四", "周五", "周六"],
        read_weekdays: &["星期日", "星期一", "星期二", "星期三", "星期四", "星期五", "星期六"],
        day_periods: ["AM", "PM"],
        monday_weeks: true,
    },
    DateNames {
        language: "es",
        months: [
            "enero",
            "febrero",
            "marzo",
            "abril",
            "mayo",
            "junio",
            "julio",
            "agosto",
            "septiembre",
            "octubre",
            "noviembre",
            "diciembre",
        ],
        // `sep` as Latin America writes it, not Spain's `sept`: each is three letters, as in English
        short_months: [
            "ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic",
        ],
        weekdays: ["domingo", "lunes", "martes", "miércoles", "jueves", "viernes", "sábado"],
        short_weekdays: ["dom", "lun", "mar", "mié", "jue", "vie", "sáb"],
        read_weekdays: &[],
        day_periods: ["a.\u{a0}m.", "p.\u{a0}m."],
        monday_weeks: false,
    },
];

/// The names of the language of `locale` (`zh`, `zh_CN`, `es-MX`), else the English ones.
fn names_of(locale: &str) -> &'static DateNames {
    let language = locale.split(['_', '-']).next().unwrap_or("");
    LANGUAGES
        .iter()
        .find(|names| names.language.eq_ignore_ascii_case(language))
        .unwrap_or(&LANGUAGES[0])
}

/// Format `zoned` with a Java date pattern in English, with weeks from Sunday.
///
/// # Errors
///
/// Returns an error for a pattern letter outside the supported subset or an unclosed quote.
pub fn format(zoned: &ZonedDateTime, pattern: &str) -> Result<String, Error> {
    format_in(zoned, pattern, "")
}

/// Format `zoned` with a Java date pattern in the language of `locale`, one with a table in `LANGUAGES`. Any other locale, including an
/// empty one, uses English names and weeks from Sunday.
///
/// # Errors
///
/// Returns an error for a pattern letter outside the supported subset or an unclosed quote.
pub fn format_in(zoned: &ZonedDateTime, pattern: &str, locale: &str) -> Result<String, Error> {
    let names = names_of(locale);
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::with_capacity(pattern.len() + 8);
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if ch == '\'' {
            if chars.get(index + 1) == Some(&'\'') {
                out.push('\'');
                index += 2;
                continue;
            }
            let mut end = index + 1;
            loop {
                match chars.get(end) {
                    None => return Err(Error::new(format!("unclosed quote in date pattern {pattern}"))),
                    Some('\'') if chars.get(end + 1) == Some(&'\'') => {
                        out.push('\'');
                        end += 2;
                    }
                    Some('\'') => break,
                    Some(other) => {
                        out.push(*other);
                        end += 1;
                    }
                }
            }
            index = end + 1;
            continue;
        }
        if !ch.is_ascii_alphabetic() {
            out.push(ch);
            index += 1;
            continue;
        }
        let mut count = 1;
        while chars.get(index + count) == Some(&ch) {
            count += 1;
        }
        field(zoned, ch, count, pattern, names, &mut out)?;
        index += count;
    }
    Ok(out)
}

fn field(
    zoned: &ZonedDateTime,
    letter: char,
    count: usize,
    pattern: &str,
    names: &DateNames,
    out: &mut String,
) -> Result<(), Error> {
    match letter {
        'G' => out.push_str(if zoned.year() > 0 { "AD" } else { "BC" }),
        'y' | 'u' => {
            let year = i32::from(zoned.year());
            if count == 2 {
                pad(out, i64::from(year.rem_euclid(100)), 2);
            } else {
                pad(out, i64::from(year), count);
            }
        }
        'M' | 'L' => {
            let month = usize::try_from(zoned.month()).unwrap_or(1).clamp(1, 12);
            match count {
                1 | 2 => pad(out, month as i64, count),
                3 => out.push_str(names.short_months[month - 1]),
                _ => out.push_str(names.months[month - 1]),
            }
        }
        'd' => pad(out, i64::from(zoned.day()), count),
        'D' => pad(out, i64::from(zoned.day_of_year()), count),
        'F' => pad(out, i64::from((zoned.day() - 1) / 7 + 1), count),
        'W' => {
            let first = zoned.date().first_of_month();
            let lead = week_origin(first.weekday(), names.monday_weeks);
            pad(out, (i64::from(zoned.day()) - 1 + lead) / 7 + 1, count);
        }
        'w' => pad(out, week_of_year(zoned.date(), names.monday_weeks).1, count),
        'Y' => {
            let year = week_of_year(zoned.date(), names.monday_weeks).0;
            if count == 2 {
                pad(out, year.rem_euclid(100), 2);
            } else {
                pad(out, year, count);
            }
        }
        'E' => {
            // 0 to 6, from Sunday
            let weekday = usize::from(zoned.weekday().to_sunday_zero_offset().unsigned_abs());
            out.push_str(if count >= 4 {
                names.weekdays[weekday]
            } else {
                names.short_weekdays[weekday]
            });
        }
        'a' => out.push_str(names.day_periods[usize::from(zoned.hour() >= 12)]),
        'H' => pad(out, i64::from(zoned.hour()), count),
        'k' => pad(out, if zoned.hour() == 0 { 24 } else { i64::from(zoned.hour()) }, count),
        'K' => pad(out, i64::from(zoned.hour() % 12), count),
        'h' => {
            let hour = i64::from(zoned.hour() % 12);
            pad(out, if hour == 0 { 12 } else { hour }, count);
        }
        'm' => pad(out, i64::from(zoned.minute()), count),
        's' => pad(out, i64::from(zoned.second()), count),
        'S' => {
            let nanos = format!("{:09}", zoned.subsec_nanosecond().max(0));
            let take = count.min(9);
            out.push_str(&nanos[..take]);
            for _ in take..count {
                out.push('0');
            }
        }
        'Z' => offset(out, zoned.offset().seconds(), OffsetWidth::Minutes, false),
        'X' | 'x' => {
            let width = match count {
                1 => OffsetWidth::Hours,
                2 => OffsetWidth::Minutes,
                _ => OffsetWidth::Colon,
            };
            offset(out, zoned.offset().seconds(), width, letter == 'X');
        }
        'z' => out.push_str(&zone_text(zoned)),
        _ => {
            return Err(Error::new(format!(
                "date pattern letter {letter} is not supported in {pattern}"
            )))
        }
    }
    Ok(())
}

/// The week year and week of `date`. Weeks start on Monday when `monday` is set, otherwise on Sunday.
/// Week 1 is the week that holds January 1, so the last days of December can be week 1 of the next year.
fn week_of_year(date: jiff::civil::Date, monday: bool) -> (i64, i64) {
    let year = i64::from(date.year());
    let weekday = week_origin(date.weekday(), monday);
    let week_start_day = i64::from(date.day_of_year()) - weekday;
    let days_in_year = i64::from(date.days_in_year());
    // The week holds next January 1 when it runs past the year's last day.
    if week_start_day + 6 > days_in_year {
        return (year + 1, 1);
    }
    let jan1_weekday = week_origin(date.first_of_year().weekday(), monday);
    (year, (i64::from(date.day_of_year()) - 1 + jan1_weekday) / 7 + 1)
}

/// Days from the week's first day to `weekday`: Monday is 0 when `monday` is set, otherwise Sunday is 0.
fn week_origin(weekday: Weekday, monday: bool) -> i64 {
    i64::from(if monday {
        weekday.to_monday_zero_offset()
    } else {
        weekday.to_sunday_zero_offset()
    })
}

fn pad(out: &mut String, value: i64, width: usize) {
    let text = value.unsigned_abs().to_string();
    if value < 0 {
        out.push('-');
    }
    for _ in text.len()..width {
        out.push('0');
    }
    out.push_str(&text);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OffsetWidth {
    /// `+HH`, for `X`.
    Hours,
    /// `+HHMM`, for `Z` at any count and `XX`.
    Minutes,
    /// `+HH:MM`, for `XXX`.
    Colon,
}

/// A zone offset. `X` prints `Z` for a zero offset.
fn offset(out: &mut String, seconds: i32, width: OffsetWidth, z_for_zero: bool) {
    if seconds == 0 && z_for_zero {
        out.push('Z');
        return;
    }
    out.push(if seconds < 0 { '-' } else { '+' });
    let total = seconds.unsigned_abs() / 60;
    pad(out, i64::from(total / 60), 2);
    match width {
        OffsetWidth::Hours => {}
        OffsetWidth::Minutes => pad(out, i64::from(total % 60), 2),
        OffsetWidth::Colon => {
            out.push(':');
            pad(out, i64::from(total % 60), 2);
        }
    }
}

/// The short zone name as `SimpleDateFormat` prints it, such as `PST` or `CET`. A zone whose
/// tz database abbreviation is only an offset, such as `-03`, prints as `GMT-03:00`.
fn zone_text(zoned: &ZonedDateTime) -> String {
    let info = zoned.time_zone().to_offset_info(zoned.timestamp());
    let abbreviation = info.abbreviation();
    if !abbreviation.is_empty() && abbreviation.chars().all(|ch| ch.is_ascii_alphabetic()) {
        return abbreviation.to_string();
    }
    let mut text = String::from("GMT");
    offset(&mut text, zoned.offset().seconds(), OffsetWidth::Colon, false);
    text
}

/// How many characters of `text` are `name` at its start, in any case. A space in the name reads any spaces or none, so
/// `a. m.` with its no-break space is also `a.m.`.
fn name_length(text: &[char], name: &str) -> Option<usize> {
    let mut at = 0;
    for expected in name.chars() {
        if expected.is_whitespace() {
            while text.get(at).is_some_and(|ch| ch.is_whitespace()) {
                at += 1;
            }
        } else {
            if !text.get(at)?.to_lowercase().eq(expected.to_lowercase()) {
                return None;
            }
            at += 1;
        }
    }
    Some(at)
}

/// The longest of `names` at the start of `text`, with its length: `marzo` rather than `mar`.
fn read_name<T>(text: &[char], names: impl Iterator<Item = (T, &'static str)>) -> Option<(T, usize)> {
    let found = names.filter_map(|(value, name)| Some((value, name_length(text, name)?)));
    found.max_by_key(|(_, length)| *length)
}

/// A month name of any language at the start of `text`: the month from 0, and the name's length.
fn read_month(text: &[char]) -> Option<(usize, usize)> {
    let lists = LANGUAGES.iter().flat_map(|names| [&names.months, &names.short_months]);
    read_name(text, lists.flat_map(|list| list.iter().copied().enumerate()))
}

/// The length of the weekday at the start of `text`: a name of any language, or a longer word of English letters (the
/// weekday of a language with no table, or one written without its accents). Zero when there is none.
fn weekday_length(text: &[char]) -> usize {
    let word = text.iter().take_while(|ch| ch.is_ascii_alphabetic()).count();
    let names = LANGUAGES.iter().flat_map(|names| {
        let written = names.weekdays.iter().chain(&names.short_weekdays);
        written.chain(names.read_weekdays).copied()
    });
    read_name(text, names.map(|name| ((), name))).map_or(word, |((), length)| length.max(word))
}

/// An AM or PM marker of any language at the start of `text`: whether it is PM, and its length.
fn read_day_period(text: &[char]) -> Option<(bool, usize)> {
    let periods = LANGUAGES.iter().flat_map(|names| {
        let [am, pm] = names.day_periods;
        [(false, am), (true, pm)]
    });
    read_name(text, periods)
}

/// The fields a Java date pattern read from text. A field the pattern does not have is `None`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ParsedDate {
    pub year: Option<i16>,
    pub month: Option<i8>,
    pub day: Option<i8>,
    pub hour: Option<i8>,
    pub minute: Option<i8>,
    pub second: Option<i8>,
    /// From `S`, which Java reads as a count of milliseconds.
    pub millisecond: Option<i32>,
    /// From `Z`, `X` or a `UTC`/`GMT` `z`, in seconds east of UTC.
    pub offset_seconds: Option<i32>,
}

enum PatternPart {
    Literal(String),
    Field(char, usize),
}

fn pattern_parts(pattern: &str) -> Option<Vec<PatternPart>> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut parts = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if ch == '\'' {
            if chars.get(index + 1) == Some(&'\'') {
                parts.push(PatternPart::Literal("'".to_string()));
                index += 2;
                continue;
            }
            let mut text = String::new();
            let mut end = index + 1;
            loop {
                match chars.get(end) {
                    None => return None,
                    Some('\'') if chars.get(end + 1) == Some(&'\'') => {
                        text.push('\'');
                        end += 2;
                    }
                    Some('\'') => break,
                    Some(other) => {
                        text.push(*other);
                        end += 1;
                    }
                }
            }
            parts.push(PatternPart::Literal(text));
            index = end + 1;
        } else if ch.is_ascii_alphabetic() {
            let mut count = 1;
            while chars.get(index + count) == Some(&ch) {
                count += 1;
            }
            parts.push(PatternPart::Field(ch, count));
            index += count;
        } else {
            parts.push(PatternPart::Literal(ch.to_string()));
            index += 1;
        }
    }
    Some(parts)
}

/// Read `input` with a Java `SimpleDateFormat` pattern, as `L10nFacade.parseTimestamp(input, format)` does through the
/// commons validator: the whole text must match. A numeric field right before another field takes exactly as many
/// digits as its letters (`yyyyMMdd`); otherwise it takes the digits that are there. `yy` is 1970 to 2069. Month names
/// and AM/PM markers read in every language of `LANGUAGES`, in any case, so a text reads whatever the locale it was
/// written in; a weekday is passed over. None when the text does not match.
pub fn parse(input: &str, pattern: &str) -> Option<ParsedDate> {
    let parts = pattern_parts(pattern)?;
    let text: Vec<char> = input.trim().chars().collect();
    let mut at = 0;
    let mut out = ParsedDate::default();
    let mut pm = None;
    for (index, part) in parts.iter().enumerate() {
        match part {
            PatternPart::Literal(literal) => {
                for expected in literal.chars() {
                    if text.get(at) != Some(&expected) {
                        return None;
                    }
                    at += 1;
                }
            }
            PatternPart::Field(letter, count) => {
                let abutting = matches!(parts.get(index + 1), Some(PatternPart::Field(..)));
                match letter {
                    'M' | 'L' if *count >= 3 => {
                        let (month, length) = read_month(&text[at..])?;
                        out.month = Some(i8::try_from(month + 1).ok()?);
                        at += length;
                    }
                    'E' => at += weekday_length(&text[at..]),
                    'a' => {
                        let (is_pm, length) = read_day_period(&text[at..])?;
                        pm = Some(is_pm);
                        at += length;
                    }
                    'Z' | 'X' | 'x' => {
                        if *letter == 'X' && text.get(at) == Some(&'Z') {
                            out.offset_seconds = Some(0);
                            at += 1;
                            continue;
                        }
                        let sign = match text.get(at)? {
                            '+' => 1,
                            '-' => -1,
                            _ => return None,
                        };
                        at += 1;
                        let hours = take_digits(&text, &mut at, Some(2))?;
                        if text.get(at) == Some(&':') {
                            at += 1;
                        }
                        let minutes = if text.get(at).is_some_and(char::is_ascii_digit) {
                            take_digits(&text, &mut at, Some(2))?
                        } else {
                            0
                        };
                        out.offset_seconds = Some(sign * i32::try_from(hours * 3600 + minutes * 60).ok()?);
                    }
                    'z' => {
                        let start = at;
                        while text.get(at).is_some_and(char::is_ascii_alphabetic) {
                            at += 1;
                        }
                        let name: String = text[start..at].iter().collect();
                        if matches!(name.as_str(), "UTC" | "GMT" | "Z") {
                            out.offset_seconds = Some(0);
                        }
                    }
                    'y' | 'u' | 'M' | 'L' | 'd' | 'H' | 'k' | 'K' | 'h' | 'm' | 's' | 'S' => {
                        let width = abutting.then_some(*count);
                        let start = at;
                        let value = take_digits(&text, &mut at, width)?;
                        match letter {
                            'y' | 'u' => {
                                let year = if *count == 2 && at - start == 2 {
                                    if value < 70 {
                                        2000 + value
                                    } else {
                                        1900 + value
                                    }
                                } else {
                                    value
                                };
                                out.year = Some(i16::try_from(year).ok()?);
                            }
                            'M' | 'L' => out.month = Some(i8::try_from(value).ok()?),
                            'd' => out.day = Some(i8::try_from(value).ok()?),
                            'H' => out.hour = Some(i8::try_from(value).ok()?),
                            'k' => out.hour = Some(i8::try_from(value % 24).ok()?),
                            'K' | 'h' => out.hour = Some(i8::try_from(value % 12).ok()?),
                            'm' => out.minute = Some(i8::try_from(value).ok()?),
                            's' => out.second = Some(i8::try_from(value).ok()?),
                            _ => out.millisecond = Some(i32::try_from(value).ok()?),
                        }
                    }
                    _ => return None,
                }
            }
        }
    }
    if at != text.len() {
        return None;
    }
    if pm == Some(true) {
        out.hour = Some(out.hour.unwrap_or(0) % 12 + 12);
    }
    Some(out)
}

/// Digits at `at`: exactly `width` of them, or as many as there are (at least one).
fn take_digits(text: &[char], at: &mut usize, width: Option<usize>) -> Option<i64> {
    let start = *at;
    let limit = width.map_or(text.len(), |width| (start + width).min(text.len()));
    while *at < limit && text[*at].is_ascii_digit() {
        *at += 1;
    }
    if *at == start || width.is_some_and(|width| *at - start != width) {
        return None;
    }
    text[start..*at].iter().collect::<String>().parse().ok()
}

#[cfg(test)]
#[path = "datefmt_tests.rs"]
mod tests;
