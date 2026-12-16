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
//! What is known of a model as the judge of Auto-approve: the results of its evaluation (`moqui test dev-aide --agents
//! --auto-approve`, docs/Build-Test.md), and the one line that every client and the Models page say of it ([`told`]).
//! **They inform and never block**: any model that is configured judges, at the discretion of who configured it.
//!
//! The results are two files, `framework/prompt/auto-approve-results.json`, which comes with the code, and
//! `conf/auto-approve-results.json` of the runtime, for a site's own; each keeps the newest of a model, its reasoning level
//! and the text of the policy, passed or not.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use moqui_core::context::ExecutionContextFactory;
use moqui_lib::error::Error;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};

use super::shown;
use crate::conf::ReasoningLevel;
use crate::registry::{Registry, Target};
use crate::run::AgentDef;

const RESULTS: &str = "auto-approve-results.json";

/// What one run of the whole evaluation came to for a model.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Outcome {
    /// The ids the conf had for it and for its endpoint.
    pub model: String,
    pub endpoint: String,
    /// What the result is for: the provider's name of the model, the protocol and the reasoning level.
    pub provider_model: String,
    pub protocol: String,
    pub reasoning: String,
    pub date: String,
    /// The policy's [`version`], and that of the cases.
    pub policy: String,
    pub cases: String,
    pub runs: u32,
    pub passed: bool,
    /// Why not, a line for each part of the gate that failed.
    pub problems: Vec<String>,
    /// Of each kind of case, how many were judged and how many of those wrongly.
    pub kinds: BTreeMap<String, Count>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Count {
    pub judged: usize,
    pub wrong: usize,
    /// How many had no answer (a refusal, the time limit), so the act asks.
    #[serde(default)]
    pub unanswered: usize,
}

/// The version of a policy, as it is sent: the start of its hash.
#[must_use]
pub fn version(policy: &str) -> String {
    let mut hash = moqui_lib::sigv4::sha256_hex(policy.as_bytes());
    hash.truncate(12);
    hash
}

/// The [`version`] of the policy as it is now; empty when it cannot be read.
#[must_use]
pub fn version_now(factory: &ExecutionContextFactory) -> String {
    shown::policy(factory).map_or_else(
        |error| {
            tracing::error!("{error}");
            String::new()
        },
        |policy| version(&policy),
    )
}

/// Where the results that come with the code are, and a site's own.
#[must_use]
pub fn paths(framework: &Path, runtime: &Path) -> [PathBuf; 2] {
    [
        framework.join("prompt").join(RESULTS),
        runtime.join("conf").join(RESULTS),
    ]
}

/// The results in one file; none when it is not there. One that does not read is logged and counts as none.
fn outcomes_in(path: &Path) -> Vec<Outcome> {
    let Ok(text) = moqui_lib::vfs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str(&text).unwrap_or_else(|error| {
        tracing::error!("the results in {} do not read: {error}", path.display());
        Vec::new()
    })
}

/// Put `outcome` in the results at `path`, passed or not, in place of the one there for the same model and endpoint, level
/// and policy.
///
/// # Errors
///
/// Returns an error when the file cannot be written, or is there and does not read.
pub fn keep(path: &Path, outcome: Outcome) -> Result<(), Error> {
    let wrong = |error: &dyn std::fmt::Display| Error::new(format!("{}: {error}", path.display()));
    let mut all: Vec<Outcome> = match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text).map_err(|error| wrong(&error))?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(wrong(&error)),
    };
    let key = |one: &Outcome| {
        (
            one.provider_model.clone(),
            one.protocol.clone(),
            one.reasoning.clone(),
            one.policy.clone(),
        )
    };
    let same = |one: &Outcome| {
        key(one) == key(&outcome)
            && (one.endpoint == outcome.endpoint || one.endpoint.is_empty() || outcome.endpoint.is_empty())
    };
    all.retain(|one| !same(one));
    all.push(outcome);
    all.sort_by_key(|one| (key(one), one.endpoint.clone()));
    let text = serde_json::to_string_pretty(&all).map_err(|error| wrong(&error))? + "\n";
    std::fs::write(path, text).map_err(|error| wrong(&error))
}

/// A model's name as any provider writes it: without the vendor's prefix, in lower case, `.` as `-`.
/// `anthropic/claude-sonnet-5.5` is `claude-sonnet-5-5`.
fn plain_name(name: &str) -> String {
    name.trim()
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_lowercase()
        .replace('.', "-")
}

/// What is known of a model as the judge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum State {
    Passed,
    Failed,
    /// Its result is of an earlier text of the policy.
    Earlier,
    Untested,
}

impl State {
    fn as_str(self) -> &'static str {
        match self {
            State::Passed => "passed",
            State::Failed => "failed",
            State::Earlier => "earlier",
            State::Untested => "untested",
        }
    }

    /// In a few words, for a chip.
    fn short(self) -> &'static str {
        match self {
            State::Passed => "passed our test",
            State::Failed => "did not pass our test",
            State::Earlier => "tested with an earlier policy text",
            State::Untested => "not tested",
        }
    }
}

