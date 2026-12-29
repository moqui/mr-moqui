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

//! `moqui test <component> --agents`: the agent evaluation tasks of each component's `test/agent/*.agent.js`
//! ([`moqui_llm::testkit::agents`]) on a live model (`--llm-profile`) or a recording (`--replay`), on the database a
//! test run uses, with the agent engine started and the screen sessions installed as a server has them. Transcripts go
//! to `runtime/log/agent-eval/<run>/<spec>/<task>-<n>.jsonl` with a summary per component; the component's
//! `test/agent/baseline-<profile>.json`, when there is one, flags regressions.
//!
//! A replay passes when every task passes. A live run passes when its pass@1 reaches `--min-pass` (0.75, the plan's
//! 6 of 8) and nothing regressed against the baseline; a live model that is not there to answer skips the run.

use std::path::{Path, PathBuf};
use std::time::Instant;

use moqui_core::context::layout;
use moqui_devkit::testkit::SpecFile;
use moqui_lib::error::Error;
use moqui_llm::testkit::agents::{self, AgentSpecFile, EvalOptions, Mode, Profile, TaskOutcome, TaskResult};

use super::{drop_unloaded, fixture, order_by_load, TestArgs, TestComponent};

/// The pass@1 a live run needs unless `--min-pass` says.
const MIN_PASS: f64 = 0.75;

