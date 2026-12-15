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
    hide_named(&usage::redact(&line, extra_keys), extra_keys)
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
            // OSC: to BEL or ESC \
            Some(']') => {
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
            _ => {}
        }
    }
    out
}

/// The values of secret-named words of a line replaced: `--token x`, `API_KEY=x`, `Authorization: Basic x`.
fn hide_named(line: &str, extra_keys: &[String]) -> String {
    let secret = |name: &str| {
        let name = name.trim_matches(|ch: char| !ch.is_alphanumeric());
        !name.is_empty() && usage::secret_name(name, extra_keys)
    };
    let mut out: Vec<String> = Vec::new();
    let mut hide_next = false;
    for word in line.split(' ') {
        if hide_next {
            // the scheme of an Authorization header stands before its value
            hide_next = word.eq_ignore_ascii_case("basic") || word.eq_ignore_ascii_case("bearer");
            out.push(if hide_next { word } else { usage::REDACTED }.to_string());
            continue;
        }
        match word.split_once(['=', ':']) {
            Some((name, "")) if secret(name) => {
                hide_next = true;
                out.push(word.to_string());
            }
            Some((name, _)) if secret(name) => {
                let kept = &word[..=name.len()];
                out.push(format!("{kept}{}", usage::REDACTED));
            }
            None if word.starts_with("--") && secret(word) => {
                hide_next = true;
                out.push(word.to_string());
            }
            _ => out.push(word.to_string()),
        }
    }
    out.join(" ")
}

#[cfg(test)]
#[path = "title_tests.rs"]
mod tests;