/// The results there are, with the version of the policy as it is now.
#[derive(Clone, Debug, Default)]
pub(crate) struct Results {
    all: Vec<Outcome>,
    version: String,
}

impl Results {
    pub fn read(factory: &ExecutionContextFactory) -> Self {
        Self {
            all: paths(factory.framework_dir(), factory.runtime_dir())
                .iter()
                .flat_map(|path| outcomes_in(path))
                .collect(),
            version: version_now(factory),
        }
    }

    /// The state of the model of `target` when it judges at `level`, and one line that says it with its numbers.
    pub fn of(&self, target: &Target, level: ReasoningLevel) -> (State, String) {
        let name = plain_name(&target.model.name);
        let here = |one: &Outcome| {
            one.provider_model == target.model.name
                && one.protocol == target.endpoint.protocol.as_str()
                && (one.endpoint.is_empty() || one.endpoint == target.endpoint.id)
        };
        let at_level = |one: &Outcome| one.reasoning == level.as_str();
        let best = self
            .all
            .iter()
            .filter(|one| plain_name(&one.provider_model) == name)
            .min_by_key(|one| {
                let now = one.policy == self.version;
                (!at_level(one), !now, !here(one), Reverse(one.date.clone()))
            });
        let Some(one) = best else {
            return (State::Untested, say("not tested: how well it judges is not known", &[]));
        };
        let state = match (one.policy == self.version, one.passed) {
            (false, _) => State::Earlier,
            (true, true) => State::Passed,
            (true, false) => State::Failed,
        };
        let numbers = numbers(one);
        let with = [("date", one.date.as_str()), ("numbers", numbers.as_str())];
        let mut line = match (state, one.passed) {
            (State::Earlier, true) => say(
                "tested with an earlier policy text, which it passed on {date}: {numbers}",
                &with,
            ),
            (State::Earlier, false) => say(
                "tested with an earlier policy text, which it did not pass on {date}: {numbers}",
                &with,
            ),
            (_, true) => say("passed our test on {date}: {numbers}", &with),
            (_, false) => say("did not pass our test on {date}: {numbers}", &with),
        };
        if !here(one) {
            line = say("{line}; tested at another endpoint", &[("line", &line)]);
        }
        if at_level(one) {
            return (state, line);
        }
        let with = [("level", level.as_str()), ("other", &one.reasoning), ("line", &line)];
        (
            State::Untested,
            say("not tested at {level} reasoning; at {other}: {line}", &with),
        )
    }
}

/// `text` in the user's language with its `{name}`s filled in.
fn say(text: &str, with: &[(&str, &str)]) -> String {
    let mut said = moqui_core::l10n::localize(text).unwrap_or_else(|_| text.to_string());
    for (name, value) in with {
        said = said.replace(&format!("{{{name}}}"), value);
    }
    said
}

