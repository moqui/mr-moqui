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

//! The services of `org.moqui.git.GitServices` for the large files of repositories: `check#GitLfsObjects` and
//! `move#GitLfsObjects` ([`crate::lfs_care`]). Guide: `docs/interfaces/Git-Hosting.md`, Large files.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use moqui_lib::object::Value;

use super::hosting::{allowed, may_unrecorded, none, Out, Parameters};
use super::{add_caught, add_error, flag, internal_call, number, out, provider_and_id, text};
use crate::lfs_care::Found;
use crate::values::{map, opt_text};
use crate::GitProvider;
use moqui_core::entity::EntityFacade;
use moqui_core::rust_service;

pub(crate) fn register(map: &mut BTreeMap<&'static str, moqui_core::extension::RustServiceFn>) -> Result<(), String> {
    rust_service!(map, check_lfs_objects)?;
    rust_service!(map, move_lfs_objects)?;
    Ok(())
}

/// The repository of the call, for a user with the right `action` on it, or `None` in it for all of them, which only
/// the server's own call asks for.
fn asked(parameters: &Parameters, action: &str) -> Option<(GitProvider, Option<String>)> {
    if text(parameters, "repositoryId").is_some() {
        return allowed(parameters, action).map(|(provider, id)| (provider, Some(id)));
    }
    let (provider, _) = provider_and_id(parameters, false)?;
    if !internal_call() {
        add_error("repositoryId is required");
        return None;
    }
    Some((provider, None))
}

fn deadline(parameters: &Parameters) -> Instant {
    let minutes = u64::try_from(number(parameters, "timeoutMinutes", 60).max(1)).unwrap_or(60);
    Instant::now() + Duration::from_secs(minutes * 60)
}

fn long(value: u64) -> Value {
    Value::I64(i64::try_from(value).unwrap_or(i64::MAX))
}

fn oids(found: &Found) -> Value {
    Value::List(found.oids.iter().map(Value::string).collect())
}

/// `check#GitLfsObjects`. Out: `results`, a Map per repository.
fn check_lfs_objects(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    let Some((provider, id)) = asked(parameters, "update") else {
        return none();
    };
    // which objects are there is told to who administers the repository: some are of merge requests that others do not see
    let named = internal_call() || id.as_deref().is_some_and(|id| may_unrecorded(id, "delete"));
    let oids = |found: &Found| if named { oids(found) } else { Value::Null };
    let read = text(parameters, "readContent").is_none() || flag(parameters, "readContent");
    let checks = match provider.check_lfs(id.as_deref(), read, deadline(parameters)) {
        Ok(checks) => checks,
        Err(err) => {
            add_caught(err.message(), &err);
            return none();
        }
    };
    let mut results = Vec::with_capacity(checks.len());
    for (repository_id, check) in checks {
        let mut entries = vec![("repositoryId", Value::string(&repository_id))];
        match check {
            Ok(check) => {
                if check.missing.count + check.damaged.count + check.unreadable.count > 0 {
                    add_error(format!(
                        "git repository {repository_id}: {} large files are missing, {} are damaged and {} could not be read",
                        check.missing.count, check.damaged.count, check.unreadable.count
                    ));
                }
                entries.extend([
                    ("checkedCount", long(check.checked.count)),
                    ("checkedBytes", long(check.checked.bytes)),
                    ("missingCount", long(check.missing.count)),
                    ("missingBytes", long(check.missing.bytes)),
                    ("missingOidList", oids(&check.missing)),
                    ("damagedCount", long(check.damaged.count)),
                    ("damagedBytes", long(check.damaged.bytes)),
                    ("damagedOidList", oids(&check.damaged)),
                    ("unreadableCount", long(check.unreadable.count)),
                    ("unreadableBytes", long(check.unreadable.bytes)),
                    ("unreadableOidList", oids(&check.unreadable)),
                    ("notRecordedCount", long(check.not_recorded.count)),
                    ("notRecordedBytes", long(check.not_recorded.bytes)),
                    ("notRecordedOidList", oids(&check.not_recorded)),
                    ("notNeededCount", long(check.not_needed.count)),
                    ("notNeededBytes", long(check.not_needed.bytes)),
                    ("inDatabaseCount", long(check.in_database.count)),
                    ("inDatabaseBytes", long(check.in_database.bytes)),
                    ("inDatabaseOidList", oids(&check.in_database)),
                    ("stopped", opt_text(check.stopped.as_deref().unwrap_or_default())),
                ]);
            }
            Err(err) => {
                add_caught(format!("git repository {repository_id}: {}", err.message()), &err);
                entries.push(("error", Value::string(err.message())));
            }
        }
        results.push(map(entries));
    }
    Ok(out([("results", Value::List(results))]))
}

/// `move#GitLfsObjects`. Out: `results`, a Map per repository.
fn move_lfs_objects(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    let Some((provider, id)) = asked(parameters, "delete") else {
        return none();
    };
    let moves = match provider.move_lfs(id.as_deref(), flag(parameters, "dryRun"), deadline(parameters)) {
        Ok(moves) => moves,
        Err(err) => {
            add_caught(err.message(), &err);
            return none();
        }
    };
    let mut results = Vec::with_capacity(moves.len());
    for (repository_id, moved) in moves {
        let mut entries = vec![("repositoryId", Value::string(&repository_id))];
        match moved {
            Ok(report) => {
                if report.failed.count > 0 {
                    add_error(format!(
                        "git repository {repository_id}: {} large files were not moved to the disk (the log says why)",
                        report.failed.count
                    ));
                }
                if report.moved.count > 0 {
                    tracing::info!(
                        repository = %repository_id,
                        "move#GitLfsObjects: {} large files, {} bytes",
                        report.moved.count,
                        report.moved.bytes
                    );
                }
                entries.extend([
                    ("movedCount", long(report.moved.count)),
                    ("movedBytes", long(report.moved.bytes)),
                    ("failedCount", long(report.failed.count)),
                    ("failedBytes", long(report.failed.bytes)),
                    ("failedOidList", oids(&report.failed)),
                    ("stopped", opt_text(report.stopped.as_deref().unwrap_or_default())),
                ]);
            }
            Err(err) => {
                add_caught(format!("git repository {repository_id}: {}", err.message()), &err);
                entries.push(("error", Value::string(err.message())));
            }
        }
        results.push(map(entries));
    }
    Ok(out([("results", Value::List(results))]))
}
