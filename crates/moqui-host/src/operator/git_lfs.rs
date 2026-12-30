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

//! `moqui operator git-lfs`: check the large files (Git LFS objects) of git repositories against what the database has of
//! them, after a restore say, and move to the disk what the database still holds of repositories on disk
//! (docs/interfaces/Git-Hosting.md, "Large files"). The work is the services `check#GitLfsObjects` and
//! `move#GitLfsObjects`: on a serving server it runs there, with none in this process on the runtime's database, as
//! `end-links` does ([`super::end_links`]).

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use moqui_core::context::ExecutionContextFactory;
use moqui_lib::error::Error;
use serde_json::{json, Value};

use super::end_links::{on_script_thread, with_stopped};

/// How long one command works at most, in minutes: the terminal that asked waits for it.
const MINUTES: i64 = 24 * 60;

/// What a request asks.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Ask {
    /// Move, else check.
    moves: bool,
    /// Of one repository, else of all.
    repository_id: Option<String>,
    dry_run: bool,
    /// Check by the sizes alone.
    sizes: bool,
}

impl Ask {
    /// The `action` (`check` or `move`), `repository`, `dry_run` and `sizes` of a request.
    ///
    /// # Errors
    ///
    /// Another action.
    pub(super) fn of(request: &Value) -> Result<Self, Error> {
        let moves = match request["action"].as_str().unwrap_or_default() {
            "check" => false,
            "move" => true,
            _ => return Err(Error::new("name what to do: git-lfs check | git-lfs move")),
        };
        let repository_id = request["repository"].as_str().map(str::trim).unwrap_or_default();
        Ok(Self {
            moves,
            repository_id: (!repository_id.is_empty()).then(|| repository_id.to_string()),
            dry_run: request["dry_run"] == Value::Bool(true),
            sizes: request["sizes"] == Value::Bool(true),
        })
    }
}

/// On the server that serves.
///
/// # Errors
///
/// The build has no git, or the run could not start; what is wrong with a repository is in the answer.
pub(super) fn serving(factory: &Arc<ExecutionContextFactory>, ask: &Ask) -> Result<Value, Error> {
    let (factory, ask) = (Arc::clone(factory), ask.clone());
    on_script_thread(move || run(&factory, &ask))
}

/// With no server running, on the database of the runtime at `runtime`.
///
/// # Errors
///
/// As [`super::end_links::stopped`] and [`serving`].
pub(super) fn stopped(runtime: &Path, framework: &Path, ask: &Ask) -> Result<Value, Error> {
    let ask = ask.clone();
    with_stopped(runtime, framework, !ask.moves || ask.dry_run, move |factory| {
        run(factory, &ask)
    })
}

fn run(factory: &Arc<ExecutionContextFactory>, ask: &Ask) -> Result<Value, Error> {
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    let mut asked = json!({"repositoryId": ask.repository_id, "timeoutMinutes": MINUTES});
    let service = if ask.moves {
        asked["dryRun"] = json!(ask.dry_run);
        "org.moqui.git.GitServices.move#GitLfsObjects"
    } else {
        asked["readContent"] = json!(!ask.sizes);
        "org.moqui.git.GitServices.check#GitLfsObjects"
    };
    let parameters: BTreeMap<String, moqui_lib::object::Value> = match moqui_lib::json::from_json(&asked) {
        moqui_lib::object::Value::Map(map) => map.into_iter().collect(),
        _ => BTreeMap::new(),
    };
    let out = moqui_core::service::sync(service, &parameters);
    let errors = context.message().errors_text();
    context.message().clear();
    let out = out.map_err(|err| Error::new(err.message()))?;
    let results = out.get("results").map(moqui_lib::json::to_json).unwrap_or_default();
    // with no result it is the command that failed; else each repository's line says what is wrong with it
    if !results.is_array() {
        return Err(Error::new(if errors.is_empty() {
            "the command gave no answer, see the log".to_string()
        } else {
            errors.join("; ")
        }));
    }
    Ok(json!({"ok": true, "moved": ask.moves, "dryRun": ask.dry_run, "results": results}))
}

#[cfg(test)]
#[path = "git_lfs_tests.rs"]
mod tests;
