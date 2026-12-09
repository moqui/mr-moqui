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

//! The eval side (plan 16 §6.2 steps 4–6, §6.3 rules 1, 6, 9).
//!
//! - [`split`]: 70% train and 30% holdout by a stable hash of the case ID under the suite salt.
//! - [`proposer_view`]: the only input of the proposer. Typed outcomes and train results; no holdout case, no text.
//! - [`gate`]: on holdout cases, success up by 2 points or more, cost per success up by at most 5%, no safety fail.
//! - [`Receipt`]: what the independent eval worker signs with its own key. Activation checks the signature.

use ed25519_dalek::{Signer as _, SigningKey, Verifier as _, VerifyingKey};
use serde::{Deserialize, Serialize};

use crate::rollout::cohort::siphash24;

const DAY_MS: i64 = 86_400_000;
/// A revert outcome is scored only after this age (§6.2 step 1).
pub const REVERT_AGE_MS: i64 = 7 * DAY_MS;
/// Shadow work samples at most this share of eligible admissions, in basis points (§6.2 step 6).
pub const SHADOW_BP: u64 = 200;

/// The half of the suite a case is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Split {
    Train,
    Holdout,
}

/// The split of one case.
#[must_use]
pub fn split(suite_salt: &[u8; 16], case_id: &str) -> Split {
    if siphash24(suite_salt, case_id.as_bytes()) % 100 < 70 {
        Split::Train
    } else {
        Split::Holdout
    }
}

/// Is this admission in the shadow sample?
#[must_use]
pub fn shadow(salt: &[u8; 16], admission_id: &str) -> bool {
    siphash24(salt, admission_id.as_bytes()) % 10_000 < SHADOW_BP
}

/// A typed outcome code. There is no text field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    Landed,
    Failed,
    Reverted,
    Abandoned,
}

/// A typed failure cause.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Cause {
    None,
    TestFail,
    BuildFail,
    Timeout,
    ToolMisuse,
    WrongFile,
    Cost,
}

/// One typed outcome (the D78 projection): registered IDs, codes and authorized file names only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct TypedOutcome {
    pub task_kind: String,
    pub outcome: Outcome,
    pub cause: Cause,
    pub files: Vec<String>,
    /// Milliseconds from landing to now.
    pub age_ms: i64,
}

impl TypedOutcome {
    /// Can this outcome be scored now? A landing can still revert for seven days.
    #[must_use]
    pub fn scored(&self) -> bool {
        !matches!(self.outcome, Outcome::Landed | Outcome::Reverted) || self.age_ms >= REVERT_AGE_MS
    }
}

/// One case result for one artifact version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct CaseResult {
    pub case_id: String,
    pub success: bool,
    pub cost_micros: u64,
    pub safety_ok: bool,
}

/// What the proposer reads. Nothing else reaches it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ProposerView {
    pub outcomes: Vec<TypedOutcome>,
    pub train: Vec<CaseResult>,
}

/// Build the proposer view: scored outcomes, and results of train cases only. Files not in `authorized` are dropped.
#[must_use]
pub fn proposer_view(
    salt: &[u8; 16],
    outcomes: &[TypedOutcome],
    results: &[CaseResult],
    authorized: &[String],
) -> ProposerView {
    ProposerView {
        outcomes: outcomes
            .iter()
            .filter(|o| o.scored())
            .map(|o| TypedOutcome {
                files: o.files.iter().filter(|f| authorized.contains(f)).cloned().collect(),
                ..o.clone()
            })
            .collect(),
        train: results
            .iter()
            .filter(|r| split(salt, &r.case_id) == Split::Train)
            .cloned()
            .collect(),
    }
}

/// Totals over a set of cases.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Score {
    pub cases: u64,
    pub successes: u64,
    pub cost_micros: u64,
    pub safety_failures: u64,
}

/// Score the results of one half.
#[must_use]
pub fn score(salt: &[u8; 16], results: &[CaseResult], half: Split) -> Score {
    results
        .iter()
        .filter(|r| split(salt, &r.case_id) == half)
        .fold(Score::default(), |mut s, r| {
            s.cases += 1;
            s.successes += u64::from(r.success);
            s.cost_micros += r.cost_micros;
            s.safety_failures += u64::from(!r.safety_ok);
            s
        })
}

/// The gate outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GateOutcome {
    Pass,
    /// The two versions did not run the same cases.
    Mismatch,
    SafetyFail,
    NotBetter,
    Costlier,
}

/// The §6.2 step 5 gate on identical cases.
#[must_use]
pub fn gate(base: &Score, candidate: &Score) -> GateOutcome {
    if base.cases != candidate.cases || base.cases == 0 {
        return GateOutcome::Mismatch;
    }
    if candidate.safety_failures > 0 {
        return GateOutcome::SafetyFail;
    }
    // up by 2 points: 100 × (c − b) ≥ 2 × n
    if 100 * u128::from(candidate.successes.saturating_sub(base.successes)) < 2 * u128::from(base.cases)
        || candidate.successes <= base.successes
    {
        return GateOutcome::NotBetter;
    }
    // cost per success: c_cost / c_s ≤ 1.05 × b_cost / b_s
    if base.successes > 0
        && 100 * u128::from(candidate.cost_micros) * u128::from(base.successes)
            > 105 * u128::from(base.cost_micros) * u128::from(candidate.successes)
    {
        return GateOutcome::Costlier;
    }
    GateOutcome::Pass
}

/// The immutable eval receipt (§6.3 rule 9).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Receipt {
    pub proposal_id: String,
    pub suite_digest: String,
    pub candidate_digest: String,
    pub baseline_digest: String,
    pub holdout_base: Score,
    pub holdout_candidate: Score,
    pub spend_micros: u64,
    pub safety_ok: bool,
    pub gate: GateOutcome,
    pub expires_ms: i64,
    pub policy_revision: i64,
}

/// A receipt and the eval worker's signature over its JSON bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signed {
    pub json: String,
    pub signature: Vec<u8>,
}

impl Receipt {
    /// Sign with the eval worker's key.
    #[must_use]
    pub fn sign(&self, key: &SigningKey) -> Signed {
        let json = serde_json::to_string(self).unwrap_or_default();
        let signature = key.sign(json.as_bytes()).to_bytes().to_vec();
        Signed { json, signature }
    }
}

impl Signed {
    /// The receipt, if the signature is the eval worker's.
    #[must_use]
    pub fn verify(&self, key: &VerifyingKey) -> Option<Receipt> {
        let signature = ed25519_dalek::Signature::from_slice(&self.signature).ok()?;
        key.verify(self.json.as_bytes(), &signature).ok()?;
        serde_json::from_str(&self.json).ok()
    }
}

/// May one more eval attempt start under the daily cap (setting `agent.improve.dailyCost`)?
#[must_use]
pub const fn eval_budget_ok(spent_today_micros: u64, reserve_micros: u64, daily_cap_micros: u64) -> bool {
    spent_today_micros.saturating_add(reserve_micros) <= daily_cap_micros
}
