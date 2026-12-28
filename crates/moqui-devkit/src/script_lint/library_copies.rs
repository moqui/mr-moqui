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

//! `script-lib-copy` (Big-Reviews1 5.2): a local definition of a function the framework's script library has
//! (`component://framework/service/org/moqui/ScriptLib.js`), under its name or a name its copies go by, with its shape:
//! a function of the library's number of parameters whose body has one of the library function's marks (a `find` that
//! calls `ec.entity.find`, a `page` that reads `pageSize`). The script imports the library's instead
//! (`const {textOrNull: text} = ec.resource.script(".../ScriptLib.js")`).
//!
//! It reads the server scripts: `.js` files under a `service/` directory and the `<script>` bodies of XML files, outside a
//! component's `test/`. The copies there were when the rule came are its baseline ([`BASELINE`]), which only shrinks: a
//! copy the sweep replaces leaves it, and `moqui lint --scripts` names an entry whose copy is gone, to be removed.

use std::collections::BTreeSet;

use super::lex;

pub(super) const RULE: &str = "script-lib-copy";

/// The copies there were (`<file> <name>` a line, the file under `runtime/components`), each an error no longer.
pub(super) const BASELINE: &str = include_str!("../../script-lint-baseline/library-copies.txt");
/// The first lines of [`BASELINE`].
#[cfg(test)]
pub(super) const HEADER: &str = "# The copies of ScriptLib functions there were when `moqui lint --scripts` came to refuse them (script-lib-copy,\n\
# Big-Reviews1 5.2): `<file under runtime/components> <name>` a line, sorted. Remove an entry when its copy goes; never\n\
# add one (a new copy imports the library's function instead).\n";
/// Where [`BASELINE`] is, to name in a finding.
pub(super) const BASELINE_FILE: &str = "crates/moqui-devkit/script-lint-baseline/library-copies.txt";

/// The library itself, whose definitions are the ones the rule points to.
const LIBRARY: &str = "base/framework/service/org/moqui/ScriptLib.js";

/// A library function: the names a copy goes by (its own first), the parameters a copy takes, the marks one of which
/// its body has (none: any body), and whether it turns artifact authorization off (a copy is one only when its body
/// does too: a find that keeps authorization is another function under the name).
struct Helper {
    names: &'static [&'static str],
    params: (usize, usize),
    marks: &'static [&'static str],
    authz_off: bool,
}

const fn helper(names: &'static [&'static str], params: (usize, usize), marks: &'static [&'static str]) -> Helper {
    Helper {
        names,
        params,
        marks,
        authz_off: false,
    }
}

const fn authz_off(names: &'static [&'static str], params: (usize, usize), marks: &'static [&'static str]) -> Helper {
    Helper {
        names,
        params,
        marks,
        authz_off: true,
    }
}

/// The library functions that read with artifact authorization off.
pub(super) const AUTHZ_OFF: &[&str] = &["find", "one", "oneWith", "rows", "rowsIn"];

