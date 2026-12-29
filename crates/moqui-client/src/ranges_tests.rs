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

use std::io::{Cursor, Read};

use super::*;

const MIB: u64 = 1024 * 1024;

fn answer(
    status: u16,
    range: Option<&str>,
    length: Option<u64>,
    body: &mut dyn Read,
) -> (String, Result<u64, Refused>) {
    let mut headers = vec![("ETag".to_string(), "\"a\"".to_string())];
    headers.extend(range.map(|range| ("Content-Range".to_string(), range.to_string())));
    let read = read(status, &mut headers, length, true, body).map(|body| body.len() as u64);
    (header(&headers, "content-range").unwrap_or("").to_string(), read)
}

#[test]
fn a_range_is_asked_for_in_parts() {
    let asked = |range: &str| {
        let mut headers = vec![("Range".to_string(), range.to_string())];
        bound(&mut headers);
        headers.remove(0).1
    };
    for (page, server) in [
        ("bytes=0-", "bytes=0-4194303"),
        ("bytes=5000000000-", "bytes=5000000000-5004194303"),
        ("bytes=10-19", "bytes=10-19"),
        ("bytes=10-99999999", "bytes=10-4194313"),
        ("bytes=-500", "bytes=-500"),
        // more than one, or none the server knows
        ("bytes=0-9,20-29", "bytes=0-9,20-29"),
        ("bytes=9-3", "bytes=9-3"),
        ("lines=1-", "lines=1-"),
    ] {
        assert_eq!(asked(page), server);
    }
}

/// The page is told which bytes it has, also of an answer longer than it asked for; its total stays.
#[test]
fn a_part_says_what_it_has() {
    let mut film = std::io::repeat(1);
    let whole = answer(206, Some("bytes 100-4194403/9000000000"), None, &mut film);
    assert_eq!(whole, ("bytes 100-4194403/9000000000".to_string(), Ok(4 * MIB)));
    let more = answer(
        206,
        Some("bytes 0-8999999999/9000000000"),
        Some(9_000_000_000),
        &mut film,
    );
    assert_eq!(more, ("bytes 0-4194303/9000000000".to_string(), Ok(4 * MIB)));
    let last = answer(206, Some("bytes 90-99/100"), None, &mut Cursor::new([1; 10]));
    assert_eq!(last, ("bytes 90-99/100".to_string(), Ok(10)));
    // the connection broke: what came is given, and the page asks for the rest
    let broken = answer(206, Some("bytes 0-99/100"), None, &mut Cursor::new([1; 30]));
    assert_eq!(broken, ("bytes 0-29/100".to_string(), Ok(30)));
    let none = answer(206, Some("bytes 0-99/100"), None, &mut std::io::empty());
    assert!(matches!(none.1, Err(Refused::CutOff(_))));
}

/// A range with its end comes whole, or is an error.
#[test]
fn a_range_that_says_its_end_is_whole() {
    let is_open = |range: &str| bound(&mut [("range".to_string(), range.to_string())]);
    assert!(is_open("bytes=9-") && !is_open("bytes=9-19") && !is_open("bytes=-9"));
    let tile = |body: &mut dyn Read| {
        let mut headers = vec![("Content-Range".to_string(), "bytes 100-499/900".to_string())];
        let read = read(206, &mut headers, None, false, body).map(|body| body.len());
        (headers.remove(0).1, read)
    };
    assert_eq!(
        tile(&mut std::io::repeat(1)),
        ("bytes 100-499/900".to_string(), Ok(400))
    );
    assert!(matches!(tile(&mut Cursor::new([1; 30])).1, Err(Refused::CutOff(_))));
}

/// Over a slow connection a part ends before it is whole, though not before there is something to play.
#[test]
fn a_slow_part_ends_soon() {
    let began = Instant::now();
    let clock = std::cell::Cell::new(0);
    let now = || {
        clock.set(clock.get() + 1);
        began + Duration::from_millis(100 * clock.get())
    };
    let body = part(&mut std::io::repeat(1), PART_MOST, now).unwrap();
    assert!(body.len() >= PART_LEAST && (body.len() as u64) < PART_MOST);
}

/// What is no part is whole up to the limit: a page, a refused range (416), and the whole of a file that changed (200).
#[test]
fn an_answer_that_is_no_part_is_whole_or_refused() {
    let small = answer(416, Some("bytes */100"), Some(9), &mut Cursor::new([1; 9]));
    assert_eq!(small, ("bytes */100".to_string(), Ok(9)));
    assert_eq!(answer(200, None, None, &mut Cursor::new([1; 100])).1, Ok(100));
    let told = answer(200, None, Some(WHOLE_MOST + 1), &mut std::io::empty());
    assert_eq!(told.1, Err(Refused::TooLarge));
    assert_eq!(
        answer(200, None, None, &mut std::io::repeat(1)).1,
        Err(Refused::TooLarge)
    );
}
