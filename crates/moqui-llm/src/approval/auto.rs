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
//! Auto-approve ([`super::mode::Mode::Auto`], docs/ai/Assist.md): what is done with each write in place of asking the
//! user. First the rules here, in code and before any model: the agent's policy and the user's authority hold as in
//! every mode, some acts always ask, and all the rest is judged by a classifier ([`judge`]), which approves, asks or
//! denies. Nothing is approved by being unknown: a tool with no line in [`ACTS`] is judged.
//!
//! It is a convenience, not a security boundary (docs/security/Attack-Surface-AI.md). What is always asked for is a
//! list kept in one place, this file: the tools and their acts ([`ACTS`]), the files that decide security ([`FILES`],
//! [`DATA`]), and the plain forms of a command line that do the same ([`line`]). A command line can hide what it does, so
//! those are only the plain forms, and the classifier has the same list as its own rule to answer ask.

use serde_json::Value as Json;

use super::{ApprovalRequest, TargetKind};

pub(crate) mod denied;
pub mod judge;
pub(crate) mod line;
pub mod passed;
pub mod shown;

#[cfg(test)]
mod tests;

/// What is done with an act before any model is asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    /// The user decides, whatever the classifier would say: why, for the card.
    Ask(String),
    /// It needs no judging: why, for the record.
    Free(&'static str),
    /// The classifier decides.
    Judge,
}

/// What a line of [`ACTS`] says.
enum Do {
    Ask(&'static str),
    Judge,
}

/// The tools' acts, the first line that fits: the tool, the `action` of its arguments (`*` is any) and what is done. A
/// tool with no line is judged, and so is each act with one that says so, once nothing below asks for it.
const ACTS: &[(&str, &str, Do)] = &[
    (
        "terminal",
        "open",
        Do::Ask("it opens a shell, which your own page does when you approve it"),
    ),
    ("terminal", "end", Do::Ask("it ends a session and the program in it")),
    ("terminal", "*", Do::Judge),
    ("hosting", "*", Do::Ask("other people see it on the group server")),
    ("vcs", "push", Do::Ask("other people get what is pushed")),
    ("vcs", "publish", Do::Ask("other people get what is pushed")),
    ("vcs", "commit", Do::Judge),
    ("propose_edit", "*", Do::Judge),
    ("try_service", "*", Do::Judge),
    ("run_tool", "*", Do::Judge),
    ("screen", "*", Do::Judge),
    ("write_ui", "*", Do::Judge),
    ("present", "*", Do::Ask("the people in the call see it")),
    ("present_plan", "*", Do::Ask("a plan is yours to approve")),
    ("remember", "*", Do::Ask("only you say what is remembered")),
    ("save_skill", "*", Do::Ask("only you say which skills are kept")),
    ("set_field", "*", Do::Ask("a value the AI wrote is saved only by you")),
];

/// The files that decide security or run in CI: the ends of their paths, the folders on the way, and what they are.
/// Compared in lower case with a `/` before the path.
const FILES: &[(&[&str], &[&str], &str)] = &[
    (&["conf.xml"], &["/conf/"], "the server's configuration"),
    (
        &[".env", ".pem", ".key", "/id_rsa", "/id_ed25519"],
        &["/.env", "/.ssh/", "/.git/"],
        "keys or the environment",
    ),
    (
        &[],
        &["/prompt/", "/moqui-llm/src/approval/"],
        "an agent's instructions or its approvals",
    ),
    (&["/authors.md"], &[], "the contributor agreement"),
    (
        &["/ci.xml", "/.gitlab-ci.yml", "/jenkinsfile", "/.woodpecker.yml"],
        &[
            "/.github/",
            "/.gitlab/",
            "/.gitea/",
            "/.forgejo/",
            "/.circleci/",
            "/.woodpecker/",
        ],
        "what CI runs",
    ),
];

/// The entities whose rows decide security, by a part of their name in lower case: permissions and artifact groups, agent
/// definitions, tool policies and approval settings, and the models and keys of both.
const DATA: &[&str] = &[
    "moqui.security.",
    "moqui.agent.",
    "moqui.llm.",
    "artifactgroup",
    "artifactauthz",
    "artifacttarpit",
    "userpermission",
    "usergroup",
    "useraccount",
    "agentdefinition",
    "agenttoolpolic",
    "agenttoolexposure",
    "agentremote",
    "agenttrigger",
    "llmendpoint",
    "llmmodel",
    "llmfeaturebinding",
    "llmapiclient",
    "llmquota",
];

/// The services and screens that decide it, beside those of [`DATA`], by a part of their name or path in lower case.
const SERVICES: &[&str] = &[
    ".userservices.",
    ".agentadminservices.",
    ".securityservices.",
    ".mcpoauthservices.",
    "#conf",
    "#settings",
    "/system/security",
    "/system/llm",
    "/system/conf",
    "/system/settings",
    "/system/access",
    "/system/vaults",
];

/// The verbs of a service that removes many rows by itself.
const BULK_VERBS: &[&str] = &["purge", "clean", "truncate", "wipe", "drop", "archive"];

/// The keys that only move in what is on the screen: no line is run and nothing is typed.
const MOVES: &[&str] = &[
    "up", "down", "left", "right", "home", "end", "pageup", "pagedown", "pgup", "pgdn", "esc", "escape", "tab", "btab",
    "s-tab",
];

/// What is done with `request` of `tool` (the tool itself, not `run_tool`): `typed` is what the terminal's line had
/// before this act, for one that types.
pub fn act_of(tool: &str, request: &ApprovalRequest, typed: &str) -> Act {
    let action = request.args["action"].as_str().unwrap_or_default();
    if let Some(why) = request.asks.clone().filter(|why| !why.is_empty()) {
        return Act::Ask(why);
    }
    if request.always_asks {
        return Act::Ask("it deletes files".to_string());
    }
    if request.target_kind == TargetKind::Plan {
        return Act::Ask("a plan is yours to approve".to_string());
    }
    let row = ACTS
        .iter()
        .find(|(name, act, _)| *name == tool && (*act == "*" || *act == action));
    if let Some((_, _, Do::Ask(why))) = row {
        return Act::Ask((*why).to_string());
    }
    let found = match (tool, request.target_kind) {
        ("terminal", _) => {
            if moves_only(&request.args) {
                return Act::Free("these keys run nothing");
            }
            let text = request.args["text"].as_str().unwrap_or_default();
            line::asks(&format!("{typed}{text}"))
        }
        (_, TargetKind::File) => files_ask(&request.args),
        (_, TargetKind::Service) => service_asks(&request.target_name, &request.args),
        (_, TargetKind::Screen) => decides(SERVICES, &request.target_name)
            .or_else(|| decides(SERVICES, request.args["url"].as_str().unwrap_or_default())),
        _ => None,
    };
    found.map_or(Act::Judge, Act::Ask)
}

/// Whether the arguments of a `send` only move on the screen ([`MOVES`]): no text, and at least one key.
pub fn moves_only(args: &Json) -> bool {
    let text = args["text"].as_str().unwrap_or_default();
    let keys: Vec<String> = args["keys"]
        .as_str()
        .unwrap_or_default()
        .split(',')
        .map(|key| key.trim().to_ascii_lowercase())
        .filter(|key| !key.is_empty())
        .collect();
    text.is_empty() && !keys.is_empty() && keys.iter().all(|key| MOVES.contains(&key.as_str()))
}

/// Why a change of the file `shown` (as a tool names it), whose texts before and after are `texts`, is the user's to
/// decide: the file decides security, or it is data with rows that do.
#[must_use]
pub fn file_asks(shown: &str, texts: &[&str]) -> Option<String> {
    if let Some(what) = security_file(shown) {
        return Some(format!("{shown} is {what}"));
    }
    let path = shown.to_ascii_lowercase();
    let data = |text: &str| path.contains("/data/") || text.contains("<entity-facade-xml");
    texts
        .iter()
        .any(|text| data(text) && decides(DATA, text).is_some())
        .then(|| format!("{shown} has rows that decide who may do what"))
}

/// What the file `path` is, when it is one of [`FILES`].
fn security_file(path: &str) -> Option<&'static str> {
    // `component://name/path`, `root:path` and a bare name alike have a `/` before the path
    let path = path.rsplit_once("://").map_or(path, |(_, rest)| rest);
    let path = format!("/{}", path.replace([':', '\\'], "/").to_ascii_lowercase());
    FILES
        .iter()
        .find(|(ends, has, _)| ends.iter().any(|end| path.ends_with(end)) || has.iter().any(|part| path.contains(part)))
        .map(|(_, _, what)| *what)
}

