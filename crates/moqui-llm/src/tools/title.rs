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

//! The line of a tool call that the clients show (docs/ai/Assist.md, "Tool lines"): `source · mr-mantle/…/OrderServices.xml
//! 120-180`. The tool gives what it works on ([`AgentTool::title`]); [`of_call`] makes the line of it, once, for the
//! `tool.call` event and the stored part, so the drawer, the terminal client and the history agree. A call of `run_tool`
//! is named as the tool it runs.
//!
//! Nothing else is redacted when it is written, so the line is: the tool gets its arguments after
//! [`usage::redact`](crate::usage::redact), and the line has the values of secret-named words (`--password x`,
//! `DB_PASSWORD=x`) taken out, as what is typed into a terminal is text and not JSON.

use std::panic::{catch_unwind, AssertUnwindSafe};

use serde_json::{json, Value as Json};

use super::{lazy, repair, AgentTool};
use crate::usage;

/// The most characters of a call's line.
pub const LINE_MAX: usize = 120;
/// A path this short is shown whole.
const PATH_MAX: usize = 40;

/// The line of a call of the tool `name` (`tool`, when it is one of the run's) with `args` as the model gave them,
/// which may not fit the tool's schema. `None` when the tool gives none: the client then makes one from the arguments.
pub fn of_call(name: &str, tool: Option<&dyn AgentTool>, args: &Json, extra_keys: &[String]) -> Option<String> {
    if name != lazy::RUN {
        return of_tool(tool?, args, extra_keys);
    }
    // the tool it runs, when that is one of this server's own: a service or a remote tool has no title
    let inner = args.get("name").and_then(Json::as_str)?.trim();
    let tool = registered(inner)?;
    let parameters = match args.get("parameters") {
        Some(Json::String(text)) => serde_json::from_str(text).ok()?,
        Some(parameters) => parameters.clone(),
        None => json!({}),
    };
    of_tool(tool, &parameters, extra_keys)
}

/// The Rust tool `name` of this server.
fn registered(name: &str) -> Option<&'static dyn AgentTool> {
    super::registered()
        .iter()
        .find(|tool| tool.spec().name == name)
        .map(std::convert::AsRef::as_ref)
}

fn of_tool(tool: &dyn AgentTool, args: &Json, extra_keys: &[String]) -> Option<String> {
    let spec = tool.spec();
    let detail = catch_unwind(AssertUnwindSafe(|| {
        let args = repair::repair(args, &spec.parameters).args;
        let args: Json = serde_json::from_str(&usage::redact(&args.to_string(), extra_keys)).ok()?;
        tool.title(&args)
    }))
    .unwrap_or_else(|_| {
        tracing::error!("the title of a call of agent tool {} panicked", spec.name);
        None
    })?;
    let detail = clean(&detail, extra_keys);
    (!detail.is_empty()).then(|| cut(&format!("{} · {detail}", spec.name), LINE_MAX))
}

/// `count` of `what`, in the singular for one: `1 line`, `180 lines`.
pub fn counted(count: usize, what: &str) -> String {
    format!("{count} {what}{}", if count == 1 { "" } else { "s" })
}

/// A path for a line: one that is long is cut in the middle, its component (or root) and its file name kept
/// (`mr-mantle/…/OrderServices.xml`). Takes `component://<component>/<path>`, `root:path` and an absolute path, whose
/// component is found by the `components/<set>/<component>` folder it is in.
pub fn path(named: &str) -> String {
    let named = named.trim();
    let named = named.strip_prefix("component://").unwrap_or(named);
    match named.split_once(':') {
        Some((root, rest)) if !rest.is_empty() && !root.contains('/') => {
            short(&format!("{root}/{}", rest.trim_start_matches('/')))
        }
        _ => short(named),
    }
}

/// An artifact's id for a line, the location in it (`screen:component://…`) as [`path`] shows one.
pub fn artifact(id: &str) -> String {
    match id.trim().split_once("component://") {
        Some((kind, location)) => format!("{kind}{}", path(location)),
        None => id.trim().to_string(),
    }
}

