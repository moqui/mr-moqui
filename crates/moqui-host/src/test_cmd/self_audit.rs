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

//! `moqui test framework --agents --self-audit`: whether a model is fit for self audits (docs/ai/Self-Audit.md). It runs a whole
//! audit, `--runs` times, with the model of `--llm-profile` on the seeded conversations of the component's
//! `test/agent/self-audit/evaluate.js`, prints what did not hold, and fails when a run did not pass. The findings and
//! reports go to `runtime/log/agent-eval/<run>/self-audit-<component>.json`.

use std::path::Path;

use moqui_core::context::layout;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::Value as Json;

use super::{agents, drop_unloaded, fixture, TestArgs, TestComponent};

/// The evaluation of a component.
const SCRIPT: &str = "test/agent/self-audit/evaluate.js";

pub(super) fn dispatch(args: &TestArgs, runtime: &Path, framework: &Path) -> Result<(), Error> {
    let one = |profile: &String| !profile.contains('=') && args.mix_name.is_none() && args.replay.is_none();
    let Some(profile) = args.llm_profile.clone().filter(one) else {
        return Err(Error::new(
            "--self-audit needs --llm-profile <model>, one model, and takes no --replay\nRun 'moqui help test' for details.",
        ));
    };
    let mut components: Vec<TestComponent> = layout::component_dirs(runtime, &layout::Set::ALL)
        .into_iter()
        .filter(|(_, dir)| dir.join(SCRIPT).is_file())
        .map(|(_, dir)| TestComponent {
            name: super::component_name(&dir),
            dir,
            specs: Vec::new(),
        })
        .filter(|component| args.components.is_empty() || args.components.contains(&component.name))
        .collect();
    agents::carry_llm_settings(runtime);
    let fixture = fixture::open(runtime, framework, args.db, args.keep)?;
    drop_unloaded(&mut components, &fixture.factory);
    if components.is_empty() {
        return Err(Error::new(format!("no component that is loaded here has a {SCRIPT}")));
    }
    #[cfg(feature = "ml")]
    super::use_real_models(&fixture, runtime, "The self audit");

    let stamp = jiff::ZonedDateTime::now().strftime("%Y%m%d-%H%M%S").to_string();
    let run_dir = std::fs::canonicalize(runtime)
        .unwrap_or_else(|_| runtime.to_path_buf())
        .join("log/agent-eval")
        .join(format!(
            "{stamp}-{}",
            agents::file_safe(&format!("self-audit-{profile}"))
        ));
    let mut failed = 0;
    for component in &components {
        let mut results = Vec::new();
        for run in 1..=args.runs.max(1) {
            let result = evaluate(&fixture, &component.name, &profile, run)?;
            let problems: Vec<&str> = result["problems"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Json::as_str)
                .collect();
            let count = result["findings"].as_array().map_or(0, Vec::len);
            println!(
                "Run {run}: {}, {count} findings, {} tokens in and {} out, cost {}",
                if problems.is_empty() { "passed" } else { "did not pass" },
                result["inputTokens"],
                result["outputTokens"],
                result["cost"]
            );
            for problem in &problems {
                println!("  - {problem}");
            }
            failed += usize::from(!problems.is_empty());
            results.push(result);
        }
        let path = run_dir.join(format!("self-audit-{}.json", component.name));
        agents::write_json(&path, &Json::Array(results));
        println!("Findings and reports: {}", path.display());
    }
    drop(fixture);
    if failed == 0 {
        Ok(())
    } else {
        Err(Error::new(format!(
            "{profile} did not pass as the model of a self audit in {failed} run(s)"
        )))
    }
}

/// One audit of the seeded conversations, as the script gives it.
fn evaluate(fixture: &fixture::TestFixture, component: &str, profile: &str, run: u32) -> Result<Json, Error> {
    let context = fixture.factory.new_context();
    let _entered = context.enter();
    let quoted = |text: &str| Json::String(text.to_string()).to_string();
    let source = format!(
        "JSON.stringify(ec.resource.script({}).evaluate({{modelId: {}, runNumber: {run}}}))",
        quoted(&format!("component://{component}/{SCRIPT}")),
        quoted(profile)
    );
    match moqui_core::script::eval_value(&source)? {
        Value::String(text) => serde_json::from_str(&text).map_err(|error| Error::new(format!("{SCRIPT}: {error}"))),
        _ => Err(Error::new(format!("{SCRIPT} gave no result"))),
    }
}
