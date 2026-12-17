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

//! The worker agents of a conversation in the pane (docs/ai/Assist.md "Workers", `tasks` of `GET conversation`): one at work,
//! or with an answer that waits for the user, is a card; a finished one is a line of the thread. The words are those of
//! the drawer's card (`WebrootAssistWorkers.js`).

use serde_json::Value;

use super::state::{list, number, text};

/// The choices for an answer that waits: what its manager gets of it, and its thread.
pub const CHOICES: &[&str] = &[SEND, EDIT, DONE, OPEN];
pub const SEND: &str = "Send it";
pub const EDIT: &str = "Edit and send";
pub const DONE: &str = "Say only that it is done";
pub const OPEN: &str = "Open";

/// A task a run of the conversation gave to a worker.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Task {
    pub task_id: String,
    pub manager_run: String,
    /// The call that gave it, whose line the card stands for.
    pub tool_call_id: String,
    pub run_id: String,
    pub conversation_id: String,
    pub title: String,
    pub working: bool,
    /// Its state in plain words.
    pub state: String,
    /// It waits for the user: with an approval or a question, or with its answer.
    pub asks: bool,
    /// Who it is, its time, tokens and model.
    pub meta: String,
    /// What it does now.
    pub line: String,
    /// What became of an answer that was the user's to send.
    pub sent: String,
    pub answer: Option<Answer>,
}

/// An answer that waits for the user.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Answer {
    pub task_id: String,
    pub text: String,
    /// The server's mark of what was shown.
    pub shown: String,
    /// The agent it would go to.
    pub manager: String,
    /// Where it would go and what goes with it, in sentences.
    pub says: Vec<String>,
    /// Where it would go is known; it is sent nowhere else.
    pub known: bool,
    /// What an edit begins from: the answer, or the text the user made of it before.
    pub draft: String,
}

impl Task {
    pub fn of(card: &Value) -> Self {
        let manager = text(card, "managerName");
        let agent = if manager.is_empty() { "the agent" } else { &manager };
        let working = text(card, "state") == "working";
        let answer = card.get("answer").filter(|answer| answer.is_object());
        let spend = list(card, "spend");
        let tokens: u64 = spend
            .map(|one| number(one, "inputTokens") + number(one, "outputTokens"))
            .sum();
        let model = text(&card["model"], "name");
        let fallback = if text(card, "fellBackFrom").is_empty() {
            ""
        } else {
            " (fallback)"
        };
        let meta = [
            text(card, "agentName"),
            Some(number(card, "seconds"))
                .filter(|seconds| *seconds > 0)
                .map(time)
                .unwrap_or_default(),
            if tokens > 0 {
                format!("{tokens} tokens")
            } else {
                String::new()
            },
            if model.is_empty() {
                model
            } else {
                format!("{model}{fallback}")
            },
        ];
        let meta: Vec<String> = meta.into_iter().filter(|part| !part.is_empty()).collect();
        let waits = !text(card, "waitsFor").is_empty();
        let state = match text(card, "state").as_str() {
            _ if answer.is_some() => "Waits for your decision".to_string(),
            "working" if waits => "Waits for you".to_string(),
            "working" => "Working".to_string(),
            "completed" => "Done".to_string(),
            "failed" => "Failed".to_string(),
            _ => match text(card, "cause").as_str() {
                "stopped" => "You stopped it".to_string(),
                "manager-ended" => format!("Stopped with {agent}"),
                _ => format!("Stopped by {agent}"),
            },
        };
        let sent = match (card["timedOut"] == true, text(card, "sentAs").as_str()) {
            (true, _) => format!("The time to decide ran out, so {agent} was told only that it is done"),
            (_, "send") => "You sent its answer".to_string(),
            (_, "edit") => "You sent your own text of its answer".to_string(),
            (_, "done") => "You said only that it is done".to_string(),
            // withheld, or the agent that asked for it ended before it had it
            _ if text(card, "delivery") == "withheld" => "Its answer was not sent on".to_string(),
            _ if text(card, "delivery") == "disposed" && text(card, "state") != "canceled" => {
                "Its answer was not sent on".to_string()
            }
            _ => String::new(),
        };
        Self {
            task_id: text(card, "taskId"),
            manager_run: text(card, "managerRunId"),
            tool_call_id: text(card, "toolCallId"),
            run_id: text(card, "runId"),
            conversation_id: text(card, "conversationId"),
            title: text(card, "title"),
            working,
            state,
            asks: answer.is_some() || (working && waits),
            meta: meta.join(" · "),
            line: text(card, "lastLine"),
            sent,
            answer: answer.map(|answer| Answer::of(answer, text(card, "taskId"), agent)),
        }
    }

    /// A card shows it; a finished one is a line.
    pub fn is_open(&self) -> bool {
        self.working || self.answer.is_some()
    }

    /// The line of a finished one.
    pub fn done_line(&self) -> String {
        let sent = if self.sent.is_empty() {
            String::new()
        } else {
            format!(" · {}", self.sent)
        };
        format!("  {} · {} · {}{sent}", self.title, self.state, self.meta)
    }
}

