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

//! The line of a `terminal` call (docs/ai/Assist.md, "Tool lines"): what is typed, waited for or read (`run: cargo test -p
//! moqui-llm`, `send: y ⏎`, `wait for prompt (120 s)`), and which session it is when the user has more than one.

use moqui_llm::tools::title::{path, text};
use serde_json::Value as Json;

/// The line of a call, or `None` when the arguments name no action.
pub(super) fn of(args: &Json) -> Option<String> {
    let session = text(args, "sessionId").and_then(session_title);
    line(args, session.as_deref())
}

/// The title of the session `id`, when the user has others it could be.
fn session_title(id: &str) -> Option<String> {
    let found = super::service("find#DrivableTerminalSessions", &[]).ok()?;
    let sessions = found["sessions"].as_array().filter(|sessions| sessions.len() > 1)?;
    let session = sessions.iter().find(|session| session["id"].as_str() == Some(id))?;
    Some(
        session["title"]
            .as_str()
            .filter(|title| !title.is_empty())
            .unwrap_or(id)
            .to_string(),
    )
}

fn line(args: &Json, session: Option<&str>) -> Option<String> {
    let action = text(args, "action")?;
    let number = |key: &str| args.get(key).and_then(Json::as_u64);
    let yes = |key: &str| args.get(key).and_then(Json::as_bool) == Some(true);
    let line = match action {
        "run" => format!("run: {}", typed(text(args, "text").unwrap_or_default())),
        "send" => {
            // what is typed keeps its line end, which is Enter
            let keys = text(args, "keys").map(|keys| match keys {
                "Enter" => "⏎",
                keys => keys,
            });
            let sent = args.get("text").and_then(Json::as_str).unwrap_or_default();
            match (typed(sent), keys) {
                (sent, None) => format!("send: {sent}"),
                (sent, Some(keys)) if sent.is_empty() => format!("send keys: {keys}"),
                (sent, Some(keys)) => format!("send: {sent} {keys}"),
            }
        }
        "wait" => {
            let until = if let Some(pattern) = text(args, "pattern") {
                format!("\"{pattern}\"")
            } else if yes("prompt") {
                "prompt".to_string()
            } else if let Some(status) = text(args, "status") {
                status.to_string()
            } else if yes("ended") {
                "its end".to_string()
            } else {
                "quiet".to_string()
            };
            let seconds = number("timeoutSeconds").unwrap_or(super::WAIT);
            format!("wait for {until} ({seconds} s)")
        }
        "read" => match (text(args, "scope"), number("lines")) {
            (Some("last"), Some(lines)) => format!("read last {lines}"),
            (Some(scope), _) => format!("read {scope}"),
            (None, _) => "read".to_string(),
        },
        "open" => {
            let place = text(args, "directory").map(|directory| format!(" in {}", path(directory)));
            format!(
                "open {}{}",
                text(args, "profileName").unwrap_or("shell"),
                place.unwrap_or_default()
            )
        }
        other => other.to_string(),
    };
    Some(match session {
        Some(session) => format!("{line} in {session}"),
        None => line,
    })
}

/// What is typed on one line: each line end as the Enter it is.
pub(in crate::agent) fn typed(text: &str) -> String {
    text.replace("\r\n", "\n")
        .replace(['\n', '\r'], " ⏎ ")
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::line;
    use serde_json::json;

    /// Each action's line, and the session's title when there is one to tell apart.
    #[test]
    fn a_line_says_what_is_typed_waited_for_or_read() {
        for (args, wanted) in [
            (
                json!({"action": "run", "sessionId": "s1", "text": "cargo test -p moqui-llm"}),
                "run: cargo test -p moqui-llm",
            ),
            (json!({"action": "run", "text": "cd a\nls"}), "run: cd a ⏎ ls"),
            (json!({"action": "send", "text": "y\n"}), "send: y ⏎"),
            (json!({"action": "send", "text": "y", "keys": "Enter"}), "send: y ⏎"),
            (json!({"action": "send", "keys": "C-c"}), "send keys: C-c"),
            (
                json!({"action": "wait", "prompt": true, "timeoutSeconds": 60}),
                "wait for prompt (60 s)",
            ),
            (
                json!({"action": "wait", "pattern": "done|failed"}),
                "wait for \"done|failed\" (120 s)",
            ),
            (json!({"action": "read", "scope": "last", "lines": 40}), "read last 40"),
            (
                json!({"action": "open", "profileName": "bash", "directory": "mr-mantle"}),
                "open bash in mr-mantle",
            ),
            (json!({"action": "list"}), "list"),
            // not as the schema has it
            (
                json!({"action": "wait", "timeoutSeconds": "soon"}),
                "wait for quiet (120 s)",
            ),
        ] {
            assert_eq!(line(&args, None).as_deref(), Some(wanted), "{args}");
        }
        assert_eq!(
            line(&json!({"action": "read"}), Some("build")).as_deref(),
            Some("read in build")
        );
        assert_eq!(line(&json!({"text": "y"}), None), None);
    }
}