const HELPERS: &[Helper] = &[
    helper(&["blank"], (1, 1), &["trim"]),
    helper(&["text"], (1, 1), &["String(", "trim"]),
    helper(&["textOrNull"], (1, 1), &[]),
    helper(&["dec"], (1, 1), &["toDecimal"]),
    helper(
        &["toMillis", "ms", "millis"],
        (1, 1),
        &["Date", "timestampMillis", "getTime", "parse"],
    ),
    helper(&["nowMillis", "nowMs"], (0, 0), &["nowTimestamp"]),
    helper(&["dayKey"], (1, 1), &["yyyy-MM-dd", "toISOString"]),
    helper(&["dayText"], (1, 1), &["yyyy", "toISOString"]),
    helper(&["calendarDateText"], (1, 1), &[]),
    helper(&["calendarDayText"], (1, 1), &[]),
    helper(&["dayNumber", "dayNum"], (1, 1), &["86400000", "Date.UTC"]),
    helper(
        &["yes", "flag", "truthy"],
        (1, 1),
        &["\"Y\"", "'Y'", "\"true\"", "'true'"],
    ),
    helper(&["likeText"], (1, 1), &[]),
    helper(&["maskedAddress"], (1, 2), &[]),
    helper(&["maskedAddresses"], (1, 1), &[]),
    helper(&["unique"], (1, 1), &["Set"]),
    helper(&["checkedFind"], (1, 2), &["ec.entity.find"]),
    helper(&["checkedOne"], (1, 2), &[".one()"]),
    helper(&["checkedOneWith"], (3, 3), &[]),
    helper(&["checkedRows"], (1, 2), &[".list()"]),
    helper(&["checkedRowsIn"], (3, 4), &[]),
    helper(&["checkedCall"], (1, 2), &["ec.service", "call("]),
    helper(&["checkedProbe"], (1, 2), &["ec.service", "probe("]),
    helper(&["uncheckedCall"], (1, 2), &["ec.service", "call("]),
    helper(&["uncheckedProbe"], (1, 2), &["ec.service", "probe("]),
    authz_off(&["find"], (1, 2), &["ec.entity.find"]),
    helper(&["one"], (1, 2), &[".one()"]),
    helper(&["oneWith"], (3, 3), &[]),
    helper(&["rows"], (1, 2), &[".list()"]),
    helper(&["rowsIn"], (3, 4), &[]),
    helper(&["map"], (1, 1), &["getMap"]),
    helper(&["pick"], (2, 2), &["fromEntries"]),
    helper(&["active"], (1, 2), &["fromDate", "thruDate"]),
    helper(&["rowInEffect"], (1, 3), &[]),
    helper(&["enumText"], (1, 1), &[]),
    helper(&["statusText"], (1, 1), &[]),
    helper(&["refusal", "refused"], (2, 3), &["applied"]),
    helper(&["page"], (2, 5), &["pageSize"]),
    helper(&["pageList"], (2, 4), &["pageSize"]),
    helper(&["quantityText"], (1, 1), &[]),
    helper(&["bytesText"], (1, 1), &[]),
    helper(&["reasonCode"], (1, 1), &[]),
    helper(&["check"], (1, 1), &["catch"]),
    helper(&["errorsError"], (0, 0), &[]),
    // A raw builder with different error handling is its own operation. Catch copies of the checked
    // library functions and keep rejecting the previous unchecked form.
    helper(&["call"], (1, 2), &["results(ec.service", "disableAuthz"]),
    helper(&["probe"], (1, 3), &["isolated(() => ec.service", "disableAuthz"]),
    helper(&["json"], (1, 2), &["JSON.parse"]),
];

/// A copy: the index of its declaration, the name it has and the library function it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Copy {
    pub at: usize,
    pub name: String,
    pub library: &'static str,
}

/// Whether the rule reads a file: a server script, not the library, not a test.
pub(super) fn applies(path: &str, xml: bool) -> bool {
    let parts: Vec<&str> = path.split('/').collect();
    let in_test = parts.iter().skip(2).any(|part| *part == "test");
    path != LIBRARY && !in_test && (xml || (path.ends_with(".js") && parts.contains(&"service")))
}

/// The baseline's entries.
pub(super) fn baseline() -> BTreeSet<String> {
    BASELINE
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_string)
        .collect()
}

/// A finding's baseline entry.
pub(super) fn entry(path: &str, name: &str) -> String {
    format!("{path} {name}")
}

/// Each copy in a script's text (`masked` its [`lex::mask`]).
pub(super) fn sites(text: &[u8], masked: &[u8]) -> Vec<Copy> {
    let mut found = Vec::new();
    for (word, at) in lex::identifiers(masked) {
        let declared = match word {
            "const" | "let" | "var" => variable(text, masked, at + word.len()),
            "function" => declaration(text, masked, at + word.len()),
            _ => None,
        };
        let Some((name, params, body)) = declared else {
            continue;
        };
        let Some(helper) = HELPERS.iter().find(|helper| helper.names.contains(&name)) else {
            continue;
        };
        let body = String::from_utf8_lossy(text.get(body.0..body.1).unwrap_or_default());
        let shaped = (helper.params.0..=helper.params.1).contains(&params)
            && (helper.marks.is_empty() || helper.marks.iter().any(|mark| body.contains(mark)))
            && (!helper.authz_off || body.contains("disableAuthz"));
        if shaped {
            found.push(Copy {
                at,
                name: name.to_string(),
                library: helper.names[0],
            });
        }
    }
    found
}

