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

//! Account-local named layouts (plans/archive/Layout-Print.md L7). The cache is the last server snapshot
//! with accepted changes applied. The page overlays unsent edits from the same account's outbox.

use crate::store::{OutboxOp, Store};
use moqui_lib::error::Error;
use serde_json::{json, Value};

pub(crate) const KIND: &str = "window-layout";
pub(crate) const LIST: &str = "/apps/windowLayouts";
pub(crate) const QUERY: &str = "includeDefinitions=true";
pub(super) const SAVE: &str = "/apps/saveWindowLayout";

fn id(text: &Value) -> Option<&str> {
    text.as_str().filter(|text| {
        (1..=40).contains(&text.len())
            && text
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
    })
}

/// The service receives just the operation's fields. A page cannot supply a path, a user or arbitrary
/// form parameters. The server performs the final screen and layout checks.
pub(super) fn check(payload: &Value) -> Result<(String, String, Value), String> {
    let layout = id(&payload["layoutId"]).ok_or("Invalid layout ID")?;
    let reference = id(&payload["clientRef"]).ok_or("Invalid layout change ID")?;
    let action = payload["saveAction"].as_str().ok_or("Missing layout action")?;
    if !matches!(action, "save" | "rename" | "delete") {
        return Err("Unknown layout action".into());
    }
    let mut kept = json!({"layoutId":layout,"clientRef":reference,"saveAction":action});
    if let Some(base) = id(&payload["baseRevision"]) {
        kept["baseRevision"] = json!(base);
    } else if action != "save"
        || reference != layout
        || !(payload["baseRevision"].is_null() || payload["baseRevision"] == "")
    {
        return Err("Invalid layout revision".into());
    }
    if action != "delete" {
        let name = payload["layoutName"]
            .as_str()
            .map(str::trim)
            .filter(|name| !name.is_empty() && name.encode_utf16().count() <= 200)
            .ok_or("Invalid layout name")?;
        kept["layoutName"] = json!(name);
    }
    if action == "save" {
        let definition = payload["definition"]
            .as_str()
            .filter(|text| text.encode_utf16().count() <= 32000)
            .ok_or("Missing or oversized layout")?;
        let value: Value = serde_json::from_str(definition).map_err(|_| "Invalid layout JSON")?;
        if value["version"] != 1
            || !value["edges"].is_object()
            || value["floats"].as_array().is_none_or(|windows| windows.len() > 32)
        {
            return Err("Invalid layout definition".into());
        }
        kept["definition"] = json!(definition);
    }
    Ok((reference.to_string(), layout.to_string(), kept))
}

pub(super) fn confirmed(op: &OutboxOp, payload: &Value, receipt: &Value) -> bool {
    id(&receipt["layoutId"]).is_some()
        && receipt["revision"] == op.id
        && receipt["conflict"].is_boolean()
        && (receipt["conflict"] != true || (payload["saveAction"] == "save" && receipt["layoutId"] == op.id))
        && receipt["deleted"] == (payload["saveAction"] == "delete")
        && receipt["error"].is_null()
}

pub(crate) fn snapshot(body: &[u8]) -> Option<Vec<Value>> {
    let mut response = serde_json::from_slice::<Value>(body).ok()?;
    let layouts = response.get_mut("layouts")?.take();
    match layouts {
        Value::Array(list)
            if list.len() <= 100
                && list.iter().all(|row| {
                    id(&row["layoutId"]).is_some() && id(&row["revision"]).is_some() && row["layoutName"].is_string()
                }) =>
        {
            Some(list)
        }
        _ => None,
    }
}

/// An offline save can create a conflict copy. Always apply the receipt to the server's resulting ID.
/// Retry after interruption uses the same clientRef, so replacement and deletion are idempotent.
pub(super) fn accept(store: &Store, op: &OutboxOp, receipt: &Value) -> Result<(), Error> {
    let payload = super::outbox::payload_of(op);
    let layout = &receipt["layoutId"];
    let mut list = store
        .answer(LIST, QUERY)
        .and_then(|a| snapshot(&a.body))
        .unwrap_or_default();
    if receipt["deleted"] == true {
        list.retain(|row| &row["layoutId"] != layout);
    } else {
        let mut row = list
            .iter()
            .position(|row| &row["layoutId"] == layout)
            .map(|index| list.remove(index))
            .unwrap_or_else(|| json!({"layoutId":layout}));
        row["revision"] = receipt["revision"].clone();
        row["layoutName"] = match receipt["layoutName"].as_str() {
            Some(name) => json!(name),
            None if receipt["conflict"] == true => json!(format!(
                "{} (conflict copy)",
                payload["layoutName"].as_str().unwrap_or("")
            )),
            None => payload["layoutName"].clone(),
        };
        if payload["saveAction"] == "save" {
            row["definition"] = payload["definition"].clone();
            row["unavailable"] = json!([]);
        }
        list.push(row);
    }
    store.put_answer(
        LIST,
        QUERY,
        "application/json",
        json!({"layouts":list}).to_string().as_bytes(),
    )
}
