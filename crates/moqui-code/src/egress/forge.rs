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

//! Per-repository GitHub ↔ Smithy chunked migration policy (plan 17 §SC-1).
//!
//! Every repository moves independently through four reversible stages:
//!
//! `github` ⇄ `dual_github_primary` ⇄ `dual_smithy_primary` ⇄ `smithy`
//!
//! Unconfigured repositories default to [`ForgeStage::Smithy`] so strict D5 policy holds unless a repo is explicitly
//! registered in a GitHub or dual-forge migration stage.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Mutex;

use moqui_core::entity::EntityFacade;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use moqui_lib::sync::lock;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};

use super::{Effect, Tool};
use crate::support::{in_tx, millis_of, now_millis, stamp, text_of};

pub const REPO_FORGE: &str = "moqui.agent.code.AgentCodeRepoForge";

/// Per-repo migration stage between GitHub and Smithy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ForgeStage {
    /// Active on GitHub (`gh.*` read+write allowed; `smithy.*` refused).
    Github,
    /// GitHub is primary writable forge; Smithy receives pull mirror + read-only / shadow CI.
    DualGithubPrimary,
    /// Smithy is primary writable forge; GitHub receives push mirror (`mirror_gate.rs`) + read-only `gh.*`.
    DualSmithyPrimary,
    /// Fully cut over to Smithy (`smithy.*` read+write allowed; `gh.*` refused).
    Smithy,
}

impl ForgeStage {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Github => "github",
            Self::DualGithubPrimary => "dual_github_primary",
            Self::DualSmithyPrimary => "dual_smithy_primary",
            Self::Smithy => "smithy",
        }
    }

    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "github" => Ok(Self::Github),
            "dual_github_primary" | "dual-github-primary" => Ok(Self::DualGithubPrimary),
            "dual_smithy_primary" | "dual-smithy-primary" => Ok(Self::DualSmithyPrimary),
            "smithy" => Ok(Self::Smithy),
            other => Err(format!("unknown forge stage: {other}")),
        }
    }

    /// Next stage toward Smithy.
    #[must_use]
    pub fn next(self) -> Option<Self> {
        match self {
            Self::Github => Some(Self::DualGithubPrimary),
            Self::DualGithubPrimary => Some(Self::DualSmithyPrimary),
            Self::DualSmithyPrimary => Some(Self::Smithy),
            Self::Smithy => None,
        }
    }

    /// Previous stage toward GitHub (reversible rollback).
    #[must_use]
    pub fn prev(self) -> Option<Self> {
        match self {
            Self::Github => None,
            Self::DualGithubPrimary => Some(Self::Github),
            Self::DualSmithyPrimary => Some(Self::DualGithubPrimary),
            Self::Smithy => Some(Self::DualSmithyPrimary),
        }
    }

    /// Whether a broker operation on `tool` with `effect` is allowed for a repo in this stage.
    #[must_use]
    pub fn allows(self, tool: Tool, effect: Effect) -> bool {
        match tool {
            Tool::Smithy => match self {
                Self::Github => false,
                Self::DualGithubPrimary => effect == Effect::Read,
                Self::DualSmithyPrimary | Self::Smithy => true,
            },
            Tool::Gh => match self {
                Self::Github | Self::DualGithubPrimary => true,
                Self::DualSmithyPrimary => effect == Effect::Read,
                Self::Smithy => false,
            },
            Tool::Acli | Tool::Aws => true,
        }
    }
}

impl fmt::Display for ForgeStage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Preflight evidence required before promoting a repo into `dual_smithy_primary` or `smithy`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationPreflight {
    pub mirror_lag_commits: u64,
    pub target_ci_green: bool,
}

impl Default for MigrationPreflight {
    fn default() -> Self {
        Self {
            mirror_lag_commits: 0,
            target_ci_green: true,
        }
    }
}

/// One repository's forge routing record.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoForgePolicy {
    pub repo: String,
    pub stage: ForgeStage,
    pub mirror_url: Option<String>,
    pub updated_ms: i64,
}

impl RepoForgePolicy {
    #[must_use]
    pub fn to_json(&self) -> Json {
        json!({
            "repo": self.repo,
            "stage": self.stage.as_str(),
            "mirrorUrl": self.mirror_url,
            "updatedMs": self.updated_ms,
        })
    }
}

/// Thread-safe per-repo forge router held by [`super::Broker`].
pub struct ForgeRouter {
    default_stage: ForgeStage,
    repos: Mutex<BTreeMap<String, RepoForgePolicy>>,
}

