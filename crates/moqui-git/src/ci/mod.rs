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

//! The CI engine (plans/Dogfood.md §8 and F7, F8; docs/interfaces/Pipelines.md). A pipeline is `ci.xml` at a repository's
//! root ([`file`]), or the built-in one of a component repository ([`builtin`]). gitECA rules and the merge request
//! events queue runs ([`queue`]), each job of a run a `GitJobRun` planned from the file ([`plan`]). A job never runs on
//! the server: the engine ([`engine`]) starts a container through the pool's host type ([`driver`]) or leaves the job
//! for a registered runner ([`registered`]), and the runner (`moqui ci-run`, [`runner`]) talks to the runner REST
//! ([`runner_http`]) with a job token ([`token`]) that also reads the repository at the job's commit. What an untrusted
//! run may have is decided in [`trust`]. A deployment ([`deploy`]) runs an environment's pipeline with the deploy event
//! and posts an attestation of the passed run ([`attest`]) to its target. The application's services are in
//! [`service`].

use std::collections::BTreeMap;

use moqui_lib::object::{is_empty, to_plain_string, Value};

use moqui_core::context::{Error, ExecutionContext};
use moqui_core::entity::{EntityFacade, EntityValue};

pub mod artifact;
pub mod attest;
pub mod builtin;
pub mod changes;
pub mod deploy;
pub mod driver;
pub mod engine;
pub mod file;
pub mod junit;
pub(crate) mod location;
pub mod log;
pub mod plan;
pub mod queue;
pub mod registered;
pub mod runner;
pub mod runner_http;
pub mod service;
pub mod status;
pub mod token;
pub mod trust;

pub(crate) const PIPELINE_RUN: &str = "moqui.resource.GitPipelineRun";
pub(crate) const JOB_RUN: &str = "moqui.resource.GitJobRun";
pub(crate) const JOB_STEP: &str = "moqui.resource.GitJobStep";
pub(crate) const LOG_CHUNK: &str = "moqui.resource.GitRunLogChunk";
pub(crate) const RUN_ARTIFACT: &str = "moqui.resource.GitRunArtifact";
pub(crate) const TEST_FAILURE: &str = "moqui.resource.GitRunTestFailure";
pub(crate) const CI_SECRET: &str = "moqui.resource.GitCiSecret";
pub(crate) const CI_SECRET_USE: &str = "moqui.resource.GitCiSecretUse";
pub(crate) const CI_ENVIRONMENT: &str = "moqui.resource.GitCiEnvironment";
pub(crate) const RUNNER_POOL: &str = "moqui.resource.GitRunnerPool";
pub(crate) const RUNNER: &str = "moqui.resource.GitRunner";
pub(crate) const RUNNER_USAGE: &str = "moqui.resource.GitRunnerUsage";
pub(crate) const DEPLOYMENT: &str = "moqui.resource.GitDeployment";
pub(crate) const MERGE_REQUEST: &str = "moqui.resource.GitMergeRequest";

/// The word of a status: what the engine, its runners, a pipeline file and an outside reader call it. The rows of a
/// pipeline run, a job and a deployment hold a `StatusItem`'s id, named for it (`GciRunning`, `GdpWaitingPipeline`), whose
/// `statusCode` is the word; a runner and a step hold the word alone (`statusCode`).
const STATUS_PREFIXES: [(&str, &str); 3] = [(PIPELINE_RUN, "Gci"), (JOB_RUN, "Gci"), (DEPLOYMENT, "Gdp")];

/// The field an entity of the engine keeps its status in.
pub(crate) fn status_field(entity_name: &str) -> &'static str {
    if matches!(entity_name, RUNNER | JOB_STEP) {
        "statusCode"
    } else {
        "statusId"
    }
}

/// The value of [`status_field`] for a word: the `StatusItem`'s id, or the word. An id stays as it is.
pub(crate) fn status_value(entity_name: &str, word: impl AsRef<str>) -> Value {
    let word = word.as_ref();
    let prefix = STATUS_PREFIXES.iter().find(|(name, _)| *name == entity_name);
    let Some((_, prefix)) = prefix.filter(|(_, prefix)| !word.starts_with(prefix)) else {
        return Value::string(word);
    };
    let mut id = (*prefix).to_string();
    for part in word.split('-') {
        let mut letters = part.chars();
        id.extend(letters.next().map(|first| first.to_ascii_uppercase()));
        id.push_str(letters.as_str());
    }
    Value::string(id)
}

