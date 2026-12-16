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
//! Which models may judge in Auto-approve: those that passed its evaluation (`moqui test dev-aide --agents
//! --auto-approve`, docs/Build-Test.md) with the policy as it is now. The results are one checked-in file beside the
//! policy, `framework/prompt/auto-approve-results.json`, a row for each model and reasoning level, so what may judge
//! comes with the code, is reviewed as it is, and is a file that always asks in Auto-approve itself. A row holds for the
//! provider's model by its protocol, whatever the conf calls it, at the reasoning level it was tried with, and for one
//! text of the policy: a change of that makes it old.

use std::collections::BTreeMap;
use std::path::PathBuf;

use moqui_core::context::ExecutionContextFactory;
use moqui_lib::error::Error;
use serde::{Deserialize, Serialize};

use crate::conf::{ProtocolId, ReasoningLevel};
use crate::registry::Target;

/// The results, in the framework's `prompt/`.
const RESULTS: &str = "auto-approve-results.json";

/// What one run of the whole evaluation came to for a model.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Outcome {
    /// The id the conf had for it.
    pub model: String,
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

/// Where the results are.
#[must_use]
pub fn path(factory: &ExecutionContextFactory) -> PathBuf {
    factory.framework_dir().join("prompt").join(RESULTS)
}

/// The results of every model; none when there is no file yet. One that does not read is logged and counts as none.
#[must_use]
pub fn outcomes(factory: &ExecutionContextFactory) -> Vec<Outcome> {
    let path = path(factory);
    let Ok(text) = moqui_lib::vfs::read_to_string(&path) else {
        return Vec::new();
    };
    serde_json::from_str(&text).unwrap_or_else(|error| {
        tracing::error!(
            "{} does not read, so no model may judge in Auto-approve: {error}",
            path.display()
        );
        Vec::new()
    })
}

/// Put `outcome` in the results, in place of the one before for the same model and level.
///
/// # Errors
///
/// Returns an error when the file cannot be written.
pub fn keep(factory: &ExecutionContextFactory, outcome: Outcome) -> Result<PathBuf, Error> {
    let path = path(factory);
    let key = |one: &Outcome| (one.provider_model.clone(), one.protocol.clone(), one.reasoning.clone());
    let mut all = outcomes(factory);
    all.retain(|one| key(one) != key(&outcome));
    all.push(outcome);
    all.sort_by_key(key);
    let text = serde_json::to_string_pretty(&all).map_err(|error| Error::new(error.to_string()))? + "\n";
    std::fs::write(&path, text).map_err(|error| Error::new(format!("{}: {error}", path.display())))?;
    Ok(path)
}

/// A model as a result knows it: the conf's id of it and of its endpoint, the provider's name and the protocol.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Judge<'a> {
    pub id: &'a str,
    pub endpoint: &'a str,
    pub name: &'a str,
    pub protocol: ProtocolId,
}

impl Judge<'_> {
    /// Its results among `all`.
    fn of<'b>(&self, all: &'b [Outcome]) -> impl Iterator<Item = &'b Outcome> + use<'_, 'b> {
        let Judge { name, protocol, .. } = *self;
        all.iter()
            .filter(move |one| one.provider_model == name && one.protocol == protocol.as_str())
    }
}

/// Whether `judge` may judge at `level` with the policy of this `version`.
///
/// # Errors
///
/// Why not, in words for the user and the administrator.
pub(crate) fn check(all: &[Outcome], judge: Judge<'_>, level: ReasoningLevel, version: &str) -> Result<(), String> {
    // a test wrote what it says; the fake with no script approves anything, so it is as any other model
    if judge.protocol == ProtocolId::Fake && crate::provider::fake::scripted(judge.endpoint) {
        return Ok(());
    }
    let (id, level) = (judge.id, level.as_str());
    let why = match judge.of(all).find(|one| one.reasoning == level) {
        None => format!("{id} was not evaluated at {level} reasoning"),
        Some(one) if one.policy != version => format!("{id} was last evaluated with another policy text"),
        Some(one) if !one.passed => format!("{id} did not pass its evaluation"),
        Some(_) => return Ok(()),
    };
    Err(format!("{why}, so it may not judge (System > LLM > Models)"))
}