/// Run the agent tasks of the components asked for. An error when a task of a replay failed, a live run fell short
/// of its pass@1 or regressed, or nothing could run.
pub(super) fn dispatch(args: &TestArgs, runtime: &Path, framework: &Path) -> Result<(), Error> {
    let mode = match (&args.llm_profile, &args.replay) {
        (_, Some(dir)) => Mode::Replay {
            dir: std::fs::canonicalize(dir)
                .map_err(|err| Error::new(format!("--replay {}: no such directory", dir.display())).with_source(err))?,
        },
        (Some(profile), None) => Mode::Live {
            profile: Profile::parse(profile, args.mix_name.as_deref())
                .map_err(|why| Error::new(format!("{why}\nRun 'moqui help test' for details.")))?,
        },
        (None, None) => {
            return Err(Error::new(
                "--agents needs --llm-profile <model> or --replay <dir>\nRun 'moqui help test' for details.",
            ))
        }
    };
    if matches!(mode, Mode::Live { .. }) {
        carry_llm_settings(runtime);
    }
    // a scratch database goes with the run; the runtime's own gets its bindings back when the run is interrupted too
    if args.db == super::DbMode::Existing {
        super::interrupt::before_exit(agents::profile::put_back, runtime);
    }
    let mut components = discover(runtime)?;
    if !args.components.is_empty() {
        for name in &args.components {
            if !components.iter().any(|component| &component.name == name) {
                return Err(Error::new(format!(
                    "component {name} has no test/agent/*.agent.js files"
                )));
            }
        }
        components.retain(|component| args.components.contains(&component.name));
    }
    if !args.specs.is_empty() {
        for component in &mut components {
            component.specs.retain(|spec| args.specs.contains(&spec.name));
        }
        components.retain(|component| !component.specs.is_empty());
        for name in &args.specs {
            if !components
                .iter()
                .any(|component| component.specs.iter().any(|spec| &spec.name == name))
            {
                return Err(Error::new(format!("no component has an agent spec {name}")));
            }
        }
    }
    if components.is_empty() {
        return Err(Error::new(format!(
            "no test/agent/*.agent.js files in the components of {}",
            super::set_dirs_text(runtime)
        )));
    }
    as_dev_instance(runtime, &components);
    keep_spans();
    let started = Instant::now();
    let fixture = fixture::open(runtime, framework, args.db, args.keep)?;
    for name in drop_unloaded(&mut components, &fixture.factory) {
        if args.components.contains(&name) {
            return Err(Error::new(format!(
                "component {name} is not loaded; its component.xml may be disabled"
            )));
        }
    }
    order_by_load(&mut components, &fixture.factory);
    // the request pool (the screen sessions render on it), the engine and the screen sessions, as a server starts them
    fixture
        .factory
        .start_request_pool()
        .map_err(|err| Error::new(err.to_string()))?;
    moqui_llm::start(&fixture.factory);
    #[cfg(all(feature = "axum", feature = "tui"))]
    crate::llm::screens::install(&fixture.factory);
    // a live model may be a built-in one (a local endpoint's): the engine on the real runtime's models
    #[cfg(feature = "ml")]
    if matches!(mode, Mode::Live { .. }) {
        super::use_real_models(&fixture, runtime, "The agents");
    }

    let label = match &args.reasoning {
        Some(level) if matches!(mode, Mode::Live { .. }) => format!("{}-{level}", mode.label()),
        _ => mode.label(),
    };
    let stamp = jiff::ZonedDateTime::now().strftime("%Y%m%d-%H%M%S").to_string();
    let run_dir = std::fs::canonicalize(runtime)
        .unwrap_or_else(|_| runtime.to_path_buf())
        .join("log/agent-eval")
        .join(format!("{stamp}-{}", file_safe(&label)));
    let mix = match &mode {
        Mode::Live { profile } => profile.mix(),
        Mode::Replay { .. } => std::collections::BTreeMap::new(),
    };
    let baseline_of = |component: &TestComponent| {
        component
            .dir
            .join("test/agent")
            .join(format!("baseline-{}.json", file_safe(&label)))
    };
    let read_baseline = |path: &Path| {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
    };
    // before a model is called: what the run would be held against is of the same models
    if !args.write_baseline {
        for component in &components {
            let path = baseline_of(component);
            if let Some(why) = read_baseline(&path).and_then(|baseline| agents::of_other_models(&mix, &baseline)) {
                return Err(Error::new(format!("{}: {why}", path.display())));
            }
        }
    }
    let mut problems = Vec::new();
    let missing = fixture.failed_files.clone();
    for component in &components {
        let options = EvalOptions {
            mode: mode.clone(),
            runs: args.runs.max(1),
            seed: args.seed,
            task_filter: args.feature.clone(),
            out_dir: run_dir.clone(),
            reasoning: args
                .reasoning
                .as_deref()
                .and_then(moqui_llm::conf::ReasoningLevel::parse)
                .filter(|_| matches!(mode, Mode::Live { .. })),
        };
        let specs: Vec<AgentSpecFile> = component
            .specs
            .iter()
            .map(|file| AgentSpecFile {
                component: component.name.clone(),
                file: file.clone(),
            })
            .collect();
        let evaluation = agents::evaluate(&fixture.factory, &specs, &options, &mut |result| print_result(result))?;
        if let Some(reason) = &evaluation.skipped {
            println!("Agent evaluation of {} skipped: {reason}", component.name);
            continue;
        }
        let mut summary = agents::summarize(&label, options.runs, &evaluation.results);
        summary.mix.clone_from(&mix);
        print!("{}", summary.text(&component.name));
        write_json(
            &run_dir.join(format!("summary-{}.json", component.name)),
            &serde_json::json!({"component": component.name, "summary": summary,
                "results": evaluation.results.iter().map(result_json).collect::<Vec<_>>()}),
        );
        let baseline_path = baseline_of(component);
        // one of other models is written anew here, not compared with
        let baseline = read_baseline(&baseline_path).filter(|known| agents::of_other_models(&mix, known).is_none());
        if let Some(baseline) = baseline {
            let mut found = agents::regressions(&summary, &baseline);
            // a task of the baseline that did not run (a recording lost) is one, unless only some were asked for
            if args.feature.is_none() && args.specs.is_empty() {
                found.extend(agents::not_run(&summary, &baseline));
            }
            for line in &found {
                println!("REGRESSION {}: {line}", component.name);
            }
            if !found.is_empty() {
                problems.push(format!(
                    "{} regressed against {}",
                    component.name,
                    baseline_path.display()
                ));
            }
        }
        if args.write_baseline {
            let text = serde_json::to_string_pretty(&summary.baseline()).unwrap_or_default() + "\n";
            std::fs::write(&baseline_path, text)
                .map_err(|err| Error::new(format!("could not write {}", baseline_path.display())).with_source(err))?;
            println!("Baseline written: {}", baseline_path.display());
        }
        let failed = evaluation
            .results
            .iter()
            .filter(|result| matches!(result.outcome, TaskOutcome::Failed(_)))
            .count();
        match &mode {
            Mode::Replay { .. } if failed > 0 => {
                problems.push(format!("{failed} replayed task run(s) of {} failed", component.name))
            }
            Mode::Live { .. } => {
                let need = args.min_pass.unwrap_or(MIN_PASS);
                if summary.tasks_run > 0 && summary.pass_at1 + 1e-9 < need {
                    problems.push(format!(
                        "{}: pass@1 {:.2} is under {need:.2}",
                        component.name, summary.pass_at1
                    ));
                }
            }
            _ => {}
        }
    }
    let log_dir = fixture.log_dir.clone();
    drop(fixture);
    if let Some(dir) = &log_dir {
        println!("Log: {}", dir.join("moqui.log").display());
    }
    if run_dir.is_dir() {
        println!("Transcripts: {}", run_dir.display());
    }
    println!("Agent evaluation took {:.1}s", started.elapsed().as_secs_f64());
    print!("{}", super::report::missing_data(&missing));
    problems.extend(super::report::run_failure(0, missing.len()).map(|err| err.message().to_string()));
    if !problems.is_empty() {
        return Err(Error::new(problems.join("\n")));
    }
    Ok(())
}

