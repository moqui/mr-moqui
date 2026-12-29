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

//! A date and time as a photo has it: the clock's where it was taken, with that place's offset from UTC when the file says
//! it. Most cameras say none, so the clock's time is never taken for an instant: the day is right without a zone.

use jiff::civil::{Date, Time};
use jiff::tz::Offset;

/// The most a zone is off UTC, in minutes.
const MOST_OFFSET: i32 = 14 * 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Moment {
    pub(super) day: Date,
    /// None where the day alone is known.
    pub(super) time: Option<Time>,
    pub(super) offset: Option<Offset>,
}

impl Moment {
    /// As EXIF (`2026:07:04 18:30:05`), XMP (`2026-07-04T18:30:05.12+02:00`) and IPTC ([`super::iptc`]) say it. None when it is no day,
    /// as the zeros and blanks a camera with no clock writes are not, or a year or month alone.
    pub(super) fn parse(text: &str) -> Option<Self> {
        let mut rest = Rest(text.trim().as_bytes());
        let year = rest.digits(4)?;
        rest.one_of(b":-/")?;
        let month = rest.digits(2)?;
        rest.one_of(b":-/")?;
        let day = rest.digits(2)?;
        let day = Date::new(year.try_into().ok()?, month.try_into().ok()?, day.try_into().ok()?).ok()?;
        if day.year() < 1800 {
            return None;
        }
        let (time, offset) = rest.time().map_or((None, None), |(time, offset)| (Some(time), offset));
        Some(Self { day, time, offset })
    }

    /// This one with a fraction of its second, the digits after the point.
    pub(super) fn with_fraction(mut self, digits: &str) -> Self {
        if let Some(time) = self.time.filter(|time| time.subsec_nanosecond() == 0) {
            let nanoseconds = Rest(digits.trim().as_bytes()).fraction();
            self.time = nanoseconds.and_then(|part| time.with().subsec_nanosecond(part).build().ok());
            self.time = self.time.or(Some(time));
        }
        self
    }

    pub(super) fn with_offset(mut self, text: Option<&str>) -> Self {
        self.offset = self
            .offset
            .or_else(|| text.and_then(|text| Rest(text.trim().as_bytes()).offset()));
        self
    }

    /// Whether both say the same second.
    pub(super) fn is_at(&self, other: &Self) -> bool {
        let second = |time: Time| (time.hour(), time.minute(), time.second());
        self.day == other.day && self.time.is_some() && self.time.map(second) == other.time.map(second)
    }
}

/// An offset as text, `+02:00`.
pub(super) fn offset_text(offset: Offset) -> String {
    let minutes = offset.seconds() / 60;
    let sign = if minutes < 0 { '-' } else { '+' };
    format!("{sign}{:02}:{:02}", minutes.abs() / 60, minutes.abs() % 60)
}

pub(super) fn offset_of(text: &str) -> Option<Offset> {
    Rest(text.as_bytes()).offset()
}

/// What is left of a text to read.
struct Rest<'a>(&'a [u8]);

impl Rest<'_> {
    fn digits(&mut self, count: usize) -> Option<i32> {
        let (digits, rest) = self.0.split_at_checked(count)?;
        let number = digits.iter().try_fold(0, |number, digit| {
            digit.is_ascii_digit().then(|| number * 10 + i32::from(digit - b'0'))
        })?;
        self.0 = rest;
        Some(number)
    }

    fn one_of(&mut self, any: &[u8]) -> Option<u8> {
        let (first, rest) = self.0.split_first()?;
        any.contains(first).then(|| {
            self.0 = rest;
            *first
        })
    }

    fn time(&mut self) -> Option<(Time, Option<Offset>)> {
        self.one_of(b" T")?;
        let hour = self.digits(2)?;
        self.one_of(b":")?;
        let minute = self.digits(2)?;
        let second = self.one_of(b":").and_then(|_| self.digits(2)).unwrap_or(0);
        let part = self.one_of(b".,").and_then(|_| self.fraction()).unwrap_or(0);
        let time = Time::new(
            hour.try_into().ok()?,
            minute.try_into().ok()?,
            second.try_into().ok()?,
            part,
        );
        Some((time.ok()?, self.offset()))
    }

    /// Digits after a point as nanoseconds, to the millisecond.
    fn fraction(&mut self) -> Option<i32> {
        let count = self.0.iter().take_while(|byte| byte.is_ascii_digit()).count();
        let (digits, rest) = self.0.split_at(count);
        self.0 = rest;
        let kept = digits.iter().chain(std::iter::repeat(&b'0')).take(3);
        let milliseconds = kept.fold(0, |number, digit| number * 10 + i32::from(digit - b'0'));
        (count > 0).then_some(milliseconds * 1_000_000)
    }

    fn offset(&mut self) -> Option<Offset> {
        let sign = match self.one_of(b"Zz+-")? {
            b'+' => 1,
            b'-' => -1,
            _ => return Some(Offset::UTC),
        };
        let hours = self.digits(2)?;
        self.one_of(b":");
        let minutes = hours * 60 + self.digits(2).filter(|minutes| *minutes < 60).unwrap_or(0);
        (minutes <= MOST_OFFSET)
            .then(|| Offset::from_seconds(sign * minutes * 60).ok())
            .flatten()
    }
}
