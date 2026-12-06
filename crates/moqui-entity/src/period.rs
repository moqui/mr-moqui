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

//! Period ranges for search forms: "this week", "last month", "next 7 days". A port of
//! `UserFacadeImpl.getPeriodRange`. The range is `[from, thru)` in the user's time zone, and the
//! week starts on Sunday as it does for Java's default US calendar.

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Span, Timestamp};
use moqui_lib::object::{basic_convert, Value};

use crate::error::Error;

/// The range for `period` (`day`, `week`, `weeks`, `month`, `months`, `quarter`, `year`, `7d`,
/// `30r`, and so on), shifted by `offset` periods from `basis`, or from today when `basis` is empty. A `r` period is
/// plus or minus `offset` (at least one) counts of days around `basis`.
///
/// # Errors
///
/// Returns an error when `offset` is not a whole number or `basis` is not a `yyyy-MM-dd` date or epoch millis.
pub fn period_range(period: &str, offset: &str, basis: &str) -> Result<(Value, Value), Error> {
    let offset = if offset.trim().is_empty() {
        0
    } else {
        offset
            .trim()
            .parse::<i32>()
            .map_err(|_| Error::new(format!("period offset {offset} is not a whole number")))?
    };
    let zone = zone();
    let basis = if basis.trim().is_empty() {
        Timestamp::now().to_zoned_datetime(zone.clone()).date()
    } else if let Ok(millis) = basis.trim().parse::<i64>() {
        millis_date(millis, &zone).ok_or_else(|| Error::new(format!("period date {basis} is out of range")))?
    } else {
        basis
            .trim()
            .parse::<Date>()
            .map_err(|_| Error::new(format!("period date {basis} is not yyyy-MM-dd or epoch millis")))?
    };
    let (from, thru) = range_dates(period, offset, basis)?;
    Ok((stamp(from, &zone)?, stamp(thru, &zone)?))
}

/// The date of epoch millis, as a Date or Timestamp parameter reaches a script. A Date is the millis of its midnight in
/// UTC (`moqui_lib::object`), which in a zone west of UTC is the day before, so millis on a UTC midnight are taken as
/// that date; any other instant is dated in `zone`.
fn millis_date(millis: i64, zone: &TimeZone) -> Option<Date> {
    let instant = Timestamp::from_millisecond(millis).ok()?;
    if millis.rem_euclid(86_400_000) == 0 {
        return Some(instant.to_zoned_datetime(TimeZone::UTC).date());
    }
    Some(instant.to_zoned_datetime(zone.clone()).date())
}

/// The session time zone, else the server's, as Java's `ec.user.getCalendarSafe()`.
fn zone() -> TimeZone {
    crate::hooks::time_zone()
}

fn stamp(date: Date, zone: &TimeZone) -> Result<Value, Error> {
    let zoned = date
        .at(0, 0, 0, 0)
        .to_zoned_datetime(zone.clone())
        .map_err(|err| Error::new(format!("period date {date} has no start of day: {err}")))?;
    Ok(basic_convert(&Value::I64(zoned.timestamp().as_millisecond()), "Timestamp").value)
}

fn add_days(date: Date, days: i32) -> Result<Date, Error> {
    Span::new()
        .try_days(days)
        .and_then(|span| date.checked_add(span))
        .map_err(|err| Error::new(format!("period date out of range: {err}")))
}

fn add_weeks(date: Date, weeks: i32) -> Result<Date, Error> {
    add_days(date, weeks.saturating_mul(7))
}

fn add_months(date: Date, months: i32) -> Result<Date, Error> {
    Span::new()
        .try_months(months)
        .and_then(|span| date.checked_add(span))
        .map_err(|err| Error::new(format!("period date out of range: {err}")))
}

fn start_of_week(date: Date) -> Result<Date, Error> {
    add_days(date, -i32::from(date.weekday().to_sunday_zero_offset()))
}

