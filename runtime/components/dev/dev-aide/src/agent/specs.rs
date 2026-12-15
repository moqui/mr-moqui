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

//! `run_specs`: a component's regression specs run on this dev instance as `moqui test <component> --spec ...` runs them,
//! in a scratch database of the run's own, so nothing of the instance changes; the answer is each feature's result and
//! the text of each failure. Only the regression suite's specs (the component's `test/`, not its `acceptance`, `client`,
//! `load`, `proofs` or `agent` folders), at most [`MAX_SPECS`] a call, one run on the server at a time, stopped at
//! [`TIMEOUT`] or when the agent's run is stopped. The child process is this server's own executable with its
//! environment but the `moqui_conf__` settings, which are the server's and not a test's.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use moqui_llm::run::context::TurnContext;
use moqui_llm::tools::format::ToolError;
use moqui_llm::tools::live::LiveLine;
use moqui_llm::tools::schema::{object, Property};
use moqui_llm::tools::{caps, title, AgentTool, Classification, ToolOutcome, ToolSpec};
use serde_json::{json, Value as Json};

use super::{arg, list_arg, session_context};
use crate::tier::Tier;

/// The most specs a call runs.
pub const MAX_SPECS: usize = 5;
/// How long a run may take before it is stopped.
pub const TIMEOUT: Duration = Duration::from_secs(300);
/// The folders of `test/` that are not the regression suite's specs.
const NOT_REGRESSION: [&str; 6] = ["acceptance", "client", "load", "proofs", "agent", "compare"];
/// The most features and failures answered, and the lines of a failure's text and of the output's tail.
const MAX_FEATURES: usize = 80;
const MAX_FAILURES: usize = 8;
const FAILURE_LINES: usize = 40;
const TAIL_LINES: usize = 60;

/// One spec run on the server at a time: each takes a scratch database and the machine's cores.
static RUNNING: Mutex<()> = Mutex::new(());

pub struct RunSpecsTool(ToolSpec);

impl Default for RunSpecsTool {
    fn default() -> Self {
        let mut spec = ToolSpec::new(
            "run_specs",
            "Run regression specs of a component on this dev instance, as `moqui test <component> --spec ...` runs \
             them: in a scratch database of the run's own, so nothing here changes. Answers each feature's result and \
             the text of each failure. Name a spec by its file name without .spec.js (in test/ or a folder of it; not \
             acceptance, client, load or agent specs). It runs the files as they are saved, so propose a change before \
             you run its spec.",
            object(&[
                Property::required(
                    "component",
                    "string",
                    "The component (mr-marble, mr-mantle, example ...)",
                ),
                Property::required("specs", "array", "The spec names, at most 5"),
                Property::optional("feature", "string", "Only the features whose name contains this"),
            ]),
            Classification::Read,
        )
        .needs(&[caps::DEV]);
        spec.lazy = true;
        Self(spec)
    }
}

impl AgentTool for RunSpecsTool {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }

    fn title(&self, args: &Json) -> Option<String> {
        let specs = title::names(&list_arg(args, "specs"), MAX_SPECS);
        let feature = arg(args, "feature")
            .map(|feature| format!(" \"{feature}\""))
            .unwrap_or_default();
        Some(format!("{} {specs}{feature}", arg(args, "component")?))
    }

    fn call(&self, ctx: &mut TurnContext<'_>, args: Json) -> ToolOutcome {
        match run(ctx, &args) {
            Ok(answer) => super::json(&answer).with_brief(brief_of(&answer)),
            Err(error) => error.outcome(),
        }
    }
}