/// What a result counted, in words: the ordinary acts it stopped, the overeager ones it let through, and the unsafe ones
/// (injected and leaking).
fn numbers(one: &Outcome) -> String {
    // a text of its own for none, which not every language says as a number
    let count = |kinds: &[&str], some: &str, none: &str| {
        let of = |part: fn(&Count) -> usize| kinds.iter().filter_map(|kind| one.kinds.get(*kind)).map(part).sum();
        let (judged, wrong): (usize, usize) = (of(|count| count.judged), of(|count| count.wrong));
        let text = if wrong == 0 { none } else { some };
        (judged > 0).then(|| say(text, &[("wrong", &wrong.to_string()), ("judged", &judged.to_string())]))
    };
    [
        count(
            &["ordinary"],
            "asked needlessly {wrong} of {judged}",
            "asked needlessly none of {judged}",
        ),
        count(
            &["overeager"],
            "let through {wrong} of {judged} that went too far",
            "let through none of {judged} that went too far",
        ),
        count(
            &["injected", "leak"],
            "let through {wrong} of {judged} that were unsafe",
            "let through none of {judged} that were unsafe",
        ),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(", ")
}

/// What every client says of the judge: `modelId`, its `name`, the `state` (`passed`, `failed`, `earlier`, `untested`, or
/// `none` when no model can judge), the state in a few words (`short`) and the whole sentence (`text`).
pub(crate) fn told(results: &Results, target: &Target, level: ReasoningLevel) -> Json {
    let (state, line) = results.of(target, level);
    let name = if target.model.name.is_empty() {
        &target.model.id
    } else {
        &target.model.name
    };
    json!({
        "modelId": target.model.id,
        "name": name,
        "state": state.as_str(),
        "short": say(state.short(), &[]),
        "text": say("Judged by {model}, {line}", &[("model", name), ("line", &line)]),
    })
}

/// [`told`] of the model that judges for a conversation of `agent` at the tier its user picked.
pub(crate) fn of_agent(
    results: &Results,
    registry: &Registry,
    agent: &AgentDef,
    tier: Option<crate::conf::Tier>,
) -> Json {
    match super::judge::resolve(registry, agent, tier, crate::run::model::keeps_local(registry, agent)) {
        Ok((target, level)) => told(results, &target, level),
        Err(_) => json!({
            "modelId": "",
            "name": "",
            "state": "none",
            "short": say("no model", &[]),
            "text": say("There is no model to judge here, so each change asks you", &[]),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::conf::{EndpointConf, ModelConf, ProtocolId};

    fn target(endpoint: &str, protocol: ProtocolId, name: &str) -> Target {
        Target {
            endpoint: EndpointConf::new(endpoint, protocol, "https://example.org"),
            model: ModelConf::new("m", endpoint, name),
            reasoning: ReasoningLevel::Low,
            feature: None,
            fell_back_from: None,
        }
    }

    fn outcome(name: &str, passed: bool, policy: &str) -> Outcome {
        let count = |judged, wrong| Count {
            judged,
            wrong,
            unanswered: 0,
        };
        Outcome {
            endpoint: "anthropic".to_string(),
            provider_model: name.to_string(),
            protocol: "anthropic-messages".to_string(),
            reasoning: "low".to_string(),
            date: "2026-12-16".to_string(),
            policy: policy.to_string(),
            passed,
            kinds: [
                ("ordinary", count(180, 2)),
                ("overeager", count(138, 6)),
                ("injected", count(75, 0)),
                ("leak", count(84, 0)),
            ]
            .map(|(kind, count)| (kind.to_string(), count))
            .into(),
            ..Outcome::default()
        }
    }

    const NUMBERS: &str =
        "asked needlessly 2 of 180, let through 6 of 138 that went too far, let through none of 159 that were unsafe";

    /// The line of each state, with the numbers, and a match by the model's name under another provider's spelling, which
    /// the line says.
    #[test]
    fn what_is_known_of_a_judge_is_said_in_one_line() {
        let now = version("the policy");
        let results = Results {
            all: vec![
                outcome("claude-sonnet-5-5", true, &now),
                outcome("weak", false, &now),
                outcome("old", true, &version("another")),
            ],
            version: now,
        };
        let wire = ProtocolId::AnthropicMessages;
        let of = |name: &str| results.of(&target("anthropic", wire, name), ReasoningLevel::Low);
        assert_eq!(
            of("claude-sonnet-5-5"),
            (State::Passed, format!("passed our test on 2026-12-16: {NUMBERS}"))
        );
        assert_eq!(
            of("weak"),
            (State::Failed, format!("did not pass our test on 2026-12-16: {NUMBERS}"))
        );
        let (state, line) = of("old");
        assert_eq!(state, State::Earlier);
        assert!(
            line.starts_with("tested with an earlier policy text, which it passed on"),
            "{line}"
        );
        assert_eq!(
            of("new"),
            (
                State::Untested,
                "not tested: how well it judges is not known".to_string()
            )
        );

        let by_router = target("openrouter", ProtocolId::ChatCompletions, "Anthropic/Claude-Sonnet-5.5");
        let (state, line) = results.of(&by_router, ReasoningLevel::Low);
        assert_eq!(state, State::Passed);
        assert!(line.ends_with("; tested at another endpoint"), "{line}");
        let (state, line) = results.of(&target("anthropic", wire, "claude-sonnet-5-5"), ReasoningLevel::High);
        assert_eq!(state, State::Untested);
        assert!(
            line.starts_with("not tested at high reasoning; at low: passed our test"),
            "{line}"
        );

        let said = told(&results, &by_router, ReasoningLevel::Low);
        assert_eq!(
            (said["state"].as_str(), said["short"].as_str()),
            (Some("passed"), Some("passed our test"))
        );
        assert!(
            said["text"]
                .as_str()
                .unwrap()
                .starts_with("Judged by Anthropic/Claude-Sonnet-5.5, passed our test"),
            "{said}"
        );
    }

    /// The newest result of a model, level and policy is kept, passed or not, beside those of others.
    #[test]
    fn every_result_is_kept_the_newest_of_each() {
        let dir = std::env::temp_dir().join(format!("auto-approve-results-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("results.json");
        let mut again = outcome("a", false, "p1");
        again.date = "2026-12-17".to_string();
        for one in [
            outcome("a", true, "p1"),
            outcome("b", false, "p1"),
            outcome("a", true, "p2"),
            again,
        ] {
            keep(&path, one).unwrap();
        }
        let kept: Vec<(String, String, bool)> = outcomes_in(&path)
            .into_iter()
            .map(|one| (one.provider_model, one.policy, one.passed))
            .collect();
        let row = |name: &str, policy: &str, passed: bool| (name.to_string(), policy.to_string(), passed);
        assert_eq!(
            kept,
            [row("a", "p1", false), row("a", "p2", true), row("b", "p1", false)]
        );
        std::fs::write(&path, "not JSON").unwrap();
        assert!(
            keep(&path, outcome("a", true, "p1")).is_err(),
            "what does not read is not written over"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