fn range_dates(period: &str, offset: i32, basis: Date) -> Result<(Date, Date), Error> {
    let period = if period.trim().is_empty() {
        "day".to_string()
    } else {
        period.trim().to_ascii_lowercase()
    };
    let numbered = period.chars().next().is_some_and(|ch| ch.is_ascii_digit());
    if let Some(count) = period.strip_suffix('d').filter(|_| numbered) {
        let days = days_of(&period, count)?;
        // the last N days are N days, today the last of them, as their label says ("Last 7 Days"); Java's range was
        // one day longer
        return if offset < 0 {
            let back = offset.saturating_mul(days).saturating_add(1);
            Ok((add_days(basis, back)?, add_days(basis, 1)?))
        } else {
            let count = offset.checked_add(1).ok_or_else(|| offset_error(offset))?;
            Ok((basis, add_days(basis, count.saturating_mul(days))?))
        };
    }
    if let Some(count) = period.strip_suffix('r').filter(|_| numbered) {
        let days = days_of(&period, count)?;
        // an offset of 0 is the same as 1; plus or minus N days is the N days before the date, the date and the N after
        // it, the last of them included (Java's ended a day short)
        let around = offset
            .checked_abs()
            .ok_or_else(|| offset_error(offset))?
            .max(1)
            .saturating_mul(days);
        return Ok((add_days(basis, -around)?, add_days(basis, around.saturating_add(1))?));
    }
    match period.as_str() {
        "week" => {
            let from = add_weeks(start_of_week(basis)?, offset)?;
            Ok((from, add_weeks(from, 1)?))
        }
        "weeks" => {
            let week = start_of_week(basis)?;
            if offset < 0 {
                Ok((add_weeks(week, offset + 1)?, add_weeks(week, 1)?))
            } else {
                Ok((week, add_weeks(week, if offset == 0 { 1 } else { offset })?))
            }
        }
        "month" => {
            let from = add_months(basis.first_of_month(), offset)?;
            Ok((from, add_months(from, 1)?))
        }
        "months" => {
            let month = basis.first_of_month();
            if offset < 0 {
                Ok((add_months(month, offset + 1)?, add_months(month, 1)?))
            } else {
                Ok((month, add_months(month, if offset == 0 { 1 } else { offset })?))
            }
        }
        "quarter" => {
            let quarter_start = basis
                .first_of_month()
                .with()
                .month((basis.month() - 1) / 3 * 3 + 1)
                .build();
            let from = add_months(
                quarter_start.map_err(|err| Error::new(format!("quarter start: {err}")))?,
                offset.saturating_mul(3),
            )?;
            Ok((from, add_months(from, 3)?))
        }
        "year" => {
            let from = add_months(basis.first_of_year(), offset.saturating_mul(12))?;
            Ok((from, add_months(from, 12)?))
        }
        _ => {
            let from = add_days(basis, offset)?;
            Ok((from, add_days(from, 1)?))
        }
    }
}

fn offset_error(offset: i32) -> Error {
    Error::new(format!("period offset {offset} is out of range"))
}

