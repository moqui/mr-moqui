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

//! Lessons from what happened in a run (plans/archive/LLM-A2A-Assist2.md AS28): an approved write that failed and then, in the
//! same run, succeeded on the same screen path or service proposes a lesson worded by a template from the failure and
//! the arguments that changed. Detected from the run's approvals, which carry the write's anchor; no model call.

use moqui_core::entity::EntityFacade;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::Value as Json;

use super::{ApprovalStatus, ApprovalView, TargetKind, APPROVAL};

/// The screen path or service a write's lesson is kept on; a tool or a file has none.
pub(crate) fn anchor_of(view: &ApprovalView) -> Option<crate::memory::Anchor> {
    match view.target_kind {
        TargetKind::Screen | TargetKind::ScreenTool => view
            .args
            .get("path")
            .and_then(Json::as_str)
            .and_then(crate::memory::Anchor::parse),
        TargetKind::Service => crate::memory::Anchor::parse(&view.target_name),
        TargetKind::Tool | TargetKind::File | TargetKind::Plan | TargetKind::Landing => None,
    }
}

/// The first line of what a failed write answered (`error`, `message` or `errors` of its result), at most 200
/// characters.
fn failure_text(view: &ApprovalView) -> String {
    let result = view.result.clone().unwrap_or(Json::Null);
    let text = ["errors", "error", "message"]
        .iter()
        .find_map(|key| match result.get(*key) {
            Some(Json::String(text)) if !text.trim().is_empty() => Some(text.clone()),
            Some(Json::Array(list)) if !list.is_empty() => Some(
                list.iter()
                    .map(|item| item.as_str().map_or_else(|| item.to_string(), str::to_string))
                    .collect::<Vec<_>>()
                    .join("; "),
            ),
            _ => None,
        })
        .unwrap_or_else(|| "it failed".to_string());
    let first = text.lines().next().unwrap_or_default().trim().to_string();
    crate::prompt::one_line(&first, 200)
}

/// The argument names whose values differ between two writes (added, removed or changed), the path left out.
fn changed_arguments(failed: &Json, done: &Json) -> Vec<String> {
    let empty = serde_json::Map::new();
    let before = failed.as_object().unwrap_or(&empty);
    let after = done.as_object().unwrap_or(&empty);
    let mut names: Vec<String> = before
        .keys()
        .chain(after.keys())
        .filter(|name| name.as_str() != "path")
        .filter(|name| before.get(*name) != after.get(*name))
        .cloned()
        .collect();
    names.sort();
    names.dedup();
    names
}

/// The lesson of a write that failed and then worked: what the failure said and which arguments changed.
#[must_use]
pub(crate) fn wording(failed: &ApprovalView, done: &ApprovalView) -> String {
    let given = |view: &ApprovalView| match view.target_kind {
        TargetKind::ScreenTool => view.args["arguments"].clone(),
        _ => view.args.clone(),
    };
    let changed = changed_arguments(&given(failed), &given(done));
    let fix = if changed.is_empty() {
        "it worked when tried again".to_string()
    } else {
        let names: Vec<String> = changed.iter().take(8).map(|name| format!("`{name}`")).collect();
        format!("it worked with {} changed", names.join(", "))
    };
    let lesson = format!("A write here failed (\"{}\"); {fix}.", failure_text(failed));
    lesson.chars().take(crate::memory::LESSON_CHARS).collect()
}

