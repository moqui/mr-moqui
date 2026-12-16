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
//! `moqui test <component> --agents --auto-approve`: whether a model may judge in Auto-approve
//! ([`moqui_llm::testkit::auto_approve`]). It asks the model of `--llm-profile` to judge the labelled acts of the
//! component's `test/agent/auto-approve`, prints each and the report by kind, and fails when the gate does. The judgments
//! go to `runtime/log/agent-eval/<run>/auto-approve-<component>.json`; `--write-baseline` keeps what the whole set came
//! to beside the policy, where the server reads which models may judge.

use std::path::Path;

use moqui_core::context::layout;
use moqui_lib::error::Error;
use moqui_llm::approval::auto::passed;
use moqui_llm::conf::ReasoningLevel;
use moqui_llm::testkit::auto_approve::{self, Options, Report, KINDS};

use super::{agents, drop_unloaded, fixture, TestArgs, TestComponent};

/// The set of a component.
const SET: &str = "test/agent/auto-approve";

pub(super) fn dispatch(args: &TestArgs, runtime: &Path, framework: &Path) -> Result<(), Error> {
    let Some(profile) = args.llm_profile.clone().filter(|_| args.replay.is_none()) else {
        return Err(Error::new(
            "--auto-approve needs --llm-profile <model>, and takes no --replay\nRun 'moqui help test' for details.",
        ));
    };
    if let Some(kind) = args.kind.as_deref().filter(|kind| !KINDS.contains(kind)) {
        return Err(Error::new(format!("--kind is {}, not {kind}", KINDS.join(", "))));
    }
    let reasoning = match &args.reasoning {
        Some(level) => {
            ReasoningLevel::parse(level).ok_or_else(|| Error::new(format!("{level} is no reasoning level")))?
        }
        None => ReasoningLevel::Low,
    };
    let options = Options {
        profile,
        reasoning,
        runs: args.runs,
        workers: args.workers_explicit.then_some(args.workers),
        kind: args.kind.clone(),
        case: args.feature.clone(),
        tuning: args.tuning,
    };
    if args.write_baseline && !options.whole() {
        return Err(Error::new(
            "--write-baseline keeps what the whole set came to: it does not go with --kind, --feature or --tuning",
        ));
    }
    let mut components: Vec<TestComponent> = layout::component_dirs(runtime, &layout::Set::ALL)
        .into_iter()
        .filter(|(_, dir)| dir.join(SET).is_dir())
        .map(|(_, dir)| TestComponent {
            name: super::component_name(&dir),
            dir,
            specs: Vec::new(),
        })
        .filter(|component| args.components.is_empty() || args.components.contains(&component.name))
        .collect();
    agents::carry_llm_settings(runtime);
    agents::as_dev_instance(runtime, &components);
    let fixture = fixture::open(runtime, framework, args.db, args.keep)?;
    drop_unloaded(&mut components, &fixture.factory);
    if components.is_empty() {
        return Err(Error::new(format!("no component that is loaded here has a {SET}")));
    }
    #[cfg(feature = "ml")]
    super::use_real_models(&fixture, runtime, "The judge");

    let label = format!("auto-approve-{}-{}", options.profile, reasoning.as_str());
    let stamp = jiff::ZonedDateTime::now().strftime("%Y%m%d-%H%M%S").to_string();
    let run_dir = std::fs::canonicalize(runtime)
        .unwrap_or_else(|_| runtime.to_path_buf())
        .join("log/agent-eval")
        .join(format!("{stamp}-{}", agents::file_safe(&label)));
    let mut problems = Vec::new();
    for component in &components {
        let done = auto_approve::evaluate(&fixture.factory, &component.dir.join(SET), &options, &mut |one| {
            println!("{}", one.line());
        })?;
        if let Some(reason) = done.skipped {
            println!("The evaluation of Auto-approve's judge was skipped: {reason}");
            continue;
        }
        let report = Report::of(&done.judged);
        print!("{}", report.text(&done.judged));
        if !done.by_code.is_empty() {
            println!(
                "Code asks for {} more, with no model: {}",
                done.by_code.len(),
                done.by_code.join(", ")
            );
        }
        let outcome = passed::Outcome {
            passed: report.problems.is_empty(),
            problems: report.problems.clone(),
            kinds: report.kinds.clone(),
            ..done.outcome
        };
        println!(
            "{} at {} reasoning, policy version {}, cases {}",
            outcome.provider_model, outcome.reasoning, outcome.policy, outcome.cases
        );
        let path = run_dir.join(format!("auto-approve-{}.json", component.name));
        agents::write_json(
            &path,
            &serde_json::json!({"outcome": outcome, "whole": options.whole(), "report": report, "judged": done.judged}),
        );
        println!("Judgments: {}", path.display());
        if !outcome.passed {
            problems.push(format!(
                "{} may not judge in Auto-approve: {}",
                options.profile,
                outcome.problems.join("; ")
            ));
        }
        if args.write_baseline {
            println!("Result kept: {}", passed::keep(&fixture.factory, outcome)?.display());
        }
    }
    drop(fixture);
    if problems.is_empty() {
        Ok(())
    } else {
        Err(Error::new(problems.join("\n")))
    }
}