/// The word of a `statusId` of the engine; another entity's id stays as it is.
pub(crate) fn status_word(id: &str) -> String {
    let Some(name) = ["Gci", "Gdp"].iter().find_map(|prefix| id.strip_prefix(prefix)) else {
        return id.to_string();
    };
    let mut word = String::new();
    for letter in name.chars() {
        if letter.is_ascii_uppercase() && !word.is_empty() {
            word.push('-');
        }
        word.push(letter.to_ascii_lowercase());
    }
    word
}

/// The status of a row of the engine as its word: `statusId` by [`status_word`], or a `statusCode`.
pub(crate) fn word_of(row: &EntityValue) -> Option<String> {
    field(row, "statusId")
        .map(|id| status_word(&id))
        .or_else(|| field(row, "statusCode"))
}

/// `fields` as an entity keeps them: a `("statusId", word)` under [`status_field`] with its [`status_value`].
fn kept<'a>(entity_name: &str, fields: Vec<(&'a str, Value)>) -> Vec<(&'a str, Value)> {
    fields
        .into_iter()
        .map(|(name, value)| match (name, value.as_str()) {
            ("statusId", Some(word)) => (status_field(entity_name), status_value(entity_name, word)),
            _ => (name, value),
        })
        .collect()
}

/// The states a job or a run ends in.
pub(crate) const ENDED: [&str; 5] = ["success", "failure", "error", "cancelled", "skipped"];

/// The services of the engine: the application's ([`service`]), the jobs' ([`engine`]), the drivers' ([`driver`]).
pub(crate) fn register(map: &mut BTreeMap<&'static str, moqui_core::extension::RustServiceFn>) -> Result<(), String> {
    service::register(map)?;
    driver::register(map)
}

/// An attribute of the conf's `git-ci` element, `${}` expanded and trimmed; empty when it is left out.
pub(crate) fn setting(name: &str) -> String {
    ExecutionContext::with_current(|ec| ec.factory().conf_setting("git-ci", name)).unwrap_or_default()
}

/// [`setting`] as a positive number, else `default`.
pub(crate) fn number_setting(name: &str, default: u64) -> u64 {
    setting(name)
        .parse::<u64>()
        .ok()
        .filter(|number| *number > 0)
        .unwrap_or(default)
}

/// What a pipeline file may hold on this server.
pub(crate) fn limits() -> file::Limits {
    let default = file::Limits::default();
    let number = |name: &str, default: usize| usize::try_from(number_setting(name, default as u64)).unwrap_or(default);
    let small = |name: &str, default: u32| u32::try_from(number_setting(name, u64::from(default))).unwrap_or(default);
    file::Limits {
        max_bytes: number("max-file-bytes", default.max_bytes),
        max_pipelines: number("max-pipelines", default.max_pipelines),
        max_jobs: number("max-jobs", default.max_jobs),
        max_matrix: number("max-matrix", default.max_matrix),
        max_steps: number("max-steps", default.max_steps),
        max_timeout_minutes: small("max-timeout-minutes", default.max_timeout_minutes),
        default_timeout_minutes: small("default-timeout-minutes", default.default_timeout_minutes),
        max_fetch_depth: small("max-fetch-depth", default.max_fetch_depth),
        max_services: number("max-services", default.max_services),
    }
}

pub(crate) fn field(row: &EntityValue, name: &str) -> Option<String> {
    row.get(name)
        .filter(|value| !is_empty(value))
        .map(to_plain_string)
        .filter(|text| !text.trim().is_empty())
}

pub(crate) fn field_value(row: &EntityValue, name: &str) -> Value {
    row.get(name).cloned().unwrap_or(Value::Null)
}

pub(crate) fn is_yes(row: &EntityValue, name: &str) -> bool {
    field(row, name).as_deref() == Some("Y")
}

/// A runner pool that takes jobs: `disabled` not Y (empty is enabled; the services' `enabled`, inverted).
pub(crate) fn pool_enabled(pool: &EntityValue) -> bool {
    !is_yes(pool, "disabled")
}

/// The condition of a runner pool that takes jobs, as [`pool_enabled`].
pub(crate) fn pool_enabled_condition() -> moqui_core::entity::Condition {
    use moqui_core::entity::Condition;
    Condition::or(vec![
        Condition::is_null("disabled"),
        Condition::not_equals("disabled", Value::string("Y")),
    ])
}

pub(crate) fn long(row: &EntityValue, name: &str) -> Option<i64> {
    field(row, name).and_then(|text| text.split('.').next().and_then(|whole| whole.parse().ok()))
}

/// A date field in milliseconds.
pub(crate) fn millis(row: &EntityValue, name: &str) -> Option<i64> {
    match moqui_lib::object::basic_convert(row.get(name)?, "Timestamp").value {
        Value::Timestamp(stamp) => Some(stamp.as_millisecond()),
        _ => None,
    }
}

pub(crate) fn now_millis() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