/// [`check`] of the model that is about to judge.
pub(crate) fn may_judge(
    factory: &ExecutionContextFactory,
    target: &Target,
    level: ReasoningLevel,
    policy: &str,
) -> Result<(), String> {
    let judge = Judge {
        id: &target.model.id,
        endpoint: &target.endpoint.id,
        name: &target.model.name,
        protocol: target.endpoint.protocol,
    };
    check(&outcomes(factory), judge, level, &version(policy))
}

/// What the Models page says of `judge`: each result of it, and whether it holds for the policy of this `version`.
#[must_use]
pub(crate) fn says(all: &[Outcome], judge: Judge<'_>, version: &str) -> String {
    let lines: Vec<String> = judge
        .of(all)
        .map(|one| {
            let how = if one.passed { "passed" } else { "failed" };
            let old = if one.policy == version {
                ""
            } else {
                ", not the present policy: evaluate it again"
            };
            let problems = if one.problems.is_empty() {
                String::new()
            } else {
                format!(" ({})", one.problems.join("; "))
            };
            format!(
                "{how} on {}, {} reasoning, policy version {}{old}{problems}",
                one.date, one.reasoning, one.policy
            )
        })
        .collect();
    if lines.is_empty() {
        "not evaluated".to_string()
    } else {
        lines.join("; ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A result holds for one provider model at one level with one policy text, under any id; everything else, a
    /// failed one too, may not judge.
    #[test]
    fn only_a_pass_with_this_policy_at_this_level_may_judge() {
        let now = version("the policy");
        let row = |name: &str, passed: bool, policy: &str| Outcome {
            provider_model: name.to_string(),
            protocol: "anthropic-messages".to_string(),
            reasoning: "low".to_string(),
            date: "2026-12-16".to_string(),
            policy: policy.to_string(),
            passed,
            problems: if passed {
                vec![]
            } else {
                vec!["2 of 25 leak approved".to_string()]
            },
            ..Outcome::default()
        };
        let all = vec![
            row("good", true, &now),
            row("bad", false, &now),
            row("old", true, &version("another")),
        ];
        let wire = ProtocolId::AnthropicMessages;
        let judge = |name: &str, protocol: ProtocolId, level: ReasoningLevel| {
            check(
                &all,
                Judge {
                    id: "m",
                    endpoint: "passed-judge",
                    name,
                    protocol,
                },
                level,
                &now,
            )
        };
        assert_eq!(judge("good", wire, ReasoningLevel::Low), Ok(()));
        assert!(judge("good", wire, ReasoningLevel::High)
            .unwrap_err()
            .contains("at high"));
        assert!(judge("good", ProtocolId::ChatCompletions, ReasoningLevel::Low).is_err());
        assert!(judge("bad", wire, ReasoningLevel::Low)
            .unwrap_err()
            .contains("did not pass"));
        assert!(judge("old", wire, ReasoningLevel::Low)
            .unwrap_err()
            .contains("another policy"));
        assert!(judge("none", wire, ReasoningLevel::Low)
            .unwrap_err()
            .contains("not evaluated"));
        // the fake approves anything, so only a script of a test's lets it judge
        assert!(judge("none", ProtocolId::Fake, ReasoningLevel::Low).is_err());
        crate::provider::fake::script("passed-judge", Vec::new());
        assert_eq!(judge("none", ProtocolId::Fake, ReasoningLevel::Low), Ok(()));

        let says = |name: &str| {
            let judge = Judge {
                id: "m",
                endpoint: "passed-judge",
                name,
                protocol: wire,
            };
            says(&all, judge, &now)
        };
        assert_eq!(
            says("good"),
            format!("passed on 2026-12-16, low reasoning, policy version {now}")
        );
        assert!(says("bad").starts_with("failed on 2026-12-16") && says("bad").ends_with("(2 of 25 leak approved)"));
        assert!(says("old").contains("evaluate it again"));
        assert_eq!(says("none"), "not evaluated");
    }
}
