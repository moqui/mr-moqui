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

//! `new-date-of-stored-time`: `new Date(row.field)` of a date-time field of a row that a find in the same file answers.
//! Such a value reaches a script as the text of its milliseconds, which `new Date` does not read, so the date is invalid
//! and every comparison with it false: `ec.user.timestampMillis(value)` is the way (docs/dev/JS-Globals.md). Read from the
//! names alone, so a row is known only where a name is bound to what a find answers (`const row = one(...)`, `for (const
//! row of rows)`, `rows.map(row => ...)`, `rows[0]`), and the findings are warnings.

use super::find_maps::{self, Pattern, Rows, Scoped};
use super::lex;

pub(super) const RULE: &str = "new-date-of-stored-time";

/// One `new Date(...)`: its index, and the entity and field it is given.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct StoredTime {
    pub(super) at: usize,
    pub(super) entity: String,
    pub(super) field: String,
}

/// What a name is bound to.
#[derive(Clone, Copy, Debug)]
enum Bound {
    /// What the find of this index in the rows answers, or one of its rows.
    Rows(usize),
    /// What the name at this index is bound to, or one of its rows.
    As(usize),
    Other,
}

/// The sites of `masked` (a [`lex::mask`]), given the `rows` its finds answer.
pub(super) fn sites(masked: &[u8], rows: &[Rows]) -> Vec<StoredTime> {
    if rows.iter().all(|one| one.entity.times.is_empty()) {
        return Vec::new();
    }
    let names = Names {
        masked,
        rows,
        bound: bindings(masked, rows),
    };
    let mut found = Vec::new();
    for (name, at) in lex::identifiers(masked) {
        let open = lex::skip_trivia(masked, at + name.len());
        if name != "Date" || masked.get(open) != Some(&b'(') || !find_maps::preceded_by(masked, at, b"new") {
            continue;
        }
        let (arguments, _) = lex::arguments(masked, open);
        let [(start, end)] = arguments.as_slice() else {
            continue;
        };
        let Some((source, after)) = names.value(*start) else {
            continue;
        };
        let Some((field, after)) = find_maps::member_at(masked, after) else {
            continue;
        };
        if after < *end {
            continue;
        }
        let entity = names.rows_of(source).filter(|entity| entity.times.contains(field));
        if let Some(entity) = entity {
            found.push(StoredTime {
                at,
                entity: entity.full_name.clone(),
                field: field.to_string(),
            });
        }
    }
    found
}

struct Names<'a> {
    masked: &'a [u8],
    rows: &'a [Rows],
    bound: Scoped<Bound>,
}

impl Names<'_> {
    /// The value at `at` as a name or what a find answers, with an index of its rows, and the index after it.
    fn value(&self, at: usize) -> Option<(Bound, usize)> {
        value_at(self.masked, self.rows, at)
    }

    /// The entity whose rows `bound` is.
    fn rows_of(&self, mut bound: Bound) -> Option<&find_maps::EntityShape> {
        // each step goes to an earlier name, but for `var rows = rows || []`, which names itself
        for _ in 0..16 {
            match bound {
                Bound::Rows(index) => return self.rows.get(index).map(|rows| &rows.entity),
                Bound::Other => return None,
                Bound::As(at) => {
                    let (name, _) = lex::ident_at(self.masked, at)?;
                    bound = *self.bound.lookup(name, at)?;
                }
            }
        }
        None
    }
}

/// What a find answers at `at` (also in `Array.from(...)`), or a name there, with or without an index (`rows[0]`).
fn value_at(masked: &[u8], rows: &[Rows], at: usize) -> Option<(Bound, usize)> {
    let array = b"Array.from(";
    if masked.get(at..at + array.len()) == Some(array) {
        let inner = lex::skip_trivia(masked, at + array.len());
        let (bound, end) = value_at(masked, rows, inner)?;
        let close = lex::skip_trivia(masked, end);
        return (masked.get(close) == Some(&b')')).then_some((bound, close + 1));
    }
    let (bound, end) = match rows.iter().position(|one| one.start == at) {
        Some(index) => (Bound::Rows(index), rows.get(index)?.end),
        None => (Bound::As(at), lex::ident_at(masked, at)?.1),
    };
    let indexed = masked.get(end) == Some(&b'[');
    Some((bound, if indexed { lex::skip_group(masked, end) } else { end }))
}