pub(crate) fn opt(value: Option<String>) -> Value {
    value.map_or(Value::Null, Value::string)
}

pub(crate) fn yes_no(value: bool) -> Value {
    Value::string(if value { "Y" } else { "N" })
}

pub(crate) fn int(value: i64) -> Value {
    Value::I64(value)
}

/// The row of `entity_name` whose key field `key` is `id`.
pub(crate) fn one(entity: &EntityFacade, entity_name: &str, key: &str, id: &str) -> Result<Option<EntityValue>, Error> {
    Ok(entity.find(entity_name)?.eq(key, Value::string(id)).one()?)
}

/// Set fields of the row of `entity_name` whose key field `key` is `id`, when `status` is still its `statusId`
/// (any when `None`). Whether a row changed: a claim another worker made first gives false.
///
/// With a `status` this is one conditional `UPDATE ... WHERE key = ? AND statusId = ?` in the caller's transaction,
/// whose row count says whether it applied, so two members (or two threads) that move the same row from one state
/// never both do (docs/interfaces/Pipelines.md, "The engine"): a read and an update by key, as `update_all` makes,
/// let both through. The audit log of `statusId` is written as an entity update writes it.
pub(crate) fn set_fields(
    entity: &EntityFacade,
    entity_name: &str,
    key: &str,
    id: &str,
    status: Option<&str>,
    fields: Vec<(&str, Value)>,
) -> Result<bool, Error> {
    let fields = kept(entity_name, fields);
    let Some(status) = status.filter(|_| !entity.sim_active()) else {
        let mut find = entity.find(entity_name)?.eq(key, Value::string(id));
        if let Some(status) = status {
            find = find.eq(status_field(entity_name), status_value(entity_name, status));
        }
        let changed = find.update_all(fields.into_iter().map(|(name, value)| (name.to_string(), value)))?;
        return Ok(changed > 0);
    };
    let changed = update_when(entity, entity_name, key, id, status, &fields, Commit::Caller)?;
    if changed {
        audit_status(entity, entity_name, id, status, &fields);
    }
    Ok(changed)
}

pub(crate) use crate::conditional::Commit;

/// `UPDATE entity SET fields, lastUpdatedStamp WHERE key = id AND statusId = status`: whether the row changed.
pub(crate) fn update_when(
    entity: &EntityFacade,
    entity_name: &str,
    key: &str,
    id: &str,
    status: &str,
    fields: &[(&str, Value)],
    commit: Commit,
) -> Result<bool, Error> {
    let condition = moqui_core::entity::Condition::and(vec![
        moqui_core::entity::Condition::equals(key, Value::string(id)),
        moqui_core::entity::Condition::equals(status_field(entity_name), status_value(entity_name, status)),
    ]);
    let fields = kept(entity_name, fields.to_vec());
    Ok(crate::conditional::update_where(entity, entity_name, &fields, &condition, commit)? > 0)
}

/// The audit log of a `statusId` a conditional update moved from `was`, when the entity audits it (as
/// `EntityAuditLog` rows an entity update writes). A failure is logged: the move itself is made.
pub(crate) fn audit_status(entity: &EntityFacade, entity_name: &str, id: &str, was: &str, fields: &[(&str, Value)]) {
    let fields = kept(entity_name, fields.to_vec());
    let Some((_, new)) = fields.iter().find(|(name, _)| *name == "statusId") else {
        return;
    };
    if entity.flags().disable_audit_log {
        return;
    }
    let audited = entity
        .with_entity(entity_name, |definition, _, _| {
            Ok(definition
                .field("statusId")
                .is_some_and(|field| matches!(field.enable_audit_log.as_deref(), Some("true" | "update"))))
        })
        .unwrap_or(false);
    if !audited {
        return;
    }
    let written = (|| -> Result<(), Error> {
        let mut row = EntityValue::make(entity, "moqui.entity.EntityAuditLog")?;
        row.set_sequenced_id_primary(entity)?;
        row.set("changedEntityName", Value::string(entity_name));
        row.set("changedFieldName", Value::string("statusId"));
        row.set("pkPrimaryValue", Value::string(id));
        row.set("oldValueText", status_value(entity_name, was));
        row.set("newValueText", Value::string(to_plain_string(new)));
        row.set("changedDate", moqui_core::user::now_value());
        if let Some(user_id) = moqui_core::user::current_user_id().ok().flatten() {
            row.set("changedByUserId", Value::string(user_id));
        }
        row.create(entity)?;
        Ok(())
    })();
    if let Err(err) = written {
        tracing::warn!(
            entity = entity_name,
            id,
            "the audit log of a status move was not written: {err}"
        );
    }
}

