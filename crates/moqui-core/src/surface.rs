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

//! The role report of a running node, `moqui operator surface` (plans/archive/Sealed-Secrets.md §3.9 item 6, S12): what is
//! built in, what is bound, what is enabled, which key files lie on disk and who holds a privileged group, for an
//! operator to compare with what the node's role needs.

use std::path::{Path, PathBuf};

use serde_json::{json, Value as Json};

use crate::context::ExecutionContextFactory;

/// A key file found on disk: its path under the runtime directory and what it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyFile {
    pub path: String,
    pub what: &'static str,
}

/// The report of `factory`'s node: `package`, `features` and `notBuilt` (what the build has and leaves out),
/// `listeners` (the System listener rows, [`crate::listeners::rows`]), `integrations` (each `{name, state, detail}` of
/// the startup report), `keyFiles` (each `{path, what}`, [`key_files`]), `envSecrets` (the names of secrets set in
/// `runtime/.env`, never a value) and `privilegedAccounts` (each `{userGroupId, userId, username}`); a part that cannot
/// be read is an `errors` entry naming it, and the rest are still given.
#[must_use]
pub fn report(factory: &ExecutionContextFactory) -> Json {
    let mut errors = Vec::new();
    let sections = crate::startup::report(factory).sections();
    let integrations: Vec<Json> = sections
        .integrations
        .iter()
        .map(|entry| json!({"name": entry.name, "state": entry.state.word(), "detail": entry.state.detail()}))
        .collect();
    let runtime = factory.runtime_dir();
    let key_files: Vec<Json> = key_files(runtime)
        .into_iter()
        .map(|found| json!({"path": found.path, "what": found.what}))
        .collect();
    let privileged: Vec<Json> = match crate::service::privileged_members(factory) {
        Ok(members) => members
            .into_iter()
            .map(|(group, user_id, username)| json!({"userGroupId": group, "userId": user_id, "username": username}))
            .collect(),
        Err(err) => {
            errors.push(format!("privileged accounts: {err}"));
            Vec::new()
        }
    };
    json!({
        "package": crate::build_info::package(),
        "features": crate::build_info::features(),
        "notBuilt": sections.not_built,
        "listeners": crate::listeners::rows(factory, None),
        "integrations": integrations,
        "keyFiles": key_files,
        "envSecrets": env_secrets(runtime),
        "privilegedAccounts": privileged,
        "errors": errors,
    })
}

/// The key files under `runtime`: a TLS private key in `cert/` (`privkey.pem`, which ACME wrote before its keys were
/// served from their rows, or an operator's `*.key`), a cluster member's edge link key file `db/edge_member_key`,
/// and loose `*-private-key.pem` files in `conf/` or `classes/`. Each is a usable key on disk, against
/// plans/archive/Sealed-Secrets.md §3.1; its secret belongs in the seal's store. Sorted by path.
#[must_use]
pub fn key_files(runtime: &Path) -> Vec<KeyFile> {
    let mut found = Vec::new();
    let mut certs = Vec::new();
    collect_files(&runtime.join("cert"), &mut certs);
    for path in certs {
        let name = path.file_name().and_then(|name| name.to_str()).unwrap_or_default();
        let what = if name == "privkey.pem" || name.ends_with("-key.pem") || name.ends_with("_key.pem") {
            "TLS private key"
        } else if name.ends_with(".key") {
            "TLS private key (an operator's)"
        } else {
            continue;
        };
        found.push(KeyFile {
            path: shown(runtime, &path),
            what,
        });
    }
    let edge = runtime.join("db/edge_member_key");
    if edge.is_file() {
        found.push(KeyFile {
            path: shown(runtime, &edge),
            what: "edge link key of this cluster member",
        });
    }
    // Retired integrations can leave keys behind on upgraded installations. Report names only.
    for dir in ["conf", "classes"] {
        let Ok(entries) = std::fs::read_dir(runtime.join(dir)) else {
            continue;
        };
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().ends_with("-private-key.pem") && entry.path().is_file() {
                found.push(KeyFile {
                    path: shown(runtime, &entry.path()),
                    what: "private key",
                });
            }
        }
    }
    found.sort_by(|left, right| left.path.cmp(&right.path));
    found
}

/// The names of the conf secrets `runtime/.env` sets, sorted: a server that keeps its secrets in the seal has none
/// (plans/archive/Sealed-Secrets.md S4). Never a value.
#[must_use]
pub fn env_secrets(runtime: &Path) -> Vec<String> {
    let path = runtime.join(".env");
    if !path.is_file() {
        return Vec::new();
    }
    let mut names: Vec<String> = crate::context::conf_env::candidates(Some(&path))
        .into_iter()
        .filter(|(name, _, source)| {
            *source == crate::context::conf_env::Source::DotEnv && crate::context::conf_env::env_name_secret(name)
        })
        .map(|(name, _, _)| name)
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// Every file under `dir`, recursively; a directory that cannot be read is left out.
fn collect_files(dir: &Path, into: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => collect_files(&path, into),
            Ok(kind) if kind.is_file() => into.push(path),
            _ => {}
        }
    }
}

/// `path` relative to `runtime` when it is under it, with `/` separators.
fn shown(runtime: &Path, path: &Path) -> String {
    path.strip_prefix(runtime)
        .unwrap_or(path)
        .components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(test)]
#[path = "surface_tests.rs"]
mod tests;