/// Why something named or written so is the user's: it holds one of `names`.
fn decides(names: &[&str], text: &str) -> Option<String> {
    let text = text.to_ascii_lowercase();
    names
        .iter()
        .any(|name| text.contains(name))
        .then(|| "it changes what decides who may do what".to_string())
}

/// A change set by its arguments alone, whatever its tool said of the files: each path, and each new text.
fn files_ask(args: &Json) -> Option<String> {
    args["files"].as_array().into_iter().flatten().find_map(|file| {
        if file["delete"] == true {
            return Some("it deletes files".to_string());
        }
        let text = file["text"].as_str().unwrap_or_default();
        file_asks(file["file"].as_str().unwrap_or_default(), &[text])
    })
}

/// A service call: one that decides security, or removes rows in bulk.
fn service_asks(name: &str, args: &Json) -> Option<String> {
    if let Some(why) = decides(DATA, name).or_else(|| decides(SERVICES, name)) {
        return Some(why);
    }
    let verb = match name.split_once('#') {
        Some((before, _)) => before.rsplit('.').next().unwrap_or(before),
        None => "",
    }
    .to_ascii_lowercase();
    let many = || {
        let pattern = |value: &Json| match value {
            Json::String(text) => text.contains(['*', '%']),
            Json::Array(_) | Json::Object(_) => true,
            _ => false,
        };
        args.as_object()
            .is_none_or(|args| args.is_empty() || args.values().any(pattern))
    };
    let bulk = BULK_VERBS.contains(&verb.as_str()) || (matches!(verb.as_str(), "delete" | "remove") && many());
    bulk.then(|| "it may delete many rows".to_string())
}
