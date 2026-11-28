//! `get#DatasetScope`: what rows of a dataset the caller reads, as a stable fingerprint (plans/archive/IronCalc-DB2.md
//! CG5.5). CalcGrid fills a data sheet from a dataset's documents read as its reader (`run#Query`), so two readers
//! share a document's room only when the same rows reach both: it takes this into its scope (`moqui-calc` `scope.rs`).
//!
//! The rows a reader gets are decided by the dataset's own policy as [`super::resolve_dataset`] builds it for them: the
//! documents of the dataset their groups read (`DataDocumentUserGroup`), and the row filter of its `rowFilter`, its
//! `contextFilters` (from the signed-in viewer) and its `rowFilterService`'s answer. The fingerprint is a SHA-256 of
//! those, written canonically (keys in order, a list's items in order: a filter's lists are sets), so the same policy
//! gives the same text however its parts were made. Nothing of the filter itself is answered.

use std::fmt::Write as _;

use moqui_core::context::ExecutionContext;
use moqui_core::native::{Parameters, ServiceInfo};
use moqui_core::search::Target;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::Value as Json;
use sha2::{Digest, Sha256};

use super::{input, output, resolve_dataset, semantics, text};

/// `value` as text that does not depend on the order its maps' keys or its lists' items were made in.
fn canonical(value: &Json) -> String {
    match value {
        Json::Object(map) => {
            let mut entries: Vec<(&String, String)> = map.iter().map(|(key, value)| (key, canonical(value))).collect();
            entries.sort();
            let parts: Vec<String> = entries
                .into_iter()
                .map(|(key, value)| format!("{}:{value}", Json::String(key.clone())))
                .collect();
            format!("{{{}}}", parts.join(","))
        }
        Json::Array(items) => {
            let mut parts: Vec<String> = items.iter().map(canonical).collect();
            parts.sort();
            format!("[{}]", parts.join(","))
        }
        other => other.to_string(),
    }
}

/// The fingerprint of the rows of dataset `id` the caller reads, and whether its policy scopes its rows to each reader
/// ([`scopes_rows`]): None for a service dataset, whose rows its service makes for each call.
///
/// # Errors
///
/// The dataset's refusal of the caller ([`super::resolve_dataset`]), or of its records ([`semantics::check_rows`]).
pub fn scope_of(ec: &ExecutionContext, id: &str) -> Result<Option<(String, bool)>, Error> {
    let dataset = resolve_dataset(ec, id, true)?;
    if dataset.service.is_some() {
        return Ok(None);
    }
    semantics::check_rows(ec, &dataset)?;
    let target = match &dataset.target {
        Target::Documents(documents) => {
            let mut documents = documents.clone();
            documents.sort();
            documents.dedup();
            serde_json::json!({"documents": documents})
        }
        Target::Index(index) => serde_json::json!({"index": index}),
    };
    let described = serde_json::json!({
        "dataset": dataset.id,
        "target": target,
        "filter": moqui_lib::json::to_json(&dataset.filter.to_value()),
    });
    let hex =
        Sha256::digest(canonical(&described).as_bytes())
            .iter()
            .fold(String::with_capacity(64), |mut hex, byte| {
                let _ = write!(hex, "{byte:02x}");
                hex
            });
    let filtered = scopes_rows(&super::dataset_definition(ec, id)?["body"]);
    Ok(Some((hex, filtered)))
}

/// Whether a dataset's policy scopes its rows to each reader, from its definition and whatever the caller: a
/// `rowFilterService` (a scope policy, whose answer may be every row for some callers, an administrator's) or
/// `contextFilters` (values of the signed-in viewer). A `rowFilter` alone is the same rows for everyone, `match_all` or
/// not, and scopes none.
pub(crate) fn scopes_rows(body: &Json) -> bool {
    let service = body["rowFilterService"]
        .as_str()
        .is_some_and(|service| !service.trim().is_empty());
    let context = body["contextFilters"]
        .as_array()
        .is_some_and(|filters| !filters.is_empty());
    service || context
}

/// `get#DatasetScope` (`datasetId`): `scope`, the fingerprint of the rows of the dataset the caller reads
/// ([`scope_of`]), `rowFiltered`, whether its policy filters them, and `serviceDataset`, true (and no scope) for a
/// dataset whose rows a service makes.
pub fn get_dataset_scope(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, Error> {
    let params = input(parameters);
    let id = text(&params, "datasetId", "");
    let scope = scope_of(ec, id)?;
    let mut out = output(serde_json::json!({"serviceDataset": scope.is_none()}));
    if let Some((scope, filtered)) = scope {
        out.insert("scope".into(), Value::String(scope));
        out.insert("rowFiltered".into(), Value::Bool(filtered));
    }
    Ok(out)
}

#[cfg(test)]
#[path = "dataset_scope_tests.rs"]
mod tests;
