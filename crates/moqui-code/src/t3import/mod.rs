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

//! T3 import (plan 21 §12): a one-way, offline import of a copied T3 state directory and of selected Codex or
//! Claude history exports. Only the person, in the UI, runs it. Every item is keyed by source environment, kind and
//! ID in `AgentImportReceipt`, so a retry reuses what was committed and writes nothing twice.

use std::path::{Path, PathBuf};

pub mod commit;
pub mod state;
pub mod transcript;

pub(crate) const RECEIPT: &str = "moqui.agent.code.AgentImportReceipt";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// Only the person in the UI imports; a run or an API key may not.
    UserOnly,
    /// The caller is not the destination owner.
    Forbidden,
}

/// Why an input path is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathRefusal {
    Escapes,
    Unreadable,
    NotAFile,
    TooLarge,
}

/// Resolve `relative` inside the selected `root`. A path that leaves the root (by `..` or a link), is not a regular
/// file, or is over `max_bytes` is refused.
///
/// # Errors
///
/// The reason the path is refused.
pub fn checked_path(root: &Path, relative: &str, max_bytes: u64) -> Result<PathBuf, PathRefusal> {
    let root = root.canonicalize().map_err(|_| PathRefusal::Unreadable)?;
    let path = root
        .join(relative)
        .canonicalize()
        .map_err(|_| PathRefusal::Unreadable)?;
    if !path.starts_with(&root) {
        return Err(PathRefusal::Escapes);
    }
    let meta = std::fs::metadata(&path).map_err(|_| PathRefusal::Unreadable)?;
    if !meta.is_file() {
        return Err(PathRefusal::NotAFile);
    }
    if meta.len() > max_bytes {
        return Err(PathRefusal::TooLarge);
    }
    Ok(path)
}

/// Keep only settings this server knows, with valid values. Every other key (credentials, auth state, provider
/// environment) is dropped and reported by name only, never by value.
#[must_use]
pub fn sanitize_settings(
    source: &serde_json::Map<String, serde_json::Value>,
) -> (serde_json::Map<String, serde_json::Value>, Vec<String>) {
    let known = crate::settings::client_settings();
    let mut kept = serde_json::Map::new();
    let mut dropped = Vec::new();
    for (key, value) in source {
        let ok = known.contains_key(key) && crate::settings::check(crate::settings::Kind::Client, key, value).is_ok();
        if ok {
            kept.insert(key.clone(), value.clone());
        } else {
            dropped.push(key.clone());
        }
    }
    dropped.sort();
    (kept, dropped)
}

#[cfg(test)]
#[path = "t3import_tests.rs"]
mod tests;
