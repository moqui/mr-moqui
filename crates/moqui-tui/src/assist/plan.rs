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

//! The modes of a conversation and its plan (docs/ai/Assist.md "Modes"), as `moqui.assist.modes` in the drawer: the names
//! and words of a mode, the commands of the composer, and the plan as the thread draws it.

use serde_json::Value;

use super::state::{list, text, Row, RowKind};

pub const MANUAL: &str = "manual";
pub const PLAN: &str = "plan";
pub const AUTO: &str = "auto";

/// A mode's name. Assist is for business users, whose Plan reads "Plan first".
pub fn label(mode: &str, for_assist: bool) -> &'static str {
    match mode {
        PLAN if for_assist => "Plan first",
        PLAN => "Plan",
        AUTO => "Auto-approve",
        _ => "Manual",
    }
}

/// What a mode does, for the message line and the menu.
pub fn note(mode: &str) -> &'static str {
    match mode {
        PLAN => "looks and plans; changes nothing until you approve",
        AUTO => "safe changes are approved for you; the others ask",
        _ => "looks on its own; asks before each change",
    }
}

/// What Auto-approve is, before its first use in a session, with the server's line of the model that judges.
pub fn auto_intro(agent: &str, judge: Option<&str>) -> String {
    let judge = judge.map_or_else(String::new, |judge| format!("{judge}. "));
    format!(
        "Turn on Auto-approve? A model then checks each change {agent} wants to make, in your place. What you asked for \
         and can be undone is done at once, and edits and commits in the conversation's own worktree unchecked, as nothing \
         there is live. Landing that work in the main tree, shells, pushes, deletions, configuration and permissions, and whatever is \
         unclear still ask you. What looks harmful is denied; /allow lets that one call through once. It goes by what \
         you write yourself, so say what you want done and what not. {judge}It is a convenience and not a guard: it can let \
         through more than you meant, so commit first and look at what it changed. It turns itself off after several \
         denials, and a new conversation starts in Manual."
    )
}

/// That its denials ended it.
pub fn auto_stopped(denials: &str, in_row: bool) -> String {
    let row = if in_row { " in a row" } else { "" };
    format!("Auto-approve is off again after {denials} denials{row}. Each change asks you.")
}

/// How Auto-approve decided a call by itself, as the line under its step: `auto: <reason>`, or that it denied it.
pub fn auto_line(approval: &Value) -> Option<String> {
    let auto = approval.get("auto").filter(|auto| auto.is_object())?;
    if text(approval, "decisionChannel") != "auto" && text(approval, "channel") != "auto" {
        return None;
    }
    let reason = text(auto, "reason");
    match text(auto, "decision").as_str() {
        "approve" => Some(format!("auto: {reason}")),
        "deny" => Some(format!(
            "Auto-approve denied it: {reason} (/allow lets it through once)"
        )),
        _ => None,
    }
}

/// A composer text that is a command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// `/plan`, with the text to send in Plan, or empty.
    Plan(String),
    /// `/mode <name>`.
    Mode(String),
    /// `/allow`: the call Auto-approve denied last, once.
    Allow,
    /// `/back`: the last call of a screen's tool, taken back.
    Back,
    /// `/grants`: the documents the agent may change without asking, and their end.
    Grants,
    /// A typed document source, a drive path, a file search and a citation to re-open.
    Document(String),
    File(String),
    Files(String),
    Cite(String),
    New,
    Help,
}

impl Command {
    /// `None` for any other text, which is a message (a pasted `/apps` path too).
    pub fn of(text: &str) -> Option<Self> {
        let rest = text.trim().strip_prefix('/')?;
        let (name, argument) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        let argument = argument.trim().to_string();
        match name {
            "plan" => Some(Command::Plan(argument)),
            "mode" => Some(Command::Mode(argument.to_lowercase())),
            "allow" => Some(Command::Allow),
            "back" => Some(Command::Back),
            "grants" => Some(Command::Grants),
            "new" => Some(Command::New),
            "document" => Some(Command::Document(argument)),
            "file" => Some(Command::File(argument)),
            "files" => Some(Command::Files(argument)),
            "cite" => Some(Command::Cite(argument)),
            "help" => Some(Command::Help),
            _ => None,
        }
    }
}

