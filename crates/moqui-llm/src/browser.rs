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

//! The presenter's browser (plans/archive/Assist-Presenter.md §2.7, D26): the commands of the `browser` tool and the
//! [`BrowserSessions`] provider the host installs, which sends them to the worker that runs the presenter session's
//! Chromium. The tool knows a run, not a session: the provider finds the live presenter session whose request that run
//! is. A command is parsed by hand from JSON, never through a tagged enum, since the workspace's `serde_json` has
//! `arbitrary_precision` (a number inside a tagged enum fails to parse).

use std::sync::Arc;

use moqui_lib::sync::InstallSlot;
use serde_json::{json, Map, Value};

/// The kinds of act on an element.
pub const ACT_KINDS: [&str; 6] = ["click", "type", "select", "check", "scroll", "press"];

/// The size presets of plans/archive/Assist-Presenter.md §2.5: name, CSS width, height, device scale.
pub const SIZE_PRESETS: [(&str, u32, u32, u32); 12] = [
    ("390", 844, 390, 1),
    ("390-tall", 390, 844, 1),
    ("1024", 1024, 768, 1),
    ("1024-tall", 768, 1024, 1),
    ("1440", 1440, 900, 1),
    ("1440-tall", 900, 1440, 1),
    ("1920", 1920, 1080, 1),
    ("1920-tall", 1080, 1920, 2),
    ("2560", 2560, 1080, 1),
    ("3840", 3840, 1080, 1),
    ("phone", 390, 844, 1),
    ("tablet", 1024, 768, 1),
];

/// Most CSS pixels on a side of a custom size.
pub const MAX_SIDE: u32 = 3840;

/// A size in CSS pixels with its device scale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BrowserSize {
    pub width: u32,
    pub height: u32,
    pub scale: u32,
}

impl BrowserSize {
    /// The preset named `name` ([`SIZE_PRESETS`]), or `WxH` / `WxHx2` within [`MAX_SIDE`].
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        let name = name.trim();
        if let Some(&(_, width, height, scale)) = SIZE_PRESETS.iter().find(|(preset, ..)| *preset == name) {
            return Some(Self { width, height, scale });
        }
        let parts: Vec<u32> = name
            .split('x')
            .map(|part| part.trim().parse().ok())
            .collect::<Option<_>>()?;
        let (width, height, scale) = match parts.as_slice() {
            [width, height] => (*width, *height, 1),
            [width, height, scale] => (*width, *height, *scale),
            _ => return None,
        };
        let fits = |side: u32| (200..=MAX_SIDE).contains(&side);
        (fits(width) && fits(height) && (1..=2).contains(&scale)).then_some(Self { width, height, scale })
    }

    #[must_use]
    pub fn to_json(&self) -> Value {
        json!({ "width": self.width, "height": self.height, "scale": self.scale })
    }

    /// From `{width, height, scale}`.
    #[must_use]
    pub fn from_json(value: &Value) -> Option<Self> {
        let side = |name: &str| {
            value
                .get(name)
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
        };
        Self::parse(&format!(
            "{}x{}x{}",
            side("width")?,
            side("height")?,
            side("scale").unwrap_or(1)
        ))
    }
}

impl Default for BrowserSize {
    fn default() -> Self {
        Self {
            width: 1440,
            height: 900,
            scale: 1,
        }
    }
}

/// One command of the `browser` tool, as the worker takes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BrowserCommand {
    /// Go to a URL or an internal screen path.
    Open {
        url: String,
    },
    /// The page as text with element refs; `max_chars` cuts it.
    Read {
        max_chars: Option<u32>,
    },
    /// An act on a ref of the last read: `kind` one of [`ACT_KINDS`]; `value` the text typed, the option chosen, the
    /// key pressed, `up`/`down` for a scroll, `true`/`false` for a check.
    Act {
        reference: String,
        kind: String,
        value: Option<String>,
    },
    /// A pointer, an outline and a short label on a ref, for the viewers; no act.
    Point {
        reference: String,
        label: Option<String>,
    },
    Back,
    Forward,
    /// Find text and scroll to it.
    Find {
        text: String,
    },
    Size {
        size: BrowserSize,
    },
    /// A picture of the visible part, of the element of a ref, or of the whole page up to a bound (`full`), its long side
    /// at most `side` pixels.
    Screenshot {
        reference: Option<String>,
        full: bool,
        side: u32,
    },
}

impl BrowserCommand {
    /// The command of the tool's arguments: `{action, url, ref, kind, value, label, text, size, max_chars}`.
    ///
    /// # Errors
    ///
    /// Why the arguments are not a command, said to the model.
    pub fn parse(args: &Value) -> Result<Self, String> {
        let text = |name: &str| {
            args.get(name)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        };
        let needed = |name: &str| {
            text(name)
                .map(str::to_string)
                .ok_or_else(|| format!("{name} is required"))
        };
        let action = text("action").ok_or("action is required")?;
        Ok(match action {
            "open" => Self::Open { url: needed("url")? },
            "read" => Self::Read {
                max_chars: args
                    .get("max_chars")
                    .and_then(Value::as_u64)
                    .and_then(|n| u32::try_from(n).ok()),
            },
            "act" => {
                let kind = needed("kind")?;
                if !ACT_KINDS.contains(&kind.as_str()) {
                    return Err(format!("kind must be one of {}", ACT_KINDS.join(", ")));
                }
                let value = match args.get("value") {
                    Some(Value::String(value)) => Some(value.clone()),
                    Some(Value::Bool(value)) => Some(value.to_string()),
                    Some(Value::Number(value)) => Some(value.to_string()),
                    _ => None,
                };
                if matches!(kind.as_str(), "type" | "select" | "press") && value.is_none() {
                    return Err(format!("value is required to {kind}"));
                }
                Self::Act {
                    reference: needed("ref")?,
                    kind,
                    value,
                }
            }
            "point" => Self::Point {
                reference: needed("ref")?,
                label: text("label").map(str::to_string),
            },
            "back" => Self::Back,
            "forward" => Self::Forward,
            "find" => Self::Find { text: needed("text")? },
            "size" => {
                let name = needed("size")?;
                Self::Size {
                    size: BrowserSize::parse(&name)
                        .ok_or_else(|| format!("size {name} is not a preset or WIDTHxHEIGHT[x2] up to {MAX_SIDE}"))?,
                }
            }
            "screenshot" => Self::Screenshot {
                reference: text("ref").map(str::to_string),
                full: args.get("full").and_then(Value::as_bool).unwrap_or(false),
                side: crate::images::side_of(
                    args.get("side")
                        .and_then(Value::as_u64)
                        .and_then(|side| u32::try_from(side).ok()),
                ),
            },
            other => return Err(format!("unknown action {other}")),
        })
    }