/// For `done`, a write that just succeeded: the lesson to propose when an earlier write of the same run failed on the
/// same anchor, as (anchor, lesson, trigger), else `None`.
///
/// # Errors
///
/// The run's approvals cannot be read.
pub(crate) fn after_success(
    facade: &EntityFacade,
    done: &ApprovalView,
) -> Result<Option<(crate::memory::Anchor, String, String)>, Error> {
    let Some(anchor) = anchor_of(done) else {
        return Ok(None);
    };
    let failed = facade
        .find(APPROVAL)?
        .eq("agentRunId", Value::string(&done.run_id))
        .eq("statusId", Value::string(ApprovalStatus::Failed.status_id()))
        .order_by("requestedDate", true)
        .disable_authz()
        .list()?;
    let earlier = failed
        .values()
        .iter()
        .map(ApprovalView::of)
        .filter(|view| view.approval_id != done.approval_id && view.target_kind == done.target_kind)
        // one whose change stayed though it failed teaches nothing of how to make it
        .filter(|view| {
            view.result
                .as_ref()
                .is_none_or(|result| result["stays"] != Json::Bool(true))
        })
        .find(|view| anchor_of(view).as_ref() == Some(&anchor));
    let Some(earlier) = earlier else {
        return Ok(None);
    };
    let summary = done
        .snapshot
        .get("summary")
        .and_then(Json::as_str)
        .unwrap_or(&done.target_name);
    let trigger = format!("Failed, then succeeded: {}", crate::prompt::one_line(summary, 200));
    Ok(Some((anchor, wording(&earlier, done), trigger)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn view(id: &str, args: Json, result: Option<Json>) -> ApprovalView {
        let mut view = ApprovalView::of(&moqui_core::testing::open().make_value(APPROVAL).unwrap());
        view.approval_id = id.to_string();
        view.target_kind = TargetKind::Service;
        view.target_name = "mantle.order.OrderServices.add#OrderProductQuantity".to_string();
        view.args = args;
        view.result = result;
        view
    }

    #[test]
    fn the_lesson_says_what_failed_and_which_arguments_changed() {
        let failed = view(
            "A1",
            json!({"orderId": "100", "productId": "WIDGET", "quantity": 0}),
            Some(json!({"errors": "Quantity must be greater than 0\nmore detail"})),
        );
        let done = view(
            "A2",
            json!({"orderId": "100", "productId": "WIDGET", "quantity": 2}),
            None,
        );
        assert_eq!(
            wording(&failed, &done),
            "A write here failed (\"Quantity must be greater than 0\"); it worked with `quantity` changed."
        );
        let again = view(
            "A3",
            json!({"orderId": "100", "productId": "WIDGET", "quantity": 0}),
            None,
        );
        assert!(wording(&failed, &again).ends_with("it worked when tried again."));
        let none = view("A4", json!({}), Some(json!({"error": ["one", "two"]})));
        assert!(
            wording(&none, &done).contains("(\"one; two\")"),
            "{}",
            wording(&none, &done)
        );
    }

    #[test]
    fn a_failed_write_then_one_that_worked_on_the_same_anchor_in_the_run_is_a_lesson_and_elsewhere_is_not() {
        let facade = moqui_core::testing::open();
        let row = |id: &str, run: &str, service: &str, status: &str, args: &str, result: &str, created: i64| {
            let mut row = facade.make_value(APPROVAL).unwrap();
            for (name, value) in [
                ("agentApprovalId", id),
                ("agentRunId", run),
                ("userId", "EX_JOHN_DOE"),
                ("targetKind", "service"),
                ("targetName", service),
                ("statusId", status),
                ("argumentsJson", args),
                ("resultJson", result),
            ] {
                row.set(name, Value::string(value));
            }
            row.set("requestedDate", moqui_core::user::stamp_value(created));
            row.create(&facade).unwrap();
            ApprovalView::of(&row)
        };
        let add = "mantle.order.OrderServices.add#OrderProductQuantity";
        row(
            "L1",
            "RUN1",
            add,
            "AgaFailed",
            r#"{"quantity":0}"#,
            r#"{"errors":"Quantity must be over 0"}"#,
            1_000,
        );
        row(
            "L2",
            "RUN1",
            "other.Service.do#It",
            "AgaFailed",
            "{}",
            r#"{"error":"no"}"#,
            2_000,
        );
        let done = row("L3", "RUN1", add, "AgaExecuted", r#"{"quantity":2}"#, "{}", 3_000);
        // one whose change stayed though it failed is no lesson: the next call did not make it work
        let stays = r#"{"error":"Too late","stays":true}"#;
        row("L4", "RUN2", add, "AgaFailed", r#"{"quantity":1}"#, stays, 1_000);
        let after = row("L5", "RUN2", add, "AgaExecuted", r#"{"quantity":2}"#, "{}", 2_000);
        assert!(after_success(&facade, &after).unwrap().is_none());
        let (anchor, lesson, trigger) = after_success(&facade, &done).unwrap().expect("a lesson");
        assert_eq!(anchor, crate::memory::Anchor::parse(add).unwrap());
        assert!(
            lesson.contains("Quantity must be over 0") && lesson.contains("`quantity`"),
            "{lesson}"
        );
        assert!(trigger.starts_with("Failed, then succeeded:"), "{trigger}");
        let other_run = row("L4", "RUN2", add, "AgaExecuted", r#"{"quantity":2}"#, "{}", 4_000);
        assert!(
            after_success(&facade, &other_run).unwrap().is_none(),
            "a failure of another run is not this run's"
        );
    }
}