fn short(path: &str) -> String {
    let path = path.trim_end_matches('/');
    let mut parts: Vec<&str> = path.split('/').collect();
    if let Some(at) = parts.iter().rposition(|part| *part == "components") {
        if at + 3 < parts.len() {
            parts.drain(..at + 2);
        }
    }
    let whole = parts.join("/");
    let count = parts.len();
    if whole.chars().count() <= PATH_MAX || count < 3 {
        return whole;
    }
    if parts[0].is_empty() {
        // an absolute path of no component: where the file is, not the disk's first folder
        return format!("…/{}/{}", parts[count - 2], parts[count - 1]);
    }
    format!("{}/…/{}", parts[0], parts[count - 1])
}

/// A text argument that says something.
pub fn text<'a>(args: &'a Json, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Json::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

/// An action on a page with those of its arguments that are given, in the order of `keys`: `act click e5`. A value typed
/// is not among them.
pub(super) fn page_act(args: &Json, action: &str, keys: &[&str]) -> String {
    std::iter::once(action)
        .chain(keys.iter().filter_map(|key| text(args, key)))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The last part of a path.
pub fn file_name(named: &str) -> &str {
    let named = named.trim().trim_end_matches('/');
    named.rsplit(['/', ':']).next().unwrap_or(named)
}

/// The first `most` of `names`, and `…` when there are more.
pub fn names(names: &[String], most: usize) -> String {
    let mut shown: Vec<&str> = names.iter().take(most).map(String::as_str).collect();
    if names.len() > most {
        shown.push("…");
    }
    shown.join(", ")
}

/// `text` at most `max` characters long, its end cut.
pub fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let kept: String = text.chars().take(max.saturating_sub(1)).collect();
    format!("{}…", kept.trim_end())
}

/// `text` on one line, with no escape sequences or control characters and its secrets taken out. Cut it after, or half
/// a token would not be seen as one.
pub(super) fn clean(text: &str, extra_keys: &[String]) -> String {
    let line = plain(text).split_whitespace().collect::<Vec<_>>().join(" ");
    hide_named(&usage::redact(&line, extra_keys), extra_keys, false)
}

/// `text` of several lines with its secrets taken out: token-shaped words, on each line the values it names, and the value
/// after a label ([`Labels`]).
pub(crate) fn without_secrets(text: &str, extra_keys: &[String]) -> String {
    let mut labels = Labels::new(extra_keys);
    usage::redact(text, extra_keys)
        .split('\n')
        .map(|line| labels.clean(line))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The conf's `redact-keys`, of the server of this thread's context.
pub(crate) fn redact_keys() -> Vec<String> {
    moqui_core::context::ExecutionContext::with_current(|ec| {
        crate::facade(ec.factory()).conf().content_log.redact_keys.clone()
    })
    .unwrap_or_default()
}

/// The most words of a label ([`Labels`]).
const LABEL_WORDS: usize = 4;

/// Finds, line by line, the secrets that a page shows under or beside their label with no colon between: a line, or a cell
/// of a table's row, that is nothing but a secret's name, and the line or the cell after it where that is a single word
/// with a digit in it. Within a sentence a name is no label, or ordinary text about passwords would lose words.
pub(crate) struct Labels<'a> {
    extra_keys: &'a [String],
    /// The last line that says anything is a label.
    named: bool,
}

impl<'a> Labels<'a> {
    pub(crate) fn new(extra_keys: &'a [String]) -> Self {
        Self {
            extra_keys,
            named: false,
        }
    }

    /// The next `line` with the values it names or has after a label replaced.
    pub(crate) fn clean(&mut self, line: &str) -> String {
        let mut line = line.to_string();
        // from the last, so that the places of those before it stay
        for value in self.values_in(&line).into_iter().rev() {
            line.replace_range(value, usage::REDACTED);
        }
        hide_named(&line, self.extra_keys, false)
    }