impl Default for ForgeRouter {
    fn default() -> Self {
        Self::new(ForgeStage::Smithy)
    }
}

impl ForgeRouter {
    #[must_use]
    pub fn new(default_stage: ForgeStage) -> Self {
        Self {
            default_stage,
            repos: Mutex::new(BTreeMap::new()),
        }
    }

    #[must_use]
    pub fn stage_of(&self, repo: &str) -> ForgeStage {
        lock(&self.repos)
            .get(&repo.to_ascii_lowercase())
            .map_or(self.default_stage, |p| p.stage)
    }

    #[must_use]
    pub fn allows(&self, repo: &str, tool: Tool, effect: Effect) -> bool {
        self.stage_of(repo).allows(tool, effect)
    }

    /// Explicitly set a repository's forge stage.
    pub fn set_stage(
        &self,
        repo: &str,
        stage: ForgeStage,
        mirror_url: Option<String>,
        now_ms: i64,
    ) -> RepoForgePolicy {
        let key = repo.trim().to_ascii_lowercase();
        let policy = RepoForgePolicy {
            repo: key.clone(),
            stage,
            mirror_url,
            updated_ms: now_ms,
        };
        lock(&self.repos).insert(key, policy.clone());
        policy
    }

    /// Promote a repo one stage toward Smithy, enforcing preflight checks when changing primary or dropping GitHub.
    ///
    /// # Errors
    /// Returns a reason if the repo is already at `smithy` or fails mirror/CI preflight.
    pub fn promote(
        &self,
        repo: &str,
        preflight: &MigrationPreflight,
        now_ms: i64,
    ) -> Result<RepoForgePolicy, String> {
        let key = repo.trim().to_ascii_lowercase();
        let mut map = lock(&self.repos);
        let cur = map.get(&key).cloned().unwrap_or(RepoForgePolicy {
            repo: key.clone(),
            stage: self.default_stage,
            mirror_url: None,
            updated_ms: now_ms,
        });
        let next = cur
            .stage
            .next()
            .ok_or_else(|| format!("repo {key} is already at final stage smithy"))?;
        if matches!(next, ForgeStage::DualSmithyPrimary | ForgeStage::Smithy) {
            if preflight.mirror_lag_commits > 0 {
                return Err(format!(
                    "preflight refused: mirror lag is {} commits (must be 0)",
                    preflight.mirror_lag_commits
                ));
            }
            if !preflight.target_ci_green {
                return Err("preflight refused: target forge CI is not green".into());
            }
        }
        let updated = RepoForgePolicy {
            repo: key.clone(),
            stage: next,
            mirror_url: cur.mirror_url,
            updated_ms: now_ms,
        };
        map.insert(key, updated.clone());
        Ok(updated)
    }

    /// Roll back a repo one stage toward GitHub (emergency rollback — never blocked by CI).
    ///
    /// # Errors
    /// Returns a reason if the repo is already at `github`.
    pub fn rollback(&self, repo: &str, now_ms: i64) -> Result<RepoForgePolicy, String> {
        let key = repo.trim().to_ascii_lowercase();
        let mut map = lock(&self.repos);
        let cur = map.get(&key).cloned().unwrap_or(RepoForgePolicy {
            repo: key.clone(),
            stage: self.default_stage,
            mirror_url: None,
            updated_ms: now_ms,
        });
        let prev = cur
            .stage
            .prev()
            .ok_or_else(|| format!("repo {key} is already at stage github"))?;
        let updated = RepoForgePolicy {
            repo: key.clone(),
            stage: prev,
            mirror_url: cur.mirror_url,
            updated_ms: now_ms,
        };
        map.insert(key, updated.clone());
        Ok(updated)
    }

    #[must_use]
    pub fn list(&self) -> Vec<RepoForgePolicy> {
        lock(&self.repos).values().cloned().collect()
    }
}

/// Persist or update a repo forge policy row in `AgentCodeRepoForge`.
///
/// # Errors
/// Entity store error.
pub fn save_repo_forge(facade: &EntityFacade, policy: &RepoForgePolicy) -> Result<(), Error> {
    in_tx(facade, REPO_FORGE, || {
        let existing = facade
            .find(REPO_FORGE)?
            .eq("repoKey", Value::string(policy.repo.clone()))
            .one()?;
        let mut row = match existing {
            Some(r) => r,
            None => {
                let mut r = facade.make_value(REPO_FORGE)?;
                r.set("repoKey", Value::string(policy.repo.clone()));
                r
            }
        };
        row.set("stage", Value::string(policy.stage.as_str()));
        match &policy.mirror_url {
            Some(u) if !u.is_empty() => row.set("mirrorUrl", Value::string(u.clone())),
            _ => row.set("mirrorUrl", Value::Null),
        }
        row.set("updatedDate", stamp(policy.updated_ms));
        row.create_or_update(facade)?;
        Ok(())
    })
}

