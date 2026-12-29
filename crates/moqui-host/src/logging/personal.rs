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

//! A log line without what tells who a person is: with `logging@personal-data` false (as shipped it is true), mail addresses keep their
//! domain, and phone, card, account and identity numbers their last two digits (OWASP ASVS v5.0.0-16.2.5).
//!
//! It goes by the shape of a text, so a line's writer need not know of the setting. A name, a street or the words of a message
//! have no shape and stay: no line of the framework writes those. A number of another kind with nine digits or more loses its
//! digits too, but for the milliseconds of a time.

use std::borrow::Cow;

/// What stands for the part that is not kept.
const MASK: &str = "•••";
/// How many digits a number that stands alone may have and be written whole.
const SHORT_DIGITS: usize = 8;
/// The groups of digits of written numbers, and whether spaces alone may part them (three numbers of a line are no phone number).
const GROUPED: &[(&[usize], bool)] = &[
    // cards
    (&[4, 4, 4, 4], true),
    (&[4, 6, 5], true),
    // phones of North America, with and without the country's 1
    (&[1, 3, 3, 4], false),
    (&[3, 3, 4], false),
    // a US social security number, an employer's number
    (&[3, 2, 4], false),
    (&[2, 7], false),
];

/// `text` with each mail address and long number masked.
pub(super) fn without_personal_data(text: &str) -> Cow<'_, str> {
    // most lines have neither
    if !text.contains('@') && text.bytes().filter(u8::is_ascii_digit).count() <= SHORT_DIGITS {
        return Cow::Borrowed(text);
    }
    match without_numbers(text) {
        Cow::Borrowed(text) => without_mail(text),
        Cow::Owned(text) => Cow::Owned(without_mail(&text).into_owned()),
    }
}

/// A URL, or a part of one, without them: unescaped where that shows one, else as it is.
pub(super) fn url_without_personal_data(url: &str) -> Cow<'_, str> {
    let plain = moqui_core::web::percent_decode_path(url);
    match without_personal_data(&plain) {
        Cow::Owned(masked) => Cow::Owned(masked),
        Cow::Borrowed(_) => Cow::Borrowed(url),
    }
}

fn without_mail(text: &str) -> Cow<'_, str> {
    let mut out = String::new();
    let mut kept = 0;
    for (at, _) in text.match_indices('@') {
        let name = |ch: char| ch.is_alphanumeric() || ".!#$%&'*+-/=?^_`{|}~•".contains(ch);
        let start = text[kept..at].rfind(|ch| !name(ch)).map_or(kept, |found| {
            kept + found + text[kept + found..].chars().next().map_or(1, char::len_utf8)
        });
        let after = &text[at + 1..];
        let end = after.find(|ch: char| !ch.is_alphanumeric() && ch != '.' && ch != '-');
        let domain = after[..end.unwrap_or(after.len())].trim_end_matches(['.', '-']);
        let is_domain = domain.rsplit_once('.').is_some_and(|(host, top)| {
            !host.is_empty() && top.chars().count() > 1 && top.chars().all(char::is_alphabetic)
        });
        // `name=ann@example.com` is a field and its value
        let start = text[start..at].rfind('=').map_or(start, |found| start + found + 1);
        if start == at || !is_domain {
            continue;
        }
        out.push_str(&text[kept..start]);
        out.push_str(MASK);
        kept = at;
    }
    finish(text, out, kept)
}

fn without_numbers(text: &str) -> Cow<'_, str> {
    let bytes = text.as_bytes();
    let mut out = String::new();
    let mut kept = 0;
    let mut at = 0;
    while at < bytes.len() {
        if !bytes[at].is_ascii_digit() {
            at += 1;
            continue;
        }
        let groups = groups_at(text, at);
        let first_end = groups[0].1;
        // the sign or the bracket ahead of the first digit
        let start = match text[..at].chars().next_back() {
            Some(ch @ ('+' | '(')) => at - ch.len_utf8(),
            _ => at,
        };
        let end = if joined_before(&text[..start]) {
            None
        } else {
            number_end(text, start, &groups)
        };
        match end {
            Some(end) => {
                out.push_str(&text[kept..start]);
                out.push_str(MASK);
                let digits = text[start..end].bytes().filter(u8::is_ascii_digit).collect::<Vec<_>>();
                out.extend(digits[digits.len() - 2..].iter().map(|digit| char::from(*digit)));
                kept = end;
                at = end;
            }
            None => at = first_end,
        }
    }
    finish(text, out, kept)
}

