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

//! A byte scanner over JavaScript text for the script rules: it steps over strings, template literals, comments and
//! bracketed groups, and reads string literals, identifiers and object literals. It is not a parser: a regular
//! expression literal is read as operators, which is wrong only for one holding a quote or a bracket.

/// The index after the whitespace and comments at `at`.
pub(super) fn skip_trivia(text: &[u8], mut at: usize) -> usize {
    loop {
        while text.get(at).is_some_and(u8::is_ascii_whitespace) {
            at += 1;
        }
        match (text.get(at), text.get(at + 1)) {
            (Some(b'/'), Some(b'/')) => {
                while text.get(at).is_some_and(|byte| *byte != b'\n') {
                    at += 1;
                }
            }
            (Some(b'/'), Some(b'*')) => {
                at = find(text, at + 2, b"*/").map_or(text.len(), |end| end + 2);
            }
            _ => return at,
        }
    }
}

fn find(text: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    text.get(from..)?
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|at| at + from)
}

/// The index after the string or template literal that starts at `at` (a quote). A quoted string ends at its line's
/// end when it is not closed there; a template's substitutions are stepped over as groups.
pub(super) fn skip_string(text: &[u8], at: usize) -> usize {
    let Some(&quote) = text.get(at) else {
        return at;
    };
    let mut next = at + 1;
    while let Some(&byte) = text.get(next) {
        match byte {
            b'\\' => next += 2,
            _ if byte == quote => return next + 1,
            b'\n' if quote != b'`' => return next,
            b'$' if quote == b'`' && text.get(next + 1) == Some(&b'{') => next = skip_group(text, next + 1),
            _ => next += 1,
        }
    }
    text.len()
}

fn closer(open: u8) -> u8 {
    match open {
        b'(' => b')',
        b'[' => b']',
        _ => b'}',
    }
}

/// The index after the group (`(`, `[` or `{`) that opens at `at`, stepping over what it holds; the text's end when it is
/// not closed.
pub(super) fn skip_group(text: &[u8], at: usize) -> usize {
    let mut open = vec![closer(text.get(at).copied().unwrap_or(b'('))];
    let mut next = at + 1;
    while let Some(&byte) = text.get(next) {
        match byte {
            b'"' | b'\'' | b'`' => {
                next = skip_string(text, next);
                continue;
            }
            b'/' if matches!(text.get(next + 1), Some(b'/' | b'*')) => {
                next = skip_trivia(text, next);
                continue;
            }
            b'(' | b'[' | b'{' => open.push(closer(byte)),
            b')' | b']' | b'}' => {
                open.pop();
                if open.is_empty() {
                    return next + 1;
                }
            }
            _ => {}
        }
        next += 1;
    }
    text.len()
}

/// The index of the `,` or closing bracket that ends the expression at `at`, stepping over its groups and strings.
pub(super) fn expression_end(text: &[u8], mut at: usize) -> usize {
    while let Some(&byte) = text.get(at) {
        match byte {
            b'"' | b'\'' | b'`' => at = skip_string(text, at),
            b'/' if matches!(text.get(at + 1), Some(b'/' | b'*')) => at = skip_trivia(text, at),
            b'(' | b'[' | b'{' => at = skip_group(text, at),
            b',' | b')' | b']' | b'}' => return at,
            _ => at += 1,
        }
    }
    at
}

/// The literal text of the string at `at` and the index after it: a quoted string on one line, or a template literal
/// with no substitution. None for anything else.
pub(super) fn string_at(text: &[u8], at: usize) -> Option<(String, usize)> {
    let quote = *text.get(at).filter(|byte| matches!(byte, b'"' | b'\'' | b'`'))?;
    let mut out = Vec::new();
    let mut next = at + 1;
    while let Some(&byte) = text.get(next) {
        match byte {
            b'\\' => {
                out.extend(text.get(next + 1));
                next += 2;
            }
            _ if byte == quote => return Some((String::from_utf8_lossy(&out).into_owned(), next + 1)),
            b'\n' if quote != b'`' => return None,
            b'$' if quote == b'`' && text.get(next + 1) == Some(&b'{') => return None,
            _ => {
                out.push(byte);
                next += 1;
            }
        }
    }
    None
}

pub(super) fn is_ident_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_' || byte == b'$'
}

pub(super) fn is_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$'
}

/// The identifier at `at` and the index after it.
pub(super) fn ident_at(text: &[u8], at: usize) -> Option<(&str, usize)> {
    if !text.get(at).copied().is_some_and(is_ident_start) {
        return None;
    }
    let mut end = at + 1;
    while text.get(end).copied().is_some_and(is_ident_byte) {
        end += 1;
    }
    let name = std::str::from_utf8(text.get(at..end)?).ok()?;
    Some((name, end))
}

