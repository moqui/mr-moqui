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
//! the text of each failure. A spec of `test/client/` runs as `moqui test-client <component> --serve --spec ...` does,
//! against a server of its own in a scratch database, and the pictures that the runner takes of a failed feature's pages go
//! with the answer. Only the regression suite's specs (the component's `test/`, not its `acceptance`, `load`, `proofs` or
//! `agent` folders), at most [`MAX_SPECS`] a call, one run on the server at a time, stopped at [`TIMEOUT`] or when the
//! agent's run is stopped. The child process is this server's own executable with its environment but the `moqui_conf__`
//! settings, which are the server's and not a test's.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use moqui_llm::images::ToolImage;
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
/// The folders of `test/client/` that are not: `process` runs only by hand, with its own setup.
const NOT_CLIENT: [&str; 1] = ["process"];
/// The most features and failures answered, and the lines of a failure's text and of the output's tail.
const MAX_FEATURES: usize = 80;
const MAX_FAILURES: usize = 8;
const FAILURE_LINES: usize = 40;
const TAIL_LINES: usize = 60;
/// The most pictures of failures that go with an answer, the bytes of one, and the characters of a failed page's text.
const MAX_PICTURES: usize = 4;
const MAX_PICTURE_BYTES: u64 = 20_000_000;
const PAGE_CHARS: usize = 1_500;
/// How long a child that was told to stop may take: it stops its database and its browser.
#[cfg(unix)]
const STOP_WAIT: Duration = Duration::from_secs(10);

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
             acceptance, load or agent specs). It runs the files as they are saved, so propose a change before \
             you run its spec. A browser spec of test/client/ runs too, and the picture of a page it failed on comes \
             with the answer.",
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
            Ok((answer, images)) => {
                let mut outcome = super::json(&answer).with_brief(brief_of(&answer));
                if let ToolOutcome::Done(result) = &mut outcome {
                    result.images = images;
                }
                outcome
            }
            Err(error) => error.outcome(),
        }
    }
}

fn run(ctx: &mut TurnContext<'_>, args: &Json) -> Result<(Json, Vec<ToolImage>), ToolError> {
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
    let named = spec_names(&specs, &dir)?;
    let feature = arg(args, "feature");
    let Ok(_running) = RUNNING.try_lock() else {
        return Err(ToolError::new(
            "busy",
            "Another spec run is going on this server; run these when it ends.",
        ));
    };
    let started = Instant::now();
    // each feature's result as it comes, under the call's line
    let mut live = LiveLine::of(ctx);
    let canceled = ctx.cancel;
    let events = &mut *ctx.events;
    let mut answers = Vec::new();
    let mut images = Vec::new();
    for (names, client) in [(&named.server, false), (&named.client, true)] {
        if names.is_empty() || answers.last().is_some_and(|last: &Json| last["stopped"].is_string()) {
            continue;
        }
        let mut command = command_of(component, names, feature, client)?;
        let mut out = None;
        if client {
            let dir = OutDir::new(context.factory.runtime_dir())?;
            command.arg(if named.offline { "--offline" } else { "--serve" });
            command.arg("--out").arg(&dir.0);
            out = Some(dir);
        }
        let left = TIMEOUT.saturating_sub(started.elapsed());
        let (output, ended) = run_child(command, left, || canceled.is_canceled(), |line| live.show(events, line))?;
        let mut answer = read_output(&output);
        if let Some(out) = &out {
            attach(&mut answer, &out.0, &mut images);
        }
        ended.tell(&mut answer);
        answers.push(answer);
    }
    let mut answer = merged(answers);
    answer["component"] = json!(component);
    answer["specs"] = json!(named.all());
    answer["seconds"] = json!(started.elapsed().as_secs());
    Ok((answer, images))
}

/// The command that runs `names` of `component`, as `moqui test` or `moqui test-client` (its arguments follow).
fn command_of(component: &str, names: &[String], feature: Option<&str>, client: bool) -> Result<Command, ToolError> {
    let mut command = Command::new(
        std::env::current_exe()
            .map_err(|err| ToolError::new("no_binary", format!("This server's executable: {err}")))?,
    );
    command.arg(if client { "test-client" } else { "test" }).arg(component);
    // it ends with this server, however that ends: the server holds the other end of its standard input (run_child)
    command.arg("--with-parent");
    for name in names {
        command.arg("--spec").arg(name);
    }
    if let Some(feature) = feature {
        command.arg("--feature").arg(feature);
    }
    // the server's own settings are not a test's: a run starts from the conf, as ./moq test does
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().to_ascii_lowercase().starts_with("moqui_conf__") {
            command.env_remove(&key);
        }
    }
    Ok(command)
}