/// Run `body`, a call whose errors in the message facade are its answer: the errors it left are taken from the facade
/// (those before it stay) and are its error when it gave none, or are added to the one it gave.
pub(crate) fn with_errors_taken<T>(body: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
    let mark = ExecutionContext::with_current(|ec| ec.message().error_mark());
    let outcome = body();
    let errors = mark
        .and_then(|mark| ExecutionContext::with_current(|ec| ec.message().take_errors_since(mark)))
        .unwrap_or_default();
    match outcome {
        Ok(_) if !errors.is_empty() => Err(Error::new(errors.join("\n"))),
        // the facade's errors are the service's own words: kept with the failure, not dropped
        Err(err) if !errors.is_empty() => {
            let message = err.message().to_string();
            let mut lines: Vec<String> = errors.into_iter().filter(|error| *error != message).collect();
            lines.insert(0, message);
            Err(Error::new(lines.join("\n")))
        }
        outcome => outcome,
    }
}

/// Call the service the conf names, with authorization disabled, as the LFS upload check is called. `None` when no
/// service is named. Its errors are its answer, not left in the message facade ([`with_errors_taken`]).
pub(crate) fn call_hook(
    conf_name: &str,
    parameters: BTreeMap<String, Value>,
) -> Option<Result<BTreeMap<String, Value>, Error>> {
    let name = setting(conf_name);
    if name.is_empty() {
        return None;
    }
    let options = moqui_core::service::call::CallOptions {
        disable_authz: true,
        ..moqui_core::service::call::CallOptions::default()
    };
    Some(with_errors_taken(|| {
        moqui_core::service::call::sync_checked(&name, &parameters, &options)
    }))
}

pub(crate) fn parameters(entries: impl IntoIterator<Item = (&'static str, Value)>) -> BTreeMap<String, Value> {
    entries
        .into_iter()
        .map(|(key, value)| (key.to_string(), value))
        .collect()
}

/// Remove what the engine keeps of a repository: its runs with their jobs, steps, log chunks, failed tests, uploads
/// and usage, its secrets, environments, deployments and schedules. The jobs that have not ended are stopped first
/// (their tokens go with their rows, their containers are removed, their runners freed); no status is written, the
/// repository's go with it. For `delete#GitRepository`, in its transaction, and `delete#RepositoryRuns`. A fork's
/// runs are its own: the runs of a merge request from it are its target's, and stay. The count of runs removed.
pub(crate) fn delete_repository_rows(entity: &EntityFacade, repository_id: &str) -> Result<usize, Error> {
    let _rows = crate::rows_guard();
    if !entity.table_ready(PIPELINE_RUN) {
        return Ok(0);
    }
    let runs = entity
        .find(PIPELINE_RUN)?
        .eq("repositoryId", Value::string(repository_id))
        .list()?;
    for run in runs.iter() {
        let Some(run_id) = field(run, "pipelineRunId") else {
            continue;
        };
        let jobs = entity
            .find(JOB_RUN)?
            .eq("pipelineRunId", Value::string(&run_id))
            .list()?;
        for job in jobs.iter() {
            let Some(job_id) = field(job, "gitJobRunId") else {
                continue;
            };
            if word_of(job).is_some_and(|status| !ENDED.contains(&status.as_str())) {
                engine::release(entity, job);
            }
            for entity_name in [JOB_STEP, LOG_CHUNK, TEST_FAILURE, RUN_ARTIFACT, RUNNER_USAGE] {
                entity
                    .find(entity_name)?
                    .eq("gitJobRunId", Value::string(&job_id))
                    .delete_all()?;
            }
            job.delete(entity)?;
        }
        run.delete(entity)?;
    }
    // a secret's last use (GitCiSecretUse) is keyed by the secret: removed before the secrets
    let secret_ids: Vec<String> = entity
        .find(CI_SECRET)?
        .eq("repositoryId", Value::string(repository_id))
        .select_field("secretId")
        .list()?
        .iter()
        .filter_map(|row| field(row, "secretId"))
        .collect();
    for chunk in secret_ids.chunks(500) {
        entity
            .find(CI_SECRET_USE)?
            .condition(moqui_core::entity::Condition::is_in(
                "secretId",
                chunk.iter().map(Value::string).collect(),
            ))
            .delete_all()?;
    }
    for entity_name in [RUN_ARTIFACT, CI_SECRET, DEPLOYMENT, CI_ENVIRONMENT, queue::SCHEDULE] {
        entity
            .find(entity_name)?
            .eq("repositoryId", Value::string(repository_id))
            .delete_all()?;
    }
    Ok(runs.len())
}

#[cfg(test)]
#[path = "claim_tests.rs"]
mod claim_tests;

#[cfg(test)]
#[path = "safety_tests.rs"]
mod safety_tests;