/// The text with the contents of its strings, templates and comments made spaces (quotes and line breaks kept), so a
/// search for code does not match inside them and every index is the same as in the text.
pub(super) fn mask(text: &[u8]) -> Vec<u8> {
    let mut out = text.to_vec();
    let blank = |out: &mut Vec<u8>, from: usize, to: usize| {
        for byte in out.get_mut(from..to).unwrap_or_default() {
            if *byte != b'\n' {
                *byte = b' ';
            }
        }
    };
    let mut at = 0;
    while let Some(&byte) = text.get(at) {
        match byte {
            b'"' | b'\'' | b'`' => {
                let end = skip_string(text, at);
                blank(&mut out, at + 1, end.saturating_sub(1).max(at + 1));
                at = end.max(at + 1);
            }
            b'/' if matches!(text.get(at + 1), Some(b'/' | b'*')) => {
                let end = skip_trivia(text, at);
                blank(&mut out, at, end);
                at = end.max(at + 1);
            }
            _ => at += 1,
        }
    }
    out
}

/// A key of an [`ObjectLiteral`]: its name, its index, and where its value is (none for a shorthand `{partyId}`).
#[derive(Debug)]
pub(super) struct Key {
    pub(super) name: String,
    pub(super) at: usize,
    pub(super) value: Option<(usize, usize)>,
}

/// A literal object `{...}`: its keys, and whether it also has a spread or a key that is not a name.
#[derive(Debug, Default)]
pub(super) struct ObjectLiteral {
    pub(super) keys: Vec<Key>,
    pub(super) spread: bool,
    pub(super) computed: bool,
    /// The index after its `}`.
    pub(super) end: usize,
}

/// The object literal that opens at `at` (`{`), or None when what is there does not read as one.
pub(super) fn object_at(text: &[u8], at: usize) -> Option<ObjectLiteral> {
    if text.get(at) != Some(&b'{') {
        return None;
    }
    let mut object = ObjectLiteral::default();
    let mut next = at + 1;
    loop {
        next = skip_trivia(text, next);
        let key_at = next;
        match *text.get(next)? {
            b'}' => {
                object.end = next + 1;
                return Some(object);
            }
            b'.' if text.get(next..next + 3) == Some(b"...") => {
                object.spread = true;
                next = expression_end(text, next + 3);
            }
            b'[' => {
                object.computed = true;
                next = skip_trivia(text, skip_group(text, next));
                if text.get(next) != Some(&b':') {
                    return None;
                }
                next = expression_end(text, next + 1);
            }
            byte if byte.is_ascii_digit() => {
                object.computed = true;
                next = expression_end(text, next);
            }
            byte => {
                let (name, after) = if matches!(byte, b'"' | b'\'') {
                    string_at(text, next)?
                } else {
                    let (name, after) = ident_at(text, next)?;
                    (name.to_string(), after)
                };
                let after = skip_trivia(text, after);
                match text.get(after)? {
                    b':' => {
                        let value = skip_trivia(text, after + 1);
                        next = expression_end(text, value);
                        object.keys.push(Key {
                            name,
                            at: key_at,
                            value: Some((value, next)),
                        });
                    }
                    b',' | b'}' if byte != b'"' && byte != b'\'' => {
                        object.keys.push(Key {
                            name,
                            at: key_at,
                            value: None,
                        });
                        next = after;
                    }
                    // a method or an accessor: not a field
                    _ => {
                        object.computed = true;
                        next = expression_end(text, after);
                    }
                }
            }
        }
        next = skip_trivia(text, next);
        match text.get(next)? {
            b',' => next += 1,
            b'}' => {
                object.end = next + 1;
                return Some(object);
            }
            _ => return None,
        }
    }
}

/// The start and end of each argument of the call whose `(` is at `at`, and the index after its `)`.
pub(super) fn arguments(text: &[u8], at: usize) -> (Vec<(usize, usize)>, usize) {
    let mut found = Vec::new();
    let mut next = at + 1;
    loop {
        let start = skip_trivia(text, next);
        if text.get(start) == Some(&b')') || start >= text.len() {
            return (found, start + 1);
        }
        let end = expression_end(text, start);
        found.push((start, end));
        match text.get(end) {
            Some(b',') => next = end + 1,
            _ => return (found, skip_group(text, at)),
        }
    }
}

/// The line breaks of a text, for the 1-based line of an index in it.
pub(super) struct Lines(Vec<usize>);

impl Lines {
    pub(super) fn new(text: &[u8]) -> Self {
        Lines(
            text.iter()
                .enumerate()
                .filter(|(_, byte)| **byte == b'\n')
                .map(|(at, _)| at)
                .collect(),
        )
    }

    pub(super) fn line(&self, at: usize) -> usize {
        self.0.partition_point(|line_break| *line_break < at) + 1
    }
}

/// Each identifier of the text, with its index: names inside strings and comments are there too, so read a masked text.
pub(super) fn identifiers(text: &[u8]) -> impl Iterator<Item = (&str, usize)> {
    let mut at = 0;
    std::iter::from_fn(move || {
        while let Some(&byte) = text.get(at) {
            if is_ident_start(byte) && (at == 0 || !is_ident_byte(text[at - 1])) {
                if let Some((name, after)) = ident_at(text, at) {
                    let start = at;
                    at = after;
                    return Some((name, start));
                }
            }
            at += 1;
        }
        None
    })
}