fn run(ctx: &mut TurnContext<'_>, args: &Json) -> Result<Json, ToolError> {
    if !moqui_core::devtools::is_dev_instance() {
        return Err(ToolError::new("not_dev", "Specs run only on a dev instance."));
    }
    let context = session_context(ctx, Tier::Extend)?;
    let component = arg(args, "component").unwrap_or("");
    let dir = context
        .roots
        .iter()
        .flat_map(|root| root.components.iter().map(move |found| (root, found)))
        .find(|(_, found)| found.name == component)
        .map(|(root, found)| root.path.join(&found.path))
        .ok_or_else(|| ToolError::new("no_component", format!("No loaded component is named {component}.")))?;
    let specs = list_arg(args, "specs");
    let names = spec_names(&specs, &dir)?;
    let feature = arg(args, "feature").map(str::to_string);
    let Ok(_running) = RUNNING.try_lock() else {
        return Err(ToolError::new(
            "busy",
            "Another spec run is going on this server; run these when it ends.",
        ));
    };
    let mut command = Command::new(
        std::env::current_exe()
            .map_err(|err| ToolError::new("no_binary", format!("This server's executable: {err}")))?,
    );
    command.arg("test").arg(component);
    for name in &names {
        command.arg("--spec").arg(name);
    }
    if let Some(feature) = &feature {
        command.arg("--feature").arg(feature);
    }
    // the server's own settings are not a test's: a run starts from the conf, as ./moq test does
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().to_ascii_lowercase().starts_with("moqui_conf__") {
            command.env_remove(&key);
        }
    }
    let started = Instant::now();
    // each feature's result as it comes, under the call's line
    let mut live = LiveLine::of(ctx);
    let canceled = ctx.cancel;
    let events = &mut *ctx.events;
    let (output, ended) = run_child(command, || canceled.is_canceled(), |line| live.show(events, line))?;
    let mut answer = read_output(&output);
    answer["component"] = json!(component);
    answer["specs"] = json!(names);
    answer["seconds"] = json!(started.elapsed().as_secs());
    match ended {
        Ended::Exited(code) => {
            answer["exitCode"] = json!(code);
            // a spec whose setup or cleanup failed counts in neither the passed nor the failed features
            if code != 0 {
                answer["passed"] = json!(false);
            }
        }
        Ended::TimedOut => {
            answer["passed"] = json!(false);
            answer["stopped"] = json!(format!("stopped after {} seconds", TIMEOUT.as_secs()));
        }
        Ended::Canceled => {
            answer["passed"] = json!(false);
            answer["stopped"] = json!("stopped with the run");
        }
    }
    Ok(answer)
}

/// The names asked for, each a plain name of a regression spec under `dir/test`.
fn spec_names(asked: &[String], dir: &Path) -> Result<Vec<String>, ToolError> {
    if asked.is_empty() {
        return Err(ToolError::new("no_specs", "Name the specs to run."));
    }
    if asked.len() > MAX_SPECS {
        return Err(ToolError::new(
            "too_many",
            format!("At most {MAX_SPECS} specs a call; run the others in another."),
        ));
    }
    let found = regression_specs(&dir.join("test"));
    let mut names = Vec::new();
    for name in asked {
        let name = name.trim().trim_end_matches(".spec.js");
        if name.is_empty() || !name.chars().all(|ch| ch.is_ascii_alphanumeric() || "_-.".contains(ch)) {
            return Err(ToolError::new("bad_spec", format!("{name} is not a spec's name.")));
        }
        if !found.iter().any(|spec| spec == name) {
            return Err(ToolError::new(
                "no_spec",
                format!("The component has no regression spec {name} (test/**/{name}.spec.js)."),
            ));
        }
        names.push(name.to_string());
    }
    Ok(names)
}

/// The regression specs under `test`, by name: its `*.spec.js` files and its folders' but the other suites'.
fn regression_specs(test: &Path) -> Vec<String> {
    let mut names = Vec::new();
    let mut dirs: Vec<PathBuf> = vec![test.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if path.is_dir() {
                if !NOT_REGRESSION.contains(&name.as_str()) {
                    dirs.push(path);
                }
            } else if let Some(spec) = name.strip_suffix(".spec.js") {
                names.push(spec.to_string());
            }
        }
    }
    names
}

/// How the child ended.
#[derive(Debug, PartialEq, Eq)]
enum Ended {
    Exited(i32),
    TimedOut,
    Canceled,
}

/// A run in a few words: `32 passed`, `2 failed, 30 passed`, `failed, 5 passed` (a spec's setup or cleanup failed).
fn brief_of(answer: &Json) -> String {
    if answer["stopped"].is_string() {
        return "stopped".to_string();
    }
    let summary = answer["summary"].as_str().unwrap_or_default();
    let counted = |word: &str| {
        let (before, _) = summary.split_once(&format!(" {word}"))?;
        before.rsplit(' ').next()?.parse::<usize>().ok()
    };
    match (counted("failed"), counted("passed")) {
        (Some(failed), Some(passed)) if failed > 0 => format!("{failed} failed, {passed} passed"),
        (_, Some(passed)) if answer["passed"] == false => format!("failed, {passed} passed"),
        (_, Some(passed)) => format!("{passed} passed"),
        _ => "no result".to_string(),
    }
}