/// A dev component's agents run on a dev instance, where it loads (plans/archive/design-dev-aide.md 3.1): the purpose is
/// dev for a run of one, unless it is set.
pub(super) fn as_dev_instance(runtime: &Path, components: &[TestComponent]) {
    let name = moqui_core::context::conf_env::env_name_of(moqui_core::context::conf_env::PURPOSE);
    if super::needs_dev_purpose(runtime, components) && moqui_lib::env::get_prop_or_env(&name).is_empty() {
        moqui_lib::env::set_property(&name, "dev");
    }
}

/// Every span is stored, where the default keeps one in a hundred: a task on Monitor's Traces reads its own setup's. The
/// telemetry takes its ratios when the server starts, so a task cannot set them. A value already set stays.
fn keep_spans() {
    for selector in ["telemetry@sample-ratio", "telemetry@root-sample-ratio"] {
        let name = moqui_core::context::conf_env::env_name_of(selector);
        if moqui_lib::env::get_prop_or_env(&name).is_empty() {
            moqui_lib::env::set_property(&name, "1");
        }
    }
}

fn print_result(result: &TaskResult) {
    println!("{}", result.line());
    if let TaskOutcome::Failed(failures) = &result.outcome {
        for failure in failures {
            println!("    {failure}");
        }
    }
    for note in &result.notes {
        println!("    note: {note}");
    }
}

fn result_json(result: &TaskResult) -> serde_json::Value {
    let (outcome, details) = match &result.outcome {
        TaskOutcome::Passed => ("passed", Vec::new()),
        TaskOutcome::Failed(failures) => ("failed", failures.clone()),
        TaskOutcome::Skipped(reason) => ("skipped", vec![reason.clone()]),
        TaskOutcome::Ignored(reason) => ("ignored", vec![reason.clone()]),
    };
    serde_json::json!({"spec": result.spec, "task": result.task, "run": result.run, "outcome": outcome,
        "details": details, "notes": result.notes, "metrics": result.metrics,
        "transcript": result.transcript.as_ref().map(|path| path.display().to_string())})
}

pub(super) fn write_json(path: &Path, value: &serde_json::Value) {
    let text = serde_json::to_string_pretty(value).unwrap_or_default();
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(path, text));
    if let Err(error) = written {
        tracing::error!("could not write {}: {error}", path.display());
    }
}