/// Where a client run writes its files, gone with them once they are read.
struct OutDir(PathBuf);

impl OutDir {
    fn new(runtime: &Path) -> Result<Self, ToolError> {
        let parent = runtime.join("tmp");
        moqui_lib::private_fs::new_dir_in(&parent, "run-specs")
            .map(Self)
            .map_err(|err| ToolError::new("no_dir", format!("{}: {err}", parent.display())))
    }
}

impl Drop for OutDir {
    fn drop(&mut self) {
        if let Err(err) = std::fs::remove_dir_all(&self.0) {
            tracing::warn!("{}: {err}", self.0.display());
        }
    }
}

/// The specs a call runs: those of `test/`, and those of `test/client/`.
#[derive(Debug, Default, PartialEq)]
struct Named {
    server: Vec<String>,
    client: Vec<String>,
    /// Each of the client specs runs with no server (`server: false`).
    offline: bool,
}

impl Named {
    fn all(&self) -> Vec<&String> {
        self.server.iter().chain(&self.client).collect()
    }
}

/// The names asked for, each a plain name of a regression spec under `dir/test`. One that a server spec and a client spec
/// share runs both.
fn spec_names(asked: &[String], dir: &Path) -> Result<Named, ToolError> {
    if asked.is_empty() {
        return Err(ToolError::new("no_specs", "Name the specs to run."));
    }
    if asked.len() > MAX_SPECS {
        return Err(ToolError::new(
            "too_many",
            format!("At most {MAX_SPECS} specs a call; run the others in another."),
        ));
    }
    let server = specs_under(&dir.join("test"), &NOT_REGRESSION);
    let client = specs_under(&dir.join("test/client"), &NOT_CLIENT);
    let mut named = Named {
        offline: true,
        ..Named::default()
    };
    for name in asked {
        let name = name.trim().trim_end_matches(".spec.js");
        if name.is_empty() || !name.chars().all(|ch| ch.is_ascii_alphanumeric() || "_-.".contains(ch)) {
            return Err(ToolError::new("bad_spec", format!("{name} is not a spec's name.")));
        }
        let of_server = server.iter().any(|(spec, _)| spec == name);
        if of_server {
            named.server.push(name.to_string());
        }
        if let Some((_, path)) = client.iter().find(|(spec, _)| spec == name) {
            named.client.push(name.to_string());
            named.offline &=
                std::fs::read_to_string(path).is_ok_and(|source| moqui_devkit::testkit::spec_offline(&source));
        } else if !of_server {
            return Err(ToolError::new(
                "no_spec",
                format!("The component has no regression spec {name} (test/**/{name}.spec.js)."),
            ));
        }
    }
    Ok(named)
}

/// The specs under `dir` and its folders but `left_out`, each by name with its file.
fn specs_under(dir: &Path, left_out: &[&str]) -> Vec<(String, PathBuf)> {
    let mut names = Vec::new();
    let mut dirs: Vec<PathBuf> = vec![dir.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if path.is_dir() {
                if !left_out.contains(&name.as_str()) {
                    dirs.push(path);
                }
            } else if let Some(spec) = name.strip_suffix(".spec.js") {
                names.push((spec.to_string(), path));
            }
        }
    }
    names
}

/// What the runner left of each failed feature's pages in `out`, beside the failure's text: its picture among `images`, and
/// what the page said. The names of the files go, since they are removed.
fn attach(answer: &mut Json, out: &Path, images: &mut Vec<ToolImage>) {
    for failure in answer["failures"].as_array_mut().into_iter().flatten() {
        let detail = failure["detail"].as_str().unwrap_or_default().to_string();
        let (files, text): (Vec<&str>, Vec<&str>) = detail.lines().partition(|line| attached(line).is_some());
        if files.is_empty() {
            continue;
        }
        let feature = failure["feature"].as_str().unwrap_or_default().to_string();
        let (mut pictures, mut pages) = (Vec::new(), Vec::new());
        for file in files.iter().filter_map(|line| attached(line)) {
            let path = Path::new(file);
            // only a file of this run's own
            if path.parent() != Some(out) || path.symlink_metadata().is_ok_and(|found| !found.is_file()) {
                continue;
            }
            match path.extension().and_then(|kind| kind.to_str()) {
                Some("png") if images.len() < MAX_PICTURES => {
                    let small = path.metadata().is_ok_and(|found| found.len() <= MAX_PICTURE_BYTES);
                    if let Some(bytes) = small.then(|| std::fs::read(path).ok()).flatten() {
                        let name = moqui_llm::tools::format::cut(&feature, 100);
                        pictures.push(format!("image {} of this answer", images.len() + 1));
                        images.push(ToolImage::Taken {
                            name,
                            bytes: bytes.into(),
                        });
                    }
                }
                Some("txt") => {
                    if let Ok(page) = std::fs::read_to_string(path) {
                        pages.push(moqui_llm::tools::format::cut(page.trim(), PAGE_CHARS));
                    }
                }
                _ => {}
            }
        }
        failure["detail"] = json!(text.join("\n").trim_end());
        if !pictures.is_empty() {
            failure["picture"] = json!(pictures.join(", "));
        }
        if !pages.is_empty() {
            failure["page"] = json!(pages.join("\n\n"));
        }
    }
}