/// The commands, for `/help` and while one is typed.
pub fn help(modes: &[String]) -> String {
    let modes = if modes.is_empty() {
        String::new()
    } else {
        let allow = if modes.iter().any(|mode| mode == AUTO) {
            "/allow · "
        } else {
            ""
        };
        format!("/plan [text] · /mode {} · {allow}", modes.join("|"))
    };
    format!("{modes}/back · /grants · /new · /help · /files [search] · /file DRIVE PATH · /document JSON · /cite REF")
}

/// The conversation's newest plan, as the server has it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub artifact_id: String,
    /// The run that changed it last.
    pub run_id: String,
    pub title: String,
    pub summary: String,
    /// Each step and whether it is done.
    pub steps: Vec<(String, bool)>,
    /// `presented`, `expired`, `superseded`, `approved` or `done`.
    pub status: String,
    pub file: String,
    pub text: String,
}

impl Plan {
    /// `value` over what is known of the plan: an event gives its steps, not its text.
    pub fn over(known: Option<&Self>, value: &Value, run_id: &str) -> Self {
        let mut plan = known
            .filter(|known| known.artifact_id == text(value, "artifactId"))
            .cloned()
            .unwrap_or_default();
        let own = |name: &str, had: &str| {
            Some(text(value, name))
                .filter(|text| !text.is_empty())
                .unwrap_or_else(|| had.to_string())
        };
        plan.artifact_id = text(value, "artifactId");
        plan.run_id = own("runId", run_id);
        plan.title = own("title", &plan.title);
        plan.summary = own("summary", &plan.summary);
        plan.status = own("status", "presented");
        plan.file = own("file", &plan.file);
        plan.text = own("text", &plan.text);
        plan.steps = list(value, "steps")
            .map(|step| match step {
                Value::String(text) => (text.clone(), false),
                _ => (
                    text(step, "text"),
                    step.get("done").and_then(Value::as_bool).unwrap_or(false),
                ),
            })
            .collect();
        plan
    }

    /// How far an approved plan is: `2 of 5 steps done`.
    fn progress(&self) -> String {
        let done = self.steps.iter().filter(|(_, done)| *done).count();
        format!("{done} of {} steps done", self.steps.len())
    }

    /// The plan at the end of the thread: whole while its card waits, its steps with their state once approved, and what
    /// to do with one whose time ran out, while its run is the thread's last. Nothing for one sent back, which its note says.
    pub fn rows(&self, waits: bool, last_run: Option<&str>) -> Vec<Row> {
        let row = |kind, text: String| Row { kind, text };
        let heading = |what: &str| row(RowKind::Note, format!("Plan: {}{what}", self.title));
        let steps = |tracked: bool| {
            self.steps.iter().enumerate().map(move |(at, (step, done))| {
                let mark = match (tracked, done) {
                    (false, _) => String::new(),
                    (true, true) => "[x] ".to_string(),
                    (true, false) => "[ ] ".to_string(),
                };
                let kind = if tracked && *done {
                    RowKind::Done
                } else {
                    RowKind::Assistant
                };
                row(kind, format!("{mark}{}. {step}", at + 1))
            })
        };
        let recent = last_run == Some(self.run_id.as_str());
        match self.status.as_str() {
            "approved" => std::iter::once(heading(&format!(" · {}", self.progress())))
                .chain(steps(true))
                .collect(),
            "done" if recent => vec![row(RowKind::Done, format!("✓ Plan completed: {}", self.title))],
            "expired" if recent && !waits => vec![heading(
                " · its time ran out and nothing was changed. Say \"go on with the plan\" to get it again.",
            )],
            _ if waits => {
                // what the plan's text says already is not said twice
                let said = |part: &str| self.text.contains(part);
                let mut rows = vec![heading("")];
                if !said(&self.summary) {
                    rows.push(row(RowKind::Assistant, self.summary.clone()));
                }
                if !self.text.is_empty() {
                    rows.push(row(RowKind::Assistant, self.text.clone()));
                }
                if !self.steps.iter().all(|(step, _)| said(step)) {
                    rows.extend(steps(false));
                }
                rows
            }
            _ => Vec::new(),
        }
    }
}

