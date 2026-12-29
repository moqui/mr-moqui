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

//! The known issues that a release carries (`runtime/components/base/framework/docs/Upstream.json`): the numbers and
//! titles of the project's open issues, read with the GitHub CLI, so that a finding of a self audit that is like one
//! becomes an addition to it (docs/ai/Self-Audit.md).

use std::path::Path;

use serde_json::{json, Value};

pub const FILE: &str = "runtime/components/base/framework/docs/Upstream.json";
/// The most issues that a release carries.
const LIMIT: &str = "1000";

/// Reads the open issues of `repository` (owner/name) into the file, and says how many there are.
///
/// # Errors
///
/// Returns an error when `gh` does not answer or the file does not read or write.
pub fn run(root: &Path, repository: &str) -> Result<String, String> {
    let answer = crate::cmd::run(
        root,
        "gh",
        &[
            "issue",
            "list",
            "--repo",
            repository,
            "--state",
            "open",
            "--limit",
            LIMIT,
            "--json",
            "number,title",
        ],
    )?;
    if !answer.ok {
        return Err(format!("gh issue list: {}", answer.error_text()));
    }
    let path = root.join(FILE);
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let (text, count) = with_issues(&text, &answer.stdout)?;
    std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(format!("Wrote {count} known issues of {repository} to {FILE}\n"))
}

/// The file's text with these issues in place of its own, in the order of their numbers, and how many there are.
fn with_issues(file: &str, issues: &str) -> Result<(String, usize), String> {
    let mut file: Value = serde_json::from_str(file).map_err(|e| format!("{FILE}: {e}"))?;
    let issues: Vec<Value> = serde_json::from_str(issues).map_err(|e| format!("the answer of gh: {e}"))?;
    let mut known: Vec<(u64, String)> = issues
        .iter()
        .filter_map(|issue| Some((issue["number"].as_u64()?, issue["title"].as_str()?.trim().to_string())))
        .collect();
    known.sort();
    let count = known.len();
    file["issues"] = known
        .into_iter()
        .map(|(number, title)| json!({"number": number, "title": title}))
        .collect();
    let text = serde_json::to_string_pretty(&file).map_err(|e| e.to_string())?;
    Ok((text + "\n", count))
}

#[cfg(test)]
#[path = "known_issues_tests.rs"]
mod tests;