impl Answer {
    fn of(answer: &Value, task_id: String, manager: &str) -> Self {
        let to = &answer["to"];
        let (name, at) = (text(to, "name"), text(to, "at"));
        let model = if at.is_empty() {
            name.clone()
        } else {
            format!("{name}, at {at}")
        };
        let mut says = Vec::new();
        match number(answer, "hidden") {
            0 => {}
            1 => says.push("1 hidden character was taken out of it.".to_string()),
            count => says.push(format!("{count} hidden characters were taken out of it.")),
        }
        if answer["again"] == true {
            says.push(format!(
                "You sent it, and {manager} runs on another model now, so nothing was sent. Decide again."
            ));
        }
        says.push(if name.is_empty() {
            "Where it would go could not be read now.".to_string()
        } else if to["local"] == true {
            format!("{manager} runs on {model}, which is on this site now. This answer has not been sent there.")
        } else {
            format!("{manager} runs on {model}. This answer has not been sent there.")
        });
        if !name.is_empty() && to["local"] != true {
            let keeps = "What you send stays in this conversation, which from then on keeps to that provider and to models on this site.";
            says.push(keeps.to_string());
        }
        let files: Vec<String> = list(answer, "images").map(|image| text(image, "name")).collect();
        if !files.is_empty() {
            says.push(format!(
                "Pictures it names: {}. They go with the answer if you send it as it is, and not with your own text.",
                files.join(", ")
            ));
        }
        if let Some(until) = answer["until"].as_i64().and_then(day) {
            says.push(format!(
                "If you do not decide by {until}, {manager} is told only that it is done."
            ));
        }
        Self {
            task_id,
            text: text(answer, "text"),
            shown: text(answer, "shown"),
            manager: manager.to_string(),
            says,
            known: !name.is_empty(),
            draft: Some(text(answer, "yours"))
                .filter(|yours| !yours.is_empty())
                .unwrap_or_else(|| text(answer, "text")),
        }
    }

    /// The lines of its box: the answer whole, then where it would go.
    pub fn lines(&self) -> Vec<String> {
        let whole = if self.text.trim().is_empty() {
            "It left no text."
        } else {
            &self.text
        };
        let answer = whole.lines().map(str::to_string);
        answer.chain([String::new()]).chain(self.says.iter().cloned()).collect()
    }
}

/// A time of the server as this machine's day and minute.
fn day(millis: i64) -> Option<String> {
    let at = jiff::Timestamp::from_millisecond(millis).ok()?;
    let at = at.to_zoned_datetime(jiff::tz::TimeZone::system());
    Some(at.strftime("%Y-%m-%d %H:%M").to_string())
}

/// `42 s`, `2 min`, `1 h 5 min`.
fn time(seconds: u64) -> String {
    match seconds {
        0..60 => format!("{seconds} s"),
        60..3600 => format!("{} min", seconds / 60),
        _ => format!("{} h {} min", seconds / 3600, seconds % 3600 / 60),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_task_says_in_plain_words_how_it_stands_and_what_became_of_its_answer() {
        let of = |more: Value| {
            let mut card = json!({"taskId": "T1", "title": "Count", "managerName": "Dev Assist", "agentName": "Explore", "state": "completed", "seconds": 125,
                "spend": [{"inputTokens": 1000, "outputTokens": 200}], "model": {"name": "Qwen4"}, "fellBackFrom": "big"});
            card.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            Task::of(&card)
        };
        assert_eq!(
            of(json!({"sentAs": "done", "timedOut": true})).done_line(),
            "  Count · Done · Explore · 2 min · 1200 tokens · Qwen4 (fallback) · The time to decide ran out, so Dev Assist was told \
             only that it is done"
        );
        assert!(of(json!({"sentAs": "done"}))
            .done_line()
            .ends_with("You said only that it is done"));
        let asks = of(json!({"state": "working", "waitsFor": "question"}));
        assert_eq!(
            (asks.state.as_str(), asks.asks, asks.is_open()),
            ("Waits for you", true, true)
        );
        assert_eq!(
            of(json!({"state": "canceled", "cause": "stopped"})).state,
            "You stopped it"
        );
        assert_eq!(
            of(json!({"state": "canceled", "cause": "canceled"})).state,
            "Stopped by Dev Assist"
        );
        assert_eq!((time(59), time(3900)), ("59 s".to_string(), "1 h 5 min".to_string()));

        let to = json!({"name": "Sonnet", "at": "Anthropic (api.anthropic.com)", "local": false});
        let waits =
            of(json!({"answer": {"text": "Three\nof them", "shown": "x", "to": to, "images": [{"name": "F1.png"}]}}));
        assert!(waits.is_open() && waits.asks);
        let lines = waits.answer.unwrap().lines();
        assert_eq!(lines[..3], ["Three", "of them", ""]);
        assert!(
            lines[3].contains("Dev Assist runs on Sonnet, at Anthropic (api.anthropic.com)"),
            "{lines:?}"
        );
        assert!(
            lines[4].contains("keeps to that provider") && lines[5].contains("F1.png"),
            "{lines:?}"
        );
    }
}