pub(super) fn file_safe(text: &str) -> String {
    text.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == '.' {
                ch
            } else {
                '-'
            }
        })
        .collect()
}

/// A live run's model settings from the real runtime's `.env`: its `llm-facade` entries (an endpoint's key, the
/// default model) and its `ml` ones (the built-in engine's, such as `model-roots` for a model whose files are on another
/// disk), which the scratch runtime the tests boot on does not have. Nothing else of the file is read, so the runtime's
/// other secrets stay out of the test database. A property or environment variable already set wins.
pub(super) fn carry_llm_settings(runtime: &Path) {
    let Ok(text) = std::fs::read_to_string(runtime.join(".env")) else {
        return;
    };
    let carried = llm_settings(&text);
    let mut names = Vec::new();
    for (name, value) in carried {
        if moqui_lib::env::get_prop_or_env(&name).is_empty() {
            moqui_lib::env::set_property(&name, value);
            names.push(name);
        }
    }
    if !names.is_empty() {
        tracing::info!("The live model's settings from runtime/.env: {}", names.join(", "));
    }
}

/// The `llm-facade` and `ml` entries of dotenv text with a value: those whose environment name is under
/// `moqui_conf__llm_facade__` or `moqui_conf__ml__`, in any case.
pub(super) fn llm_settings(text: &str) -> Vec<(String, String)> {
    moqui_lib::env::parse_dotenv(text)
        .into_iter()
        .filter(|(name, value)| {
            let name = name.to_ascii_lowercase();
            (name.starts_with("moqui_conf__llm_facade__") || name.starts_with("moqui_conf__ml__")) && !value.is_empty()
        })
        .collect()
}

/// The components in the runtime's component sets with `test/agent/*.agent.js` files, their specs by file name.
fn discover(runtime: &Path) -> Result<Vec<TestComponent>, Error> {
    let mut found = Vec::new();
    for (_, dir) in layout::component_dirs(runtime, &layout::Set::ALL) {
        let agent_dir = dir.join("test/agent");
        let Ok(files) = std::fs::read_dir(&agent_dir) else {
            continue;
        };
        let name = super::component_name(&dir);
        let mut paths: Vec<PathBuf> = files
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.to_string_lossy().ends_with(".agent.js"))
            .collect();
        paths.sort();
        let mut specs = Vec::new();
        for path in paths {
            let file_name = path
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_default();
            let source = std::fs::read_to_string(&path)
                .map_err(|err| Error::new(format!("could not read {}", path.display())).with_source(err))?;
            specs.push(SpecFile {
                name: file_name.trim_end_matches(".agent.js").to_string(),
                display: format!("{name}/test/agent/{file_name}"),
                source,
            });
        }
        if !specs.is_empty() {
            found.push(TestComponent { name, dir, specs });
        }
    }
    Ok(found)
}

