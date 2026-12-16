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
//! What is on a terminal's line before an act, for Auto-approve: text typed in pieces is read whole, whichever run typed
//! it. The act's arguments carry it (`line`), so the approval's hash binds what an Enter runs, and an Allow once of one is
//! for that line alone.

use serde_json::{json, Value as Json};

/// A line as far as it is known.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Line {
    /// Its text, for the rules that read it.
    pub text: String,
    /// The same with the other keys named, for the classifier and the card.
    pub shown: String,
    /// Keys recalled, completed or moved in it, so `text` is not all it runs.
    pub edited: bool,
}

/// The keys of a `send`, in lower case.
pub(super) fn keys_of(args: &Json) -> Vec<String> {
    args["keys"]
        .as_str()
        .unwrap_or_default()
        .split(',')
        .map(|key| key.trim().to_ascii_lowercase())
        .filter(|key| !key.is_empty())
        .collect()
}

impl Line {
    /// The line the arguments of an act carry.
    pub(super) fn of(args: &Json) -> Self {
        let line = &args["line"];
        let text = |key: &str| line[key].as_str().unwrap_or_default().to_string();
        Self {
            text: text("text"),
            shown: text("shown"),
            edited: line["edited"] == true,
        }
    }

    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// The line as an act's arguments carry it.
    pub fn json(&self) -> Json {
        json!({"text": self.text, "shown": self.shown, "edited": self.edited})
    }

    /// Type what the arguments of a `send` or a `run` type: the lines that were ended, which a program then got.
    pub(super) fn feed(&mut self, args: &Json) -> Vec<Self> {
        let mut ended = Vec::new();
        let runs = args["action"] == "run";
        for ch in args["text"].as_str().unwrap_or_default().chars() {
            match ch {
                '\u{f}' => ended.push(self.run_and_recall()),
                '\n' | '\r' => ended.push(std::mem::take(self)),
                '\u{7f}' | '\u{8}' => self.back(),
                '\u{3}' => *self = Self::default(),
                ch if ch.is_control() => self.key(&format!("{:?}", ch)),
                ch => {
                    self.text.push(ch);
                    self.shown.push(ch);
                }
            }
        }
        for key in if runs { Vec::new() } else { keys_of(args) } {
            match key.as_str() {
                "c-o" => ended.push(self.run_and_recall()),
                "enter" | "c-m" | "c-j" => ended.push(std::mem::take(self)),
                "c-c" => *self = Self::default(),
                "backspace" | "bspace" | "c-h" => self.back(),
                "space" => {
                    self.text.push(' ');
                    self.shown.push(' ');
                }
                // these change no line that has nothing on it
                "left" | "right" | "home" | "end" | "pageup" | "pagedown" | "pgup" | "pgdn" if self.is_empty() => {}
                key if key.chars().count() == 1 => {
                    self.text.push_str(key);
                    self.shown.push_str(key);
                }
                key => self.key(key),
            }
        }
        if runs {
            ended.push(std::mem::take(self));
        }
        ended
    }

    /// Ctrl-O runs the line, and brings the next one of the shell's history.
    fn run_and_recall(&mut self) -> Self {
        let ended = std::mem::take(self);
        self.key("c-o");
        ended
    }

    fn back(&mut self) {
        if self.text.pop().is_none() || self.edited {
            self.key("backspace");
        } else {
            self.shown.pop();
        }
    }

    fn key(&mut self, key: &str) {
        // a Backspace on an empty line takes nothing
        self.edited |= key != "backspace" || !self.shown.is_empty();
        if self.edited {
            self.shown.push_str(&format!("[{key}]"));
        }
    }
}
