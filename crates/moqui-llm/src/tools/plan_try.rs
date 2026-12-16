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
//! `present_plan` with action `try` (docs/ai/Assist.md, Plans): the service calls of a plan run in order in one sim run
//! ([`crate::approval::steps`]), where nothing is kept, and each answers how many rows it would change and the first of
//! them. The calls are those `run_tool` would take: a service tool of the catalog that the agent and the user may run,
//! with checked parameters. A screen save, and what reaches outside the database, cannot be tried.

use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use super::format::ToolError;
use super::{lazy, ToolOutcome};
use crate::approval::steps::{self, SimCall, StepOutcome, StepsRequest};
use crate::run::context::TurnContext;

/// The calls one try runs, and the rows of a step it shows; the count is of them all.
const CALLS: usize = 50;
const ROWS: usize = 5;

/// Run `args.calls`, a list of `{name, parameters}`.
pub(super) fn run(ctx: &TurnContext<'_>, args: &Json) -> Result<ToolOutcome, ToolError> {
    let calls = args.get("calls").and_then(Json::as_array).cloned().unwrap_or_default();
    if calls.is_empty() || calls.len() > CALLS {
        return Err(ToolError::new(
            "arguments",
            format!("calls is a list of 1 to {CALLS} service tools, each {{name, parameters}}, in order."),
        ));
    }
    let unavailable = || {
        ToolError::new(
            "no_sim",
            "This server cannot try a change, so nothing ran. Say in the plan that its steps were not tried.",
        )
    };
    let (Ok(factory), Some(facade)) = (super::apps::factory(), crate::skills::facade()) else {
        return Err(unavailable());
    };
    if !crate::run::quietly(|| crate::approval::preview::available(&facade)) {
        return Err(unavailable());
    }
    let mut names = Vec::with_capacity(calls.len());
    let mut steps: Vec<SimCall> = Vec::with_capacity(calls.len());
    for (at, call) in calls.iter().enumerate() {
        let (name, service_name, parameters) = lazy::sim_call(ctx, call).map_err(|error| {
            let why = format!("Nothing ran, for call {}: {}", at + 1, error.instruction);
            ToolError {
                instruction: why,
                ..error
            }
        })?;
        names.push(name);
        steps.push(SimCall {
            service_name,
            parameters: parameters
                .into_iter()
                .filter(|(_, value): &(String, Value)| !value.is_null())
                .collect(),
        });
    }
    let ran = steps::run(
        &factory,
        &StepsRequest {
            username: Some(&ctx.user.username),
            label: "the steps of a plan",
            steps: &steps,
            read: None,
            read_after_each_step: false,
        },
    );
    if !ran.available {
        return Err(unavailable());
    }
    let failed = ran.steps.iter().filter(|step| !step.ok).count();
    let tried: Vec<Json> = names
        .iter()
        .zip(&ran.steps)
        .enumerate()
        .map(|(at, (name, step))| shown(at + 1, name, step))
        .collect();
    let answer = json!({
        "tried": tried,
        "note": "Nothing was kept. Each step ran on what the ones before it left; a failed one changed nothing.",
    });
    let brief = match failed {
        0 => format!("{} tried", names.len()),
        failed => format!("{} tried, {failed} failed", names.len()),
    };
    Ok(ToolOutcome::text(answer.to_string()).with_brief(brief))
}

fn shown(number: usize, name: &str, step: &StepOutcome) -> Json {
    let mut shown = json!({"call": number, "name": name, "ok": step.ok});
    if let Some(error) = &step.error {
        shown["error"] = json!(super::format::cut(error, 600));
    } else {
        // a step lists at most its first rows: `more` says the count is of those alone
        shown["rowCount"] = json!(step.rows.len());
        shown["more"] = json!(step.more);
        shown["rows"] = step.rows.iter().take(ROWS).cloned().collect();
    }
    shown
}