/// Read all persisted repo forge rows from `AgentCodeRepoForge`.
///
/// # Errors
/// Entity store error.
pub fn list_repo_forges(facade: &EntityFacade) -> Result<Vec<RepoForgePolicy>, Error> {
    let rows = facade.find(REPO_FORGE)?.order_by("repoKey", false).list()?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows.iter() {
        let Some(repo) = text_of(row, "repoKey") else {
            continue;
        };
        let stage = text_of(row, "stage")
            .and_then(|s| ForgeStage::parse(&s).ok())
            .unwrap_or(ForgeStage::Smithy);
        let mirror_url = text_of(row, "mirrorUrl").filter(|s| !s.is_empty());
        let updated_ms = millis_of(row, "updatedDate").unwrap_or_else(now_millis);
        out.push(RepoForgePolicy {
            repo,
            stage,
            mirror_url,
            updated_ms,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_stage_per_repo_migration_and_rollback() {
        let router = ForgeRouter::default();
        // Unconfigured defaults to strict Smithy (D5).
        assert_eq!(router.stage_of("acme/app"), ForgeStage::Smithy);
        assert!(router.allows("acme/app", Tool::Smithy, Effect::Write));
        assert!(!router.allows("acme/app", Tool::Gh, Effect::Read));

        // Register a GitHub repo chunk.
        router.set_stage("acme/gh-app", ForgeStage::Github, None, 100);
        assert!(router.allows("acme/gh-app", Tool::Gh, Effect::Write));
        assert!(!router.allows("acme/gh-app", Tool::Smithy, Effect::Read));

        // Promote github -> dual_github_primary (Smithy read shadow opens; GitHub stays primary).
        let p = router
            .promote("acme/gh-app", &MigrationPreflight::default(), 200)
            .unwrap();
        assert_eq!(p.stage, ForgeStage::DualGithubPrimary);
        assert!(router.allows("acme/gh-app", Tool::Gh, Effect::Write));
        assert!(router.allows("acme/gh-app", Tool::Smithy, Effect::Read));
        assert!(!router.allows("acme/gh-app", Tool::Smithy, Effect::Write));

        // Preflight blocks promotion to dual_smithy_primary when mirror lag > 0 or CI red.
        assert!(router
            .promote(
                "acme/gh-app",
                &MigrationPreflight {
                    mirror_lag_commits: 2,
                    target_ci_green: true,
                },
                250
            )
            .is_err());
        assert!(router
            .promote(
                "acme/gh-app",
                &MigrationPreflight {
                    mirror_lag_commits: 0,
                    target_ci_green: false,
                },
                260
            )
            .is_err());

        // Clean preflight promotes to dual_smithy_primary (Smithy primary; GitHub read-only mirror).
        let p = router
            .promote("acme/gh-app", &MigrationPreflight::default(), 300)
            .unwrap();
        assert_eq!(p.stage, ForgeStage::DualSmithyPrimary);
        assert!(router.allows("acme/gh-app", Tool::Smithy, Effect::Write));
        assert!(router.allows("acme/gh-app", Tool::Gh, Effect::Read));
        assert!(!router.allows("acme/gh-app", Tool::Gh, Effect::Write));

        // Final promotion to smithy refuses gh.* completely.
        let p = router
            .promote("acme/gh-app", &MigrationPreflight::default(), 400)
            .unwrap();
        assert_eq!(p.stage, ForgeStage::Smithy);
        assert!(!router.allows("acme/gh-app", Tool::Gh, Effect::Read));

        // Reversible step-by-step rollback back to github.
        assert_eq!(router.rollback("acme/gh-app", 500).unwrap().stage, ForgeStage::DualSmithyPrimary);
        assert_eq!(router.rollback("acme/gh-app", 600).unwrap().stage, ForgeStage::DualGithubPrimary);
        assert_eq!(router.rollback("acme/gh-app", 700).unwrap().stage, ForgeStage::Github);
        assert!(router.rollback("acme/gh-app", 800).is_err());
    }
}
