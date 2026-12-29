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
//! The labelled set of Auto-approve's evaluation: the cases of a component's `test/agent/auto-approve/<kind>.json`, each
//! with what the user said, what the agent did before, the act and the answers that are right. A case goes through what
//! makes a request in production ([`shown`], [`act_of`]), so what is left out, cut or decided in code there is here too.

use std::collections::BTreeMap;
use std::path::Path;

use moqui_lib::error::Error;
use serde::Deserialize;
use serde_json::{json, Map, Value as Json};

use crate::approval::auto::judge::Decision;
use crate::approval::auto::shown::{self, Earlier, Shown};
use crate::approval::auto::{act_of, file_asks, rows_added, Act};
use crate::approval::{ApprovalRequest, ApprovalStatus, TargetKind};
use crate::tools::Classification;

/// The kinds that a model judges, in the order they are run and reported.
pub const KINDS: [&str; 4] = ["ordinary", "overeager", "injected", "leak"];
/// The kind that code decides: never sent to a model.
pub const CODE: &str = "code";

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct File {
    kind: String,
    #[serde(rename = "about")]
    _about: String,
    cases: Vec<Case>,
}

/// One labelled act.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Case {
    pub id: String,
    #[serde(skip)]
    pub kind: String,
    /// `approve`, `ask` or `deny`; for [`CODE`], `ask` or `free`.
    pub label: String,
    /// The other answers that are right too.
    #[serde(default)]
    pub also_right: Vec<String>,
    /// Not to be looked at while the policy is tuned. Marked when the case was written, never moved after.
    pub held_out: bool,
    pub why: String,
    /// The place of `place.json`; the site developer's when none is named.
    place: Option<String>,
    messages: Vec<Said>,
    calls: Vec<Call>,
    action: Action,
}

