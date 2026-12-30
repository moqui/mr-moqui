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

//! The account rules (plan 18 §1, D24): a harness runs on an API key only. No subscription sign-in exists.
//!
//! | Rule | Where it holds |
//! |---|---|
//! | Only API account kinds exist | [`AccountKind`] has one value; [`AccountKind::parse`] refuses all other names. |
//! | No subscription token reaches a harness | [`check_launch`] runs first in `ProcessHost::spawn`, for each launch. |
//! | No subscription sign-in file is in an account home | [`check_launch`] refuses the launch when one exists. |
//!
//! The check is in the host, not in the drivers, so a new driver cannot skip it. It reads names, value prefixes and
//! file existence only. It never reads a credential file.

use std::path::{Path, PathBuf};

use crate::host::LaunchSpec;

/// Variables that carry a subscription sign-in.
pub const SUBSCRIPTION_ENV: &[&str] = &["CLAUDE_CODE_OAUTH_TOKEN"];

/// Value prefixes of subscription tokens. A key with one of these is refused under any variable name.
pub const SUBSCRIPTION_PREFIXES: &[&str] = &["sk-ant-oat"];

/// The kinds of account a harness can run on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountKind {
    /// A provider API key that the issuer gives.
    ApiKey,
}

impl AccountKind {
    pub const ALL: [AccountKind; 1] = [AccountKind::ApiKey];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::ApiKey => "api_key",
        }
    }

    /// The kind of `name`. `subscription_local` and all other names are refused.
    ///
    /// # Errors
    ///
    /// When `name` is not an API account kind.
    pub fn parse(name: &str) -> Result<Self, String> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.name() == name)
            .ok_or_else(|| format!("account kind {name} does not exist: a harness runs on an API key only"))
    }
}

/// Refuse a launch that would give a harness a subscription sign-in.
///
/// # Errors
///
/// The reason, when a variable, a passed name or an account home file carries a subscription sign-in.
pub fn check_launch(spec: &LaunchSpec) -> Result<(), String> {
    for (name, value) in &spec.env {
        if SUBSCRIPTION_ENV.contains(&name.as_str()) {
            return Err(format!(
                "{name} is a subscription sign-in: a harness runs on an API key only"
            ));
        }
        if SUBSCRIPTION_PREFIXES
            .iter()
            .any(|prefix| value.trim().starts_with(prefix))
        {
            return Err(format!(
                "{name} holds a subscription token: a harness runs on an API key only"
            ));
        }
    }
    for pass in &spec.pass_env {
        let covers = |name: &&&str| match pass.strip_suffix('*') {
            Some(prefix) => name.starts_with(prefix),
            None => **name == *pass,
        };
        if let Some(name) = SUBSCRIPTION_ENV.iter().find(covers) {
            return Err(format!("the launch passes {name}, a subscription sign-in"));
        }
    }
    for file in sign_in_files(spec) {
        if file.exists() {
            return Err(format!(
                "{} is a subscription sign-in file: remove it from the account home",
                file.display()
            ));
        }
    }
    Ok(())
}

/// The files a harness keeps a subscription sign-in in, under the homes the launch sets.
fn sign_in_files(spec: &LaunchSpec) -> Vec<PathBuf> {
    let var = |key: &str| {
        spec.env
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| Path::new(value).to_path_buf())
    };
    let mut files = Vec::new();
    if let Some(home) = var("HOME") {
        files.push(home.join(".claude/.credentials.json"));
        files.push(home.join(".codex/auth.json"));
    }
    if let Some(dir) = var("CLAUDE_CONFIG_DIR") {
        files.push(dir.join(".credentials.json"));
    }
    if let Some(dir) = var("CODEX_HOME") {
        files.push(dir.join("auth.json"));
    }
    files
}

#[cfg(test)]
#[path = "account_tests.rs"]
mod tests;