/// The end of the number that starts at `start`, when it is one that is not kept.
fn number_end(text: &str, start: usize, groups: &[(usize, usize)]) -> Option<usize> {
    let alone = |end: usize| !joined_after(&text[end..]);
    let count = |groups: &[(usize, usize)]| groups.iter().map(|(start, end)| end - start).sum::<usize>();
    if text[start..].starts_with('+') {
        // +44 20 7946 0958: as many groups as a phone number has digits for
        return (1..=groups.len())
            .rev()
            .find(|taken| (8..=15).contains(&count(&groups[..*taken])) && alone(groups[*taken - 1].1))
            .map(|taken| groups[taken - 1].1);
    }
    for (shape, spaces) in GROUPED {
        let Some(taken) = groups.get(..shape.len()) else {
            continue;
        };
        let end = taken[shape.len() - 1].1;
        let fits = taken
            .iter()
            .zip(*shape)
            .all(|((start, end), size)| end - start == *size);
        let between = &text[start..end];
        // a group of one digit is the country's 1, not a count ahead of the number
        let fits = fits && (shape[0] != 1 || text[taken[0].0..].starts_with('1'));
        if fits && alone(end) && (*spaces || between.contains(['-', '(', '.'])) {
            return Some(end);
        }
    }
    let (first, end) = groups[0];
    let digits = end - first;
    // 1767225600000: a time in milliseconds
    let is_time = digits == 13 && text[first..].starts_with('1');
    (digits > SHORT_DIGITS && !is_time && alone(end)).then_some(end)
}

/// The groups of digits from `at`, one apart from the next by a space, a hyphen, a dot or the end of a bracket.
fn groups_at(text: &str, at: usize) -> Vec<(usize, usize)> {
    let digits_end = |from: usize| from + text[from..].bytes().take_while(u8::is_ascii_digit).count();
    let mut groups = vec![(at, digits_end(at))];
    while groups.len() < 8 {
        let end = groups[groups.len() - 1].1;
        let next = [") ", ")-", " (", ")", " ", "-", "."]
            .iter()
            .find(|parted| text[end..].starts_with(**parted))
            .map(|parted| end + parted.len())
            .filter(|next| text[*next..].starts_with(|ch: char| ch.is_ascii_digit()));
        let Some(next) = next else {
            break;
        };
        groups.push((next, digits_end(next)));
    }
    groups
}

/// Whether what is ahead of a number makes it part of a longer word: `v2`, `a-1`, `4.5`.
fn joined_before(ahead: &str) -> bool {
    let mut back = ahead.chars().rev();
    match back.next() {
        Some(ch) if ch.is_alphanumeric() || ch == '_' => true,
        Some('-' | '.') => back.next().is_some_and(char::is_alphanumeric),
        _ => false,
    }
}

/// The same for what comes after it.
fn joined_after(rest: &str) -> bool {
    let mut next = rest.chars();
    match next.next() {
        Some(ch) if ch.is_alphanumeric() || ch == '_' => true,
        Some('-' | '.') => next.next().is_some_and(char::is_alphanumeric),
        _ => false,
    }
}

fn finish(text: &str, mut out: String, kept: usize) -> Cow<'_, str> {
    if kept == 0 {
        return Cow::Borrowed(text);
    }
    out.push_str(&text[kept..]);
    Cow::Owned(out)
}

#[cfg(test)]
#[path = "personal_tests.rs"]
mod tests;