/// Each name of the text that is declared, a loop's or a function's parameter, with what it is bound to.
fn bindings(masked: &[u8], rows: &[Rows]) -> Scoped<Bound> {
    let mut entries = Vec::new();
    let declared = find_maps::declarations(masked);
    let positions: Vec<usize> = declared.iter().map(|declaration| declaration.at).collect();
    let ends = find_maps::block_ends(masked, &positions);
    for declaration in declared {
        let end = ends.get(&declaration.at).copied().unwrap_or(masked.len());
        match declaration.pattern {
            Pattern::Name(name) => {
                let bound = bound_of(masked, rows, declaration.value);
                entries.push((name, declaration.at, end, bound));
            }
            Pattern::Destructured(names) => {
                entries.extend(
                    names
                        .into_iter()
                        .map(|(local, _)| (local, declaration.at, end, Bound::Other)),
                );
            }
        }
    }
    for (keyword, at) in lex::identifiers(masked) {
        match keyword {
            "const" | "let" | "var" => entries.extend(loop_row(masked, rows, at, keyword)),
            "function" => {
                let named = lex::skip_trivia(masked, at + keyword.len());
                let open = lex::ident_at(masked, named).map_or(named, |(_, after)| lex::skip_trivia(masked, after));
                if masked.get(open) == Some(&b'(') {
                    let end = body_end(masked, lex::skip_group(masked, open));
                    entries.extend(
                        parameters(masked, open)
                            .into_iter()
                            .map(|name| (name, open, end, Bound::Other)),
                    );
                }
            }
            "if" | "for" | "while" | "switch" | "with" => {}
            // a method of an object or a class, and a catch
            name => {
                let open = lex::skip_trivia(masked, at + name.len());
                let body = match masked.get(open) {
                    Some(b'(') => lex::skip_trivia(masked, lex::skip_group(masked, open)),
                    _ => continue,
                };
                if masked.get(body) == Some(&b'{') {
                    let end = lex::skip_group(masked, body);
                    entries.extend(
                        parameters(masked, open)
                            .into_iter()
                            .map(|name| (name, open, end, Bound::Other)),
                    );
                }
            }
        }
    }
    for (at, pair) in masked.windows(2).enumerate() {
        if pair == b"=>" {
            entries.extend(arrow_parameters(masked, rows, at));
        }
    }
    let assigned: Vec<(&str, usize, usize)> = lex::identifiers(masked)
        .filter_map(|(name, at)| Some((name, at, assigned_value(masked, name, at)?)))
        .collect();
    let positions: Vec<usize> = assigned.iter().map(|(_, at, _)| *at).collect();
    let ends = find_maps::block_ends(masked, &positions);
    for (name, at, value) in assigned {
        // what is assigned is read before the name has it
        let from = find_maps::statement_end(masked, value);
        // to the end of its block, after which the name may be as it was
        let end = ends.get(&at).copied().unwrap_or(masked.len());
        entries.push((name.to_string(), from, end, bound_of(masked, rows, value)));
    }
    Scoped { entries }
}

/// Where the value is that the name at `at` is given by a statement of its own (`rows = ...`): not where it is declared, in
/// an expression, or under an `if` or a loop with no block, after which the name may be as it was.
fn assigned_value(masked: &[u8], name: &str, at: usize) -> Option<usize> {
    let equals = lex::skip_trivia(masked, at + name.len());
    if masked.get(equals) != Some(&b'=') || matches!(masked.get(equals + 1), Some(b'=' | b'>')) {
        return None;
    }
    if let Some(last) = before(masked, at) {
        let word = lex::ident_at(masked, name_start(masked, last)).map(|(word, _)| word);
        let under = masked[last] == b')'
            && opens(masked, last)
                .and_then(|open| before(masked, open))
                .and_then(|last| lex::ident_at(masked, name_start(masked, last)))
                .is_some_and(|(word, _)| matches!(word, "if" | "for" | "while"));
        if under || b".,(&|?:=[".contains(&masked[last]) || matches!(word, Some("const" | "let" | "var" | "else")) {
            return None;
        }
    }
    Some(lex::skip_trivia(masked, equals + 1))
}

/// What a name given the value at `value` is bound to.
fn bound_of(masked: &[u8], rows: &[Rows], value: usize) -> Bound {
    value_at(masked, rows, value)
        .filter(|(_, after)| {
            let next = lex::skip_trivia(masked, *after);
            !matches!(masked.get(next), Some(b'.' | b'?' | b'(' | b'['))
        })
        .map_or(Bound::Other, |(bound, _)| bound)
}

type Entry = (String, usize, usize, Bound);