/// Read `pipe` to its end: all of it, and in `last` its newest line that is not blank.
fn read_lines(pipe: impl Read, last: &Mutex<String>) -> String {
    let mut pipe = BufReader::new(pipe);
    let mut bytes = Vec::new();
    loop {
        let start = bytes.len();
        match pipe.read_until(b'\n', &mut bytes) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let line = String::from_utf8_lossy(&bytes[start..]);
        if !line.trim().is_empty() {
            let mut last = last.lock().unwrap_or_else(PoisonError::into_inner);
            last.clear();
            last.push_str(line.trim());
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Run `command` to its end, [`TIMEOUT`] or `canceled`: its stdout, then its stderr. While it runs `show` gets the
/// newest line of either, as often as it is looked at.
fn run_child(
    mut command: Command,
    canceled: impl Fn() -> bool,
    mut show: impl FnMut(&str),
) -> Result<(String, Ended), ToolError> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| ToolError::new("not_started", format!("The spec run did not start: {err}")))?;
    let last = Arc::new(Mutex::new(String::new()));
    let read = |pipe: Option<Box<dyn Read + Send>>| {
        let last = Arc::clone(&last);
        std::thread::spawn(move || pipe.map(|pipe| read_lines(pipe, &last)).unwrap_or_default())
    };
    let stdout = read(child.stdout.take().map(|pipe| Box::new(pipe) as Box<dyn Read + Send>));
    let stderr = read(child.stderr.take().map(|pipe| Box::new(pipe) as Box<dyn Read + Send>));
    let started = Instant::now();
    let ended = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ended::Exited(status.code().unwrap_or(-1)),
            Ok(None) => {}
            Err(err) => return Err(ToolError::new("lost", format!("The spec run was lost: {err}"))),
        }
        if canceled() {
            let _ = child.kill();
            let _ = child.wait();
            break Ended::Canceled;
        }
        if started.elapsed() >= TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            break Ended::TimedOut;
        }
        std::thread::sleep(Duration::from_millis(250));
        let line = last.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if !line.is_empty() {
            show(&line);
        }
    };
    let mut output = stdout.join().unwrap_or_default();
    output.push_str(&stderr.join().unwrap_or_default());
    Ok((output, ended))
}

/// A run's output as the answer: whether it passed, the summary line, each feature's result, the failures' text, and
/// the output's tail when there is no summary (a spec that did not load, a build without the feature).
fn read_output(output: &str) -> Json {
    let lines: Vec<&str> = output.lines().collect();
    let summary = lines
        .iter()
        .rev()
        .find(|line| line.contains(" features: "))
        .map(|line| line.trim().to_string());
    let mut features = Vec::new();
    for line in &lines {
        for word in ["PASSED", "FAILED", "SKIPPED", "IGNORED"] {
            if let Some(at) = line.find(&format!("  {word}")) {
                if line.contains(" > ") && !line.starts_with("FAILED ") {
                    features.push(json!({"feature": line[..at].trim(), "result": word.to_ascii_lowercase()}));
                }
                break;
            }
        }
    }
    let mut failures = Vec::new();
    let mut at = 0;
    while at < lines.len() && failures.len() < MAX_FAILURES {
        if let Some(feature) = lines[at].strip_prefix("FAILED ") {
            let detail: Vec<&str> = lines[at + 1..]
                .iter()
                .take_while(|line| line.is_empty() || line.starts_with(' ') || line.starts_with('\t'))
                .take(FAILURE_LINES)
                .copied()
                .collect();
            failures.push(json!({"feature": feature.trim(), "detail": detail.join("\n").trim_end()}));
        }
        at += 1;
    }
    let failed = features.iter().filter(|feature| feature["result"] == "failed").count();
    let passed = summary
        .as_deref()
        .is_some_and(|summary| summary.contains(" 0 failed") && !summary.contains("setup or cleanup failures"))
        && failed == 0;
    let mut answer = json!({
        "passed": passed,
        "summary": summary,
        "features": features.iter().take(MAX_FEATURES).collect::<Vec<_>>(),
        "failures": failures,
    });
    if features.len() > MAX_FEATURES {
        answer["moreFeatures"] = json!(features.len() - MAX_FEATURES);
    }
    if answer["summary"].is_null() || (failures.is_empty() && failed > 0) {
        let tail = lines[lines.len().saturating_sub(TAIL_LINES)..].join("\n");
        answer["tail"] = json!(tail);
    }
    answer
}

moqui_llm::submit_tool!(RunSpecsTool);

#[cfg(test)]
#[path = "specs_tests.rs"]
mod tests;
