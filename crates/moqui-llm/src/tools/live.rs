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

//! What a tool call shows besides its line ([`super::title`]; docs/ai/Assist.md, "Tool lines"): the last output line while
//! it works ([`LiveLine`]), replaced in place, and the short result at the end of the line once it is done ([`brief`],
//! which [`ToolOutcome::with_brief`](super::ToolOutcome::with_brief) gives). Both come from what a program prints or a
//! tool reads, so they are made one line and lose their secrets as the line itself does.

use std::time::{Duration, Instant};

use serde_json::json;

use super::title::{clean, cut};
use crate::run::context::TurnContext;
use crate::run::events::EventSink;

/// The most characters of the short result.
pub const BRIEF_MAX: usize = 40;
/// The most characters of an output line.
const OUTPUT_MAX: usize = 200;
/// Output lines go out at most this often.
const OUTPUT_EVERY: Duration = Duration::from_millis(500);

/// A tool's short result (`exit 0, 14 s`, `180 lines`) as it is shown at the end of the line.
pub fn brief(text: &str, extra_keys: &[String]) -> Option<String> {
    let text = clean(text, extra_keys);
    (!text.is_empty()).then(|| cut(&text, BRIEF_MAX))
}

/// A command's end as a short result: `exit 0, 14 s`.
pub fn exit_brief(code: i64, seconds: u64) -> String {
    format!("exit {code}, {seconds} s")
}

/// The last output line of a tool while it works, shown under the call's line and replaced in place: the live event
/// `tool.output` (`toolCallId`, `line`), never stored. A tool that waits on something which writes (a child process, a
/// terminal) keeps one for the call and gives it the newest line as often as it looks.
pub struct LiveLine {
    tool_call_id: String,
    extra_keys: Vec<String>,
    shown: String,
    at: Option<Instant>,
}

impl LiveLine {
    pub fn of(ctx: &TurnContext<'_>) -> Self {
        let keys = ctx
            .events
            .factory()
            .map(|factory| crate::facade(&factory).conf().content_log.redact_keys.clone());
        Self::for_call(&ctx.call.tool_call_id, keys.unwrap_or_default())
    }

    /// The line of a call whose run waits ([`crate::run::waits`]).
    pub(crate) fn for_call(tool_call_id: &str, extra_keys: Vec<String>) -> Self {
        Self {
            tool_call_id: tool_call_id.to_string(),
            extra_keys,
            shown: String::new(),
            at: None,
        }
    }

    /// Show the last line of `output` that says something, unless it is the one shown or one went out just now.
    pub fn show(&mut self, events: &mut EventSink, output: &str) {
        if let Some(line) = self.next(output, Instant::now()) {
            events.live("tool.output", json!({"toolCallId": self.tool_call_id, "line": line}));
        }
    }

    fn next(&mut self, output: &str, now: Instant) -> Option<String> {
        if self
            .at
            .is_some_and(|at| now.saturating_duration_since(at) < OUTPUT_EVERY)
        {
            return None;
        }
        // a line written over itself (a progress bar) is what was written last
        let line = output
            .rsplit(['\n', '\r'])
            .map(|line| clean(line, &self.extra_keys))
            .find(|line| !line.is_empty())?;
        let line = cut(&line, OUTPUT_MAX);
        if line == self.shown {
            return None;
        }
        self.at = Some(now);
        self.shown.clone_from(&line);
        Some(line)
    }
}

#[cfg(test)]
#[path = "live_tests.rs"]
mod tests;