/// The number of days `count` names, the part of `period` before its unit letter.
fn days_of(period: &str, count: &str) -> Result<i32, Error> {
    count
        .parse::<i32>()
        .map_err(|_| Error::new(format!("period {period} does not start with a number of days")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(text: &str) -> Date {
        text.parse().unwrap()
    }

    fn range(period: &str, offset: i32, basis: &str) -> (String, String) {
        let (from, thru) = range_dates(period, offset, d(basis)).unwrap();
        (from.to_string(), thru.to_string())
    }

    #[test]
    fn an_extreme_offset_is_an_error_not_an_overflow() {
        for period in ["7d", "7r", "day", "week", "weeks", "month", "months", "quarter", "year"] {
            for offset in [i32::MAX, i32::MIN] {
                assert!(
                    range_dates(period, offset, d("2024-03-15")).is_err(),
                    "{period} {offset}"
                );
            }
        }
    }

    #[test]
    fn day_week_month_quarter_year_ranges_match_the_java_calendar() {
        // 2026-10-14 is a Wednesday.
        assert_eq!(
            range("day", 0, "2026-10-14"),
            ("2026-10-14".into(), "2026-10-15".into())
        );
        assert_eq!(
            range("day", -1, "2026-10-14"),
            ("2026-10-13".into(), "2026-10-14".into())
        );
        assert_eq!(
            range("week", 0, "2026-10-14"),
            ("2026-10-11".into(), "2026-10-18".into())
        );
        assert_eq!(
            range("week", -1, "2026-10-14"),
            ("2026-10-04".into(), "2026-10-11".into())
        );
        assert_eq!(
            range("month", 0, "2026-10-14"),
            ("2026-10-01".into(), "2026-11-01".into())
        );
        assert_eq!(
            range("month", 1, "2026-12-31"),
            ("2027-01-01".into(), "2027-02-01".into())
        );
        assert_eq!(
            range("quarter", 0, "2026-11-20"),
            ("2026-10-01".into(), "2027-01-01".into())
        );
        assert_eq!(
            range("quarter", -1, "2026-02-10"),
            ("2025-10-01".into(), "2026-01-01".into())
        );
        assert_eq!(
            range("year", 0, "2026-10-14"),
            ("2026-01-01".into(), "2027-01-01".into())
        );
        assert_eq!(
            range("year", -1, "2026-10-14"),
            ("2025-01-01".into(), "2026-01-01".into())
        );
    }

    #[test]
    fn an_epoch_millis_basis_is_the_date_it_falls_on() {
        // noon UTC on 2026-10-14 is that date in every zone within eleven hours of UTC
        assert_eq!(
            super::period_range("month", "0", "1791979200000").unwrap(),
            super::period_range("month", "0", "2026-10-14").unwrap()
        );
    }

    #[test]
    fn counted_ranges_look_back_forward_or_around() {
        // The 7 days through today, the 7 from today, and 7 days either side of the date.
        assert_eq!(
            range("7d", -1, "2026-10-14"),
            ("2026-10-08".into(), "2026-10-15".into())
        );
        assert_eq!(range("7d", 0, "2026-10-14"), ("2026-10-14".into(), "2026-10-21".into()));
        assert_eq!(range("7r", 1, "2026-10-14"), ("2026-10-07".into(), "2026-10-22".into()));
        assert_eq!(range("7r", 0, "2026-10-14"), range("7r", 1, "2026-10-14"));
        assert_eq!(
            range("30r", -3, "2026-10-14"),
            ("2026-07-16".into(), "2027-01-13".into())
        );
        assert_eq!(
            range("months", -2, "2026-10-14"),
            ("2026-09-01".into(), "2026-11-01".into())
        );
        assert_eq!(
            range("weeks", 2, "2026-10-14"),
            ("2026-10-11".into(), "2026-10-25".into())
        );
    }

    #[test]
    fn the_public_function_returns_timestamps_and_checks_its_input() {
        let (from, thru) = period_range("day", "0", "2026-10-14").unwrap();
        assert!(matches!(from, Value::Timestamp(_)) && matches!(thru, Value::Timestamp(_)));
        assert!(period_range("day", "x", "").is_err());
        assert!(period_range("day", "0", "14/10/2026").is_err());
    }

    #[test]
    fn a_dates_millis_keep_its_day_west_of_utc() {
        let chicago = TimeZone::get("America/Chicago").unwrap();
        // 2026-11-01 as a Date parameter: its UTC midnight, which is Oct 31 in Chicago
        assert_eq!(
            millis_date(1_793_491_200_000, &chicago),
            Some("2026-11-01".parse().unwrap())
        );
        // a Timestamp at another instant is dated in the zone: 2026-11-01T03:00Z is Oct 31 at 22:00 in Chicago
        assert_eq!(
            millis_date(1_793_502_000_000, &chicago),
            Some("2026-10-31".parse().unwrap())
        );
    }
}
