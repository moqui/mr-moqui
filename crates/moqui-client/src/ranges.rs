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

//! What a page is given of the server's answers, which the runtimes of the apps take whole: never more than the app may hold.
//!
//! - **A media file in parts.** `<video>` and `<audio>` ask for a file from a place to its end (`Range: bytes=N-`). The
//!   server is asked for at most [`PART_MOST`] from there, and the page is given what came, with the `Content-Range` that says so (206);
//!   it asks again from where that ends. Over a slow network a part ends sooner ([`PART_SOON`]), so playing begins before
//!   megabytes have come, and one that breaks off ends there.
//! - **A range that says its end** (a map's tile, `bytes=N-M`), or of the last bytes (`bytes=-N`), is what a script reads as it is: it comes
//!   whole, or as an error when it breaks off, at most [`PART_MOST`].
//! - **Everything else** is whole up to [`WHOLE_MOST`], and past it refused with the reason. That is also the file that
//!   changed since the page had its first part (`If-Range`), and that of a server that gives no parts. A download never comes here: the hosts write it to
//!   a file as it comes ([`crate::proxy::Upstream::copy_to`]).

use std::io::Read;
use std::time::{Duration, Instant};

use crate::proxy::header;

/// The most bytes of a file asked for, and held, at a time.
pub const PART_MOST: u64 = 4 * 1024 * 1024;

/// A part that has taken so long is given to the page once it has [`PART_LEAST`] bytes.
const PART_SOON: Duration = Duration::from_secs(1);
const PART_LEAST: usize = 256 * 1024;

/// The most bytes of an answer that is not a part.
pub const WHOLE_MOST: u64 = 64 * 1024 * 1024;

/// A page's `Range` with one range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asked {
    /// From a byte, to one or to the end.
    From(u64, Option<u64>),
    /// So many of the last bytes.
    Last(u64),
}

impl Asked {
    /// None for a header that is no range of bytes or several, which goes to the server as it is.
    pub fn of(header: &str) -> Option<Self> {
        let (unit, range) = header.trim().split_once('=')?;
        let (from, to) = range.split_once('-')?;
        let number = |text: &str| -> Option<u64> {
            let text = text.trim();
            (!text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
                .then(|| text.parse().ok())
                .flatten()
        };
        if !unit.trim().eq_ignore_ascii_case("bytes") {
            return None;
        }
        if from.trim().is_empty() {
            return number(to).map(Self::Last);
        }
        let from = number(from)?;
        if to.trim().is_empty() {
            return Some(Self::From(from, None));
        }
        number(to).filter(|to| *to >= from).map(|to| Self::From(from, Some(to)))
    }

    /// The `Range` to ask the server.
    pub fn header(self) -> String {
        match self {
            Self::From(from, to) => {
                let last = from.saturating_add(PART_MOST - 1);
                format!("bytes={from}-{}", to.map_or(last, |to| to.min(last)))
            }
            Self::Last(count) => format!("bytes=-{count}"),
        }
    }
}

/// The headers of a page's request with its range bounded. Whether the page asked to the end, and so takes a part as short as
/// [`read`] makes it.
pub fn bound(headers: &mut [(String, String)]) -> bool {
    let mut is_open = false;
    for (name, value) in headers {
        if name.eq_ignore_ascii_case("range") {
            if let Some(asked) = Asked::of(value) {
                *value = asked.header();
                is_open = matches!(asked, Asked::From(_, None));
            }
        }
    }
    is_open
}

/// Why a page gets no body.
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    /// It is over [`WHOLE_MOST`].
    TooLarge,
    /// It did not arrive whole.
    CutOff(String),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLarge => write!(
                out,
                "This file is over the {} MiB that the app shows at once; download it instead",
                WHOLE_MOST / (1024 * 1024)
            ),
            Self::CutOff(why) => write!(out, "The server's answer was cut off: {why}"),
        }
    }
}

/// The body that the page is given of an answer of `status` with `headers`, whose body of `length`, where that is known, is read of
/// `from`: a part of a file, which the `Content-Range` then says, or the whole of a small answer. `is_open` is what [`bound`] said
/// of the request.
///
/// # Errors
///
/// [`Refused`].
pub fn read(
    status: u16,
    headers: &mut [(String, String)],
    length: Option<u64>,
    is_open: bool,
    from: &mut dyn Read,
) -> Result<Vec<u8>, Refused> {
    let cut_off = |err: std::io::Error| Refused::CutOff(crate::http::reading(err));
    let range = (status == 206)
        .then(|| header(headers, "content-range").and_then(content_range))
        .flatten();
    let Some((first, last, total)) = range else {
        if length.is_some_and(|length| length > WHOLE_MOST) {
            return Err(Refused::TooLarge);
        }
        let mut body = Vec::with_capacity(usize::try_from(length.unwrap_or(0)).unwrap_or(0));
        from.take(WHOLE_MOST + 1).read_to_end(&mut body).map_err(cut_off)?;
        if body.len() as u64 > WHOLE_MOST {
            return Err(Refused::TooLarge);
        }
        return Ok(body);
    };
    let most = (last - first).saturating_add(1).min(PART_MOST);
    let body = if is_open {
        part(from, most, Instant::now).map_err(cut_off)?
    } else {
        let mut body = vec![0; usize::try_from(most).unwrap_or(0)];
        from.read_exact(&mut body).map_err(cut_off)?;
        body
    };
    let end = first + body.len() as u64 - 1;
    for (name, value) in headers {
        if name.eq_ignore_ascii_case("content-range") {
            *value = format!("bytes {first}-{end}/{total}");
        }
    }
    Ok(body)
}

/// At most `most` bytes of `from`: fewer when they come slowly, or when the connection broke after some, and then the page asks for
/// the rest. At least one.
fn part(from: &mut dyn Read, most: u64, now: impl Fn() -> Instant) -> std::io::Result<Vec<u8>> {
    let began = now();
    let mut body = Vec::with_capacity(usize::try_from(most).unwrap_or(0));
    let mut left = from.take(most);
    let mut buffer = vec![0; 64 * 1024];
    loop {
        match left.read(&mut buffer) {
            Ok(0) if body.is_empty() => return Err(std::io::ErrorKind::UnexpectedEof.into()),
            Ok(0) => break,
            Ok(count) => body.extend_from_slice(&buffer[..count]),
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
            Err(err) if body.is_empty() => return Err(err),
            Err(_) => break,
        }
        if body.len() >= PART_LEAST && now().duration_since(began) >= PART_SOON {
            break;
        }
    }
    Ok(body)
}

/// The first and the last byte of a `Content-Range`, and its total as it is written (`*` when the server does not know it).
fn content_range(value: &str) -> Option<(u64, u64, String)> {
    let (range, total) = value.trim().strip_prefix("bytes ")?.split_once('/')?;
    let (first, last) = range.trim().split_once('-')?;
    let (first, last) = (first.trim().parse().ok()?, last.trim().parse().ok()?);
    (first <= last).then(|| (first, last, total.trim().to_string()))
}

#[cfg(test)]
#[path = "ranges_tests.rs"]
mod tests;