/// `--compare dir...`: the summaries of agent evaluation runs side by side, a table for each component, each task's
/// pass@1, mean tokens and mean cost by profile, its rows by role, with each role's and the suite's line at its foot.
/// Printed and written to `runtime/log/agent-eval/compare-<stamp>.md`.
pub(super) fn compare(dirs: &[PathBuf], runtime: &Path) -> Result<(), Error> {
    use agents::metrics::Summary;
    use std::collections::BTreeMap;

    // component -> profile column -> summary, the columns in the order given
    let mut columns: Vec<String> = Vec::new();
    let mut by_component: BTreeMap<String, BTreeMap<String, Summary>> = BTreeMap::new();
    for dir in dirs {
        let entries = std::fs::read_dir(dir)
            .map_err(|err| Error::new(format!("--compare {}: not a run directory", dir.display())).with_source(err))?;
        let mut found = false;
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let Some(component) = name
                .strip_prefix("summary-")
                .and_then(|rest| rest.strip_suffix(".json"))
            else {
                continue;
            };
            let text = std::fs::read_to_string(entry.path()).map_err(|err| Error::new(err.to_string()))?;
            let json: serde_json::Value =
                serde_json::from_str(&text).map_err(|err| Error::new(format!("{name}: {err}")))?;
            let summary: Summary = serde_json::from_value(json.get("summary").cloned().unwrap_or_default())
                .map_err(|err| Error::new(format!("{name}: {err}")))?;
            // a profile run twice (or at two levels) keeps each column apart by its run directory's stamp
            let mut column = summary.profile.clone();
            if by_component
                .get(component)
                .is_some_and(|seen| seen.contains_key(&column))
            {
                let run = dir
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_default();
                column = format!("{column} ({run})");
            }
            if !columns.contains(&column) {
                columns.push(column.clone());
            }
            by_component
                .entry(component.to_string())
                .or_default()
                .insert(column, summary);
            found = true;
        }
        if !found {
            return Err(Error::new(format!(
                "--compare {}: no summary-<component>.json in it",
                dir.display()
            )));
        }
    }
    let mut out = String::from("# Agent evaluation compared\n");
    for (component, runs) in &by_component {
        let cols: Vec<&String> = columns.iter().filter(|column| runs.contains_key(*column)).collect();
        out.push_str(&format!("\n## {component}\n\n| Role | Task |"));
        for column in &cols {
            let runs_of = runs[*column].runs;
            out.push_str(&format!(
                " {column} ({runs_of} run{}) |",
                if runs_of == 1 { "" } else { "s" }
            ));
        }
        out.push_str("\n|---|---|");
        out.push_str(&"---|".repeat(cols.len()));
        out.push('\n');
        // every task any column ran, by role then name
        let mut tasks: BTreeMap<(String, String), ()> = BTreeMap::new();
        for summary in runs.values() {
            for (key, task) in &summary.tasks {
                tasks.insert((task.role.clone(), key.clone()), ());
            }
        }
        let cell = |pass: f64, tokens: u64, cost: f64| {
            if cost > 0.0 {
                format!("{pass:.2} · {}k · ${cost:.3}", tokens / 1000)
            } else {
                format!("{pass:.2} · {}k", tokens / 1000)
            }
        };
        for (role, key) in tasks.keys() {
            out.push_str(&format!("| {} | {key} |", if role.is_empty() { "-" } else { role }));
            for column in &cols {
                match runs[*column].tasks.get(key) {
                    Some(task) => out.push_str(&format!(
                        " {} |",
                        cell(
                            task.pass_at1,
                            task.tokens,
                            task.metrics.cost / f64::from(task.runs.max(1))
                        )
                    )),
                    None => out.push_str(" |"),
                }
            }
            out.push('\n');
        }
        let roles: Vec<String> = runs
            .values()
            .flat_map(|summary| summary.roles.keys().cloned())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        for role in &roles {
            out.push_str(&format!("| **{role}** | all |"));
            for column in &cols {
                match runs[*column].roles.get(role) {
                    Some(r) => out.push_str(&format!(" **{}** |", cell(r.pass_at1, r.tokens, r.cost))),
                    None => out.push_str(" |"),
                }
            }
            out.push('\n');
        }
        out.push_str("| **suite** | pass^k, cost in all |");
        for column in &cols {
            let summary = &runs[*column];
            out.push_str(&format!(
                " **{:.2}** pass^{} {:.2}, ${:.2} |",
                summary.pass_at1, summary.runs, summary.pass_all, summary.totals.cost
            ));
        }
        out.push('\n');
    }
    println!("{out}");
    let stamp = jiff::ZonedDateTime::now().strftime("%Y%m%d-%H%M%S").to_string();
    let path = std::fs::canonicalize(runtime)
        .unwrap_or_else(|_| runtime.to_path_buf())
        .join("log/agent-eval")
        .join(format!("compare-{stamp}.md"));
    std::fs::write(&path, &out).map_err(|err| Error::new(format!("{}: {err}", path.display())))?;
    println!("Written to {}", path.display());
    Ok(())
}
