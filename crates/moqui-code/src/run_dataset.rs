/*
 * This software is in the public domain under CC0 1.0 Universal plus a
 * Grant of Patent License.
 */

//! Canonical long-term Run Output Dataset storage (`AgentRunRecord` + `AgentRunOutput`).
//! Stores direct agent outputs, manifests, patches, and final deliverable pointers once per run,
//! rejecting regenerable heavy build-cache paths.

use std::collections::HashSet;

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use crate::support::{in_tx, int_of, iso, millis_of, now_millis, stamp, text_of};

const RUN_RECORD: &str = "moqui.agent.code.AgentRunRecord";
const RUN_OUTPUT: &str = "moqui.agent.code.AgentRunOutput";

const BLOCKED_SEGMENTS: &[&str] = &[
    "target",
    "node_modules",
    "incremental",
    "deps",
    "execwartmp",
    "mysql-data",
    "mysql-seeded",
    "mysql-clean",
    "mysql-data-clean",
    "mysql-shared",
    "runtime-candidate",
    ".git",
];

const BLOCKED_SUFFIXES: &[&str] = &[".rlib", ".rmeta", ".o", ".a", ".d", "-unsigned.apk"];

/// Returns true when `relative_path` points to regenerable build or runtime weight that must not
/// enter the long-term run output dataset.
#[must_use]
pub fn is_blocked_heavy_path(relative_path: &str) -> bool {
    let normalized = relative_path.replace('\\', "/");
    let lower = normalized.to_ascii_lowercase();
    for segment in lower.split('/') {
        if segment.is_empty() {
            continue;
        }
        if BLOCKED_SEGMENTS.contains(&segment)
            || segment.starts_with("binlog.")
            || segment == "input.apk"
            || segment == "ibdata1"
        {
            return true;
        }
    }
    BLOCKED_SUFFIXES.iter().any(|suffix| lower.ends_with(suffix))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordOutcome {
    pub run_id: String,
    pub stored_outputs: i64,
    pub skipped_duplicates: i64,
}

fn str_field<'a>(obj: &'a Json, key: &str) -> Option<&'a str> {
    obj.get(key)
        .and_then(Json::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

/// Persist one canonical run record and its deduplicated outputs in a single transaction.
pub fn record_run(facade: &EntityFacade, user_id: &str, payload: &Json) -> Result<RecordOutcome, Error> {
    let run_id = str_field(payload, "runId")
        .ok_or_else(|| Error::new("run.runId is required"))?
        .to_string();
    let outputs = payload
        .get("outputs")
        .and_then(Json::as_array)
        .cloned()
        .unwrap_or_default();
    for output in &outputs {
        let path = str_field(output, "relativePath").unwrap_or_default();
        if is_blocked_heavy_path(path) {
            return Err(Error::new(format!(
                "refused regenerable heavy path in run output dataset: {path}"
            )));
        }
    }
    let now = now_millis();
    in_tx(facade, RUN_RECORD, || {
        let existing_row = facade
            .find(RUN_RECORD)?
            .disable_authz()
            .use_cache(false)
            .eq("runId", Value::string(&run_id))
            .one()?;
        let is_new = existing_row.is_none();
        let mut row = match existing_row {
            Some(found) => found,
            None => {
                let mut fresh = facade.make_value(RUN_RECORD)?;
                fresh.set("runId", Value::string(&run_id));
                fresh.set("createdDate", stamp(now));
                fresh
            }
        };
        row.set("userId", Value::string(user_id));
        for (json_key, field_name) in [
            ("conversationId", "conversationId"),
            ("parentRunId", "parentRunId"),
            ("projectId", "projectId"),
            ("purpose", "purpose"),
            ("repoUri", "repoUri"),
            ("branchName", "branchName"),
            ("commitSha", "commitSha"),
            ("reproCommand", "reproCommand"),
            ("statusId", "statusId"),
        ] {
            if let Some(value) = str_field(payload, json_key) {
                row.set(field_name, Value::string(value));
            }
        }
        if let Some(metrics) = payload.get("metrics") {
            row.set("metricsJson", Value::string(metrics.to_string()));
        } else if let Some(metrics_json) = str_field(payload, "metricsJson") {
            row.set("metricsJson", Value::string(metrics_json));
        }
        row.set("settledDate", stamp(now));
        if is_new {
            row.create(facade)?;
        } else {
            row.update(facade)?;
        }

        let existing = facade
            .find(RUN_OUTPUT)?
            .disable_authz()
            .use_cache(false)
            .eq("runId", Value::string(&run_id))
            .list()?;
        let mut seen_sha: HashSet<String> = existing
            .iter()
            .filter_map(|item| text_of(item, "sha256"))
            .collect();
        let mut next_seq = existing
            .iter()
            .filter_map(|item| int_of(item, "outputSeq"))
            .max()
            .unwrap_or(0);
        let mut stored_outputs = 0_i64;
        let mut skipped_duplicates = 0_i64;

        for output in &outputs {
            let sha = str_field(output, "sha256").map(ToOwned::to_owned);
            if let Some(ref digest) = sha {
                if !seen_sha.insert(digest.clone()) {
                    skipped_duplicates += 1;
                    continue;
                }
            }
            next_seq += 1;
            let mut item = facade.make_value(RUN_OUTPUT)?;
            item.set("runId", Value::string(&run_id));
            item.set("outputSeq", Value::I64(next_seq));
            item.set(
                "outputKind",
                Value::string(str_field(output, "outputKind").unwrap_or("direct-output")),
            );
            if let Some(path) = str_field(output, "relativePath") {
                item.set("relativePath", Value::string(path));
            }
            if let Some(content_type) = str_field(output, "contentType") {
                item.set("contentType", Value::string(content_type));
            }
            if let Some(digest) = sha {
                item.set("sha256", Value::string(digest));
            }
            if let Some(size) = output.get("byteSize").and_then(Json::as_i64) {
                item.set("byteSize", Value::I64(size));
            }
            if let Some(content_text) = output.get("contentText").and_then(Json::as_str) {
                item.set("contentText", Value::string(content_text));
            }
            if let Some(content_location) = str_field(output, "contentLocation") {
                item.set("contentLocation", Value::string(content_location));
            }
            item.set("createdDate", stamp(now));
            item.create(facade)?;
            stored_outputs += 1;
        }
        Ok(RecordOutcome {
            run_id,
            stored_outputs,
            skipped_duplicates,
        })
    })
}

fn run_to_json(row: &EntityValue) -> Json {
    json!({
        "runId": text_of(row, "runId"),
        "conversationId": text_of(row, "conversationId"),
        "parentRunId": text_of(row, "parentRunId"),
        "projectId": text_of(row, "projectId"),
        "userId": text_of(row, "userId"),
        "purpose": text_of(row, "purpose"),
        "repoUri": text_of(row, "repoUri"),
        "branchName": text_of(row, "branchName"),
        "commitSha": text_of(row, "commitSha"),
        "reproCommand": text_of(row, "reproCommand"),
        "statusId": text_of(row, "statusId"),
        "metricsJson": text_of(row, "metricsJson"),
        "createdDate": millis_of(row, "createdDate").map(iso),
        "settledDate": millis_of(row, "settledDate").map(iso),
    })
}

fn output_to_json(row: &EntityValue) -> Json {
    json!({
        "runId": text_of(row, "runId"),
        "outputSeq": int_of(row, "outputSeq"),
        "outputKind": text_of(row, "outputKind"),
        "relativePath": text_of(row, "relativePath"),
        "contentType": text_of(row, "contentType"),
        "sha256": text_of(row, "sha256"),
        "byteSize": int_of(row, "byteSize"),
        "contentText": text_of(row, "contentText"),
        "contentLocation": text_of(row, "contentLocation"),
        "createdDate": millis_of(row, "createdDate").map(iso),
    })
}

pub fn list_runs(
    facade: &EntityFacade,
    project_id: Option<&str>,
    conversation_id: Option<&str>,
    status_id: Option<&str>,
    limit: usize,
) -> Result<Vec<Json>, Error> {
    let mut find = facade.find(RUN_RECORD)?.disable_authz().use_cache(false);
    if let Some(project_id) = project_id {
        find = find.eq("projectId", Value::string(project_id));
    }
    if let Some(conversation_id) = conversation_id {
        find = find.eq("conversationId", Value::string(conversation_id));
    }
    if let Some(status_id) = status_id {
        find = find.eq("statusId", Value::string(status_id));
    }
    let rows = find
        .order_by("createdDate", true)
        .limit(i64::try_from(limit.clamp(1, 500)).unwrap_or(50))
        .list()?;
    Ok(rows.iter().map(run_to_json).collect())
}

pub fn get_run(facade: &EntityFacade, run_id: &str) -> Result<Option<(Json, Vec<Json>)>, Error> {
    let Some(row) = facade
        .find(RUN_RECORD)?
        .disable_authz()
        .use_cache(false)
        .eq("runId", Value::string(run_id))
        .one()?
    else {
        return Ok(None);
    };
    let outputs = facade
        .find(RUN_OUTPUT)?
        .disable_authz()
        .use_cache(false)
        .eq("runId", Value::string(run_id))
        .order_by("outputSeq", false)
        .list()?;
    Ok(Some((run_to_json(&row), outputs.iter().map(output_to_json).collect())))
}

#[cfg(test)]
mod tests {
    use super::is_blocked_heavy_path;

    #[test]
    fn blocks_regenerable_build_and_db_paths_only() {
        assert!(is_blocked_heavy_path("repo/target/debug/app"));
        assert!(is_blocked_heavy_path("apps/web/node_modules/pkg/index.js"));
        assert!(is_blocked_heavy_path("mysql-data/binlog.000004"));
        assert!(is_blocked_heavy_path("run1/runtime-candidate/moqui"));
        assert!(is_blocked_heavy_path("verify/input.apk"));
        assert!(is_blocked_heavy_path("build/libcore.rlib"));

        assert!(!is_blocked_heavy_path("reports/summary.md"));
        assert!(!is_blocked_heavy_path("outputs/eval-scores.json"));
        assert!(!is_blocked_heavy_path("outputs/results.csv"));
        assert!(!is_blocked_heavy_path("patches/uncommitted.patch"));
        assert!(!is_blocked_heavy_path("deliverables/app-release-signed.apk"));
    }
}
