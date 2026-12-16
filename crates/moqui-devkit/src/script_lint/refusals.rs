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

//! `unmarked-refusal`: a `new Error("PERMISSION_DENIED...")` (its text localized or not: `ec.l10n.localize("...")`,
//! `L("...")`) thrown without the refusal mark is a fault, so a web answer
//! with it is a 500 and a client tries again, where a 403 is meant (Big-Reviews1 2.5; docs/dev/JS-Core-API.md,
//! `ec.message` `errorMark`, `isFault`). The mark is `Object.assign(new Error(text), ec.message.errorMark("unauthorized"))`,
//! the framework's `org/moqui/Refusals.js` `denied`, or a `moquiRefusal` set on the error before it is thrown.

use super::lex;

const PREFIX: &str = "PERMISSION_DENIED";
/// How far after the error is made its mark is looked for (`error.moquiRefusal = true` on a following line).
const MARK_REACH: usize = 400;

/// Each unmarked refusal in `text`: the index of its `new Error(`.
pub(super) fn sites(text: &[u8], masked: &[u8]) -> Vec<usize> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = next_new_error(masked, from) {
        from = at + 1;
        let open = at + b"new Error".len();
        let open = lex::skip_trivia(text, open);
        if text.get(open) != Some(&b'(') {
            continue;
        }
        let start = message_start(text, lex::skip_trivia(text, open + 1));
        let is_refusal = matches!(text.get(start), Some(b'"' | b'\'' | b'`'))
            && text.get(start + 1..start + 1 + PREFIX.len()) == Some(PREFIX.as_bytes());
        if is_refusal && !marked(text, masked, at, lex::skip_group(text, open)) {
            found.push(at);
        }
    }
    found
}

/// Where an error's text starts: inside a localization (`ec.l10n.localize("...")`, a file's `L("...")`), at its first
/// argument; else at `at`.
fn message_start(text: &[u8], at: usize) -> usize {
    for call in [&b"ec.l10n.localize"[..], b"L"] {
        if text.get(at..at + call.len()) == Some(call) {
            let open = lex::skip_trivia(text, at + call.len());
            if text.get(open) == Some(&b'(') {
                return lex::skip_trivia(text, open + 1);
            }
        }
    }
    at
}

fn next_new_error(masked: &[u8], from: usize) -> Option<usize> {
    let needle = b"new Error";
    let rest = masked.get(from..)?;
    rest.windows(needle.len())
        .enumerate()
        .find(|(at, window)| {
            *window == needle
                && (from + at == 0 || !lex::is_ident_byte(masked[from + at - 1]))
                && !masked
                    .get(from + at + needle.len())
                    .copied()
                    .is_some_and(lex::is_ident_byte)
        })
        .map(|(at, _)| from + at)
}

/// Whether the error made at `at` (its call ending at `end`) is marked: the first argument of an `Object.assign` that
/// names a mark, or a variable that a mark is set on just after.
fn marked(text: &[u8], masked: &[u8], at: usize, end: usize) -> bool {
    let before = trim_end(masked.get(..at).unwrap_or_default());
    if let Some(assign) = before.strip_suffix(b"(").map(trim_end) {
        if assign.ends_with(b"Object.assign") {
            // the `(` the trimmed text ends with
            let open = before.len() - 1;
            return names_mark(text.get(open..lex::skip_group(text, open)).unwrap_or_default());
        }
    }
    // `const error = new Error(...)` and a mark on `error` just after
    let Some(assigned) = before.strip_suffix(b"=").map(trim_end) else {
        return false;
    };
    let start = assigned
        .iter()
        .rposition(|byte| !lex::is_ident_byte(*byte))
        .map_or(0, |at| at + 1);
    let name = String::from_utf8_lossy(assigned.get(start..).unwrap_or_default());
    if name.is_empty() {
        return false;
    }
    let after = String::from_utf8_lossy(
        masked
            .get(end..(end + MARK_REACH).min(masked.len()))
            .unwrap_or_default(),
    );
    after.contains(&format!("{name}.moquiRefusal"))
        || after.contains(&format!("Object.assign({name}, ec.message.errorMark"))
}

fn trim_end(bytes: &[u8]) -> &[u8] {
    let end = bytes
        .iter()
        .rposition(|byte| !byte.is_ascii_whitespace())
        .map_or(0, |at| at + 1);
    bytes.get(..end).unwrap_or_default()
}

fn names_mark(call: &[u8]) -> bool {
    let call = String::from_utf8_lossy(call);
    call.contains("errorMark") || call.contains("moquiRefusal")
}