/// `for (const row of rows)`, whose keyword is at `at`.
fn loop_row(masked: &[u8], rows: &[Rows], at: usize, keyword: &str) -> Option<Entry> {
    let (name, after) = lex::ident_at(masked, lex::skip_trivia(masked, at + keyword.len()))?;
    let (of, after) = lex::ident_at(masked, lex::skip_trivia(masked, after))?;
    if of != "of" {
        return None;
    }
    let value = lex::skip_trivia(masked, after);
    let close = lex::expression_end(masked, value);
    let bound = value_at(masked, rows, value)
        .filter(|(_, end)| lex::skip_trivia(masked, *end) == close)
        .map_or(Bound::Other, |(bound, _)| bound);
    Some((name.to_string(), at, body_end(masked, close + 1), bound))
}

/// The parameters of the arrow function whose `=>` is at `at`: the first is a row where the function is given to a method
/// of rows (`rows.map(row => ...)`).
fn arrow_parameters(masked: &[u8], rows: &[Rows], at: usize) -> Vec<Entry> {
    let Some(last) = before(masked, at) else {
        return Vec::new();
    };
    let (start, names) = if masked[last] == b')' {
        let Some(open) = opens(masked, last) else {
            return Vec::new();
        };
        (open, parameters(masked, open))
    } else {
        let start = name_start(masked, last);
        let name = lex::ident_at(masked, start).map(|(name, _)| name.to_string());
        (start, name.into_iter().collect())
    };
    let end = body_end(masked, at + 2);
    let given = given_rows(masked, rows, start);
    names
        .into_iter()
        .enumerate()
        .map(|(index, name)| {
            let bound = given.filter(|_| index == 0).unwrap_or(Bound::Other);
            (name, start, end, bound)
        })
        .collect()
}

/// Whose rows the function that starts at `at` is called with: `rows.map(` or `find(...).list().forEach(` before it.
fn given_rows(masked: &[u8], rows: &[Rows], at: usize) -> Option<Bound> {
    const EACH: &[&str] = &[
        "map",
        "forEach",
        "filter",
        "some",
        "every",
        "find",
        "flatMap",
        "sort",
        "findIndex",
    ];
    let open = before(masked, at).filter(|open| masked[*open] == b'(')?;
    let method_at = name_start(masked, before(masked, open)?);
    let (method, _) = lex::ident_at(masked, method_at)?;
    let mut dot = before(masked, method_at).filter(|dot| masked[*dot] == b'.')?;
    if !EACH.contains(&method) {
        return None;
    }
    if dot > 0 && masked[dot - 1] == b'?' {
        dot -= 1;
    }
    let last = before(masked, dot)?;
    if let Some(index) = rows.iter().position(|one| one.end == last + 1) {
        return Some(Bound::Rows(index));
    }
    let start = name_start(masked, last);
    let alone = lex::ident_at(masked, start).is_some() && before(masked, start).is_none_or(|at| masked[at] != b'.');
    alone.then_some(Bound::As(start))
}

/// The names of the parameters in the group that opens at `open`, those that are plain names.
fn parameters(masked: &[u8], open: usize) -> Vec<String> {
    lex::arguments(masked, open)
        .0
        .into_iter()
        .filter_map(|(start, _)| lex::ident_at(masked, start).map(|(name, _)| name.to_string()))
        .collect()
}

/// The end of a function's or a loop's body, which starts after `at`.
fn body_end(masked: &[u8], at: usize) -> usize {
    let body = lex::skip_trivia(masked, at);
    if masked.get(body) == Some(&b'{') {
        lex::skip_group(masked, body)
    } else {
        find_maps::statement_end(masked, body)
    }
}

/// The index of the last character before `at` that is no space.
fn before(masked: &[u8], at: usize) -> Option<usize> {
    masked.get(..at)?.iter().rposition(|byte| !byte.is_ascii_whitespace())
}

/// Where the name that ends at `last` starts.
fn name_start(masked: &[u8], last: usize) -> usize {
    masked
        .get(..=last)
        .unwrap_or_default()
        .iter()
        .rposition(|byte| !lex::is_ident_byte(*byte))
        .map_or(0, |before| before + 1)
}

/// The index of the `(` that the `)` at `close` ends.
fn opens(masked: &[u8], close: usize) -> Option<usize> {
    let mut depth = 0usize;
    for at in (0..=close).rev() {
        match masked[at] {
            b')' | b']' | b'}' => depth += 1,
            b'(' | b'[' | b'{' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}