    /// Where the values of labels are in the next `line`, in bytes and in their order.
    fn values_in(&mut self, line: &str) -> Vec<std::ops::Range<usize>> {
        let said = said_in(line);
        if said.is_empty() {
            return Vec::new();
        }
        let mut named = std::mem::take(&mut self.named);
        let (mut values, mut at) = (Vec::new(), said.start);
        let mut cells = 0;
        for cell in line[said].split('|') {
            let text = cell.trim();
            if named && is_value(text) {
                let start = at + (cell.len() - cell.trim_start().len());
                values.push(start..start + text.len());
            }
            named = self.is_label(text);
            cells += 1;
            at += cell.len() + 1;
        }
        // the label at the end of a row names nothing in the next one
        self.named = named && cells == 1;
        values
    }

    fn is_label(&self, text: &str) -> bool {
        let text = text.trim_end_matches([':', '*', ' ']);
        let plain = |ch: char| ch.is_alphanumeric() || matches!(ch, ' ' | '-' | '_');
        !text.is_empty()
            && text.chars().all(plain)
            && text.split_whitespace().count() <= LABEL_WORDS
            && usage::secret_name(&text.split_whitespace().collect::<String>(), self.extra_keys)
    }
}

fn is_value(text: &str) -> bool {
    !text.contains(char::is_whitespace) && text.contains(|ch: char| ch.is_ascii_digit())
}

/// What a line says: all of it but the spaces around, or the text that a page's outline has in quotes for a text and a
/// table's row (`* text "Token"`, `[e5] row "Token | abc1"`).
fn said_in(line: &str) -> std::ops::Range<usize> {
    let shown = line.trim();
    let start = line.len() - line.trim_start().len();
    let whole = start..start + shown.len();
    let node = shown.strip_prefix("* ").unwrap_or(shown);
    let quoted = if let Some(text) = node.strip_prefix("text \"") {
        text.strip_suffix('"').map(|text| (text, 1))
    } else {
        let row = node
            .strip_prefix('[')
            .and_then(|rest| rest.split_once("] row \""))
            .filter(|(reference, _)| !reference.contains(' '));
        // its states come after the quotes
        row.and_then(|(_, rest)| rest.rfind('"').map(|end| (&rest[..end], rest.len() - end)))
    };
    quoted.map_or(whole.clone(), |(text, after)| {
        whole.end - after - text.len()..whole.end - after
    })
}

/// What a file holds that is given to a model unasked (a change to review): `text` of the file `path` with its secrets taken
/// out. Token-shaped words go in any file. What a line names as a secret goes in a file of settings, and in a shell's script,
/// which assigns without quotes; in another, as code and XML, where it is a text in quotes, as `token = read()` and
/// `password: String` tell nothing and are what is reviewed.
#[must_use]
pub fn file_as_read(path: &str, text: &str) -> String {
    const SETTINGS: &[&str] = &[
        "bash",
        "bat",
        "cfg",
        "cmd",
        "conf",
        "env",
        "ini",
        "json",
        "ksh",
        "properties",
        "ps1",
        "sh",
        "toml",
        "txt",
        "yaml",
        "yml",
        "zsh",
    ];
    let keys = redact_keys();
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    let settings = name.starts_with(".env")
        || name
            .rsplit_once('.')
            .is_none_or(|(_, extension)| SETTINGS.contains(&extension));
    text.split('\n')
        .map(|line| hide_named(&usage::redact(line, &keys), &keys, !settings))
        .collect::<Vec<_>>()
        .join("\n")
}

