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

//! The settings a catalog model offers an administrator (plans/archive/Qwen4-Local.md §6, "Setting up a local model"): its
//! entry's `settings_offered`, each a name its script reads from its `conf`, a type with its range or choices, and what
//! it does. The Built-in page shows a field for each and checks a value against it before it goes on the model's
//! `LlmLocalModel` row (`settingsJson`), where the script reads it at the model's next load. Reference:
//! docs/ai/Built-In-Models.md, "The catalog" and "The Built-in page".
//!
//! ```json
//! "settings_offered": [
//!   {"name": "contexts", "type": "integer", "min": 1, "max": 16,
//!    "unset": "as many as the GPUs hold beside the weights", "description": "Conversations held on the GPUs at once."},
//!   {"name": "kv_cache", "type": "choice", "choices": ["auto", "f32", "f16", "fp8"], "description": "…"}
//! ]
//! ```

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A setting's type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SettingKind {
    /// A whole number, within `min` and `max` when given.
    Integer,
    /// A number, within `min` and `max` when given.
    Number,
    /// One of `choices`.
    Choice,
    /// `true` or `false`.
    Boolean,
}

/// A setting a catalog model offers: its name in the script's `conf`, its type and bounds, and what it does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OfferedSetting {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: SettingKind,
    /// How the page names it; the name when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    /// A bound of this machine's that holds besides `max`: `cpus`, its logical CPUs (a thread count).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_of: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
    /// What the model does with no value (and none in the entry's `settings`): `as many as the GPUs hold`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unset: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

impl OfferedSetting {
    /// The setting as written checked: a name the script may read, bounds for a number only and in order, choices for
    /// a choice only and at least one.
    pub(crate) fn check(&self) -> Result<(), String> {
        let name = &self.name;
        let named = !name.is_empty() && name.len() <= 64 && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !named {
            return Err(format!("setting '{name}': letters, digits and '_' only, at most 64"));
        }
        let number = matches!(self.kind, SettingKind::Integer | SettingKind::Number);
        if !number && (self.min.is_some() || self.max.is_some() || self.max_of.is_some()) {
            return Err(format!("setting '{name}': min, max and max_of are for a number"));
        }
        if let Some(of) = self.max_of.as_deref().filter(|of| *of != "cpus") {
            return Err(format!("setting '{name}': max_of '{of}': cpus"));
        }
        if let (Some(min), Some(max)) = (self.min, self.max) {
            if min > max {
                return Err(format!("setting '{name}': min {min} is more than max {max}"));
            }
        }
        match (self.kind, self.choices.is_empty()) {
            (SettingKind::Choice, true) => Err(format!("setting '{name}': a choice needs its choices")),
            (SettingKind::Choice, false) => Ok(()),
            (_, false) => Err(format!("setting '{name}': choices are for a choice")),
            (_, true) => Ok(()),
        }
    }

    /// Its most: `max`, held to this machine's bound where `max_of` names one.
    pub fn max_here(&self) -> Option<f64> {
        let machine = match self.max_of.as_deref() {
            Some("cpus") => std::thread::available_parallelism().map_or(Some(1.0), |n| Some(n.get() as f64)),
            _ => None,
        };
        match (self.max, machine) {
            (Some(max), Some(machine)) => Some(max.min(machine)),
            (max, machine) => max.or(machine),
        }
    }

    /// How the page names it.
    pub fn title(&self) -> &str {
        self.title.as_deref().unwrap_or(&self.name)
    }

    /// What it takes, for the page's form: `1 to 16`, `auto, f32, f16 or fp8`, `true or false`, held to this
    /// machine's bound where `max_of` names one.
    pub fn allowed_text(&self) -> String {
        self.allowed_text_to(self.max_here())
    }

    /// What it takes with `max` its most.
    fn allowed_text_to(&self, max: Option<f64>) -> String {
        match self.kind {
            SettingKind::Boolean => "true or false".to_string(),
            SettingKind::Choice => match self.choices.split_last() {
                Some((last, [])) => last.clone(),
                Some((last, rest)) => format!("{} or {last}", rest.join(", ")),
                None => String::new(),
            },
            SettingKind::Integer | SettingKind::Number => {
                let whole = if self.kind == SettingKind::Integer {
                    "a whole number"
                } else {
                    "a number"
                };
                match (self.min, max) {
                    (Some(min), Some(max)) => format!("{} to {}", number_text(min), number_text(max)),
                    (Some(min), None) => format!("{whole} from {}", number_text(min)),
                    (None, Some(max)) => format!("{whole} up to {}", number_text(max)),
                    (None, None) => whole.to_string(),
                }
            }
        }
    }