/// The file of an `attachment:` line of a failure.
fn attached(line: &str) -> Option<&str> {
    line.trim_start().strip_prefix("attachment: ")
}

/// The answers of the runs of one call, as one.
fn merged(answers: Vec<Json>) -> Json {
    let mut all = answers.into_iter();
    let mut out = all.next().unwrap_or_else(|| json!({}));
    for other in all {
        out["passed"] = json!(out["passed"] == true && other["passed"] == true);
        for key in ["features", "failures"] {
            if let (Some(have), Some(more)) = (out[key].as_array_mut(), other[key].as_array()) {
                have.extend(more.iter().cloned());
            }
        }
        for key in ["summary", "tail"] {
            let texts: Vec<&str> = [&out[key], &other[key]]
                .iter()
                .filter_map(|text| text.as_str())
                .collect();
            if !texts.is_empty() {
                out[key] = json!(texts.join("\n"));
            }
        }
        for key in ["stopped", "exitCode"] {
            if !other[key].is_null() && (key == "stopped" || out[key] == 0 || out[key].is_null()) {
                out[key] = other[key].clone();
            }
        }
        if let Some(more) = other["moreFeatures"].as_u64() {
            out["moreFeatures"] = json!(more + out["moreFeatures"].as_u64().unwrap_or(0));
        }
    }
    out
}

/// How the child ended.
#[derive(Debug, PartialEq, Eq)]
enum Ended {
    Exited(i32),
    TimedOut,
    Canceled,
}

impl Ended {
    fn tell(&self, answer: &mut Json) {
        match self {
            Ended::Exited(code) => {
                answer["exitCode"] = json!(code);
                // a spec whose setup or cleanup failed counts in neither the passed nor the failed features
                if *code != 0 {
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
    }
}

/// End a child and what it started: told to first, which stops its database, its server and its browser, then killed.
fn stop(child: &mut Child) {
    #[cfg(unix)]
    {
        let told = Command::new("kill")
            .args(["-TERM", &child.id().to_string()])
            .stderr(Stdio::null())
            .status();
        let asked = Instant::now();
        while told.as_ref().is_ok_and(std::process::ExitStatus::success) && asked.elapsed() < STOP_WAIT {
            if !matches!(child.try_wait(), Ok(None)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// A run in a few words: `32 passed`, `2 failed, 30 passed`, `failed, 5 passed` (a spec's setup or cleanup failed).
fn brief_of(answer: &Json) -> String {
    if answer["stopped"].is_string() {
        return "stopped".to_string();
    }
    let summary = answer["summary"].as_str().unwrap_or_default();
    // of each run's line
    let counted = |word: &str| {
        let of_line = |line: &str| {
            let (before, _) = line.split_once(&format!(" {word}"))?;
            before.rsplit(' ').next()?.parse::<usize>().ok()
        };
        summary
            .lines()
            .map(of_line)
            .sum::<Option<usize>>()
            .filter(|_| !summary.is_empty())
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

/// Run `command` to its end, `limit` or `canceled`: its stdout, then its stderr. While it runs `show` gets the
/// newest line of either, as often as it is looked at. Its standard input is a pipe that closes when this process ends.
fn run_child(
    mut command: Command,
    limit: Duration,
    canceled: impl Fn() -> bool,
    mut show: impl FnMut(&str),
) -> Result<(String, Ended), ToolError> {
    let mut child = command
        .stdin(Stdio::piped())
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
            stop(&mut child);
            break Ended::Canceled;
        }
        if started.elapsed() >= limit {
            stop(&mut child);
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
                .enumerate()
                // the files of a failure come last
                .filter(|(at, line)| *at < FAILURE_LINES || attached(line).is_some())
                .map(|(_, line)| *line)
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