/// `text` with its terminal escape sequences left out and its other control characters (and the marks that turn the
/// direction of text) as spaces.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\u{1b}' {
            let hidden = ch.is_control() || matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
            out.push(if hidden { ' ' } else { ch });
            continue;
        }
        match chars.next() {
            // CSI: to its final byte
            Some('[') => {
                for ch in chars.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&ch) {
                        break;
                    }
                }
            }
            // OSC, DCS, SOS, PM and APC: a string, to BEL or ESC \
            Some(']' | 'P' | 'X' | '^' | '_') => {
                while let Some(ch) = chars.next() {
                    if ch == '\u{7}' {
                        break;
                    }
                    if ch == '\u{1b}' {
                        chars.next_if_eq(&'\\');
                        break;
                    }
                }
            }
            // an escape with intermediate characters (a character set, `ESC ( B`): to its final one
            Some('\u{20}'..='\u{2f}') => {
                for ch in chars.by_ref() {
                    if !('\u{20}'..='\u{2f}').contains(&ch) {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// The secrets a line names replaced: the value after a secret-named word (`--token x`, `API_KEY=x`,
/// `Authorization: Basic x`, `"password":"x"`, `?token=x&`), quoted or not, and the password in an address
/// (`postgres://joe:x@db`). With `quoted` only values in quotes, and no empty one.
fn hide_named(line: &str, extra_keys: &[String], quoted: bool) -> String {
    let line = hide_userinfo(line);
    let mut out = String::with_capacity(line.len());
    let mut rest = line.as_str();
    while let Some(first) = rest.chars().next() {
        let end = rest.find(|ch| !in_name(ch)).unwrap_or(rest.len());
        if end == 0 {
            out.push(first);
            rest = &rest[first.len_utf8()..];
            continue;
        }
        let name = &rest[..end];
        out.push_str(name);
        rest = &rest[end..];
        let word = name.trim_matches(|ch: char| !ch.is_alphanumeric());
        if word.is_empty() || !usage::secret_name(word, extra_keys) {
            continue;
        }
        let Some(start) = value_start(rest, name.starts_with("--")) else {
            continue;
        };
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let end = value_end(rest);
        let literal = rest.starts_with(['"', '\'', '`', '\\']) && end > 2;
        if end > 0 && (literal || !quoted) {
            out.push_str(usage::REDACTED);
            rest = &rest[end..];
        }
    }
    out
}

fn in_name(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '_' | '-' | '.')
}

/// Where the value of the name before `rest` starts: after `=` or `:` (the name may be quoted), or the spaces after a
/// `flag`.
fn value_start(rest: &str, flag: bool) -> Option<usize> {
    let after_quote = rest.strip_prefix('\\').unwrap_or(rest);
    let after_quote = after_quote.strip_prefix(['"', '\'']).unwrap_or(after_quote);
    let value = match after_quote.trim_start().strip_prefix(['=', ':']) {
        Some(value) => value.trim_start(),
        None if flag && rest.starts_with(' ') => rest.trim_start(),
        None => return None,
    };
    Some(rest.len() - value.len())
}

/// Where the value `rest` starts with ends: at its closing quote (or the line's end with none), else at a space or what
/// parts values. The scheme of an Authorization header is a part of it.
fn value_end(rest: &str) -> usize {
    for quote in ["\\\"", "\"", "'"] {
        if let Some(inner) = rest.strip_prefix(quote) {
            return inner
                .find(quote)
                .map_or(rest.len(), |at| quote.len() + at + quote.len());
        }
    }
    let bare = |text: &str| text.find([' ', '&', ';', '"', '\'']).unwrap_or(text.len());
    let end = bare(rest);
    let scheme = ["basic", "bearer", "token", "apikey", "digest"]
        .iter()
        .any(|scheme| rest[..end].eq_ignore_ascii_case(scheme));
    if scheme && rest[end..].starts_with(' ') {
        return end + 1 + bare(&rest[end + 1..]);
    }
    end
}

/// The password of each address with one (`scheme://user:password@host`) replaced.
fn hide_userinfo(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(at) = rest.find("://") {
        let (before, after) = rest.split_at(at + 3);
        out.push_str(before);
        rest = after;
        let host = rest.find([' ', '/']).unwrap_or(rest.len());
        let Some(sign) = rest[..host].rfind('@') else {
            continue;
        };
        if let Some(colon) = rest[..sign].find(':') {
            out.push_str(&rest[..=colon]);
            out.push_str(usage::REDACTED);
            rest = &rest[sign..];
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
#[path = "title_tests.rs"]
mod tests;