    /// The command as the worker protocol carries it.
    #[must_use]
    pub fn to_json(&self) -> Value {
        let mut out = Map::new();
        let mut put = |name: &str, value: Value| {
            out.insert(name.to_string(), value);
        };
        match self {
            Self::Open { url } => {
                put("action", json!("open"));
                put("url", json!(url));
            }
            Self::Read { max_chars } => {
                put("action", json!("read"));
                if let Some(max) = max_chars {
                    put("max_chars", json!(max));
                }
            }
            Self::Act { reference, kind, value } => {
                put("action", json!("act"));
                put("ref", json!(reference));
                put("kind", json!(kind));
                if let Some(value) = value {
                    put("value", json!(value));
                }
            }
            Self::Point { reference, label } => {
                put("action", json!("point"));
                put("ref", json!(reference));
                if let Some(label) = label {
                    put("label", json!(label));
                }
            }
            Self::Back => put("action", json!("back")),
            Self::Forward => put("action", json!("forward")),
            Self::Find { text } => {
                put("action", json!("find"));
                put("text", json!(text));
            }
            Self::Size { size } => {
                put("action", json!("size"));
                put("size", json!(format!("{}x{}x{}", size.width, size.height, size.scale)));
            }
            Self::Screenshot { reference, full, side } => {
                put("action", json!("screenshot"));
                if let Some(reference) = reference {
                    put("ref", json!(reference));
                }
                put("full", json!(full));
                put("side", json!(side));
            }
        }
        Value::Object(out)
    }

    /// The action's name, for the act log and the typing status.
    #[must_use]
    pub fn action(&self) -> &'static str {
        match self {
            Self::Open { .. } => "open",
            Self::Read { .. } => "read",
            Self::Act { .. } => "act",
            Self::Point { .. } => "point",
            Self::Back => "back",
            Self::Forward => "forward",
            Self::Find { .. } => "find",
            Self::Size { .. } => "size",
            Self::Screenshot { .. } => "screenshot",
        }
    }

    /// An open, an act, a find and a move change what viewers see; a read, a point and a picture do not.
    #[must_use]
    pub fn moves(&self) -> bool {
        !matches!(self, Self::Read { .. } | Self::Point { .. } | Self::Screenshot { .. })
    }
}

/// What the worker answered.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BrowserAnswer {
    /// The page as text after the command (a read's tree, or a short line for the others).
    pub text: String,
    pub url: String,
    pub title: String,
    /// The page is one of the server's own origins.
    pub internal: bool,
    /// The picture of a `screenshot`, a PNG.
    pub picture: Option<Vec<u8>>,
}

/// Why a command did not run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BrowserError {
    /// The run is not a request of a live presenter session.
    NoSession,
    /// The session is paused; nothing acts until a host resumes it.
    Paused,
    /// The command was refused (a password field, a ref not from the last read, the network policy, a size the host
    /// did not allow); the reason is said to the model.
    Refused(String),
    /// The worker failed or went away.
    Failed(String),
}

impl std::fmt::Display for BrowserError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoSession => f.write_str("this run is not a request of a live presenter session"),
            Self::Paused => f.write_str("the presenter is paused; a host resumes it"),
            Self::Refused(why) => write!(f, "refused: {why}"),
            Self::Failed(why) => write!(f, "the browser failed: {why}"),
        }
    }
}

/// The presenter sessions of this process (the host's `presenter` module).
pub trait BrowserSessions: Send + Sync {
    /// Run `command` in the presenter session whose request is the run `run_id`, started by `user_id`. Blocks until
    /// the worker answers.
    ///
    /// # Errors
    ///
    /// [`BrowserError`] when there is no such session, it is paused, the command is refused, or the worker fails.
    fn command(&self, run_id: &str, user_id: &str, command: &BrowserCommand) -> Result<BrowserAnswer, BrowserError>;

    /// The origin the sessions' browsers open this server at (`https://localhost:8443`): an address on it is one of this
    /// server's own pages, checked as a screen path is.
    fn server_origin(&self) -> String;
}

static SESSIONS: InstallSlot<dyn BrowserSessions> = InstallSlot::new();

/// Use `sessions` for the `browser` tool in this process.
pub fn install_browser_sessions(sessions: Arc<dyn BrowserSessions>) {
    SESSIONS.install(sessions);
}

/// Remove the installed provider.
pub fn clear_browser_sessions() {
    SESSIONS.clear();
}

/// The installed provider.
pub fn sessions() -> Option<Arc<dyn BrowserSessions>> {
    SESSIONS.get()
}

#[cfg(test)]
#[path = "browser_tests.rs"]
mod tests;
