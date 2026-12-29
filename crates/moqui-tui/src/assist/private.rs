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

//! A private conversation (docs/ai/Assist.md "Private conversations"), as `moqui.assist.privacy` in the drawer: what the
//! server says of one, and the words for it.

use serde_json::Value;

use super::state::text;

/// What the server says of a conversation, or of one to come with an agent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Private {
    pub on: bool,
    /// Its user can choose.
    pub offered: bool,
    /// The days it is kept after its last message; 0 when it is kept.
    pub days: i64,
    /// When it goes, in milliseconds.
    pub delete_after: Option<i64>,
    /// With no local model: the model elsewhere, its endpoint, and what a first message says its user was told of.
    pub goes_to: Option<(String, String, String)>,
    /// What stays from before it was private: the user's memories from it, and the lessons an administrator approved.
    pub keeps: (i64, i64),
}

impl Private {
    pub fn of(value: &Value) -> Self {
        let flag = |name: &str| value.get(name).and_then(Value::as_bool);
        let goes_to = value.get("goesTo").filter(|to| to.is_object());
        let kept = |name: &str| value["keeps"][name].as_i64().unwrap_or(0);
        Self {
            on: flag("on").unwrap_or(false),
            offered: flag("offered").unwrap_or(true),
            days: value.get("days").and_then(Value::as_i64).unwrap_or(0),
            delete_after: value.get("deleteAfter").and_then(Value::as_i64),
            goes_to: goes_to.map(|to| (text(to, "model"), text(to, "endpoint"), text(to, "told"))),
            keeps: (kept("memories"), kept("lessons")),
        }
    }

    /// The menu's entry that makes it private or takes that back, short as a menu cuts it.
    pub fn choice(&self) -> String {
        match (self.on, self.days) {
            (true, _) => "Take private back".to_string(),
            (false, days) if days > 0 => format!("Make private: kept {days} days, not analyzed"),
            (false, _) => "Make private: not analyzed".to_string(),
        }
    }

    /// What was chosen, on the message line: where its words go comes first, as a line is cut at its end.
    pub fn says(&self) -> String {
        if !self.on {
            return "No longer private. What was said here stays with local models, unless it went elsewhere."
                .to_string();
        }
        let place = match &self.goes_to {
            Some((model, endpoint, _)) => format!("goes to {model} at {endpoint}, not on this server"),
            None => "goes to models on this server only".to_string(),
        };
        let deleted = match (self.delete_day(), self.days) {
            (Some(day), _) => format!("deleted {day}"),
            (None, days) if days > 0 => format!("deleted {days} days after its last message"),
            _ => "kept by this server".to_string(),
        };
        let kept = match self.keeps {
            (0, 0) => String::new(),
            (memories, 0) => format!(" Memories from it stay until you forget them: {memories}."),
            (0, lessons) => format!(" Approved lessons from it stay: {lessons}."),
            (memories, lessons) => {
                format!(" Memories from it stay until you forget them: {memories}; approved lessons: {lessons}.")
            }
        };
        format!(
            "Private: {place}; {deleted}.{kept} Calls to other systems ask you first; an administrator opens it only for a \
             reason you are told."
        )
    }

    fn delete_day(&self) -> Option<String> {
        let at = jiff::Timestamp::from_millisecond(self.delete_after?).ok()?;
        let day = at.to_zoned_datetime(jiff::tz::TimeZone::system()).date();
        Some(day.to_string())
    }
}
