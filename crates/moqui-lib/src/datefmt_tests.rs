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

use super::{format, format_in, parse};
use jiff::civil::date;
use jiff::tz::TimeZone;

fn at(zone: &str) -> jiff::ZonedDateTime {
    date(2026, 1, 5)
        .at(9, 7, 3, 45_000_000)
        .to_zoned_datetime(TimeZone::get(zone).unwrap())
        .unwrap()
}

#[test]
fn report_patterns_use_english_short_months() {
    let zoned = at("UTC");
    assert_eq!(format(&zoned, "dd MMM yyyy").unwrap(), "05 Jan 2026");
    assert_eq!(
        format(&zoned, "yyyy-MM-dd HH:mm:ss.SSS").unwrap(),
        "2026-01-05 09:07:03.045"
    );
    assert_eq!(format(&zoned, "EEE, d MMMM yy").unwrap(), "Mon, 5 January 26");
    assert_eq!(format(&zoned, "h:mm a").unwrap(), "9:07 AM");
}

#[test]
fn quotes_offsets_and_unknown_letters() {
    let zoned = at("America/Los_Angeles");
    assert_eq!(
        format(&zoned, "yyyy-MM-dd'T'HH:mmXXX").unwrap(),
        "2026-01-05T09:07-08:00"
    );
    assert_eq!(format(&zoned, "''yy'' Z").unwrap(), "'26' -0800");
    assert_eq!(format(&at("UTC"), "X").unwrap(), "Z");
    // the week fields are SimpleDateFormat's (en_US weeks); a letter it does not have is an error
    assert_eq!(format(&zoned, "YYYY ww W F").unwrap(), "2026 02 2 1");
    assert!(format(&zoned, "yyyy qq").is_err());
    assert!(format(&zoned, "'open").is_err());
}

#[test]
fn a_chinese_locale_names_months_and_counts_weeks_from_monday() {
    let on = |year: i16, month: i8, day: i8| {
        date(year, month, day)
            .at(12, 0, 0, 0)
            .to_zoned_datetime(TimeZone::UTC)
            .unwrap()
    };
    // 2023-12-31 is a Sunday: the US week runs into 2024, the Monday week stays in 2023.
    let sunday = on(2023, 12, 31);
    assert_eq!(format_in(&sunday, "Y-ww", "en_US").unwrap(), "2024-01");
    assert_eq!(format_in(&sunday, "Y-ww", "zh_CN").unwrap(), "2023-53");
    assert_eq!(format_in(&sunday, "Y-ww", "zh-CN").unwrap(), "2023-53");
    assert_eq!(format_in(&sunday, "Y-ww", "").unwrap(), "2024-01");
    assert_eq!(format_in(&on(2022, 1, 2), "w W F", "zh_TW").unwrap(), "1 1 1");
    let march = on(2024, 3, 5);
    assert_eq!(
        format_in(&march, "EEE, d MMM yyyy", "zh_CN").unwrap(),
        "周二, 5 3月 2024"
    );
    assert_eq!(format_in(&march, "EEEE, MMMM d", "ZH-cn").unwrap(), "周二, 3月 5");
    assert_eq!(format_in(&march, "EEE", "de_DE").unwrap(), "Tue");
    let named = parse("5 3月 2024", "d MMM yyyy").unwrap();
    assert_eq!((named.year, named.month, named.day), (Some(2024), Some(3), Some(5)));
    assert_eq!(parse("12月", "MMM").unwrap().month, Some(12));
    let weekday = parse("周一, 5 1月 2026", "EEE, d MMM yyyy").unwrap();
    assert_eq!(
        (weekday.year, weekday.month, weekday.day),
        (Some(2026), Some(1), Some(5))
    );
    assert!(parse("星期一", "EEEE").is_some());
}

#[test]
fn zone_names_and_offset_widths_follow_simple_date_format() {
    let zoned = at("America/Los_Angeles");
    assert_eq!(format(&zoned, "z").unwrap(), "PST");
    assert_eq!(format(&zoned, "X XX XXX").unwrap(), "-08 -0800 -08:00");
    assert_eq!(format(&zoned, "Z ZZZZ").unwrap(), "-0800 -0800");
    assert_eq!(format(&at("UTC"), "z").unwrap(), "UTC");
    assert_eq!(format(&at("Asia/Tokyo"), "z").unwrap(), "JST");
    assert_eq!(format(&at("Europe/Berlin"), "z").unwrap(), "CET");
    assert_eq!(format(&at("America/Sao_Paulo"), "z").unwrap(), "GMT-03:00");
}

#[test]
fn the_patterns_the_components_parse_with_read_their_fields() {
    let full = parse("2024-03-05T10:20:30.123-0800", "yyyy-MM-dd'T'HH:mm:ss.SSSZ").unwrap();
    assert_eq!(
        (
            full.year,
            full.month,
            full.day,
            full.hour,
            full.minute,
            full.second,
            full.millisecond,
            full.offset_seconds
        ),
        (
            Some(2024),
            Some(3),
            Some(5),
            Some(10),
            Some(20),
            Some(30),
            Some(123),
            Some(-8 * 3600)
        )
    );
    let abutting = parse("20240305 1020", "yyyyMMdd HHmm").unwrap();
    assert_eq!(
        (abutting.year, abutting.month, abutting.day, abutting.hour),
        (Some(2024), Some(3), Some(5), Some(10))
    );
    let us = parse("3/5/2024 1:2:03 PM", "M/d/yyyy h:m:ss a").unwrap();
    assert_eq!(
        (us.month, us.day, us.hour, us.minute),
        (Some(3), Some(5), Some(13), Some(2))
    );
    let named = parse("05 Mar 24", "dd MMM yy").unwrap();
    assert_eq!((named.year, named.month), (Some(2024), Some(3)));
    // The whole text must match, and a short abutting field does not.
    assert!(parse("2024-03-05 junk", "yyyy-MM-dd").is_none());
    assert!(parse("202403", "yyyyMMdd").is_none());
}