    /// `value` as this setting takes it, or why not: a number of its type within its bounds (a whole number for an
    /// integer), one of its choices, a boolean. Its `max_of` (this machine's) is not applied: a catalog's entry or a row
    /// written on another machine stays good here, and a script holds the value to the machine at its load; a form's
    /// value is held to it ([`Self::read`]).
    pub fn check_value(&self, value: &Value) -> Result<(), String> {
        self.check_to(value, self.max)
    }

    /// [`Self::check_value`] with `max` its most.
    fn check_to(&self, value: &Value, max: Option<f64>) -> Result<(), String> {
        let name = &self.name;
        let refused = |what: &str| Err(format!("{name} {value} is not {what}"));
        match self.kind {
            SettingKind::Boolean => match value {
                Value::Bool(_) => Ok(()),
                _ => refused("true or false"),
            },
            SettingKind::Choice => match value.as_str() {
                Some(choice) if self.choices.iter().any(|c| c == choice) => Ok(()),
                _ => refused(&format!("one of {}", self.allowed_text_to(max))),
            },
            SettingKind::Integer | SettingKind::Number => {
                let Some(number) = value.as_f64().filter(|n| n.is_finite()) else {
                    return refused("a number");
                };
                let integer = self.kind == SettingKind::Integer;
                let within = self.min.is_none_or(|min| number >= min) && max.is_none_or(|max| number <= max);
                if (integer && number.fract() != 0.0) || !within {
                    return refused(&self.allowed_text_to(max));
                }
                Ok(())
            }
        }
    }

    /// A value as a form gives it, read as this setting's type: `None` for an empty one (the setting cleared), else
    /// the JSON value checked ([`Self::check_value`]), within this machine's bound too (`max_of`).
    pub fn read(&self, text: &str) -> Result<Option<Value>, String> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(None);
        }
        let value = match self.kind {
            SettingKind::Choice => Value::String(text.to_string()),
            SettingKind::Boolean => match text.to_ascii_lowercase().as_str() {
                "true" | "yes" | "y" => Value::Bool(true),
                "false" | "no" | "n" => Value::Bool(false),
                _ => Value::String(text.to_string()),
            },
            // a whole number however written (`2.0`, `2e0`) is kept as one, which a script or the engine reads as such
            SettingKind::Integer => match text.parse::<i64>() {
                Ok(n) => Value::from(n),
                Err(_) => match text.parse::<f64>() {
                    Ok(n) if n.is_finite() && n.fract() == 0.0 && n.abs() < 9.0e15 => Value::from(n as i64),
                    Ok(n) => {
                        serde_json::Number::from_f64(n).map_or_else(|| Value::String(text.to_string()), Value::Number)
                    }
                    Err(_) => Value::String(text.to_string()),
                },
            },
            SettingKind::Number => text
                .parse::<f64>()
                .ok()
                .and_then(serde_json::Number::from_f64)
                .map_or_else(|| Value::String(text.to_string()), Value::Number),
        };
        self.check_to(&value, self.max_here()).map(|()| Some(value))
    }
}

/// A bound as the page writes it: `8`, `0.95`.
fn number_text(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

/// The problems of `settings` (a model's settings, a JSON object) against what is offered: each offered setting it
/// gives checked ([`OfferedSetting::check_value`]); a setting not offered is the script's own business and passes.
pub fn check_settings(offered: &[OfferedSetting], settings: &serde_json::Map<String, Value>) -> Vec<String> {
    offered
        .iter()
        .filter_map(|setting| {
            let value = settings.get(&setting.name).filter(|value| !value.is_null())?;
            setting.check_value(value).err()
        })
        .collect()
}

/// The offered settings checked as a list: each one ([`OfferedSetting::check`]), no name twice, and the entry's own
/// value of each (its `settings`) allowed by it.
pub(crate) fn check_offered(offered: &[OfferedSetting], settings: &Value) -> Result<(), String> {
    let mut seen = std::collections::BTreeSet::new();
    for setting in offered {
        setting.check()?;
        if !seen.insert(setting.name.as_str()) {
            return Err(format!("setting '{}' is offered twice", setting.name));
        }
    }
    if let Some(own) = settings.as_object() {
        if let Some(problem) = check_settings(offered, own).into_iter().next() {
            return Err(format!("its own settings: {problem}"));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "offered_tests.rs"]
mod tests;