/// What a plan's approval has more than another's: the modes it may be approved with, and the plan's own place.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlanCard {
    pub artifact_id: String,
    pub steps: usize,
    pub file: String,
    /// `manual`, and `auto` where the server offers it.
    pub next: Vec<String>,
}

impl PlanCard {
    pub fn of(card: &Value) -> Option<Self> {
        let plan = card.get("plan").filter(|plan| plan.is_object())?;
        Some(Self {
            artifact_id: text(plan, "artifactId"),
            steps: list(plan, "steps").count(),
            file: text(plan, "file"),
            next: list(plan, "next")
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
        })
    }

    pub fn count(&self) -> String {
        format!("{} step{}", self.steps, if self.steps == 1 { "" } else { "s" })
    }

    /// The card's lines under its heading.
    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "{}; the whole plan is above (Tab to it, then Up)",
            self.count()
        )];
        if !self.file.is_empty() {
            lines.push(format!("File: {}", self.file));
        }
        lines
    }
}

/// The choices of a plan's review; only Enter on one decides.
pub const APPROVE_EACH: &str = "Approve, ask for each change";
pub const APPROVE_STEPS: &str = "Approve, show me each step";
pub const APPROVE_AUTO: &str = "Approve, auto-approve";
pub const KEEP_PLANNING: &str = "Keep planning";

pub fn choices(for_assist: bool, auto: bool) -> &'static [&'static str] {
    match (for_assist, auto) {
        (true, false) => &[APPROVE_STEPS, KEEP_PLANNING],
        (true, true) => &[APPROVE_STEPS, APPROVE_AUTO, KEEP_PLANNING],
        (false, false) => &[APPROVE_EACH, KEEP_PLANNING],
        (false, true) => &[APPROVE_EACH, APPROVE_AUTO, KEEP_PLANNING],
    }
}

/// The mode a choice approves the plan with.
pub fn approves_with(choice: &str) -> Option<&'static str> {
    match choice {
        APPROVE_EACH | APPROVE_STEPS => Some(MANUAL),
        APPROVE_AUTO => Some(AUTO),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_command_is_known_by_its_name_and_any_other_text_is_a_message() {
        assert_eq!(Command::of(" /plan "), Some(Command::Plan(String::new())));
        assert_eq!(
            Command::of("/plan close  July\nand August"),
            Some(Command::Plan("close  July\nand August".into()))
        );
        assert_eq!(Command::of("/mode Plan"), Some(Command::Mode("plan".into())));
        for message in ["/apps/Orders", "/planning", "say /plan", "/"] {
            assert_eq!(Command::of(message), None, "{message}");
        }
    }

    #[test]
    fn an_event_keeps_the_text_of_its_plan_and_takes_none_of_anothers() {
        let first = Plan::over(
            None,
            &json!({"artifactId": "1", "title": "A", "text": "All of it", "steps": ["x"]}),
            "r1",
        );
        let done =
            json!({"artifactId": "1", "title": "A", "status": "approved", "steps": [{"text": "x", "done": true}]});
        let after = Plan::over(Some(&first), &done, "r2");
        assert_eq!((after.text.as_str(), after.steps[0].1), ("All of it", true));
        let other = Plan::over(
            Some(&first),
            &json!({"artifactId": "2", "title": "B", "steps": []}),
            "r2",
        );
        assert_eq!(other.text, "");
    }
}