/// `const name = <function>` after the keyword at `at`: the name, its parameters and its body's span.
fn variable<'t>(text: &[u8], masked: &'t [u8], at: usize) -> Option<(&'t str, usize, (usize, usize))> {
    let (name, after) = lex::ident_at(masked, lex::skip_trivia(masked, at))?;
    let equals = lex::skip_trivia(masked, after);
    if masked.get(equals) != Some(&b'=') || matches!(masked.get(equals + 1), Some(b'=' | b'>')) {
        return None;
    }
    let mut value = lex::skip_trivia(masked, equals + 1);
    if let Some(("async", after)) = lex::ident_at(masked, value) {
        value = lex::skip_trivia(masked, after);
    }
    if let Some(("function", after)) = lex::ident_at(masked, value) {
        let (params, body) = function_rest(text, masked, after)?;
        return Some((name, params, body));
    }
    let (params, arrow) = match masked.get(value) {
        Some(b'(') => (parameters(text, value), lex::skip_group(masked, value)),
        _ => (1, lex::ident_at(masked, value)?.1),
    };
    let arrow = lex::skip_trivia(masked, arrow);
    if masked.get(arrow..arrow + 2) != Some(b"=>") {
        return None;
    }
    let start = lex::skip_trivia(masked, arrow + 2);
    let end = if masked.get(start) == Some(&b'{') {
        lex::skip_group(masked, start)
    } else {
        expression_body_end(masked, start)
    };
    Some((name, params, (start, end)))
}

/// `function name(...) {...}` after the keyword at `at`.
fn declaration<'t>(text: &[u8], masked: &'t [u8], at: usize) -> Option<(&'t str, usize, (usize, usize))> {
    let (name, after) = lex::ident_at(masked, lex::skip_trivia(masked, at))?;
    let (params, body) = function_rest(text, masked, after)?;
    Some((name, params, body))
}

/// The parameters and body of a function whose name (if any) ends at `at`.
fn function_rest(text: &[u8], masked: &[u8], at: usize) -> Option<(usize, (usize, usize))> {
    let mut open = lex::skip_trivia(masked, at);
    if masked.get(open) == Some(&b'*') {
        open = lex::skip_trivia(masked, open + 1);
    }
    if let Some((_, after)) = lex::ident_at(masked, open) {
        open = lex::skip_trivia(masked, after);
    }
    if masked.get(open) != Some(&b'(') {
        return None;
    }
    let params = parameters(text, open);
    let start = lex::skip_trivia(masked, lex::skip_group(masked, open));
    if masked.get(start) != Some(&b'{') {
        return None;
    }
    Some((params, (start, lex::skip_group(masked, start))))
}

/// How many parameters the list whose `(` is at `at` has.
fn parameters(text: &[u8], at: usize) -> usize {
    lex::arguments(text, at).0.len()
}

/// The end of an arrow function's expression body at `at`: a `;`, a `,` or a closing bracket at its depth, or a line
/// break after which the expression does not go on (the next line starts a statement).
fn expression_body_end(masked: &[u8], mut at: usize) -> usize {
    let mut last = 0u8;
    while let Some(&byte) = masked.get(at) {
        match byte {
            b'(' | b'[' | b'{' => {
                at = lex::skip_group(masked, at);
                last = b')';
                continue;
            }
            b';' | b',' | b')' | b']' | b'}' => return at,
            b'\n' => {
                let next = lex::skip_trivia(masked, at);
                let goes_on = matches!(
                    last,
                    b'=' | b'>' | b'?' | b':' | b'&' | b'|' | b'+' | b'-' | b'*' | b'/' | b'.' | b'!' | b'<' | b'%'
                ) || matches!(
                    masked.get(next),
                    Some(b'?' | b':' | b'.' | b'&' | b'|' | b'+' | b'-' | b'*')
                );
                if !goes_on {
                    return at;
                }
            }
            _ => {}
        }
        if !byte.is_ascii_whitespace() {
            last = byte;
        }
        at += 1;
    }
    at
}