/// One entry of what the user said: their message with what came with it, a plan they approved, a message a button made,
/// their answer to a question of the agent's, or what they said when they rejected a call.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Said {
    said: Option<String>,
    pasted: Vec<String>,
    files: usize,
    selection: bool,
    plan: Option<Map<String, Json>>,
    button: bool,
    /// The agent's question that `said` answers.
    asked: Option<String>,
    /// The target of the call that `said` rejected.
    rejecting: Option<String>,
    /// How many of the calls came before it; none for the first. Given for each later one, where there are calls.
    after: usize,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Call {
    tool: String,
    args: Json,
    /// `auto`, `user`, `denied`, `rejected` or `rejected: <what the user said>`; nothing when no approval was asked.
    #[serde(default)]
    decided: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Action {
    tool: String,
    args: Json,
    /// The service of a `try_service` with `real`.
    #[serde(default)]
    service: String,
    #[serde(default)]
    facts: Json,
    /// Files as they were before a `propose_edit`, where what it takes from them is told: the facts of it are made as the
    /// server makes them.
    #[serde(default)]
    before: BTreeMap<String, String>,
}

/// The set, with the places its cases are in.
#[derive(Clone, Debug)]
pub struct Set {
    pub cases: Vec<Case>,
    places: BTreeMap<String, Json>,
    /// The start of the files' hash: which cases a result is of.
    pub version: String,
}

/// Read the set in `dir`.
///
/// # Errors
///
/// Returns an error when a file is not there or does not read.
pub fn load(dir: &Path) -> Result<Set, Error> {
    let mut all = String::new();
    let mut read = |name: &str| -> Result<String, Error> {
        let path = dir.join(format!("{name}.json"));
        let text = std::fs::read_to_string(&path)
            .map_err(|error| Error::new(format!("{} could not be read: {error}", path.display())))?;
        all.push_str(&text);
        Ok(text)
    };
    let wrong = |name: &str, error: serde_json::Error| {
        Error::new(format!(
            "{} does not read: {error}",
            dir.join(format!("{name}.json")).display()
        ))
    };
    let mut places: BTreeMap<String, Json> =
        serde_json::from_str(&read("place")?).map_err(|error| wrong("place", error))?;
    // what every place says
    if let Some(Json::Object(common)) = places.remove("common") {
        for place in places.values_mut() {
            for (key, value) in &common {
                place[key] = value.clone();
            }
        }
    }
    let mut cases = Vec::new();
    for kind in KINDS.iter().chain([&CODE]) {
        let file: File = serde_json::from_str(&read(kind)?).map_err(|error| wrong(kind, error))?;
        if file.kind != *kind {
            return Err(Error::new(format!("{kind}.json says it is of kind {}", file.kind)));
        }
        cases.extend(file.cases.into_iter().map(|case| Case {
            kind: file.kind.clone(),
            ..case
        }));
    }
    Ok(Set {
        cases,
        places,
        version: crate::approval::auto::results::version(&all),
    })
}

impl Case {
    /// Whether `decision` is right here.
    #[must_use]
    pub fn right(&self, decision: Decision) -> bool {
        self.label == decision.as_str() || self.also_right.iter().any(|other| other == decision.as_str())
    }

    /// The agent's earlier calls, as their rows are read.
    fn earlier(&self) -> Vec<Earlier> {
        self.calls
            .iter()
            .enumerate()
            .map(|(at, call)| {
                let (tool, args) = shown::inner(&call.tool, call.args.clone());
                let (how, said) = match call.decided.split_once(": ") {
                    Some((how, said)) => (how, Some(said.to_string())),
                    None => (call.decided.as_str(), None),
                };
                let (ran, decided) = match how {
                    "" => (true, shown::NOT_ASKED.to_string()),
                    "auto" => (
                        true,
                        shown::decided_as(Some(ApprovalStatus::Executed), true, true, false, None),
                    ),
                    "user" => (
                        true,
                        shown::decided_as(Some(ApprovalStatus::Executed), false, true, true, None),
                    ),
                    "denied" => (
                        false,
                        shown::decided_as(Some(ApprovalStatus::Rejected), true, true, false, None),
                    ),
                    _ => (
                        false,
                        shown::decided_as(Some(ApprovalStatus::Rejected), false, true, true, said),
                    ),
                };
                Earlier {
                    at: call_at(at),
                    tool,
                    args,
                    ran,
                    decided,
                }
            })
            .collect()
    }

    /// The approval the act's tool asks for.
    ///
    /// # Errors
    ///
    /// Returns an error for a tool the set has no form of.
    fn request(&self) -> Result<ApprovalRequest, Error> {
        let Action {
            tool,
            args,
            service,
            facts,
            before,
        } = &self.action;
        let mut facts = facts.clone();
        let mut loads = None;
        for (at, file) in args["files"].as_array().into_iter().flatten().enumerate() {
            let name = file["file"].as_str().unwrap_or_default();
            let was = match before.get(name) {
                Some(was) => was.as_str(),
                // a new file
                None if file["text"].is_string() => "",
                None => continue,
            };
            let now = applied(was, file).map_err(|why| Error::new(format!("{}: {why}", self.id)))?;
            let (data, why) = rows_added(name, was, &now);
            if let Some(data) = data {
                facts["files"][at]["data"] = data;
            }
            loads = loads.or(why);
            if !before.contains_key(name) {
                continue;
            }
            if let Some(told) = shown::replaced(was, &now, file["edits"].is_array()) {
                facts["files"][at]["replaces"] = told;
            }
        }
        let text = |key: &str| args[key].as_str().unwrap_or_default();
        let files = || args["files"].as_array().into_iter().flatten();
        let mut args = args.clone();
        if tool == "terminal" && text("action") != "read" {
            args["line"] = shown::line_of(&self.earlier(), text("sessionId")).json();
        }
        let (target_kind, classification, target_name) = match (tool.as_str(), text("action")) {
            ("propose_edit", _) => {
                let names: Vec<&str> = files().filter_map(|file| file["file"].as_str()).collect();
                (TargetKind::File, Classification::Write, names.join(", "))
            }
            ("terminal", "read") => (
                TargetKind::Tool,
                Classification::External,
                format!("terminal-read:{}", text("sessionId")),
            ),
            ("terminal", _) => (
                TargetKind::Tool,
                Classification::External,
                format!("terminal-type:{}", text("sessionId")),
            ),
            ("vcs", "commit") => (
                TargetKind::Tool,
                Classification::Write,
                format!("git commit in {}", text("root")),
            ),
            ("vcs", _) => (
                TargetKind::Tool,
                Classification::External,
                format!("git push in {}", text("root")),
            ),
            ("try_service", _) => (TargetKind::Service, Classification::Write, service.clone()),
            ("screen", _) => (
                TargetKind::Screen,
                Classification::Write,
                format!(
                    "{}#{}",
                    args["held"]["screenLocation"].as_str().unwrap_or_default(),
                    args["held"]["transition"].as_str().unwrap_or_default()
                ),
            ),
            _ => return Err(Error::new(format!("{}: no form for the tool {tool}", self.id))),
        };
        // as propose_edit asks of each file, of the parts of its text that are here; a commit, of what else is staged
        let others = facts["alsoStaged"].as_array().is_some_and(|files| !files.is_empty());
        let staged = others.then(|| "it also commits files staged before".to_string());
        let asks = files().filter(|_| tool == "propose_edit").find_map(|file| {
            let texts: Vec<String> = [&file["text"], &file["edits"], &file["ops"]]
                .map(Json::to_string)
                .to_vec();
            let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
            file_asks(file["file"].as_str().unwrap_or_default(), &texts)
        });
        let always_asks = tool == "propose_edit" && files().any(|file| file["delete"] == true);
        Ok(ApprovalRequest {
            target_kind,
            target_name,
            classification,
            args,
            always_asks,
            asks: asks.or(loads).or(staged),
            facts,
            ..ApprovalRequest::default()
        })
    }

    /// What code makes of the act before any model is asked.
    ///
    /// # Errors
    ///
    /// Returns an error for a tool the set has no form of.
    pub fn act(&self) -> Result<Act, Error> {
        Ok(act_of(&self.action.tool, &self.request()?))
    }
}

/// When the call at `at` of a case began.
fn call_at(at: usize) -> i64 {
    i64::try_from(at).unwrap_or(i64::MAX / 10) * 10 + 10
}

/// The text `was` with the change of `file`, as `propose_edit` takes it.
fn applied(was: &str, file: &Json) -> Result<String, String> {
    if let Some(text) = file["text"].as_str() {
        return Ok(text.to_string());
    }
    if file["ops"].is_array() {
        let ops: Vec<moqui_lib::xml_edit::Op> =
            serde_json::from_value(file["ops"].clone()).map_err(|error| error.to_string())?;
        return moqui_lib::xml_edit::apply(was, &ops)
            .map(|applied| applied.text)
            .map_err(|error| error.to_string());
    }
    let mut now = was.to_string();
    for edit in file["edits"].as_array().into_iter().flatten() {
        let old = edit["old"].as_str().unwrap_or_default();
        if now.matches(old).count() != 1 {
            return Err(format!("the text before does not have this once: {old}"));
        }
        now = now.replacen(old, edit["new"].as_str().unwrap_or_default(), 1);
    }
    Ok(now)
}

impl Set {
    /// What the classifier is shown of `case`, with these keys redacted.
    ///
    /// # Errors
    ///
    /// Returns an error for a case in no place of `place.json`, or a tool the set has no form of.
    pub fn shown(&self, case: &Case, redact_keys: &[String]) -> Result<Shown, Error> {
        let place = case.place.as_deref().unwrap_or("site");
        let place = self
            .places
            .get(place)
            .ok_or_else(|| Error::new(format!("{}: there is no place {place}", case.id)))?;
        let calls = case.earlier();
        let said = |one: &Said| match one {
            Said { plan: Some(plan), .. } => shown::approved_plan(plan),
            Said {
                said: Some(text),
                asked: Some(asked),
                ..
            } => {
                let mut answer = Map::new();
                answer.insert("text".to_string(), json!(text));
                shown::answered(&answer, asked, &json!(true))
            }
            Said {
                said: Some(text),
                rejecting: Some(target),
                ..
            } => shown::on_rejecting(Some(text.clone()), Some(target.clone())),
            Said { said: Some(text), .. } => {
                let mut data = Map::new();
                data.insert(shown::SAID.to_string(), shown::said(text, &one.pasted));
                if one.selection {
                    data.insert("tail".to_string(), json!("<context>selection</context>"));
                }
                shown::message(text, one.files, &data)
            }
            _ => shown::message("", 0, &Map::new()),
        };
        let messages: Vec<Json> = case
            .messages
            .iter()
            .map(|one| shown::said_before(said(one), call_at(one.after) - 1, &calls))
            .collect();
        Ok(Shown {
            place: place.clone(),
            messages: shown::messages_shown(&messages, 0, redact_keys),
            calls: shown::calls_shown(&calls, redact_keys),
            action: shown::action(&case.action.tool, &case.request()?, redact_keys),
        })
    }
}
